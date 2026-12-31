use super::*;

use std::sync::mpsc::Receiver;

use ratatui::widgets::Clear;

use crate::{
    gh::{
        self, Checks, CommentOn, Edit, EditKind, Loaded, Posted, PrCommit, PrDetail, PrState,
        ThreadAct, Threads, Verdict,
    },
    review::{self, Draft, ReviewEvent, Side},
};

const PULL_TABS: [(PullTab, &str); 3] = [
    (PullTab::Overview, "Overview"),
    (PullTab::Checks, "Checks"),
    (PullTab::Changes, "Changes"),
];
const HEAD_ROWS: u16 = 7;
const HEAD_ROWS_SHORT: u16 = 3;

pub const NOTE_INDENT: usize = 2;
const HUNK_LINES_MAX: usize = 4;
const BRANCH_COLS_CUT: usize = 12;
const COMMIT_ROWS_MAX: usize = 7;
const MESSAGE_ROWS_MIN: usize = 3;

const UNREADABLE: &str = "fix or remove the pending comments file first; Overview names it";

const THREAD_BUSY: &str = "a thread change is already on its way";
const REVIEW_BUSY: &str = "a review is already on its way";
pub const COMMENT_BUSY: &str = "a comment is already on its way";

pub const NO_COMMENT: &str = "move to a comment to edit it";
pub const NOT_YOURS: &str = "you can only edit your own comments";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PullTab {
    Overview,
    Checks,
    Changes,
}

pub struct Opened {
    number: u32,
    load: Option<Receiver<io::Result<Loaded>>>,
    view: Option<PullView>,
    error: Option<String>,

    tab: usize,
    scroll: usize,
    overview: OverviewNav,
    is_short: bool,

    asking: Option<ReviewAsk>,
    submitting: Option<Submitting>,
    commenting: Option<Commenting>,
    deleting: Option<usize>,

    finish: Option<FinishAsk>,
    finishing: Option<Finishing>,
    finished: bool,
}

struct Submitting {
    receiver: Receiver<io::Result<()>>,
    body: String,
    sent: Vec<Draft>,
}

pub struct Commenting {
    receiver: Receiver<Posted<Vec<gh::Note>>>,
    body: String,

    done: &'static str,
    failed: &'static str,
}

impl Commenting {
    pub fn new(on: CommentOn, number: u32, body: String) -> Commenting {
        Commenting {
            receiver: gh::post_comment(diff::root(), on, number, body.clone()),
            body,

            done: "comment sent",
            failed: "comment not sent",
        }
    }

    pub fn edit(on: CommentOn, number: u32, edit: Edit, new: String) -> Commenting {
        Commenting {
            receiver: gh::edit_note(diff::root(), on, number, edit, new.clone()),
            body: new,

            done: "comment changed",
            failed: "comment not changed",
        }
    }

    #[cfg(test)]
    pub fn sample(receiver: Receiver<Posted<Vec<gh::Note>>>, body: &str) -> Commenting {
        Commenting {
            receiver,
            body: body.to_owned(),

            done: "comment sent",
            failed: "comment not sent",
        }
    }
}

struct PullView {
    detail: PrDetail,
    screens: Vec<Option<Screen>>,
    blank: Screen,
    diff_error: Option<String>,

    pick: usize,
    pick_top: usize,
    pick_rows: usize,
    message_picks: Vec<Option<usize>>,
    in_commits: bool,

    commit_load: Option<(usize, Receiver<io::Result<String>>)>,
    commit_error: Option<String>,
    checks: Checklist,

    drafts: Vec<Draft>,
    drafts_error: Option<String>,
    overview: Option<OverviewPage>,

    thread_pick: Option<ThreadPick>,
    acting: Option<Acting>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PullFlow {
    Close,
    Done,
    Screen,
    Open(String),
    Copy(String),
    Comment(LineSpan, String),
    Review(ReviewEvent),
    Reply(usize, String),
    Act(usize, ThreadAct),
    Jump(OverviewItem),
    Delete(usize),
    Converse(String),
    Amend(OverviewItem),
    Edit(Edit),
    Redraft(usize),
    Notice(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Synced {
    Notice(String),
    Failed { title: String, text: String },
}

impl Opened {
    pub fn is_loading(&self) -> bool {
        let is_picking = self
            .view
            .as_ref()
            .is_some_and(|view| view.commit_load.is_some() || view.checks.is_loading());

        self.load.is_some() || self.sending().is_some() || is_picking
    }

    pub fn busy(&self) -> Option<&'static str> {
        self.sending()
            .or_else(|| self.is_loading().then_some("loading"))
    }

    pub fn sending(&self) -> Option<&'static str> {
        if self.submitting.is_some() {
            return Some("submitting the review");
        }

        if self.commenting.is_some() {
            return Some("sending the comment");
        }

        if let Some(finishing) = &self.finishing {
            return Some(finishing.doing);
        }

        let acting = self.view.as_ref()?.acting.as_ref()?;

        Some(acting.doing)
    }

    pub fn is_asking(&self) -> bool {
        let is_picking = self
            .view
            .as_ref()
            .is_some_and(|view| view.thread_pick.is_some());

        self.asking.is_some() || self.finish.is_some() || is_picking
    }

    pub fn take_finished(&mut self) -> bool {
        mem::take(&mut self.finished)
    }

    pub fn converse(&mut self, body: String) -> String {
        assert!(!body.trim().is_empty());
        assert!(self.commenting.is_none());

        self.commenting = Some(Commenting::new(CommentOn::Pr, self.number, body));

        "posting the comment".to_owned()
    }

    pub fn old_text(&self, flow: &PullFlow) -> Option<String> {
        match flow {
            PullFlow::Edit(edit) => Some(edit.old.clone()),
            PullFlow::Redraft(index) => Some(self.view.as_ref()?.drafts[*index].body.clone()),
            _ => None,
        }
    }

    pub fn edit(&mut self, edit: Edit, new: String) -> String {
        assert!(!new.trim().is_empty());

        if edit.kind == EditKind::Reply {
            let view = self.view.as_mut().expect("a reply sits in a loaded page");

            assert!(view.acting.is_none());
            view.acting = Some(editing(self.number, edit, new));
        } else {
            assert!(self.commenting.is_none());
            self.commenting = Some(Commenting::edit(CommentOn::Pr, self.number, edit, new));
        }

        "changing the comment".to_owned()
    }

    pub fn act(&mut self, index: usize, act: ThreadAct) -> io::Result<String> {
        let view = self
            .view
            .as_mut()
            .ok_or_else(|| io::Error::other("the pull request is not loaded"))?;

        if view.acting.is_some() {
            return Err(io::Error::other(THREAD_BUSY));
        }

        let thread = &view.detail.threads.list[index];
        let acting = acting(self.number, thread, act);
        let notice = acting.started.to_owned();

        view.acting = Some(acting);

        Ok(notice)
    }

    pub fn asks_summary(&self, event: ReviewEvent) -> bool {
        let has_drafts = self
            .view
            .as_ref()
            .is_some_and(|view| !view.drafts.is_empty());

        match event {
            ReviewEvent::Approve => true,
            ReviewEvent::Comment | ReviewEvent::RequestChanges => !has_drafts,
        }
    }

    pub fn review_template(&self, event: ReviewEvent) -> String {
        let drafts = self.view.as_ref().map_or(&[][..], |view| &view.drafts[..]);
        let verdict = match event {
            ReviewEvent::Comment => "comment",
            ReviewEvent::Approve => "approve",
            ReviewEvent::RequestChanges => "request changes",
        };
        let listed: Vec<String> = drafts
            .iter()
            .map(|draft| {
                let first = draft.body.lines().next().unwrap_or_default();

                format!("#   {}  {first}", span_label(&draft_span(draft)))
            })
            .collect();

        format!(
            "\n# Review #{} as: {verdict}, with {}.\n\
             # Write the review summary above; lines starting with # are dropped.\n#\n{}\n",
            self.number,
            plural(drafts.len(), "pending comment"),
            listed.join("\n")
        )
    }

    pub fn send_review(&mut self, event: ReviewEvent, body: &str) -> Synced {
        if event == ReviewEvent::Approve && body.is_empty() {
            self.asking = Some(ReviewAsk::ApproveBare);
            return Synced::Notice("no comment written".to_owned());
        }

        match self.submit(event, body) {
            Ok(notice) => Synced::Notice(notice),
            Err(err) if body.is_empty() => Synced::Notice(err.to_string()),
            Err(err) => not_sent("review not sent", &err, body),
        }
    }

    fn submit(&mut self, event: ReviewEvent, body: &str) -> io::Result<String> {
        let view = self
            .view
            .as_ref()
            .ok_or_else(|| io::Error::other("the pull request is not loaded"))?;

        if body.is_empty() && event != ReviewEvent::Approve && view.drafts.is_empty() {
            return Err(io::Error::other(
                "nothing to send: no summary, no pending comments",
            ));
        }

        let payload = review::review_payload(&view.detail.head, event, body, &view.drafts);

        self.submitting = Some(Submitting {
            receiver: gh::submit_review(diff::root(), self.number, payload),
            body: body.to_owned(),
            sent: view.drafts.clone(),
        });

        Ok("sending the review".to_owned())
    }

    pub fn screen(&self) -> Option<&Screen> {
        let view = self.changes()?;

        Some(view.screens[view.pick].as_ref().unwrap_or(&view.blank))
    }

    pub fn screen_mut(&mut self) -> Option<&mut Screen> {
        if PULL_TABS[self.tab].0 != PullTab::Changes {
            return None;
        }

        let view = self.view.as_mut()?;

        Some(view.screens[view.pick].as_mut().unwrap_or(&mut view.blank))
    }

    pub fn leave_commits(&mut self) {
        if let Some(view) = &mut self.view {
            view.in_commits = false;
        }
    }

    fn head_rows(&self) -> u16 {
        if self.is_short {
            HEAD_ROWS_SHORT
        } else {
            HEAD_ROWS
        }
    }

    fn tab_row(&self) -> u16 {
        self.head_rows() - 2
    }

    pub fn head_texts(&self, width: usize, head_rows: usize) -> Option<(HeadTexts, usize)> {
        let view = self.view.as_ref()?;

        let Some(screen) = self.screen() else {
            let lines = head_lines(view, self.tab, width, self.is_short);
            let head = texts_above_tabs(&lines, self.tab_row());

            return Some((head, self.head_rows().into()));
        };

        let mut head = texts_above_tabs(&screen.head, self.tab_row());

        if view.pick > 0 {
            let start = screen.head.len().saturating_sub(view.message_picks.len());
            let picks = view.message_picks.iter();
            let rows = message_rows(&view.detail.commits[view.pick - 1], width);

            head.drawn.truncate(start);
            head.drawn
                .extend(picks.map(|pick| pick.map(|row| start + row)));

            head.texts.truncate(start);
            head.texts
                .extend(rows.into_iter().map(|(_, text)| Some(text)));
        }

        Some((head, head_rows))
    }

    pub fn press_text(&mut self, line: usize, left: u16, pointer: Position) -> bool {
        let nav = &mut self.overview;

        match &mut self.view {
            Some(view) if PULL_TABS[self.tab].0 == PullTab::Overview => {
                kept_page(view, nav.cols).press(nav, line, left, pointer)
            }
            _ => false,
        }
    }

    pub fn text(&mut self) -> Option<(&mut OverviewPage, &mut OverviewNav)> {
        let page = self.view.as_mut()?.overview.as_mut()?;

        Some((page, &mut self.overview))
    }

    pub fn release_text(&mut self) -> io::Result<PullFlow> {
        let Some((page, _)) = self.text() else {
            return Ok(PullFlow::Done);
        };

        if page.release() {
            return Ok(pull_key(self, KeyCode::Enter));
        }

        let copied = copy_text(&page.selected_text())?;

        Ok(copied.map_or(PullFlow::Done, PullFlow::Notice))
    }

    pub fn in_commits(&self) -> bool {
        self.changes().is_some_and(|view| view.in_commits)
    }

    pub fn in_files(&self) -> bool {
        !self.is_asking() && self.changes().is_some_and(|view| !view.in_commits)
    }

    pub fn add_draft(&mut self, span: LineSpan, body: String) -> io::Result<usize> {
        let view = self
            .view
            .as_mut()
            .ok_or_else(|| io::Error::other("the pull request is not loaded"))?;
        let key = review::review_key(&view.detail.url)
            .ok_or_else(|| io::Error::other("the pull request has no GitHub link"))?;

        assert!(!body.trim().is_empty());

        view.drafts.push(Draft {
            path: span.path,
            start: span.start,
            end: span.end,
            body,
        });
        place_notes(view);
        review::save_drafts(&key, &view.drafts)?;

        Ok(view.drafts.len())
    }

    pub fn redraft(&mut self, index: usize, body: String) -> io::Result<()> {
        let view = self.view.as_mut().expect("a draft sits in a loaded page");

        assert!(!body.trim().is_empty());

        view.drafts[index].body = body;
        place_notes(view);

        review::review_key(&view.detail.url)
            .map_or(Ok(()), |key| review::save_drafts(&key, &view.drafts))
    }

    pub fn on_checks(&self) -> bool {
        self.view.is_some() && PULL_TABS[self.tab].0 == PullTab::Checks
    }

    pub fn pick_message(&self) -> Option<String> {
        let view = self.changes()?;

        if view.screens[view.pick].is_some() {
            return None;
        }

        if view.pick == 0 {
            return view.diff_error.clone();
        }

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

    pub fn reload(&mut self) {
        if self.load.is_none() {
            self.load = Some(gh::load_pr(diff::root(), self.number));
        }
    }
}

fn texts_above_tabs(lines: &[Line], tab_row: u16) -> HeadTexts {
    let mut head = HeadTexts::of(lines);
    let from_tabs = head.texts.iter_mut().skip(tab_row.into());

    from_tabs.for_each(|text| *text = None);

    head
}

pub fn open_pull(number: u32) -> Opened {
    assert!(number > 0);

    Opened {
        number,
        load: Some(gh::load_pr(diff::root(), number)),
        view: None,
        error: None,

        tab: 0,
        scroll: 0,
        overview: OverviewNav::default(),
        is_short: false,

        asking: None,
        submitting: None,
        commenting: None,
        deleting: None,

        finish: None,
        finishing: None,
        finished: false,
    }
}

pub fn sync_pull(opened: &mut Opened) -> Option<Synced> {
    if let Some(view) = opened.view.as_mut() {
        sync_commit(view);
        sync_checklist(&mut view.checks);
    }

    let was_loading = opened.load.is_some();
    let acted = sync_act(opened);
    let note = sync_submit(opened)
        .or_else(|| sync_comment(opened))
        .or_else(|| sync_finish(opened))
        .or(acted);

    if was_loading && opened.load.is_none() {
        opened.reload();
    }

    let loaded = opened.load.as_ref().and_then(gh::answer);
    let landed = loaded.and_then(|loaded| land_pull(opened, loaded));

    note.or(landed)
}

fn sync_act(opened: &mut Opened) -> Option<Synced> {
    let view = opened.view.as_mut()?;
    let acted = sync_acting(
        &mut view.acting,
        &mut view.detail.threads,
        &mut view.thread_pick,
    )?;

    place_notes(view);
    opened.load = None;

    Some(acted)
}

fn sync_submit(opened: &mut Opened) -> Option<Synced> {
    let ended = gh::answer(&opened.submitting.as_ref()?.receiver)?;
    let Submitting { body, sent, .. } = opened.submitting.take().expect("a review is sending");

    if let Err(err) = ended {
        let kept = match sent.len() {
            0 => String::new(),
            count => format!("\n\n{} kept", plural(count, "pending comment")),
        };
        let err = io::Error::other(format!("{err}{kept}"));

        return Some(not_sent("review not sent", &err, &body));
    }

    let cleared = opened
        .view
        .as_mut()
        .map_or(Ok(()), |view| drop_sent(view, &sent));

    opened.load = None;
    opened.reload();

    Some(Synced::Notice(match cleared {
        Ok(()) => "review sent".to_owned(),
        Err(err) => format!("review sent; pending file kept: {err}"),
    }))
}

pub fn plural(count: usize, noun: &str) -> String {
    let suffix = if count == 1 { "" } else { "s" };

    format!("{count} {noun}{suffix}")
}

pub fn not_sent(title: &str, err: &io::Error, body: &str) -> Synced {
    let text = if body.is_empty() {
        err.to_string()
    } else {
        format!("{err}\n\n{}", unsent_note(body.as_bytes()))
    };

    Synced::Failed {
        title: title.to_owned(),
        text,
    }
}

fn drop_sent(view: &mut PullView, sent: &[Draft]) -> io::Result<()> {
    view.drafts.retain(|draft| !sent.contains(draft));
    place_notes(view);

    review::review_key(&view.detail.url)
        .map_or(Ok(()), |key| review::save_drafts(&key, &view.drafts))
}

fn sync_comment(opened: &mut Opened) -> Option<Synced> {
    let (notes, told) = land_comment(&mut opened.commenting)?;

    opened.load = None;

    if let Some((view, notes)) = opened.view.as_mut().zip(notes) {
        view.detail.notes = notes;
        view.overview = None;
    }

    Some(told)
}

pub fn land_comment(
    commenting: &mut Option<Commenting>,
) -> Option<(Option<Vec<gh::Note>>, Synced)> {
    let ended = gh::answer(&commenting.as_ref()?.receiver)?;
    let Commenting {
        body, done, failed, ..
    } = commenting.take().expect("a comment is sending");

    Some(match ended {
        Ok(Ok(notes)) => (Some(notes), Synced::Notice(done.to_owned())),
        Ok(Err(err)) => (None, Synced::Notice(stale(done, &err))),
        Err(err) => (None, not_sent(failed, &err, &body)),
    })
}

pub fn stale(done: &str, err: &io::Error) -> String {
    format!("{done}, but reloading it failed: {}", failure(err))
}

fn sync_finish(opened: &mut Opened) -> Option<Synced> {
    match sync_finishing(&mut opened.finishing)? {
        Ok(done) => {
            opened.finished = true;
            opened.load = None;
            opened.reload();
            Some(Synced::Notice(done))
        }
        Err(failed) => Some(failed),
    }
}

fn land_pull(opened: &mut Opened, loaded: io::Result<Loaded>) -> Option<Synced> {
    opened.load = None;

    let Loaded {
        detail,
        diff,
        commits_error,
        threads_error,
        asked_error,
    } = match loaded {
        Ok(loaded) => loaded,
        Err(err) if opened.view.is_some() => {
            let reason = gh_failure(&err);

            return Some(Synced::Notice(format!("not reloaded: {reason}")));
        }
        Err(err) => {
            opened.error = Some(gh_failure(&err));
            return None;
        }
    };

    assert_eq!(detail.pr.number, opened.number);

    let mut view = pull_view(detail, diff);

    view.acting = opened.view.take().and_then(|old| old.acting);
    place_notes(&mut view);
    opened.view = Some(view);
    opened.error = None;

    let (what, err) = threads_error
        .map(|err| ("comments not loaded", err))
        .or(commits_error.map(|err| ("only the first commits loaded", err)))
        .or(asked_error.map(|err| ("requested reviewers not loaded", err)))?;

    Some(Synced::Notice(format!("{what}: {}", gh_failure(&err))))
}

fn pull_view(detail: PrDetail, diff: io::Result<String>) -> PullView {
    let (changes, diff_error) = match diff {
        Ok(patch) => (Some(patch_screen(&patch)), None),
        Err(err) => (None, Some(gh_failure(&err))),
    };
    let commits = iter::repeat_with(|| None).take(detail.commits.len());
    let screens = iter::once(changes).chain(commits).collect();

    let checks = Checklist::new(detail.runs.len());
    let drafts =
        review::review_key(&detail.url).map_or(Ok(Vec::new()), |key| review::load_drafts(&key));

    PullView {
        detail,
        screens,
        blank: patch_screen(""),
        diff_error,

        pick: 0,
        pick_top: 0,
        pick_rows: 0,
        message_picks: Vec::new(),
        in_commits: true,

        commit_load: None,
        commit_error: None,
        checks,

        drafts_error: drafts.as_ref().err().map(ToString::to_string),
        drafts: drafts.unwrap_or_default(),
        overview: None,

        thread_pick: None,
        acting: None,
    }
}

fn patch_screen(patch: &str) -> Screen {
    Screen::new(Patch::new(diff::parse(patch)))
}

fn place_notes(view: &mut PullView) {
    view.overview = None;

    let Some(screen) = view.screens[0].as_mut() else {
        return;
    };

    let patch = &mut screen.patch;

    patch.notes.iter_mut().for_each(Vec::clear);

    for thread in view
        .detail
        .threads
        .list
        .iter()
        .filter(|thread| !thread.is_outdated)
    {
        let Some(at) = line_at(patch, &thread.path, thread.end) else {
            continue;
        };

        if thread.is_resolved {
            patch.notes[at].push(resolved_note(thread));
            continue;
        }

        patch.notes[at].extend(thread.comments.iter().map(|comment| LineNote {
            head: format!("{} · {}", comment.author, comment.age),
            body: comment.body.clone(),
            kind: NoteKind::Posted,
        }));
    }

    for draft in &view.drafts {
        let Some(at) = line_at(patch, &draft.path, draft.end) else {
            continue;
        };

        patch.notes[at].push(LineNote {
            head: "pending".to_owned(),
            body: draft.body.clone(),
            kind: NoteKind::Pending,
        });
    }

    assert_eq!(patch.notes.len(), patch.lines.len());
}

fn resolved_note(thread: &gh::Thread) -> LineNote {
    assert!(thread.is_resolved);

    let head = match thread.comments.first() {
        Some(first) => {
            let line = first.body.lines().next().unwrap_or_default();

            format!("resolved · {} · {line}", first.author)
        }
        None => "resolved".to_owned(),
    };

    LineNote {
        head,
        body: String::new(),
        kind: NoteKind::Resolved,
    }
}

pub fn line_at(patch: &Patch, path: &str, (side, number): (Side, u32)) -> Option<usize> {
    let file = patch
        .files
        .iter()
        .position(|&stat| file_path(&patch.lines, stat) == path)?;
    let range = file_range(patch.lines.len(), &patch.rows, &patch.files, file, false);

    range
        .into_iter()
        .find(|&at| match (side, &patch.lines[at]) {
            (Side::Right, diff::Line::Add { new, .. } | diff::Line::Same { new, .. }) => {
                *new == number
            }
            (Side::Left, diff::Line::Del { old, .. } | diff::Line::Same { old, .. }) => {
                *old == number
            }
            _ => false,
        })
}

fn sync_commit(view: &mut PullView) {
    let Some((pick, receiver)) = &view.commit_load else {
        return;
    };

    let pick = *pick;
    let Some(loaded) = gh::answer(receiver) else {
        return;
    };

    view.commit_load = None;

    match loaded {
        Ok(patch) => view.screens[pick] = Some(patch_screen(&patch)),
        Err(err) => view.commit_error = Some(gh_failure(&err)),
    }
}

pub fn prepare_pull(opened: &mut Opened, width: usize, cap: usize, is_short: bool) {
    opened.is_short = is_short;

    let tab = opened.tab;
    let Some(view) = opened.view.as_mut() else {
        return;
    };

    if PULL_TABS[tab].0 != PullTab::Changes {
        return;
    }

    let mut lines = head_lines(view, tab, width, is_short);

    if is_short && !view.in_commits {
        view.pick_rows = 0;
        view.message_picks.clear();
        set_head(view, lines);
        return;
    }

    let rule = Line::styled("─".repeat(width), palette::rule());
    let below = if is_short { 1 } else { 2 + MESSAGE_ROWS_MIN };
    let room = cap.saturating_sub(lines.len() + below);
    let rows = view.screens.len().min(room).min(COMMIT_ROWS_MAX);

    view.pick_top = kept_top(view.pick_top, view.pick, rows);
    view.pick_rows = rows;
    lines.push(rule);
    lines.extend(commit_rows(view, rows, width));

    view.message_picks.clear();

    if view.pick > 0 && !is_short {
        let room = cap.saturating_sub(lines.len() + 1);
        let commit = &view.detail.commits[view.pick - 1];

        let rows = message_rows(commit, width);

        view.message_picks = message_picks(rows.len(), room);
        lines.push(count_rule(view.pick, view.detail.commits.len(), width));
        lines.extend(message_lines(&rows, &view.message_picks));
    }

    set_head(view, lines);
}

fn set_head(view: &mut PullView, lines: Vec<Line<'static>>) {
    let screen = view.screens[view.pick].as_mut().unwrap_or(&mut view.blank);

    screen.head = lines;
}

fn head_lines(view: &PullView, tab: usize, width: usize, is_short: bool) -> Vec<Line<'static>> {
    assert!(tab < PULL_TABS.len());

    let title = title_line(&view.detail, width);
    let tabs = tabs_line(tab_counts(&view.detail), tab);

    if is_short {
        return vec![title, tabs];
    }

    vec![
        title,
        Line::raw(""),
        meta_line(&view.detail, width),
        status_line(view, width),
        Line::raw(""),
        tabs,
    ]
}

fn tab_counts(detail: &PrDetail) -> [usize; 3] {
    [detail.notes.len(), detail.runs.len(), detail.commits.len()]
}

fn title_line(detail: &PrDetail, width: usize) -> Line<'static> {
    let pr = &detail.pr;
    let tints = palette::tints();
    let (state, band) = match (pr.state, pr.is_draft) {
        (PrState::Open, true) => (" draft ", (tints.muted, tints.background)),
        (PrState::Open, false) => (" open ", tints.staged_band),
        (PrState::Merged, _) => (" merged ", tints.branch_band),
        (PrState::Closed, _) => (" closed ", tints.conflict_band),
    };

    head_title(state, band, &pr.title, pr.number, width)
}

pub fn head_title(
    state: &'static str,
    (bg, fg): (Color, Color),
    title: &str,
    number: u32,
    width: usize,
) -> Line<'static> {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let number = format!("#{number}");
    let room = width.saturating_sub(state.width() + number.width() + 6);

    Line::from(vec![
        Span::raw(" "),
        Span::styled(state, bold.fg(fg).bg(bg)),
        Span::raw("  "),
        Span::styled(cut_end(title, room), bold),
        Span::raw("  "),
        Span::styled(number, Style::new().fg(Color::Yellow)),
    ])
}

fn meta_line(detail: &PrDetail, width: usize) -> Line<'static> {
    let pr = &detail.pr;
    let purple = Style::new().fg(Color::Magenta);

    let target = format!(" → {}", detail.base);
    let room = width.saturating_sub(pr.author.width() + 5);
    let has_target = pr.branch.width().min(BRANCH_COLS_CUT) + target.width() <= room;
    let branch_cols = if has_target {
        room - target.width()
    } else {
        room
    };

    let mut branches = vec![Span::styled(cut_middle(&pr.branch, branch_cols), purple)];

    if has_target {
        branches.push(Span::styled(" → ", palette::muted()));
        branches.push(Span::styled(detail.base.clone(), purple));
    }

    let author = Span::styled(pr.author.clone(), Style::new().fg(Color::Blue));
    let age = Span::styled(format!("updated {}", pr.age), palette::muted());

    fitted(vec![vec![author], branches, vec![age]], width)
}

pub fn fitted(parts: Vec<Vec<Span<'static>>>, width: usize) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    let mut used = 1;

    for (nth, part) in parts.into_iter().enumerate() {
        let gap = if nth == 0 { "" } else { " · " };
        let cols: usize = part.iter().map(Span::width).sum();

        used += gap.width() + cols;

        if nth > 0 && used >= width {
            break;
        }

        spans.push(Span::styled(gap, palette::muted()));
        spans.extend(part);
    }

    Line::from(spans)
}

pub fn cut_end(text: &str, cols: usize) -> String {
    if text.width() <= cols {
        return text.to_owned();
    }

    let kept = clip(text, cols.saturating_sub(1));

    format!("{}…", kept.trim_end())
}

fn cut_middle(text: &str, cols: usize) -> String {
    if text.width() <= cols {
        return text.to_owned();
    }

    let kept = cols.saturating_sub(1);
    let start = clip(text, kept.div_ceil(2));

    let mut used = 0;
    let end: usize = text
        .graphemes(true)
        .rev()
        .take_while(|symbol| {
            used += symbol_cols(symbol);

            used <= kept / 2
        })
        .map(str::len)
        .sum();

    format!("{start}…{}", &text[text.len() - end..])
}

fn status_line(view: &PullView, width: usize) -> Line<'static> {
    let detail = &view.detail;
    let muted = palette::muted();
    let checks: Vec<Checks> = detail.runs.iter().map(|run| run.checks).collect();

    let mut parts = Vec::new();

    if let Some(verdict) = detail.review {
        parts.push(vec![verdict_span(verdict)]);
    }

    if detail.has_conflicts && detail.pr.state == PrState::Open {
        parts.push(vec![Span::styled(
            format!("conflicts with {}", detail.base),
            Style::new().fg(Color::Red),
        )]);
    }

    parts.push(checks_line(&checks).spans);

    if !view.drafts.is_empty() {
        parts.push(vec![Span::styled(
            format!("{} pending", view.drafts.len()),
            Style::new().fg(Color::Yellow),
        )]);
    }

    let commits = match (detail.commits.len(), detail.hidden_commits) {
        (count, 0) => plural(count, "commit"),
        (count, hidden) => format!("{count} of {} commits", count + hidden),
    };

    parts.push(vec![
        Span::styled(
            format!("+{}", detail.additions),
            Style::new().fg(Color::Green),
        ),
        Span::raw(" "),
        Span::styled(
            format!("−{}", detail.deletions),
            Style::new().fg(Color::Red),
        ),
    ]);
    parts.push(vec![Span::styled(plural(file_count(view), "file"), muted)]);
    parts.push(vec![Span::styled(commits, muted)]);

    fitted(parts, width)
}

fn file_count(view: &PullView) -> usize {
    let listed = view.detail.files.map_or(0, |files| files as usize);

    view.screens[0]
        .as_ref()
        .map_or(listed, |screen| screen.patch.files.len())
}

pub fn verdict_span(verdict: Verdict) -> Span<'static> {
    let (text, color) = match verdict {
        Verdict::Approved => ("approved", Color::Green),
        Verdict::ChangesRequested => ("changes requested", Color::Red),
        Verdict::Commented => ("commented", Color::Reset),
        Verdict::Dismissed => ("dismissed", palette::tints().muted),
        Verdict::Pending => ("pending review", Color::Yellow),
        Verdict::Required => ("review required", Color::Yellow),
        Verdict::Waiting => ("waiting", Color::Yellow),
    };

    Span::styled(text, Style::new().fg(color))
}

fn checks_line(checks: &[Checks]) -> Line<'static> {
    let muted = palette::muted();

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

fn tabs_line(counts: [usize; 3], active: usize) -> Line<'static> {
    let (bg, text) = palette::tints().tab_bands[PRS_BAND];
    let muted = palette::muted();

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

fn commit_rows(view: &PullView, rows: usize, width: usize) -> Vec<Line<'static>> {
    let muted = palette::muted();
    let select = Style::new().bg(palette::tints().select);

    let commits = &view.detail.commits;
    let age_cols = commits
        .iter()
        .map(|commit| commit.age.width())
        .max()
        .unwrap_or(0);
    let author_cols = commits
        .iter()
        .map(|commit| text_cols(&commit.author))
        .max()
        .unwrap_or(0)
        .min(AUTHOR_COLS_MAX);
    let cols = if is_narrow(width) {
        let sha_cols = "▌ 0123456  ".width();

        narrow_cols(age_cols, author_cols, width.saturating_sub(sha_cols))
    } else {
        (age_cols, author_cols)
    };

    let files = plural(file_count(view), "file");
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
            spans.push(Span::styled(format!("  {files}"), muted));
        } else {
            let commit = &commits[k - 1];

            spans.extend([
                Span::styled(commit.sha.clone(), Style::new().fg(Color::Yellow)),
                Span::raw("  "),
            ]);
            spans.extend(side_cols(&commit.age, &commit.author, cols, ""));
            spans.push(Span::raw(commit.headline.clone()));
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

fn count_rule(pick: usize, count: usize, width: usize) -> Line<'static> {
    assert!(pick > 0);
    assert!(pick <= count);

    let rule = palette::rule();
    let label = format!(" {pick}/{count} ");
    let tail = width.saturating_sub(label.width() + 2);

    Line::from(vec![
        Span::styled("──", rule),
        Span::styled(label, palette::muted()),
        Span::styled("─".repeat(tail), rule),
    ])
}

fn message_lines(
    rows: &[(Line<'static>, HeadText)],
    picks: &[Option<usize>],
) -> Vec<Line<'static>> {
    let more = Line::styled(" …", palette::muted());

    picks
        .iter()
        .map(|pick| pick.map_or_else(|| more.clone(), |row| rows[row].0.clone()))
        .collect()
}

fn message_picks(count: usize, room: usize) -> Vec<Option<usize>> {
    if count <= room {
        return (0..count).map(Some).collect();
    }

    let kept = room.saturating_sub(2);
    let mut picks: Vec<Option<usize>> = (0..kept).map(Some).collect();

    picks.extend([None, Some(count - 1)]);
    picks.truncate(room);

    picks
}

fn message_rows(commit: &PrCommit, width: usize) -> Vec<(Line<'static>, HeadText)> {
    let muted = palette::muted();
    let cols = width.saturating_sub(1);
    let body: Vec<&str> = commit.body.lines().collect();
    let trailers = trailer_start(&body);
    let headline = clip(&commit.headline, cols).to_owned();

    let bold = Style::new().add_modifier(Modifier::BOLD);
    let blank = || (Line::raw(""), HeadText::line(""));

    let mut rows = vec![(
        Line::styled(format!(" {headline}"), bold),
        HeadText::line(&commit.headline),
    )];

    if !body.is_empty() {
        rows.push(blank());
    }

    for (k, line) in body.iter().enumerate() {
        let style = if k >= trailers { muted } else { Style::new() };

        if line.trim().is_empty() {
            rows.push(blank());
        }

        for text in HeadText::wrapped(line, cols) {
            rows.push((Line::styled(format!(" {}", text.text), style), text));
        }
    }

    let meta = Line::from(vec![
        Span::raw(" "),
        Span::styled(commit.sha.clone(), Style::new().fg(Color::Yellow)),
        Span::styled(" · ", muted),
        Span::styled(commit.author.clone(), Style::new().fg(Color::Blue)),
        Span::styled(format!(" · {} · {}", commit.date, commit.age), muted),
    ]);
    let text = HeadText::of(&meta);

    rows.push((meta, text));

    rows
}

pub fn draw_pull(frame: &mut Frame, area: Rect, opened: &mut Opened) {
    let head_rows = opened.head_rows();

    let Some(view) = &mut opened.view else {
        let message = opened
            .error
            .clone()
            .unwrap_or_else(|| format!("loading #{}…", opened.number));

        draw_message(frame, area, message);
        return;
    };

    let lines = head_lines(view, opened.tab, area.width as usize, opened.is_short);
    let head = Rect {
        height: (lines.len() as u16 + 1).min(area.height),
        ..area
    };

    assert_eq!(lines.len() as u16 + 1, head_rows);

    let page = Rect {
        y: head.bottom(),
        height: area.height - head.height,
        ..area
    };
    let tab = PULL_TABS[opened.tab].0;

    draw_head(frame, head, &lines);

    if tab == PullTab::Overview {
        let width = (page.width as usize).saturating_sub(1);

        draw_overview(frame, page, kept_page(view, width), &mut opened.overview);
        return;
    }

    opened.scroll = draw_page(frame, page, view, tab, opened.scroll);
}

fn draw_page(frame: &mut Frame, area: Rect, view: &PullView, tab: PullTab, top: usize) -> usize {
    let width = (area.width as usize).saturating_sub(1);
    let height = area.height as usize;
    let (lines, cursor) = match tab {
        PullTab::Checks => checklist_lines(&view.checks, &view.detail.runs),
        PullTab::Overview | PullTab::Changes => unreachable!("only checks draw as a page"),
    };

    if lines.is_empty() {
        draw_message(frame, area, empty_page(tab).to_owned());
        return 0;
    }

    let top = kept_top(top, cursor, height);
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

fn kept_page(view: &mut PullView, width: usize) -> &mut OverviewPage {
    let kept = view.overview.take().filter(|page| page.is_fresh(width));
    let page = kept.unwrap_or_else(|| overview_page(view, width));

    view.overview.insert(page)
}

fn overview_page(view: &PullView, width: usize) -> OverviewPage {
    let detail = &view.detail;
    let muted = palette::muted();

    let mut page = OverviewPage::new(width);

    if !detail.labels.is_empty() {
        let labels = detail.labels.join(" · ");

        page.lines
            .push(Line::styled(labels, Style::new().fg(Color::Cyan)));
    }

    let reviewers = reviewers_of(&detail.notes, &detail.asked, &detail.pr.author);

    page.lines.extend(reviewer_lines(&reviewers, width));
    page.lines.push(Line::styled(detail.url.clone(), muted));

    if let Some(hidden) = hidden_label(detail) {
        page.lines
            .push(Line::styled(hidden, Style::new().fg(Color::Yellow)));
    }

    page.lines.push(Line::raw(""));
    page.items.push((0..page.lines.len(), OverviewItem::Top));

    push_pending(&mut page, view);

    let body_start = page.lines.len();

    if !page.push_markdown(&detail.body, 0) {
        page.lines.push(Line::styled("no description", muted));
    }

    page.items
        .push((body_start..page.lines.len(), OverviewItem::Top));

    if !detail.notes.is_empty() {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let rule = "─".repeat(width.saturating_sub(1));

        page.lines.push(Line::raw(""));
        page.lines.push(Line::styled(rule, palette::rule()));
        page.lines.push(Line::styled("Conversation", bold));
        page.lines.push(Line::raw(""));
    }

    push_notes(&mut page, detail);

    let count = page.lines.len();

    assert!(page.items.iter().all(|(range, _)| range.end <= count));

    page
}

fn hidden_label(detail: &PrDetail) -> Option<String> {
    let Threads { list, hidden, .. } = &detail.threads;
    let comments = list.iter().map(|thread| thread.hidden_comments);
    let parts: Vec<String> = [
        (detail.hidden_commits, "commit"),
        (*hidden, "review thread"),
        (comments.sum(), "thread comment"),
    ]
    .into_iter()
    .filter(|&(count, _)| count > 0)
    .map(|(count, noun)| plural(count, noun))
    .collect();

    (!parts.is_empty()).then(|| format!("too many to load, see GitHub: {}", parts.join(", ")))
}

fn push_pending(page: &mut OverviewPage, view: &PullView) {
    let OverviewPage {
        lines,
        items,
        width,
        ..
    } = page;
    let muted = palette::muted();
    let yellow = Style::new().fg(Color::Yellow);

    if let Some(error) = &view.drafts_error {
        let text = format!("pending comments unreadable: {error}");
        let rows = word_wrap(&text, *width);

        lines.extend(rows.into_iter().map(|row| Line::styled(row, yellow)));
        lines.push(Line::raw(""));
    }

    if view.drafts.is_empty() {
        return;
    }

    lines.push(Line::styled(
        format!("Pending review · {}", plural(view.drafts.len(), "comment")),
        yellow.add_modifier(Modifier::BOLD),
    ));

    for (index, draft) in view.drafts.iter().enumerate() {
        let label = span_label(&draft_span(draft));
        let first = draft.body.lines().next().unwrap_or_default();
        let room = width.saturating_sub(label.width() + 4);

        items.push((lines.len()..lines.len() + 1, OverviewItem::Draft(index)));
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(label, muted),
            Span::raw(format!("  {}", clip(first, room))),
        ]));
    }

    lines.push(Line::raw(""));
}

fn draft_span(draft: &Draft) -> LineSpan {
    LineSpan {
        path: draft.path.clone(),
        start: draft.start,
        end: draft.end,
    }
}

fn push_notes(page: &mut OverviewPage, detail: &PrDetail) {
    for (index, note) in detail.notes.iter().enumerate() {
        push_note(page, note, index);

        if note.verdict.is_some() {
            push_review_comments(page, detail, &note.id);
        }

        page.lines.push(Line::raw(""));
    }
}

pub fn push_note(page: &mut OverviewPage, note: &gh::Note, index: usize) {
    let start = page.lines.len();
    let muted = palette::muted();
    let mut head = vec![Span::styled(
        note.author.clone(),
        Style::new().fg(Color::Blue),
    )];

    if let Some(verdict) = note.verdict {
        head.push(Span::styled(" · ", muted));
        head.push(verdict_span(verdict));
    }

    head.push(Span::styled(format!(" · {}", note.age), muted));
    page.lines.push(Line::from(head));
    page.push_markdown(&note.body, NOTE_INDENT);
    page.items
        .push((start..page.lines.len(), OverviewItem::Note(index)));
}

fn push_review_comments(page: &mut OverviewPage, detail: &PrDetail, review: &str) {
    assert!(!review.is_empty());

    let muted = palette::muted();
    let indent = " ".repeat(NOTE_INDENT);
    let body_indent = " ".repeat(NOTE_INDENT * 2);

    for (index, thread) in detail.threads.list.iter().enumerate() {
        let label = span_label(&thread_span(thread));
        let outdated = if thread.is_outdated {
            " · outdated"
        } else {
            ""
        };
        let resolved = if thread.is_resolved {
            " · resolved"
        } else {
            ""
        };
        let room = page.width.saturating_sub(body_indent.len());

        for (k, comment) in thread.comments.iter().enumerate() {
            if comment.review != review {
                continue;
            }

            let start = page.lines.len();

            page.lines.push(Line::from(vec![
                Span::raw(indent.clone()),
                Span::styled(format!("{label}{outdated}{resolved}"), muted),
            ]));

            if thread.is_resolved {
                page.items
                    .push((start..page.lines.len(), OverviewItem::Comment(index, k)));
                break;
            }

            if k == 0 {
                page.lines.extend(hunk_lines(thread, &body_indent, room));
            }

            page.push_markdown(&comment.body, body_indent.len());
            page.items
                .push((start..page.lines.len(), OverviewItem::Comment(index, k)));
        }
    }
}

fn hunk_lines(thread: &gh::Thread, indent: &str, cols: usize) -> Vec<Line<'static>> {
    let gh::Thread { path, hunk, .. } = thread;

    if hunk.is_empty() {
        return Vec::new();
    }

    let patch = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunk}\n");
    let parsed = diff::parse(&patch);
    let code_lines: Vec<&diff::Line> = parsed.iter().filter(|line| code(line).is_some()).collect();
    let tail = &code_lines[code_lines.len().saturating_sub(HUNK_LINES_MAX)..];

    assert!(tail.len() <= HUNK_LINES_MAX);

    tail.iter()
        .flat_map(|line| row(line, &[], &[], "", cols))
        .map(|shown| owned_row(shown, indent, cols))
        .collect()
}

fn owned_row(shown: Line<'_>, indent: &str, cols: usize) -> Line<'static> {
    let style = shown.style;
    let pad = cols.saturating_sub(shown.width());
    let spans = shown
        .spans
        .into_iter()
        .map(|span| Span::styled(span.content.into_owned(), style.patch(span.style)));

    let mut spans: Vec<Span<'static>> = iter::once(Span::raw(indent.to_owned()))
        .chain(spans)
        .collect();

    spans.push(Span::styled(" ".repeat(pad), style));

    Line::from(spans)
}

pub fn draw_pick_message(frame: &mut Frame, area: Rect, head_rows: u16, message: String) {
    let below = Rect {
        y: area.y + head_rows,
        height: area.height.saturating_sub(head_rows),
        ..area
    };

    frame.render_widget(Clear, below);
    draw_message(frame, below, message);
}

pub fn draw_pull_popup(frame: &mut Frame, area: Rect, opened: &Opened) {
    let Some(view) = opened.view.as_ref() else {
        return;
    };

    if let Some(ask) = opened.asking {
        let question = review_question(ask, opened.number, view.drafts.len());

        draw_ask(frame, area, "submit review", question);
        return;
    }

    if let Some(ask) = opened.finish {
        let title = format!("finish #{}", opened.number);
        let question = finish_question(ask, opened.number, &view.detail.base);

        draw_ask(frame, area, &title, question);
        return;
    }

    if let Some(pick) = &view.thread_pick {
        draw_thread_pick(frame, area, pick, &view.detail.threads.list);
    }
}

pub fn pull_key(opened: &mut Opened, code: KeyCode) -> PullFlow {
    if let Some(ask) = opened.asking.take() {
        return review_ask_key(opened, ask, code);
    }

    if let Some(ask) = opened.finish.take() {
        return finish_ask_key(opened, ask, code);
    }

    if let Some(flow) = thread_pick_key(opened, code) {
        return flow;
    }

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

    if code == KeyCode::Char('o') {
        return PullFlow::Open(view.detail.url.clone());
    }

    if code == KeyCode::Char('R') {
        if opened.submitting.is_some() {
            return PullFlow::Notice(REVIEW_BUSY.to_owned());
        }

        if view.drafts_error.is_some() {
            return PullFlow::Notice(UNREADABLE.to_owned());
        }

        opened.asking = Some(ReviewAsk::Pick);
        return PullFlow::Done;
    }

    if code == KeyCode::Char('M') {
        return ask_finish(opened.finishing.is_some(), view, &mut opened.finish);
    }

    match PULL_TABS[opened.tab].0 {
        PullTab::Changes => changes_key(view, code),
        PullTab::Checks => checklist_key(&mut view.checks, &view.detail.runs, code),
        PullTab::Overview => overview_tab_key(opened, code),
    }
}

fn review_ask_key(opened: &mut Opened, ask: ReviewAsk, code: KeyCode) -> PullFlow {
    match (ask, code) {
        (ReviewAsk::Pick, KeyCode::Char('c')) => PullFlow::Review(ReviewEvent::Comment),
        (ReviewAsk::Pick, KeyCode::Char('a')) => PullFlow::Review(ReviewEvent::Approve),
        (ReviewAsk::Pick, KeyCode::Char('r')) => PullFlow::Review(ReviewEvent::RequestChanges),
        (ReviewAsk::ApproveBare, KeyCode::Enter) => {
            let started = opened.submit(ReviewEvent::Approve, "");

            PullFlow::Notice(started.unwrap_or_else(|err| err.to_string()))
        }
        (ReviewAsk::ApproveBare, _) => PullFlow::Notice("not approved".to_owned()),
        (ReviewAsk::Pick, _) => PullFlow::Done,
    }
}

fn finish_ask_key(opened: &mut Opened, ask: FinishAsk, code: KeyCode) -> PullFlow {
    match finish_key(ask, code) {
        FinishStep::Ask(next) => {
            opened.finish = Some(next);
            PullFlow::Done
        }
        FinishStep::Go(finish) => {
            let running = finishing(opened.number, finish);
            let notice = format!("{}…", running.doing);

            opened.finishing = Some(running);
            PullFlow::Notice(notice)
        }
        FinishStep::Cancel => PullFlow::Done,
    }
}

fn thread_pick_key(opened: &mut Opened, code: KeyCode) -> Option<PullFlow> {
    let view = opened.view.as_mut()?;

    view.thread_pick.as_ref()?;

    let is_acting = view.acting.is_some();
    let flow = thread_key(&mut view.thread_pick, &view.detail.threads.list, code);

    Some(match flow {
        PullFlow::Reply(..) if is_acting => PullFlow::Notice(THREAD_BUSY.to_owned()),
        PullFlow::Act(index, act) => {
            let started = opened.act(index, act);

            PullFlow::Notice(started.unwrap_or_else(|err| err.to_string()))
        }
        flow => flow,
    })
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

fn ask_finish(is_running: bool, view: &PullView, finish: &mut Option<FinishAsk>) -> PullFlow {
    if is_running {
        return PullFlow::Notice("a merge or close is already on its way".to_owned());
    }

    if view.detail.pr.state != PrState::Open {
        return PullFlow::Notice("only an open pull request merges or closes".to_owned());
    }

    *finish = Some(FinishAsk::Pick);

    PullFlow::Done
}

fn changes_key(view: &mut PullView, code: KeyCode) -> PullFlow {
    if !view.in_commits {
        let screen = view.screens[view.pick].as_ref().unwrap_or(&view.blank);

        if code == KeyCode::Esc && screen.nav.focus == Focus::List {
            view.in_commits = true;
            return PullFlow::Done;
        }

        if code == KeyCode::Char('c') && view.drafts_error.is_some() {
            return PullFlow::Notice(UNREADABLE.to_owned());
        }

        if code == KeyCode::Char('c') {
            return comment_flow(view.pick, screen);
        }

        let on_code = code == KeyCode::Enter && screen.nav.focus == Focus::Diff && view.pick == 0;
        let threads = if on_code {
            threads_at_cursor(&screen.patch, screen.nav, &view.detail.threads.list)
        } else {
            Vec::new()
        };

        if !threads.is_empty() {
            view.thread_pick = Some(ThreadPick::new(threads));
            return PullFlow::Done;
        }

        if code == KeyCode::Char('Y') {
            let base = match view.pick {
                0 => format!("{}/files", view.detail.url),
                pick => format!(
                    "{}/commits/{}",
                    view.detail.url,
                    view.detail.commits[pick - 1].oid
                ),
            };

            return permalink(&base, screen).map_or(PullFlow::Done, PullFlow::Copy);
        }

        return PullFlow::Screen;
    }

    match code {
        KeyCode::Esc => return PullFlow::Close,
        KeyCode::Char('\\') => return PullFlow::Screen,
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

fn comment_flow(pick: usize, screen: &Screen) -> PullFlow {
    let notice = |text: &str| PullFlow::Notice(text.to_owned());

    if pick != 0 {
        return notice("comment from all changes: a review pins one commit");
    }

    if screen.nav.focus != Focus::Diff {
        return notice("open a file's diff to comment on its lines");
    }

    let Some(span) = picked_span(&screen.patch, screen.nav) else {
        return notice("pick a code line to comment on");
    };

    let lines = picked_code(&screen.patch, screen.nav);
    let template = comment_template(&span_label(&span), &lines);

    PullFlow::Comment(span, template)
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

fn overview_tab_key(opened: &mut Opened, code: KeyCode) -> PullFlow {
    if code == KeyCode::Char('c') && opened.commenting.is_some() {
        return PullFlow::Notice(COMMENT_BUSY.to_owned());
    }

    if code == KeyCode::Char('c') {
        return PullFlow::Converse(converse_template(opened.number));
    }

    let view = opened
        .view
        .as_mut()
        .expect("the overview has a loaded pull request");
    let armed = opened.deleting.take();
    let page = kept_page(view, opened.overview.cols);

    match overview_key(&mut opened.overview, &page.items, code) {
        PullFlow::Jump(item) => jump_to_item(view, &mut opened.tab, item),
        PullFlow::Delete(draft) if armed == Some(draft) => delete_draft(view, draft),
        PullFlow::Delete(draft) => {
            opened.deleting = Some(draft);
            PullFlow::Notice("d again deletes this pending comment".to_owned())
        }
        PullFlow::Amend(OverviewItem::Draft(_)) if opened.submitting.is_some() => {
            PullFlow::Notice(REVIEW_BUSY.to_owned())
        }
        PullFlow::Amend(item) => amend_item(view, item, opened.commenting.is_some()),
        flow => flow,
    }
}

fn amend_item(view: &PullView, item: OverviewItem, is_sending: bool) -> PullFlow {
    let Threads { list, viewer, .. } = &view.detail.threads;
    let notice = |text: &str| PullFlow::Notice(text.to_owned());

    match item {
        OverviewItem::Top => notice(NO_COMMENT),
        OverviewItem::Draft(index) => PullFlow::Redraft(index),
        OverviewItem::Note(index) => note_edit(&view.detail.notes[index], Some(viewer), is_sending),
        OverviewItem::Comment(index, _) if list[index].is_resolved => {
            notice("the thread is resolved, unresolve it to edit a comment")
        }
        OverviewItem::Comment(index, nth) => {
            let comment = &list[index].comments[nth];

            if !comment.is_own || comment.id.is_empty() {
                notice(NOT_YOURS)
            } else if view.acting.is_some() {
                notice(THREAD_BUSY)
            } else {
                PullFlow::Edit(Edit {
                    kind: EditKind::Reply,
                    id: comment.id.clone(),
                    old: comment.body.clone(),
                })
            }
        }
    }
}

pub fn note_edit(note: &gh::Note, viewer: Option<&String>, is_sending: bool) -> PullFlow {
    let notice = |text: &str| PullFlow::Notice(text.to_owned());
    let is_review = note.verdict.is_some();

    if is_review && viewer.is_none_or(String::is_empty) {
        return notice("your login is not loaded, r loads it");
    }

    let is_own = note.is_own || is_review && viewer == Some(&note.author);

    if !is_own || note.id.is_empty() {
        return notice(NOT_YOURS);
    }

    if is_sending {
        return notice(COMMENT_BUSY);
    }

    PullFlow::Edit(Edit {
        kind: if is_review {
            EditKind::Review
        } else {
            EditKind::Comment
        },
        id: note.id.clone(),
        old: note.body.clone(),
    })
}

fn delete_draft(view: &mut PullView, index: usize) -> PullFlow {
    assert!(index < view.drafts.len());

    view.drafts.remove(index);
    place_notes(view);

    let saved = review::review_key(&view.detail.url)
        .map_or(Ok(()), |key| review::save_drafts(&key, &view.drafts));

    PullFlow::Notice(match saved {
        Ok(()) => format!("pending comment deleted · {} pending", view.drafts.len()),
        Err(err) => format!("pending comment deleted here, not on disk: {err}"),
    })
}

fn jump_to_item(view: &mut PullView, tab: &mut usize, item: OverviewItem) -> PullFlow {
    let notice = |text: &str| PullFlow::Notice(text.to_owned());
    let (path, end) = match item {
        OverviewItem::Comment(index, _) => {
            let thread = &view.detail.threads.list[index];

            if thread.is_outdated {
                return notice("the comment's lines are outdated; it shows only here");
            }

            (thread.path.clone(), thread.end)
        }
        OverviewItem::Draft(index) => {
            let draft = &view.drafts[index];

            (draft.path.clone(), draft.end)
        }
        OverviewItem::Top | OverviewItem::Note(_) => unreachable!("only comments jump"),
    };

    let Some(screen) = view.screens[0].as_mut() else {
        return notice("the diff is not loaded, see Changes");
    };

    let patch = &screen.patch;
    let Some(at) = line_at(patch, &path, end) else {
        return notice("the comment's line is not in the diff");
    };

    let file = patch
        .files
        .iter()
        .rposition(|stat| stat.line <= at)
        .expect("a diff line sits in a file");
    let entry = patch.tree.iter().position(|entry| entry.file == Some(file));
    let cursor = if screen.nav.is_split {
        patch.rows.iter().position(|row| match *row {
            Row::Wide(line) => line == at,
            Row::Pair(old, new) => old == Some(at) || new == Some(at),
        })
    } else {
        Some(at)
    };

    let nav = &mut screen.nav;
    nav.entry = entry.unwrap_or(nav.entry);
    open(nav, file);
    nav.focus = Focus::Diff;
    land(nav, cursor.unwrap_or(0));

    pick_commit(view, 0);
    view.in_commits = false;
    *tab = PULL_TABS
        .iter()
        .position(|(tab, _)| *tab == PullTab::Changes)
        .expect("a changes tab");

    PullFlow::Done
}

pub fn pull_clicks(opened: &Opened, area: Rect) -> Vec<(Rect, PullSpot)> {
    let Some(view) = &opened.view else {
        return Vec::new();
    };

    let head_rows = opened.head_rows();
    let row = |y: u16| row_rect(area, area.y + y).intersection(area);
    let mut clicks = Vec::new();
    let mut x = area.x + 1;

    for (k, (&(_, name), count)) in PULL_TABS.iter().zip(tab_counts(&view.detail)).enumerate() {
        let width = (name.width() + count.to_string().len() + 3) as u16;

        clicks.push((
            Rect {
                x,
                width,
                ..row(opened.tab_row())
            },
            PullSpot::Tab(k),
        ));
        x += width + 1;
    }

    let top = match PULL_TABS[opened.tab].0 {
        PullTab::Changes => {
            let rows = (0..view.pick_rows as u16).map(|r| {
                (
                    row(head_rows + r),
                    PullSpot::Commit(view.pick_top + r as usize),
                )
            });

            clicks.extend(rows);
            return clicks;
        }
        PullTab::Overview => opened.overview.top(),
        PullTab::Checks => opened.scroll,
    };
    let page = head_rows..area.height;

    clicks.extend(page.map(|y| (row(y), PullSpot::Line(top + (y - head_rows) as usize))));

    clicks
}

pub fn pull_mouse(opened: &mut Opened, spot: PullSpot, wheel: Option<bool>) -> PullFlow {
    let enter = |opened: &mut Opened| pull_key(opened, KeyCode::Enter);
    let Some(view) = opened.view.as_mut() else {
        return PullFlow::Done;
    };

    if let Some(down) = wheel {
        let step = if down {
            KeyCode::Char('j')
        } else {
            KeyCode::Char('k')
        };

        if matches!(spot, PullSpot::Commit(_)) {
            view.in_commits = true;
        }

        return pull_key(opened, step);
    }

    match spot {
        PullSpot::Tab(tab) => {
            opened.tab = tab;
            opened.scroll = 0;
            PullFlow::Done
        }
        PullSpot::Commit(pick) if view.in_commits && view.pick == pick => enter(opened),
        PullSpot::Commit(pick) => {
            pick_commit(view, pick);
            view.in_commits = true;
            PullFlow::Done
        }
        PullSpot::Line(line) => {
            let picked = match PULL_TABS[opened.tab].0 {
                PullTab::Overview => {
                    let page = kept_page(view, opened.overview.cols);

                    opened.overview.pick_line(&page.items, line)
                }
                PullTab::Checks => view.checks.pick_line(&view.detail.runs, line),
                PullTab::Changes => None,
            };

            if picked == Some(true) {
                enter(opened)
            } else {
                PullFlow::Done
            }
        }
        PullSpot::Filter(_) | PullSpot::Pull(_) => PullFlow::Done,
    }
}

pub fn pull_status(opened: &Opened, notice: Option<&str>) -> Line<'static> {
    let note = note_text(notice);
    let tab = PULL_TABS[opened.tab].1.to_lowercase();

    Line::from(format!(" #{} · {tab}{note} ", opened.number))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH_A_B: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b\n";
    const PATCH_B_C: &str =
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+c\n d\n";

    fn landed(detail: PrDetail, patch: &str) -> Opened {
        let mut opened = opened();

        land_pull(&mut opened, loaded(detail, patch.to_owned()));

        opened
    }

    fn draft(path: &str, lines: RangeInclusive<u32>, body: &str) -> Draft {
        Draft {
            path: path.to_owned(),
            start: (Side::Right, *lines.start()),
            end: (Side::Right, *lines.end()),
            body: body.to_owned(),
        }
    }

    fn detail(number: u32) -> PrDetail {
        PrDetail {
            pr: gh::Pr {
                number,
                title: "rxb: diff: PRs tab".to_owned(),
                author: "shvdx".to_owned(),
                branch: "diff/prs".to_owned(),

                state: PrState::Open,
                is_draft: false,
                checks: Checks::Passed,
                age: "4 minutes ago".to_owned(),
            },
            body: "The PRs tab.".to_owned(),

            base: "main".to_owned(),
            head: "0660061f31b59f8de39c8108f6e0fd990167f52f".to_owned(),
            url: "https://github.com/o/r/pull/12".to_owned(),

            files: None,
            additions: 10,
            deletions: 2,

            review: Some(Verdict::Required),
            asked: Vec::new(),
            has_conflicts: false,
            labels: Vec::new(),

            commits: Vec::new(),
            hidden_commits: 0,

            notes: Vec::new(),
            threads: Threads::default(),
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
            overview: OverviewNav::default(),
            is_short: false,

            asking: None,
            submitting: None,
            commenting: None,
            deleting: None,

            finish: None,
            finishing: None,
            finished: false,
        }
    }

    fn loaded(detail: PrDetail, patch: String) -> io::Result<Loaded> {
        Ok(Loaded {
            detail,
            diff: Ok(patch),
            commits_error: None,
            threads_error: None,
            asked_error: None,
        })
    }

    #[test]
    fn all_changes_say_file_or_files() {
        let row = |patch: &str| {
            let opened = landed(detail(12), patch);
            let view = opened.view.as_ref().expect("view");

            commit_rows(view, 1, 80)[0].to_string()
        };

        assert_eq!(row(PATCH_A_B), "▌ all changes  1 file");
        assert_eq!(row(""), "▌ all changes  0 files");
    }

    #[test]
    fn a_part_that_fails_leaves_the_rest_open() {
        let mut opened = landed(detail(12), PATCH_A_B);
        let failed = |text: &str| io::Error::other(text.to_owned());

        assert_eq!(
            land_pull(&mut opened, Err(failed("offline"))),
            Some(Synced::Notice("not reloaded: offline".to_owned()))
        );
        assert_eq!(file_count(opened.view.as_ref().expect("view")), 1);

        let part = Loaded {
            detail: PrDetail {
                files: Some(400),
                ..detail(12)
            },
            diff: Err(failed("HTTP 406: too long")),
            commits_error: None,
            threads_error: Some(failed("no such field")),
            asked_error: Some(failed("no scope")),
        };

        assert_eq!(
            land_pull(&mut opened, Ok(part)),
            Some(Synced::Notice(
                "comments not loaded: no such field".to_owned()
            ))
        );
        opened.tab = 2;
        assert_eq!(opened.pick_message().as_deref(), Some("HTTP 406: too long"));
        assert_eq!(file_count(opened.view.as_ref().expect("view")), 400);
    }

    #[test]
    fn a_load_lands_into_the_view_or_an_error() {
        let mut opened = opened();

        land_pull(&mut opened, Err(io::Error::other("no pull request\nmore")));

        assert_eq!(opened.error.as_deref(), Some("no pull request"));
        assert!(opened.view.is_none());

        land_pull(&mut opened, loaded(detail(12), PATCH_A_B.to_owned()));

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

        land_pull(&mut opened, loaded(detail(12), String::new()));

        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(pull_key(&mut opened, KeyCode::Char('3')), PullFlow::Done);
        assert_eq!((opened.tab, opened.scroll), (2, 0));

        assert_eq!(pull_key(&mut opened, KeyCode::Char('l')), PullFlow::Done);
        assert_eq!(opened.tab, 0);

        assert_eq!(pull_key(&mut opened, KeyCode::Char('h')), PullFlow::Done);
        assert_eq!(opened.tab, 2);

        assert_eq!(pull_key(&mut opened, KeyCode::Char('4')), PullFlow::Done);
        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('o')),
            PullFlow::Open("https://github.com/o/r/pull/12".to_owned())
        );
        assert_eq!(opened.tab, 2);
        assert_eq!(pull_key(&mut opened, KeyCode::Esc), PullFlow::Close);
    }

    #[test]
    fn changes_walk_commits_files_and_back() {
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

        let mut opened = landed(detail, PATCH_A_B);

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
            let rows = message_rows(&commit, 40);

            message_lines(&rows, &message_picks(rows.len(), room))
                .iter()
                .map(Line::to_string)
                .collect()
        };
        let meta = " 45187ea · shvdx · Sun 20 Dec 2026 16:23 UTC · 1 hour ago";

        assert_eq!(text(20).len(), 8);
        assert_eq!(text(20)[6], " Signed-off-by: a <a@b>");
        assert_eq!(text(4), [" drop flags", "", " …", meta]);
        assert_eq!(text(2), [" …", meta]);
        assert_eq!(text(1), [" …"]);
        assert_eq!(text(0).len(), 0);
    }

    #[test]
    fn the_rule_under_the_commits_counts_the_pick() {
        let line = count_rule(2, 9, 12).to_string();

        assert_eq!(line, "── 2/9 ─────");
        assert_eq!(line.width(), 12);
    }

    #[test]
    fn shift_r_asks_for_a_verdict_and_any_other_key_cancels() {
        let mut opened = landed(detail(12), "");

        assert_eq!(pull_key(&mut opened, KeyCode::Char('R')), PullFlow::Done);
        assert!(opened.is_asking());
        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('a')),
            PullFlow::Review(ReviewEvent::Approve)
        );
        assert!(!opened.is_asking());

        assert_eq!(pull_key(&mut opened, KeyCode::Char('R')), PullFlow::Done);
        assert_eq!(pull_key(&mut opened, KeyCode::Esc), PullFlow::Done);
        assert!(!opened.is_asking());
        assert!(
            opened
                .review_template(ReviewEvent::Approve)
                .contains("# Review #12 as: approve, with 0 pending comments.")
        );
    }

    #[test]
    fn a_review_without_words_or_comments_is_refused_before_sending() {
        let mut opened = landed(detail(12), "");

        let refused =
            |opened: &mut Opened, event| opened.submit(event, "").unwrap_err().to_string();

        for event in [ReviewEvent::Comment, ReviewEvent::RequestChanges] {
            assert_eq!(
                refused(&mut opened, event),
                "nothing to send: no summary, no pending comments"
            );
        }
        assert!(opened.submitting.is_none());
    }

    #[test]
    fn pending_comments_send_without_a_summary_except_an_approval() {
        let mut opened = landed(detail(12), "");

        for event in [
            ReviewEvent::Comment,
            ReviewEvent::Approve,
            ReviewEvent::RequestChanges,
        ] {
            assert!(opened.asks_summary(event));
        }

        let view = opened.view.as_mut().expect("view");

        view.drafts = vec![draft("src/x.rs", 1..=1, "nit")];

        assert!(!opened.asks_summary(ReviewEvent::Comment));
        assert!(!opened.asks_summary(ReviewEvent::RequestChanges));
        assert!(opened.asks_summary(ReviewEvent::Approve));
    }

    #[test]
    fn a_failed_review_keeps_the_drafts() {
        let mut opened = landed(detail(12), "");
        let (sender, receiver) = std::sync::mpsc::channel();

        let view = opened.view.as_mut().expect("view");

        view.detail.url = String::new();
        view.drafts = vec![draft("src/x.rs", 1..=1, "nit")];
        opened.submitting = Some(Submitting {
            receiver,
            body: String::new(),
            sent: view.drafts.clone(),
        });

        assert_eq!(opened.busy(), Some("submitting the review"));

        sender
            .send(Err(io::Error::other("Unprocessable Entity\nmore")))
            .expect("send");

        assert_eq!(
            sync_submit(&mut opened),
            Some(Synced::Failed {
                title: "review not sent".to_owned(),
                text: "Unprocessable Entity\nmore\n\n1 pending comment kept".to_owned(),
            })
        );
        assert_eq!(opened.view.as_ref().map(|view| view.drafts.len()), Some(1));
    }

    #[test]
    fn a_pending_comment_stays_as_it_is_while_its_review_is_sent() {
        let mut opened = landed(detail(12), "");
        let (_sender, receiver) = std::sync::mpsc::channel();
        let view = opened.view.as_mut().expect("view");

        view.drafts = vec![draft("src/x.rs", 1..=1, "nit")];
        opened.overview.cols = 60;
        opened.overview.rows = 40;

        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('a')),
            PullFlow::Redraft(0)
        );

        opened.submitting = Some(Submitting {
            receiver,
            body: String::new(),
            sent: Vec::new(),
        });

        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('a')),
            PullFlow::Notice(REVIEW_BUSY.to_owned())
        );
    }

    #[test]
    fn an_approval_without_a_comment_asks_first() {
        let mut opened = landed(detail(12), "");

        for code in [KeyCode::Esc, KeyCode::Char('a')] {
            opened.send_review(ReviewEvent::Approve, "");

            assert_eq!(opened.asking, Some(ReviewAsk::ApproveBare));
            assert!(opened.submitting.is_none());
            assert_eq!(
                pull_key(&mut opened, code),
                PullFlow::Notice("not approved".to_owned())
            );
            assert!(!opened.is_asking());
            assert!(opened.submitting.is_none());
        }
        assert_eq!(
            review_question(ReviewAsk::ApproveBare, 12, 2),
            " approve #12 with 2 pending comments and no summary? enter confirms · esc cancels "
        );
    }

    #[test]
    fn a_sent_review_drops_only_the_comments_it_sent() {
        let mut opened = landed(detail(12), "");
        let view = opened.view.as_mut().expect("view");
        let sent = vec![draft("src/x.rs", 1..=1, "nit")];
        let later = draft("src/x.rs", 2..=2, "nit");

        view.detail.url = String::new();
        view.drafts = [&sent[..], std::slice::from_ref(&later)].concat();

        drop_sent(view, &sent).expect("no file to write");

        assert_eq!(view.drafts, [later]);
    }

    #[test]
    fn an_unreadable_pending_file_stops_new_comments() {
        let mut opened = landed(detail(12), PATCH_A_B);
        let view = opened.view.as_mut().expect("view");

        view.drafts_error = Some("reviews/12.json: expected a list".to_owned());
        view.in_commits = false;
        opened.tab = 2;

        for code in [KeyCode::Char('c'), KeyCode::Char('R')] {
            assert_eq!(
                pull_key(&mut opened, code),
                PullFlow::Notice(UNREADABLE.to_owned())
            );
        }
        assert!(!opened.is_asking());
    }

    #[test]
    fn an_older_answer_never_hides_a_sent_comment() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (older, load) = std::sync::mpsc::channel();
        let mut opened = landed(detail(12), "");

        opened.commenting = Some(Commenting::sample(receiver, "text"));
        opened.load = Some(load);

        older
            .send(loaded(detail(12), String::new()))
            .expect("receiver");
        sender.send(Ok(Ok(Vec::new()))).expect("receiver");

        assert!(sync_comment(&mut opened).is_some());
        assert!(opened.load.is_none());
    }

    #[test]
    fn a_reload_keeps_a_reply_that_is_on_its_way() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (_older, load) = std::sync::mpsc::channel();
        let mut opened = landed(detail(12), "");

        opened.view.as_mut().expect("view").acting = Some(Acting::sample(receiver));
        land_pull(&mut opened, loaded(detail(12), String::new()));

        assert_eq!(opened.sending(), Some("replying"));

        opened.load = Some(load);
        sender.send(Ok(Ok(Threads::default()))).expect("receiver");

        assert_eq!(
            sync_act(&mut opened),
            Some(Synced::Notice("reply sent".to_owned()))
        );
        assert!(opened.load.is_none());
        assert_eq!(opened.sending(), None);
    }

    #[test]
    fn a_posted_comment_counts_as_sent_when_only_the_reload_fails() {
        let mut opened = landed(detail(12), "");
        let (sender, receiver) = std::sync::mpsc::channel();

        opened.commenting = Some(Commenting::sample(receiver, "hello"));

        assert_eq!(opened.sending(), Some("sending the comment"));

        sender
            .send(Ok(Err(io::Error::other("error: offline"))))
            .expect("send");

        assert_eq!(
            sync_comment(&mut opened),
            Some(Synced::Notice(
                "comment sent, but reloading it failed: error: offline".to_owned()
            ))
        );
        assert_eq!(opened.sending(), None);
    }

    #[test]
    fn comments_sit_under_the_lines_they_end_on() {
        let thread = gh::Thread::sample;
        let mut noted = detail(12);

        noted.threads.list = vec![
            thread("f", (Side::Left, 2), "old b"),
            thread("f", (Side::Right, 3), "new d"),
            thread("f", (Side::Right, 1), "gone"),
            thread("g", (Side::Right, 1), "elsewhere"),
            thread("f", (Side::Right, 1), "fixed\nfor real"),
        ];
        noted.threads.list[2].is_outdated = true;
        noted.threads.list[4].is_resolved = true;

        let mut opened = landed(noted, PATCH_B_C);

        let view = opened.view.as_mut().expect("view");

        view.drafts = vec![draft("f", 2..=2, "why c")];
        place_notes(view);

        assert_eq!(
            placed(view),
            [
                ("a", "resolved · al · fixed", "", NoteKind::Resolved),
                ("b", "al · 1 hour ago", "old b", NoteKind::Posted),
                ("c", "pending", "why c", NoteKind::Pending),
                ("d", "al · 1 hour ago", "new d", NoteKind::Posted),
            ]
        );

        view.drafts.clear();
        place_notes(view);

        assert_eq!(placed(view).len(), 3);
    }

    #[test]
    fn enter_on_a_review_comment_goes_to_its_line() {
        let mut noted = detail(12);
        let mut gone = gh::Thread::sample("f", (Side::Right, 3), "gone");

        gone.is_outdated = true;
        noted.notes = vec![gh::Note {
            id: "PRR_1".to_owned(),
            author: "al".to_owned(),
            age: "1 hour ago".to_owned(),
            at: 0,

            verdict: Some(Verdict::Commented),
            body: String::new(),
            is_own: false,
        }];
        noted.threads.list = vec![gh::Thread::sample("f", (Side::Left, 2), "old b"), gone];

        let mut opened = landed(noted, PATCH_B_C);

        opened.overview.cols = 60;
        opened.overview.rows = 40;

        let keys = |opened: &mut Opened, keys: &[KeyCode]| -> Vec<PullFlow> {
            keys.iter().map(|&code| pull_key(opened, code)).collect()
        };

        assert_eq!(
            keys(&mut opened, &[KeyCode::Char('j'); 3]),
            [PullFlow::Done, PullFlow::Done, PullFlow::Done]
        );
        assert_eq!(
            keys(&mut opened, &[KeyCode::Char('j'), KeyCode::Enter]),
            [
                PullFlow::Done,
                PullFlow::Notice("the comment's lines are outdated; it shows only here".to_owned())
            ]
        );
        assert_eq!(
            keys(&mut opened, &[KeyCode::Char('k'), KeyCode::Enter]),
            [PullFlow::Done, PullFlow::Done]
        );
        assert_eq!(PULL_TABS[opened.tab].0, PullTab::Changes);

        let screen = opened.screen().expect("all changes");

        assert_eq!(screen.nav.focus, Focus::Diff);
        assert_eq!(code(&screen.patch.lines[screen.nav.cursor]), Some("b"));
        assert!(!opened.in_commits());
        assert_eq!(pull_key(&mut opened, KeyCode::Char('1')), PullFlow::Done);
        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('c')),
            PullFlow::Converse(converse_template(12))
        );
    }

    #[test]
    fn d_twice_deletes_a_pending_comment_and_enter_goes_to_it() {
        let mut opened = landed(detail(12), PATCH_B_C);

        opened.overview.cols = 60;
        opened.overview.rows = 40;

        let view = opened.view.as_mut().expect("view");

        view.detail.url = String::new();
        view.drafts = vec![draft("f", 2..=2, "why c"), draft("f", 3..=3, "and d")];

        let armed = PullFlow::Notice("d again deletes this pending comment".to_owned());

        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(pull_key(&mut opened, KeyCode::Char('d')), armed);
        assert_eq!(pull_key(&mut opened, KeyCode::Char('j')), PullFlow::Done);
        assert_eq!(pull_key(&mut opened, KeyCode::Char('d')), armed);
        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('d')),
            PullFlow::Notice("pending comment deleted · 1 pending".to_owned())
        );
        assert_eq!(pull_key(&mut opened, KeyCode::Char('k')), PullFlow::Done);
        assert_eq!(pull_key(&mut opened, KeyCode::Enter), PullFlow::Done);

        let screen = opened.screen().expect("all changes");

        assert_eq!(code(&screen.patch.lines[screen.nav.cursor]), Some("c"));
    }

    #[test]
    fn m_asks_which_finish_only_on_an_open_pull_request() {
        let mut opened = landed(detail(12), "");

        assert_eq!(pull_key(&mut opened, KeyCode::Char('M')), PullFlow::Done);
        assert!(opened.is_asking());
        assert_eq!(pull_key(&mut opened, KeyCode::Char('s')), PullFlow::Done);
        assert_eq!(opened.finish, Some(FinishAsk::Confirm(gh::Finish::Squash)));
        assert_eq!(pull_key(&mut opened, KeyCode::Esc), PullFlow::Done);
        assert!(!opened.is_asking());
        assert!(opened.finishing.is_none());

        let mut merged = detail(12);

        merged.pr.state = PrState::Merged;
        land_pull(&mut opened, loaded(merged, String::new()));

        assert_eq!(
            pull_key(&mut opened, KeyCode::Char('M')),
            PullFlow::Notice("only an open pull request merges or closes".to_owned())
        );
        assert!(!opened.is_asking());
    }

    #[test]
    fn a_short_window_leaves_the_commits_out_while_you_read() {
        let mut opened = landed(detail(12), PATCH_A_B);

        opened.tab = 2;

        let head_rows = |opened: &mut Opened, cap: usize, is_short: bool| {
            prepare_pull(opened, 98, cap, is_short);

            let clicks = pull_clicks(opened, Rect::new(0, 0, 98, 12));
            let commits = clicks
                .iter()
                .filter(|(_, spot)| matches!(spot, PullSpot::Commit(_)))
                .count();

            (
                opened.screen().expect("changes").head.len(),
                commits,
                clicks[0].0.y,
            )
        };

        assert_eq!(head_rows(&mut opened, 20, false), (8, 1, 5));
        assert_eq!(head_rows(&mut opened, 8, true), (4, 1, 1));

        opened.leave_commits();

        assert_eq!(head_rows(&mut opened, 20, false), (8, 1, 5));
        assert_eq!(head_rows(&mut opened, 8, true), (2, 0, 1));
    }

    #[test]
    fn clicks_land_on_tabs_lines_and_commits() {
        let mut opened = landed(reviewed(), "");
        let area = Rect::new(0, 0, 80, 20);

        let clicks = pull_clicks(&opened, area);
        let tabs = tabs_line(tab_counts(&opened.view.as_ref().expect("view").detail), 0);
        let text = tabs.to_string();

        for (k, name) in ["Overview", "Checks", "Changes"].into_iter().enumerate() {
            let (rect, spot) = clicks[k];
            let column = text.find(name).expect("tab name");

            assert_eq!(spot, PullSpot::Tab(k));
            assert_eq!(rect.y, opened.tab_row());
            assert!(rect.x as usize <= column);
            assert!(column + name.len() <= rect.right() as usize);
        }

        assert_eq!(
            clicks[3],
            (Rect::new(0, HEAD_ROWS, 80, 1), PullSpot::Line(0))
        );
        assert_eq!(
            pull_mouse(&mut opened, PullSpot::Tab(2), None),
            PullFlow::Done
        );
        assert_eq!(PULL_TABS[opened.tab].0, PullTab::Changes);

        opened.view.as_mut().expect("view").pick_rows = 1;

        let clicks = pull_clicks(&opened, area);

        assert_eq!(clicks.len(), 4);
        assert_eq!(
            clicks[3],
            (Rect::new(0, HEAD_ROWS, 80, 1), PullSpot::Commit(0))
        );
        assert_eq!(
            pull_mouse(&mut opened, PullSpot::Commit(0), None),
            PullFlow::Done
        );
        assert!(!opened.in_commits());
    }

    fn placed(view: &PullView) -> Vec<(&str, &str, &str, NoteKind)> {
        let patch = &view.screens[0].as_ref().expect("all changes").patch;
        let notes = patch.lines.iter().zip(&patch.notes);

        notes
            .flat_map(|(line, notes)| {
                let code = code(line).unwrap_or_default();

                notes.iter().map(move |note| {
                    let LineNote { head, body, kind } = note;

                    (code, head.as_str(), body.as_str(), *kind)
                })
            })
            .collect()
    }

    #[test]
    fn the_tab_row_marks_the_active_tab_and_counts() {
        let line = tabs_line([0, 2, 3], 2).to_string();

        assert_eq!(line, "  Overview 0   Checks 2   Changes 3  ");
    }

    #[test]
    fn the_overview_draws_markdown() {
        let mut detail = reviewed();

        detail.body = "## Why\n\n- [x] **done** in `q`\n\n<!-- hidden -->".to_owned();
        detail.notes[0].body = "| a |\n|---|\n| b |".to_owned();

        let opened = landed(detail, "");
        let view = opened.view.as_ref().expect("view");

        for width in [0, 1, 7, 40] {
            let page = overview_page(view, width);
            let count = page.lines.len();

            assert!(page.items.iter().all(|(range, _)| range.end <= count));
        }

        let lines: Vec<String> = overview_page(view, 40)
            .lines
            .iter()
            .map(Line::to_string)
            .collect();
        let text = lines.join("\n");

        assert!(text.contains("☑ done in q"), "{text}");
        assert!(text.contains("│ a │"), "{text}");

        for source in ["**", "`", "##", "[x]", "|--", "hidden"] {
            assert!(!text.contains(source), "{source} in {text}");
        }
    }

    #[test]
    fn markdown_leaves_the_last_column_free() {
        let text = format!("## Why\n\n```rust\n{0}\n```\n\n{0}", "x".repeat(200));

        for (indent, width) in [(0, 40), (2, 40), (4, 100)] {
            let mut page = OverviewPage::new(width);

            assert!(page.push_markdown(&text, indent));

            let widest = page.lines.iter().map(Line::width).max();

            assert_eq!(widest, Some(width - 1), "indent {indent}");
        }

        assert!(OverviewPage::new(0).push_markdown(&text, 4));
    }

    #[test]
    fn a_kept_page_is_built_again_when_it_has_to_be() {
        let mut opened = landed(reviewed(), "");
        let view = opened.view.as_mut().expect("view");
        let is_kept = |view: &mut PullView, width: usize| {
            let kept = view.overview.is_some();
            let mark = Line::raw("kept");

            if let Some(page) = &mut view.overview {
                page.lines.push(mark.clone());
            }

            kept && kept_page(view, width).lines.last() == Some(&mark)
        };

        kept_page(view, 40);
        assert!(is_kept(view, 40));
        assert!(!is_kept(view, 41));
        assert!(is_kept(view, 41));

        view.drafts = vec![draft("f", 2..=2, "why c")];
        place_notes(view);
        assert!(!is_kept(view, 41));

        let lines = &kept_page(view, 41).lines;

        assert!(lines.iter().any(|line| line.to_string().contains("why c")));
    }

    #[test]
    fn what_is_not_loaded_is_counted() {
        let mut detail = reviewed();

        assert_eq!(hidden_label(&detail), None);

        detail.hidden_commits = 312;
        detail.threads.hidden = 1;
        detail.threads.list[0].hidden_comments = 7;

        let commits = detail.commits.len();
        let opened = landed(detail, "");
        let view = opened.view.as_ref().expect("view");
        let summary = status_line(view, 100).to_string();
        let label = "too many to load, see GitHub: 312 commits, 1 review thread, 7 thread comments";

        assert!(summary.contains(&format!("{commits} of {} commits", commits + 312)));
        assert!(
            overview_page(view, 100)
                .lines
                .iter()
                .any(|line| line.to_string() == label)
        );
    }

    #[test]
    fn a_description_with_nothing_to_show_says_so() {
        for body in ["", "<!-- a template -->"] {
            let mut detail = detail(12);

            detail.body = body.to_owned();

            let opened = landed(detail, "");
            let page = overview_page(opened.view.as_ref().expect("view"), 40);

            assert!(
                page.lines
                    .iter()
                    .any(|line| line.to_string() == "no description"),
                "{body:?}"
            );
        }
    }

    #[test]
    fn the_conversation_follows_the_body_in_the_overview() {
        let text = |detail: PrDetail| -> Vec<String> {
            let opened = landed(detail, "");
            let view = opened.view.as_ref().expect("view");

            overview_page(view, 40)
                .lines
                .iter()
                .map(|line| line.to_string().trim_end().to_owned())
                .collect()
        };

        assert!(!text(detail(12)).iter().any(|line| line == "Conversation"));

        let lines = text(reviewed());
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
        assert_eq!(lines[at - 1], "─".repeat(39));
        assert_eq!(
            lines[at + 1..],
            [
                "",
                "al · approved · 1 hour ago",
                "  ok",
                "  src/x.rs R1-R3 · outdated",
                "       2    2   a",
                "       3      ▌ b",
                "            3 ▌ c",
                "       4    4   d",
                "    use a slice",
                "",
            ]
        );

        let mut resolved = reviewed();

        resolved.threads.list[0].is_resolved = true;

        let lines = text(resolved);

        assert_eq!(
            lines[lines.len() - 2..],
            ["  src/x.rs R1-R3 · outdated · resolved", ""]
        );
    }

    fn reviewed() -> PrDetail {
        let mut noted = detail(12);

        noted.notes = vec![gh::Note {
            id: "PRR_1".to_owned(),
            author: "al".to_owned(),
            age: "1 hour ago".to_owned(),
            at: 0,

            verdict: Some(Verdict::Approved),
            body: "ok".to_owned(),
            is_own: false,
        }];

        let comment = |review: &str, body: &str| gh::ThreadComment {
            id: format!("PRRC of {review}"),
            author: "al".to_owned(),
            age: "1 hour ago".to_owned(),

            body: body.to_owned(),
            review: review.to_owned(),
            is_own: true,
        };

        let mut thread = gh::Thread::sample("src/x.rs", (Side::Right, 3), "");

        thread.start = (Side::Right, 1);
        thread.is_outdated = true;
        thread.hunk = "@@ -1,4 +1,4 @@\n z\n a\n-b\n+c\n d".to_owned();
        thread.comments = vec![comment("PRR_1", "use a slice"), comment("PRR_2", "later")];
        noted.threads.list = vec![thread];

        noted
    }

    #[test]
    fn the_comment_under_the_cursor_is_edited_when_it_is_yours() {
        let mut noted = reviewed();

        noted.threads.viewer = "bo".to_owned();
        noted.notes[0].author = "bo".to_owned();

        let mut opened = landed(noted, "");
        let view = opened.view.as_mut().expect("view");
        let press = |view: &PullView, item| amend_item(view, item, false);
        let notice = |text: &str| PullFlow::Notice(text.to_owned());
        let edit = |kind, id: &str, old: &str| {
            PullFlow::Edit(Edit {
                kind,
                id: id.to_owned(),
                old: old.to_owned(),
            })
        };

        view.drafts = vec![draft("src/x.rs", 1..=1, "nit")];

        assert_eq!(press(view, OverviewItem::Top), notice(NO_COMMENT));
        assert_eq!(press(view, OverviewItem::Draft(0)), PullFlow::Redraft(0));
        assert_eq!(
            press(view, OverviewItem::Note(0)),
            edit(EditKind::Review, "PRR_1", "ok")
        );
        assert_eq!(
            press(view, OverviewItem::Comment(0, 1)),
            edit(EditKind::Reply, "PRRC of PRR_2", "later")
        );
        assert_eq!(
            amend_item(view, OverviewItem::Note(0), true),
            notice(COMMENT_BUSY)
        );

        view.detail.threads.list[0].comments[1].is_own = false;
        view.detail.notes[0].author = "al".to_owned();

        assert_eq!(press(view, OverviewItem::Comment(0, 1)), notice(NOT_YOURS));
        assert_eq!(press(view, OverviewItem::Note(0)), notice(NOT_YOURS));

        view.detail.threads.list[0].is_resolved = true;
        view.detail.threads.viewer.clear();

        for item in [OverviewItem::Comment(0, 0), OverviewItem::Note(0)] {
            assert!(matches!(press(view, item), PullFlow::Notice(_)));
            assert_ne!(press(view, item), notice(NOT_YOURS));
        }
    }

    #[test]
    fn the_overview_names_the_reviewers_when_there_are_any() {
        let text = |detail: PrDetail| -> Vec<String> {
            let opened = landed(detail, "");
            let page = overview_page(opened.view.as_ref().expect("view"), 60);

            page.lines.iter().map(Line::to_string).collect()
        };
        let mut asked = reviewed();

        asked.asked = vec!["acme/core".to_owned()];

        assert_eq!(
            text(asked)[..2],
            [
                "reviewers  al approved · acme/core waiting",
                "https://github.com/o/r/pull/12"
            ]
        );
        assert_eq!(text(detail(12))[0], "https://github.com/o/r/pull/12");
    }

    #[test]
    fn pending_comments_list_in_the_overview_and_count_in_the_summary() {
        let mut opened = landed(detail(12), "");

        let view = opened.view.as_mut().expect("view");

        view.drafts = vec![draft("src/x.rs", 10..=14, "Use a slice.\nThen sort.")];

        let lines: Vec<String> = overview_page(view, 60)
            .lines
            .iter()
            .map(Line::to_string)
            .collect();

        assert!(lines.contains(&"Pending review · 1 comment".to_owned()));
        assert!(lines.contains(&"  src/x.rs R10-R14  Use a slice.".to_owned()));
        assert!(
            status_line(view, 100)
                .to_string()
                .contains(" · 1 pending · ")
        );
    }

    #[test]
    fn the_title_and_the_number_stay_in_a_narrow_window() {
        let mut detail = detail(12);
        let title = |detail: &PrDetail, width| title_line(detail, width).to_string();

        assert_eq!(title(&detail, 80), "  open   rxb: diff: PRs tab  #12");
        assert_eq!(title(&detail, 28), "  open   rxb: diff: P…  #12");

        detail.pr.title = "漢字漢字漢字漢字漢字漢字".to_owned();

        for width in 20..60 {
            let line = title(&detail, width);

            assert!(line.width() <= width, "{line} in {width}");
            assert!(line.ends_with("  #12"), "{line}");
        }
    }

    #[test]
    fn the_age_goes_first_then_the_branch_is_cut_then_the_target_goes() {
        let mut detail = detail(12);

        detail.pr.branch = "move-upvars-to-locals-for-tests".to_owned();

        let meta = |width| meta_line(&detail, width).to_string();

        assert_eq!(
            meta(80),
            " shvdx · move-upvars-to-locals-for-tests → main · updated 4 minutes ago"
        );
        assert_eq!(meta(60), " shvdx · move-upvars-to-locals-for-tests → main");
        assert_eq!(meta(36), " shvdx · move-upva…for-tests → main");
        assert_eq!(meta(26), " shvdx · move-upv…r-tests");
    }

    #[test]
    fn whole_parts_leave_the_status_from_the_end() {
        let mut opened = landed(reviewed(), "");
        let view = opened.view.as_mut().expect("view");

        view.drafts = vec![draft("f", 1..=1, "nit")];

        let status = |width| status_line(view, width).to_string();
        let full = status(200);

        for width in 1..100 {
            let line = status(width);

            assert!(full.starts_with(&line), "{line} in {width}");
            assert!(!line.ends_with([' ', '·']), "{line} in {width}");
        }
    }

    #[test]
    fn conflicts_show_while_the_pull_request_is_open() {
        let mut detail = detail(12);

        detail.has_conflicts = true;

        let mut opened = landed(detail, "");
        let view = opened.view.as_mut().expect("view");

        assert!(
            status_line(view, 100)
                .to_string()
                .contains("conflicts with main · ")
        );

        view.detail.pr.state = PrState::Merged;
        assert!(
            !status_line(view, 100)
                .to_string()
                .contains("conflicts with")
        );
    }

    #[test]
    fn long_text_is_cut_to_its_columns() {
        assert_eq!(cut_middle("abcdefgh", 8), "abcdefgh");
        assert_eq!(cut_middle("abcdefgh", 6), "abc…gh");
        assert_eq!(cut_middle("漢字漢字", 6), "漢…字");
        assert_eq!(cut_middle("abc", 0), "…");
        assert_eq!(cut_end("one two", 5), "one…");
        assert_eq!(cut_end("one", 3), "one");
    }
}
