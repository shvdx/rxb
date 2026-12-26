use std::{
    collections::{BTreeSet, HashMap},
    io::{self, Write},
    mem,
    ops::Range,
    panic,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal, Frame, Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    buffer::Buffer,
    crossterm::{
        cursor::MoveTo,
        event::{
            DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
            Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
        },
        execute,
        style::Print,
        terminal::{
            BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, size, window_size,
        },
    },
    layout::{Constraint, Margin, Rect},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block as Border, BorderType},
};
use theme::{Events, Tints};

use crate::{
    album::{Album, Wanted, can_show_pictures},
    code,
    find::Find,
    help::draw_help,
    load::{Done, Job, Loader},
    page::{Block, Content},
    picture::{Address, Found, Room, Source},
    rows::{Place, Row, Strip, block_rows, rows, rows_of},
    workers::{Workers, is_working},
};

const REFRESH: Duration = Duration::from_secs(1);
const FETCH_REFRESH: Duration = Duration::from_millis(100);
const FRAME: Duration = Duration::from_millis(16);
const FRAME_EVENTS_MAX: usize = 1000;
const BLOCK_JOBS_MAX: usize = 32;

const WHEEL_ROWS: usize = 1;
const WHEEL_COLS: usize = 2;
const MOUSE_WHEEL: &str = "\x1b[?1000h\x1b[?1006h";

const PANE_MARGIN: Margin = Margin::new(2, 1);
const TEXT_COLS_MAX: u16 = 100;
const CELL_RATIO: f64 = 0.5;
const HINTS_KEPT: usize = 2;

const HINTS: &[&str] = &["j/k", "^d/^u", "gg/G", "/ find", "? help", "q quit"];
const STRIP_HINTS: &[&str] = &["j/k", "h/l sideways", "/ find", "? help", "q quit"];
const PICTURE_HINTS: &[&str] = &["? help", "q quit"];
const WEB_HINTS: &[&str] = &["j/k", "i load pictures", "/ find", "? help", "q quit"];
const FETCH_HINTS: &[&str] = &["loading pictures", "? help", "q quit"];

const FOUND_HINTS: &[&str] = &["j/k", "n/N match", "esc clear", "? help", "q quit"];
const HELP_HINTS: &[&str] = &["j/k", "esc close"];
const TYPING_HINTS: &[&str] = &["enter keep", "esc cancel"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Nothing,
    Quit,
}

struct View<'a> {
    name: &'a str,
    blocks: Arc<Vec<Block>>,
    is_alone: bool,

    album: Album,
    workers: Workers<Job, Done>,
    fetchers: Workers<Job, Done>,
    has_web: bool,

    unfinished: BTreeSet<usize>,
    stale: BTreeSet<usize>,

    area: Rect,
    cell_ratio: f64,
    strips: HashMap<usize, usize>,

    rows: Vec<Row>,
    rows_for: Option<(Room, Tints)>,

    top: usize,
    place: Place,
    height: usize,
    first_row: u16,
    pending_g: bool,

    find: Find,
    before: Option<Before>,
    help: Option<usize>,
}

struct Before {
    find: Find,
    top: usize,
}

pub fn run(name: &str, blocks: Vec<Block>, folder: &Path, is_alone: bool) -> io::Result<()> {
    let album = Album::new(can_show_pictures());
    let mut view = View::new(name, blocks, folder, album, is_alone);

    theme::watch_end();
    ratatui::try_init()?;
    let_go_on_panic();

    let result = execute!(io::stdout(), Clear(ClearType::All), EnableBracketedPaste)
        .and_then(|()| take_wheel())
        .and_then(|()| event_loop(&mut view));

    let deleted = view.album.delete_sent(&mut io::stdout());
    let released = let_go();
    let restored = ratatui::try_restore();

    result.and(deleted).and(released).and(restored)
}

fn take_wheel() -> io::Result<()> {
    if cfg!(windows) {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), Print(MOUSE_WHEEL))
    }
}

fn let_go() -> io::Result<()> {
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)
}

fn let_go_on_panic() {
    let hook = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        if is_working() {
            return;
        }

        _ = let_go();
        hook(info);
    }));
}

fn event_loop(view: &mut View) -> io::Result<()> {
    let mut events = Events::start()?;

    let (cols, rows) = size()?;
    view.resized(cols, rows);
    let mut terminal = empty_terminal(view.area)?;

    while !theme::is_asked_to_end() {
        view.update(&mut io::stdout())?;
        draw_at_once(&mut terminal, view)?;

        let drawn_at = Instant::now();

        let Some(event) = next_event(&mut events, view)? else {
            continue;
        };
        let mut after = view.on_event(event);

        for _ in 0..FRAME_EVENTS_MAX {
            if after == After::Quit {
                break;
            }

            let wait = FRAME.saturating_sub(drawn_at.elapsed());
            let Some(event) = events.next(wait)? else {
                break;
            };
            after = view.on_event(event);
        }

        if after == After::Quit {
            break;
        }
    }

    events.settle()
}

fn empty_terminal(area: Rect) -> io::Result<DefaultTerminal> {
    execute!(io::stdout(), MoveTo(0, 0), Clear(ClearType::FromCursorDown))?;

    Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Fixed(area),
        },
    )
}

fn next_event(events: &mut Events, view: &mut View) -> io::Result<Option<Event>> {
    let drawn_in = theme::tints();

    while !theme::is_asked_to_end() {
        let wait = view.wait();

        if let Some(event) = events.next(wait)? {
            return Ok(Some(event));
        }

        let has_news = view.take_done() || view.album.is_behind();

        if has_news || theme::tints() != drawn_in {
            break;
        }

        if wait == REFRESH {
            events.ask_again()?;
        }
    }

    Ok(None)
}

fn draw_at_once(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    execute!(io::stdout(), BeginSynchronizedUpdate)?;

    let drawn = draw(terminal, view);
    let shown = execute!(io::stdout(), EndSynchronizedUpdate);

    drawn.and(shown)
}

fn draw(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    if terminal.get_frame().area() != view.area {
        *terminal = empty_terminal(view.area)?;
    }

    terminal.draw(|frame| view.draw(frame)).map(|_| ())
}

impl<'a> View<'a> {
    fn new(
        name: &'a str,
        blocks: Vec<Block>,
        folder: &Path,
        album: Album,
        is_alone: bool,
    ) -> View<'a> {
        let blocks = Arc::new(blocks);
        let loader = Arc::new(Loader::new(Arc::clone(&blocks), folder));
        let fetcher = Arc::clone(&loader);

        View {
            name,
            blocks,
            is_alone,

            album,
            workers: Workers::new(move |job| loader.run(job)),
            fetchers: Workers::new(move |job| fetcher.run(job)),
            has_web: false,

            unfinished: BTreeSet::new(),
            stale: BTreeSet::new(),

            area: Rect::default(),
            cell_ratio: CELL_RATIO,
            strips: HashMap::new(),

            rows: Vec::new(),
            rows_for: None,

            top: 0,
            place: Place::default(),
            height: 0,
            first_row: 0,
            pending_g: false,

            find: Find::default(),
            before: None,
            help: None,
        }
    }

    fn resized(&mut self, cols: u16, rows: u16) {
        self.area = Rect::new(0, 0, cols, rows);
        self.cell_ratio = cell_ratio();
    }

    fn update(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.take_done();
        self.lay_out(self.area);

        let wanted = self.wanted();
        self.album.send(&wanted, out)?;

        let jobs = self.jobs(&wanted);
        self.workers.want(jobs);

        if self.has_web {
            let fetches = self.fetches();
            self.fetchers.want(fetches);
        }

        Ok(())
    }

    fn take_done(&mut self) -> bool {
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
            Content::Code(code) if code.colored.get().is_none() => vec![Job::Color(block)],
            Content::Diagram(_) if has_pictures && !self.album.has_diagram(block) => {
                vec![Job::Draw(block, tints)]
            }
            Content::Pictures(_) | Content::Strip(_) if has_pictures => self
                .unknown_sources(block)
                .filter(|source| matches!(source.address, Address::File(_)))
                .map(|source| Job::Measure(block, Arc::clone(source)))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn unknown_sources(&self, block: usize) -> impl Iterator<Item = &Arc<Source>> {
        let is_light = theme::tints().is_light;

        let pictures = match &self.blocks[block].content {
            Content::Pictures(pictures) | Content::Strip(pictures) => pictures.as_slice(),
            _ => &[],
        };

        pictures
            .iter()
            .map(move |picture| picture.source(is_light))
            .filter(|source| source.found.get().is_none())
    }

    fn fetches(&self) -> Vec<Job> {
        if !self.album.is_on {
            return Vec::new();
        }

        let shown = self.rows.iter().skip(self.top).take(self.height);
        let blocks: BTreeSet<usize> = shown.map(|row| row.block).collect();

        let fetches = blocks.into_iter().flat_map(|block| {
            self.unknown_sources(block)
                .filter(|source| matches!(source.address, Address::Web(_)))
                .map(move |source| Job::Fetch(block, Arc::clone(source)))
        });

        fetches.collect()
    }

    fn wait(&self) -> Duration {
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

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let column = self.lay_out(area);

        frame.render_widget(self.border(area.width.into()), area);

        if self.rows.is_empty() {
            let note = Line::styled("this file has no text to show", theme::muted());
            frame.render_widget(note, column);
        }

        self.draw_text(frame.buffer_mut(), column);

        let covered = match &mut self.help {
            Some(top) => draw_help(frame, top),
            None => Rect::default(),
        };

        self.draw_pictures(frame.buffer_mut(), column, covered);
    }

    fn draw_text(&self, buffer: &mut Buffer, column: Rect) {
        for (index, area) in self.shown_rows(buffer.area, column) {
            let line = self.find.painted(index, &self.rows[index]);

            buffer.set_line(area.x, area.y, &line, area.width);
        }
    }

    fn draw_pictures(&self, buffer: &mut Buffer, column: Rect, covered: Rect) {
        for (index, area) in self.shown_rows(buffer.area, column) {
            let pictures = self.rows[index].pictures.iter();

            for cells in pictures.filter(|cells| self.album.is_ready(cells.shown)) {
                cells.draw(buffer, area.x, area.y, covered);
            }
        }
    }

    fn shown_rows(&self, area: Rect, column: Rect) -> impl Iterator<Item = (usize, Rect)> {
        let pane = area.inner(PANE_MARGIN);
        let shown = self.rows.iter().enumerate().skip(self.top);

        shown.zip(column.rows()).map(move |((index, row), line)| {
            let area = match row.wide {
                Some(cols) => {
                    let cols = u16::try_from(cols).unwrap_or(u16::MAX);

                    Rect {
                        y: line.y,
                        height: 1,
                        ..pane.centered_horizontally(Constraint::Length(cols))
                    }
                }
                None => line,
            };

            (index, area)
        })
    }

    fn lay_out(&mut self, area: Rect) -> Rect {
        let inner = area.inner(PANE_MARGIN);
        let column = if self.is_alone {
            inner
        } else {
            inner.centered_horizontally(Constraint::Max(TEXT_COLS_MAX))
        };

        let room = Room {
            cols: column.width.max(1).into(),
            wide_cols: inner.width.max(1).into(),
            rows: column.height.max(1).into(),
            cell_ratio: self.cell_ratio,
        };
        let rows_for = Some((room, theme::tints()));

        self.height = column.height.into();
        self.first_row = column.y;

        if self.rows_for != rows_for {
            self.build_rows(room, theme::tints());
        } else {
            self.rebuild_stale();
        }

        self.finish_shown();
        self.top = self.top.min(self.last_top());

        if self.is_alone {
            return self.around_picture(column);
        }

        column
    }

    fn build_rows(&mut self, room: Room, tints: Tints) {
        if self.rows_for.is_none_or(|(_, before)| before != tints) {
            self.album.forget_diagrams();
        }

        let blocks = 0..self.blocks.len();
        self.unfinished = blocks
            .filter(|&block| !self.block_jobs(block).is_empty())
            .collect();
        self.stale.clear();

        self.rows = rows(&self.blocks, room, &mut self.album, &self.strips);
        self.rows_for = Some((room, tints));
        self.top = self.place.top(&self.rows).min(self.last_top());
        self.find.search(&self.rows);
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
            let start = self.strips.get(&block).copied().unwrap_or(0);
            let fresh = block_rows(&self.blocks, block, room, &mut self.album, start);

            self.rows.splice(rows_of(&self.rows, block), fresh);

            if self.block_jobs(block).is_empty() {
                self.unfinished.remove(&block);
            }
        }

        self.top = if is_at_end {
            self.last_top()
        } else {
            self.place.top(&self.rows).min(self.last_top())
        };
        self.find.search(&self.rows);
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

    fn around_picture(&self, area: Rect) -> Rect {
        let cols = self.rows.iter().map(Row::cols).max();
        let cells = |count: usize| Constraint::Length(u16::try_from(count).unwrap_or(u16::MAX));

        area.centered(cells(cols.unwrap_or(0)), cells(self.rows.len()))
    }

    fn border(&self, cols: usize) -> Border<'static> {
        let name = format!(" {} ", self.name);
        let progress = format!(" {}% ", self.percent_seen());
        let room = cols.saturating_sub(text::text_cols(&progress) + 3);

        let find = self.find.title(cols.saturating_sub(2));
        let find_cols = find.as_ref().map_or(0, Line::width);
        let has_room = text::text_cols(&name) + find_cols + 3 <= cols;

        let mut border = Border::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme::rule())
            .title_style(Style::new().fg(Color::Reset))
            .title_bottom(progress);

        if has_room || find.is_none() {
            border = border.title(name.bold());
        }

        if let Some(find) = find {
            border = border.title(find);
        }

        match hint_text(self.hints(), room) {
            Some(text) => border.title_bottom(Line::styled(text, theme::muted()).right_aligned()),
            None => border,
        }
    }

    fn hints(&self) -> &'static [&'static str] {
        if self.help.is_some() {
            HELP_HINTS
        } else if self.find.is_typing {
            TYPING_HINTS
        } else if self.is_alone && self.is_whole() {
            PICTURE_HINTS
        } else if !self.find.query.is_empty() {
            FOUND_HINTS
        } else if self.fetchers.is_busy() {
            FETCH_HINTS
        } else if !self.has_web && !self.fetches().is_empty() {
            WEB_HINTS
        } else if self.shown_strip().is_some() {
            STRIP_HINTS
        } else {
            HINTS
        }
    }

    fn is_whole(&self) -> bool {
        self.last_top() == 0 && self.shown_strip().is_none()
    }

    fn percent_seen(&self) -> usize {
        let count = self.rows.len();
        let seen = (self.top + self.height).min(count);

        (seen * 100).checked_div(count).unwrap_or(100)
    }

    fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height)
    }

    fn on_event(&mut self, event: Event) -> After {
        match event {
            Event::Paste(text) => self.paste(&text),
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Mouse(mouse) => self.on_mouse(mouse),
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            _ => {}
        }

        After::Nothing
    }

    fn on_key(&mut self, key: KeyEvent) -> After {
        if self.find.is_typing {
            return self.typing_key(key);
        }

        if let Some(top) = self.help {
            return self.help_key(key, top);
        }

        let after_g = mem::take(&mut self.pending_g);
        let half = (self.height / 2).max(1);

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => return After::Quit,
                KeyCode::Char('d') => self.scroll_down(half),
                KeyCode::Char('u') => self.scroll_up(half),
                _ => {}
            }

            return After::Nothing;
        }

        match key.code {
            KeyCode::Char('q') => return After::Quit,
            KeyCode::Char('j') | KeyCode::Down => self.scroll_down(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_up(1),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.scroll_to(0),
            KeyCode::Char('G') | KeyCode::End => self.scroll_to(self.last_top()),
            KeyCode::Char('l') | KeyCode::Right => self.step_strip(true),
            KeyCode::Char('h') | KeyCode::Left => self.step_strip(false),
            KeyCode::Char('/') => self.start_find(),
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('i') => self.has_web = true,
            KeyCode::Char('n') => {
                self.find.go_next(&(self.top..self.top + self.height));
                self.show_match();
            }
            KeyCode::Char('N') => {
                self.find.go_back(&(self.top..self.top + self.height));
                self.show_match();
            }
            KeyCode::Esc => self.find = Find::default(),
            _ => {}
        }

        After::Nothing
    }

    fn help_key(&mut self, key: KeyEvent, top: usize) -> After {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        match key.code {
            KeyCode::Char('c') if is_ctrl => return After::Quit,
            KeyCode::Char('j') | KeyCode::Down => self.help = Some(top + 1),
            KeyCode::Char('k') | KeyCode::Up => self.help = Some(top.saturating_sub(1)),
            KeyCode::Char('?' | 'q') | KeyCode::Esc => self.help = None,
            _ => {}
        }

        After::Nothing
    }

    fn typing_key(&mut self, key: KeyEvent) -> After {
        let has = |modifier| key.modifiers.contains(modifier);
        let is_ctrl = has(KeyModifiers::CONTROL) && !has(KeyModifiers::ALT);

        match key.code {
            KeyCode::Char('c') if is_ctrl => return After::Quit,
            KeyCode::Enter => {
                self.find.is_typing = false;
                self.before = None;
            }
            KeyCode::Esc => self.cancel_find(),
            KeyCode::Backspace => self.erase(),
            KeyCode::Char('h') if is_ctrl => self.erase(),
            KeyCode::Char(letter) if !is_ctrl => {
                self.find.add(letter.encode_utf8(&mut [0; 4]));
                self.find_typed();
            }
            _ => {}
        }

        After::Nothing
    }

    fn erase(&mut self) {
        if self.find.query.pop().is_some() {
            self.find_typed();
        } else {
            self.cancel_find();
        }
    }

    fn paste(&mut self, text: &str) {
        if self.find.is_typing {
            self.find.add(text.trim());
            self.find_typed();
        }
    }

    fn start_find(&mut self) {
        self.before = Some(Before {
            find: mem::take(&mut self.find),
            top: self.top,
        });
        self.find.is_typing = true;
    }

    fn find_typed(&mut self) {
        let top = self.before.as_ref().map_or(self.top, |before| before.top);

        self.scroll_to(top);
        self.find.search(&self.rows);
        self.find.go_down_from(self.top);
        self.show_match();
    }

    fn cancel_find(&mut self) {
        let Some(before) = self.before.take() else {
            return;
        };

        self.scroll_to(before.top);
        self.find = before.find;
        self.find.search(&self.rows);
    }

    fn show_match(&mut self) {
        let shown = self.top..self.top + self.height;

        if let Some(row) = self.find.row()
            && !shown.contains(&row)
        {
            self.scroll_to(row.saturating_sub(self.height / 3));
        }
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let is_sideways = mouse.modifiers.contains(KeyModifiers::SHIFT);

        match mouse.kind {
            MouseEventKind::ScrollRight => self.swipe(mouse.row, true),
            MouseEventKind::ScrollLeft => self.swipe(mouse.row, false),
            MouseEventKind::ScrollDown if is_sideways => self.swipe(mouse.row, true),
            MouseEventKind::ScrollUp if is_sideways => self.swipe(mouse.row, false),
            MouseEventKind::ScrollDown => self.wheel(true),
            MouseEventKind::ScrollUp => self.wheel(false),
            _ => {}
        }
    }

    fn wheel(&mut self, is_down: bool) {
        match (&mut self.help, is_down) {
            (Some(top), true) => *top += WHEEL_ROWS,
            (Some(top), false) => *top = top.saturating_sub(WHEEL_ROWS),
            (None, true) => self.scroll_down(WHEEL_ROWS),
            (None, false) => self.scroll_up(WHEEL_ROWS),
        }
    }

    fn swipe(&mut self, screen_row: u16, is_right: bool) {
        let pointed = screen_row
            .checked_sub(self.first_row)
            .and_then(|row| self.rows.get(self.top + usize::from(row)))
            .and_then(|row| Some((row.block, row.strip?)));

        let Some((block, strip)) = pointed.or_else(|| self.shown_strip()) else {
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

    fn step_strip(&mut self, is_right: bool) {
        self.rebuild_stale();

        if let Some((block, strip)) = self.shown_strip() {
            self.move_strip(block, if is_right { strip.next } else { strip.previous });
        }
    }

    fn shown_strip(&self) -> Option<(usize, Strip)> {
        let mut shown = self.rows.iter().skip(self.top).take(self.height);

        shown.find_map(|row| Some((row.block, row.strip?)))
    }

    fn move_strip(&mut self, block: usize, start: usize) {
        let before = self.strips.insert(block, start).unwrap_or(0);

        if before != start {
            self.stale.insert(block);
        }
    }

    fn scroll_down(&mut self, count: usize) {
        self.scroll_to(self.top + count);
    }

    fn scroll_up(&mut self, count: usize) {
        self.scroll_to(self.top.saturating_sub(count));
    }

    fn scroll_to(&mut self, top: usize) {
        self.top = top.min(self.last_top());
        self.place = Place::at(self.top, &self.rows);
    }
}

fn give_up(job: &Job, blocks: &[Block]) {
    match job {
        Job::Color(block) => {
            if let Content::Code(code) = &blocks[*block].content {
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

fn cell_ratio() -> f64 {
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

fn hint_text(hints: &[&str], room: usize) -> Option<String> {
    let (optional, kept) = hints.split_at(hints.len().saturating_sub(HINTS_KEPT));

    (0..=optional.len()).rev().find_map(|count| {
        let shown = [&optional[..count], kept].concat();
        let text = format!(" {} ", shown.join("  "));

        (text::text_cols(&text) <= room).then_some(text)
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, thread};

    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::markdown::blocks;

    fn new_view(name: &str, blocks: Vec<Block>) -> View<'_> {
        View::new(name, blocks, "".as_ref(), Album::new(false), false)
    }

    fn draw(view: &mut View, cols: u16, rows: u16) -> String {
        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| view.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn press(view: &mut View, keys: &str) {
        for key in keys.chars() {
            let after = view.on_key(KeyCode::Char(key).into());
            assert!(matches!(after, After::Nothing));
        }
    }

    #[test]
    fn keys_scroll_and_stop_at_both_ends() {
        let blocks = blocks("one\n\ntwo\n\nthree\n\nfour");
        let mut view = new_view("a.md", blocks);
        assert!(draw(&mut view, 40, 5).contains("one"));

        press(&mut view, "k");
        assert_eq!(view.top, 0);

        press(&mut view, "jj");
        assert!(draw(&mut view, 40, 5).contains("two"));

        press(&mut view, "Gj");
        assert_eq!(view.top, 4);
        assert!(draw(&mut view, 40, 5).contains(" 100% "));

        press(&mut view, "g");
        assert_eq!(view.top, 4);

        press(&mut view, "g");
        assert_eq!(view.top, 0);

        let after = view.on_key(KeyCode::Char('q').into());
        assert!(matches!(after, After::Quit));
    }

    #[test]
    fn a_picture_is_in_the_middle_of_the_pane() {
        let blocks = blocks("![](a.png)");
        let mut view = View::new("a.png", blocks, "".as_ref(), Album::new(false), true);

        let screen = draw(&mut view, 40, 7);
        let row = screen.lines().nth(3).expect("a row");

        assert!(row.contains("│            [image: a.png]            │"));
        assert!(screen.contains(" ? help  q quit "));
        assert!(!screen.contains("j/k"));

        press(&mut view, "jG");
        draw(&mut view, 3, 3);
    }

    #[test]
    fn a_large_diagram_moves_both_ways() {
        let steps: Vec<String> = (0..30).map(|nth| format!("a{nth} --> b{nth}")).collect();
        let source = format!("```mermaid\nflowchart LR\n{}\n```", steps.join("\n"));

        let blocks = blocks(&source);
        let mut view = View::new("a.mmd", blocks, "".as_ref(), Album::new(true), true);

        assert!(draw(&mut view, 36, 20).contains("j/k"));
        press(&mut view, "l");
        draw(&mut view, 36, 20);
        assert!(view.strips.values().any(|&start| start > 0));

        press(&mut view, "G");
        assert!(draw(&mut view, 36, 20).contains("‹ "));
        assert!(view.top > 0);
    }

    #[test]
    fn a_wide_diagram_is_in_the_middle_of_the_pane() {
        let blocks = blocks(
            "text\n\n```mermaid\nflowchart LR\nA --> B --> C --> D --> E --> F --> G --> H\n```",
        );
        let mut view = View::new("a.md", blocks, "".as_ref(), Album::new(true), false);

        let screen = draw(&mut view, 200, 30);
        let edge = screen
            .lines()
            .find(|line| line.contains('╮') && !line.contains("a.md"));
        let edge = edge.expect("a border").trim_matches('"');

        let cells: Vec<char> = edge.chars().collect();
        let left = cells
            .iter()
            .position(|&cell| cell == '╭')
            .expect("a left edge");
        let right = cells
            .iter()
            .rev()
            .position(|&cell| cell == '╮')
            .expect("a right edge");

        assert!(left < 50);
        assert!(left.abs_diff(right) <= 1);
    }

    #[test]
    fn a_strip_moves_without_moving_the_page() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        image::DynamicImage::new_rgb8(160, 64)
            .save(folder.path().join("a.png"))
            .expect("a saved picture");

        let row = "| ![](a.png) ".repeat(4);
        let head = "| x ".repeat(4);
        let line = "|---".repeat(4);
        let text = format!("top\n\n{head}|\n{line}|\n{row}|\n\n{}", "end\n\n".repeat(9));

        let blocks = blocks(&text);
        let mut view = View::new("a.md", blocks, folder.path(), Album::new(true), false);

        assert!(draw(&mut view, 52, 16).contains(" 1-2/4 ›"));
        press(&mut view, "jl");
        assert!(draw(&mut view, 52, 16).contains("‹ 2-3/4 ›"));
        assert_eq!(view.top, 1);

        press(&mut view, "llh");
        draw(&mut view, 52, 16);
        press(&mut view, "h");
        let screen = draw(&mut view, 52, 16);
        assert!(screen.contains("h/l sideways"));
        assert_eq!(view.top, 1);

        let wheel = |kind, modifiers| {
            Event::Mouse(MouseEvent {
                kind,
                column: 5,
                row: 5,
                modifiers,
            })
        };

        view.on_event(wheel(MouseEventKind::ScrollRight, KeyModifiers::NONE));
        assert_eq!(view.strips.values().copied().max(), Some(WHEEL_COLS));
        assert!(draw(&mut view, 52, 16).contains("‹ 2/4 ›"));

        for _ in 0..50 {
            view.on_event(wheel(MouseEventKind::ScrollDown, KeyModifiers::SHIFT));
        }
        assert!(draw(&mut view, 52, 16).contains("‹ 3-4/4"));
        assert_eq!(view.top, 1);

        view.on_event(wheel(MouseEventKind::ScrollDown, KeyModifiers::NONE));
        assert_eq!(view.top, 1 + WHEEL_ROWS);

        press(&mut view, "Gl");
        assert!(!draw(&mut view, 52, 16).contains("h/l pictures"));
    }

    #[test]
    fn find_jumps_while_typing_and_esc_goes_back() {
        let blocks = blocks(&format!(
            "top\n\n{}Needle one\n\nneedle two",
            "x\n\n".repeat(40)
        ));
        let mut view = new_view("a.md", blocks);
        draw(&mut view, 60, 12);

        press(&mut view, "jj/needleq");
        assert!(draw(&mut view, 60, 12).contains(" /needleq▏  no match "));
        assert_eq!(view.top, 2);

        view.on_key(KeyCode::Backspace.into());
        let screen = draw(&mut view, 60, 12);
        assert!(screen.contains("Needle one"));
        assert!(screen.contains(" /needle▏  1/2 "));

        view.on_key(KeyCode::Esc.into());
        assert_eq!(view.top, 2);
        assert!(!draw(&mut view, 60, 12).contains("/needle"));

        press(&mut view, "/Need");
        view.on_key(KeyCode::Enter.into());
        press(&mut view, "n");
        assert!(draw(&mut view, 60, 12).contains(" /Need  1/1 "));

        press(&mut view, "/");
        view.paste("two\n");
        assert!(draw(&mut view, 60, 12).contains(" /two▏  1/1 "));

        view.on_key(KeyCode::Esc.into());
        assert!(draw(&mut view, 60, 12).contains(" /Need  1/1 "));

        view.on_key(KeyCode::Esc.into());
        assert!(!draw(&mut view, 60, 12).contains("/Need"));
    }

    #[test]
    fn help_opens_scrolls_and_closes_without_quitting() {
        let blocks = blocks("text");
        let mut view = new_view("a.md", blocks);

        press(&mut view, "?");
        let screen = draw(&mut view, 60, 24);
        assert!(screen.contains(" keys "));
        assert!(screen.contains("next / previous match"));

        draw(&mut view, 60, 8);
        press(&mut view, "jjjjjjjjjjjjjjjj");
        assert!(draw(&mut view, 60, 8).contains("quit"));

        press(&mut view, "q");
        assert!(!draw(&mut view, 60, 24).contains(" keys "));
    }

    #[test]
    fn the_text_is_in_the_middle_of_a_wide_pane() {
        let line_in = |cols| {
            let screen = draw(&mut new_view("a.md", blocks("***")), cols, 3);
            let row = screen.lines().nth(1).expect("a row").trim_matches('"');
            let text = row.trim_matches('│');

            let left = text.len() - text.trim_start().len();
            let right = text.len() - text.trim_end().len();
            (left, text.trim().chars().count(), right)
        };

        assert_eq!(line_in(60), (1, 56, 1));
        assert_eq!(line_in(104), (1, 100, 1));
        assert_eq!(line_in(144), (21, 100, 21));
    }

    #[test]
    fn many_new_widths_never_move_the_page() {
        let blocks = blocks(&format!(
            "start\n\n- a{}\n\nend",
            " long item\n- b".repeat(40)
        ));
        let mut view = new_view("a.md", blocks);

        draw(&mut view, 60, 12);
        press(&mut view, "jjjjjjjjjjj");
        let before = draw(&mut view, 60, 12);

        for cols in (6..60).rev().chain(6..60) {
            draw(&mut view, cols, 12);
        }

        assert_eq!(draw(&mut view, 60, 12), before);
    }

    #[test]
    fn every_size_can_be_drawn() {
        let text = "# a title\n\nsome text ❤️\n\n- a";

        for (cols, rows) in [(1, 1), (2, 2), (4, 3), (5, 4), (300, 80)] {
            let mut view = new_view("a.md", blocks(text));
            draw(&mut view, cols, rows);
            press(&mut view, "jG");
            draw(&mut view, cols, rows);
            press(&mut view, "?jjj");
            draw(&mut view, cols, rows);
        }

        let mut empty = new_view("a.md", Vec::new());
        assert!(draw(&mut empty, 60, 5).contains("this file has no text to show"));
        press(&mut empty, "jGgg");
    }

    fn updated(view: &mut View) -> String {
        let started_at = Instant::now();
        let mut out = Vec::new();

        while view.workers.is_busy() || view.album.is_behind() || out.is_empty() {
            assert!(started_at.elapsed() < Duration::from_secs(20));

            view.update(&mut out).expect("an update");
            out.push(b'\n');
            thread::sleep(Duration::from_millis(1));
        }

        String::from_utf8(out).expect("escape codes are text")
    }

    #[test]
    fn pictures_are_loaded_while_the_page_is_shown() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        for name in ["a.png", "b.png"] {
            image::DynamicImage::new_rgb8(80, 32)
                .save(folder.path().join(name))
                .expect("a saved picture");
        }

        let far = "x\n\n".repeat(50);
        let blocks = blocks(&format!("top\n\n![](a.png)\n\n{far}![](b.png)"));
        let mut view = View::new("a.md", blocks, folder.path(), Album::new(true), false);
        view.resized(60, 20);

        view.update(&mut Vec::new()).expect("an update");
        assert!(!draw(&mut view, 60, 20).contains('\u{10eeee}'));

        assert_eq!(updated(&mut view).matches("a=t").count(), 1);
        assert!(draw(&mut view, 60, 20).contains('\u{10eeee}'));

        press(&mut view, "G");
        draw(&mut view, 60, 20);
        assert_eq!(updated(&mut view).matches("a=t").count(), 1);
        assert!(draw(&mut view, 60, 20).contains('\u{10eeee}'));

        view.resized(50, 20);
        assert!(!updated(&mut view).contains("a=t"));
    }

    #[test]
    fn a_picture_that_breaks_while_loading_becomes_its_text() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let whole = folder.path().join("whole.png");
        image::DynamicImage::new_rgb8(300, 200)
            .save(&whole)
            .expect("a saved picture");

        let bytes = fs::read(&whole).expect("a picture");
        fs::write(folder.path().join("cut.png"), &bytes[..bytes.len() / 2])
            .expect("a written file");

        let blocks = blocks("![](cut.png)\n\nend");
        let mut view = View::new("a.md", blocks, folder.path(), Album::new(true), false);
        view.resized(60, 20);
        assert!(!draw(&mut view, 60, 20).contains("[image: cut.png]"));

        updated(&mut view);
        assert!(draw(&mut view, 60, 20).contains("[image: cut.png]"));
    }

    #[test]
    fn what_is_finished_above_never_moves_the_page() {
        let diagram = "```mermaid\nflowchart TD\nA --> B --> C\n```\n\n".repeat(5);
        let code = "```rust\nlet a = 1;\n```\n\n".repeat(5);
        let blocks = blocks(&format!(
            "{}{diagram}{code}here\n\n{}",
            "x\n\n".repeat(20),
            "y\n\n".repeat(20)
        ));
        let mut view = View::new("a.md", blocks, "".as_ref(), Album::new(true), false);

        view.resized(60, 20);
        draw(&mut view, 60, 20);
        assert_eq!(view.unfinished.len(), 10);

        press(&mut view, "/here");
        view.on_key(KeyCode::Enter.into());
        for _ in 0..7 {
            press(&mut view, "j");
        }

        let before = draw(&mut view, 60, 20);
        let count = view.rows.len();
        updated(&mut view);

        assert!(view.unfinished.is_empty());
        assert!(view.rows.len() > count);

        let strip = |screen: &str| {
            screen
                .lines()
                .skip(1)
                .take(18)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(strip(&draw(&mut view, 60, 20)), strip(&before));
    }

    #[test]
    fn only_web_pictures_on_screen_are_wanted() {
        let far = "x\n\n".repeat(50);
        let source = format!(
            "![a](https://a.b/a.png) ![b](https://a.b/b.png)\n\n{far}![](https://a.b/c.png)"
        );
        let mut view = View::new(
            "a.md",
            blocks(&source),
            "".as_ref(),
            Album::new(true),
            false,
        );

        let screen = draw(&mut view, 80, 20);
        assert!(screen.contains("[image: a]  [image: b]"));
        assert!(screen.contains("i load pictures"));
        assert_eq!(view.fetches().len(), 2);

        for (job, found) in view.fetches().into_iter().zip([
            Found::Failed("not found".to_owned()),
            Found::Picture {
                size: (80, 32),
                fetched: Some(Vec::new()),
            },
        ]) {
            let Job::Fetch(block, source) = &job else {
                panic!("a picture from the web, not {job:?}");
            };

            assert_eq!(*block, 0);
            assert!(source.found.set(found).is_ok());
            view.keep(&job, Some(Done::Fetched));
        }

        let screen = draw(&mut view, 80, 20);
        assert!(screen.contains("[image: a] not found"));
        assert!(!screen.contains("[image: b]"));
        assert!(!screen.contains("i load pictures"));
        assert_eq!(view.wanted().shown.len(), 1);

        press(&mut view, "Gi");
        assert_eq!(view.fetches().len(), 1);
        assert!(view.has_web);

        let mut off = new_view("a.md", blocks(&source));
        assert!(!draw(&mut off, 80, 20).contains("i load pictures"));
        assert!(off.fetches().is_empty());
    }

    #[test]
    fn code_gets_its_colors_later() {
        let mut view = new_view("a.md", blocks("```rust\nlet a = 1;\n```"));
        view.resized(60, 20);
        draw(&mut view, 60, 20);
        assert_eq!(view.rows[1].content().len(), 1);

        updated(&mut view);
        assert!(view.rows[1].content().len() > 1);
    }
}
