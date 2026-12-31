use super::*;

use std::sync::mpsc::Receiver;

use crate::gh::{self, Checks, LIST_MAX, LIST_PAGE, Pr, PrPage, PrState, ThreadAct};

const STATUSES: [(PrState, &str); 3] = [
    (PrState::Open, "Open"),
    (PrState::Merged, "Merged"),
    (PrState::Closed, "Closed"),
];
pub const PRS_BAND: usize = 2;
const RIGHT_COLS_MIN: usize = 4;

const _: () = assert!(matches!(TAGS[PRS_BAND].0, Tab::Prs));

pub struct Pulls {
    prs: Vec<Pr>,
    status: PrState,
    author: Option<String>,

    pub at: usize,
    top: usize,
    filter: usize,
    author_top: usize,
    side: Side,

    load: Load<PrPage>,
    totals: [u32; 3],
    cursors: [Option<String>; 3],
    error: Option<String>,

    opened: Option<Opened>,
    clicks: Vec<(Rect, PullSpot)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Filters,
    List,
}

pub enum Load<P> {
    Idle,
    Running(Receiver<io::Result<Vec<P>>>),
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullSpot {
    Filter(usize),
    Pull(usize),
    Tab(usize),
    Line(usize),
    Commit(usize),
}

pub struct FilterPane<'a> {
    pub rows: Vec<FilterRow<'a>>,
    pub status_count: usize,
    pub title: &'a str,

    pub band: (Color, Color),
    pub cursor: Option<usize>,
}

pub type FilterRow<'a> = (&'a str, String, bool);

#[derive(Debug, Clone, Copy)]
pub struct RowCols {
    number: usize,
    age: usize,
    author: usize,

    pub width: usize,
    pub is_narrow: bool,
}

impl RowCols {
    pub fn of<'a>(
        rows: impl Iterator<Item = (u32, &'a str, &'a str)>,
        width: u16,
        is_narrow: bool,
    ) -> RowCols {
        let mut cols = RowCols {
            number: 0,
            age: 0,
            author: 0,

            width: width.into(),
            is_narrow,
        };

        for (number, age, author) in rows {
            cols.number = cols.number.max(number.to_string().len() + 1);
            cols.age = cols.age.max(age.len());
            cols.author = cols.author.max(text_cols(author)).min(AUTHOR_COLS_MAX);
        }

        if is_narrow {
            let room = cols.width.saturating_sub(cols.number + 3);

            (cols.age, cols.author) = narrow_cols(cols.age, cols.author, room);
        }

        cols
    }
}

impl Pulls {
    pub fn new() -> Pulls {
        Pulls {
            prs: Vec::new(),
            status: PrState::Open,
            author: None,

            at: 0,
            top: 0,
            filter: 0,
            author_top: 0,
            side: Side::Filters,

            load: Load::Idle,
            totals: [0; 3],
            cursors: [None, None, None],
            error: None,

            opened: None,
            clicks: Vec::new(),
        }
    }

    fn has_more(&self) -> bool {
        let k = status_index(self.status);
        let loaded = count_of(&self.prs, self.status);

        self.cursors[k].is_some() && loaded < LIST_MAX as usize
    }

    fn row_count(&self) -> usize {
        self.shown().len() + usize::from(self.has_more())
    }

    fn load_more(&mut self) {
        if self.is_loading() {
            return;
        }

        let cursor = self.cursors[status_index(self.status)].clone();

        assert!(cursor.is_some());

        self.load = Load::Running(gh::load(diff::root(), vec![(self.status, cursor)]));
    }

    pub fn start_in_list(&mut self) {
        self.side = Side::List;
    }

    pub fn mark_clicks(&mut self, area: Rect) {
        self.clicks = self
            .opened
            .as_ref()
            .map_or_else(Vec::new, |opened| pull_clicks(opened, area));
    }

    pub fn open(&mut self, number: u32) {
        assert!(number > 0);

        self.opened = Some(open_pull(number));
    }

    pub fn is_loading(&self) -> bool {
        let is_opening = self.opened.as_ref().is_some_and(Opened::is_loading);

        matches!(self.load, Load::Running(_)) || is_opening
    }

    pub fn busy(&self) -> Option<&'static str> {
        if let Some(busy) = self.opened.as_ref().and_then(Opened::busy) {
            return Some(busy);
        }

        matches!(self.load, Load::Running(_)).then_some("loading")
    }

    pub fn sending(&self) -> Option<&'static str> {
        self.opened.as_ref()?.sending()
    }

    pub fn is_asking(&self) -> bool {
        self.opened.as_ref().is_some_and(Opened::is_asking)
    }

    pub fn is_open(&self) -> bool {
        self.opened.is_some()
    }

    pub fn screen(&self) -> Option<&Screen> {
        self.opened.as_ref()?.screen()
    }

    pub fn screen_mut(&mut self) -> Option<&mut Screen> {
        self.opened.as_mut()?.screen_mut()
    }

    pub fn head_texts(&self, width: usize, head_rows: usize) -> Option<(HeadTexts, usize)> {
        self.opened.as_ref()?.head_texts(width, head_rows)
    }

    pub fn text(&mut self) -> Option<(&mut OverviewPage, &mut OverviewNav)> {
        self.opened.as_mut()?.text()
    }

    pub fn leave_commits(&mut self) {
        if let Some(opened) = &mut self.opened {
            opened.leave_commits();
        }
    }

    pub fn in_commits(&self) -> bool {
        self.opened.as_ref().is_some_and(Opened::in_commits)
    }

    pub fn on_checks(&self) -> bool {
        self.opened.as_ref().is_some_and(Opened::on_checks)
    }

    pub fn pick_message(&self) -> Option<String> {
        self.opened.as_ref()?.pick_message()
    }

    pub fn prepare(&mut self, width: usize, height: usize, is_short: bool) {
        if let Some(opened) = self.opened.as_mut() {
            prepare_pull(opened, width, height, is_short);
        }
    }

    pub fn reload(&mut self) {
        if let Some(opened) = self.opened.as_mut() {
            opened.reload();
            return;
        }

        if !self.is_loading() {
            self.load = Load::Idle;
        }
    }

    fn shown(&self) -> Vec<usize> {
        let is_shown = |pr: &Pr| {
            pr.state == self.status
                && self
                    .author
                    .as_ref()
                    .is_none_or(|author| *author == pr.author)
        };

        (0..self.prs.len())
            .filter(|&k| is_shown(&self.prs[k]))
            .collect()
    }

    fn authors(&self) -> Vec<(&str, usize)> {
        let mut authors: Vec<(&str, usize)> = Vec::new();

        for pr in self.prs.iter().filter(|pr| pr.state == self.status) {
            match authors.iter_mut().find(|(name, _)| *name == pr.author) {
                Some((_, count)) => *count += 1,
                None => authors.push((&pr.author, 1)),
            }
        }

        authors.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));

        authors
    }

    fn filter_count(&self) -> usize {
        STATUSES.len() + 1 + self.authors().len()
    }
}

pub fn sync_pulls(pulls: &mut Pulls, tab: Tab) -> Option<Synced> {
    let mut listed = None;

    match &pulls.load {
        Load::Idle if tab == Tab::Prs => {
            let wanted = STATUSES.iter().map(|&(state, _)| (state, None)).collect();

            pulls.load = Load::Running(gh::load(diff::root(), wanted));
        }
        Load::Running(receiver) => {
            if let Some(loaded) = gh::answer(receiver) {
                listed = land_pulls(pulls, loaded);
            }
        }
        Load::Idle | Load::Done => {}
    }

    let synced = pulls.opened.as_mut().and_then(sync_pull).or(listed);
    let finished = pulls.opened.as_mut().is_some_and(Opened::take_finished);

    if finished {
        pulls.load = Load::Idle;
    }

    synced
}

fn land_pulls(pulls: &mut Pulls, loaded: io::Result<Vec<PrPage>>) -> Option<Synced> {
    pulls.load = Load::Done;

    let notice = match loaded {
        Ok(pages) => {
            for page in pages {
                let k = status_index(page.state);

                if page.is_first {
                    pulls.prs.retain(|pr| pr.state != page.state);
                }

                pulls.totals[k] = page.total;
                pulls.cursors[k] = page.next;
                pulls.prs.extend(page.prs);
            }

            pulls.error = None;
            None
        }
        Err(err) if pulls.prs.is_empty() => {
            pulls.error = Some(gh_failure(&err));
            None
        }
        Err(err) => Some(Synced::Notice(format!(
            "pull requests not loaded: {}",
            gh_failure(&err)
        ))),
    };

    let has_author = |author: &String| pulls.prs.iter().any(|pr| pr.author == *author);

    if !pulls.author.as_ref().is_none_or(has_author) {
        pulls.author = None;
    }

    if pulls.author.is_none() && pulls.filter > STATUSES.len() {
        pulls.filter = STATUSES.len();
    }

    pulls.filter = pulls.filter.min(pulls.filter_count() - 1);
    pulls.at = pulls.at.min(pulls.row_count().saturating_sub(1));

    notice
}

fn status_index(state: PrState) -> usize {
    STATUSES
        .iter()
        .position(|&(listed, _)| listed == state)
        .expect("every state is listed")
}

pub fn gh_failure(err: &io::Error) -> String {
    let text = err.to_string();

    text.lines().next().unwrap_or("gh failed").trim().to_owned()
}

pub fn draw_pulls_popup(frame: &mut Frame, area: Rect, pulls: &Pulls) {
    if let Some(opened) = &pulls.opened {
        draw_pull_popup(frame, area, opened);
    }
}

pub fn draw_pulls(frame: &mut Frame, area: Rect, pulls: &mut Pulls, find: &str) {
    if let Some(opened) = pulls.opened.as_mut() {
        draw_pull(frame, area, opened);
        pulls.mark_clicks(area);
        return;
    }

    let authors = pulls.authors();
    let filters = FilterPane {
        rows: filter_rows(pulls, &authors),
        status_count: STATUSES.len(),
        title: " Authors",

        band: palette::tints().tab_bands[PRS_BAND],
        cursor: (pulls.side == Side::Filters).then_some(pulls.filter),
    };
    let (pane, list) = split_filters(area, &filters);

    let mut author_top = pulls.author_top;
    let filters = draw_filters(frame, pane, &filters, &mut author_top);
    let rows = draw_pull_rows(frame, list, pulls, find);

    pulls.author_top = author_top;
    pulls.clicks = filters
        .into_iter()
        .map(|(rect, k)| (rect, PullSpot::Filter(k)))
        .chain(rows.into_iter().map(|(rect, k)| (rect, PullSpot::Pull(k))))
        .collect();
}

fn status_count(pulls: &Pulls, state: PrState) -> String {
    let loaded = count_of(&pulls.prs, state);
    let total = pulls.totals[status_index(state)] as usize;

    loaded.max(total).to_string()
}

fn count_of(prs: &[Pr], state: PrState) -> usize {
    prs.iter().filter(|pr| pr.state == state).count()
}

pub fn split_filters(area: Rect, filters: &FilterPane) -> (Rect, Rect) {
    let widest = filters
        .rows
        .iter()
        .map(|(name, count, _)| name.width() + count.len() + 4)
        .max()
        .unwrap_or(0);

    let in_pane = filters.cursor.is_some();
    let pane_cols = pane_width(widest, area.width.into(), in_pane) as u16;
    let pane = Rect {
        width: pane_cols,
        ..area
    };
    let list = Rect {
        x: area.x + pane_cols,
        width: area.width.saturating_sub(pane_cols),
        ..area
    };

    (pane, list)
}

pub fn draw_filters(
    frame: &mut Frame,
    area: Rect,
    filters: &FilterPane,
    top: &mut usize,
) -> Vec<(Rect, usize)> {
    if area.width == 0 {
        return Vec::new();
    }

    let inner = draw_side(frame, area);
    let count = filters.status_count;
    let statuses = Rect {
        height: (count as u16).min(inner.height),
        ..inner
    };
    let below = Rect {
        y: statuses.bottom(),
        height: inner.height - statuses.height,
        ..inner
    };

    let (status_rows, rows) = filters.rows.split_at(count);
    let status_cursor = filters.cursor.filter(|&k| k < count);
    let cursor = filters.cursor.and_then(|k| k.checked_sub(count));

    let mut drawn = draw_filter_rows(frame, statuses, status_rows, status_cursor, &mut 0);
    let list = draw_band(frame, below, filters.title, filters.band, true);
    let listed = draw_filter_rows(frame, list, rows, cursor, top);

    drawn.extend(listed.into_iter().map(|(rect, k)| (rect, k + count)));

    drawn
}

fn filter_rows<'a>(pulls: &'a Pulls, authors: &[(&'a str, usize)]) -> Vec<FilterRow<'a>> {
    let statuses = STATUSES
        .iter()
        .map(|&(state, name)| (name, status_count(pulls, state), state == pulls.status));
    let all = (
        "All",
        status_count(pulls, pulls.status),
        pulls.author.is_none(),
    );
    let picked = |name: &str| pulls.author.as_deref() == Some(name);
    let authors = authors
        .iter()
        .map(|&(name, count)| (name, count.to_string(), picked(name)));

    let rows: Vec<FilterRow> = statuses.chain(iter::once(all)).chain(authors).collect();

    assert_eq!(rows.len(), pulls.filter_count());

    rows
}

fn draw_filter_rows(
    frame: &mut Frame,
    area: Rect,
    rows: &[FilterRow],
    cursor: Option<usize>,
    top: &mut usize,
) -> Vec<(Rect, usize)> {
    *top = settled_top(*top, cursor, rows.len(), area.height);

    let select = palette::tints().select;
    let shown = rows.iter().enumerate().skip(*top);

    let mut drawn = Vec::new();

    for (y, (k, (name, count, is_picked))) in (area.y..area.bottom()).zip(shown) {
        let row = row_rect(area, y);

        draw_filter_row(frame, row, name, count, *is_picked);
        drawn.push((row, k));

        if cursor == Some(k) {
            tint(frame, row, select);
        }
    }

    drawn
}

fn draw_filter_row(frame: &mut Frame, area: Rect, name: &str, count: &str, is_picked: bool) {
    let count = format!("{count} ");
    let room = (area.width as usize).saturating_sub(count.len() + 3);
    let marker = if is_picked { "▌" } else { " " };
    let style = if is_picked {
        Style::new().fg(Color::Blue)
    } else {
        Style::new()
    };

    let label = Line::from(vec![
        Span::styled(marker, Style::new().fg(Color::Blue)),
        Span::raw(" "),
        Span::styled(clip(name, room).to_owned(), style),
    ]);
    let count = Line::from(Span::styled(count, palette::muted()));

    frame.render_widget(label, area);
    frame.render_widget(count.right_aligned(), area);
}

fn draw_pull_rows(frame: &mut Frame, area: Rect, pulls: &Pulls, find: &str) -> Vec<(Rect, usize)> {
    if area.width == 0 {
        return Vec::new();
    }

    let shown = pulls.shown();

    if let Some(message) = pulls_message(pulls, shown.is_empty()) {
        draw_message(frame, area, message);
        return Vec::new();
    }

    let prs = shown.iter().map(|&k| &pulls.prs[k]);
    let cols = RowCols::of(
        prs.clone()
            .map(|pr| (pr.number, pr.age.as_str(), pr.author.as_str())),
        area.width,
        in_narrow(frame),
    );

    let first = kept_top(pulls.top, pulls.at, area.height as usize);
    let cursor = (pulls.side == Side::List).then_some(pulls.at);
    let more = pulls
        .has_more()
        .then(|| (more_line(pulls), Line::default()));
    let rows = prs.map(|pr| pull_line(pr, cols, find)).chain(more);

    draw_list_rows(frame, area, rows, first, cursor)
}

pub fn draw_list_rows(
    frame: &mut Frame,
    area: Rect,
    rows: impl Iterator<Item = (Line<'static>, Line<'static>)>,
    first: usize,
    cursor: Option<usize>,
) -> Vec<(Rect, usize)> {
    let mut drawn = Vec::new();

    for (y, (row, (line, right))) in (area.y..area.bottom()).zip(rows.enumerate().skip(first)) {
        let rect = row_rect(area, y);
        let right_rect = Rect {
            width: rect.width.saturating_sub(1),
            ..rect
        };

        frame.render_widget(line, rect);
        frame.render_widget(right.right_aligned(), right_rect);

        if cursor == Some(row) {
            tint(frame, rect, palette::tints().select);
        }

        drawn.push((rect, row));
    }

    drawn
}

pub fn kept_top(top: usize, at: usize, height: usize) -> usize {
    top.min(at).max((at + 1).saturating_sub(height))
}

fn more_line(pulls: &Pulls) -> Line<'static> {
    let loaded = count_of(&pulls.prs, pulls.status);
    let total = status_count(pulls, pulls.status);

    loaded_line(loaded, &total, pulls.is_loading())
}

pub fn loaded_line(loaded: usize, total: &str, is_loading: bool) -> Line<'static> {
    let text = if is_loading {
        format!(" ── {loaded} of {total} loaded · loading {LIST_PAGE} more… ──")
    } else {
        format!(" ── {loaded} of {total} loaded · enter loads {LIST_PAGE} more ──")
    };

    Line::styled(text, palette::muted())
}

pub fn draw_message(frame: &mut Frame, area: Rect, message: String) {
    let rows = word_wrap(&message, area.width.saturating_sub(2) as usize);
    let top = area.y + (area.height / 2).saturating_sub(rows.len() as u16 / 2);

    for (y, row) in (top..area.bottom()).zip(rows) {
        let text = Line::styled(row, palette::muted());

        frame.render_widget(text.centered(), row_rect(area, y));
    }
}

fn pulls_message(pulls: &Pulls, is_empty: bool) -> Option<String> {
    if let Some(error) = &pulls.error {
        return Some(error.clone());
    }

    if !is_empty {
        return None;
    }

    if pulls.is_loading() || matches!(pulls.load, Load::Idle) {
        return Some("loading pull requests…".to_owned());
    }

    let name = STATUSES[status_index(pulls.status)].1.to_lowercase();

    Some(format!("no {name} pull requests"))
}

fn pull_line(pr: &Pr, cols: RowCols, find: &str) -> (Line<'static>, Line<'static>) {
    let mut spans = lead_spans(pr.number, &pr.age, &pr.author, cols, find);

    spans.extend([check_span(pr.checks), Span::raw(" ")]);

    if pr.is_draft {
        spans.push(Span::styled("draft ", palette::muted()));
    }

    titled_row(spans, &pr.title, (&pr.branch, Color::Magenta), cols, find)
}

pub fn lead_spans(
    number: u32,
    age: &str,
    author: &str,
    cols: RowCols,
    find: &str,
) -> Vec<Span<'static>> {
    let number = format!("{:<cols$}", format!("#{number}"), cols = cols.number);
    let mut spans = vec![Span::raw(" ")];

    spans.extend(lit(&number, Style::new().fg(Color::Yellow), find));
    spans.push(Span::raw("  "));
    spans.extend(side_cols(age, author, (cols.age, cols.author), find));

    spans
}

pub fn titled_row(
    mut spans: Vec<Span<'static>>,
    title: &str,
    (right, color): (&str, Color),
    cols: RowCols,
    find: &str,
) -> (Line<'static>, Line<'static>) {
    let used: usize = spans.iter().map(Span::width).sum();
    let room = cols.width.saturating_sub(used + 1);

    let kept = if cols.is_narrow {
        let fits = title.width() + 1 + right.width() <= room;

        if fits { right } else { "" }
    } else {
        clip(right, room / 2)
    };
    let kept = if kept.width() < RIGHT_COLS_MIN.min(right.width()) {
        ""
    } else {
        kept
    };
    let gap = if kept.is_empty() { 0 } else { 1 };

    let title_cols = room.saturating_sub(kept.width() + gap);
    let title = fitted_text(title, title_cols, cols.is_narrow);

    spans.extend(lit(&title, Style::new(), find));

    let right = Line::from(lit(kept, Style::new().fg(color), find));

    (Line::from(spans), right)
}

pub fn check_span(checks: Checks) -> Span<'static> {
    match checks {
        Checks::None => Span::raw(" "),
        Checks::Passed => Span::styled("✓", Style::new().fg(Color::Green)),
        Checks::Pending => Span::styled("◌", Style::new().fg(Color::Yellow)),
        Checks::Failed => Span::styled("✗", Style::new().fg(Color::Red)),
    }
}

pub fn pulls_status(pulls: &Pulls, notice: Option<&str>) -> Line<'static> {
    if let Some(opened) = &pulls.opened {
        return pull_status(opened, notice);
    }

    let note = note_text(notice);
    let count = pulls.shown().len();

    if count == 0 {
        return Line::from(format!(" no pull requests{note} "));
    }

    if pulls.at < count {
        return Line::from(format!(" pr {}/{count}{note} ", pulls.at + 1));
    }

    let loaded = plural(count, "pull request");

    Line::from(format!(" {loaded} · load more{note} "))
}

pub fn prs_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    key: KeyEvent,
    height: usize,
) -> io::Result<bool> {
    if state.pulls.opened.is_some() {
        return opened_key(terminal, state, key);
    }

    if key.code == KeyCode::Char('/') && state.pulls.side == Side::List {
        open_prompt(state, Target::Pulls, state.work.nav);
        return Ok(true);
    }

    pulls_key(&mut state.pulls, key.code, height, &mut state.find);

    Ok(true)
}

fn opened_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    key: KeyEvent,
) -> io::Result<bool> {
    let opened = state.pulls.opened.as_mut().expect("a pull request is open");

    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return Ok(!opened.in_files());
    }

    if key.code == KeyCode::Esc && !state.find.is_empty() && opened.in_files() {
        return Ok(false);
    }

    match pull_key(opened, key.code) {
        PullFlow::Screen => return Ok(false),
        PullFlow::Done => {}
        PullFlow::Close if opened.sending().is_some() => {
            state.notice = Some("esc works once this is done".to_owned());
        }
        PullFlow::Close => state.pulls.opened = None,
        flow => match pull_effect(terminal, &mut state.events, opened, flow)? {
            Synced::Notice(text) => state.notice = Some(text),
            Synced::Failed { title, text } => show_failure(state, title, text)?,
        },
    }

    Ok(true)
}

fn pull_effect(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    opened: &mut Opened,
    flow: PullFlow,
) -> io::Result<Synced> {
    let written = if let Some(old) = opened.old_text(&flow) {
        edit_text(terminal, events, &old)?
    } else if let Some(template) = template_of(opened, &flow) {
        write_text(terminal, events, &template, "nothing sent")?
    } else {
        return Ok(effect_without_text(opened, flow));
    };

    Ok(match written {
        Written::Text(body) => effect_with_text(opened, flow, body),
        Written::Stopped(why) => why,
    })
}

fn template_of(opened: &Opened, flow: &PullFlow) -> Option<String> {
    match flow {
        PullFlow::Comment(_, template)
        | PullFlow::Reply(_, template)
        | PullFlow::Converse(template) => Some(template.clone()),
        PullFlow::Review(event) if opened.asks_summary(*event) => {
            Some(opened.review_template(*event))
        }
        _ => None,
    }
}

fn effect_with_text(opened: &mut Opened, flow: PullFlow, body: String) -> Synced {
    match flow {
        PullFlow::Review(event) => opened.send_review(event, &body),
        PullFlow::Reply(..) if body.is_empty() => Synced::Notice("reply discarded".to_owned()),
        _ if body.is_empty() => Synced::Notice("comment discarded".to_owned()),
        PullFlow::Reply(index, _) => match opened.act(index, ThreadAct::Reply(body.clone())) {
            Ok(notice) => Synced::Notice(notice),
            Err(err) => not_sent("reply not sent", &err, &body),
        },
        PullFlow::Converse(_) => Synced::Notice(opened.converse(body)),
        PullFlow::Edit(edit) => Synced::Notice(opened.edit(edit, body)),
        PullFlow::Redraft(index) => Synced::Notice(match opened.redraft(index, body) {
            Ok(()) => "pending comment changed".to_owned(),
            Err(err) => format!("pending comment changed here, not on disk: {err}"),
        }),
        PullFlow::Comment(span, _) => {
            let label = span_label(&span);

            Synced::Notice(match opened.add_draft(span, body) {
                Ok(count) => format!("pending comment on {label} · {count} pending"),
                Err(err) => failure(&err),
            })
        }
        _ => unreachable!("only these flows have a template"),
    }
}

fn effect_without_text(opened: &mut Opened, flow: PullFlow) -> Synced {
    match flow {
        PullFlow::Review(event) => opened.send_review(event, ""),
        PullFlow::Open(url) => Synced::Notice(opened_in_browser(&url)),
        PullFlow::Copy(link) => {
            Synced::Notice(copy(&link, "the link").unwrap_or_else(|err| failure(&err)))
        }
        PullFlow::Notice(text) => Synced::Notice(text),
        _ => unreachable!("opened_key and pull_key handle the other flows"),
    }
}

pub fn opened_in_browser(url: &str) -> String {
    match diff::open_url(url) {
        Ok(()) => "opened in the browser".to_owned(),
        Err(err) => format!("could not open the browser: {err}"),
    }
}

fn pulls_key(pulls: &mut Pulls, code: KeyCode, height: usize, find: &mut String) {
    match (pulls.side, code) {
        (Side::Filters, KeyCode::Char('l') | KeyCode::Right) => pulls.side = Side::List,
        (Side::Filters, KeyCode::Enter) => {
            pick_filter(pulls, pulls.filter);
            pulls.side = Side::List;
        }
        (_, KeyCode::Esc) if !find.is_empty() => find.clear(),
        (Side::List, KeyCode::Char('h') | KeyCode::Left | KeyCode::Esc) => {
            pulls.side = Side::Filters;
        }
        (Side::List, KeyCode::Enter) => match pulls.shown().get(pulls.at) {
            Some(&k) => pulls.opened = Some(open_pull(pulls.prs[k].number)),
            None if pulls.has_more() => pulls.load_more(),
            None => {}
        },
        (Side::List, KeyCode::Char(key @ ('n' | 'N'))) => {
            let shown = pulls.shown();
            let hit = |k: usize| pull_hit(&pulls.prs[shown[k]], find);

            if let Some(at) = step(shown.len(), pulls.at, key == 'n', hit) {
                pulls.at = at;
            }
        }
        (Side::Filters, code) => {
            if let Some(filter) = moved(pulls.filter, pulls.filter_count(), code) {
                pulls.filter = filter;
            }
        }
        (Side::List, code) => {
            if let Some(at) = moved(pulls.at, pulls.row_count(), code) {
                pulls.at = at;
            }
        }
    }

    pulls.top = kept_top(pulls.top, pulls.at, height);
}

pub fn moved(at: usize, count: usize, code: KeyCode) -> Option<usize> {
    if count == 0 {
        return None;
    }

    let last = count - 1;
    let target = match code {
        KeyCode::Char('j') | KeyCode::Down => (at + 1).min(last),
        KeyCode::Char('k') | KeyCode::Up => at.saturating_sub(1).min(last),
        KeyCode::Char('g') | KeyCode::Home => 0,
        KeyCode::Char('G') | KeyCode::End => last,
        _ => return None,
    };

    assert!(target < count);

    Some(target)
}

fn pick_filter(pulls: &mut Pulls, filter: usize) {
    assert!(filter < pulls.filter_count());

    pulls.filter = filter;
    pulls.at = 0;
    pulls.top = 0;

    if let Some(&(state, _)) = STATUSES.get(filter) {
        pulls.status = state;
        pulls.author_top = 0;

        let author = pulls.author.as_deref();
        let keeps =
            author.is_some_and(|author| pulls.authors().iter().any(|&(name, _)| name == author));

        if !keeps {
            pulls.author = None;
        }

        return;
    }

    let authors = pulls.authors();
    let author = (filter - STATUSES.len())
        .checked_sub(1)
        .map(|k| authors[k].0.to_owned());

    pulls.author = author;
}

fn pull_hit(pr: &Pr, query: &str) -> bool {
    let number = format!("#{}", pr.number);

    [number.as_str(), &pr.title, &pr.author, &pr.branch]
        .iter()
        .any(|text| !text::matches(text, query).is_empty())
}

pub fn pulls_mouse(state: &mut State, height: usize, event: MouseEvent) -> bool {
    let pulls = &mut state.pulls;

    if pulls.is_asking() {
        return true;
    }

    let at = Position::new(event.column, event.row);
    let Some(&(rect, spot)) = pulls
        .clicks
        .iter()
        .rev()
        .find(|(rect, _)| rect.contains(at))
    else {
        return false;
    };

    let wheel = match event.kind {
        MouseEventKind::ScrollDown => Some(true),
        MouseEventKind::ScrollUp => Some(false),
        MouseEventKind::Down(MouseButton::Left) => None,
        _ => return true,
    };

    let Some(opened) = pulls.opened.as_mut() else {
        list_mouse(pulls, spot, wheel, height, &mut state.find);
        return true;
    };

    if wheel.is_none()
        && let PullSpot::Line(line) = spot
        && opened.press_text(line, rect.x + 1, at)
    {
        return true;
    }

    let flow = pull_mouse(opened, spot, wheel);

    tell_clicked(state, flow);

    true
}

fn tell_clicked(state: &mut State, flow: PullFlow) {
    match flow {
        PullFlow::Notice(text) => state.notice = Some(text),
        PullFlow::Open(url) => state.notice = Some(opened_in_browser(&url)),
        _ => {}
    }
}

pub fn drag_pull_text(state: &mut State, event: MouseEvent) -> io::Result<()> {
    let opened = state.pulls.opened.as_mut().expect("its text is held");

    if let Some((page, nav)) = opened.text() {
        page.drag_to(nav, Position::new(event.column, event.row));
    }

    if event.kind == MouseEventKind::Up(MouseButton::Left) {
        let flow = opened.release_text()?;

        tell_clicked(state, flow);
    }

    Ok(())
}

fn list_mouse(
    pulls: &mut Pulls,
    spot: PullSpot,
    wheel: Option<bool>,
    height: usize,
    find: &mut String,
) {
    let side = match spot {
        PullSpot::Filter(_) => Side::Filters,
        _ => Side::List,
    };

    if let Some(down) = wheel {
        let step = if down {
            KeyCode::Char('j')
        } else {
            KeyCode::Char('k')
        };

        pulls.side = side;
        pulls_key(pulls, step, height, find);
        return;
    }

    match spot {
        PullSpot::Filter(k) => {
            pulls.side = Side::Filters;
            pulls.filter = k;
            pulls_key(pulls, KeyCode::Enter, height, find);
        }
        PullSpot::Pull(row) if pulls.side == Side::List && pulls.at == row => {
            pulls_key(pulls, KeyCode::Enter, height, find);
        }
        PullSpot::Pull(row) => {
            pulls.side = Side::List;
            pulls.at = row;
        }
        PullSpot::Tab(_) | PullSpot::Line(_) | PullSpot::Commit(_) => {}
    }
}

pub fn seek_pull(pulls: &mut Pulls, query: &str) {
    let shown = pulls.shown();
    let hit = |k: usize| pull_hit(&pulls.prs[shown[k]], query);

    if let Some(at) = seek_list(shown.len(), pulls.at, true, hit) {
        pulls.at = at;
    }
}

pub fn pull_count(pulls: &Pulls, query: &str) -> String {
    let shown = pulls.shown();

    tally(shown.len(), pulls.at, |k| {
        pull_hit(&pulls.prs[shown[k]], query)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u32, state: PrState, author: &str) -> Pr {
        Pr {
            number,
            title: format!("title {number}"),
            author: author.to_owned(),
            branch: format!("branch/{number}"),

            state,
            is_draft: false,
            checks: Checks::None,
            age: "1 hour ago".to_owned(),
        }
    }

    fn pulls() -> Pulls {
        let mut pulls = Pulls::new();

        pulls.prs = vec![
            pr(5, PrState::Open, "bo"),
            pr(4, PrState::Merged, "al"),
            pr(3, PrState::Open, "al"),
            pr(2, PrState::Open, "bo"),
            pr(1, PrState::Closed, "cy"),
        ];

        pulls
    }

    fn press(pulls: &mut Pulls, code: KeyCode, height: usize) {
        pulls_key(pulls, code, height, &mut String::new());
    }

    #[test]
    fn authors_list_only_the_status_shown_most_first() {
        let mut pulls = pulls();

        assert_eq!(pulls.authors(), [("bo", 2), ("al", 1)]);

        pulls.status = PrState::Closed;

        assert_eq!(pulls.authors(), [("cy", 1)]);
    }

    #[test]
    fn a_click_applies_a_filter_and_picks_a_row() {
        let mut pulls = pulls();

        list_mouse(
            &mut pulls,
            PullSpot::Filter(1),
            None,
            10,
            &mut String::new(),
        );

        assert_eq!(pulls.status, PrState::Merged);
        assert_eq!(pulls.side, Side::List);

        list_mouse(
            &mut pulls,
            PullSpot::Filter(0),
            None,
            10,
            &mut String::new(),
        );
        list_mouse(&mut pulls, PullSpot::Pull(2), None, 10, &mut String::new());

        assert_eq!((pulls.side, pulls.at), (Side::List, 2));
        assert!(pulls.opened.is_none());

        list_mouse(
            &mut pulls,
            PullSpot::Pull(2),
            Some(false),
            10,
            &mut String::new(),
        );
        list_mouse(
            &mut pulls,
            PullSpot::Filter(0),
            Some(true),
            10,
            &mut String::new(),
        );

        assert_eq!((pulls.side, pulls.at, pulls.filter), (Side::Filters, 1, 1));
        assert_eq!(pulls.status, PrState::Open);
    }

    #[test]
    fn a_page_replaces_or_extends_its_status_and_offers_more() {
        let mut pulls = pulls();
        let open = |numbers: std::ops::Range<u32>| -> Vec<Pr> {
            numbers.map(|n| pr(n, PrState::Open, "bo")).collect()
        };

        assert_eq!(
            land_pulls(
                &mut pulls,
                Ok(vec![page(PrState::Open, open(100..300), true)])
            ),
            None
        );
        assert_eq!(count_of(&pulls.prs, PrState::Open), 200);
        assert_eq!(count_of(&pulls.prs, PrState::Merged), 1);
        assert_eq!(status_count(&pulls, PrState::Open), "3450");
        assert_eq!(status_count(&pulls, PrState::Merged), "1");
        assert!(pulls.has_more());
        assert_eq!(pulls.row_count(), 201);

        pulls.side = Side::List;
        pulls.at = 199;
        press(&mut pulls, KeyCode::Char('j'), 10);

        assert_eq!(pulls.at, 200);

        land_pulls(
            &mut pulls,
            Ok(vec![page(PrState::Open, open(300..500), false)]),
        );

        assert_eq!(count_of(&pulls.prs, PrState::Open), 400);
        assert_eq!(pulls.at, 200);

        pulls.status = PrState::Merged;

        assert!(!pulls.has_more());

        pulls.status = PrState::Open;
        land_pulls(
            &mut pulls,
            Ok(vec![page(PrState::Open, open(0..LIST_MAX), true)]),
        );

        assert!(!pulls.has_more());
    }

    fn last_page(state: PrState, prs: Vec<Pr>) -> PrPage {
        PrPage {
            state,
            total: prs.len() as u32,
            prs,
            next: None,
            is_first: true,
        }
    }

    fn page(state: PrState, prs: Vec<Pr>, is_first: bool) -> PrPage {
        PrPage {
            state,
            prs,
            total: 3450,
            next: Some("Y3Vy".to_owned()),
            is_first,
        }
    }

    #[test]
    fn a_failed_reload_keeps_the_list_and_says_so() {
        let mut pulls = pulls();
        let failed = land_pulls(&mut pulls, Err(io::Error::other("HTTP 502\nmore")));

        assert_eq!(
            failed,
            Some(Synced::Notice(
                "pull requests not loaded: HTTP 502".to_owned()
            ))
        );
        assert_eq!(pulls.prs.len(), 5);
        assert!(pulls.error.is_none());

        let mut empty = Pulls::new();

        assert_eq!(land_pulls(&mut empty, Err(io::Error::other("no gh"))), None);
        assert_eq!(empty.error.as_deref(), Some("no gh"));
    }

    #[test]
    fn the_authors_keep_their_place() {
        let mut pulls = Pulls::new();

        pulls.prs = (10..40)
            .map(|k| pr(k, PrState::Open, &format!("al{k}")))
            .collect();

        let mut top = |filter: usize, side: Side| {
            (pulls.filter, pulls.side) = (filter, side);
            rendered(120, 15, |frame| {
                draw_pulls(frame, frame.area(), &mut pulls, "")
            });

            pulls.author_top
        };

        assert_eq!(top(3, Side::Filters), 0);
        assert_eq!(top(23, Side::Filters), 11);
        assert_eq!(top(20, Side::Filters), 11);
        assert_eq!(top(20, Side::List), 11);
        assert_eq!(top(0, Side::Filters), 11);
        assert_eq!(top(12, Side::Filters), 9);

        pick_filter(&mut pulls, 1);

        assert_eq!(pulls.author_top, 0);
    }

    #[test]
    fn moving_over_filters_waits_for_enter() {
        let mut pulls = pulls();
        let numbers = |pulls: &Pulls| -> Vec<u32> {
            pulls.shown().iter().map(|&k| pulls.prs[k].number).collect()
        };

        press(&mut pulls, KeyCode::Char('j'), 10);

        assert_eq!(pulls.filter, 1);
        assert_eq!(pulls.status, PrState::Open);
        assert_eq!(numbers(&pulls), [5, 3, 2]);

        press(&mut pulls, KeyCode::Enter, 10);

        assert_eq!(pulls.status, PrState::Merged);
        assert_eq!(pulls.side, Side::List);
        assert_eq!(numbers(&pulls), [4]);

        press(&mut pulls, KeyCode::Char('h'), 10);

        assert_eq!(pulls.side, Side::Filters);

        press(&mut pulls, KeyCode::Char('G'), 10);
        press(&mut pulls, KeyCode::Enter, 10);
        press(&mut pulls, KeyCode::Char('h'), 10);

        assert_eq!(pulls.filter, 4);
        assert_eq!(pulls.status, PrState::Merged);
        assert_eq!(pulls.author.as_deref(), Some("al"));
        assert_eq!(numbers(&pulls), [4]);

        press(&mut pulls, KeyCode::Char('g'), 10);
        press(&mut pulls, KeyCode::Enter, 10);
        press(&mut pulls, KeyCode::Char('h'), 10);

        assert_eq!(pulls.status, PrState::Open);
        assert_eq!(pulls.author.as_deref(), Some("al"));
        assert_eq!(numbers(&pulls), [3]);

        press(&mut pulls, KeyCode::Char('G'), 10);
        press(&mut pulls, KeyCode::Char('k'), 10);
        press(&mut pulls, KeyCode::Enter, 10);

        assert_eq!(pulls.author.as_deref(), Some("bo"));
        assert_eq!(numbers(&pulls), [5, 2]);
    }

    #[test]
    fn a_status_keeps_the_author_only_when_they_have_one_there() {
        let mut pulls = pulls();

        pick_filter(&mut pulls, 5);
        pick_filter(&mut pulls, 1);

        assert_eq!(pulls.author.as_deref(), Some("al"));

        pick_filter(&mut pulls, 2);

        assert_eq!(pulls.author, None);
    }

    #[test]
    fn the_list_moves_only_once_focused_and_keeps_the_cursor_shown() {
        let mut pulls = pulls();

        press(&mut pulls, KeyCode::Char('l'), 2);
        press(&mut pulls, KeyCode::Char('j'), 2);

        assert_eq!(pulls.side, Side::List);
        assert_eq!(pulls.status, PrState::Open);
        assert_eq!(pulls.at, 1);

        press(&mut pulls, KeyCode::Char('G'), 2);

        assert_eq!(pulls.at, 2);
        assert_eq!(pulls.top, 1);

        press(&mut pulls, KeyCode::Char('j'), 2);
        press(&mut pulls, KeyCode::Char('g'), 2);

        assert_eq!(pulls.at, 0);
        assert_eq!(pulls.top, 0);

        press(&mut pulls, KeyCode::Char('h'), 2);

        assert_eq!(pulls.side, Side::Filters);
    }

    #[test]
    fn only_the_branch_and_counts_carry_their_color() {
        let mut pulls = pulls();

        pulls.load = Load::Done;

        let buffer = rendered(120, 8, |frame| {
            draw_pulls(frame, frame.area(), &mut pulls, "")
        });
        let row = row_text(&buffer, 0);
        let at = |text: &str| row.find(text).expect("text on the row") as u16;

        assert_eq!(buffer[(at("title 5"), 0)].fg, Color::Reset);
        assert_eq!(buffer[(at("branch/5"), 0)].fg, Color::Magenta);
        assert_eq!(buffer[(at("Open"), 0)].fg, Color::Blue);
    }

    #[test]
    fn find_matches_number_title_author_and_branch() {
        let mut pulls = pulls();

        seek_pull(&mut pulls, "#3");

        assert_eq!(pulls.at, 1);
        assert_eq!(pull_count(&pulls, "#3"), "1/1");

        seek_pull(&mut pulls, "branch/2");

        assert_eq!(pulls.at, 2);

        pulls.at = 0;
        seek_pull(&mut pulls, "AL");

        assert_eq!(pulls.at, 0);
        assert_eq!(pull_count(&pulls, "al"), "0/1");
        assert_eq!(pull_count(&pulls, "nobody"), "no match");
    }

    #[test]
    fn n_steps_through_matches_in_the_list_only() {
        let mut pulls = pulls();
        let mut find = "bo".to_owned();

        pulls_key(&mut pulls, KeyCode::Char('n'), 10, &mut find);

        assert_eq!(pulls.at, 0);

        pulls.side = Side::List;
        pulls_key(&mut pulls, KeyCode::Char('n'), 10, &mut find);

        assert_eq!(pulls.at, 2);

        pulls_key(&mut pulls, KeyCode::Char('n'), 10, &mut find);

        assert_eq!(pulls.at, 0);

        pulls_key(&mut pulls, KeyCode::Char('N'), 10, &mut find);

        assert_eq!(pulls.at, 2);

        pulls_key(&mut pulls, KeyCode::Esc, 10, &mut find);

        assert_eq!(find, "");
        assert_eq!(pulls.side, Side::List);

        pulls_key(&mut pulls, KeyCode::Esc, 10, &mut find);

        assert_eq!(pulls.side, Side::Filters);
    }

    #[test]
    fn an_empty_list_ignores_moves() {
        assert_eq!(moved(0, 0, KeyCode::Char('j')), None);
        assert_eq!(moved(4, 3, KeyCode::Char('k')), Some(2));
        assert_eq!(moved(1, 3, KeyCode::Char('x')), None);
    }

    #[test]
    fn a_load_keeps_the_cursor_and_author_in_range() {
        let mut pulls = pulls();

        pulls.at = 2;
        pulls.filter = 5;
        pulls.author = Some("gone".to_owned());
        land_pulls(
            &mut pulls,
            Ok(vec![
                last_page(PrState::Open, vec![pr(9, PrState::Open, "al")]),
                last_page(PrState::Merged, Vec::new()),
                last_page(PrState::Closed, Vec::new()),
            ]),
        );

        assert_eq!(pulls.author, None);
        assert_eq!(pulls.filter, 3);
        assert_eq!(pulls.at, 0);
        assert!(!pulls.is_loading());

        pulls.prs.clear();
        land_pulls(
            &mut pulls,
            Err(io::Error::other("no git remotes\nsecond line")),
        );

        assert_eq!(pulls.error.as_deref(), Some("no git remotes"));
        assert!(pulls.prs.is_empty());
    }
}
