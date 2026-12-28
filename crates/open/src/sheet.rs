use std::{
    collections::{BTreeSet, HashMap},
    io::{self, Write},
    mem,
    ops::Range,
    path::Path,
    sync::Arc,
    time::Duration,
};

use ratatui::crossterm::terminal::window_size;
use theme::Tints;

use crate::{
    folds::Folds,
    img::{
        album::{Album, Wanted},
        picture::{Address, Found, Room, Source},
    },
    link::heading_named,
    load::{Done, Job, Loader},
    markdown::code,
    moves::Moves,
    page::{Block, Content},
    rows::{Place, Row, Strip, block_rows, rows, rows_of},
    workers::Workers,
};

pub const REFRESH: Duration = Duration::from_secs(1);
pub const FRAME: Duration = Duration::from_millis(16);
const FETCH_REFRESH: Duration = Duration::from_millis(100);

const BLOCK_JOBS_MAX: usize = 32;
const WHEEL_COLS: usize = 2;
pub const CELL_RATIO: f64 = 0.5;

pub struct Sheet {
    blocks: Arc<Vec<Block>>,
    pub album: Album,
    strips: HashMap<usize, usize>,
    pub folds: Folds,

    workers: Workers<Job, Done>,
    fetchers: Workers<Job, Done>,

    unfinished: BTreeSet<usize>,
    stale: BTreeSet<usize>,

    pub rows: Vec<Row>,
    pub has_new_rows: bool,
    rows_for: Option<(Room, Tints)>,
    cell_ratio: f64,

    pub top: usize,
    pub height: usize,
    place: Place,
    start_line: Option<u32>,
    picked: Option<usize>,
}

impl Sheet {
    pub fn new(blocks: Vec<Block>, folder: &Path, album: Album) -> Sheet {
        let folds = Folds::new(&blocks);
        let blocks = Arc::new(blocks);
        let loader = Arc::new(Loader::new(Arc::clone(&blocks), folder));
        let fetcher = Arc::clone(&loader);

        Sheet {
            blocks,
            album,
            strips: HashMap::new(),
            folds,

            workers: Workers::new(move |job| loader.run(job)),
            fetchers: Workers::new(move |job| fetcher.run(job)),

            unfinished: BTreeSet::new(),
            stale: BTreeSet::new(),

            rows: Vec::new(),
            has_new_rows: false,
            rows_for: None,
            cell_ratio: CELL_RATIO,

            top: 0,
            height: 0,
            place: Place::default(),
            start_line: None,
            picked: None,
        }
    }

    pub fn follow(&mut self, before: &Sheet) -> Moves {
        let moves = Moves::between(&before.blocks, &self.blocks);
        let strips = before.strips.iter();

        self.place = before.place().moved(&moves);
        self.start_line = before.text_line(before.top);
        self.folds.keep(&before.folds, &moves);
        self.strips = strips
            .filter_map(|(&block, &start)| Some((moves.exact(block)?, start)))
            .collect();

        moves
    }

    pub fn measure_cells(&mut self) {
        self.cell_ratio = cell_ratio();
    }

    pub fn lay_out(&mut self, cols: u16, wide_cols: u16, rows: u16) {
        let room = Room {
            cols: cols.max(1).into(),
            wide_cols: wide_cols.max(1).into(),
            rows: rows.max(1).into(),
            cell_ratio: self.cell_ratio,
            wraps_code: false,
        };
        let tints = theme::tints();

        self.height = rows.into();

        if self.rows_for == Some((room, tints)) {
            self.rebuild_stale();
        } else {
            self.build_rows(room, tints);
        }

        self.finish_shown();
        self.top = self.top.min(self.last_top());
    }

    fn build_rows(&mut self, room: Room, tints: Tints) {
        if self.rows_for.is_none_or(|(_, before)| before != tints) {
            self.album.forget_diagrams();
        }

        let line = self.start_line.take().or_else(|| self.text_line(self.top));

        let blocks = 0..self.blocks.len();
        self.unfinished = blocks
            .filter(|&block| !self.block_jobs(block).is_empty())
            .collect();
        self.stale.clear();

        self.rows = self.lay_out_blocks(0..self.blocks.len(), room);
        self.rows_for = Some((room, tints));
        self.has_new_rows = true;

        match line {
            Some(line) => self.scroll_to(self.row_of_line(line)),
            None => self.top = self.place.top(&self.rows).min(self.last_top()),
        }
    }

    fn text_line(&self, row: usize) -> Option<u32> {
        let block = self.rows.get(row)?.block;

        if !matches!(self.blocks[block].content, Content::Text(_)) {
            return None;
        }

        let lines = self.rows[..=row].iter().filter(|row| row.starts_line());

        u32::try_from(lines.count()).ok()
    }

    fn row_of_line(&self, line: u32) -> usize {
        let rows = self.rows.iter().enumerate();
        let mut starts = rows.filter(|(_, row)| row.starts_line());

        let found = starts.nth(line.saturating_sub(1) as usize);

        found.map_or(self.rows.len(), |(index, _)| index)
    }

    fn lay_out_blocks(&mut self, blocks: Range<usize>, room: Room) -> Vec<Row> {
        rows(
            &self.blocks,
            blocks,
            room,
            &mut self.album,
            &self.strips,
            &self.folds,
        )
    }

    fn rebuild_stale(&mut self) {
        let Some((room, _)) = self.rows_for else {
            return;
        };

        if self.stale.is_empty() {
            return;
        }

        let is_at_end = self.top > 0 && self.top == self.last_top();

        for block in mem::take(&mut self.stale) {
            if !self.folds.is_hidden(block) {
                let start = self.strips.get(&block).copied().unwrap_or(0);
                let folds = &self.folds;
                let fresh = block_rows(&self.blocks, block, room, &mut self.album, start, folds);

                self.rows.splice(rows_of(&self.rows, block), fresh);
            }

            if self.block_jobs(block).is_empty() {
                self.unfinished.remove(&block);
            }
        }

        self.top = if is_at_end {
            self.last_top()
        } else {
            self.place.top(&self.rows).min(self.last_top())
        };
        self.has_new_rows = true;
    }

    fn finish_shown(&mut self) {
        while let Some(jobs) = self.shown_jobs() {
            for job in jobs {
                let done = self.workers.run(&job);
                self.keep(&job, done);
            }

            self.rebuild_stale();
        }
    }

    fn shown_jobs(&self) -> Option<Vec<Job>> {
        let shown = self.rows.iter().skip(self.top).take(self.height);

        shown
            .map(|row| row.block)
            .filter(|block| self.unfinished.contains(block))
            .map(|block| self.block_jobs(block))
            .find(|jobs| jobs.iter().any(|job| !matches!(job, Job::Color(_))))
    }

    pub fn leave(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.workers.want(Vec::new());
        self.fetchers.want(Vec::new());

        self.album.delete_sent(out)
    }

    pub fn load(&mut self, out: &mut impl Write) -> io::Result<()> {
        let wanted = self.wanted();
        self.album.send(&wanted, out)?;

        let jobs = self.jobs(&wanted);
        self.workers.want(jobs);

        let fetches = self.fetches();
        self.fetchers.want(fetches);

        Ok(())
    }

    fn wanted(&self) -> Wanted {
        let end = self.top + self.height;
        let pictures = |rows: Range<usize>| {
            let rows = self.rows.iter().skip(rows.start).take(rows.len());
            let cells = rows.flat_map(|row| &row.pictures);

            cells.map(|cells| cells.shown)
        };

        let mut wanted = Wanted::default();
        pictures(self.top..end).for_each(|shown| wanted.show(shown));
        pictures(end..end + self.height).for_each(|near| wanted.expect(near));

        let before = self.top.saturating_sub(self.height);
        pictures(before..self.top).for_each(|near| wanted.expect(near));

        wanted
    }

    fn jobs(&self, wanted: &Wanted) -> Vec<Job> {
        let first = self.rows.get(self.top).map_or(0, |row| row.block);
        let below = self.unfinished.range(first..);
        let above = self.unfinished.range(..first).rev();
        let blocks = below.chain(above).flat_map(|&block| self.block_jobs(block));

        let mut jobs = self.album.jobs(&wanted.shown);
        jobs.extend(blocks.take(BLOCK_JOBS_MAX));
        jobs.extend(self.album.jobs(&wanted.near));

        jobs
    }

    fn block_jobs(&self, block: usize) -> Vec<Job> {
        let tints = theme::tints();
        let has_pictures = self.album.is_on;

        match &self.blocks[block].content {
            Content::Code(code) | Content::Text(code) if code.colored.get().is_none() => {
                vec![Job::Color(block)]
            }
            Content::Diagram(_) if has_pictures && !self.album.has_diagram(block) => {
                vec![Job::Draw(block, tints)]
            }
            _ if has_pictures => self
                .unknown_sources(block)
                .filter(|source| matches!(source.address, Address::File(_)))
                .map(|source| Job::Measure(block, Arc::clone(source)))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn unknown_sources(&self, block: usize) -> impl Iterator<Item = &Arc<Source>> {
        let is_light = theme::tints().is_light;

        let pictures = self.blocks[block].content.pictures();

        pictures
            .into_iter()
            .map(move |picture| picture.source(is_light))
            .filter(|source| source.found.get().is_none())
    }

    fn fetches(&self) -> Vec<Job> {
        if !self.album.is_on {
            return Vec::new();
        }

        let end = self.top + self.height;
        let before = self.top.saturating_sub(self.height);
        let mut blocks = Vec::new();

        for rows in [self.top..end, end..end + self.height, before..self.top] {
            for row in self.rows.iter().skip(rows.start).take(rows.len()) {
                if !blocks.contains(&row.block) {
                    blocks.push(row.block);
                }
            }
        }

        let fetches = blocks.into_iter().flat_map(|block| {
            self.unknown_sources(block)
                .filter(|source| matches!(source.address, Address::Web(_)))
                .map(move |source| Job::Fetch(block, Arc::clone(source)))
        });

        fetches.collect()
    }

    pub fn take_done(&mut self) -> bool {
        let mut done = self.workers.take_done();
        done.extend(self.fetchers.take_done());

        let has_news = !done.is_empty();

        for (job, done) in done {
            self.keep(&job, done);
        }

        has_news
    }

    fn keep(&mut self, job: &Job, done: Option<Done>) {
        match (job, done) {
            (Job::Decode(id, origin), done) => {
                let decoded = match done {
                    Some(Done::Decoded(decoded)) => decoded,
                    _ => None,
                };

                self.album.keep(*id, origin, decoded);

                if self.album.is_broken(*id) {
                    self.stale.extend(blocks_with(*id, &self.rows));
                }
            }
            (Job::Draw(_, tints), _) if *tints != theme::tints() => {}
            (Job::Draw(block, _), done) => {
                let drawn = match done {
                    Some(Done::Drawn(drawn)) => drawn,
                    _ => Err("it could not be drawn".to_owned()),
                };

                self.album.keep_diagram(*block, drawn);
                self.stale.insert(*block);
            }
            (Job::Color(block) | Job::Measure(block, _) | Job::Fetch(block, _), done) => {
                if done.is_none() {
                    give_up(job, &self.blocks);
                }

                self.stale.insert(*block);
            }
        }
    }

    pub fn wait(&self) -> Duration {
        if self.album.is_behind() {
            Duration::ZERO
        } else if self.workers.is_busy() {
            FRAME
        } else if self.fetchers.is_busy() {
            FETCH_REFRESH
        } else {
            REFRESH
        }
    }

    pub fn code_in(&self, block: usize) -> &str {
        let source = match &self.blocks[block].content {
            Content::Code(code) => &code.source,
            Content::Diagram(source) => source,
            _ => "",
        };

        source.strip_suffix('\n').unwrap_or(source)
    }

    pub fn shown(&self) -> Range<usize> {
        self.top..self.top + self.height
    }

    pub fn line_at(&self, top: usize) -> u32 {
        if let Some(line) = self.text_line(top) {
            return line;
        }

        let has_text = |row: &Row| row.frame.is_some() || !row.content().is_empty();
        let mut shown = self.rows.iter().enumerate().skip(top);

        let Some((index, row)) = shown.find(|(_, row)| has_text(row)) else {
            return 1;
        };

        let block = &self.blocks[row.block];
        let is_code = matches!(block.content, Content::Code(_)) && row.frame.is_some();

        let nth = if is_code {
            index - rows_of(&self.rows, row.block).start
        } else {
            0
        };

        (block.line + u32::try_from(nth).unwrap_or(0)).max(1)
    }

    pub fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height)
    }

    pub fn scroll_down(&mut self, count: usize) {
        self.scroll_to(self.top + count);
    }

    pub fn scroll_up(&mut self, count: usize) {
        self.scroll_to(self.top.saturating_sub(count));
    }

    pub fn place(&self) -> Place {
        Place::at(self.top, &self.rows)
    }

    pub fn return_to(&mut self, place: Place) {
        self.scroll_to(place.top(&self.rows));
    }

    pub fn heading_named(&self, name: &str) -> Option<usize> {
        heading_named(&self.blocks, name)
    }

    pub fn summary_at(&self, row: usize) -> Option<usize> {
        let row = self.rows.get(row).filter(|row| !row.content().is_empty())?;
        let is_summary = matches!(self.blocks[row.block].content, Content::Summary { .. });

        is_summary.then_some(row.block)
    }

    pub fn scroll_to(&mut self, top: usize) {
        self.top = top.min(self.last_top());
        self.place = Place::at(self.top, &self.rows);
        self.picked = None;
    }

    pub fn toggle(&mut self, summary: usize) {
        self.rebuild_stale();

        let changed = self.folds.toggle(summary);
        let (Some(changed), Some((room, _))) = (changed, self.rows_for) else {
            return;
        };

        let start = rows_of(&self.rows, changed.start).start;
        let end = rows_of(&self.rows, changed.end).start;
        let fresh = self.lay_out_blocks(changed, room);

        self.rows.splice(start..end, fresh);
        self.has_new_rows = true;
    }

    pub fn use_folds(&mut self, folds: Folds) {
        if self.folds == folds {
            return;
        }

        self.folds = folds;

        if let Some((room, tints)) = self.rows_for {
            self.build_rows(room, tints);
        }
    }

    pub fn open_for(&mut self, folds: &Folds, wanted: impl Fn(&[Row]) -> Vec<usize>) {
        let mut opened = folds.clone();

        if folds.has_closed() {
            self.use_folds(folds.all_open());

            for block in wanted(&self.rows) {
                opened.open_around(block);
            }
        }

        self.use_folds(opened);
    }

    pub fn go_to_block(&mut self, block: usize) {
        let mut folds = self.folds.clone();
        folds.open_around(block);
        self.use_folds(folds);

        self.rebuild_stale();
        self.scroll_to(rows_of(&self.rows, block).start);

        self.picked = Some(block);
    }

    pub fn current_block(&self) -> usize {
        let top = self.rows.get(self.top).map_or(0, |row| row.block);

        self.picked.unwrap_or(top)
    }

    pub fn is_past_start_of(&self, block: usize) -> bool {
        self.picked != Some(block) && self.top > rows_of(&self.rows, block).start
    }

    pub fn shown_strip(&self) -> Option<(usize, Strip)> {
        let mut shown = self.rows.iter().skip(self.top).take(self.height);

        shown.find_map(|row| Some((row.block, row.strip?)))
    }

    pub fn swipe(&mut self, row: usize, is_right: bool) {
        let pointed = self.rows.get(row);

        let Some((block, strip)) = pointed.and_then(|row| Some((row.block, row.strip?))) else {
            return;
        };

        let before = self.strips.get(&block).copied().unwrap_or(0);
        let start = if is_right {
            before + WHEEL_COLS
        } else {
            before.min(strip.start_max).saturating_sub(WHEEL_COLS)
        };

        self.move_strip(block, start.min(strip.start_max));
    }

    pub fn step_strip(&mut self, is_right: bool) {
        self.rebuild_stale();

        if let Some((block, strip)) = self.shown_strip() {
            self.move_strip(block, if is_right { strip.next } else { strip.previous });
        }
    }

    pub fn show_text(&mut self, row: usize, bytes: &Range<usize>) {
        let row = &self.rows[row];

        let (Some(seen), Some(strip)) = (&row.seen, row.strip) else {
            return;
        };

        let text = row.text();
        let col = |at: usize| text::text_cols(&text[..at]);
        let (start, end) = (col(bytes.start), col(bytes.end));

        if start < seen.start || end > seen.end {
            let start = start.saturating_sub(seen.len() / 3);

            self.move_strip(row.block, start.min(strip.start_max));
        }
    }

    fn move_strip(&mut self, block: usize, start: usize) {
        let before = self.strips.insert(block, start).unwrap_or(0);

        if before != start {
            self.stale.insert(block);
        }
    }
}

fn give_up(job: &Job, blocks: &[Block]) {
    match job {
        Job::Color(block) => {
            if let Content::Code(code) | Content::Text(code) = &blocks[*block].content {
                code.colored.get_or_init(|| code::painted("", &code.source));
            }
        }
        Job::Measure(_, source) | Job::Fetch(_, source) => {
            source.found.get_or_init(|| Found::Nothing);
        }
        Job::Draw(..) | Job::Decode(..) => {}
    }
}

fn blocks_with(id: u32, rows: &[Row]) -> BTreeSet<usize> {
    rows.iter()
        .filter(|row| row.pictures.iter().any(|cells| cells.shown.id == id))
        .map(|row| row.block)
        .collect()
}

pub fn cell_ratio() -> f64 {
    let Ok(size) = window_size() else {
        return CELL_RATIO;
    };

    let cell_width = f64::from(size.width) / f64::from(size.columns.max(1));
    let cell_height = f64::from(size.height) / f64::from(size.rows.max(1));

    if cell_width > 0.0 && cell_height > 0.0 {
        cell_width / cell_height
    } else {
        CELL_RATIO
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, thread, time::Instant};

    use super::*;
    use crate::markdown::blocks;

    const COLS: u16 = 60;
    const ROWS: u16 = 18;

    fn sheet(source: &str, folder: &Path) -> Sheet {
        let mut sheet = Sheet::new(blocks(source), folder, Album::new(true));
        sheet.lay_out(COLS, COLS, ROWS);

        sheet
    }

    fn shown(sheet: &Sheet) -> Vec<String> {
        let shown = sheet.rows.iter().skip(sheet.top).take(sheet.height);

        shown.map(|row| row.line.to_string()).collect()
    }

    fn loaded(sheet: &mut Sheet) -> String {
        let started_at = Instant::now();
        let mut out = Vec::new();

        while out.is_empty() || sheet.workers.is_busy() || sheet.album.is_behind() {
            assert!(started_at.elapsed() < Duration::from_secs(20));

            sheet.take_done();
            sheet.lay_out(COLS, COLS, ROWS);
            sheet.load(&mut out).expect("loaded");

            out.push(b'\n');
            thread::sleep(Duration::from_millis(1));
        }

        String::from_utf8(out).expect("escape codes are text")
    }

    fn save_picture(folder: &Path, name: &str) {
        image::DynamicImage::new_rgb8(80, 32)
            .save(folder.join(name))
            .expect("a saved picture");
    }

    #[test]
    fn pictures_are_loaded_once_and_only_near_the_screen() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        save_picture(folder.path(), "a.png");
        save_picture(folder.path(), "b.png");

        let far = "x\n\n".repeat(50);
        let source = format!("top\n\n![](a.png)\n\n{far}![](b.png)");
        let mut sheet = sheet(&source, folder.path());

        let first = sheet.wanted().shown;
        assert_eq!(first.len(), 1);
        assert!(!sheet.album.is_ready(first[0]));

        assert_eq!(loaded(&mut sheet).matches("a=t").count(), 1);
        assert!(sheet.album.is_ready(first[0]));

        sheet.scroll_to(usize::MAX);
        assert_eq!(loaded(&mut sheet).matches("a=t").count(), 1);
        assert!(sheet.album.is_ready(sheet.wanted().shown[0]));

        sheet.scroll_to(0);
        assert!(!loaded(&mut sheet).contains("a=t"));
    }

    #[test]
    fn a_picture_that_breaks_while_loading_becomes_its_text() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        save_picture(folder.path(), "whole.png");

        let bytes = fs::read(folder.path().join("whole.png")).expect("a picture");
        fs::write(folder.path().join("cut.png"), &bytes[..bytes.len() / 2])
            .expect("a written file");

        let mut sheet = sheet("![](cut.png)\n\nend", folder.path());
        assert_eq!(shown(&sheet)[0], "");

        loaded(&mut sheet);
        assert_eq!(shown(&sheet), ["[image: cut.png]", "", "end"]);
    }

    #[test]
    fn what_is_finished_above_never_moves_the_page() {
        let diagram = "```mermaid\nflowchart TD\nA --> B --> C\n```\n\n".repeat(5);
        let code = "```rust\nlet a = 1;\n```\n\n".repeat(5);
        let (before, after) = ("x\n\n".repeat(20), "y\n\n".repeat(20));

        let source = format!("{before}{diagram}{code}here\n\n{after}");
        let mut sheet = sheet(&source, "".as_ref());
        assert_eq!(sheet.unfinished.len(), 10);

        let here = |sheet: &Sheet| {
            let mut rows = sheet.rows.iter();
            rows.position(|row| row.line.to_string() == "here")
        };
        let row = here(&sheet).expect("a row");

        sheet.scroll_to(row);
        sheet.lay_out(COLS, COLS, ROWS);
        let seen = shown(&sheet);

        loaded(&mut sheet);
        assert!(sheet.unfinished.is_empty());
        assert!(here(&sheet) > Some(row));
        assert_eq!(shown(&sheet), seen);
    }

    #[test]
    fn the_end_stays_in_view_while_it_grows() {
        let diagram = "```mermaid\nflowchart TD\nA --> B --> C\n```\n\n".repeat(5);
        let mut sheet = sheet(&format!("{}{diagram}end", "x\n\n".repeat(20)), "".as_ref());

        sheet.scroll_to(usize::MAX);
        sheet.lay_out(COLS, COLS, ROWS);
        assert_eq!(shown(&sheet).last().expect("a row"), "end");

        loaded(&mut sheet);
        assert_eq!(shown(&sheet).last().expect("a row"), "end");
    }

    #[test]
    fn code_gets_its_colors_later() {
        let mut sheet = sheet("```rust\nlet a = 1;\n```", "".as_ref());
        let before = shown(&sheet);
        assert_eq!(sheet.rows[1].content().len(), 1);

        loaded(&mut sheet);
        assert!(sheet.rows[1].content().len() > 1);
        assert_eq!(shown(&sheet), before);
    }

    #[test]
    fn web_pictures_far_from_the_screen_are_not_fetched() {
        let far = "x\n\n".repeat(50);
        let near = "![a](https://a.b/a.png) ![b](https://a.b/b.png)";
        let mut sheet = sheet(
            &format!("{near}\n\n{far}![](https://a.b/c.png)"),
            "".as_ref(),
        );

        assert_eq!(shown(&sheet)[0], "[image: a]  [image: b]");
        let fetches = sheet.fetches();
        assert_eq!(fetches.len(), 2);

        let answers = [
            Found::Failed("not found".to_owned()),
            Found::Picture {
                size: (80, 32),
                fetched: Some(Vec::new()),
            },
        ];

        for (job, found) in fetches.iter().zip(answers) {
            let Job::Fetch(0, source) = job else {
                panic!("a picture from the web in the first block, not {job:?}");
            };

            assert!(source.found.set(found).is_ok());
            sheet.keep(job, Some(Done::Fetched));
        }

        sheet.lay_out(COLS, COLS, ROWS);
        assert_eq!(shown(&sheet)[0], "[image: a] not found");
        assert_eq!(sheet.wanted().shown.len(), 1);
        assert!(sheet.fetches().is_empty());

        sheet.scroll_to(usize::MAX);
        assert_eq!(sheet.fetches().len(), 1);
    }

    #[test]
    fn web_pictures_are_fetched_from_the_screen_outwards() {
        let picture = |name: &str| format!("![](https://a.b/{name})\n\n");
        let gap = "x\n\n".repeat(5);
        let source = ["above", "shown", "below", "far"].map(|name| picture(name) + &gap);

        let mut sheet = sheet(&source.concat(), "".as_ref());
        sheet.scroll_to(12);
        sheet.height = 12;

        let fetches = sheet.fetches();
        let addresses: Vec<&Address> = fetches
            .iter()
            .map(|job| match job {
                Job::Fetch(_, source) => &source.address,
                _ => panic!("a picture from the web, not {job:?}"),
            })
            .collect();
        let expected = ["shown", "below", "above"];

        assert_eq!(
            addresses,
            expected
                .map(|name| Address::Web(format!("https://a.b/{name}")))
                .each_ref()
        );
    }
}
