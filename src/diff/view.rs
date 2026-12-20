use std::{
    io::{self, Write},
    ops::{Range, RangeInclusive},
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal, Frame,
    backend::CrosstermBackend,
    crossterm::{
        event::{
            self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
            KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
        },
        execute,
        terminal::{Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
    },
    layout::{Position, Rect, Size},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{Branch, Commit, Detail, Job, Stage, palette, tree::Entry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Tab {
    Diff,
    Commits,
    Prs,
    Stash,
}

const TAGS: [(Tab, &str); 4] = [
    (Tab::Diff, "Diff"),
    (Tab::Commits, "Commits"),
    (Tab::Prs, "PRs"),
    (Tab::Stash, "Stash"),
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

const BRANCH_HINTS: &[&str] = &[
    "j/k",
    "space switch",
    "/ find",
    "r reload",
    "f/p/P sync",
    "c commit",
    ": cmd",
    "? help",
    "q quit",
];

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
    "b branches",
    "e edit",
    "c commit",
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
    "r reload",
    "f/p/P sync",
    "^d/^u",
    "gg/G",
    "\\ tree",
    "s split",
    "esc files",
    "b branches",
    "e edit",
    "c commit",
    ": cmd",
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
    "f/p/P sync",
    "\\ branches",
    "tab tabs",
    "c commit",
    ": cmd",
    "? help",
    "q quit",
];

const HELP_HINTS: &[&str] = &["esc close"];
const OUTPUT_HINTS: &[&str] = &["j/k scroll", "y copy all", "esc close"];

const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "anywhere",
        &[
            ("tab / S-tab", "switch tab"),
            ("r", "reload changes, branches, log"),
            ("f / p / P", "fetch / pull / push"),
            ("/", "find in the focused pane"),
            ("n / N", "next / previous match"),
            ("b", "jump to the branches"),
            ("e", "edit the file in git's editor (diff tab)"),
            ("c", "commit staged changes, or a merge"),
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
            ("enter / l", "open file, toggle folder"),
            ("h", "fold folder, go to parent"),
            ("space", "stage / unstage file or folder"),
            ("space", "switch branch (branches section)"),
            ("\\", "hide / show tree"),
            ("s", "split / inline diff"),
            ("esc", "clear find"),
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
            ("esc", "clear selection, find; back to files"),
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
        &[("drag", "select and copy a diff"), ("wheel", "scroll")],
    ),
    (
        "git output",
        &[("j / k", "scroll"), ("y", "copy all"), ("esc", "close")],
    ),
];

const IDLE_RELOAD: Duration = Duration::from_secs(5);

const PANE_COLS_MIN: usize = 24;
const PANE_COLS_MAX: usize = 40;
const _: () = assert!(PANE_COLS_MIN <= PANE_COLS_MAX);

const PROMPT_HINTS: &[&str] = &["enter keep", "esc cancel"];
const COMMAND_HINTS: &[&str] = &["tab/↑ older", "↓ newer", "enter run", "esc cancel"];
const COMMAND_ROWS_MAX: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Diff,
    Files,
    Branches,
    Log,
}

struct Prompt {
    typed: String,
    before: String,
    target: Target,
    nav: Nav,
    entry: usize,
    at: usize,
    top: usize,
}

impl Prompt {
    fn new(target: Target, nav: Nav, history: &History) -> Prompt {
        Prompt {
            typed: String::new(),
            before: super::find::query(),
            target,
            nav,
            entry: history.entry,
            at: history.at,
            top: history.top,
        }
    }

    fn restore(&self, nav: &mut Nav, history: &mut History) {
        *nav = self.nav;
        history.entry = self.entry;
        history.at = self.at;
        history.top = self.top;
    }
}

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
enum Drag {
    Idle,
    Held,
    Released,
}

struct CommandLine {
    typed: String,
    pick: Option<usize>,
}

struct Output {
    title: String,
    text: String,
    top: usize,
    follow: bool,
    is_live: bool,
}

#[derive(Debug, Clone, Copy)]
struct Nav {
    focus: Focus,
    entry: usize,
    selected: usize,
    top: usize,
    cursor: usize,
    anchor: Option<usize>,
    is_split: bool,
    show_tree: bool,
    center: bool,
}

struct Patch {
    lines: Vec<super::Line>,
    marks: Vec<Vec<Range<usize>>>,
    colors: Vec<Vec<(Range<usize>, Color)>>,
    rows: Vec<Row>,
    files: Vec<FileStat>,
    tree: Vec<Entry>,
    stages: Vec<Stage>,
    changes_at: usize,
    staged_at: usize,
}

impl Patch {
    fn work(sections: Vec<(Stage, Vec<super::Line>)>) -> Patch {
        let mut lines = Vec::new();
        let mut stages = Vec::new();

        for (stage, part) in sections {
            let count = part
                .iter()
                .filter(|l| matches!(l, super::Line::File(_)))
                .count();

            stages.extend(std::iter::repeat_n(stage, count));
            lines.extend(part);
        }

        let mut patch = Patch::new(lines);

        assert_eq!(patch.files.len(), stages.len());

        let (tree, changes_at, staged_at) = sections_tree(&patch.lines, &patch.files, &stages);

        patch.tree = tree;
        patch.stages = stages;
        patch.changes_at = changes_at;
        patch.staged_at = staged_at;
        patch
    }

    fn new(lines: Vec<super::Line>) -> Patch {
        let marks = super::myers::emphasis(&lines);
        let rows = split_rows(&lines);
        let colors = super::syntax::colors(&lines);
        let files = file_stats(&lines);
        let tree = super::tree::entries(files.iter().map(|f| file_path(&lines, *f)));

        Patch {
            lines,
            marks,
            colors,
            rows,
            files,
            changes_at: 0,
            staged_at: tree.len(),
            tree,
            stages: Vec::new(),
        }
    }
}

struct History {
    commits: Vec<Commit>,
    at: usize,
    top: usize,
    tree: Vec<Entry>,
    collapsed: Vec<bool>,
    entry: usize,
    branch: Option<usize>,
    focus: Pane,
    show_branches: bool,
    sync: Option<(u32, u32)>,
    is_local: Vec<bool>,
    local_only: bool,
}

impl History {
    fn new(commits: Vec<Commit>, branches: &[Branch]) -> History {
        let head = branches
            .iter()
            .find(|b| b.is_head)
            .map(|b| b.refname.as_str());

        let mut history = History {
            commits,
            at: 0,
            top: 0,
            tree: Vec::new(),
            collapsed: Vec::new(),
            entry: 0,
            branch: None,
            focus: Pane::Branches,
            show_branches: true,
            sync: None,
            is_local: Vec::new(),
            local_only: false,
        };

        history.set_branches(branches, head);
        history
    }

    fn rows(&self) -> Vec<usize> {
        let mut rows = visible(&self.tree, &self.collapsed);

        if self.local_only {
            rows.retain(|&k| self.is_local[k]);
        }

        rows
    }

    fn set_branches(&mut self, branches: &[Branch], shown: Option<&str>) {
        self.tree = branch_entries(branches);
        self.collapsed = vec![false; self.tree.len()];
        self.is_local = (0..self.tree.len())
            .map(|k| {
                files_under(&self.tree, k)
                    .into_iter()
                    .any(|b| branches[b].refname.starts_with("refs/heads/"))
            })
            .collect();
        self.branch = shown.and_then(|r| branches.iter().position(|b| b.refname == r));
        self.entry = self
            .tree
            .iter()
            .position(|e| e.file.is_some() && e.file == self.branch)
            .unwrap_or(0);
    }
}

fn branch_entries(branches: &[Branch]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut remotes: Vec<&str> = Vec::new();

    for (k, branch) in branches.iter().enumerate() {
        match remote_split(branch) {
            Some((remote, _)) => {
                if !remotes.contains(&remote) {
                    remotes.push(remote);
                }
            }
            None => out.push(Entry {
                depth: 0,
                name: branch.name.clone(),
                file: Some(k),
            }),
        }
    }

    for remote in remotes {
        out.push(Entry {
            depth: 0,
            name: remote.to_owned(),
            file: None,
        });

        for (k, branch) in branches.iter().enumerate() {
            if let Some((owner, name)) = remote_split(branch)
                && owner == remote
            {
                out.push(Entry {
                    depth: 1,
                    name: name.to_owned(),
                    file: Some(k),
                });
            }
        }
    }

    out
}

fn remote_split(branch: &Branch) -> Option<(&str, &str)> {
    branch
        .refname
        .strip_prefix("refs/remotes/")
        .and_then(|rest| rest.split_once('/'))
}

struct Screen {
    patch: Patch,
    nav: Nav,
    collapsed: Vec<bool>,
    head: Vec<Line<'static>>,
}

impl Screen {
    fn new(patch: Patch) -> Screen {
        let entry = patch
            .tree
            .iter()
            .position(|e| e.file.is_some())
            .unwrap_or(0);

        let nav = Nav {
            focus: Focus::List,
            entry,
            selected: patch.tree.get(entry).and_then(|e| e.file).unwrap_or(0),
            top: 0,
            cursor: 0,
            anchor: None,
            is_split: false,
            show_tree: true,
            center: false,
        };
        let collapsed = vec![false; patch.tree.len()];

        Screen {
            patch,
            nav,
            collapsed,
            head: Vec::new(),
        }
    }
}

struct State {
    work: Screen,
    opened: Option<Screen>,
    tab: Tab,
    history: History,
    branches: Vec<Branch>,
    job: Option<Job>,
    notice: Option<String>,
    prompt: Option<Prompt>,
    command: Option<CommandLine>,
    commands: Vec<String>,
    output: Option<Output>,
    drawn: Vec<(usize, Rect)>,
    drag: Drag,
    help: bool,
    pending_g: bool,
    on_branches: bool,
    reloading: bool,
}

impl State {
    fn new(
        tab: Tab,
        patch: Patch,
        commits: Vec<Commit>,
        branches: Vec<Branch>,
        job: Option<Job>,
    ) -> State {
        State {
            work: Screen::new(patch),
            opened: None,
            tab,
            history: History::new(commits, &branches),
            branches,
            job,
            notice: None,
            prompt: None,
            command: None,
            commands: super::load_commands(),
            output: None,
            drawn: Vec::new(),
            drag: Drag::Idle,
            help: false,
            pending_g: false,
            on_branches: false,
            reloading: false,
        }
    }
}

struct Layout {
    in_log: bool,
    in_branches: bool,
    head_rows: usize,
    height: usize,
    list_cols: usize,
    view_width: usize,
    range: Range<usize>,
}

#[derive(Debug, Clone, Copy)]
struct FileStat {
    line: usize,
    added: u32,
    removed: u32,
}

#[derive(Debug, Clone, Copy)]
enum Row {
    Wide(usize),
    Pair(Option<usize>, Option<usize>),
}

impl Row {
    fn first(self) -> usize {
        match self {
            Row::Wide(i) => i,
            Row::Pair(old, new) => old.or(new).expect("pair holds a side"),
        }
    }

    fn focus_line(self) -> usize {
        match self {
            Row::Wide(i) => i,
            Row::Pair(old, new) => new.or(old).expect("pair holds a side"),
        }
    }

    fn contains(self, line: usize) -> bool {
        match self {
            Row::Wide(i) => i == line,
            Row::Pair(old, new) => old == Some(line) || new == Some(line),
        }
    }
}

fn split_rows(lines: &[super::Line]) -> Vec<Row> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;

    while i < lines.len() {
        match lines[i] {
            super::Line::Same { .. } => {
                out.push(Row::Pair(Some(i), Some(i)));
                i += 1;
            }
            super::Line::Del { .. } | super::Line::Add { .. } => {
                let dels = i;
                while i < lines.len() && matches!(lines[i], super::Line::Del { .. }) {
                    i += 1;
                }

                let adds = i;
                while i < lines.len() && matches!(lines[i], super::Line::Add { .. }) {
                    i += 1;
                }

                let (del_count, add_count) = (adds - dels, i - adds);
                for k in 0..del_count.max(add_count) {
                    let old = (k < del_count).then_some(dels + k);
                    let new = (k < add_count).then_some(adds + k);
                    out.push(Row::Pair(old, new));
                }
            }
            _ => {
                out.push(Row::Wide(i));
                i += 1;
            }
        }
    }

    out
}

pub fn run(
    tab: Tab,
    work: Vec<(Stage, Vec<super::Line>)>,
    commits: Vec<Commit>,
    branches: Vec<Branch>,
    job: Option<Job>,
) -> io::Result<()> {
    let mut terminal = ratatui::init();
    palette::load();

    let patch = Patch::work(work);
    let result = event_loop(&mut terminal, tab, patch, commits, branches, job);
    let released = mouse(false);
    ratatui::restore();
    result.and(released)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    tab: Tab,
    patch: Patch,
    commits: Vec<Commit>,
    branches: Vec<Branch>,
    job: Option<Job>,
) -> io::Result<()> {
    let mut state = State::new(tab, patch, commits, branches, job);
    let mut stamp = super::stamp().ok();
    let mut input_at = Instant::now();
    let mut checked_at = Instant::now();

    state.history.sync = super::ahead_behind();
    mouse(true)?;

    loop {
        finish_job(&mut state)?;

        let layout = layout(&mut state, terminal.size()?);

        terminal.draw(|f| draw_frame(f, &mut state, &layout))?;

        if state.reloading {
            reload_now(&mut state);
            continue;
        }

        let tick = if state.job.is_some() {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        };

        if !event::poll(tick)? {
            if state.job.is_none() {
                palette::reload();
            }

            if is_quiet(&state)
                && input_at.elapsed() >= IDLE_RELOAD
                && checked_at.elapsed() >= IDLE_RELOAD
            {
                checked_at = Instant::now();
                reload_if_changed(&mut state, &mut stamp);
            }

            continue;
        }

        input_at = Instant::now();

        let key = match event::read()? {
            Event::Key(key) => key,
            Event::Mouse(event) => {
                on_mouse(&mut state, &layout, event)?;
                continue;
            }
            _ => continue,
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        if let Flow::Quit = on_key(terminal, &mut state, &layout, key)? {
            return Ok(());
        }
    }
}

fn reload_now(state: &mut State) {
    state.reloading = false;
    state.notice = Some(
        match reload_all(&mut state.work, &mut state.history, &mut state.branches) {
            Ok(()) => "reloaded".to_owned(),
            Err(err) => failure(&err),
        },
    );
}

fn reload_if_changed(state: &mut State, stamp: &mut Option<u64>) {
    let now = super::stamp().ok();

    if now.is_some() && now != *stamp {
        *stamp = now;
        _ = reload_all(&mut state.work, &mut state.history, &mut state.branches);
    }
}

fn current(state: &State) -> &Screen {
    match (state.tab, &state.opened) {
        (Tab::Commits, Some(screen)) => screen,
        _ => &state.work,
    }
}

fn screen_mut<'a>(
    tab: Tab,
    opened: &'a mut Option<Screen>,
    work: &'a mut Screen,
) -> &'a mut Screen {
    match (tab, opened.as_mut()) {
        (Tab::Commits, Some(screen)) => screen,
        _ => work,
    }
}

fn is_quiet(state: &State) -> bool {
    state.output.is_none()
        && state.command.is_none()
        && state.prompt.is_none()
        && !state.help
        && current(state).nav.anchor.is_none()
        && state.drag == Drag::Idle
}

fn finish_job(state: &mut State) -> io::Result<()> {
    let output = state.output.as_mut();
    let finished = state
        .job
        .as_mut()
        .and_then(|running| drain_job(running, output));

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
        if let Some(open) = state.output.as_mut()
            && open.is_live
        {
            open.title = format!("{title} · {exit}");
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

    if let Err(err) = reload_all(&mut state.work, &mut state.history, &mut state.branches) {
        state.notice = Some(failure(&err));
    }

    Ok(())
}

fn drain_job(
    running: &mut Job,
    mut output: Option<&mut Output>,
) -> Option<io::Result<std::process::ExitStatus>> {
    while let Ok(feed) = running.receiver.try_recv() {
        match feed {
            super::Feed::Text(chunk) => {
                if let Some(open) = output.as_deref_mut()
                    && running.is_live
                    && open.is_live
                {
                    open.text.push_str(&chunk);
                }

                running.text.push_str(&chunk);
            }
            super::Feed::Done(status) => return Some(status),
        }
    }

    None
}

fn layout(state: &mut State, size: Size) -> Layout {
    let tab = state.tab;
    let in_log = tab == Tab::Commits && state.opened.is_none();

    state.history.local_only = tab == Tab::Diff;

    let Screen {
        patch, nav, head, ..
    } = screen_mut(tab, &mut state.opened, &mut state.work);
    let Patch {
        lines,
        marks,
        colors,
        rows,
        files,
        ..
    } = &*patch;

    let head_rows = if head.is_empty() {
        0
    } else {
        head.len().min(size.height as usize / 3) + 1
    };
    let height = (size.height as usize).saturating_sub(2 + head_rows);
    let width = (size.width as usize).saturating_sub(2);
    let list_cols = if nav.show_tree {
        let branch_cols = (tab == Tab::Diff).then(|| branch_width_of(&state.history));

        list_width(patch, branch_cols.unwrap_or(0), width)
    } else {
        0
    };
    let in_branches = tab == Tab::Diff
        && nav.show_tree
        && nav.focus == Focus::List
        && !state.history.rows().is_empty()
        && (state.on_branches || files.is_empty());
    let view_width = width.saturating_sub(list_cols);

    let range = file_range(lines.len(), rows, files, nav.selected, nav.is_split);
    let is_split = nav.is_split;

    settle(nav, range.clone(), height, |at| {
        if is_split {
            pair_height(lines, marks, colors, rows[at], view_width)
        } else {
            row(&lines[at], &marks[at], &colors[at], view_width).len()
        }
    });

    let at = state.history.at;

    state.history.top = state
        .history
        .top
        .min(at)
        .max((at + 1).saturating_sub(height));

    Layout {
        in_log,
        in_branches,
        head_rows,
        height,
        list_cols,
        view_width,
        range,
    }
}

fn draw_frame(frame: &mut Frame, state: &mut State, layout: &Layout) {
    let block = frame_block(state, layout, frame.area().width);
    let body = block.inner(frame.area());

    frame.render_widget(block, frame.area());
    state.drawn.clear();

    if layout.in_log {
        draw_log(frame, body, &state.history, &state.branches);
    } else if matches!(state.tab, Tab::Prs | Tab::Stash) {
        draw_placeholder(frame, body, state.tab);
    } else {
        state.drawn = draw_screen(frame, body, state, layout);
    }

    draw_help(frame, state.help);
    draw_command(frame, state.command.as_ref(), &state.commands);
    draw_output(frame, state.output.as_mut());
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

    let mut frame_block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(tabs_title(state.tab))
        .title_bottom(status_line);

    if let Some(hints) = hint_line(hints_of(state, layout), room) {
        frame_block = frame_block.title_bottom(hints);
    }

    let query = super::find::query();
    let target = state.prompt.as_ref().map_or(
        target_of(
            layout.in_log,
            layout.in_branches,
            state.history.focus,
            nav.focus,
        ),
        |p| p.target,
    );
    let is_searchable = matches!(state.tab, Tab::Diff | Tab::Commits);

    if is_searchable && (state.prompt.is_some() || !query.is_empty()) {
        let count = search_count(target, patch, collapsed, *nav, &state.history, &query);

        frame_block = frame_block.title(find_title(&query, state.prompt.is_some(), &count));
    }

    frame_block
}

fn hints_of(state: &State, layout: &Layout) -> &'static [&'static str] {
    let Screen { patch, nav, .. } = current(state);
    let is_conflict =
        state.tab == Tab::Diff && patch.stages.get(nav.selected) == Some(&Stage::Unmerged);

    match (layout.in_log, nav.focus) {
        _ if state.output.is_some() => OUTPUT_HINTS,
        _ if state.command.is_some() => COMMAND_HINTS,
        _ if state.help => HELP_HINTS,
        _ if state.prompt.is_some() => PROMPT_HINTS,
        (true, _) => COMMIT_HINTS,
        (false, Focus::List) if layout.in_branches => BRANCH_HINTS,
        (false, _) if is_conflict => CONFLICT_HINTS,
        (false, Focus::List) => LIST_HINTS,
        (false, Focus::Diff) => DIFF_HINTS,
    }
}

fn status_bar(state: &State, layout: &Layout) -> Line<'static> {
    let Screen { patch, nav, .. } = current(state);
    let busy = if state.reloading {
        Some("reloading…".to_owned())
    } else {
        state
            .job
            .as_ref()
            .map(|running| format!("{}…", running.doing))
    };
    let note = match (busy, &state.notice) {
        (Some(busy), Some(notice)) => Some(format!("{busy} · {notice}")),
        (busy, notice) => busy.or_else(|| notice.clone()),
    };

    let mut status_line = if layout.in_log {
        log_status(&state.history, note.as_deref())
    } else {
        status(
            &patch.lines,
            &patch.rows,
            &patch.files,
            *nav,
            note.as_deref(),
        )
    };

    if matches!(state.tab, Tab::Diff | Tab::Commits) {
        status_line
            .spans
            .splice(0..0, head_spans(&state.branches, state.history.sync));
    }

    status_line.patch_style(Style::new().fg(Color::Reset))
}

fn draw_log(frame: &mut Frame, area: Rect, history: &History, branches: &[Branch]) {
    let pane_cols = if history.show_branches {
        branch_width(&history.tree, area.width as usize)
    } else {
        0
    };

    let pane = Rect {
        width: pane_cols as u16,
        ..area
    };

    let log = Rect {
        x: area.x + pane_cols as u16,
        width: area.width.saturating_sub(pane_cols as u16),
        ..area
    };

    draw_branches(frame, pane, history, branches);
    draw_commits(frame, log, &history.commits, history.top, history.at);
}

fn draw_screen(
    frame: &mut Frame,
    area: Rect,
    state: &State,
    layout: &Layout,
) -> Vec<(usize, Rect)> {
    let Screen {
        patch,
        nav,
        collapsed,
        head,
    } = current(state);
    let nav = *nav;

    let head_area = Rect {
        height: layout.head_rows as u16,
        ..area
    };

    let body = Rect {
        y: area.y + layout.head_rows as u16,
        height: area.height.saturating_sub(layout.head_rows as u16),
        ..area
    };

    draw_head(frame, head_area, head);

    let list = Rect {
        width: layout.list_cols as u16,
        ..body
    };

    let view = Rect {
        x: body.x + layout.list_cols as u16,
        width: layout.view_width as u16,
        ..body
    };

    let branch_part = (state.tab == Tab::Diff).then_some((
        &state.history,
        &state.branches[..],
        layout.in_branches,
    ));

    draw_files(frame, list, patch, collapsed, nav, branch_part);

    let Patch {
        lines,
        marks,
        colors,
        rows,
        ..
    } = patch;
    let visible = nav.top..layout.range.end;
    let drawn = if nav.is_split {
        draw_split(frame, view, lines, marks, colors, rows, visible)
    } else {
        draw(frame, view, lines, marks, colors, visible)
    };

    if nav.focus == Focus::Diff {
        mark_selection(frame, nav, &drawn);
        mark_cursor(frame, view, lines, rows, nav, &drawn);
    }

    drawn
}

fn on_mouse(state: &mut State, layout: &Layout, event: MouseEvent) -> io::Result<()> {
    let tab = state.tab;

    if layout.in_log {
        let history = &mut state.history;
        let count = history.commits.len();

        history.at = match event.kind {
            MouseEventKind::ScrollDown => (history.at + 3).min(count.saturating_sub(1)),
            MouseEventKind::ScrollUp => history.at.saturating_sub(3),
            _ => history.at,
        };
        return Ok(());
    }

    if !matches!(tab, Tab::Diff | Tab::Commits) {
        return Ok(());
    }

    let Screen { patch, nav, .. } = screen_mut(tab, &mut state.opened, &mut state.work);

    if mouse_drag(nav, &mut state.drag, event, &state.drawn) {
        let copied = copy_picked(&patch.lines, &patch.rows, *nav)?;

        state.notice = copied.map(|n| format!("copied {n} lines"));
    }

    Ok(())
}

fn on_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    layout: &Layout,
    key: KeyEvent,
) -> io::Result<Flow> {
    state.notice = None;

    if state.drag == Drag::Released {
        state.drag = Drag::Idle;
        screen_mut(state.tab, &mut state.opened, &mut state.work)
            .nav
            .anchor = None;
    }

    if state.prompt.is_some() {
        prompt_key(state, layout, key.code)?;
        return Ok(Flow::Done);
    }

    if state.command.is_some() {
        command_key(terminal, state, key.code)?;
        return Ok(Flow::Done);
    }

    if state.output.is_some() {
        output_key(state, key.code)?;
        return Ok(Flow::Done);
    }

    if state.help {
        if matches!(
            key.code,
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')
        ) {
            state.help = false;
        }

        return Ok(Flow::Done);
    }

    match global_key(terminal, state, layout, key)? {
        Flow::Pass => {}
        flow => return Ok(flow),
    }

    if layout.in_log {
        log_key(state, key.code);
    } else {
        screen_key(terminal, state, layout, key)?;
    }

    Ok(Flow::Done)
}

fn prompt_key(state: &mut State, layout: &Layout, code: KeyCode) -> io::Result<()> {
    let Some(open) = state.prompt.as_mut() else {
        return Ok(());
    };
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = screen_mut(state.tab, &mut state.opened, &mut state.work);

    match code {
        KeyCode::Char(c) => open.typed.push(c),
        KeyCode::Backspace if !open.typed.is_empty() => _ = open.typed.pop(),
        KeyCode::Enter => {
            let target = open.target;

            state.prompt = None;

            if layout.in_log && target == Target::Branches {
                follow_branch(&mut state.history, &state.branches)?;
            }

            return Ok(());
        }
        KeyCode::Esc | KeyCode::Backspace => {
            super::find::set(&open.before);
            open.restore(nav, &mut state.history);
            state.prompt = None;
            return Ok(());
        }
        _ => return Ok(()),
    }

    super::find::set(&open.typed);
    open.restore(nav, &mut state.history);

    let range = layout.range.clone();

    prompt_seek(
        open.target,
        &open.typed,
        patch,
        collapsed,
        nav,
        &mut state.history,
        range,
    );

    Ok(())
}

fn prompt_seek(
    target: Target,
    query: &str,
    patch: &Patch,
    collapsed: &[bool],
    nav: &mut Nav,
    history: &mut History,
    range: Range<usize>,
) {
    let tree = &patch.tree;

    match target {
        Target::Diff => {
            let split_rows = if nav.is_split {
                Some(&patch.rows[..])
            } else {
                None
            };

            if let Some(at) = seek(&patch.lines, split_rows, range, nav.cursor, true, query) {
                land(nav, at);
            }
        }
        Target::Files => {
            let shown = visible(tree, collapsed);
            let from = shown.iter().position(|&k| k == nav.entry).unwrap_or(0);
            let hit = |k: usize| name_hit(&tree[shown[k]], query);

            if let Some(k) = seek_list(shown.len(), from, true, hit) {
                pick(nav, tree, shown[k]);
            }
        }
        Target::Branches => {
            let shown = history.rows();
            let from = shown.iter().position(|&k| k == history.entry).unwrap_or(0);
            let hit = |k: usize| name_hit(&history.tree[shown[k]], query);

            if let Some(k) = seek_list(shown.len(), from, true, hit) {
                history.entry = shown[k];
            }
        }
        Target::Log => {
            let hit = |k: usize| commit_hit(&history.commits[k], query);

            if let Some(k) = seek_list(history.commits.len(), history.at, true, hit) {
                history.at = k;
            }
        }
    }
}

fn command_key(terminal: &mut DefaultTerminal, state: &mut State, code: KeyCode) -> io::Result<()> {
    let Some(open) = state.command.as_mut() else {
        return Ok(());
    };
    let commands = &state.commands;
    let newest = |pick: usize| commands[commands.len() - 1 - pick].clone();

    match code {
        KeyCode::Char(c) => {
            open.typed.push(c);
            open.pick = None;
        }
        KeyCode::Backspace if !open.typed.is_empty() => {
            open.typed.pop();
            open.pick = None;
        }
        KeyCode::Up | KeyCode::Tab if !commands.is_empty() => {
            let pick = open.pick.map_or(0, |p| (p + 1).min(commands.len() - 1));

            open.pick = Some(pick);
            open.typed = newest(pick);
        }
        KeyCode::Down | KeyCode::BackTab => {
            open.pick = open.pick.and_then(|p| p.checked_sub(1));
            open.typed = open.pick.map_or(String::new(), newest);
        }
        KeyCode::Enter if open.typed.trim().is_empty() => state.command = None,
        KeyCode::Enter => {
            let line = state.command.take().map(|c| c.typed).unwrap_or_default();

            match super::save_command(&line) {
                Ok(list) => state.commands = list,
                Err(_) => super::remember(&mut state.commands, &line),
            }

            state.notice = Some(suspend(terminal, Some(&line), || super::shell(&line))?);
            mouse(true)?;

            if let Err(err) = reload_all(&mut state.work, &mut state.history, &mut state.branches) {
                state.notice = Some(failure(&err));
            }
        }
        KeyCode::Esc | KeyCode::Backspace => state.command = None,
        _ => {}
    }

    Ok(())
}

fn output_key(state: &mut State, code: KeyCode) -> io::Result<()> {
    let Some(open) = state.output.as_mut() else {
        return Ok(());
    };

    match code {
        KeyCode::Char('j') | KeyCode::Down => open.top += 1,
        KeyCode::Char('k') | KeyCode::Up => {
            open.top = open.top.saturating_sub(1);
            open.follow = false;
        }
        KeyCode::Char('y') => {
            let text: Vec<&str> = open.text.lines().map(latest).collect();

            copy(&text.join("\n"))?;
            state.notice = Some(format!("copied {} lines", text.len()));
        }
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => {
            state.output = None;
            mouse(true)?;
        }
        _ => {}
    }

    Ok(())
}

fn global_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    layout: &Layout,
    key: KeyEvent,
) -> io::Result<Flow> {
    let after_g = std::mem::take(&mut state.pending_g);
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

    match key.code {
        KeyCode::Char('q') => return Ok(Flow::Quit),
        KeyCode::Char('?') => state.help = true,
        KeyCode::Char(':') => {
            state.command = Some(CommandLine {
                typed: String::new(),
                pick: None,
            });
        }
        KeyCode::Char('r') if !ctrl => state.reloading = true,
        KeyCode::Char('b') if !ctrl && state.tab == Tab::Diff => jump_to_branches(state),
        KeyCode::Char('b') if !ctrl && layout.in_log => {
            state.history.show_branches = true;
            state.history.focus = Pane::Branches;
        }
        KeyCode::Char('c') if !ctrl => commit_staged(terminal, state)?,
        KeyCode::Char(c @ ('f' | 'p' | 'P')) if !ctrl => start_sync(state, c)?,
        KeyCode::Char('g') if !after_g => state.pending_g = true,
        KeyCode::Tab => {
            state.tab = shift(state.tab, 1);
            mouse(true)?;
        }
        KeyCode::BackTab => {
            state.tab = shift(state.tab, TAGS.len() - 1);
            mouse(true)?;
        }
        _ => return Ok(Flow::Pass),
    }

    Ok(Flow::Done)
}

fn jump_to_branches(state: &mut State) {
    let history = &mut state.history;
    let rows = history.rows();
    let head = rows.iter().copied().find(|&k| {
        history.tree[k]
            .file
            .is_some_and(|b| state.branches[b].is_head)
    });

    if let Some(entry) = head.or(rows.first().copied()) {
        history.entry = entry;
        state.on_branches = true;
        state.work.nav.show_tree = true;
        state.work.nav.focus = Focus::List;
    }
}

fn commit_staged(terminal: &mut DefaultTerminal, state: &mut State) -> io::Result<()> {
    let stages = &state.work.patch.stages;

    if stages.contains(&Stage::Unmerged) {
        state.notice = Some("resolve conflicts first".to_owned());
    } else if stages.contains(&Stage::Staged) || super::is_merging() {
        let line = "git commit";

        state.notice = Some(suspend(terminal, Some(line), || super::shell(line))?);
        mouse(true)?;

        if let Err(err) = reload_all(&mut state.work, &mut state.history, &mut state.branches) {
            state.notice = Some(failure(&err));
        }
    } else {
        state.notice = Some("nothing staged".to_owned());
    }

    Ok(())
}

fn start_sync(state: &mut State, key: char) -> io::Result<()> {
    if let Some(running) = &state.job {
        state.notice = Some(format!("busy: {}…", running.doing));
    } else {
        let started = match key {
            'f' => super::fetch_all(),
            'p' => super::pull(),
            _ => super::push(),
        };

        if let Some(title) = &started.title {
            state.output = Some(Output {
                title: format!("{title} · running…"),
                text: String::new(),
                top: 0,
                follow: true,
                is_live: true,
            });
            mouse(false)?;
        }

        state.job = Some(started);
    }

    Ok(())
}

fn log_key(state: &mut State, code: KeyCode) {
    if code == KeyCode::Char('/') {
        let nav = state.work.nav;
        let target = target_of(true, false, state.history.focus, nav.focus);

        state.prompt = Some(Prompt::new(target, nav, &state.history));
        return;
    }

    match history_key(&mut state.history, code, &state.branches) {
        Ok(Act::Open) => {
            if let Some(commit) = state.history.commits.get(state.history.at) {
                match open_commit(commit) {
                    Ok(screen) => state.opened = Some(screen),
                    Err(err) => state.notice = Some(failure(&err)),
                }
            }
        }
        Ok(Act::Switch(b)) => {
            state.notice = start_switch(&mut state.job, &mut state.history, &state.branches, b);
        }
        Ok(Act::Stay) => {}
        Err(err) => state.notice = Some(failure(&err)),
    }
}

fn screen_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    layout: &Layout,
    key: KeyEvent,
) -> io::Result<()> {
    let tab = state.tab;
    let code = key.code;
    let nav = current(state).nav;

    if tab == Tab::Commits
        && nav.focus == Focus::List
        && code == KeyCode::Esc
        && super::find::query().is_empty()
    {
        state.opened = None;
        return Ok(());
    }

    if matches!(tab, Tab::Prs | Tab::Stash) {
        return Ok(());
    }

    if code == KeyCode::Char('\\') {
        toggle_tree(&mut screen_mut(tab, &mut state.opened, &mut state.work).nav);
        return Ok(());
    }

    let has_files = !current(state).patch.files.is_empty();

    if code == KeyCode::Char('/') && (layout.in_branches || has_files) {
        let target = target_of(false, layout.in_branches, state.history.focus, nav.focus);

        state.prompt = Some(Prompt::new(target, nav, &state.history));
        return Ok(());
    }

    if layout.in_branches {
        branches_key(state, code);
        return Ok(());
    }

    if !has_files {
        return Ok(());
    }

    if nav.focus == Focus::Diff && code == KeyCode::Char('y') {
        return copy_lines(state);
    }

    if tab == Tab::Diff && code == KeyCode::Char('e') {
        state.notice = Some(edit_file(terminal, state)?);
        return Ok(());
    }

    if tab == Tab::Diff
        && let KeyCode::Char(side @ ('o' | 't')) = code
    {
        state.notice = Some(take_conflict_side(state, side));
        return Ok(());
    }

    match nav.focus {
        Focus::List => list_focus_key(state, code),
        Focus::Diff => diff_focus_key(state, layout, key),
    }

    Ok(())
}

fn toggle_tree(nav: &mut Nav) {
    nav.show_tree = !nav.show_tree;
    nav.focus = if nav.show_tree {
        Focus::List
    } else {
        Focus::Diff
    };
}

fn copy_lines(state: &mut State) -> io::Result<()> {
    let Screen { patch, nav, .. } = screen_mut(state.tab, &mut state.opened, &mut state.work);
    let copied = copy_picked(&patch.lines, &patch.rows, *nav)?;

    state.notice = copied.map(|n| format!("copied {n} lines"));
    nav.anchor = None;
    Ok(())
}

fn branches_key(state: &mut State, code: KeyCode) {
    let history = &mut state.history;
    let rows = history.rows();

    state.on_branches = true;

    if !rows.contains(&history.entry) {
        history.entry = rows[0];
    }

    let row = history.tree[history.entry].file;
    let is_top = rows.first() == Some(&history.entry);
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = &mut state.work;
    let files_shown = visible(&patch.tree, collapsed);

    match (code, row) {
        (KeyCode::Char('k') | KeyCode::Up, _) if is_top && !files_shown.is_empty() => {
            state.on_branches = false;
            pick(nav, &patch.tree, files_shown[files_shown.len() - 1]);
        }
        (KeyCode::Char('g') | KeyCode::Home, _) if !files_shown.is_empty() => {
            state.on_branches = false;
            pick(nav, &patch.tree, files_shown[0]);
        }
        (KeyCode::Char(' ') | KeyCode::Enter, Some(b)) => {
            state.notice = start_switch(&mut state.job, history, &state.branches, b);
        }
        (KeyCode::Char('l'), Some(_)) => {}
        (code, _) => {
            if let Err(err) = branch_key(history, code, &state.branches) {
                state.notice = Some(failure(&err));
            }
        }
    }
}

fn edit_file(terminal: &mut DefaultTerminal, state: &mut State) -> io::Result<String> {
    let Screen { patch, nav, .. } = &state.work;
    let file = match nav.focus {
        Focus::List => patch.tree[nav.entry].file,
        Focus::Diff => Some(nav.selected),
    };

    let Some(f) = file else {
        return Ok("pick a file".to_owned());
    };

    let at = (nav.focus == Focus::Diff).then(|| line_at(&patch.rows, *nav));
    let jump = edit_line(patch, f, at);
    let path = file_path(&patch.lines, patch.files[f]).to_owned();
    let note = suspend(terminal, None, || super::edit(&path, jump))?;

    mouse(true)?;
    _ = reload_all(&mut state.work, &mut state.history, &mut state.branches);

    if note == "done" {
        Ok(format!("edited {path}"))
    } else {
        Ok(note)
    }
}

fn take_conflict_side(state: &mut State, side: char) -> String {
    let Screen { patch, nav, .. } = &state.work;
    let picked = match nav.focus {
        Focus::List => files_under(&patch.tree, nav.entry),
        Focus::Diff => vec![nav.selected],
    };
    let paths: Vec<&str> = picked
        .iter()
        .filter(|&&f| patch.stages.get(f) == Some(&Stage::Unmerged))
        .map(|&f| file_path(&patch.lines, patch.files[f]))
        .collect();
    let name = if side == 'o' { "ours" } else { "theirs" };

    if paths.is_empty() {
        return "no conflicts here".to_owned();
    }

    let count = paths.len();
    let taken = super::take_side(&paths, side == 'o');

    match taken.and(reload_work(&mut state.work, false)) {
        Ok(()) => format!("took {name}: {count} file(s)"),
        Err(err) => failure(&err),
    }
}

fn list_focus_key(state: &mut State, code: KeyCode) {
    let tab = state.tab;
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = screen_mut(tab, &mut state.opened, &mut state.work);
    let shown = visible(&patch.tree, collapsed);
    let branch_rows = state.history.rows();
    let to_branches = match code {
        KeyCode::Char('j') | KeyCode::Down if shown.last() == Some(&nav.entry) => {
            branch_rows.first()
        }
        KeyCode::Char('G') | KeyCode::End => branch_rows.last(),
        _ => None,
    };

    if tab == Tab::Diff
        && let Some(&entry) = to_branches
    {
        state.on_branches = true;
        state.history.entry = entry;
        return;
    }

    let picked = list_key(nav, code, &patch.tree, collapsed, &patch.rows);

    if let Some(picked) = picked
        && !patch.stages.is_empty()
    {
        let staged = toggle_stage(patch, &picked);
        let reloaded = reload_work(&mut state.work, false);

        if let Err(err) = staged.and(reloaded) {
            state.notice = Some(failure(&err));
        }
    }
}

fn diff_focus_key(state: &mut State, layout: &Layout, key: KeyEvent) {
    let Screen { patch, nav, .. } = screen_mut(state.tab, &mut state.opened, &mut state.work);
    let range = layout.range.clone();
    let picked = diff_key(nav, key, layout.height, range, &patch.lines, &patch.rows);

    if let Some(picked) = picked
        && !picked.is_empty()
        && !patch.stages.is_empty()
    {
        let staged = stage_lines(patch, nav.selected, &picked);
        let reloaded = reload_work(&mut state.work, true);

        if let Err(err) = staged.and(reloaded) {
            state.notice = Some(failure(&err));
        }
    }
}

fn list_key(
    nav: &mut Nav,
    code: KeyCode,
    tree: &[Entry],
    collapsed: &mut [bool],
    rows: &[Row],
) -> Option<Vec<usize>> {
    let shown = visible(tree, collapsed);
    let at = shown.iter().position(|&k| k == nav.entry).unwrap_or(0);
    let entry = &tree[nav.entry];

    match code {
        KeyCode::Char(' ') => return Some(files_under(tree, nav.entry)),
        KeyCode::Char('j') | KeyCode::Down => pick(nav, tree, shown[(at + 1).min(shown.len() - 1)]),
        KeyCode::Char('k') | KeyCode::Up => pick(nav, tree, shown[at.saturating_sub(1)]),
        KeyCode::Char('g') | KeyCode::Home => pick(nav, tree, shown[0]),
        KeyCode::Char('G') | KeyCode::End => pick(nav, tree, shown[shown.len() - 1]),
        KeyCode::Enter if entry.file.is_none() => collapsed[nav.entry] = !collapsed[nav.entry],
        KeyCode::Char('l') if entry.file.is_none() => collapsed[nav.entry] = false,
        KeyCode::Enter | KeyCode::Char('l') => nav.focus = Focus::Diff,
        KeyCode::Char('h') if entry.file.is_none() && !collapsed[nav.entry] => {
            collapsed[nav.entry] = true
        }
        KeyCode::Char('h') => {
            if let Some(parent) = (0..nav.entry).rev().find(|&k| tree[k].depth < entry.depth) {
                pick(nav, tree, parent);
            }
        }
        KeyCode::Char('n') | KeyCode::Char('N') => {
            let query = super::find::query();
            let hit = |k: usize| name_hit(&tree[shown[k]], &query);

            if let Some(k) = step(shown.len(), at, code == KeyCode::Char('n'), hit) {
                pick(nav, tree, shown[k]);
            }
        }
        KeyCode::Esc => super::find::set(""),
        KeyCode::Char('s') => toggle_split(nav, rows),
        _ => {}
    }

    None
}

fn files_under(tree: &[Entry], entry: usize) -> Vec<usize> {
    if let Some(file) = tree[entry].file {
        return vec![file];
    }

    let depth = tree[entry].depth;

    tree[entry + 1..]
        .iter()
        .take_while(|e| e.depth > depth)
        .filter_map(|e| e.file)
        .collect()
}

fn sections_tree(
    lines: &[super::Line],
    files: &[FileStat],
    stages: &[Stage],
) -> (Vec<Entry>, usize, usize) {
    let part = |is_in: fn(Stage) -> bool| -> Vec<usize> {
        (0..files.len()).filter(|&f| is_in(stages[f])).collect()
    };

    let mut tree = part_tree(lines, files, part(|s| s == Stage::Unmerged));
    let changes_at = tree.len();

    tree.extend(part_tree(
        lines,
        files,
        part(|s| matches!(s, Stage::Unstaged | Stage::Untracked)),
    ));

    let staged_at = tree.len();

    tree.extend(part_tree(lines, files, part(|s| s == Stage::Staged)));
    (tree, changes_at, staged_at)
}

fn part_tree(lines: &[super::Line], files: &[FileStat], mut picked: Vec<usize>) -> Vec<Entry> {
    picked.sort_by(|&a, &b| file_path(lines, files[a]).cmp(file_path(lines, files[b])));

    let paths = picked.iter().map(|&f| file_path(lines, files[f]));

    super::tree::entries(paths)
        .into_iter()
        .map(|e| Entry {
            file: e.file.map(|k| picked[k]),
            ..e
        })
        .collect()
}

fn toggle_stage(patch: &Patch, picked: &[usize]) -> io::Result<()> {
    for &f in picked
        .iter()
        .filter(|&&f| patch.stages[f] == Stage::Unmerged)
    {
        let path = file_path(&patch.lines, patch.files[f]);
        let text = std::fs::read_to_string(path).unwrap_or_default();

        if super::has_markers(&text) {
            return Err(io::Error::other(format!(
                "{path} still has conflict markers"
            )));
        }
    }

    let (staged, rest): (Vec<usize>, Vec<usize>) = picked
        .iter()
        .partition(|&&f| patch.stages[f] == Stage::Staged);

    let paths = |set: &[usize]| -> Vec<&str> {
        set.iter()
            .map(|&f| file_path(&patch.lines, patch.files[f]))
            .collect()
    };

    if !rest.is_empty() {
        super::stage(&paths(&rest))?;
    }

    if !staged.is_empty() {
        super::unstage(&paths(&staged))?;
    }

    Ok(())
}

fn reload_work(work: &mut Screen, keep_file: bool) -> io::Result<()> {
    let patch = Patch::work(super::work()?);
    let old = std::mem::replace(work, Screen::new(patch));
    let tree = &work.patch.tree;

    let key = |k: usize, p: &Patch, e: &Entry| {
        let section = usize::from(k >= p.changes_at) + usize::from(k >= p.staged_at);

        (section, e.depth, e.name.clone())
    };
    let folded: Vec<_> = old
        .patch
        .tree
        .iter()
        .enumerate()
        .filter(|&(k, _)| old.collapsed[k])
        .map(|(k, e)| key(k, &old.patch, e))
        .collect();

    for (k, entry) in tree.iter().enumerate() {
        work.collapsed[k] = folded.contains(&key(k, &work.patch, entry));
    }

    work.nav.focus = old.nav.focus;
    work.nav.is_split = old.nav.is_split;
    work.nav.show_tree = old.nav.show_tree;

    let same = keep_file
        .then(|| same_file(&old.patch, old.nav.selected, &work.patch))
        .flatten();

    if let Some(file) = same
        && let Some(entry) = tree.iter().position(|e| e.file == Some(file))
    {
        work.nav.entry = entry;
        work.nav.selected = file;
        work.nav.cursor = old.nav.cursor;
        work.nav.top = old.nav.top;
        return Ok(());
    }

    let shown = visible(tree, &work.collapsed);

    if let Some(&entry) = shown
        .iter()
        .rev()
        .find(|&&k| k <= old.nav.entry)
        .or(shown.first())
    {
        pick(&mut work.nav, tree, entry);
    }

    Ok(())
}

fn same_file(old: &Patch, file: usize, new: &Patch) -> Option<usize> {
    let stage = *old.stages.get(file)?;
    let path = file_path(&old.lines, old.files[file]);

    (0..new.files.len())
        .find(|&f| new.stages[f] == stage && file_path(&new.lines, new.files[f]) == path)
}

fn pick(nav: &mut Nav, tree: &[Entry], entry: usize) {
    nav.entry = entry;

    if let Some(file) = tree[entry].file {
        open(nav, file);
    }
}

fn visible(tree: &[Entry], collapsed: &[bool]) -> Vec<usize> {
    let mut out = Vec::with_capacity(tree.len());
    let mut hidden_below: Option<usize> = None;

    for (k, entry) in tree.iter().enumerate() {
        if let Some(depth) = hidden_below {
            if entry.depth > depth {
                continue;
            }

            hidden_below = None;
        }

        out.push(k);

        if collapsed[k] {
            hidden_below = Some(entry.depth);
        }
    }

    out
}

fn diff_key(
    nav: &mut Nav,
    key: KeyEvent,
    height: usize,
    range: Range<usize>,
    lines: &[super::Line],
    rows: &[Row],
) -> Option<Vec<usize>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let split_rows = if nav.is_split { Some(rows) } else { None };

    match key.code {
        KeyCode::Char(' ') => return Some(picked_lines(*nav, lines, rows)),
        KeyCode::Esc if nav.anchor.is_some() => nav.anchor = None,
        KeyCode::Esc if !super::find::query().is_empty() => super::find::set(""),
        KeyCode::Esc => {
            nav.focus = Focus::List;
            nav.show_tree = true;
        }
        KeyCode::Char('j') | KeyCode::Down => nav.cursor += 1,
        KeyCode::Char('k') | KeyCode::Up => nav.cursor = nav.cursor.saturating_sub(1),
        KeyCode::Char('d') if ctrl => nav.cursor += height / 2,
        KeyCode::Char('u') if ctrl => nav.cursor = nav.cursor.saturating_sub(height / 2),
        KeyCode::Char('f') if ctrl => nav.cursor += height,
        KeyCode::PageDown => nav.cursor += height,
        KeyCode::Char('b') if ctrl => nav.cursor = nav.cursor.saturating_sub(height),
        KeyCode::PageUp => nav.cursor = nav.cursor.saturating_sub(height),
        KeyCode::Char('g') | KeyCode::Home => nav.cursor = range.start,
        KeyCode::Char('G') | KeyCode::End => nav.cursor = range.end,
        KeyCode::Char(']') => land(nav, jump(lines, split_rows, nav.cursor, range, true)),
        KeyCode::Char('[') => land(nav, jump(lines, split_rows, nav.cursor, range, false)),
        KeyCode::Char('n') => {
            let query = super::find::query();

            if let Some(at) = seek(lines, split_rows, range, nav.cursor + 1, true, &query) {
                land(nav, at);
            }
        }
        KeyCode::Char('N') => {
            let query = super::find::query();
            let from = if nav.cursor > range.start {
                nav.cursor - 1
            } else {
                range.end.saturating_sub(1)
            };

            if let Some(at) = seek(lines, split_rows, range, from, false, &query) {
                land(nav, at);
            }
        }
        KeyCode::Char('V') => {
            nav.anchor = if nav.anchor.is_some() {
                None
            } else {
                Some(nav.cursor)
            }
        }
        KeyCode::Char('s') => toggle_split(nav, rows),
        _ => {}
    }

    None
}

fn picked_lines(nav: Nav, lines: &[super::Line], rows: &[Row]) -> Vec<usize> {
    let to_lines = |at: usize| -> Vec<usize> {
        if !nav.is_split {
            return vec![at];
        }

        match rows[at] {
            Row::Wide(i) => vec![i],
            Row::Pair(old, new) => old.into_iter().chain(new).collect(),
        }
    };

    if let Some(picked) = selection(nav) {
        return picked
            .flat_map(to_lines)
            .filter(|&i| is_change(&lines[i]))
            .collect();
    }

    let Some(seed) = to_lines(nav.cursor)
        .into_iter()
        .find(|&i| is_change(&lines[i]))
    else {
        return Vec::new();
    };

    let mut start = seed;
    let mut end = seed;

    while start > 0 && is_change(&lines[start - 1]) {
        start -= 1;
    }

    while end + 1 < lines.len() && is_change(&lines[end + 1]) {
        end += 1;
    }

    (start..=end).collect()
}

fn stage_lines(patch: &Patch, file: usize, picked: &[usize]) -> io::Result<()> {
    let path = file_path(&patch.lines, patch.files[file]);
    let reverse = match patch.stages[file] {
        Stage::Unmerged => return Err(io::Error::other("resolve conflicts first")),
        Stage::Untracked => return super::stage(&[path]),
        Stage::Staged => true,
        Stage::Unstaged => false,
    };

    let range = file_range(patch.lines.len(), &patch.rows, &patch.files, file, false);

    match super::partial_patch(path, &patch.lines, range, picked, reverse) {
        Some(text) => super::apply_cached(&text, reverse),
        None => Ok(()),
    }
}

fn shift(tab: Tab, by: usize) -> Tab {
    let at = TAGS
        .iter()
        .position(|(t, _)| *t == tab)
        .expect("tab listed");

    TAGS[(at + by) % TAGS.len()].0
}

fn tabs_title(active: Tab) -> Line<'static> {
    let bands = palette::tints().tab_bands;
    let mut spans = vec![Span::raw(" ")];

    for (&(tab, name), (bg, text)) in TAGS.iter().zip(bands) {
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

fn history_key(history: &mut History, code: KeyCode, branches: &[Branch]) -> io::Result<Act> {
    if code == KeyCode::Char('\\') {
        history.show_branches = !history.show_branches;
        history.focus = if history.show_branches {
            Pane::Branches
        } else {
            Pane::Commits
        };
        return Ok(Act::Stay);
    }

    match history.focus {
        Pane::Commits => match code {
            KeyCode::Enter => return Ok(Act::Open),
            KeyCode::Char('n') | KeyCode::Char('N') => {
                let query = super::find::query();
                let hit = |k: usize| commit_hit(&history.commits[k], &query);
                let forward = code == KeyCode::Char('n');

                if let Some(k) = step(history.commits.len(), history.at, forward, hit) {
                    history.at = k;
                }
            }
            KeyCode::Esc if !super::find::query().is_empty() => super::find::set(""),
            KeyCode::Esc | KeyCode::Char('h') if history.show_branches => {
                history.focus = Pane::Branches
            }
            _ => history.at = commit_key(history.at, code, history.commits.len()),
        },
        Pane::Branches => {
            if let Some(branch) = branch_key(history, code, branches)? {
                return Ok(Act::Switch(branch));
            }

            follow_branch(history, branches)?;
        }
    }

    Ok(Act::Stay)
}

fn follow_branch(history: &mut History, branches: &[Branch]) -> io::Result<()> {
    if let Some(b) = history.tree.get(history.entry).and_then(|e| e.file)
        && history.branch != Some(b)
    {
        show_branch(history, branches, b)?;
    }

    Ok(())
}

fn show_branch(history: &mut History, branches: &[Branch], b: usize) -> io::Result<()> {
    history.commits = super::log(&branches[b].refname)?;
    history.branch = Some(b);
    history.at = 0;
    history.top = 0;
    Ok(())
}

fn branch_key(
    history: &mut History,
    code: KeyCode,
    branches: &[Branch],
) -> io::Result<Option<usize>> {
    if history.tree.is_empty() {
        return Ok(None);
    }

    let shown = history.rows();
    let at = shown.iter().position(|&k| k == history.entry).unwrap_or(0);
    let entry = &history.tree[history.entry];

    match code {
        KeyCode::Char('n') | KeyCode::Char('N') => {
            let query = super::find::query();
            let hit = |k: usize| name_hit(&history.tree[shown[k]], &query);

            if let Some(k) = step(shown.len(), at, code == KeyCode::Char('n'), hit) {
                history.entry = shown[k];
            }
        }
        KeyCode::Esc => super::find::set(""),
        KeyCode::Char('j') | KeyCode::Down => history.entry = shown[(at + 1).min(shown.len() - 1)],
        KeyCode::Char('k') | KeyCode::Up => history.entry = shown[at.saturating_sub(1)],
        KeyCode::Char('g') | KeyCode::Home => history.entry = shown[0],
        KeyCode::Char('G') | KeyCode::End => history.entry = shown[shown.len() - 1],
        KeyCode::Enter if entry.file.is_none() => {
            history.collapsed[history.entry] = !history.collapsed[history.entry]
        }
        KeyCode::Char(' ') => return Ok(entry.file),
        KeyCode::Char('l') if entry.file.is_none() => history.collapsed[history.entry] = false,
        KeyCode::Enter | KeyCode::Char('l') => {
            if let Some(branch) = entry.file {
                show_branch(history, branches, branch)?;
                history.focus = Pane::Commits;
            }
        }
        KeyCode::Char('h') if entry.file.is_none() && !history.collapsed[history.entry] => {
            history.collapsed[history.entry] = true
        }
        KeyCode::Char('h') => {
            let depth = entry.depth;
            let parent = (0..history.entry)
                .rev()
                .find(|&k| history.tree[k].depth < depth);

            if let Some(parent) = parent {
                history.entry = parent;
            }
        }
        _ => {}
    }

    Ok(None)
}

fn branch_label(entry: &Entry, is_shown: bool, is_head: bool, is_collapsed: bool) -> Line<'_> {
    let marker = if is_shown { "▌" } else { " " };

    let mut spans = vec![
        Span::styled(marker, Style::new().fg(Color::Magenta)),
        Span::raw("  ".repeat(entry.depth)),
    ];

    if entry.file.is_none() {
        let chevron = if is_collapsed { "▸ " } else { "▾ " };

        spans.push(Span::styled(
            chevron,
            Style::new().add_modifier(Modifier::DIM),
        ));
        spans.extend(lit(&entry.name, Style::new().add_modifier(Modifier::BOLD)));
        spans.push(Span::styled("/", Style::new().add_modifier(Modifier::BOLD)));

        return Line::from(spans);
    }

    let mut style = Style::new().fg(Color::Magenta);

    if is_head {
        style = style.add_modifier(Modifier::BOLD);
    }

    spans.push(Span::raw("  "));
    spans.extend(lit(&entry.name, style));

    Line::from(spans)
}

fn branch_width(tree: &[Entry], width: usize) -> usize {
    let widest = tree
        .iter()
        .map(|e| branch_label(e, false, false, false).width())
        .max()
        .unwrap_or(0);

    pane_width(widest, width)
}

fn draw_branches(frame: &mut Frame, area: Rect, history: &History, branches: &[Branch]) {
    if area.width == 0 {
        return;
    }

    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(palette::tints().rule));
    let inner = block.inner(area);

    frame.render_widget(block, area);

    let shown = history.rows();
    let cursor = (history.focus == Pane::Branches).then_some(palette::tints().branch_select);

    draw_branch_rows(
        frame,
        inner,
        history,
        branches,
        &shown,
        cursor,
        history.branch,
    );
}

fn draw_branch_rows(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    branches: &[Branch],
    shown: &[usize],
    cursor: Option<Color>,
    marked: Option<usize>,
) {
    let at = shown.iter().position(|&k| k == history.entry).unwrap_or(0);
    let first = at.saturating_sub((area.height as usize).saturating_sub(1));

    for (y, &k) in (area.y..area.bottom()).zip(shown.iter().skip(first)) {
        let rect = Rect {
            y,
            height: 1,
            ..area
        };

        let entry = &history.tree[k];
        let is_marked = match cursor {
            Some(_) => k == history.entry,
            None => entry.file.is_some() && entry.file == marked,
        };
        let is_head = entry.file.is_some_and(|b| branches[b].is_head);
        let label = branch_label(entry, is_marked, is_head, history.collapsed[k]);

        frame.render_widget(label, rect);

        if k == history.entry
            && let Some(color) = cursor
        {
            tint(frame, rect, color);
        }
    }
}

fn log_status(history: &History, notice: Option<&str>) -> Line<'static> {
    let note = notice.map_or(String::new(), |n| format!(" · {n}"));

    Line::from(format!(
        " commit {}/{}{note} ",
        history.at + 1,
        history.commits.len()
    ))
}

fn head_spans(branches: &[Branch], sync: Option<(u32, u32)>) -> Vec<Span<'static>> {
    let name = branches
        .iter()
        .find(|b| b.is_head)
        .map_or("HEAD", |b| b.name.as_str());

    let mut spans = vec![Span::raw(" "), branch_pill(name)];

    if let Some((ahead, behind)) = sync {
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

fn open_commit(commit: &Commit) -> io::Result<Screen> {
    let lines = super::commit_lines(commit)?;
    let detail = super::commit_detail(commit)?;
    let mut screen = Screen::new(Patch::new(lines));

    screen.head = commit_head(commit, &detail, &screen.patch.files);
    Ok(screen)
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

fn row_id(entry: &Entry, branches: &[Branch]) -> (usize, String, Option<String>) {
    let refname = entry.file.map(|b| branches[b].refname.clone());

    (entry.depth, entry.name.clone(), refname)
}

fn reload_all(
    work: &mut Screen,
    history: &mut History,
    branches: &mut Vec<Branch>,
) -> io::Result<()> {
    reload_work(work, true)?;

    let shown = history.branch.map(|b| branches[b].refname.clone());
    let cursor = history.tree.get(history.entry).map(|e| row_id(e, branches));
    let folded: Vec<_> = history
        .tree
        .iter()
        .zip(&history.collapsed)
        .filter(|&(_, &is_folded)| is_folded)
        .map(|(e, _)| row_id(e, branches))
        .collect();

    *branches = super::branches()?;

    let head = branches
        .iter()
        .find(|b| b.is_head)
        .map(|b| b.refname.clone());

    history.set_branches(branches, shown.or(head).as_deref());

    for (k, entry) in history.tree.iter().enumerate() {
        let id = row_id(entry, branches);

        history.collapsed[k] = folded.contains(&id);

        if cursor.as_ref() == Some(&id) {
            history.entry = k;
        }
    }

    let at = history.at;

    let rev = history
        .branch
        .map_or_else(|| "HEAD".to_owned(), |b| branches[b].refname.clone());

    history.commits = super::log(&rev)?;
    history.at = at.min(history.commits.len().saturating_sub(1));
    history.sync = super::ahead_behind();
    Ok(())
}

fn commit_key(at: usize, code: KeyCode, count: usize) -> usize {
    let last = count.saturating_sub(1);

    match code {
        KeyCode::Char('j') | KeyCode::Down => (at + 1).min(last),
        KeyCode::Char('k') | KeyCode::Up => at.saturating_sub(1),
        KeyCode::Char('g') | KeyCode::Home => 0,
        KeyCode::Char('G') | KeyCode::End => last,
        _ => at,
    }
}

fn draw_commits(frame: &mut Frame, area: Rect, commits: &[Commit], top: usize, at: usize) {
    let graph = graph_rows(commits);
    let graph_cols = graph.iter().map(Vec::len).max().unwrap_or(0);
    let age_cols = commits.iter().map(|c| c.age.len()).max().unwrap_or(0);
    let author_cols = commits
        .iter()
        .map(|c| c.author.len())
        .max()
        .unwrap_or(0)
        .min(20);

    let shown = commits.iter().enumerate().skip(top);

    for (y, (k, commit)) in (area.y..area.bottom()).zip(shown) {
        let sha = commit.sha.get(..7).unwrap_or(&commit.sha);

        let author = format!("{:<author_cols$.author_cols$}", commit.author);
        let mut spans = vec![Span::raw(" ")];

        spans.extend(lit(sha, Style::new().fg(Color::Yellow)));
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            format!("{:<age_cols$}", commit.age),
            Style::new().add_modifier(Modifier::DIM),
        ));
        spans.push(Span::raw("  "));
        spans.extend(lit(&author, Style::new().fg(Color::Blue)));
        spans.push(Span::raw("  "));

        for &(glyph, fill, lane) in &graph[k] {
            let style = Style::new().fg(LANE_COLORS[lane % LANE_COLORS.len()]);

            spans.push(Span::styled(glyph, style));
            spans.push(Span::styled(fill, style));
        }

        spans.push(Span::raw(" ".repeat(2 * (graph_cols - graph[k].len()) + 1)));

        let used: usize = spans.iter().map(Span::width).sum();
        let room = (area.width as usize).saturating_sub(used + 1);
        let refs = refs_label(&commit.refs, room / 2);
        let gap = if refs.is_empty() { 0 } else { 1 };
        let subject = clip(&commit.subject, room.saturating_sub(refs.width() + gap));

        spans.extend(lit(subject, Style::new()));

        let rect = Rect {
            y,
            height: 1,
            ..area
        };
        let refs_rect = Rect {
            width: rect.width.saturating_sub(1),
            ..rect
        };

        frame.render_widget(Line::from(spans), rect);
        frame.render_widget(
            Line::from(lit(&refs, Style::new().fg(Color::Magenta))).right_aligned(),
            refs_rect,
        );

        if k == at {
            tint(frame, rect, palette::tints().select);
        }
    }
}

fn commit_head(commit: &Commit, detail: &Detail, files: &[FileStat]) -> Vec<Line<'static>> {
    let sha = commit.sha.get(..7).unwrap_or(&commit.sha).to_owned();
    let pr = detail.pr.map_or(String::new(), |n| format!(" · #{n}"));
    let added: u32 = files.iter().map(|f| f.added).sum();
    let removed: u32 = files.iter().map(|f| f.removed).sum();
    let muted = Style::new().fg(palette::tints().muted);

    let mut out = vec![Line::styled(
        format!(" {}", commit.subject),
        Style::new().add_modifier(Modifier::BOLD),
    )];

    if !detail.body.is_empty() {
        let body: Vec<&str> = detail.body.lines().collect();
        let trailers = trailer_start(&body);

        out.push(Line::raw(""));

        for (k, line) in body.iter().enumerate() {
            let style = if k >= trailers { muted } else { Style::new() };

            out.push(Line::styled(format!(" {line}"), style));
        }
    }

    out.push(Line::raw(""));
    out.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(sha, Style::new().fg(Color::Yellow)),
        Span::styled(" · ", muted),
        Span::styled(commit.author.clone(), Style::new().fg(Color::Blue)),
    ]));
    out.push(Line::from(vec![
        Span::raw(format!(" {}", detail.date)),
        Span::styled(format!(" · {}", commit.age), muted),
        Span::styled(pr, Style::new().fg(Color::Magenta)),
        Span::styled(tags(&commit.refs), Style::new().fg(Color::Magenta)),
    ]));
    out.push(Line::raw(""));
    out.push(Line::from(vec![
        Span::raw(format!(" {} files changed  ", files.len())),
        Span::styled(format!("+{added}"), Style::new().fg(Color::Green)),
        Span::raw("  "),
        Span::styled(format!("-{removed}"), Style::new().fg(Color::Red)),
    ]));

    out
}

fn trailer_start(body: &[&str]) -> usize {
    let start = body
        .iter()
        .rposition(|l| l.trim().is_empty())
        .map_or(0, |k| k + 1);
    let is_trailer = |line: &&str| {
        line.split_once(": ")
            .is_some_and(|(key, _)| is_trailer_key(key))
    };

    if start < body.len() && body[start..].iter().all(is_trailer) {
        start
    } else {
        body.len()
    }
}

const TRAILER_WORDS: [&str; 4] = ["Closes", "Fixes", "Refs", "Resolves"];

fn is_trailer_key(key: &str) -> bool {
    let is_word = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');

    is_word && (key.contains('-') || TRAILER_WORDS.contains(&key))
}

type Cell = (&'static str, &'static str, usize);

const LANES_MAX: usize = 12;
const LANE_COLORS: [Color; 6] = [
    Color::Blue,
    Color::Magenta,
    Color::Green,
    Color::Yellow,
    Color::Cyan,
    Color::Red,
];

fn graph_rows(commits: &[Commit]) -> Vec<Vec<Cell>> {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut out = Vec::with_capacity(commits.len());

    for commit in commits {
        let sha = Some(commit.sha.as_str());
        let col = match lanes.iter().position(|l| *l == sha) {
            Some(col) => col,
            None => free_lane(&mut lanes),
        };
        let merging: Vec<usize> = (0..lanes.len())
            .filter(|&i| i != col && lanes[i] == sha)
            .collect();

        for &i in &merging {
            lanes[i] = None;
        }

        lanes[col] = commit.parents.first().map(String::as_str);

        let mut joined = Vec::new();

        for parent in commit.parents.iter().skip(1) {
            match lanes.iter().position(|l| *l == Some(parent.as_str())) {
                Some(i) => joined.push((i, false)),
                None => {
                    let i = free_lane(&mut lanes);

                    lanes[i] = Some(parent);
                    joined.push((i, true));
                }
            }
        }

        out.push(graph_cells(&lanes, col, &merging, &joined));

        while lanes.last() == Some(&None) {
            lanes.pop();
        }
    }

    out
}

fn free_lane(lanes: &mut Vec<Option<&str>>) -> usize {
    match lanes.iter().position(Option::is_none) {
        Some(i) => i,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

fn graph_cells(
    lanes: &[Option<&str>],
    col: usize,
    merging: &[usize],
    joined: &[(usize, bool)],
) -> Vec<Cell> {
    let edges = merging.iter().chain(joined.iter().map(|(i, _)| i));
    let low = edges.clone().fold(col, |low, &i| low.min(i));
    let high = edges.fold(col, |high, &i| high.max(i));

    (0..lanes.len().min(LANES_MAX))
        .map(|i| {
            let joint = joined.iter().find(|&&(j, _)| j == i);
            let glyph = if i == col {
                "●"
            } else if merging.contains(&i) {
                if i > col { "╯" } else { "╰" }
            } else if let Some(&(_, is_new)) = joint {
                match (is_new, i > col) {
                    (true, true) => "╮",
                    (true, false) => "╭",
                    (false, true) => "┤",
                    (false, false) => "├",
                }
            } else if lanes[i].is_some() {
                "│"
            } else if low < i && i < high {
                "─"
            } else {
                " "
            };
            let fill = if low <= i && i < high { "─" } else { " " };

            (glyph, fill, i)
        })
        .collect()
}

fn refs_label(refs: &str, cols: usize) -> String {
    const COLS_MIN: usize = 4;

    if refs.is_empty() || cols < COLS_MIN {
        return String::new();
    }

    let full = format!("({refs})");

    if full.width() <= cols {
        full
    } else {
        format!("({}…)", clip(refs, cols - 3))
    }
}

fn clip(text: &str, cols: usize) -> &str {
    let mut used = 0;

    for (i, c) in text.char_indices() {
        used += c.width().unwrap_or(0);

        if used > cols {
            return &text[..i];
        }
    }

    text
}

fn tags(refs: &str) -> String {
    let tags: Vec<&str> = refs
        .split(", ")
        .filter_map(|r| r.strip_prefix("tag: "))
        .collect();

    if tags.is_empty() {
        String::new()
    } else {
        format!(" · tag: {}", tags.join(", "))
    }
}

fn draw_head(frame: &mut Frame, area: Rect, head: &[Line<'static>]) {
    if area.height == 0 {
        return;
    }

    let block = Block::new()
        .borders(Borders::BOTTOM)
        .border_style(Style::new().fg(palette::tints().rule));
    let inner = block.inner(area);

    frame.render_widget(block, area);

    let picks = head_picks(head.len(), inner.height as usize);
    let more = Line::styled(" …", Style::new().fg(palette::tints().muted));

    for (y, pick) in (inner.y..inner.bottom()).zip(picks) {
        let line = pick.map_or_else(|| more.clone(), |k| head[k].clone());

        frame.render_widget(
            line,
            Rect {
                y,
                height: 1,
                ..inner
            },
        );
    }
}

fn head_picks(len: usize, room: usize) -> Vec<Option<usize>> {
    const TAIL: usize = 3;

    if len <= room || room <= TAIL + 1 {
        return (0..len.min(room)).map(Some).collect();
    }

    let top = room - TAIL - 1;
    let mut out: Vec<Option<usize>> = (0..top).map(Some).collect();

    out.push(None);
    out.extend((len - TAIL..len).map(Some));
    assert_eq!(out.len(), room);
    out
}

fn draw_placeholder(frame: &mut Frame, area: Rect, tab: Tab) {
    let name = TAGS.iter().find(|(t, _)| *t == tab).expect("tab listed").1;

    let middle = Rect {
        y: area.y + area.height / 2,
        height: 1.min(area.height),
        ..area
    };

    let text = Line::styled(
        format!("{name}: not built yet"),
        Style::new().fg(palette::tints().muted),
    );

    frame.render_widget(text.centered(), middle);
}

fn file_stats(lines: &[super::Line]) -> Vec<FileStat> {
    let mut out: Vec<FileStat> = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        match (line, out.last_mut()) {
            (super::Line::File(_), _) => out.push(FileStat {
                line: i,
                added: 0,
                removed: 0,
            }),
            (super::Line::Add { .. }, Some(file)) => file.added += 1,
            (super::Line::Del { .. }, Some(file)) => file.removed += 1,
            _ => {}
        }
    }

    out
}

fn file_path(lines: &[super::Line], stat: FileStat) -> &str {
    let super::Line::File(path) = &lines[stat.line] else {
        unreachable!("stat points at a file line");
    };

    path
}

fn entry_label<'a>(
    entry: &'a Entry,
    patch: &Patch,
    is_current: bool,
    is_collapsed: bool,
) -> Line<'a> {
    let marker = if is_current { "▌" } else { " " };
    let marker_color = match entry.file.and_then(|f| patch.stages.get(f)) {
        Some(Stage::Unmerged) => Color::Red,
        Some(Stage::Staged) => Color::Green,
        _ => Color::Blue,
    };

    let mut spans = vec![
        Span::styled(marker, Style::new().fg(marker_color)),
        Span::raw("  ".repeat(entry.depth)),
    ];

    let Some(file) = entry.file else {
        let chevron = if is_collapsed { "▸ " } else { "▾ " };

        spans.push(Span::styled(
            chevron,
            Style::new().add_modifier(Modifier::DIM),
        ));
        spans.extend(lit(&entry.name, Style::new().add_modifier(Modifier::BOLD)));
        spans.push(Span::styled("/", Style::new().add_modifier(Modifier::BOLD)));

        return Line::from(spans);
    };

    let stat = patch.files[file];
    let mut name_style = Style::new();

    if is_current {
        name_style = name_style.add_modifier(Modifier::BOLD);
    }

    if patch.stages.get(file) == Some(&Stage::Untracked) {
        name_style = name_style.add_modifier(Modifier::DIM);
    }

    if patch.stages.get(file) == Some(&Stage::Unmerged) {
        name_style = name_style.fg(Color::Red);
        spans.push(Span::styled(
            "! ",
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    } else {
        spans.push(Span::raw("  "));
    }

    spans.extend(lit(&entry.name, name_style));

    if stat.added > 0 {
        spans.push(Span::styled(
            format!(" +{}", stat.added),
            Style::new().fg(Color::Green),
        ));
    }

    if stat.removed > 0 {
        spans.push(Span::styled(
            format!(" -{}", stat.removed),
            Style::new().fg(Color::Red),
        ));
    }

    Line::from(spans)
}

fn list_width(patch: &Patch, branch_cols: usize, width: usize) -> usize {
    let widest = patch
        .tree
        .iter()
        .map(|e| entry_label(e, patch, false, false).width())
        .max()
        .unwrap_or(0)
        .max(branch_cols);

    pane_width(widest, width)
}

fn branch_width_of(history: &History) -> usize {
    history
        .rows()
        .into_iter()
        .map(|k| branch_label(&history.tree[k], false, false, false).width())
        .max()
        .unwrap_or(0)
}

fn pane_width(widest: usize, width: usize) -> usize {
    if width < 80 {
        return 0;
    }

    (widest + 2)
        .clamp(PANE_COLS_MIN, PANE_COLS_MAX)
        .min(width / 3)
}

fn draw_files(
    frame: &mut Frame,
    area: Rect,
    patch: &Patch,
    collapsed: &[bool],
    nav: Nav,
    branch_part: Option<(&History, &[Branch], bool)>,
) {
    if area.width == 0 {
        return;
    }

    let list_block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(palette::tints().rule));

    let inner = list_block.inner(area);
    frame.render_widget(list_block, area);

    let shown = visible(&patch.tree, collapsed);
    let changes_at = shown.partition_point(|&k| k < patch.changes_at);
    let staged_at = shown.partition_point(|&k| k < patch.staged_at);
    let conflicts = &shown[..changes_at];
    let changes = &shown[changes_at..staged_at];
    let staged = &shown[staged_at..];
    let branch_rows = branch_part.map_or(Vec::new(), |(history, ..)| history.rows());
    let in_branches = branch_part.is_some_and(|(.., in_branches)| in_branches);
    let has_cursor = nav.focus == Focus::List;

    let section = |rows: usize, above: usize, band: u16| -> u16 {
        if rows == 0 {
            0
        } else {
            rows as u16 + band + u16::from(above > 0)
        }
    };

    let heights = section_heights(
        inner.height,
        [
            section(conflicts.len(), 0, 1),
            section(changes.len(), conflicts.len(), 0),
            section(staged.len(), changes_at + changes.len(), 1),
            section(branch_rows.len(), shown.len(), 1),
        ],
    );

    let mut y = inner.y;
    let areas = heights.map(|height| {
        let area = Rect { y, height, ..inner };

        y += height;
        area
    });

    let file_cursor = has_cursor && !in_branches;
    let tints = palette::tints();
    let conflict_list = draw_band(frame, areas[0], " Conflicts", tints.conflict_band, false);
    let changes_gap = u16::from(!conflicts.is_empty() && areas[1].height >= 2);
    let changes_list = Rect {
        y: areas[1].y + changes_gap,
        height: areas[1].height - changes_gap,
        ..inner
    };
    let staged_list = draw_band(frame, areas[2], " Staged", tints.staged_band, staged_at > 0);

    for (area, part, color) in [
        (conflict_list, conflicts, tints.conflict_select),
        (changes_list, changes, tints.select),
        (staged_list, staged, tints.staged_select),
    ] {
        let cursor = file_cursor.then_some(color);

        draw_entries(frame, area, patch, collapsed, nav, part, cursor);
    }

    if let Some((history, branches, _)) = branch_part {
        let has_above = !shown.is_empty();
        let list = draw_band(frame, areas[3], " Branches", tints.branch_band, has_above);
        let branch_cursor = has_cursor && in_branches;
        let head = branches.iter().position(|b| b.is_head);

        draw_branch_rows(
            frame,
            list,
            history,
            branches,
            &branch_rows,
            branch_cursor.then_some(tints.branch_select),
            head,
        );
    }
}

fn section_heights<const N: usize>(height: u16, needs: [u16; N]) -> [u16; N] {
    if needs.iter().sum::<u16>() <= height {
        return needs;
    }

    let cap = (height / N as u16).max(3);
    let mut out = needs.map(|need| need.min(cap));
    let mut spare = height.saturating_sub(out.iter().sum());

    for k in 0..N {
        let more = (needs[k] - out[k]).min(spare);

        out[k] += more;
        spare -= more;
    }

    let mut left = height;

    for rows in &mut out {
        *rows = (*rows).min(left);
        left -= *rows;
    }

    out
}

fn draw_band(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    (bg, text): (Color, Color),
    has_above: bool,
) -> Rect {
    if area.height == 0 {
        return area;
    }

    let gap = u16::from(has_above && area.height >= 3);
    let header = Rect {
        y: area.y + gap,
        height: 1,
        ..area
    };
    let band = Style::new().bg(bg).fg(text).add_modifier(Modifier::BOLD);

    frame.buffer_mut().set_style(header, band);
    frame.render_widget(Line::styled(title.to_owned(), band), header);

    Rect {
        y: header.bottom(),
        height: area.height - gap - 1,
        ..area
    }
}

fn draw_entries(
    frame: &mut Frame,
    area: Rect,
    patch: &Patch,
    collapsed: &[bool],
    nav: Nav,
    part: &[usize],
    cursor: Option<Color>,
) {
    let at = part.iter().position(|&k| k == nav.entry);
    let first = at.map_or(0, |at| {
        at.saturating_sub((area.height as usize).saturating_sub(1))
    });

    for (y, &k) in (area.y..area.bottom()).zip(part.iter().skip(first)) {
        let rect = Rect {
            y,
            height: 1,
            ..area
        };

        let entry = &patch.tree[k];
        let is_current = entry.file == Some(nav.selected);
        let label = entry_label(entry, patch, is_current, collapsed[k]);

        frame.render_widget(label, rect);

        if k == nav.entry
            && let Some(color) = cursor
        {
            tint(frame, rect, color);
        }
    }
}

fn code(line: &super::Line) -> Option<&str> {
    match line {
        super::Line::Same { line, .. }
        | super::Line::Add { line, .. }
        | super::Line::Del { line, .. } => Some(line),
        _ => None,
    }
}

fn is_hit(lines: &[super::Line], split_rows: Option<&[Row]>, at: usize, query: &str) -> bool {
    let hit =
        |i: usize| code(&lines[i]).is_some_and(|t| !super::find::matches(t, query).is_empty());

    match split_rows {
        Some(rows) => match rows[at] {
            Row::Pair(old, new) => old.is_some_and(hit) || new.is_some_and(hit),
            Row::Wide(_) => false,
        },
        None => hit(at),
    }
}

fn seek(
    lines: &[super::Line],
    split_rows: Option<&[Row]>,
    range: Range<usize>,
    from: usize,
    forward: bool,
    query: &str,
) -> Option<usize> {
    if query.is_empty() {
        return None;
    }

    let hit = |at: &usize| is_hit(lines, split_rows, *at, query);

    if forward {
        let from = from.min(range.end);

        (from..range.end).chain(range.start..from).find(hit)
    } else {
        let from = from.min(range.end.saturating_sub(1));

        (range.start..=from)
            .rev()
            .chain((from + 1..range.end).rev())
            .find(hit)
    }
}

fn is_change(line: &super::Line) -> bool {
    matches!(line, super::Line::Add { .. } | super::Line::Del { .. })
}

fn is_change_row(lines: &[super::Line], split_rows: Option<&[Row]>, at: usize) -> bool {
    match split_rows {
        Some(rows) => match rows[at] {
            Row::Pair(old, new) => old.or(new).is_some_and(|i| is_change(&lines[i])),
            Row::Wide(_) => false,
        },
        None => is_change(&lines[at]),
    }
}

fn jump(
    lines: &[super::Line],
    split_rows: Option<&[Row]>,
    at: usize,
    range: Range<usize>,
    forward: bool,
) -> usize {
    let hit = |at: usize| {
        is_change_row(lines, split_rows, at)
            && (at == range.start || !is_change_row(lines, split_rows, at - 1))
    };

    if forward {
        (at + 1..range.end).find(|&at| hit(at)).unwrap_or(at)
    } else {
        (range.start..at).rev().find(|&at| hit(at)).unwrap_or(at)
    }
}

fn land(nav: &mut Nav, at: usize) {
    if at == nav.cursor {
        return;
    }

    nav.cursor = at;
    nav.center = true;
}

fn open(nav: &mut Nav, file: usize) {
    nav.selected = file;
    nav.top = 0;
    nav.cursor = 0;
    nav.anchor = None;
}

fn toggle_split(nav: &mut Nav, rows: &[Row]) {
    if nav.is_split {
        nav.top = rows[nav.top].first();
        nav.cursor = rows[nav.cursor].focus_line();
    } else {
        nav.top = rows.iter().position(|r| r.first() >= nav.top).unwrap_or(0);
        nav.cursor = rows
            .iter()
            .position(|r| r.contains(nav.cursor))
            .unwrap_or(0);
    }

    nav.is_split = !nav.is_split;
    nav.anchor = None;
}

fn file_range(
    line_count: usize,
    rows: &[Row],
    files: &[FileStat],
    file: usize,
    is_split: bool,
) -> Range<usize> {
    let Some(stat) = files.get(file) else {
        return 0..0;
    };

    let start = stat.line;
    let end = files.get(file + 1).map_or(line_count, |f| f.line);

    if is_split {
        rows.partition_point(|r| r.first() < start)..rows.partition_point(|r| r.first() < end)
    } else {
        start..end
    }
}

fn settle(nav: &mut Nav, range: Range<usize>, height: usize, row_height: impl Fn(usize) -> usize) {
    if range.is_empty() {
        nav.top = range.start;
        nav.cursor = range.start;
        return;
    }

    nav.cursor = nav.cursor.clamp(range.start, range.end - 1);

    if nav.center {
        nav.center = false;
        nav.top = centered_top(nav.cursor, range.start, height, &row_height);
    }

    nav.top = nav
        .top
        .clamp(range.start, last_top(range, height, &row_height));

    if nav.cursor < nav.top {
        nav.top = nav.cursor;
        return;
    }

    let mut used = 0;
    let mut fits = nav.cursor;

    for at in (nav.top..=nav.cursor).rev() {
        used += row_height(at);
        if used > height {
            break;
        }

        fits = at;
    }

    nav.top = fits;
}

fn centered_top(
    cursor: usize,
    start: usize,
    height: usize,
    row_height: impl Fn(usize) -> usize,
) -> usize {
    let mut used = row_height(cursor) / 2;
    let mut top = cursor;

    for at in (start..cursor).rev() {
        used += row_height(at);
        if used > height / 2 {
            break;
        }

        top = at;
    }

    top
}

fn last_top(range: Range<usize>, height: usize, row_height: impl Fn(usize) -> usize) -> usize {
    let mut used = 0;

    for at in range.clone().rev() {
        used += row_height(at);
        if used > height {
            return (at + 1).min(range.end - 1);
        }
    }

    range.start
}

fn split_widths(width: usize) -> (usize, usize) {
    let half = width / 2;

    (half, width.saturating_sub(half + 1))
}

fn pair_height(
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rw: Row,
    width: usize,
) -> usize {
    let (left_cols, right_cols) = split_widths(width);

    match rw {
        Row::Wide(_) => 1,
        Row::Pair(old, new) => {
            let left = old.map_or(0, |i| {
                side(&lines[i], &marks[i], &colors[i], true, left_cols).len()
            });
            let right = new.map_or(0, |i| {
                side(&lines[i], &marks[i], &colors[i], false, right_cols).len()
            });

            left.max(right)
        }
    }
}

fn selection(nav: Nav) -> Option<RangeInclusive<usize>> {
    nav.anchor
        .map(|anchor| anchor.min(nav.cursor)..=anchor.max(nav.cursor))
}

fn mark_selection(frame: &mut Frame, nav: Nav, drawn: &[(usize, Rect)]) {
    let Some(picked) = selection(nav) else {
        return;
    };

    let select = palette::tints().select;

    for (_, rect) in drawn.iter().filter(|(at, _)| picked.contains(at)) {
        tint(frame, *rect, select);
    }
}

fn tint(frame: &mut Frame, area: Rect, bg: Color) {
    let found = palette::tints().found;
    let buffer = frame.buffer_mut();
    let area = area.intersection(buffer.area);

    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buffer[(x, y)];

            if cell.bg != found {
                cell.set_bg(bg);
            }
        }
    }
}

fn mouse(capture: bool) -> io::Result<()> {
    if capture {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), DisableMouseCapture)
    }
}

fn mouse_drag(nav: &mut Nav, drag: &mut Drag, event: MouseEvent, drawn: &[(usize, Rect)]) -> bool {
    let spot = Position::new(event.column, event.row);

    match event.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let Some(&(at, _)) = drawn.iter().find(|(_, rect)| rect.contains(spot)) else {
                return false;
            };

            nav.focus = Focus::Diff;
            nav.cursor = at;
            nav.anchor = Some(at);
            *drag = Drag::Held;
            false
        }
        MouseEventKind::Drag(MouseButton::Left) if *drag == Drag::Held => {
            if let Some(at) = nearest_row(drawn, event.row) {
                nav.cursor = at;
            }

            false
        }
        MouseEventKind::Up(MouseButton::Left) if *drag == Drag::Held => {
            if nav.anchor == Some(nav.cursor) {
                nav.anchor = None;
                *drag = Drag::Idle;
                return false;
            }

            *drag = Drag::Released;
            true
        }
        MouseEventKind::ScrollDown => {
            nav.focus = Focus::Diff;
            nav.cursor += 3;
            false
        }
        MouseEventKind::ScrollUp => {
            nav.focus = Focus::Diff;
            nav.cursor = nav.cursor.saturating_sub(3);
            false
        }
        _ => false,
    }
}

fn nearest_row(drawn: &[(usize, Rect)], y: u16) -> Option<usize> {
    let &(first, top) = drawn.first()?;
    let &(last, _) = drawn.last()?;

    if y < top.y {
        return Some(first.saturating_sub(1));
    }

    Some(
        drawn
            .iter()
            .find(|(_, rect)| y < rect.bottom())
            .map_or(last + 1, |(at, _)| *at),
    )
}

fn copy_picked(lines: &[super::Line], rows: &[Row], nav: Nav) -> io::Result<Option<usize>> {
    let split_rows = if nav.is_split { Some(rows) } else { None };
    let picked = selection(nav).unwrap_or(nav.cursor..=nav.cursor);
    let text = yank_text(lines, split_rows, picked);

    if text.is_empty() {
        return Ok(None);
    }

    copy(&text)?;
    Ok(Some(text.matches('\n').count()))
}

fn yank_text(
    lines: &[super::Line],
    split_rows: Option<&[Row]>,
    picked: RangeInclusive<usize>,
) -> String {
    let mut at: Vec<usize> = match split_rows {
        Some(rows) => rows[picked]
            .iter()
            .flat_map(|r| match *r {
                Row::Wide(i) => [Some(i), None],
                Row::Pair(old, new) => [old, new],
            })
            .flatten()
            .collect(),
        None => picked.collect(),
    };

    at.sort_unstable();
    at.dedup();

    let has_new = at
        .iter()
        .any(|&i| matches!(lines[i], super::Line::Same { .. } | super::Line::Add { .. }));

    let mut out = String::new();

    for i in at {
        let text = match &lines[i] {
            super::Line::Same { line, .. } | super::Line::Add { line, .. } if has_new => line,
            super::Line::Del { line, .. } if !has_new => line,
            _ => continue,
        };

        out.push_str(text);
        out.push('\n');
    }

    out
}

fn copy(text: &str) -> io::Result<()> {
    let mut out = io::stdout();

    write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    out.flush()
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let byte = |k: usize| chunk.get(k).copied().unwrap_or(0) as u32;
        let n = byte(0) << 16 | byte(1) << 8 | byte(2);

        for k in 0..4 {
            if k <= chunk.len() {
                out.push(DIGITS[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }

    assert_eq!(out.len(), bytes.len().div_ceil(3) * 4);
    out
}

fn mark_cursor(
    frame: &mut Frame,
    view: Rect,
    lines: &[super::Line],
    rows: &[Row],
    nav: Nav,
    drawn: &[(usize, Rect)],
) {
    let Some(&(_, rect)) = drawn.iter().find(|(at, _)| *at == nav.cursor) else {
        return;
    };

    let halves = match (nav.is_split, rows.get(nav.cursor)) {
        (true, Some(&Row::Pair(old, new))) => {
            let (left_cols, right_cols) = split_widths(view.width as usize);

            let left = Rect {
                width: left_cols as u16,
                ..rect
            };

            let right = Rect {
                x: rect.x + left_cols as u16 + 1,
                width: right_cols as u16,
                ..rect
            };

            vec![(left, old, 4), (right, new, 4)]
        }
        (true, Some(&Row::Wide(i))) => vec![(rect, Some(i), 9)],
        _ => vec![(rect, Some(nav.cursor), 9)],
    };

    for (area, line, gutter) in halves {
        let bg = line.map_or(palette::tints().select, |i| cursor_bg(&lines[i]));

        tint(frame, area, bg);

        let has_numbers = line.is_some_and(|i| code(&lines[i]).is_some());

        if has_numbers {
            let number = Rect {
                height: 1,
                width: gutter.min(area.width),
                ..area
            };

            frame.buffer_mut().set_style(
                number,
                Style::new()
                    .fg(Color::Reset)
                    .add_modifier(Modifier::BOLD)
                    .remove_modifier(Modifier::DIM),
            );
        }
    }
}

fn cursor_bg(line: &super::Line) -> Color {
    let tints = palette::tints();

    match line {
        super::Line::Add { .. } => tints.add_mark,
        super::Line::Del { .. } => tints.del_mark,
        _ => tints.select,
    }
}

fn grow(drawn: &mut [(usize, Rect)], y: u16) {
    if let Some((_, rect)) = drawn.last_mut() {
        rect.height = y - rect.y;
    }
}

fn status(
    lines: &[super::Line],
    rows: &[Row],
    files: &[FileStat],
    nav: Nav,
    notice: Option<&str>,
) -> Line<'static> {
    let note = notice.map_or(String::new(), |n| format!(" · {n}"));

    let Some(&stat) = files.get(nav.selected) else {
        return Line::from(format!(" no changes{note} "));
    };

    let start = stat.line;
    let end = files.get(nav.selected + 1).map_or(lines.len(), |f| f.line);
    let line = if nav.is_split {
        rows.get(nav.cursor).map_or(start, |r| r.focus_line())
    } else {
        nav.cursor
    };

    let starts_change = |i: usize| is_change(&lines[i]) && !is_change(&lines[i - 1]);
    let changes = (start + 1..end).filter(|&i| starts_change(i)).count();
    let change = (start + 1..=line.min(end - 1))
        .filter(|&i| starts_change(i))
        .count();

    let number = match &lines[line] {
        super::Line::Same { new, .. } | super::Line::Add { new, .. } => format!(" · L{new}"),
        super::Line::Del { old, .. } => format!(" · L{old}"),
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

fn target_of(in_log: bool, in_branches: bool, pane: Pane, focus: Focus) -> Target {
    match (in_log, pane, focus) {
        _ if in_branches => Target::Branches,
        (true, Pane::Branches, _) => Target::Branches,
        (true, Pane::Commits, _) => Target::Log,
        (false, _, Focus::List) => Target::Files,
        (false, _, Focus::Diff) => Target::Diff,
    }
}

fn search_count(
    target: Target,
    patch: &Patch,
    collapsed: &[bool],
    nav: Nav,
    history: &History,
    query: &str,
) -> String {
    match target {
        Target::Diff => found_count(&patch.lines, &patch.rows, &patch.files, nav, query),
        Target::Files => {
            let shown = visible(&patch.tree, collapsed);
            let at = shown.iter().position(|&k| k == nav.entry).unwrap_or(0);

            tally(shown.len(), at, |k| name_hit(&patch.tree[shown[k]], query))
        }
        Target::Branches => {
            let shown = history.rows();
            let at = shown.iter().position(|&k| k == history.entry).unwrap_or(0);

            tally(shown.len(), at, |k| {
                name_hit(&history.tree[shown[k]], query)
            })
        }
        Target::Log => tally(history.commits.len(), history.at, |k| {
            commit_hit(&history.commits[k], query)
        }),
    }
}

fn tally(count: usize, at: usize, hit: impl Fn(usize) -> bool) -> String {
    let total = (0..count).filter(|&k| hit(k)).count();

    if total == 0 {
        return "no match".to_owned();
    }

    let k = (0..=at.min(count - 1)).filter(|&k| hit(k)).count();

    format!("{k}/{total}")
}

fn seek_list(
    count: usize,
    from: usize,
    forward: bool,
    hit: impl Fn(usize) -> bool,
) -> Option<usize> {
    if count == 0 {
        return None;
    }

    let from = from.min(count - 1);

    if forward {
        (from..count).chain(0..from).find(|&k| hit(k))
    } else {
        (0..=from)
            .rev()
            .chain((from + 1..count).rev())
            .find(|&k| hit(k))
    }
}

fn step(count: usize, at: usize, forward: bool, hit: impl Fn(usize) -> bool) -> Option<usize> {
    if count == 0 {
        return None;
    }

    let from = if forward {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    };

    seek_list(count, from, forward, hit)
}

fn name_hit(entry: &Entry, query: &str) -> bool {
    !super::find::matches(&entry.name, query).is_empty()
}

fn commit_hit(commit: &Commit, query: &str) -> bool {
    [&commit.sha, &commit.author, &commit.refs, &commit.subject]
        .iter()
        .any(|text| !super::find::matches(text, query).is_empty())
}

fn lit(text: &str, style: Style) -> Vec<Span<'static>> {
    let found = super::find::ranges(text);
    let hit = Style {
        bg: Some(palette::tints().found),
        ..style
    };

    let mut out = Vec::new();
    let mut at = 0;

    for range in found {
        if at < range.start {
            out.push(Span::styled(text[at..range.start].to_owned(), style));
        }

        out.push(Span::styled(text[range.clone()].to_owned(), hit));
        at = range.end;
    }

    if at < text.len() {
        out.push(Span::styled(text[at..].to_owned(), style));
    }

    out
}

fn found_count(
    lines: &[super::Line],
    rows: &[Row],
    files: &[FileStat],
    nav: Nav,
    query: &str,
) -> String {
    let split_rows = if nav.is_split { Some(rows) } else { None };
    let range = file_range(lines.len(), rows, files, nav.selected, nav.is_split);
    let hit = |at: &usize| is_hit(lines, split_rows, *at, query);
    let total = range.clone().filter(hit).count();

    if total == 0 {
        return "no match".to_owned();
    }

    let upto = nav.cursor.min(range.end.saturating_sub(1));
    let k = (range.start..=upto).filter(hit).count();

    format!("{k}/{total}")
}

fn hint_line(hints: &[&str], room: usize) -> Option<Line<'static>> {
    let (last, rest) = hints.split_last()?;
    let mut text = String::from(" ");

    for hint in rest {
        if text.len() + hint.len() + 2 + last.len() + 1 > room {
            break;
        }

        text.push_str(hint);
        text.push_str("  ");
    }

    text.push_str(last);
    text.push(' ');

    if text.len() > room {
        return None;
    }

    let muted = Style::new().fg(palette::tints().muted);

    Some(Line::from(Span::styled(text, muted)).right_aligned())
}

fn draw_help(frame: &mut Frame, is_open: bool) {
    if !is_open {
        return;
    }

    let key_cols = HELP
        .iter()
        .flat_map(|(_, keys)| keys.iter().map(|(key, _)| key.len()))
        .max()
        .unwrap_or(0);

    let mut lines = Vec::new();

    for (title, keys) in HELP {
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }

        lines.push(Line::styled(
            format!(" {title}"),
            Style::new().add_modifier(Modifier::BOLD),
        ));

        for (key, what) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!("   {key:<key_cols$}"), Style::new().fg(Color::Blue)),
                Span::raw(format!("  {what}")),
            ]));
        }
    }

    let area = frame.area();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 3;
    let width = width.min(area.width.saturating_sub(4));
    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));

    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(Line::styled(" keys ", Style::new().fg(Color::Reset)));
    let inner = block.inner(popup);

    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(block, popup);

    for (y, line) in (inner.y..inner.bottom()).zip(lines) {
        frame.render_widget(
            line,
            Rect {
                y,
                height: 1,
                ..inner
            },
        );
    }
}

fn start_switch(
    job: &mut Option<Job>,
    history: &mut History,
    branches: &[Branch],
    b: usize,
) -> Option<String> {
    if branches[b].is_head {
        return Some(format!("already on {}", branches[b].name));
    }

    if let Some(running) = job {
        return Some(format!("busy: {}…", running.doing));
    }

    *job = Some(super::switch(&branches[b], branches));
    history.branch = None;
    history.at = 0;
    history.top = 0;
    None
}

fn suspend<F>(terminal: &mut DefaultTerminal, title: Option<&str>, run: F) -> io::Result<String>
where
    F: FnOnce() -> io::Result<std::process::ExitStatus>,
{
    let mut out = io::stdout();

    execute!(out, DisableMouseCapture, LeaveAlternateScreen)?;
    ratatui::crossterm::terminal::disable_raw_mode()?;

    if let Some(title) = title {
        writeln!(out, "$ {title}")?;
    }

    let note = match run() {
        Ok(status) if status.success() => "done".to_owned(),
        Ok(status) => status.to_string(),
        Err(err) => err.to_string(),
    };

    ratatui::crossterm::terminal::enable_raw_mode()?;

    if title.is_some() {
        write!(out, "\n[{note}] press any key to return")?;
        out.flush()?;
        wait_key()?;
        write!(out, "\r\n")?;
    }

    execute!(out, EnterAlternateScreen, Clear(ClearType::All))?;
    *terminal = DefaultTerminal::new(CrosstermBackend::new(io::stdout()))?;
    Ok(note)
}

fn wait_key() -> io::Result<()> {
    loop {
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            return Ok(());
        }
    }
}

fn line_at(rows: &[Row], nav: Nav) -> usize {
    if !nav.is_split {
        return nav.cursor;
    }

    match rows[nav.cursor] {
        Row::Wide(i) => i,
        Row::Pair(old, new) => new.or(old).unwrap_or(0),
    }
}

fn edit_line(patch: &Patch, file: usize, at: Option<usize>) -> Option<u32> {
    let range = file_range(patch.lines.len(), &patch.rows, &patch.files, file, false);
    let start = at.unwrap_or(range.start).clamp(range.start, range.end);
    let is_conflict = patch.stages.get(file) == Some(&Stage::Unmerged);
    let changed = |line: &super::Line| match line {
        super::Line::Add { new, .. } => Some(*new),
        super::Line::Del { old, .. } if is_conflict => Some(*old),
        _ => None,
    };
    let any = |line: &super::Line| match line {
        super::Line::Same { new, .. } => Some(*new),
        _ => changed(line),
    };
    let body = &patch.lines[start..range.end];

    if at.is_none()
        && let Some(line) = body.iter().find_map(changed)
    {
        return Some(line);
    }

    body.iter().find_map(any)
}

fn draw_command(frame: &mut Frame, command: Option<&CommandLine>, commands: &[String]) {
    let Some(command) = command else {
        return;
    };

    let area = frame.area();
    let rows = commands.len().min(COMMAND_ROWS_MAX);
    let width = 60.min(area.width.saturating_sub(4));
    let height = (rows as u16 + 3).min(area.height.saturating_sub(2));

    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };

    let text = Style::new().fg(Color::Reset);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(Line::styled(" run ", text));
    let inner = block.inner(popup);
    let line = |y: u16| Rect {
        y,
        height: 1,
        ..inner
    };

    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(block, popup);

    let input_y = inner.bottom().saturating_sub(1);

    frame.render_widget(
        Line::from(vec![
            Span::styled(" :", text),
            Span::styled(command.typed.clone(), text.add_modifier(Modifier::BOLD)),
            Span::styled("▏", text),
        ]),
        line(input_y),
    );

    let first = command.pick.map_or(0, |p| (p + 1).saturating_sub(rows));
    let newest = commands.iter().rev().enumerate().skip(first);
    let muted = Style::new().fg(palette::tints().muted);

    for (y, (k, past)) in (inner.y..input_y).rev().zip(newest) {
        frame.render_widget(Line::styled(format!("  {past}"), muted), line(y));

        if command.pick == Some(k) {
            tint(frame, line(y), palette::tints().select);
        }
    }
}

fn draw_output(frame: &mut Frame, output: Option<&mut Output>) {
    let Some(output) = output else {
        return;
    };

    const LIVE_ROWS: u16 = 16;
    const LIVE_COLS: u16 = 100;

    let area = frame.area();
    let longest = output
        .text
        .lines()
        .map(|l| Line::raw(latest(l)).width())
        .max()
        .unwrap_or(0);
    let width = if output.is_live {
        LIVE_COLS
    } else {
        longest.max(output.title.len()) as u16 + 4
    };
    let width = width.min(area.width.saturating_sub(4));
    let rows = wrap_text(&output.text, width.saturating_sub(4) as usize);
    let height = if output.is_live {
        LIVE_ROWS + 2
    } else {
        rows.len() as u16 + 2
    };
    let height = height.min(area.height.saturating_sub(4));
    let shown = height.saturating_sub(2) as usize;
    let last = rows.len().saturating_sub(shown);

    output.top = if output.follow {
        last
    } else {
        output.top.min(last)
    };
    output.follow = output.top == last;

    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };

    let text = Style::new().fg(Color::Reset);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(palette::tints().rule))
        .title(Line::styled(format!(" {} ", output.title), text));
    let inner = block.inner(popup);

    frame.render_widget(ratatui::widgets::Clear, popup);
    frame.render_widget(block, popup);

    for (y, row) in (inner.y..inner.bottom()).zip(&rows[output.top..]) {
        frame.render_widget(
            Line::styled(format!(" {row}"), text),
            Rect {
                y,
                height: 1,
                ..inner
            },
        );
    }
}

fn latest(line: &str) -> &str {
    line.rsplit('\r')
        .find(|part| !part.is_empty())
        .unwrap_or("")
}

fn exit_label(status: &io::Result<std::process::ExitStatus>) -> String {
    match status {
        Ok(code) => code
            .code()
            .map_or_else(|| "killed".to_owned(), |n| format!("exit {n}")),
        Err(_) => "did not start".to_owned(),
    }
}

fn wrap_text(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut rows = Vec::new();

    for line in text.lines().map(latest) {
        let mut row = String::new();
        let mut used = 0;

        for c in line.chars().filter(|c| !c.is_control()) {
            let w = c.width().unwrap_or(0);

            if used + w > cols {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }

            row.push(c);
            used += w;
        }

        rows.push(row);
    }

    rows
}

fn find_title(query: &str, is_typing: bool, count: &str) -> Line<'static> {
    let text = Style::new().fg(Color::Reset);
    let caret = if is_typing { "▏" } else { "" };

    Line::from(vec![
        Span::styled(" /", text),
        Span::styled(query.to_owned(), text.add_modifier(Modifier::BOLD)),
        Span::styled(format!("{caret}  {count} "), text),
    ])
    .right_aligned()
}

fn draw_split(
    frame: &mut Frame,
    area: Rect,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rows: &[Row],
    visible: Range<usize>,
) -> Vec<(usize, Rect)> {
    let (left_cols, right_cols) = split_widths(area.width as usize);
    let mut drawn = Vec::new();
    let mut y = area.y;

    for at in visible {
        if y < area.bottom() {
            drawn.push((
                at,
                Rect {
                    y,
                    height: 1,
                    ..area
                },
            ));
        }

        match rows[at] {
            Row::Wide(i) => {
                for line in row(&lines[i], &marks[i], &colors[i], area.width as usize) {
                    if y >= area.bottom() {
                        return drawn;
                    }

                    let full = Rect {
                        y,
                        height: 1,
                        ..area
                    };

                    frame.render_widget(line, full);
                    y += 1;
                    grow(&mut drawn, y);
                }
            }
            Row::Pair(old, new) => {
                let left = old.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], true, left_cols)
                });
                let right = new.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], false, right_cols)
                });

                for k in 0..left.len().max(right.len()) {
                    if y >= area.bottom() {
                        return drawn;
                    }

                    let full = Rect {
                        y,
                        height: 1,
                        ..area
                    };

                    let left_rect = Rect {
                        width: left_cols as u16,
                        ..full
                    };

                    let divider = Rect {
                        x: area.x + left_cols as u16,
                        width: 1.min(area.width - left_cols as u16),
                        ..full
                    };

                    let right_rect = Rect {
                        x: area.x + left_cols as u16 + 1,
                        width: right_cols as u16,
                        ..full
                    };

                    frame.render_widget(
                        Span::styled("│", Style::new().fg(palette::tints().rule)),
                        divider,
                    );

                    if let Some(line) = left.get(k) {
                        frame.render_widget(line, left_rect);
                    }

                    if let Some(line) = right.get(k) {
                        frame.render_widget(line, right_rect);
                    }

                    y += 1;
                    grow(&mut drawn, y);
                }
            }
        }
    }

    drawn
}

fn side<'a>(
    line: &'a super::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    is_old: bool,
    cols: usize,
) -> Vec<Line<'a>> {
    let (n, mark, text, marks, style) = match line {
        super::Line::Same { old, new, line } => {
            let n = if is_old { *old } else { *new };
            (n, ' ', line.as_ref(), &[][..], Style::new())
        }

        super::Line::Add { new, line } => (
            *new,
            '▌',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Green).bg(palette::tints().add),
        ),
        super::Line::Del { old, line } => (
            *old,
            '▌',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Red).bg(palette::tints().del),
        ),
        _ => unreachable!("pair holds content lines"),
    };

    wrapped(format!("{n:>4} "), mark, text, marks, colors, style, cols)
}

fn draw(
    frame: &mut Frame,
    area: Rect,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    visible: Range<usize>,
) -> Vec<(usize, Rect)> {
    let mut drawn = Vec::new();
    let mut y = area.y;

    for i in visible {
        if y < area.bottom() {
            drawn.push((
                i,
                Rect {
                    y,
                    height: 1,
                    ..area
                },
            ));
        }

        for line in row(&lines[i], &marks[i], &colors[i], area.width as usize) {
            if y >= area.bottom() {
                return drawn;
            }

            let full = Rect {
                y,
                height: 1,
                ..area
            };

            frame.render_widget(line, full);
            y += 1;
            grow(&mut drawn, y);
        }
    }

    drawn
}

fn row<'a>(
    line: &'a super::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    cols: usize,
) -> Vec<Line<'a>> {
    match line {
        super::Line::File(path) => vec![
            Line::styled(path.as_ref(), Style::new().fg(Color::Cyan)).add_modifier(Modifier::BOLD),
        ],
        super::Line::Hunk(text) => vec![Line::styled(
            text.as_ref(),
            Style::new().add_modifier(Modifier::DIM),
        )],
        super::Line::Same { old, new, line } => wrapped(
            gutter(Some(*old), Some(*new)),
            ' ',
            line.as_ref(),
            &[],
            colors,
            Style::new(),
            cols,
        ),
        super::Line::Add { new, line } => wrapped(
            gutter(None, Some(*new)),
            '▌',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Green).bg(palette::tints().add),
            cols,
        ),
        super::Line::Del { old, line } => wrapped(
            gutter(Some(*old), None),
            '▌',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Red).bg(palette::tints().del),
            cols,
        ),
        super::Line::Note(text) => vec![Line::styled(
            text.as_ref(),
            Style::new().add_modifier(Modifier::DIM),
        )],
    }
}

fn gutter(old: Option<u32>, new: Option<u32>) -> String {
    let num = |n: Option<u32>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));

    format!("{} {} ", num(old), num(new))
}

fn wrapped<'a>(
    gutter: String,
    mark: char,
    text: &'a str,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
    cols: usize,
) -> Vec<Line<'a>> {
    let blank = " ".repeat(gutter.len());
    let pieces = breaks(text, cols.saturating_sub(gutter.len() + 2));

    pieces
        .into_iter()
        .enumerate()
        .map(|(k, piece)| {
            let gutter = if k == 0 {
                gutter.clone()
            } else {
                blank.clone()
            };
            let mark = format!("{mark} ");

            let mut spans = vec![
                Span::styled(gutter, Style::new().add_modifier(Modifier::DIM)),
                Span::styled(mark, style),
            ];
            spans.extend(split(text, piece, marks, colors, style));

            tinted(Line::from(spans), style)
        })
        .collect()
}

fn breaks(text: &str, cols: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut used) = (0, 0);

    for (i, c) in text.char_indices() {
        let width = c.width().unwrap_or(0);
        if used + width > cols && used > 0 {
            out.push(start..i);
            (start, used) = (i, 0);
        }

        used += width;
    }

    out.push(start..text.len());
    out
}

fn tinted(line: Line<'_>, style: Style) -> Line<'_> {
    match style.bg {
        Some(bg) => line.bg(bg),
        None => line,
    }
}

fn split<'a>(
    text: &'a str,
    window: Range<usize>,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
) -> Vec<Span<'a>> {
    let found = super::find::ranges(text);
    let mut cuts: Vec<usize> = colors
        .iter()
        .map(|(r, _)| r.start)
        .chain(marks.iter().flat_map(|r| [r.start, r.end]))
        .chain(found.iter().flat_map(|r| [r.start, r.end]))
        .filter(|at| window.contains(at))
        .chain([window.start, window.end])
        .collect();

    cuts.sort_unstable();
    cuts.dedup();

    cuts.windows(2)
        .map(|w| {
            let piece = &text[w[0]..w[1]];

            let style = if found.iter().any(|f| f.contains(&w[0])) {
                Style {
                    bg: Some(palette::tints().found),
                    ..style
                }
            } else if marks.iter().any(|m| m.contains(&w[0])) {
                Style {
                    bg: palette::tints().mark(style.bg),
                    ..style
                }
            } else {
                style
            };

            match colors.iter().find(|(r, _)| r.contains(&w[0])) {
                Some((_, Color::Indexed(super::syntax::COMMENT))) => {
                    Span::styled(piece, style.fg(palette::tints().muted))
                }
                Some((_, fg)) => Span::styled(piece, style.fg(*fg)),
                None => Span::styled(piece, style),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_folder_hides_only_its_own_rows() {
        let tree = super::super::tree::entries(["x/y/a/b/c/d/test.txt", "x/y/a/dump.txt", "z.txt"]);
        let mut collapsed = vec![false; tree.len()];

        assert_eq!(visible(&tree, &collapsed), [0, 1, 2, 3, 4]);

        collapsed[1] = true;
        assert_eq!(visible(&tree, &collapsed), [0, 1, 3, 4]);

        collapsed[0] = true;
        assert_eq!(visible(&tree, &collapsed), [0, 4]);
    }

    #[test]
    fn brackets_jump_between_runs_of_changed_lines() {
        let t = |s: &str| s.into();
        let lines = [
            super::super::Line::File(t("x.rs")),
            super::super::Line::Hunk(t("@@ -1,4 +1,4 @@")),
            super::super::Line::Same {
                old: 1,
                new: 1,
                line: t("a"),
            },
            super::super::Line::Del {
                old: 2,
                line: t("b"),
            },
            super::super::Line::Add {
                new: 2,
                line: t("B"),
            },
            super::super::Line::Same {
                old: 3,
                new: 3,
                line: t("c"),
            },
            super::super::Line::Add {
                new: 4,
                line: t("d"),
            },
        ];

        assert_eq!(jump(&lines, None, 0, 0..7, true), 3);
        assert_eq!(jump(&lines, None, 3, 0..7, true), 6);
        assert_eq!(jump(&lines, None, 6, 0..7, true), 6);
        assert_eq!(jump(&lines, None, 6, 0..7, false), 3);

        let rows = split_rows(&lines);

        assert_eq!(jump(&lines, Some(&rows), 0, 0..rows.len(), true), 3);
        assert_eq!(jump(&lines, Some(&rows), 3, 0..rows.len(), true), 5);
    }

    #[test]
    fn drag_past_the_edges_steps_one_row_out() {
        let rect = |y: u16, height: u16| Rect::new(10, y, 40, height);
        let drawn = [(4, rect(2, 1)), (5, rect(3, 2)), (6, rect(5, 1))];

        assert_eq!(nearest_row(&drawn, 0), Some(3));
        assert_eq!(nearest_row(&drawn, 2), Some(4));
        assert_eq!(nearest_row(&drawn, 4), Some(5));
        assert_eq!(nearest_row(&drawn, 5), Some(6));
        assert_eq!(nearest_row(&drawn, 9), Some(7));
        assert_eq!(nearest_row(&[], 3), None);
    }

    #[test]
    fn seek_wraps_and_skips_headers() {
        let t = |s: &str| s.into();
        let lines = [
            super::super::Line::File(t("foo.rs")),
            super::super::Line::Hunk(t("@@ foo @@")),
            super::super::Line::Same {
                old: 1,
                new: 1,
                line: t("foo"),
            },
            super::super::Line::Del {
                old: 2,
                line: t("bar"),
            },
            super::super::Line::Add {
                new: 2,
                line: t("Foo2"),
            },
            super::super::Line::Same {
                old: 3,
                new: 3,
                line: t("baz"),
            },
        ];

        assert_eq!(seek(&lines, None, 0..6, 0, true, "foo"), Some(2));
        assert_eq!(seek(&lines, None, 0..6, 3, true, "foo"), Some(4));
        assert_eq!(seek(&lines, None, 0..6, 5, true, "foo"), Some(2));
        assert_eq!(seek(&lines, None, 0..6, 1, false, "foo"), Some(4));
        assert_eq!(seek(&lines, None, 0..6, 0, true, "Foo"), Some(4));
        assert_eq!(seek(&lines, None, 0..6, 0, true, "nope"), None);

        let rows = split_rows(&lines);

        assert_eq!(
            seek(&lines, Some(&rows), 0..rows.len(), 3, true, "foo"),
            Some(3)
        );
        assert_eq!(
            seek(&lines, Some(&rows), 0..rows.len(), 4, true, "bar"),
            Some(3)
        );
    }

    #[test]
    fn list_search_wraps_both_ways() {
        let names = ["main", "feat/x", "fix", "origin/main"];
        let hit = |k: usize| names[k].contains("ma");

        assert_eq!(seek_list(4, 0, true, hit), Some(0));
        assert_eq!(seek_list(4, 1, true, hit), Some(3));
        assert_eq!(step(4, 3, true, hit), Some(0));
        assert_eq!(step(4, 0, false, hit), Some(3));
        assert_eq!(step(4, 0, true, |_| false), None);
        assert_eq!(seek_list(0, 0, true, hit), None);
        assert_eq!(tally(4, 3, hit), "2/2");
        assert_eq!(tally(4, 1, hit), "1/2");
        assert_eq!(tally(4, 0, |_| false), "no match");
    }

    #[test]
    fn changes_on_top_staged_below_untracked_marked() {
        let file = |p: &str| super::super::Line::File(p.into());
        let add = || super::super::Line::Add {
            new: 1,
            line: "x".into(),
        };

        let patch = Patch::work(vec![
            (Stage::Staged, vec![file("src/a.rs"), add()]),
            (
                Stage::Unstaged,
                vec![file("src/a.rs"), add(), file("src/b.rs"), add()],
            ),
            (Stage::Untracked, vec![file("notes.md"), add()]),
        ]);

        let rows: Vec<(usize, &str, Option<usize>)> = patch
            .tree
            .iter()
            .map(|e| (e.depth, e.name.as_str(), e.file))
            .collect();

        assert_eq!(
            rows,
            [
                (0, "notes.md", Some(3)),
                (0, "src", None),
                (1, "a.rs", Some(1)),
                (1, "b.rs", Some(2)),
                (0, "src", None),
                (1, "a.rs", Some(0)),
            ]
        );
        assert_eq!(patch.staged_at, 4);
        assert_eq!(files_under(&patch.tree, 1), [1, 2]);
        assert_eq!(files_under(&patch.tree, 4), [0]);

        let label = |k: usize| entry_label(&patch.tree[k], &patch, false, false);
        let name_style = |k: usize| {
            label(k)
                .spans
                .iter()
                .find(|span| span.content == patch.tree[k].name)
                .map(|span| span.style)
                .expect("name span")
        };

        assert!(label(1).to_string().ends_with("src/"));
        assert!(name_style(0).add_modifier.contains(Modifier::DIM));
        assert!(!name_style(2).add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn staged_rule_sits_right_below_the_changes() {
        let file = |p: &str| super::super::Line::File(p.into());
        let add = || super::super::Line::Add {
            new: 1,
            line: "x".into(),
        };

        let patch = Patch::work(vec![
            (Stage::Staged, vec![file("src/a.rs"), add()]),
            (Stage::Unstaged, vec![file("src/b.rs"), add()]),
            (Stage::Untracked, vec![file("notes.md"), add()]),
        ]);
        let screen = Screen::new(patch);

        let backend = ratatui::backend::TestBackend::new(30, 12);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");

        terminal
            .draw(|f| {
                draw_files(
                    f,
                    f.area(),
                    &screen.patch,
                    &screen.collapsed,
                    screen.nav,
                    None,
                )
            })
            .expect("draw");

        let buffer = terminal.backend().buffer();
        let row = |y: u16| -> String { (0..30).map(|x| buffer[(x, y)].symbol()).collect() };

        assert!(row(0).contains("notes.md"));
        assert!(row(2).contains("b.rs"));
        assert_eq!(row(3).trim(), "│");
        assert!(row(4).starts_with(" Staged "));
        assert!((0..29).all(|x| buffer[(x, 4)].bg == palette::tints().staged_band.0));
        assert!(row(6).contains("a.rs"));
    }

    #[test]
    fn sections_get_their_rows_then_share_a_short_pane() {
        assert_eq!(section_heights(20, [3, 4, 5]), [3, 4, 5]);
        assert_eq!(section_heights(20, [30, 4, 10]), [10, 4, 6]);
        assert_eq!(section_heights(4, [5, 4, 5]), [3, 1, 0]);
    }

    #[test]
    fn conflicts_come_first_with_a_red_mark() {
        let file = |p: &str| super::super::Line::File(p.into());
        let add = || super::super::Line::Add {
            new: 1,
            line: "x".into(),
        };
        let conflict = super::super::conflict_lines("z.txt", "<<<<<<< a\no\n=======\nt\n>>>>>>> b");

        let patch = Patch::work(vec![
            (Stage::Unmerged, conflict),
            (Stage::Staged, vec![file("s.rs"), add()]),
            (Stage::Unstaged, vec![file("a.rs"), add()]),
            (Stage::Untracked, Vec::new()),
        ]);
        let names: Vec<&str> = patch.tree.iter().map(|e| e.name.as_str()).collect();
        let label = entry_label(&patch.tree[0], &patch, false, false);

        assert_eq!(names, ["z.txt", "a.rs", "s.rs"]);
        assert_eq!((patch.changes_at, patch.staged_at), (1, 2));
        assert_eq!(label.spans[2].content, "! ");
    }

    #[test]
    fn local_branches_are_flat_and_remotes_fold_by_remote() {
        let branches = super::super::parse_branches(
            "*\0refs/heads/main\n \0refs/heads/feat/x\n \0refs/remotes/origin/main",
        );
        let mut history = History::new(Vec::new(), &branches);
        let names = |history: &History| -> Vec<String> {
            let rows = history.rows();

            rows.iter().map(|&k| history.tree[k].name.clone()).collect()
        };

        assert_eq!(names(&history), ["main", "feat/x", "origin", "main"]);
        assert_eq!(history.tree[3].depth, 1);

        history.local_only = true;

        assert_eq!(names(&history), ["main", "feat/x"]);
    }

    #[test]
    fn edit_opens_on_the_first_change_or_the_cursor() {
        let conflict =
            super::super::conflict_lines("z.txt", "a\n<<<<<<< x\no\n=======\nt\n>>>>>>> y\nb");
        let patch = Patch::work(vec![
            (Stage::Unmerged, conflict),
            (Stage::Staged, Vec::new()),
            (Stage::Unstaged, Vec::new()),
            (Stage::Untracked, Vec::new()),
        ]);

        assert_eq!(edit_line(&patch, 0, None), Some(3));
        assert_eq!(edit_line(&patch, 0, Some(0)), Some(1));
        assert_eq!(edit_line(&patch, 0, Some(5)), Some(7));
    }

    #[test]
    fn long_head_keeps_its_last_three_lines() {
        assert_eq!(head_picks(4, 6), [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(
            head_picks(9, 6),
            [Some(0), Some(1), None, Some(6), Some(7), Some(8)]
        );
        assert_eq!(head_picks(9, 4), [Some(0), Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn trailers_are_the_last_paragraph_of_key_value_lines() {
        assert_eq!(trailer_start(&["Signed-off-by: A <a@x>"]), 0);
        assert_eq!(trailer_start(&["why", "", "Co-authored-by: B <b@x>"]), 2);
        assert_eq!(
            trailer_start(&["why", "", "note: not a trailer list", "more"]),
            4
        );
        assert_eq!(trailer_start(&["plain body"]), 1);
        assert_eq!(trailer_start(&["ci: code owners for every path"]), 1);
        assert_eq!(trailer_start(&["why", "", "Fixes: #4"]), 2);
    }

    #[test]
    fn header_lists_only_tags_from_refs() {
        assert_eq!(
            tags("HEAD -> main, tag: v0.1.1, origin/main"),
            " · tag: v0.1.1"
        );
        assert_eq!(tags("tag: v2, tag: v1"), " · tag: v2, v1");
        assert_eq!(tags("main"), "");
    }

    #[test]
    fn graph_opens_a_lane_at_a_merge_and_closes_it_at_the_base() {
        let commit = |sha: &str, parents: &[&str]| Commit {
            sha: sha.to_owned(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            author: String::new(),
            age: String::new(),
            refs: String::new(),
            subject: String::new(),
        };
        let commits = [
            commit("m", &["a", "b"]),
            commit("b", &["a"]),
            commit("c", &["a"]),
            commit("a", &[]),
        ];
        let text = |row: &[Cell]| -> String {
            row.iter()
                .flat_map(|&(glyph, fill, _)| [glyph, fill])
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        let rows: Vec<String> = graph_rows(&commits).iter().map(|r| text(r)).collect();

        assert_eq!(rows, ["●─╮", "│ ●", "│ │ ●", "●─╯─╯"]);
    }

    #[test]
    fn refs_stay_whole_or_get_cut_with_an_ellipsis() {
        assert_eq!(refs_label("main", 20), "(main)");
        assert_eq!(refs_label("HEAD -> main, origin/main", 12), "(HEAD -> m…)");
        assert_eq!(refs_label("main", 3), "");
        assert_eq!(refs_label("", 20), "");
        assert_eq!(clip("héllo", 2), "hé");
        assert_eq!(clip("日本語", 3), "日");
    }

    #[test]
    fn branches_band_sits_below_staged() {
        let file = |p: &str| super::super::Line::File(p.into());
        let add = || super::super::Line::Add {
            new: 1,
            line: "x".into(),
        };

        let patch = Patch::work(vec![
            (Stage::Staged, vec![file("a.rs"), add()]),
            (Stage::Unstaged, vec![file("b.rs"), add()]),
            (Stage::Untracked, Vec::new()),
        ]);
        let screen = Screen::new(patch);
        let branches = super::super::parse_branches("*\0refs/heads/main\n \0refs/heads/feat");
        let history = History::new(Vec::new(), &branches);
        let part = Some((&history, &branches[..], false));

        let backend = ratatui::backend::TestBackend::new(30, 12);
        let mut terminal = ratatui::Terminal::new(backend).expect("test terminal");

        terminal
            .draw(|f| {
                draw_files(
                    f,
                    f.area(),
                    &screen.patch,
                    &screen.collapsed,
                    screen.nav,
                    part,
                )
            })
            .expect("draw");

        let buffer = terminal.backend().buffer();
        let row = |y: u16| -> String { (0..30).map(|x| buffer[(x, y)].symbol()).collect() };

        assert!(row(0).contains("b.rs"));
        assert!(row(2).starts_with(" Staged "));
        assert!(row(3).contains("a.rs"));
        assert!(row(5).starts_with(" Branches "));
        assert!(row(6).contains("feat") || row(6).contains("main"));
        assert!(row(7).contains("feat") || row(7).contains("main"));
    }

    #[test]
    fn progress_lines_keep_their_latest_state() {
        assert_eq!(
            latest("Counting 50%\rCounting 100%, done.\r"),
            "Counting 100%, done."
        );
        assert_eq!(latest("plain"), "plain");
        assert_eq!(wrap_text("a 1\ra 2\nb", 10), ["a 2", "b"]);
    }

    #[test]
    fn output_wraps_at_width_and_keeps_blank_lines() {
        assert_eq!(wrap_text("abcde\n\nfg", 2), ["ab", "cd", "e", "", "fg"]);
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
        let text = |room: usize| hint_line(&hints, room).map(|line| line.to_string());

        assert_eq!(
            text(100).as_deref(),
            Some(" j/k  space stage  / find  q quit ")
        );
        assert_eq!(text(26).as_deref(), Some(" j/k  space stage  q quit "));
        assert_eq!(text(13).as_deref(), Some(" j/k  q quit "));
        assert_eq!(text(8).as_deref(), Some(" q quit "));
        assert_eq!(text(7), None);
    }

    #[test]
    fn side_panes_stay_between_min_and_max() {
        assert_eq!(pane_width(5, 79), 0);
        assert_eq!(pane_width(5, 80), PANE_COLS_MIN);
        assert_eq!(pane_width(30, 120), 32);
        assert_eq!(pane_width(90, 200), PANE_COLS_MAX);
        assert_eq!(pane_width(90, 90), 30);
    }

    #[test]
    fn base64_pads_to_whole_quads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn yank_keeps_new_side_unless_only_removed_lines_picked() {
        let t = |s: &str| s.into();
        let lines = [
            super::super::Line::Hunk(t("@@ -1,3 +1,3 @@")),
            super::super::Line::Same {
                old: 1,
                new: 1,
                line: t("a"),
            },
            super::super::Line::Del {
                old: 2,
                line: t("b"),
            },
            super::super::Line::Add {
                new: 2,
                line: t("B"),
            },
            super::super::Line::Same {
                old: 3,
                new: 3,
                line: t("c"),
            },
        ];

        assert_eq!(yank_text(&lines, None, 0..=4), "a\nB\nc\n");
        assert_eq!(yank_text(&lines, None, 2..=2), "b\n");
        assert_eq!(yank_text(&lines, None, 0..=0), "");

        let rows = split_rows(&lines);

        assert_eq!(yank_text(&lines, Some(&rows), 1..=2), "a\nB\n");
        assert_eq!(yank_text(&lines, Some(&rows), 0..=3), "a\nB\nc\n");
    }
}
