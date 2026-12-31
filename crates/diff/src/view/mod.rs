mod branches;
mod commits;
mod copy;
mod diff_tab;
mod header;
mod issue;
mod issues;
mod keys;
mod log;
mod popups;
mod prs;
mod pull;
mod pull_checks;
mod pull_finish;
mod pull_overview;
mod pull_review;
mod pull_reviewers;
mod pull_threads;
mod render;
mod review_list;
mod screen;
mod search;
mod stash;

use std::{
    borrow::Cow,
    fs,
    io::{self, Write},
    iter, mem,
    ops::{Range, RangeInclusive},
    panic,
    process::ExitStatus,
    slice, thread,
    time::{Duration, Instant},
};

use open::Pictures;
use ratatui::{
    DefaultTerminal, Frame,
    backend::CrosstermBackend,
    crossterm::{
        event::{
            DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
            KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        },
        execute,
        terminal::{
            Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
            enable_raw_mode,
        },
    },
    layout::{Margin, Position, Rect, Size},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders},
};
use text::{
    RETURN_MARK, breaks, clip, code_cols, copy, line_cols, printable, symbol_cols, text_cols,
    word_wrap,
};
use theme::Events;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[cfg(test)]
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

use crate::{
    self as diff, Branch, Change, Commit, Detail, Job, LogPage, Stage, Work, binary::Version,
    comments::Comment, palette, tree::Entry,
};

use branches::*;
use commits::*;
use copy::*;
use diff_tab::*;
use header::*;
use issue::*;
use issues::*;
use keys::*;
use log::*;
use popups::*;
use prs::*;
use pull::*;
use pull_checks::*;
use pull_finish::*;
use pull_overview::*;
use pull_review::*;
use pull_reviewers::*;
use pull_threads::*;
use render::*;
use review_list::*;
use screen::*;
use search::*;
use stash::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Tab {
    Diff,
    Commits,
    Prs,
    Issues,
}

const TAGS: [(Tab, &str); 4] = [
    (Tab::Diff, "Diff"),
    (Tab::Commits, "Commits"),
    (Tab::Prs, "PRs"),
    (Tab::Issues, "Issues"),
];

const IDLE_TICK: Duration = Duration::from_secs(1);
const IDLE_RELOAD: Duration = Duration::from_secs(5);
const WHEEL_ROWS: usize = 3;
const TALL_ROWS_MIN: u16 = 20;

const LIST_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "space stage",
    "/ find",
    "r reload",
    "f/p/P sync",
    "l/h fold",
    "\\ tree",
    "s split",
    "tab tabs",
    "]/[ section",
    "e edit",
    "c commit",
    "S stash",
    "R review",
    ": cmd",
    "? help",
    "q quit",
];

const DIFF_HINTS: &[&str] = &[
    "j/k",
    "]/[ change",
    "space stage",
    "/ find",
    "V/y copy",
    "c comment",
    "R review",
    "r reload",
    "f/p/P sync",
    "^d/^u",
    "gg/G",
    "\\ tree",
    "s split",
    "esc files",
    "e edit",
    ": cmd",
    "? help",
    "q quit",
];

const REVIEW_HINTS: &[&str] = &[
    "j/k",
    "x remove",
    "a amend",
    "y copy all",
    "esc back",
    "? help",
    "q quit",
];

const BRANCH_HINTS: &[&str] = &[
    "j/k",
    "space switch",
    "/ find",
    "]/[ section",
    "r reload",
    "f/p/P sync",
    "c commit",
    ": cmd",
    "? help",
    "q quit",
];

const STASH_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "space take back",
    "a take back, keep",
    "d d delete",
    "]/[ section",
    "r reload",
    "c commit",
    ": cmd",
    "? help",
    "q quit",
];

const STASHED_HINTS: &[&str] = &[
    "j/k",
    "]/[ change",
    "enter open",
    "/ find",
    "V/y copy",
    "\\ tree",
    "s split",
    "esc back",
    "? help",
    "q quit",
];

const CONFLICT_HINTS: &[&str] = &[
    "j/k",
    "o ours",
    "t theirs",
    "space resolved",
    "e edit",
    "s split",
    "/ find",
    "? help",
    "q quit",
];

const COMMIT_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "h/l panes",
    "space switch",
    "/ find",
    "r reload",
    "\\ branches",
    "tab tabs",
    ": cmd",
    "? help",
    "q quit",
];

const PR_HINTS: &[&str] = &[
    "j/k",
    "enter apply",
    "h/l panes",
    "/ find",
    "r reload",
    "tab tabs",
    ": cmd",
    "? help",
    "q quit",
];

const PULL_HINTS: &[&str] = &[
    "j/k move",
    "enter go to line",
    "c comment",
    "a edit",
    "1-3 h/l tabs",
    "esc back",
    "r reload",
    "tab tabs",
    "R review",
    "M merge",
    "o browser",
    "? help",
    "q quit",
];

const ISSUE_HINTS: &[&str] = &[
    "j/k move",
    "c comment",
    "a edit",
    "esc back",
    "r reload",
    "tab tabs",
    "o browser",
    ": cmd",
    "? help",
    "q quit",
];

const CHECK_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "1-3 h/l tabs",
    "esc back",
    "r reload",
    "R review",
    "o browser",
    "? help",
    "q quit",
];

const CHANGES_HINTS: &[&str] = &[
    "j/k",
    "enter files",
    "\\ tree",
    "1-3 h/l tabs",
    "esc back",
    "r reload",
    "R review",
    "o browser",
    "? help",
    "q quit",
];

const PR_FILES_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "/ find",
    "\\ tree",
    "s split",
    "1-3 h/l tabs",
    "esc commits",
    "Y link",
    "o browser",
    "q quit",
];

const PR_DIFF_HINTS: &[&str] = &[
    "j/k",
    "]/[ change",
    "/ find",
    "V/y copy",
    "^d/^u",
    "gg/G",
    "s split",
    "1-3 h/l tabs",
    "esc files",
    "c comment",
    "enter thread",
    "Y link",
    "o browser",
    "q quit",
];

const PROMPT_HINTS: &[&str] = &["enter keep", "esc cancel"];
const COMMAND_HINTS: &[&str] = &["tab/↑ older", "↓ newer", "enter run", "esc cancel"];
const HELP_HINTS: &[&str] = &["j/k scroll", "g/G top/bottom", "esc close"];
const OUTPUT_HINTS: &[&str] = &["j/k scroll", "y copy all", "esc close"];

const HELP_TAIL: &str = "? help  q quit";

const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "anywhere",
        &[
            ("tab / S-tab", "switch tab"),
            ("r", "reload changes, branches, log"),
            ("f / p / P", "fetch / pull / push (diff tab)"),
            ("/", "find in the focused pane"),
            ("n / N", "next / previous match"),
            ("e", "edit the file in your editor (diff tab)"),
            (
                "c",
                "commit staged changes, or a merge (diff tab, in the file list)",
            ),
            ("S", "stash changes, asks what and a name (diff tab)"),
            ("R", "review your comments (diff tab)"),
            (":", "run a shell command"),
            ("?", "this help"),
            ("q", "quit"),
        ],
    ),
    (
        "file tree",
        &[
            ("j / k", "move"),
            ("gg / G", "top / bottom"),
            ("] / [", "next / previous section (diff tab)"),
            ("enter / l", "open file, toggle folder"),
            ("h", "fold folder, go to parent"),
            ("space", "stage / unstage file or folder"),
            ("space", "switch branch (branches section)"),
            ("enter", "show what is in a stash; esc goes back"),
            ("space", "take a stash back and remove it"),
            ("a", "take a stash back and keep it"),
            ("d d", "delete a stash"),
            ("\\", "hide / show tree; hidden, it opens with esc"),
            ("s", "split / inline diff"),
            ("esc", "clear find"),
            ("M A D R", "modified, added, deleted, renamed"),
            ("U ?", "in conflict, new and unknown to git"),
        ],
    ),
    (
        "diff",
        &[
            ("j / k", "move"),
            ("^d / ^u  ^f / ^b", "half page / page"),
            ("gg / G", "top / bottom"),
            ("] / [", "next / previous change"),
            ("space", "stage / unstage change or selection"),
            ("V", "select lines"),
            ("y", "copy code"),
            ("c", "comment on the line or selection (diff tab)"),
            ("esc", "clear selection, find; back to files"),
        ],
    ),
    (
        "review of your comments",
        &[
            ("j / k", "move"),
            ("gg / G", "top / bottom"),
            ("x", "remove the comment"),
            ("a", "amend the comment"),
            ("y", "copy all comments with their code, for an agent"),
            ("esc", "back to the diff"),
        ],
    ),
    (
        "commits",
        &[
            ("j / k", "move"),
            ("enter", "open commit, load branch"),
            ("h / l", "branches / log"),
            ("space", "switch to branch (branch pane)"),
            ("\\", "hide / show branches"),
            ("esc", "close commit, clear find"),
        ],
    ),
    (
        "pull requests",
        &[
            ("j / k", "move"),
            ("gg / G", "top / bottom"),
            ("enter", "apply the status or author, go to the list"),
            ("h / l", "filters / list"),
            ("esc", "clear find; back to the filters"),
            ("/", "find in the list: number, title, author, branch"),
            ("n / N", "next / previous match"),
            ("enter", "open the pull request (in the list)"),
            ("1-3 / h l", "pull request tabs: jump / previous, next"),
            ("enter", "changes: commit → its files → a file's diff"),
            ("esc", "changes: diff → files → commits"),
            (
                "enter",
                "checks: expand a job; on a step, open it in the browser",
            ),
            ("o", "open the pull request in the browser"),
            ("R", "send the review: comment / approve / request changes"),
            (
                "Y",
                "pull request diff: copy a link to the line, selection or file",
            ),
            (
                "c",
                "pull request diff: pending review comment on the line or selection",
            ),
            (
                "enter",
                "pull request diff: the line's threads; r reply, x resolve",
            ),
            (
                "j / k",
                "overview: move through the description and conversation",
            ),
            (
                "enter",
                "overview: go to a review comment's line in the changes",
            ),
            (
                "c",
                "overview: comment on the pull request; it posts right away",
            ),
            (
                "a",
                "overview: edit your comment under the cursor, or a pending one",
            ),
            (
                "d d",
                "overview: delete the pending comment under the cursor",
            ),
            (
                "M",
                "merge, squash, rebase or close the pull request; asks first",
            ),
            ("esc", "close the pull request"),
            ("r", "load pull requests again"),
        ],
    ),
    (
        "issues",
        &[
            ("j / k", "move"),
            ("gg / G", "top / bottom"),
            ("enter", "apply the status or label, go to the list"),
            ("h / l", "filters / list"),
            ("esc", "clear find; back to the filters"),
            ("/", "find in the list: number, title, author, label"),
            ("n / N", "next / previous match"),
            ("enter", "open the issue (in the list)"),
            ("j / k", "in an issue: move through the text and comments"),
            ("c", "comment on the issue; it posts right away"),
            ("a", "edit your comment under the cursor"),
            ("o", "open the issue in the browser"),
            ("esc", "close the issue"),
            ("r", "load issues again"),
        ],
    ),
    (
        "conflicts",
        &[
            ("o", "take ours for the file or folder"),
            ("t", "take theirs for the file or folder"),
            ("space", "mark resolved once no markers are left"),
            ("s", "ours | theirs side by side"),
        ],
    ),
    (
        "mouse",
        &[
            ("click", "pick a tab, file, folder, stash, branch or commit"),
            ("drag", "select and copy code, a header or an overview"),
            ("space / c", "after a drag in a diff: act on its lines"),
            ("wheel", "scroll the pane under the pointer"),
            (
                "shift drag",
                "terminal's own text select (option in some terminals)",
            ),
        ],
    ),
    (
        "git output",
        &[("j / k", "scroll"), ("y", "copy all"), ("esc", "close")],
    ),
];

enum Act {
    Stay,
    Open,
    Switch(usize),
}

enum Flow {
    Quit,
    Done,
    Pass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Branches,
    Commits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    List,
    Diff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Tab(Tab),
    View,
    Files,
    File(usize),
    Stashes,
    Stash(usize),
    Branches,
    Branch(usize),
    Log,
    Commit(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Files,
    Stash,
    Branches,
}

#[derive(Default)]
struct OpenedScreens {
    commit: Option<Screen>,
    stash: Option<Screen>,
}

struct State {
    events: Events,

    work: Screen,
    opened: OpenedScreens,
    tab: Tab,

    history: History,
    branches: Vec<Branch>,
    stashes: Stashes,
    stash_ask: Option<StashAsk>,

    pulls: Pulls,
    issues: Issues,

    comments: Vec<Comment>,
    review: Option<ReviewList>,

    job: Option<Job>,
    notice: Option<String>,
    output: Option<Output>,

    find: String,
    prompt: Option<Prompt>,
    command: Option<CommandLine>,
    commands: Vec<String>,

    pictures: Pictures<Version>,
    drawn: Vec<(usize, Rect)>,
    spots: Vec<(Rect, Spot)>,
    head_drag: HeadDrag,

    help: Option<usize>,
    pending_g: bool,
    pending_quit: bool,

    section: Section,
    reloading: bool,
    hides_files: bool,
    prs_only: bool,
}

impl State {
    fn new(tab: Tab, patch: Patch, log: LogPage, branches: Vec<Branch>, job: Option<Job>) -> State {
        let (commands, notice) = match diff::load_commands() {
            Ok(commands) => (commands, None),
            Err(err) => (Vec::new(), Some(format!("command history not read: {err}"))),
        };

        State {
            events: Events::default(),

            work: Screen::new(patch),
            opened: OpenedScreens::default(),
            tab,

            history: History::new(Log::new(log), &branches),
            branches,
            stashes: Stashes::default(),
            stash_ask: None,

            pulls: Pulls::new(),
            issues: Issues::new(),

            comments: Vec::new(),
            review: None,

            job,
            notice,
            output: None,

            find: String::new(),
            prompt: None,
            command: None,
            commands,

            pictures: Pictures::new(|version: &Version| version.bytes(diff::root())),
            drawn: Vec::new(),
            spots: Vec::new(),
            head_drag: HeadDrag::default(),

            help: None,
            pending_g: false,
            pending_quit: false,

            section: Section::Files,
            reloading: false,
            hides_files: false,
            prs_only: false,
        }
    }
}

struct Layout {
    in_log: bool,
    in_branches: bool,
    in_stashes: bool,

    head_rows: usize,
    height: usize,
    list_cols: usize,
    view_width: usize,
    range: Range<usize>,
}

impl Layout {
    fn view(&self) -> Rect {
        Rect {
            x: 1 + self.list_cols as u16,
            y: 1 + self.head_rows as u16,
            width: self.view_width as u16,
            height: self.height as u16,
        }
    }

    fn is_narrow(&self) -> bool {
        is_narrow(self.list_cols + self.view_width)
    }
}

pub struct Opening {
    pub pull: Option<u32>,
    pub prs_only: bool,
}

pub fn run(
    tab: Tab,
    work: Work,
    log: LogPage,
    branches: Vec<Branch>,
    job: Option<Job>,
    opening: Opening,
) -> io::Result<()> {
    if opening.prs_only {
        assert_eq!(tab, Tab::Prs);
        assert!(job.is_none());
    }

    theme::watch_end();

    let mut terminal = ratatui::init();
    release_mouse_on_panic();

    let patch = Patch::of_work(work, diff::NEW_FILES_PAGE);
    let result = event_loop(&mut terminal, tab, patch, log, branches, job, opening);
    let released = mouse(false);

    ratatui::restore();

    result.and(released)
}

fn release_mouse_on_panic() {
    let hook = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        if open::is_working() {
            return;
        }

        _ = mouse(false);
        hook(info);
    }));
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    tab: Tab,
    patch: Patch,
    log: LogPage,
    branches: Vec<Branch>,
    job: Option<Job>,
    opening: Opening,
) -> io::Result<()> {
    let mut state = State::new(tab, patch, log, branches, job);

    execute!(io::stdout(), Clear(ClearType::All))?;

    state.events = Events::start()?;
    state.prs_only = opening.prs_only;

    if let Some(number) = opening.pull {
        state.pulls.open(number);
    }

    if is_narrow(terminal.size()?.width.saturating_sub(2).into()) {
        start_in_lists(&mut state);
    }

    let stamp = read_checkout(&mut state);

    mouse(true)?;

    let ended = until_quit(terminal, &mut state, stamp);
    let left = state.pictures.leave(&mut io::stdout());

    ended.and(left)?;
    state.events.settle()
}

fn start_in_lists(state: &mut State) {
    state.history.focus = Pane::Commits;
    state.pulls.start_in_list();
    state.issues.start_in_list();
}

fn until_quit(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    mut stamp: Option<u64>,
) -> io::Result<()> {
    let mut input_at = Instant::now();
    let mut checked_at = Instant::now();

    while !theme::is_asked_to_end() {
        finish_job(state)?;
        land_synced(state)?;
        land_log(state);

        let layout = layout(state, terminal.size()?);

        if !draw_all(terminal, state, &layout)? {
            continue;
        }

        if state.reloading {
            reload_now(state);
            continue;
        }

        if scroll_dragged(state, &layout) {
            continue;
        }

        let tick = tick_of(state, &layout);

        let Some(event) = state.events.next(tick)? else {
            on_idle(state, &mut stamp, input_at, &mut checked_at)?;
            continue;
        };

        input_at = Instant::now();

        let key = match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => key,
            Event::Mouse(event) => {
                on_mouse(state, &layout, event)?;
                continue;
            }
            _ => continue,
        };

        if let Flow::Quit = on_key(terminal, state, &layout, key)? {
            break;
        }
    }

    Ok(())
}

fn read_checkout(state: &mut State) -> Option<u64> {
    if state.prs_only {
        return None;
    }

    let stamp = diff::stamp(state.work.patch.new_files_max).ok();

    state.history.head = diff::head_branch();
    state.history.sync = diff::ahead_behind();

    let stashed = load_stashes(state);

    note_failed(state, stashed);
    load_comments(state);

    stamp
}

fn draw_all(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    layout: &Layout,
) -> io::Result<bool> {
    load_pictures(state, layout, terminal.size()?)?;

    let area = terminal.get_frame().area();
    let drawn = terminal.draw(|frame| draw_frame(frame, state, layout))?;
    let was_cleared = drawn.area != area;

    if was_cleared {
        state.pictures.leave(&mut io::stdout())?;
    }

    Ok(!was_cleared)
}

fn load_pictures(state: &mut State, layout: &Layout, size: Size) -> io::Result<()> {
    let body = Rect::from((Position::ORIGIN, size)).inner(Margin::new(1, 1));
    let versions = shown_versions(state, layout);

    state.pictures.show(versions);
    state.pictures.lay_out(picture_area(body, layout));

    state.pictures.load(&mut io::stdout())
}

fn shown_versions(state: &State, layout: &Layout) -> Vec<(&'static str, Version)> {
    let has_file = matches!(state.tab, Tab::Diff | Tab::Commits);

    if !has_file || layout.in_log || layout.view_width == 0 || in_review(state) {
        return Vec::new();
    }

    let Screen { patch, nav, .. } = current(state);

    let range = file_range(
        patch.lines.len(),
        &patch.rows,
        &patch.files,
        nav.selected,
        false,
    );

    let binary = patch.lines[range].iter().find_map(|line| match line {
        diff::Line::Binary(binary) => Some(binary),
        _ => None,
    });
    let Some(binary) = binary else {
        return Vec::new();
    };

    let path = file_path(&patch.lines, patch.files[nav.selected]);
    let can_show = |version: &&Version| {
        version
            .size()
            .is_some_and(|size| state.pictures.can_show(path, size))
    };

    [("old", &binary.old), ("new", &binary.new)]
        .into_iter()
        .filter_map(|(name, version)| {
            let version = version.as_ref().filter(can_show)?;

            Some((name, version.clone()))
        })
        .collect()
}

fn finish_job(state: &mut State) -> io::Result<()> {
    let popup = state.output.as_mut();
    let finished = state
        .job
        .as_mut()
        .and_then(|running| drain_job(running, popup));

    let Some(status) = finished else {
        return Ok(());
    };

    let running = state.job.take().expect("finished job is running");
    let exit = exit_label(&status);
    let title = running.title.unwrap_or_default();
    let note = match &status {
        Ok(code) if code.success() => running.done.to_owned(),
        Ok(_) => failure(&io::Error::other(running.text.clone())),
        Err(err) => err.to_string(),
    };

    state.notice = Some(format!("{exit} · {note}"));

    if running.is_live {
        if let Some(popup) = state.output.as_mut()
            && popup.is_live
        {
            popup.title = format!("{title} · {exit}");
        }
    } else if !title.is_empty() && !running.text.is_empty() {
        state.output = Some(Output {
            title: format!("{title} · {exit}"),
            text: running.text,
            top: 0,
            follow: false,
            is_live: false,
        });
        mouse(false)?;
    }

    let reloaded = reload_all(state);

    note_failed(state, reloaded);

    Ok(())
}

fn note_failed(state: &mut State, result: io::Result<()>) {
    if let Err(err) = result {
        state.notice = Some(failure(&err));
    }
}

fn land_synced(state: &mut State) -> io::Result<()> {
    let landed = [
        sync_pulls(&mut state.pulls, state.tab),
        sync_issues(&mut state.issues, state.tab),
    ];

    for synced in landed.into_iter().flatten() {
        tell(state, synced)?;
    }

    Ok(())
}

fn land_log(state: &mut State) {
    if let Err(err) = state.history.land_rest() {
        state.notice = Some(format!("older commits not read: {}", failure(&err)));
    }
}

fn tell(state: &mut State, synced: Synced) -> io::Result<()> {
    match synced {
        Synced::Notice(note) => state.notice = Some(note),
        Synced::Failed { title, text } => show_failure(state, title, text)?,
    }

    Ok(())
}

fn show_failure(state: &mut State, title: String, text: String) -> io::Result<()> {
    assert!(!title.is_empty());
    assert!(!text.is_empty());

    state.notice = Some(title.clone());
    state.output = Some(Output {
        title,
        text,
        top: 0,
        follow: false,
        is_live: false,
    });

    mouse(false)
}

fn tick_of(state: &mut State, layout: &Layout) -> Duration {
    let tick = if let Some(wait) = state.pictures.wait() {
        wait
    } else if is_waiting(state) {
        Duration::from_millis(100)
    } else {
        IDLE_TICK
    };

    let pane = drag_pane(&state.drawn, layout);

    let tick = tick.min(current(state).text_drag.wait(pane));

    open_texts(state)
        .map(|(page, nav)| page.wait(nav))
        .fold(tick, Duration::min)
}

fn is_waiting(state: &State) -> bool {
    let log = &state.history.log;
    let wants_log = state.tab == Tab::Commits && log.wants_rest();

    let is_loading = state.pulls.is_loading() || state.issues.is_loading();

    state.job.is_some() || is_loading || wants_log || log.is_loading()
}

fn on_idle(
    state: &mut State,
    stamp: &mut Option<u64>,
    input_at: Instant,
    checked_at: &mut Instant,
) -> io::Result<()> {
    let is_text_held = open_texts(state).any(|(page, _)| page.is_held());
    let is_held = current(state).text_drag.is_held || state.head_drag.is_held || is_text_held;

    if !is_waiting(state) && !is_held && state.pictures.wait().is_none() {
        state.events.ask_again()?;
    }

    if state.tab == Tab::Commits && state.history.log.wants_rest() {
        let rev = state.history.rev(&state.branches);

        state.history.load_rest(rev);
    }

    if !state.prs_only
        && is_quiet(state)
        && input_at.elapsed() >= IDLE_RELOAD
        && checked_at.elapsed() >= IDLE_RELOAD
    {
        *checked_at = Instant::now();
        reload_if_changed(state, stamp);
    }

    Ok(())
}

fn drain_job(running: &mut Job, mut popup: Option<&mut Output>) -> Option<io::Result<ExitStatus>> {
    while let Ok(feed) = running.receiver.try_recv() {
        match feed {
            diff::Feed::Text(chunk) => {
                if let Some(popup) = popup.as_deref_mut()
                    && running.is_live
                    && popup.is_live
                {
                    popup.text.push_str(&chunk);
                }

                running.text.push_str(&chunk);
            }
            diff::Feed::Done(status) => return Some(status),
        }
    }

    None
}

fn exit_label(status: &io::Result<ExitStatus>) -> String {
    match status {
        Ok(code) => code
            .code()
            .map_or_else(|| "killed".to_owned(), |code| format!("exit {code}")),
        Err(_) => "did not start".to_owned(),
    }
}

fn layout(state: &mut State, size: Size) -> Layout {
    let tab = state.tab;
    let in_log = tab == Tab::Commits && state.opened.commit.is_none();
    let section = shown_section(state);
    let width = (size.width as usize).saturating_sub(2);
    let is_short = size.height < TALL_ROWS_MIN;

    state.history.local_only = tab == Tab::Diff;
    state
        .pulls
        .prepare(width, head_cap(Tab::Prs, size.height as usize), is_short);

    let has_sections = tab == Tab::Diff && state.opened.stash.is_none();
    let in_commits = tab == Tab::Prs && state.pulls.in_commits();

    let Screen {
        patch, nav, head, ..
    } = screen_mut(tab, &mut state.opened, &mut state.pulls, &mut state.work);

    let in_list = nav.focus == Focus::List && !in_commits;
    let is_reading = is_short && !in_list && tab != Tab::Prs;
    let head_rows = head_rows_of(head.len(), tab, size.height as usize, is_reading);
    let height = (size.height as usize).saturating_sub(2 + head_rows);

    let list_cols = if in_list || !state.hides_files {
        let section_cols = if has_sections {
            branch_width_of(&state.history).max(state.stashes.cols())
        } else {
            0
        };

        list_width(patch, section_cols, width, in_list)
    } else {
        0
    };
    let view_width = width.saturating_sub(list_cols);
    let code_cols = if view_width == 0 { width } else { view_width };

    let is_split = nav.is_split;
    let range = file_range(
        patch.lines.len(),
        &patch.rows,
        &patch.files,
        nav.selected,
        is_split,
    );

    settle(nav, range.clone(), height, |at| {
        row_height(patch, is_split, at, code_cols)
    });

    state.history.top = kept_top(state.history.top, state.history.at, height);

    Layout {
        in_log,
        in_branches: has_sections && in_list && section == Section::Branches,
        in_stashes: has_sections && in_list && section == Section::Stash,

        head_rows,
        height,
        list_cols,
        view_width,
        range,
    }
}

fn row_height(patch: &Patch, is_split: bool, at: usize, cols: usize) -> usize {
    let Patch {
        lines,
        marks,
        colors,
        rows,
        notes,
        ..
    } = patch;

    if is_split {
        pair_height(lines, marks, colors, rows[at], cols)
            + row_note_rows(notes, rows[at], cols).len()
    } else {
        row(&lines[at], &marks[at], &colors[at], "", cols).len() + note_rows(&notes[at], cols).len()
    }
}

fn head_rows_of(lines: usize, tab: Tab, height: usize, is_reading: bool) -> usize {
    if lines == 0 {
        return 0;
    }

    let cap = if is_reading { 1 } else { head_cap(tab, height) };

    lines.min(cap) + 1
}

fn head_cap(tab: Tab, height: usize) -> usize {
    if tab == Tab::Prs {
        height * 3 / 5
    } else {
        height / 3
    }
}

fn draw_frame(frame: &mut Frame, state: &mut State, layout: &Layout) {
    let block = frame_block(state, layout, frame.area().width);
    let body = block.inner(frame.area());

    frame.render_widget(block, frame.area());
    state.drawn.clear();
    state.spots = tab_spots(frame.area(), state.prs_only);

    if layout.in_log {
        draw_log(
            frame,
            body,
            &mut state.history,
            &state.branches,
            &state.find,
            &mut state.spots,
        );
    } else if state.tab == Tab::Prs && state.pulls.screen().is_none() {
        draw_pulls(frame, body, &mut state.pulls, &state.find);
    } else if state.tab == Tab::Issues {
        draw_issues(frame, body, &mut state.issues, &state.find);
    } else if in_review(state) {
        draw_review(frame, body, state);
    } else {
        let mut spots = Vec::new();

        state.drawn = draw_screen(frame, body, state, layout, &mut spots);
        state.spots.extend(spots);

        if state.tab == Tab::Prs {
            state.pulls.mark_clicks(body);
        }

        if state.tab == Tab::Prs
            && let Some(message) = state.pulls.pick_message()
        {
            draw_pick_message(frame, body, layout.head_rows as u16, message);
        }
    }

    if !state.head_drag.is_idle() {
        let head = shown_head(state, layout);

        state.head_drag.mark(frame, head);
    }

    if state.tab == Tab::Prs {
        draw_pulls_popup(frame, body, &state.pulls);
    }

    state.pictures.draw_captions(frame.buffer_mut());

    let popups = [
        draw_help(frame, state.help.as_mut()),
        draw_command(frame, state.command.as_ref(), &state.commands),
        draw_output(frame, state.output.as_mut()),
        draw_stash_ask(frame, state.stash_ask.as_ref()),
    ];
    let covered = popups
        .into_iter()
        .filter(|popup| !popup.is_empty())
        .reduce(Rect::union)
        .unwrap_or_default();

    state.pictures.draw(frame.buffer_mut(), covered);
}

fn frame_block(state: &State, layout: &Layout, width: u16) -> Block<'static> {
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = current(state);
    let status_line = status_bar(state, layout);
    let room = (width as usize).saturating_sub(status_line.width() + 3);

    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(palette::rule())
        .title(tabs_title(state.tab, state.prs_only))
        .title_bottom(status_line);

    if let Some(hints) = hint_line(hints_of(state, layout), room, layout.is_narrow()) {
        block = block.title_bottom(hints);
    }

    let query = &state.find;
    let target = state.prompt.as_ref().map_or(
        target_of(
            layout.in_log,
            layout.in_branches,
            state.history.focus,
            nav.focus,
        ),
        |prompt| prompt.target,
    );

    if !in_review(state) && (state.prompt.is_some() || !query.is_empty()) {
        let count = if state.tab == Tab::Prs && state.pulls.screen().is_none() {
            pull_count(&state.pulls, query)
        } else if state.tab == Tab::Issues {
            issue_count(&state.issues, query)
        } else {
            search_count(target, patch, collapsed, *nav, &state.history, query)
        };

        block = block.title(find_title(query, state.prompt.is_some(), &count));
    }

    block
}

fn status_bar(state: &State, layout: &Layout) -> Line<'static> {
    let Screen { patch, nav, .. } = current(state);
    let busy = if state.reloading {
        Some("reloading…".to_owned())
    } else if let Some(running) = &state.job {
        Some(format!("{}…", running.doing))
    } else {
        let busy = match state.tab {
            Tab::Prs => state.pulls.busy().or(state.issues.sending()),
            Tab::Issues => state.issues.busy().or(state.pulls.sending()),
            Tab::Diff | Tab::Commits => state.pulls.sending().or(state.issues.sending()),
        };

        busy.map(|busy| format!("{busy}…"))
    };
    let note = match (busy, &state.notice) {
        (Some(busy), Some(notice)) => Some(format!("{busy} · {notice}")),
        (busy, notice) => busy.or_else(|| notice.clone()),
    };

    let mut status_line = if layout.in_log {
        log_status(&state.history, note.as_deref())
    } else if in_review(state) {
        review_status(state, note.as_deref())
    } else if state.tab == Tab::Prs && state.pulls.screen().is_none() {
        pulls_status(&state.pulls, note.as_deref())
    } else if state.tab == Tab::Issues {
        issues_status(&state.issues, note.as_deref())
    } else if state.tab == Tab::Prs
        && let Some(message) = state.pulls.pick_message()
    {
        Line::from(format!(" {} ", note.unwrap_or(message)))
    } else {
        status(
            &patch.lines,
            &patch.rows,
            &patch.files,
            *nav,
            note.as_deref(),
            layout.is_narrow(),
        )
    };
    let has_room = |line: &Line, extra: &[Span]| {
        let extra_cols: usize = extra.iter().map(Span::width).sum();
        let cols = line.width() + extra_cols + HELP_TAIL.width() + 3;

        !layout.is_narrow() || cols <= layout.list_cols + layout.view_width
    };

    if on_work(state) && !state.comments.is_empty() {
        let count = plural(state.comments.len(), "comment");
        let count = Span::raw(format!("· {count} "));

        if has_room(&status_line, slice::from_ref(&count)) {
            status_line.push_span(count);
        }
    }

    if matches!(state.tab, Tab::Diff | Tab::Commits) {
        let head = head_spans(&state.history);

        if has_room(&status_line, &head) {
            status_line.spans.splice(0..0, head);
        }
    }

    status_line.patch_style(Style::new().fg(Color::Reset))
}

fn log_status(history: &History, notice: Option<&str>) -> Line<'static> {
    let note = note_text(notice);

    if history.log.commits.is_empty() {
        return Line::from(format!(" no commits yet{note} "));
    }

    Line::from(format!(
        " commit {}/{}{note} ",
        history.at + 1,
        history.log.count()
    ))
}

fn note_text(notice: Option<&str>) -> String {
    notice.map_or(String::new(), |notice| format!(" · {notice}"))
}

fn status(
    lines: &[diff::Line],
    rows: &[Row],
    files: &[FileStat],
    nav: Nav,
    notice: Option<&str>,
    is_narrow: bool,
) -> Line<'static> {
    let note = note_text(notice);

    let Some(&stat) = files.get(nav.selected) else {
        return Line::from(format!(" no changes{note} "));
    };

    if is_narrow {
        let at = nav.selected + 1;

        return Line::from(format!(" file {at}/{}{note} ", files.len()));
    }

    let start = stat.line;
    let end = files
        .get(nav.selected + 1)
        .map_or(lines.len(), |next| next.line);
    let line = if nav.is_split {
        rows.get(nav.cursor).map_or(start, |row| row.focus_line())
    } else {
        nav.cursor
    };

    let starts_change = |i: usize| is_change(&lines[i]) && !is_change(&lines[i - 1]);
    let changes = (start + 1..end).filter(|&i| starts_change(i)).count();
    let change = (start + 1..=line.min(end - 1))
        .filter(|&i| starts_change(i))
        .count();

    let number = match &lines[line] {
        diff::Line::Same { new, .. } | diff::Line::Add { new, .. } => format!(" · L{new}"),
        diff::Line::Del { old, .. } => format!(" · L{old}"),
        _ => String::new(),
    };

    Line::styled(
        format!(
            " file {}/{} · change {change}/{changes}{number}{note} ",
            nav.selected + 1,
            files.len(),
        ),
        Style::new(),
    )
}

fn head_spans(history: &History) -> Vec<Span<'static>> {
    let name = history.head.as_deref().unwrap_or("HEAD");
    let mut spans = vec![Span::raw(" "), branch_pill(name)];

    if let Some((ahead, behind)) = history.sync {
        spans.push(Span::raw(format!(" ↑{ahead} ↓{behind}")));
    }

    spans.push(Span::raw(" ·"));

    spans
}

fn branch_pill(name: &str) -> Span<'static> {
    let (bg, text) = palette::tints().branch_band;
    let style = Style::new().fg(text).bg(bg).add_modifier(Modifier::BOLD);

    Span::styled(format!(" {name} "), style)
}

fn tabs_title(active: Tab, prs_only: bool) -> Line<'static> {
    let bands = palette::tints().tab_bands;
    let shown = TAGS
        .iter()
        .zip(bands)
        .filter(|((tab, _), _)| !prs_only || *tab == Tab::Prs);
    let mut spans = vec![Span::raw(" ")];

    for (&(tab, name), (bg, text)) in shown {
        let style = if tab == active {
            Style::new().fg(text).bg(bg).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(Color::Reset)
        };

        spans.push(Span::styled(format!(" {name} "), style));
        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

fn hints_of(state: &State, layout: &Layout) -> &'static [&'static str] {
    let Screen { patch, nav, .. } = current(state);
    let is_conflict =
        state.tab == Tab::Diff && patch.stages.get(nav.selected) == Some(&Stage::Unmerged);
    let in_prs = state.tab == Tab::Prs;
    let in_pr_screen = in_prs && state.pulls.screen().is_some();

    if let Some(ask) = &state.stash_ask {
        return ask.hints();
    }

    match (layout.in_log, nav.focus) {
        _ if state.output.is_some() => OUTPUT_HINTS,
        _ if state.command.is_some() => COMMAND_HINTS,
        _ if state.help.is_some() => HELP_HINTS,
        _ if state.prompt.is_some() => PROMPT_HINTS,
        _ if in_review(state) => REVIEW_HINTS,
        _ if in_pr_screen && state.pulls.in_commits() => CHANGES_HINTS,
        (_, Focus::List) if in_pr_screen => PR_FILES_HINTS,
        (_, Focus::Diff) if in_pr_screen => PR_DIFF_HINTS,
        _ if in_prs && state.pulls.on_checks() => CHECK_HINTS,
        _ if in_prs && state.pulls.is_open() => PULL_HINTS,
        _ if state.tab == Tab::Issues && state.issues.opened.is_some() => ISSUE_HINTS,
        _ if in_prs || state.tab == Tab::Issues => PR_HINTS,
        (true, _) => COMMIT_HINTS,
        (false, Focus::List) if layout.in_branches => BRANCH_HINTS,
        (false, Focus::List) if layout.in_stashes => STASH_HINTS,
        _ if state.tab == Tab::Diff && state.opened.stash.is_some() => STASHED_HINTS,
        (false, _) if is_conflict => CONFLICT_HINTS,
        (false, Focus::List) => LIST_HINTS,
        (false, Focus::Diff) => DIFF_HINTS,
    }
}

fn hint_line(hints: &[&str], room: usize, keeps_help: bool) -> Option<Line<'static>> {
    let (last, rest) = hints.split_last()?;
    let has_help = keeps_help && *last == "q quit" && HELP_TAIL.width() + 2 <= room;
    let last = if has_help { HELP_TAIL } else { last };
    let mut text = String::from(" ");

    for hint in rest.iter().filter(|&&hint| !last.contains(hint)) {
        if text.width() + hint.width() + 2 + last.width() + 1 > room {
            break;
        }

        text.push_str(hint);
        text.push_str("  ");
    }

    text.push_str(last);
    text.push(' ');

    if text.width() > room {
        return None;
    }

    let muted = palette::muted();

    Some(Line::from(Span::styled(text, muted)).right_aligned())
}

fn tab_spots(area: Rect, prs_only: bool) -> Vec<(Rect, Spot)> {
    let shown = TAGS.iter().filter(|(tab, _)| !prs_only || *tab == Tab::Prs);
    let mut x = area.x + 2;
    let mut spots = Vec::new();

    for &(tab, name) in shown {
        let width = name.width() as u16 + 2;

        spots.push((Rect::new(x, area.y, width, 1), Spot::Tab(tab)));
        x += width + 1;
    }

    spots
}

fn reload_now(state: &mut State) {
    state.reloading = false;

    if state.tab == Tab::Prs {
        state.pulls.reload();
        return;
    }

    if state.tab == Tab::Issues {
        state.issues.reload();
        return;
    }

    state.notice = Some(match reload_all(state) {
        Ok(()) => "reloaded".to_owned(),
        Err(err) => failure(&err),
    });
}

fn reload_all(state: &mut State) -> io::Result<()> {
    reload_work(state, true)?;
    load_stashes(state)?;

    let State {
        history, branches, ..
    } = state;

    let shown = history
        .branch
        .map(|branch| branches[branch].refname.clone());
    let cursor = history
        .tree
        .get(history.entry)
        .map(|entry| row_id(entry, branches));
    let folded: Vec<_> = history
        .tree
        .iter()
        .zip(&history.collapsed)
        .filter(|&(_, &is_folded)| is_folded)
        .map(|(entry, _)| row_id(entry, branches))
        .collect();

    *branches = diff::branches()?;

    let head = branches
        .iter()
        .find(|branch| branch.is_head)
        .map(|branch| branch.refname.clone());

    history.set_branches(branches, shown.or(head).as_deref());

    for (k, entry) in history.tree.iter().enumerate() {
        let id = row_id(entry, branches);

        history.collapsed[k] = folded.contains(&id);

        if cursor.as_ref() == Some(&id) {
            history.entry = k;
        }
    }

    let rev = history.rev(branches);

    history.refresh(diff::log(&rev, diff::LOG_FIRST)?);
    history.head = diff::head_branch();
    history.sync = diff::ahead_behind();

    Ok(())
}

fn row_id(entry: &Entry, branches: &[Branch]) -> (usize, String, Option<String>) {
    let refname = entry.file.map(|branch| branches[branch].refname.clone());

    (entry.depth, entry.name.clone(), refname)
}

fn reload_if_changed(state: &mut State, stamp: &mut Option<u64>) {
    let now = diff::stamp(state.work.patch.new_files_max).ok();

    if now.is_none() || now == *stamp {
        return;
    }

    match reload_all(state) {
        Ok(()) => *stamp = now,
        Err(err) => state.notice = Some(failure(&err)),
    }
}

fn in_review(state: &State) -> bool {
    state.tab == Tab::Diff && state.review.is_some()
}

fn on_work(state: &State) -> bool {
    state.tab == Tab::Diff && !in_review(state) && state.opened.stash.is_none()
}

fn is_quiet(state: &State) -> bool {
    state.output.is_none()
        && state.command.is_none()
        && state.prompt.is_none()
        && state.help.is_none()
        && state.stash_ask.is_none()
        && current(state).nav.anchor.is_none()
        && current(state).text_drag.is_idle()
        && state.head_drag.is_idle()
}

fn current(state: &State) -> &Screen {
    let screen = match state.tab {
        Tab::Diff => state.opened.stash.as_ref(),
        Tab::Commits => state.opened.commit.as_ref(),
        Tab::Prs => state.pulls.screen(),
        Tab::Issues => None,
    };

    screen.unwrap_or(&state.work)
}

fn screen_mut<'a>(
    tab: Tab,
    opened: &'a mut OpenedScreens,
    pulls: &'a mut Pulls,
    work: &'a mut Screen,
) -> &'a mut Screen {
    let screen = match tab {
        Tab::Diff => opened.stash.as_mut(),
        Tab::Commits => opened.commit.as_mut(),
        Tab::Prs => pulls.screen_mut(),
        Tab::Issues => None,
    };

    screen.unwrap_or(work)
}

fn current_mut(state: &mut State) -> &mut Screen {
    screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    )
}

fn open_texts(state: &mut State) -> impl Iterator<Item = (&mut OverviewPage, &mut OverviewNav)> {
    [state.pulls.text(), state.issues.text()]
        .into_iter()
        .flatten()
}

fn row_rect(area: Rect, y: u16) -> Rect {
    Rect {
        y,
        height: 1,
        ..area
    }
}

fn failure(err: &io::Error) -> String {
    let text = err.to_string();
    let is_cause = |line: &&str| {
        let line = line.trim_start();

        line.starts_with("fatal:")
            || line.starts_with("error:")
            || line.starts_with("! [")
            || line.starts_with("CONFLICT")
    };

    text.lines()
        .find(is_cause)
        .or(text.lines().last())
        .unwrap_or("git failed")
        .trim()
        .to_owned()
}

fn mouse(capture: bool) -> io::Result<()> {
    if capture {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), DisableMouseCapture)
    }
}

fn step_out<F>(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    title: Option<&str>,
    run: F,
) -> io::Result<io::Result<ExitStatus>>
where
    F: FnOnce() -> io::Result<ExitStatus>,
{
    state.pictures.leave(&mut io::stdout())?;

    suspend(terminal, &mut state.events, title, run)
}

fn suspend<F>(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    title: Option<&str>,
    run: F,
) -> io::Result<io::Result<ExitStatus>>
where
    F: FnOnce() -> io::Result<ExitStatus>,
{
    let mut out = io::stdout();

    events.settle()?;
    execute!(out, DisableMouseCapture, LeaveAlternateScreen)?;
    disable_raw_mode()?;

    if let Some(title) = title {
        writeln!(out, "$ {title}")?;
    }

    let ended = run();

    enable_raw_mode()?;

    if title.is_some() {
        write!(out, "\n[{}] press any key to return", ending(&ended))?;
        out.flush()?;
        wait_key(events)?;
        write!(out, "\r\n")?;
    }

    execute!(out, EnterAlternateScreen, Clear(ClearType::All))?;
    *terminal = DefaultTerminal::new(CrosstermBackend::new(io::stdout()))?;

    Ok(ended)
}

fn ending(ended: &io::Result<ExitStatus>) -> String {
    match ended {
        Ok(status) if status.success() => "done".to_owned(),
        Ok(status) => status.to_string(),
        Err(err) => err.to_string(),
    }
}

fn wait_key(events: &mut Events) -> io::Result<()> {
    while !theme::is_asked_to_end() {
        if let Some(Event::Key(key)) = events.next(IDLE_TICK)?
            && key.kind == KeyEventKind::Press
        {
            return Ok(());
        }
    }

    Ok(())
}

#[cfg(test)]
fn rendered(width: u16, height: u16, draw: impl FnOnce(&mut Frame)) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");

    terminal.draw(draw).expect("draw");
    terminal.backend().buffer().clone()
}

#[cfg(test)]
fn row_text(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_spots_sit_on_their_titles() {
        let title = |f: &mut Frame| {
            f.render_widget(
                Block::bordered().title(tabs_title(Tab::Commits, false)),
                f.area(),
            )
        };
        let buffer = rendered(60, 3, title);
        let spots = tab_spots(Rect::new(0, 0, 60, 3), false);

        assert_eq!(spots.len(), TAGS.len());

        for ((rect, spot), &(tab, name)) in spots.iter().zip(TAGS.iter()) {
            let text: String = (rect.x..rect.right())
                .map(|x| buffer[(x, rect.y)].symbol())
                .collect();

            assert_eq!(*spot, Spot::Tab(tab));
            assert_eq!(text, format!(" {name} "));
        }
    }

    #[test]
    fn a_prs_only_view_lists_one_tab() {
        let spots = tab_spots(Rect::new(0, 0, 60, 3), true);
        let title = tabs_title(Tab::Prs, true).to_string();

        assert_eq!(spots.len(), 1);
        assert_eq!(spots[0].1, Spot::Tab(Tab::Prs));
        assert_eq!(spots[0].0.x, 2);
        assert_eq!(title.trim(), "PRs");
    }

    #[test]
    fn failure_shows_the_line_that_says_why() {
        let err = |text: &str| io::Error::other(text.to_owned());

        assert_eq!(
            failure(&err("To /tmp/o.git\n \
                 ! [rejected]        main -> main (fetch first)\n\
                 error: failed to push")),
            "! [rejected]        main -> main (fetch first)"
        );
        assert_eq!(
            failure(&err("hint: x\nfatal: no upstream")),
            "fatal: no upstream"
        );
        assert_eq!(
            failure(&err(
                "Auto-merging f.txt\nCONFLICT (content): Merge conflict in f.txt"
            )),
            "CONFLICT (content): Merge conflict in f.txt"
        );
        assert_eq!(failure(&err("plain message")), "plain message");
        assert_eq!(
            failure(&err("hi\nls: nope: No such file or directory")),
            "ls: nope: No such file or directory"
        );
    }

    #[test]
    fn hints_fill_the_room_and_keep_the_last_one() {
        let hints = ["j/k", "space stage", "/ find", "q quit"];
        let text = |room: usize| hint_line(&hints, room, false).map(|line| line.to_string());

        assert_eq!(
            text(100).as_deref(),
            Some(" j/k  space stage  / find  q quit ")
        );
        assert_eq!(text(26).as_deref(), Some(" j/k  space stage  q quit "));
        assert_eq!(text(13).as_deref(), Some(" j/k  q quit "));
        assert_eq!(text(8).as_deref(), Some(" q quit "));
        assert_eq!(text(7), None);

        let hints = ["j/k", "space stage", "? help", "q quit"];
        let text = |room: usize| hint_line(&hints, room, true).map(|line| line.to_string());

        assert_eq!(
            text(35).as_deref(),
            Some(" j/k  space stage  ? help  q quit ")
        );
        assert_eq!(text(22).as_deref(), Some(" j/k  ? help  q quit "));
        assert_eq!(text(16).as_deref(), Some(" ? help  q quit "));
        assert_eq!(text(15).as_deref(), Some(" j/k  q quit "));

        let arrows = hint_line(&["↑ older", "esc"], 14, false);

        assert_eq!(
            arrows.map(|line| line.to_string()).as_deref(),
            Some(" ↑ older  esc ")
        );
    }
}
