use super::*;

use crate::gh::{self, Issue, IssuePage, IssueState, LIST_MAX};

const STATUSES: [(IssueState, &str); 2] =
    [(IssueState::Open, "Open"), (IssueState::Closed, "Closed")];
const ISSUES_BAND: usize = 3;

const _: () = assert!(matches!(TAGS[ISSUES_BAND].0, Tab::Issues));

pub struct Issues {
    list: Vec<Issue>,
    status: IssueState,
    label: Option<String>,

    pub at: usize,
    top: usize,
    filter: usize,
    label_top: usize,
    side: Side,

    load: Load<IssuePage>,
    totals: [u32; 2],
    cursors: [Option<String>; 2],
    error: Option<String>,

    pub opened: Option<OpenIssue>,
    clicks: Vec<(Rect, IssueSpot)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IssueSpot {
    Filter(usize),
    Issue(usize),
    Line(usize),
}

impl Issues {
    pub fn new() -> Issues {
        Issues {
            list: Vec::new(),
            status: IssueState::Open,
            label: None,

            at: 0,
            top: 0,
            filter: 0,
            label_top: 0,
            side: Side::Filters,

            load: Load::Idle,
            totals: [0; 2],
            cursors: [None, None],
            error: None,

            opened: None,
            clicks: Vec::new(),
        }
    }

    pub fn start_in_list(&mut self) {
        self.side = Side::List;
    }

    pub fn is_loading(&self) -> bool {
        let is_opening = self.opened.as_ref().is_some_and(OpenIssue::is_loading);

        self.is_listing() || is_opening
    }

    fn is_listing(&self) -> bool {
        matches!(self.load, Load::Running(_))
    }

    pub fn busy(&self) -> Option<&'static str> {
        self.sending()
            .or_else(|| self.is_loading().then_some("loading"))
    }

    pub fn sending(&self) -> Option<&'static str> {
        let is_sending = self.opened.as_ref().is_some_and(OpenIssue::is_sending);

        is_sending.then_some("sending the comment")
    }

    pub fn reload(&mut self) {
        if let Some(open) = &mut self.opened {
            open.reload();
        } else if !self.is_listing() {
            self.load = Load::Idle;
        }
    }

    pub fn text(&mut self) -> Option<(&mut OverviewPage, &mut OverviewNav)> {
        self.opened.as_mut()?.text()
    }

    fn load_more(&mut self) {
        if self.is_listing() {
            return;
        }

        let cursor = self.cursors[status_index(self.status)].clone();

        assert!(cursor.is_some());

        self.load = Load::Running(gh::load_issues(diff::root(), vec![(self.status, cursor)]));
    }

    fn has_more(&self) -> bool {
        let is_cut = self.cursors[status_index(self.status)].is_some();

        is_cut && self.count_of(self.status) < LIST_MAX as usize
    }

    fn row_count(&self) -> usize {
        self.shown().len() + usize::from(self.has_more())
    }

    fn shown(&self) -> Vec<usize> {
        let is_shown = |issue: &Issue| {
            issue.state == self.status
                && self
                    .label
                    .as_ref()
                    .is_none_or(|label| issue.labels.contains(label))
        };

        (0..self.list.len())
            .filter(|&k| is_shown(&self.list[k]))
            .collect()
    }

    fn labels(&self) -> Vec<(&str, usize)> {
        let mut labels: Vec<(&str, usize)> = Vec::new();
        let listed = self.list.iter().filter(|issue| issue.state == self.status);

        for label in listed.flat_map(|issue| &issue.labels) {
            match labels.iter_mut().find(|(name, _)| name == label) {
                Some((_, count)) => *count += 1,
                None => labels.push((label, 1)),
            }
        }

        labels.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(right.0)));

        labels
    }

    fn has_label(&self, wanted: &str) -> bool {
        self.labels().iter().any(|&(name, _)| name == wanted)
    }

    fn drop_lost_label(&mut self) {
        if let Some(label) = &self.label
            && !self.has_label(label)
        {
            self.label = None;
        }
    }

    fn filter_count(&self) -> usize {
        STATUSES.len() + 1 + self.labels().len()
    }

    fn count_of(&self, state: IssueState) -> usize {
        let listed = self.list.iter().filter(|issue| issue.state == state);

        listed.count()
    }

    fn total_of(&self, state: IssueState) -> String {
        let total = self.totals[status_index(state)] as usize;

        self.count_of(state).max(total).to_string()
    }
}

fn status_index(state: IssueState) -> usize {
    STATUSES
        .iter()
        .position(|&(listed, _)| listed == state)
        .expect("every state is listed")
}

pub fn sync_issues(issues: &mut Issues, tab: Tab) -> Option<Synced> {
    let listed = sync_list(issues, tab);
    let read = issues.opened.as_mut().and_then(sync_issue);

    read.or(listed)
}

fn sync_list(issues: &mut Issues, tab: Tab) -> Option<Synced> {
    match &issues.load {
        Load::Idle if tab == Tab::Issues => {
            let wanted = STATUSES.iter().map(|&(state, _)| (state, None)).collect();

            issues.load = Load::Running(gh::load_issues(diff::root(), wanted));

            None
        }
        Load::Running(receiver) => {
            let loaded = gh::answer(receiver)?;

            land_issues(issues, loaded)
        }
        Load::Idle | Load::Done => None,
    }
}

fn land_issues(issues: &mut Issues, loaded: io::Result<Vec<IssuePage>>) -> Option<Synced> {
    issues.load = Load::Done;

    let notice = match loaded {
        Ok(pages) => {
            for page in pages {
                land_page(issues, page);
            }

            issues.error = None;
            None
        }
        Err(err) if issues.list.is_empty() => {
            issues.error = Some(gh_failure(&err));
            None
        }
        Err(err) => {
            let reason = gh_failure(&err);

            Some(Synced::Notice(format!("issues not loaded: {reason}")))
        }
    };

    issues.drop_lost_label();

    if issues.label.is_none() && issues.filter > STATUSES.len() {
        issues.filter = STATUSES.len();
    }

    issues.filter = issues.filter.min(issues.filter_count() - 1);
    issues.at = issues.at.min(issues.row_count().saturating_sub(1));

    notice
}

fn land_page(issues: &mut Issues, page: IssuePage) {
    let k = status_index(page.state);

    if page.is_first {
        issues.list.retain(|issue| issue.state != page.state);
    }

    issues.totals[k] = page.total;
    issues.cursors[k] = page.next;
    issues.list.extend(page.issues);
}

pub fn draw_issues(frame: &mut Frame, area: Rect, issues: &mut Issues, find: &str) {
    if let Some(open) = &mut issues.opened {
        let lines = draw_issue(frame, area, open).into_iter();

        issues.clicks = lines
            .map(|(rect, line)| (rect, IssueSpot::Line(line)))
            .collect();
        return;
    }

    let labels = issues.labels();
    let filters = FilterPane {
        rows: filter_rows(issues, &labels),
        status_count: STATUSES.len(),
        title: " Labels",

        band: palette::tints().tab_bands[ISSUES_BAND],
        cursor: (issues.side == Side::Filters).then_some(issues.filter),
    };
    let (pane, list) = split_filters(area, &filters);

    let mut label_top = issues.label_top;
    let filters = draw_filters(frame, pane, &filters, &mut label_top);
    let rows = draw_issue_rows(frame, list, issues, find);

    issues.label_top = label_top;
    issues.clicks = filters
        .into_iter()
        .map(|(rect, k)| (rect, IssueSpot::Filter(k)))
        .chain(
            rows.into_iter()
                .map(|(rect, k)| (rect, IssueSpot::Issue(k))),
        )
        .collect();
}

fn filter_rows<'a>(issues: &'a Issues, labels: &[(&'a str, usize)]) -> Vec<FilterRow<'a>> {
    let statuses = STATUSES
        .iter()
        .map(|&(state, name)| (name, issues.total_of(state), state == issues.status));
    let all = (
        "All",
        issues.total_of(issues.status),
        issues.label.is_none(),
    );
    let picked = |name: &str| issues.label.as_deref() == Some(name);
    let labels = labels
        .iter()
        .map(|&(name, count)| (name, count.to_string(), picked(name)));

    let rows: Vec<FilterRow> = statuses.chain(iter::once(all)).chain(labels).collect();

    assert_eq!(rows.len(), issues.filter_count());

    rows
}

fn draw_issue_rows(
    frame: &mut Frame,
    area: Rect,
    issues: &Issues,
    find: &str,
) -> Vec<(Rect, usize)> {
    if area.width == 0 {
        return Vec::new();
    }

    let shown = issues.shown();

    if let Some(message) = issues_message(issues, shown.is_empty()) {
        draw_message(frame, area, message);
        return Vec::new();
    }

    let listed = shown.iter().map(|&k| &issues.list[k]);
    let cols = RowCols::of(
        listed
            .clone()
            .map(|issue| (issue.number, issue.age.as_str(), issue.author.as_str())),
        area.width,
        in_narrow(frame),
    );

    let first = kept_top(issues.top, issues.at, area.height as usize);
    let cursor = (issues.side == Side::List).then_some(issues.at);
    let more = issues
        .has_more()
        .then(|| (more_line(issues), Line::default()));
    let rows = listed
        .map(|issue| issue_line(issue, cols, find))
        .chain(more);

    draw_list_rows(frame, area, rows, first, cursor)
}

fn issues_message(issues: &Issues, is_empty: bool) -> Option<String> {
    if let Some(error) = &issues.error {
        return Some(error.clone());
    }

    if !is_empty {
        return None;
    }

    if !matches!(issues.load, Load::Done) {
        return Some("loading issues…".to_owned());
    }

    let name = STATUSES[status_index(issues.status)].1.to_lowercase();

    Some(format!("no {name} issues"))
}

fn more_line(issues: &Issues) -> Line<'static> {
    let loaded = issues.count_of(issues.status);
    let total = issues.total_of(issues.status);

    loaded_line(loaded, &total, issues.is_listing())
}

fn issue_line(issue: &Issue, cols: RowCols, find: &str) -> (Line<'static>, Line<'static>) {
    let spans = lead_spans(issue.number, &issue.age, &issue.author, cols, find);
    let used: usize = spans.iter().map(Span::width).sum();
    let room = cols.width.saturating_sub(used + 1);

    let spare = room.saturating_sub(issue.title.width() + 1);
    let label_cols = if cols.is_narrow {
        spare
    } else {
        spare.clamp(room / 3, room / 2)
    };
    let labels = whole_labels(&issue.labels, label_cols);

    titled_row(spans, &issue.title, (&labels, Color::Cyan), cols, find)
}

fn whole_labels(labels: &[String], cols: usize) -> String {
    let mut out = String::new();

    for label in labels {
        let gap = if out.is_empty() { "" } else { " · " };

        if out.width() + gap.width() + label.width() > cols {
            break;
        }

        out.push_str(gap);
        out.push_str(label);
    }

    out
}

pub fn issues_status(issues: &Issues, notice: Option<&str>) -> Line<'static> {
    let note = note_text(notice);

    if let Some(open) = &issues.opened {
        return issue_status(open, &note);
    }

    let count = issues.shown().len();

    Line::from(if count == 0 {
        format!(" no issues{note} ")
    } else if issues.at < count {
        format!(" issue {}/{count}{note} ", issues.at + 1)
    } else {
        format!(" {} · load more{note} ", plural(count, "issue"))
    })
}

pub fn issues_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    code: KeyCode,
    height: usize,
) -> io::Result<()> {
    if state.issues.opened.is_some() {
        return opened_key(terminal, state, code);
    }

    if code == KeyCode::Char('/') && state.issues.side == Side::List {
        open_prompt(state, Target::Issues, state.work.nav);
        return Ok(());
    }

    list_key(&mut state.issues, code, height, &mut state.find);

    Ok(())
}

fn opened_key(terminal: &mut DefaultTerminal, state: &mut State, code: KeyCode) -> io::Result<()> {
    let open = state.issues.opened.as_mut().expect("an issue is open");

    match issue_key(open, code) {
        PullFlow::Close if open.is_sending() => {
            state.notice = Some("esc works once this is done".to_owned());
        }
        PullFlow::Close => state.issues.opened = None,
        PullFlow::Open(url) => state.notice = Some(opened_in_browser(&url)),
        PullFlow::Notice(text) => state.notice = Some(text),
        PullFlow::Converse(template) => {
            let written = write_text(terminal, &mut state.events, &template, "nothing sent")?;
            let told = comment_written(open, written);

            tell(state, told)?;
        }
        PullFlow::Edit(edit) => {
            let told = match edit_text(terminal, &mut state.events, &edit.old)? {
                Written::Stopped(why) => why,
                Written::Text(new) => {
                    open.edit(edit, new);
                    Synced::Notice("changing the comment".to_owned())
                }
            };

            tell(state, told)?;
        }
        _ => {}
    }

    Ok(())
}

fn comment_written(open: &mut OpenIssue, written: Written) -> Synced {
    match written {
        Written::Stopped(why) => why,
        Written::Text(body) if body.is_empty() => Synced::Notice("comment discarded".to_owned()),
        Written::Text(body) => {
            open.comment(body);
            Synced::Notice("posting the comment".to_owned())
        }
    }
}

fn list_key(issues: &mut Issues, code: KeyCode, height: usize, find: &mut String) {
    match (issues.side, code) {
        (Side::Filters, KeyCode::Char('l') | KeyCode::Right) => issues.side = Side::List,
        (Side::Filters, KeyCode::Enter) => {
            pick_filter(issues, issues.filter);
            issues.side = Side::List;
        }
        (_, KeyCode::Esc) if !find.is_empty() => find.clear(),
        (Side::List, KeyCode::Char('h') | KeyCode::Left | KeyCode::Esc) => {
            issues.side = Side::Filters;
        }
        (Side::List, KeyCode::Enter) => match issues.shown().get(issues.at) {
            Some(&k) => issues.opened = Some(OpenIssue::new(issues.list[k].number)),
            None if issues.has_more() => issues.load_more(),
            None => {}
        },
        (Side::List, KeyCode::Char(key @ ('n' | 'N'))) => {
            let shown = issues.shown();
            let hit = |k: usize| issue_hit(&issues.list[shown[k]], find);

            if let Some(at) = step(shown.len(), issues.at, key == 'n', hit) {
                issues.at = at;
            }
        }
        (Side::Filters, code) => {
            if let Some(filter) = moved(issues.filter, issues.filter_count(), code) {
                issues.filter = filter;
            }
        }
        (Side::List, code) => {
            if let Some(at) = moved(issues.at, issues.row_count(), code) {
                issues.at = at;
            }
        }
    }

    issues.top = kept_top(issues.top, issues.at, height);
}

fn pick_filter(issues: &mut Issues, filter: usize) {
    assert!(filter < issues.filter_count());

    issues.filter = filter;
    issues.at = 0;
    issues.top = 0;

    if let Some(&(state, _)) = STATUSES.get(filter) {
        issues.status = state;
        issues.label_top = 0;
        issues.drop_lost_label();

        return;
    }

    let labels = issues.labels();
    let label = (filter - STATUSES.len())
        .checked_sub(1)
        .map(|k| labels[k].0.to_owned());

    issues.label = label;
}

fn issue_hit(issue: &Issue, query: &str) -> bool {
    let number = format!("#{}", issue.number);
    let texts = [number.as_str(), &issue.title, &issue.author];

    texts
        .into_iter()
        .chain(issue.labels.iter().map(String::as_str))
        .any(|text| !text::matches(text, query).is_empty())
}

pub fn seek_issue(issues: &mut Issues, query: &str) {
    let shown = issues.shown();
    let hit = |k: usize| issue_hit(&issues.list[shown[k]], query);

    if let Some(at) = seek_list(shown.len(), issues.at, true, hit) {
        issues.at = at;
    }
}

pub fn issue_count(issues: &Issues, query: &str) -> String {
    let shown = issues.shown();

    tally(shown.len(), issues.at, |k| {
        issue_hit(&issues.list[shown[k]], query)
    })
}

pub fn issues_mouse(state: &mut State, height: usize, event: MouseEvent) -> bool {
    let issues = &mut state.issues;
    let at = Position::new(event.column, event.row);

    let mut under = issues.clicks.iter().rev();
    let Some(&(rect, spot)) = under.find(|(rect, _)| rect.contains(at)) else {
        return false;
    };

    let wheel = match event.kind {
        MouseEventKind::ScrollDown => Some('j'),
        MouseEventKind::ScrollUp => Some('k'),
        MouseEventKind::Down(MouseButton::Left) => None,
        _ => return true,
    };

    match (&mut issues.opened, spot, wheel) {
        (Some(open), _, Some(step)) => _ = issue_key(open, KeyCode::Char(step)),
        (Some(open), IssueSpot::Line(line), None) => {
            if let Some((page, nav)) = open.text()
                && !page.press(nav, line, rect.x + 1, at)
            {
                nav.pick_line(&page.items, line);
            }
        }
        (None, _, Some(step)) => wheel_list(issues, spot, step, height, &mut state.find),
        (_, _, None) => click_list(issues, spot, height, &mut state.find),
    }

    true
}

fn wheel_list(issues: &mut Issues, spot: IssueSpot, step: char, height: usize, find: &mut String) {
    issues.side = match spot {
        IssueSpot::Filter(_) => Side::Filters,
        IssueSpot::Issue(_) | IssueSpot::Line(_) => Side::List,
    };
    list_key(issues, KeyCode::Char(step), height, find);
}

fn click_list(issues: &mut Issues, spot: IssueSpot, height: usize, find: &mut String) {
    match spot {
        IssueSpot::Filter(k) => {
            issues.side = Side::Filters;
            issues.filter = k;
            list_key(issues, KeyCode::Enter, height, find);
        }
        IssueSpot::Issue(row) if issues.side == Side::List && issues.at == row => {
            list_key(issues, KeyCode::Enter, height, find);
        }
        IssueSpot::Issue(row) => {
            issues.side = Side::List;
            issues.at = row;
        }
        IssueSpot::Line(_) => {}
    }
}

pub fn drag_issue_text(state: &mut State, event: MouseEvent) -> io::Result<()> {
    let open = state.issues.opened.as_mut().expect("its text is held");

    if let Some((page, nav)) = open.text() {
        page.drag_to(nav, Position::new(event.column, event.row));
    }

    if event.kind == MouseEventKind::Up(MouseButton::Left)
        && let Some(notice) = open.release_text()?
    {
        state.notice = Some(notice);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(number: u32, state: IssueState, labels: &[&str]) -> Issue {
        Issue {
            number,
            title: format!("title {number}"),
            author: "al".to_owned(),

            state,
            labels: labels.iter().map(|&label| label.to_owned()).collect(),
            age: "1 hour ago".to_owned(),
        }
    }

    fn page(state: IssueState, issues: Vec<Issue>, next: Option<&str>) -> IssuePage {
        IssuePage {
            state,
            total: issues.len() as u32,
            issues,
            next: next.map(str::to_owned),
            is_first: true,
        }
    }

    fn issues() -> Issues {
        let mut issues = Issues::new();
        let open = vec![
            issue(9, IssueState::Open, &["ui"]),
            issue(7, IssueState::Open, &["bug", "ui"]),
            issue(5, IssueState::Open, &[]),
            issue(4, IssueState::Open, &["bug"]),
            issue(3, IssueState::Open, &["bug"]),
        ];
        let closed = vec![issue(8, IssueState::Closed, &["ui"])];

        land_issues(
            &mut issues,
            Ok(vec![
                page(IssueState::Open, open, None),
                page(IssueState::Closed, closed, None),
            ]),
        );

        issues
    }

    fn numbers(issues: &Issues) -> Vec<u32> {
        let shown = issues.shown();

        shown.iter().map(|&k| issues.list[k].number).collect()
    }

    fn press(issues: &mut Issues, keys: &str) {
        for key in keys.chars() {
            let code = match key {
                '\r' => KeyCode::Enter,
                key => KeyCode::Char(key),
            };

            list_key(issues, code, 10, &mut String::new());
        }
    }

    #[test]
    fn a_label_shows_every_issue_that_has_it() {
        let mut issues = issues();

        assert_eq!(issues.labels(), [("bug", 3), ("ui", 2)]);
        assert_eq!(numbers(&issues), [9, 7, 5, 4, 3]);

        press(&mut issues, "jjj\r");

        assert_eq!(issues.label.as_deref(), Some("bug"));
        assert_eq!(numbers(&issues), [7, 4, 3]);

        press(&mut issues, "hj\r");

        assert_eq!(numbers(&issues), [9, 7]);

        press(&mut issues, "hkk\r");

        assert_eq!((issues.label.as_deref(), issues.filter), (None, 2));
        assert_eq!(numbers(&issues), [9, 7, 5, 4, 3]);
    }

    #[test]
    fn one_loaded_issue_is_no_plural() {
        let mut issues = Issues::new();
        let open = vec![issue(9, IssueState::Open, &[])];

        land_issues(
            &mut issues,
            Ok(vec![page(IssueState::Open, open, Some("CUR"))]),
        );
        issues.at = 1;

        assert_eq!(
            issues_status(&issues, None).to_string(),
            " 1 issue · load more "
        );
    }

    #[test]
    fn another_status_keeps_a_label_only_when_it_has_one() {
        let mut issues = issues();

        pick_filter(&mut issues, 4);
        pick_filter(&mut issues, 1);

        assert_eq!(issues.label.as_deref(), Some("ui"));
        assert_eq!(numbers(&issues), [8]);

        pick_filter(&mut issues, 0);
        pick_filter(&mut issues, 3);
        pick_filter(&mut issues, 1);

        assert_eq!(issues.label, None);
        assert_eq!(numbers(&issues), [8]);
    }

    #[test]
    fn a_reload_keeps_the_place_and_drops_what_is_gone() {
        let mut issues = issues();

        pick_filter(&mut issues, 3);
        (issues.side, issues.at) = (Side::List, 2);

        let left = vec![issue(9, IssueState::Open, &["ui"])];

        land_issues(
            &mut issues,
            Ok(vec![page(IssueState::Open, left, Some("Y3Vy"))]),
        );

        assert_eq!((issues.label.as_deref(), issues.filter), (None, 2));
        assert_eq!((issues.at, issues.row_count()), (1, 2));
        assert!(issues.has_more());

        let failed = land_issues(&mut issues, Err(io::Error::other("HTTP 502\nmore")));
        let notice = Synced::Notice("issues not loaded: HTTP 502".to_owned());

        assert_eq!(failed, Some(notice));
        assert_eq!(numbers(&issues), [9]);

        issues.list.clear();
        land_issues(&mut issues, Err(io::Error::other("no git remotes")));

        assert_eq!(
            issues_message(&issues, true).as_deref(),
            Some("no git remotes")
        );
    }

    #[test]
    fn find_matches_number_title_author_and_labels() {
        let mut issues = issues();

        seek_issue(&mut issues, "#5");

        assert_eq!(issues.at, 2);

        seek_issue(&mut issues, "bug");

        assert_eq!(issues.at, 3);
        assert_eq!(issue_count(&issues, "bug"), "2/3");
        assert_eq!(issue_count(&issues, "al"), "4/5");
        assert_eq!(issue_count(&issues, "nobody"), "no match");
    }

    #[test]
    fn a_long_title_leaves_room_for_whole_labels_only() {
        let labels = ["bug", "priority-3", "gh-secret"].map(str::to_owned);

        assert_eq!(whole_labels(&labels, 28), "bug · priority-3 · gh-secret");
        assert_eq!(whole_labels(&labels, 27), "bug · priority-3");
        assert_eq!(whole_labels(&labels, 15), "bug");
        assert_eq!(whole_labels(&labels, 2), "");

        let mut long = issue(7, IssueState::Open, &["bug", "priority-3", "gh-secret"]);
        let cols = RowCols::of([(7, "1 hour ago", "al")].into_iter(), 84, false);
        let row = |issue: &Issue| {
            let (left, right) = issue_line(issue, cols, "");

            (left.to_string(), right.to_string())
        };

        assert_eq!(row(&long).1, "bug · priority-3 · gh-secret");

        long.title = "a title that is long enough to fill the whole row and go on".to_owned();

        let (left, right) = row(&long);

        assert_eq!(right, "bug · priority-3");
        assert!(left.trim_end().ends_with("to fill the whole"), "{left}");
    }

    #[test]
    fn labels_are_cyan_on_the_right() {
        let mut issues = issues();
        let buffer = rendered(120, 12, |frame| {
            draw_issues(frame, frame.area(), &mut issues, "")
        });
        let row = row_text(&buffer, 1);

        assert!(row.contains("#7  1 hour ago  al  title 7"), "{row}");
        assert!(row.trim_end().ends_with("bug · ui"), "{row}");

        let label = row.chars().position(|c| c == 'b').expect("a label") as u16;

        assert_eq!(buffer[(label, 1)].fg, Color::Cyan);
        assert!(row_text(&buffer, 3).starts_with(" Labels "));
        assert_eq!(issues.clicks.len(), 5 + 5);
    }
}
