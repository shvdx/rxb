use super::*;

use std::sync::mpsc::Receiver;

use crate::gh::{self, CommentOn, Edit, IssueDetail, IssueState};

pub struct OpenIssue {
    number: u32,
    load: Option<Receiver<io::Result<IssueDetail>>>,
    detail: Option<IssueDetail>,
    error: Option<String>,
    commenting: Option<Commenting>,

    page: Option<OverviewPage>,
    nav: OverviewNav,
}

impl OpenIssue {
    pub fn new(number: u32) -> OpenIssue {
        assert!(number > 0);

        OpenIssue {
            number,
            load: Some(gh::load_issue(diff::root(), number)),
            detail: None,
            error: None,
            commenting: None,

            page: None,
            nav: OverviewNav::default(),
        }
    }

    pub fn is_loading(&self) -> bool {
        self.load.is_some() || self.is_sending()
    }

    pub fn is_sending(&self) -> bool {
        self.commenting.is_some()
    }

    pub fn comment(&mut self, body: String) {
        assert!(!body.trim().is_empty());
        assert!(self.commenting.is_none());

        self.commenting = Some(Commenting::new(CommentOn::Issue, self.number, body));
    }

    pub fn edit(&mut self, edit: Edit, new: String) {
        assert!(self.commenting.is_none());

        let on = CommentOn::Issue;

        self.commenting = Some(Commenting::edit(on, self.number, edit, new));
    }

    pub fn reload(&mut self) {
        if self.load.is_none() {
            self.load = Some(gh::load_issue(diff::root(), self.number));
        }
    }

    pub fn head_texts(&self, width: usize) -> Option<(HeadTexts, usize)> {
        let lines = head_lines(self.detail.as_ref()?, width);

        Some((HeadTexts::of(&lines), lines.len() + 1))
    }

    pub fn text(&mut self) -> Option<(&mut OverviewPage, &mut OverviewNav)> {
        Some((self.page.as_mut()?, &mut self.nav))
    }

    pub fn release_text(&mut self) -> io::Result<Option<String>> {
        let Some(page) = &mut self.page else {
            return Ok(None);
        };

        page.release();

        copy_text(&page.selected_text())
    }
}

pub fn sync_issue(open: &mut OpenIssue) -> Option<Synced> {
    let was_loading = open.load.is_some();
    let sent = sync_comment(open);

    if was_loading && open.load.is_none() {
        open.reload();
    }

    let read = sync_detail(open);

    sent.or(read)
}

fn sync_comment(open: &mut OpenIssue) -> Option<Synced> {
    let (notes, told) = land_comment(&mut open.commenting)?;

    open.load = None;

    if let Some((detail, notes)) = open.detail.as_mut().zip(notes) {
        detail.notes = notes;
        open.page = None;
    }

    Some(told)
}

fn sync_detail(open: &mut OpenIssue) -> Option<Synced> {
    let loaded = gh::answer(open.load.as_ref()?)?;

    open.load = None;

    match loaded {
        Ok(detail) => {
            assert_eq!(detail.issue.number, open.number);

            open.detail = Some(detail);
            open.page = None;
            open.error = None;
            None
        }
        Err(err) if open.detail.is_some() => {
            let reason = gh_failure(&err);

            Some(Synced::Notice(format!("not reloaded: {reason}")))
        }
        Err(err) => {
            open.error = Some(gh_failure(&err));
            None
        }
    }
}

pub fn draw_issue(frame: &mut Frame, area: Rect, open: &mut OpenIssue) -> Vec<(Rect, usize)> {
    let Some(detail) = &open.detail else {
        let loading = || format!("loading #{}…", open.number);

        draw_message(frame, area, open.error.clone().unwrap_or_else(loading));
        return Vec::new();
    };

    let lines = head_lines(detail, area.width as usize);
    let head = Rect {
        height: (lines.len() as u16 + 1).min(area.height),
        ..area
    };
    let body = Rect {
        y: head.bottom(),
        height: area.height - head.height,
        ..area
    };

    draw_head(frame, head, &lines);

    let width = (body.width as usize).saturating_sub(1);
    let kept = open.page.take().filter(|page| page.is_fresh(width));
    let page = kept.unwrap_or_else(|| issue_page(detail, width));

    draw_overview(frame, body, &page, &mut open.nav);
    open.page = Some(page);

    let top = open.nav.top();

    (body.y..body.bottom())
        .zip(top..)
        .map(|(y, line)| (row_rect(body, y), line))
        .collect()
}

fn head_lines(detail: &IssueDetail, width: usize) -> Vec<Line<'static>> {
    let issue = &detail.issue;
    let tints = palette::tints();
    let (state, band) = match issue.state {
        IssueState::Open => (" open ", tints.staged_band),
        IssueState::Closed => (" closed ", tints.branch_band),
    };

    vec![
        head_title(state, band, &issue.title, issue.number, width),
        Line::raw(""),
        meta_line(detail, width),
    ]
}

fn meta_line(detail: &IssueDetail, width: usize) -> Line<'static> {
    let issue = &detail.issue;
    let author = Span::styled(issue.author.clone(), Style::new().fg(Color::Blue));
    let age = Span::styled(issue.age.clone(), palette::muted());

    let mut parts = vec![vec![author], vec![age]];

    if !issue.labels.is_empty() {
        let labels = issue.labels.join(" · ");

        parts.push(vec![Span::styled(labels, Style::new().fg(Color::Cyan))]);
    }

    if !detail.assignees.is_empty() {
        let names = format!("assigned to {}", detail.assignees.join(", "));

        parts.push(vec![Span::styled(names, palette::muted())]);
    }

    fitted(parts, width)
}

fn issue_page(detail: &IssueDetail, width: usize) -> OverviewPage {
    let mut page = OverviewPage::new(width);

    if !page.push_markdown(&detail.body, 0) {
        let line = Line::styled("no description", palette::muted());

        page.lines.push(line);
    }

    page.items.push((0..page.lines.len(), OverviewItem::Top));

    for (index, note) in detail.notes.iter().enumerate() {
        page.lines.push(Line::raw(""));
        push_note(&mut page, note, index);
    }

    page
}

pub fn issue_key(open: &mut OpenIssue, code: KeyCode) -> PullFlow {
    let Some((detail, page)) = open.detail.as_ref().zip(open.page.as_ref()) else {
        return if code == KeyCode::Esc {
            PullFlow::Close
        } else {
            PullFlow::Done
        };
    };

    if code == KeyCode::Char('o') {
        return PullFlow::Open(detail.url.clone());
    }

    if code == KeyCode::Char('c') {
        return if open.is_sending() {
            PullFlow::Notice(COMMENT_BUSY.to_owned())
        } else {
            PullFlow::Converse(converse_template(open.number))
        };
    }

    match overview_key(&mut open.nav, &page.items, code) {
        PullFlow::Amend(OverviewItem::Note(index)) => {
            note_edit(&detail.notes[index], None, open.is_sending())
        }
        PullFlow::Amend(_) => PullFlow::Notice(NO_COMMENT.to_owned()),
        flow => flow,
    }
}

pub fn issue_status(open: &OpenIssue, note: &str) -> Line<'static> {
    let count = open.detail.as_ref().map(|detail| detail.notes.len());
    let comments = count.map_or(String::new(), |count| {
        format!(" · {}", plural(count, "comment"))
    });

    Line::from(format!(" #{}{comments}{note} ", open.number))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::gh::EditKind;

    fn detail(number: u32, comments: usize) -> IssueDetail {
        let note = |k: usize| gh::Note {
            id: format!("IC_{k}"),
            author: format!("co{k}"),
            age: "1 day ago".to_owned(),
            at: k as u64,

            verdict: None,
            body: format!("comment **{k}**"),
            is_own: k == 1,
        };

        IssueDetail {
            issue: gh::Issue {
                number,
                title: "crash on an empty repo".to_owned(),
                author: "bo".to_owned(),

                state: IssueState::Open,
                labels: vec!["bug".to_owned(), "ui".to_owned()],
                age: "2 days ago".to_owned(),
            },
            body: "Running rxb diff\n\nin a new repo".to_owned(),
            url: format!("https://github.com/o/r/issues/{number}"),

            assignees: vec!["al".to_owned()],
            notes: (0..comments).map(note).collect(),
        }
    }

    fn opened(detail: IssueDetail) -> OpenIssue {
        OpenIssue {
            number: detail.issue.number,
            load: None,
            detail: Some(detail),
            error: None,
            commenting: None,

            page: None,
            nav: OverviewNav::default(),
        }
    }

    fn drawn(open: &mut OpenIssue, width: u16, height: u16) -> Vec<String> {
        let buffer = rendered(width, height, |frame| {
            draw_issue(frame, frame.area(), open);
        });

        (0..height)
            .map(|y| row_text(&buffer, y).trim_end().to_owned())
            .collect()
    }

    #[test]
    fn an_issue_shows_its_head_text_and_comments() {
        let mut open = opened(detail(48, 2));
        let rows = drawn(&mut open, 60, 16);

        assert_eq!(rows[0], "  open   crash on an empty repo  #48");
        assert_eq!(rows[2], " bo · 2 days ago · bug · ui · assigned to al");
        assert!(rows[3].starts_with("────"));
        assert_eq!(rows[4], " Running rxb diff");
        assert_eq!(rows[8], " co0 · 1 day ago");
        assert_eq!(rows[9], "   comment 0");
        assert_eq!(rows[11], " co1 · 1 day ago");

        assert_eq!(drawn(&mut open, 34, 5)[2], " bo · 2 days ago · bug · ui");
        assert_eq!(drawn(&mut open, 20, 2).len(), 2);
    }

    #[test]
    fn keys_walk_the_comments_and_leave() {
        let mut open = opened(detail(48, 2));

        assert_eq!(issue_key(&mut open, KeyCode::Char('j')), PullFlow::Done);

        drawn(&mut open, 60, 16);

        assert_eq!(issue_key(&mut open, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(open.nav.at(3), 1);
        assert_eq!(issue_key(&mut open, KeyCode::Enter), PullFlow::Done);
        assert_eq!(issue_key(&mut open, KeyCode::Esc), PullFlow::Close);

        let url = "https://github.com/o/r/issues/48".to_owned();

        assert_eq!(
            issue_key(&mut open, KeyCode::Char('o')),
            PullFlow::Open(url)
        );
    }

    #[test]
    fn only_your_own_comment_can_be_edited() {
        let mut open = opened(detail(48, 2));
        let mut press = |code| {
            drawn(&mut open, 60, 16);
            issue_key(&mut open, code)
        };

        assert_eq!(
            press(KeyCode::Char('a')),
            PullFlow::Notice(NO_COMMENT.to_owned())
        );
        press(KeyCode::Char('j'));
        assert_eq!(
            press(KeyCode::Char('a')),
            PullFlow::Notice(NOT_YOURS.to_owned())
        );
        press(KeyCode::Char('j'));
        assert_eq!(
            press(KeyCode::Char('a')),
            PullFlow::Edit(Edit {
                kind: EditKind::Comment,
                id: "IC_1".to_owned(),
                old: "comment **1**".to_owned(),
            })
        );
    }

    #[test]
    fn a_sent_comment_joins_the_page() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut open = opened(detail(48, 1));

        drawn(&mut open, 60, 16);
        assert!(matches!(
            issue_key(&mut open, KeyCode::Char('c')),
            PullFlow::Converse(template) if template.contains("#48")
        ));

        sender.send(Ok(Ok(detail(48, 3).notes))).expect("receiver");
        open.commenting = Some(Commenting::sample(receiver, "text"));

        assert!(open.is_loading());
        assert!(matches!(
            issue_key(&mut open, KeyCode::Char('c')),
            PullFlow::Notice(_)
        ));
        assert_eq!(
            sync_issue(&mut open),
            Some(Synced::Notice("comment sent".to_owned()))
        );
        assert!(drawn(&mut open, 60, 20).contains(&"   comment 2".to_owned()));
        assert!(!open.is_sending());
    }

    #[test]
    fn an_older_answer_never_hides_a_sent_comment() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (older, load) = std::sync::mpsc::channel();
        let mut open = opened(detail(48, 1));

        open.commenting = Some(Commenting::sample(receiver, "text"));
        open.load = Some(load);

        older.send(Ok(detail(48, 1))).expect("receiver");
        sender.send(Ok(Ok(detail(48, 2).notes))).expect("receiver");

        assert!(sync_comment(&mut open).is_some());
        assert!(open.load.is_none());
        assert_eq!(open.detail.map(|detail| detail.notes.len()), Some(2));
    }

    #[test]
    fn an_issue_without_text_says_so() {
        let mut empty = detail(48, 0);

        empty.body.clear();
        empty.issue.labels.clear();
        empty.assignees.clear();

        let mut open = opened(empty);
        let rows = drawn(&mut open, 60, 8);

        assert_eq!(rows[2], " bo · 2 days ago");
        assert_eq!(rows[4], " no description");
        assert_eq!(issue_status(&open, "").to_string(), " #48 · 0 comments ");
    }
}
