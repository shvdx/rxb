use super::*;

use std::sync::mpsc::{Receiver, TryRecvError};

use ratatui::widgets::Clear;

use crate::diff::gh::{self, Checks, PrCommit, PrDetail, PrState, Run, Verdict};

const PULL_TABS: [(PullTab, &str); 3] = [
    (PullTab::Overview, "Overview"),
    (PullTab::Checks, "Checks"),
    (PullTab::Changes, "Changes"),
];
const NOTE_INDENT: usize = 2;
const COMMIT_ROWS_MAX: usize = 7;
const MESSAGE_ROWS_MIN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PullTab {
    Overview,
    Checks,
    Changes,
}

pub(super) struct Opened {
    number: u32,
    load: Option<Receiver<io::Result<(PrDetail, String)>>>,
    view: Option<PullView>,
    error: Option<String>,
    tab: usize,
    scroll: usize,
}

struct PullView {
    detail: PrDetail,
    screens: Vec<Option<Screen>>,
    blank: Screen,
    pick: usize,
    pick_top: usize,
    in_commits: bool,
    commit_load: Option<(usize, Receiver<io::Result<String>>)>,
    commit_error: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PullFlow {
    Close,
    Done,
    Screen,
}

impl Opened {
    pub(super) fn is_loading(&self) -> bool {
        let is_picking = self
            .view
            .as_ref()
            .is_some_and(|view| view.commit_load.is_some());

        self.load.is_some() || is_picking
    }

    pub(super) fn screen(&self) -> Option<&Screen> {
        let view = self.changes()?;

        Some(view.screens[view.pick].as_ref().unwrap_or(&view.blank))
    }

    pub(super) fn screen_mut(&mut self) -> Option<&mut Screen> {
        if PULL_TABS[self.tab].0 != PullTab::Changes {
            return None;
        }

        let view = self.view.as_mut()?;

        Some(match &mut view.screens[view.pick] {
            Some(screen) => screen,
            None => &mut view.blank,
        })
    }

    pub(super) fn in_commits(&self) -> bool {
        self.changes().is_some_and(|view| view.in_commits)
    }

    pub(super) fn pick_message(&self) -> Option<String> {
        let view = self.changes()?;

        if view.screens[view.pick].is_some() {
            return None;
        }

        assert!(view.pick > 0);

        let sha = &view.detail.commits[view.pick - 1].sha;

        Some(match &view.commit_error {
            Some(error) => error.clone(),
            None => format!("loading {sha}…"),
        })
    }

    fn changes(&self) -> Option<&PullView> {
        if PULL_TABS[self.tab].0 != PullTab::Changes {
            return None;
        }

        self.view.as_ref()
    }

    pub(super) fn reload(&mut self) {
        if self.load.is_none() {
            self.load = Some(gh::load_pr(diff::root(), self.number));
        }
    }
}

pub(super) fn open_pull(number: u32) -> Opened {
    assert!(number > 0);

    Opened {
        number,
        load: Some(gh::load_pr(diff::root(), number)),
        view: None,
        error: None,
        tab: 0,
        scroll: 0,
    }
}

pub(super) fn sync_pull(opened: &mut Opened) {
    if let Some(view) = opened.view.as_mut() {
        sync_commit(view);
    }

    let Some(receiver) = &opened.load else {
        return;
    };

    let loaded = match receiver.try_recv() {
        Ok(loaded) => loaded,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(io::Error::other("gh stopped")),
    };

    land_pull(opened, loaded);
}

fn land_pull(opened: &mut Opened, loaded: io::Result<(PrDetail, String)>) {
    opened.load = None;

    match loaded {
        Ok((detail, patch)) => {
            assert_eq!(detail.pr.number, opened.number);

            let commits = iter::repeat_with(|| None).take(detail.commits.len());
            let screens = iter::once(Some(patch_screen(&patch)))
                .chain(commits)
                .collect();

            opened.view = Some(PullView {
                detail,
                screens,
                blank: patch_screen(""),
                pick: 0,
                pick_top: 0,
                in_commits: true,
                commit_load: None,
                commit_error: None,
            });
            opened.error = None;
        }
        Err(err) => opened.error = Some(gh_failure(&err)),
    }
}

fn patch_screen(patch: &str) -> Screen {
    Screen::new(Patch::new(diff::parse(patch)))
}

fn sync_commit(view: &mut PullView) {
    let Some((pick, receiver)) = &view.commit_load else {
        return;
    };

    let pick = *pick;
    let loaded = match receiver.try_recv() {
        Ok(loaded) => loaded,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(io::Error::other("gh stopped")),
    };

    view.commit_load = None;

    match loaded {
        Ok(patch) => view.screens[pick] = Some(patch_screen(&patch)),
        Err(err) => view.commit_error = Some(gh_failure(&err)),
    }
}

pub(super) fn prepare_pull(opened: &mut Opened, width: usize, cap: usize) {
    let tab = opened.tab;
    let Some(view) = opened.view.as_mut() else {
        return;
    };

    if PULL_TABS[tab].0 != PullTab::Changes {
        return;
    }

    let mut lines = head_lines(view, tab, width);
    let rule = Line::styled("─".repeat(width), Style::new().fg(palette::tints().rule));
    let room = cap.saturating_sub(lines.len() + 2 + MESSAGE_ROWS_MIN);
    let rows = view.screens.len().min(room).min(COMMIT_ROWS_MAX);

    view.pick_top = kept_top(view.pick_top, view.pick, rows);
    lines.push(rule.clone());
    lines.extend(commit_rows(view, rows));

    if view.pick > 0 {
        let room = cap.saturating_sub(lines.len() + 1);
        let commit = &view.detail.commits[view.pick - 1];

        lines.push(rule);
        lines.extend(message_lines(commit, width, room));
    }

    let screen = match &mut view.screens[view.pick] {
        Some(screen) => screen,
        None => &mut view.blank,
    };

    screen.head = lines;
}

pub(super) fn draw_pick_message(frame: &mut Frame, area: Rect, head_rows: u16, message: String) {
    let below = Rect {
        y: area.y + head_rows,
        height: area.height.saturating_sub(head_rows),
        ..area
    };

    frame.render_widget(Clear, below);
    draw_message(frame, below, message);
}

pub(super) fn draw_pull(frame: &mut Frame, area: Rect, opened: &mut Opened) {
    let Some(view) = &opened.view else {
        let message = opened
            .error
            .clone()
            .unwrap_or_else(|| format!("loading #{}…", opened.number));

        draw_message(frame, area, message);
        return;
    };

    let lines = head_lines(view, opened.tab, area.width as usize);
    let head = Rect {
        height: (lines.len() as u16 + 1).min(area.height),
        ..area
    };
    let page = Rect {
        y: head.bottom(),
        height: area.height - head.height,
        ..area
    };
    let tab = PULL_TABS[opened.tab].0;

    draw_head(frame, head, &lines);
    opened.scroll = draw_page(frame, page, view, tab, opened.scroll);
}

fn head_lines(view: &PullView, tab: usize, width: usize) -> Vec<Line<'static>> {
    assert!(tab < PULL_TABS.len());

    vec![
        pull_head(&view.detail, width),
        Line::raw(""),
        summary_line(view),
        Line::raw(""),
        tabs_line(tab_counts(&view.detail), tab),
    ]
}

fn tab_counts(detail: &PrDetail) -> [usize; 3] {
    [detail.notes.len(), detail.runs.len(), detail.commits.len()]
}

fn pull_head(detail: &PrDetail, width: usize) -> Line<'static> {
    let pr = &detail.pr;
    let muted = Style::new().fg(palette::tints().muted);
    let (state, color) = match (pr.state, pr.is_draft) {
        (PrState::Open, true) => ("draft", palette::tints().muted),
        (PrState::Open, false) => ("open", Color::Green),
        (PrState::Merged, _) => ("merged", Color::Magenta),
        (PrState::Closed, _) => ("closed", Color::Red),
    };

    let meta = vec![
        Span::styled(state, Style::new().fg(color)),
        Span::styled(" · ", muted),
        Span::styled(pr.author.clone(), Style::new().fg(Color::Blue)),
        Span::styled(" · ", muted),
        Span::styled(pr.branch.clone(), Style::new().fg(Color::Magenta)),
        Span::styled(" → ", muted),
        Span::styled(detail.base.clone(), Style::new().fg(Color::Magenta)),
        Span::styled(format!(" · {} ", pr.age), muted),
    ];
    let meta_cols: usize = meta.iter().map(Span::width).sum();
    let number = format!(" #{}  ", pr.number);
    let room = width.saturating_sub(number.width() + meta_cols + 1);
    let title = clip(&pr.title, room);
    let gap = room - title.width() + 1;

    let mut spans = vec![
        Span::styled(number, Style::new().fg(Color::Yellow)),
        Span::styled(title.to_owned(), Style::new().add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(gap)),
    ];

    spans.extend(meta);

    Line::from(spans)
}

fn summary_line(view: &PullView) -> Line<'static> {
    let detail = &view.detail;
    let muted = Style::new().fg(palette::tints().muted);
    let files = view.screens[0]
        .as_ref()
        .map_or(0, |screen| screen.patch.files.len());
    let commits = detail.commits.len();
    let checks: Vec<Checks> = detail.runs.iter().map(|run| run.checks).collect();

    let mut spans = vec![Span::raw(" ")];

    if let Some(verdict) = detail.review {
        spans.push(verdict_span(verdict));
        spans.push(Span::styled(" · ", muted));
    }

    spans.extend([
        Span::styled(
            format!("+{}", detail.additions),
            Style::new().fg(Color::Green),
        ),
        Span::raw(" "),
        Span::styled(
            format!("−{}", detail.deletions),
            Style::new().fg(Color::Red),
        ),
        Span::styled(format!(" · {files} files · {commits} commits · "), muted),
    ]);
    spans.extend(checks_line(&checks).spans);

    Line::from(spans)
}

fn tabs_line(counts: [usize; 3], active: usize) -> Line<'static> {
    let (bg, text) = palette::tints().tab_bands[PRS_BAND];
    let muted = Style::new().fg(palette::tints().muted);

    let mut spans = vec![Span::raw(" ")];

    for (k, (&(_, name), count)) in PULL_TABS.iter().zip(counts).enumerate() {
        let count = format!(" {count}");

        if k == active {
            let style = Style::new().fg(text).bg(bg).add_modifier(Modifier::BOLD);

            spans.push(Span::styled(format!(" {name}{count} "), style));
        } else {
            spans.push(Span::raw(format!(" {name}")));
            spans.push(Span::styled(format!("{count} "), muted));
        }

        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

fn draw_page(frame: &mut Frame, area: Rect, view: &PullView, tab: PullTab, top: usize) -> usize {
    let width = (area.width as usize).saturating_sub(1);
    let lines = match tab {
        PullTab::Overview => overview_lines(&view.detail, width),
        PullTab::Checks => runs_lines(&view.detail.runs),
        PullTab::Changes => unreachable!("changes draw through the screen"),
    };

    if lines.is_empty() {
        draw_message(frame, area, empty_page(tab).to_owned());
        return 0;
    }

    let top = top.min(lines.len().saturating_sub(area.height as usize));
    let text = Rect {
        x: area.x + 1,
        width: width as u16,
        ..area
    };

    for (y, line) in (text.y..text.bottom()).zip(lines.into_iter().skip(top)) {
        frame.render_widget(line, row_rect(text, y));
    }

    top
}

fn empty_page(tab: PullTab) -> &'static str {
    match tab {
        PullTab::Overview => "no description",
        PullTab::Checks => "no checks",
        PullTab::Changes => "no commits",
    }
}

fn overview_lines(detail: &PrDetail, width: usize) -> Vec<Line<'static>> {
    let muted = Style::new().fg(palette::tints().muted);

    let mut lines = Vec::new();

    if !detail.labels.is_empty() {
        let labels = detail.labels.join(" · ");

        lines.push(Line::from(Span::styled(
            labels,
            Style::new().fg(Color::Cyan),
        )));
    }

    lines.push(Line::from(Span::styled(detail.url.clone(), muted)));
    lines.push(Line::raw(""));

    if detail.body.is_empty() {
        lines.push(Line::from(Span::styled("no description", muted)));
    }

    lines.extend(word_wrap(&detail.body, width).into_iter().map(Line::raw));

    if !detail.notes.is_empty() {
        let bold = Style::new().add_modifier(Modifier::BOLD);

        lines.push(Line::raw(""));
        lines.push(Line::from(Span::styled("Conversation", bold)));
        lines.push(Line::raw(""));
        lines.extend(notes_lines(detail, width));
    }

    lines
}

fn verdict_span(verdict: Verdict) -> Span<'static> {
    let (text, color) = match verdict {
        Verdict::Approved => ("approved", Color::Green),
        Verdict::ChangesRequested => ("changes requested", Color::Red),
        Verdict::Commented => ("commented", Color::Reset),
        Verdict::Dismissed => ("dismissed", palette::tints().muted),
        Verdict::Pending => ("pending review", Color::Yellow),
        Verdict::Required => ("review required", Color::Yellow),
    };

    Span::styled(text, Style::new().fg(color))
}

fn checks_line(checks: &[Checks]) -> Line<'static> {
    let muted = Style::new().fg(palette::tints().muted);

    if checks.is_empty() {
        return Line::from(Span::styled("no checks", muted));
    }

    let tally = |wanted: Checks| checks.iter().filter(|&&checks| checks == wanted).count();
    let parts = [
        (Checks::Passed, "passed"),
        (Checks::Pending, "running"),
        (Checks::Failed, "failed"),
    ];

    let mut spans = Vec::new();

    for (wanted, word) in parts {
        let count = tally(wanted);

        if count == 0 {
            continue;
        }

        if !spans.is_empty() {
            spans.push(Span::styled(" · ", muted));
        }

        spans.push(check_span(wanted));
        spans.push(Span::raw(format!(" {count} {word}")));
    }

    Line::from(spans)
}

fn notes_lines(detail: &PrDetail, width: usize) -> Vec<Line<'static>> {
    let muted = Style::new().fg(palette::tints().muted);
    let indent = " ".repeat(NOTE_INDENT);

    let mut lines = Vec::new();

    for note in &detail.notes {
        let mut head = vec![Span::styled(
            note.author.clone(),
            Style::new().fg(Color::Blue),
        )];

        if let Some(verdict) = note.verdict {
            head.push(Span::styled(" · ", muted));
            head.push(verdict_span(verdict));
        }

        head.push(Span::styled(format!(" · {}", note.age), muted));
        lines.push(Line::from(head));

        for row in word_wrap(&note.body, width.saturating_sub(NOTE_INDENT)) {
            lines.push(Line::raw(format!("{indent}{row}")));
        }

        lines.push(Line::raw(""));
    }

    lines
}

fn runs_lines(runs: &[Run]) -> Vec<Line<'static>> {
    let muted = Style::new().fg(palette::tints().muted);
    let name_cols = runs.iter().map(|run| run.name.width()).max().unwrap_or(0);

    let mut workflows: Vec<&str> = Vec::new();

    for run in runs {
        if !workflows.contains(&run.workflow.as_str()) {
            workflows.push(&run.workflow);
        }
    }

    let mut lines = Vec::new();

    for workflow in workflows {
        let title = if workflow.is_empty() {
            "status"
        } else {
            workflow
        };

        lines.push(Line::from(Span::styled(
            title.to_owned(),
            Style::new().add_modifier(Modifier::BOLD),
        )));

        for run in runs.iter().filter(|run| run.workflow == workflow) {
            let name = format!("{:<cols$}", run.name, cols = name_cols);
            let took = run_time(run);

            lines.push(Line::from(vec![
                Span::raw("  "),
                check_span(run.checks),
                Span::raw(format!(" {name}  ")),
                Span::styled(took, muted),
            ]));
        }

        lines.push(Line::raw(""));
    }

    lines
}

fn run_time(run: &Run) -> String {
    match (run.seconds, run.checks) {
        (Some(seconds), _) => duration_text(seconds),
        (None, Checks::Pending) => "running".to_owned(),
        (None, _) => String::new(),
    }
}

fn duration_text(seconds: u64) -> String {
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);

    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m {:02}s", seconds % 60),
        _ => format!("{hours}h {minutes:02}m"),
    }
}

fn commit_rows(view: &PullView, rows: usize) -> Vec<Line<'static>> {
    let commits = &view.detail.commits;
    let muted = Style::new().fg(palette::tints().muted);
    let select = Style::new().bg(palette::tints().select);
    let age_cols = commits
        .iter()
        .map(|commit| commit.age.width())
        .max()
        .unwrap_or(0);
    let author_cols = commits
        .iter()
        .map(|commit| commit.author.width())
        .max()
        .unwrap_or(0)
        .min(AUTHOR_COLS_MAX);
    let files = view.screens[0]
        .as_ref()
        .map_or(0, |screen| screen.patch.files.len());

    let shown = (0..view.screens.len()).skip(view.pick_top).take(rows);
    let mut lines = Vec::new();

    for k in shown {
        let marker = if k == view.pick { "▌" } else { " " };
        let mut spans = vec![
            Span::styled(marker, Style::new().fg(Color::Blue)),
            Span::raw(" "),
        ];

        if k == 0 {
            spans.push(Span::raw("all changes"));
            spans.push(Span::styled(format!("  {files} files"), muted));
        } else {
            let commit = &commits[k - 1];
            let age = format!("{:<cols$}", commit.age, cols = age_cols);
            let author = clip(&commit.author, author_cols);
            let author = format!("{author}{}", " ".repeat(author_cols - author.width()));

            spans.extend([
                Span::styled(commit.sha.clone(), Style::new().fg(Color::Yellow)),
                Span::raw("  "),
                Span::styled(age, muted),
                Span::raw("  "),
                Span::styled(author, Style::new().fg(Color::Blue)),
                Span::raw("  "),
                Span::raw(commit.headline.clone()),
            ]);
        }

        if k == view.pick {
            spans.extend(pick_note(view).map(|note| Span::styled(note, muted)));
        }

        let line = Line::from(spans);
        let is_cursor = view.in_commits && k == view.pick;

        lines.push(if is_cursor { line.style(select) } else { line });
    }

    lines
}

fn message_lines(commit: &PrCommit, width: usize, room: usize) -> Vec<Line<'static>> {
    let muted = Style::new().fg(palette::tints().muted);
    let cols = width.saturating_sub(1);
    let body: Vec<&str> = commit.body.lines().collect();
    let trailers = trailer_start(&body);
    let headline = clip(&commit.headline, cols).to_owned();

    let mut lines = vec![Line::styled(
        format!(" {headline}"),
        Style::new().add_modifier(Modifier::BOLD),
    )];

    if !body.is_empty() {
        lines.push(Line::raw(""));
    }

    for (k, line) in body.iter().enumerate() {
        let style = if k >= trailers { muted } else { Style::new() };

        if line.trim().is_empty() {
            lines.push(Line::raw(""));
        }

        for row in word_wrap(line, cols) {
            lines.push(Line::styled(format!(" {row}"), style));
        }
    }

    if lines.len() + 1 > room {
        lines.truncate(room.saturating_sub(2));
        lines.push(Line::styled(" …", muted));
    }

    lines.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(commit.sha.clone(), Style::new().fg(Color::Yellow)),
        Span::styled(" · ", muted),
        Span::styled(commit.author.clone(), Style::new().fg(Color::Blue)),
        Span::styled(format!(" · {} · {}", commit.date, commit.age), muted),
    ]));
    lines.truncate(room);

    lines
}

fn pick_note(view: &PullView) -> Option<String> {
    if let Some(error) = &view.commit_error {
        return Some(format!("  · {error}"));
    }

    let is_loading = view
        .commit_load
        .as_ref()
        .is_some_and(|(pick, _)| *pick == view.pick);

    is_loading.then(|| "  · loading…".to_owned())
}

fn word_wrap(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);

    let mut rows = Vec::new();

    for line in text.lines() {
        let line = line.trim_end_matches('\r').replace('\t', "    ");
        let words = line.trim_start();
        let indent = &line[..line.len() - words.len()];

        let mut row = indent.to_owned();

        for word in words.split(' ') {
            let has_text = row.len() > indent.len();
            let gap = usize::from(has_text);

            if has_text && row.width() + gap + word.width() > cols {
                rows.push(mem::replace(&mut row, indent.to_owned()));
            } else if has_text {
                row.push(' ');
            }

            row.push_str(word);

            while row.width() > cols {
                let head = clip(&row, cols).to_owned();

                row = row[head.len()..].to_owned();
                rows.push(head);
            }
        }

        rows.push(row);
    }

    assert!(rows.iter().all(|row| row.width() <= cols));

    rows
}

pub(super) fn pull_key(opened: &mut Opened, code: KeyCode) -> PullFlow {
    let Some(view) = opened.view.as_mut() else {
        return if code == KeyCode::Esc {
            PullFlow::Close
        } else {
            PullFlow::Done
        };
    };

    if let Some(tab) = tab_for(opened.tab, code) {
        opened.tab = tab;
        opened.scroll = 0;
        return PullFlow::Done;
    }

    match PULL_TABS[opened.tab].0 {
        PullTab::Changes => changes_key(view, code),
        _ if code == KeyCode::Esc => PullFlow::Close,
        _ => {
            opened.scroll = scrolled(opened.scroll, code);
            PullFlow::Done
        }
    }
}

fn tab_for(tab: usize, code: KeyCode) -> Option<usize> {
    let count = PULL_TABS.len();
    let next = match code {
        KeyCode::Char(digit @ '1'..='3') => digit as usize - '1' as usize,
        KeyCode::Char('h') | KeyCode::Left => (tab + count - 1) % count,
        KeyCode::Char('l') | KeyCode::Right => (tab + 1) % count,
        _ => return None,
    };

    assert!(next < count);

    Some(next)
}

fn changes_key(view: &mut PullView, code: KeyCode) -> PullFlow {
    if !view.in_commits {
        let screen = view.screens[view.pick].as_ref().unwrap_or(&view.blank);
        let is_back = code == KeyCode::Esc
            && screen.nav.focus == Focus::List
            && diff::find::query().is_empty();

        if is_back {
            view.in_commits = true;
            return PullFlow::Done;
        }

        return PullFlow::Screen;
    }

    match code {
        KeyCode::Esc => return PullFlow::Close,
        KeyCode::Enter => {
            view.in_commits = false;

            if let Some(screen) = view.screens[view.pick].as_mut() {
                screen.nav.focus = Focus::List;
            }
        }
        _ => {
            if let Some(pick) = moved(view.pick, view.screens.len(), code) {
                pick_commit(view, pick);
            }
        }
    }

    PullFlow::Done
}

fn pick_commit(view: &mut PullView, pick: usize) {
    assert!(pick < view.screens.len());

    view.pick = pick;
    view.commit_error = None;

    let is_loading = view.commit_load.as_ref().is_some_and(|(at, _)| *at == pick);

    if pick == 0 || view.screens[pick].is_some() || is_loading {
        return;
    }

    let oid = view.detail.commits[pick - 1].oid.clone();

    view.commit_load = Some((pick, gh::load_commit_diff(diff::root(), oid)));
}

fn scrolled(top: usize, code: KeyCode) -> usize {
    match code {
        KeyCode::Char('j') | KeyCode::Down => top.saturating_add(1),
        KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => 0,
        KeyCode::Char('G') | KeyCode::End => usize::MAX,
        _ => top,
    }
}

pub(super) fn pull_status(opened: &Opened, notice: Option<&str>) -> Line<'static> {
    let note = notice.map_or(String::new(), |notice| format!(" · {notice}"));
    let tab = PULL_TABS[opened.tab].1.to_lowercase();

    Line::from(format!(" #{} · {tab}{note} ", opened.number))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail(number: u32) -> PrDetail {
        PrDetail {
            pr: gh::Pr {
                number,
                title: "rxb: diff: PRs tab".to_owned(),
                author: "shvdx".to_owned(),
                state: PrState::Open,
                is_draft: false,
                branch: "diff/prs".to_owned(),
                age: "4 minutes ago".to_owned(),
                checks: Checks::Passed,
            },
            body: "The PRs tab.".to_owned(),
            base: "main".to_owned(),
            url: "https://github.com/o/r/pull/12".to_owned(),
            additions: 10,
            deletions: 2,
            review: Some(Verdict::Required),
            labels: Vec::new(),
            commits: Vec::new(),
            notes: Vec::new(),
            runs: Vec::new(),
        }
    }

    fn opened() -> Opened {
        Opened {
            number: 12,
            load: None,
            view: None,
            error: None,
            tab: 0,
            scroll: 0,
        }
    }

    fn run(workflow: &str, name: &str, checks: Checks, seconds: Option<u64>) -> Run {
        Run {
            workflow: workflow.to_owned(),
            name: name.to_owned(),
            checks,
            seconds,
        }
    }

    #[test]
    fn a_load_lands_into_the_view_or_an_error() {
        let mut opened = opened();
        let patch = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n";

        land_pull(&mut opened, Err(io::Error::other("no pull request\nmore")));

        assert_eq!(opened.error.as_deref(), Some("no pull request"));
        assert!(opened.view.is_none());

        land_pull(&mut opened, Ok((detail(12), patch.to_owned())));

        assert_eq!(opened.error, None);
        assert_eq!(
            opened.view.as_ref().map(|view| view.screens[0]
                .as_ref()
                .map(|screen| screen.patch.files.len())),
            Some(Some(1))
        );
        assert!(!opened.is_loading());
    }

    #[test]
    fn digits_and_h_l_switch_tabs_and_esc_closes() {
        let mut opened = opened();

        assert_eq!(pull_key(&mut opened, KeyCode::Char('3')), PullFlow::Done);
        assert_eq!(opened.tab, 0);

        land_pull(&mut opened, Ok((detail(12), String::new())));

        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(opened.scroll, 1);

        assert_eq!(pull_key(&mut opened, KeyCode::Char('3')), PullFlow::Done);
        assert_eq!((opened.tab, opened.scroll), (2, 0));

        assert_eq!(pull_key(&mut opened, KeyCode::Char('l')), PullFlow::Done);
        assert_eq!(opened.tab, 0);

        assert_eq!(pull_key(&mut opened, KeyCode::Char('h')), PullFlow::Done);
        assert_eq!(opened.tab, 2);

        assert_eq!(pull_key(&mut opened, KeyCode::Char('4')), PullFlow::Done);
        assert_eq!(opened.tab, 2);
        assert_eq!(pull_key(&mut opened, KeyCode::Esc), PullFlow::Close);
    }

    #[test]
    fn changes_walk_commits_files_and_back() {
        let mut opened = opened();
        let patch = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n";
        let mut detail = detail(12);

        detail.commits = vec![gh::PrCommit {
            oid: "45187eabffe5e45b82b6cdef52713e414ff56c1e".to_owned(),
            sha: "45187ea".to_owned(),
            headline: "drop flags".to_owned(),
            body: String::new(),
            author: "shvdx".to_owned(),
            date: "Sun 20 Dec 2026 16:23 UTC".to_owned(),
            age: "1 hour ago".to_owned(),
        }];
        land_pull(&mut opened, Ok((detail, patch.to_owned())));
        opened.tab = 2;

        let view = opened.view.as_mut().expect("view");

        view.screens[1] = Some(patch_screen(""));

        assert!(opened.in_commits());
        assert_eq!(
            opened.screen().map(|screen| screen.patch.files.len()),
            Some(1)
        );
        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(
            opened.screen().map(|screen| screen.patch.files.len()),
            Some(0)
        );
        assert!(!opened.is_loading());

        assert_eq!(opened.pick_message(), None);

        opened.view.as_mut().expect("view").screens[1] = None;
        opened.view.as_mut().expect("view").commit_error = Some("not found".to_owned());

        assert_eq!(opened.pick_message().as_deref(), Some("not found"));

        opened.view.as_mut().expect("view").commit_error = None;

        assert_eq!(opened.pick_message().as_deref(), Some("loading 45187ea…"));
        assert_eq!(pull_key(&mut opened, KeyCode::Char('k')), PullFlow::Done);
        assert_eq!(opened.pick_message(), None);
        assert_eq!(pull_key(&mut opened, KeyCode::Enter), PullFlow::Done);
        assert!(!opened.in_commits());
        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Screen);
        assert_eq!(pull_key(&mut opened, KeyCode::Char('l')), PullFlow::Done);
        assert_eq!(opened.tab, 0);
        assert_eq!(opened.screen().map(|screen| screen.patch.files.len()), None);

        opened.tab = 2;

        assert_eq!(pull_key(&mut opened, KeyCode::Esc), PullFlow::Done);
        assert!(opened.in_commits());
        assert_eq!(pull_key(&mut opened, KeyCode::Esc), PullFlow::Close);
    }

    #[test]
    fn a_commit_message_keeps_headline_and_meta_when_cut() {
        let commit = PrCommit {
            oid: "45187eab".to_owned(),
            sha: "45187ea".to_owned(),
            headline: "drop flags".to_owned(),
            body: "one\ntwo\nthree\n\nSigned-off-by: a <a@b>".to_owned(),
            author: "shvdx".to_owned(),
            date: "Sun 20 Dec 2026 16:23 UTC".to_owned(),
            age: "1 hour ago".to_owned(),
        };
        let text = |room: usize| -> Vec<String> {
            message_lines(&commit, 40, room)
                .iter()
                .map(Line::to_string)
                .collect()
        };
        let meta = " 45187ea · shvdx · Sun 20 Dec 2026 16:23 UTC · 1 hour ago";

        assert_eq!(text(20).len(), 8);
        assert_eq!(text(20)[6], " Signed-off-by: a <a@b>");
        assert_eq!(text(4), [" drop flags", "", " …", meta]);
        assert_eq!(text(2), [" …", meta]);
        assert_eq!(text(0).len(), 0);
    }

    #[test]
    fn the_tab_row_marks_the_active_tab_and_counts() {
        let line = tabs_line([0, 2, 3], 2).to_string();

        assert_eq!(line, "  Overview 0   Checks 2   Changes 3  ");
    }

    #[test]
    fn the_conversation_follows_the_body_in_the_overview() {
        let mut detail = detail(12);

        assert!(
            !overview_lines(&detail, 40)
                .iter()
                .any(|line| line.to_string() == "Conversation")
        );

        detail.notes = vec![gh::Note {
            author: "al".to_owned(),
            age: "1 hour ago".to_owned(),
            verdict: Some(Verdict::Approved),
            body: "ok".to_owned(),
            at: 0,
        }];

        let lines: Vec<String> = overview_lines(&detail, 40)
            .iter()
            .map(Line::to_string)
            .collect();
        let at = lines
            .iter()
            .position(|line| line == "Conversation")
            .expect("conversation");

        assert!(
            at > lines
                .iter()
                .position(|line| line == "The PRs tab.")
                .expect("body")
        );
    }

    #[test]
    fn the_head_keeps_the_meta_when_the_title_is_long() {
        let mut detail = detail(12);

        detail.pr.title = "a very long title ".repeat(10);

        let line = pull_head(&detail, 80).to_string();

        assert_eq!(line.width(), 80);
        assert!(line.starts_with(" #12  a very long"));
        assert!(line.ends_with("open · shvdx · diff/prs → main · 4 minutes ago "));
    }

    #[test]
    fn words_wrap_on_spaces_keep_indent_and_split_long_words() {
        let rows = word_wrap("one two three\r\n  - four five\n\nabcdefghij", 8);

        assert_eq!(
            rows,
            [
                "one two", "three", "  - four", "  five", "", "abcdefgh", "ij"
            ]
        );
    }

    #[test]
    fn runs_group_by_workflow_with_their_time() {
        let runs = [
            run("ci", "check (ubuntu)", Checks::Passed, Some(33)),
            run("", "deploy", Checks::Failed, None),
            run("ci", "check (macos)", Checks::Pending, None),
        ];
        let lines: Vec<String> = runs_lines(&runs).iter().map(Line::to_string).collect();

        assert_eq!(
            lines,
            [
                "ci",
                "  ✓ check (ubuntu)  33s",
                "  ◌ check (macos)   running",
                "",
                "status",
                "  ✗ deploy          ",
                "",
            ]
        );
    }

    #[test]
    fn durations_read_in_the_largest_units() {
        assert_eq!(duration_text(33), "33s");
        assert_eq!(duration_text(65), "1m 05s");
        assert_eq!(duration_text(3725), "1h 02m");
    }
}
