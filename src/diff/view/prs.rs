use super::*;

use std::sync::mpsc::{Receiver, TryRecvError};

use crate::diff::gh::{self, Checks, Pr, PrState};

const STATUSES: [(PrState, &str); 3] = [
    (PrState::Open, "Open"),
    (PrState::Merged, "Merged"),
    (PrState::Closed, "Closed"),
];
const PRS_BAND: usize = 2;
const BRANCH_COLS_MIN: usize = 4;

const _: () = assert!(matches!(TAGS[PRS_BAND].0, Tab::Prs));

#[derive(Debug, Clone, Copy)]
struct PullCols {
    number: usize,
    age: usize,
    author: usize,
}

pub(super) struct Pulls {
    prs: Vec<Pr>,
    status: PrState,
    author: Option<String>,
    at: usize,
    load: Load,
    error: Option<String>,
}

enum Load {
    Idle,
    Running(Receiver<io::Result<Vec<Pr>>>),
    Done,
}

impl Pulls {
    pub(super) fn new() -> Pulls {
        Pulls {
            prs: Vec::new(),
            status: PrState::Open,
            author: None,
            at: 0,
            load: Load::Idle,
            error: None,
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        matches!(self.load, Load::Running(_))
    }

    pub(super) fn reload(&mut self) {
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
}

pub(super) fn sync_pulls(pulls: &mut Pulls, tab: Tab) {
    match &pulls.load {
        Load::Idle if tab == Tab::Prs => pulls.load = Load::Running(gh::load(diff::root())),
        Load::Running(receiver) => match receiver.try_recv() {
            Ok(loaded) => land_pulls(pulls, loaded),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                land_pulls(pulls, Err(io::Error::other("gh stopped")));
            }
        },
        Load::Idle | Load::Done => {}
    }
}

fn land_pulls(pulls: &mut Pulls, loaded: io::Result<Vec<Pr>>) {
    pulls.load = Load::Done;

    match loaded {
        Ok(prs) => {
            pulls.prs = prs;
            pulls.error = None;
        }
        Err(err) => {
            let text = err.to_string();

            pulls.error = Some(text.lines().next().unwrap_or("gh failed").trim().to_owned());
        }
    }

    let has_author = |author: &String| pulls.prs.iter().any(|pr| pr.author == *author);

    if !pulls.author.as_ref().is_none_or(has_author) {
        pulls.author = None;
    }

    pulls.at = pulls.at.min(pulls.shown().len().saturating_sub(1));
}

pub(super) fn draw_pulls(frame: &mut Frame, area: Rect, pulls: &Pulls) {
    let authors = pulls.authors();
    let statuses = STATUSES
        .iter()
        .map(|&(state, name)| (name, count_of(&pulls.prs, state)));
    let widest = statuses
        .chain(authors.iter().copied())
        .map(|(name, count)| filter_cols(name, count))
        .max()
        .unwrap_or(0);
    let pane_cols = pane_width(widest, area.width as usize) as u16;
    let pane = Rect {
        width: pane_cols,
        ..area
    };
    let list = Rect {
        x: area.x + pane_cols,
        width: area.width.saturating_sub(pane_cols),
        ..area
    };

    draw_filters(frame, pane, pulls, &authors);
    draw_pull_rows(frame, list, pulls);
}

fn filter_cols(name: &str, count: usize) -> usize {
    name.width() + count.to_string().len() + 4
}

fn count_of(prs: &[Pr], state: PrState) -> usize {
    prs.iter().filter(|pr| pr.state == state).count()
}

fn draw_filters(frame: &mut Frame, area: Rect, pulls: &Pulls, authors: &[(&str, usize)]) {
    if area.width == 0 {
        return;
    }

    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(palette::tints().rule));
    let inner = block.inner(area);
    let statuses = Rect {
        height: (STATUSES.len() as u16).min(inner.height),
        ..inner
    };
    let below = Rect {
        y: statuses.bottom(),
        height: inner.height - statuses.height,
        ..inner
    };

    frame.render_widget(block, area);

    for (y, &(state, name)) in (statuses.y..statuses.bottom()).zip(&STATUSES) {
        let count = count_of(&pulls.prs, state);
        let row = row_rect(statuses, y);

        draw_filter_row(frame, row, name, count, state == pulls.status);
    }

    let band = palette::tints().tab_bands[PRS_BAND];
    let list = draw_band(frame, below, " Authors", band, true);
    let all_count = count_of(&pulls.prs, pulls.status);
    let all = ("All", all_count, pulls.author.is_none());
    let picked = |name: &str| pulls.author.as_deref() == Some(name);
    let rows = iter::once(all).chain(
        authors
            .iter()
            .map(|&(name, count)| (name, count, picked(name))),
    );

    for (y, (name, count, is_picked)) in (list.y..list.bottom()).zip(rows) {
        draw_filter_row(frame, row_rect(list, y), name, count, is_picked);
    }
}

fn draw_filter_row(frame: &mut Frame, area: Rect, name: &str, count: usize, is_picked: bool) {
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
    let count = Line::from(Span::styled(count, Style::new().fg(palette::tints().muted)));

    frame.render_widget(label, area);
    frame.render_widget(count.right_aligned(), area);
}

fn draw_pull_rows(frame: &mut Frame, area: Rect, pulls: &Pulls) {
    let shown = pulls.shown();

    if let Some(message) = pulls_message(pulls, shown.is_empty()) {
        let middle = row_rect(area, area.y + area.height / 2);
        let text = Line::styled(message, Style::new().fg(palette::tints().muted));

        frame.render_widget(text.centered(), middle.intersection(area));
        return;
    }

    let prs = shown.iter().map(|&k| &pulls.prs[k]);
    let cols = PullCols {
        number: prs
            .clone()
            .map(|pr| pr.number.to_string().len() + 1)
            .max()
            .unwrap_or(0),
        age: prs.clone().map(|pr| pr.age.len()).max().unwrap_or(0),
        author: prs
            .map(|pr| pr.author.width())
            .max()
            .unwrap_or(0)
            .min(AUTHOR_COLS_MAX),
    };
    let first = pulls
        .at
        .saturating_sub((area.height as usize).saturating_sub(1));

    for (y, (row, &k)) in (area.y..area.bottom()).zip(shown.iter().enumerate().skip(first)) {
        let rect = row_rect(area, y);
        let branch_rect = Rect {
            width: rect.width.saturating_sub(1),
            ..rect
        };
        let (line, branch) = pull_line(&pulls.prs[k], cols, area.width as usize);

        frame.render_widget(line, rect);
        frame.render_widget(branch.right_aligned(), branch_rect);

        if row == pulls.at {
            tint(frame, rect, palette::tints().select);
        }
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

    let name = STATUSES
        .iter()
        .find(|&&(state, _)| state == pulls.status)
        .expect("status listed")
        .1;

    Some(format!("no {} pull requests", name.to_lowercase()))
}

fn pull_line(pr: &Pr, cols: PullCols, width: usize) -> (Line<'static>, Line<'static>) {
    let number = format!("{:<cols$}", format!("#{}", pr.number), cols = cols.number);
    let age = format!("{:<cols$}", pr.age, cols = cols.age);
    let author = clip(&pr.author, cols.author);
    let author = format!("{author}{}", " ".repeat(cols.author - author.width()));
    let muted = Style::new().fg(palette::tints().muted);

    let mut spans = vec![
        Span::raw(" "),
        Span::styled(number, Style::new().fg(Color::Yellow)),
        Span::raw("  "),
        Span::styled(age, muted),
        Span::raw("  "),
        Span::styled(author, Style::new().fg(Color::Blue)),
        Span::raw("  "),
        check_span(pr.checks),
        Span::raw(" "),
    ];

    if pr.is_draft {
        spans.push(Span::styled("draft ", muted));
    }

    let used: usize = spans.iter().map(Span::width).sum();
    let room = width.saturating_sub(used + 1);
    let branch = clip(&pr.branch, room / 2);
    let branch = if branch.width() < BRANCH_COLS_MIN.min(pr.branch.width()) {
        ""
    } else {
        branch
    };
    let gap = if branch.is_empty() { 0 } else { 1 };

    spans.push(Span::raw(
        clip(&pr.title, room.saturating_sub(branch.width() + gap)).to_owned(),
    ));

    let branch = Line::from(Span::styled(
        branch.to_owned(),
        Style::new().fg(Color::Magenta),
    ));

    (Line::from(spans), branch)
}

fn check_span(checks: Checks) -> Span<'static> {
    match checks {
        Checks::None => Span::raw(" "),
        Checks::Passed => Span::styled("✓", Style::new().fg(Color::Green)),
        Checks::Pending => Span::styled("◌", Style::new().fg(Color::Yellow)),
        Checks::Failed => Span::styled("✗", Style::new().fg(Color::Red)),
    }
}

pub(super) fn pulls_status(pulls: &Pulls, notice: Option<&str>) -> Line<'static> {
    let note = notice.map_or(String::new(), |notice| format!(" · {notice}"));
    let count = pulls.shown().len();

    if count == 0 {
        return Line::from(format!(" no pull requests{note} "));
    }

    Line::from(format!(" pr {}/{count}{note} ", pulls.at + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u32, state: PrState, author: &str) -> Pr {
        Pr {
            number,
            title: format!("title {number}"),
            author: author.to_owned(),
            state,
            is_draft: false,
            branch: format!("branch/{number}"),
            age: "1 hour ago".to_owned(),
            checks: Checks::None,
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

    #[test]
    fn filters_pick_by_status_then_author() {
        let mut pulls = pulls();
        let numbers = |pulls: &Pulls| -> Vec<u32> {
            pulls.shown().iter().map(|&k| pulls.prs[k].number).collect()
        };

        assert_eq!(numbers(&pulls), [5, 3, 2]);

        pulls.author = Some("bo".to_owned());

        assert_eq!(numbers(&pulls), [5, 2]);

        pulls.status = PrState::Merged;

        assert_eq!(numbers(&pulls), [] as [u32; 0]);
    }

    #[test]
    fn authors_list_only_the_status_shown_most_first() {
        let mut pulls = pulls();

        assert_eq!(pulls.authors(), [("bo", 2), ("al", 1)]);

        pulls.status = PrState::Closed;

        assert_eq!(pulls.authors(), [("cy", 1)]);
    }

    #[test]
    fn a_load_keeps_the_cursor_and_author_in_range() {
        let mut pulls = pulls();

        pulls.at = 2;
        pulls.author = Some("gone".to_owned());
        land_pulls(&mut pulls, Ok(vec![pr(9, PrState::Open, "al")]));

        assert_eq!(pulls.author, None);
        assert_eq!(pulls.at, 0);
        assert!(!pulls.is_loading());

        land_pulls(
            &mut pulls,
            Err(io::Error::other("no git remotes\nsecond line")),
        );

        assert_eq!(pulls.error.as_deref(), Some("no git remotes"));
        assert_eq!(pulls.prs.len(), 1);
    }
}
