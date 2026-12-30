use super::*;

use crate::stash::{self, Stash, What};

const NAME_COLS_MAX: usize = 26;
const ASK_COLS: u16 = 50;

#[derive(Default)]
pub struct Stashes {
    pub list: Vec<Stash>,
    pub at: usize,
    pub doomed: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StashAsk {
    choices: Vec<Choice>,
    picked: Option<usize>,
    typed: String,
}

#[derive(Debug, PartialEq, Eq)]
struct Choice {
    key: char,
    what: What,
    label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    First,
    Last,
}

impl Edge {
    fn of(self, count: usize) -> usize {
        match self {
            Edge::First => 0,
            Edge::Last => count - 1,
        }
    }
}

impl Stashes {
    pub fn cols(&self) -> usize {
        let cols = |stash: &Stash| stash.name.width().min(NAME_COLS_MAX) + 4 + 4;

        self.list.iter().map(cols).max().unwrap_or(0)
    }

    pub fn picked(&self) -> Option<&Stash> {
        self.list.get(self.at)
    }
}

pub fn load_stashes(state: &mut State) -> io::Result<()> {
    let list = stash::stashes(diff::root())?;
    let Stashes { list: old, at, .. } = &state.stashes;
    let picked = old.get(*at).map(|stash| &stash.sha);

    let at = list
        .iter()
        .position(|stash| Some(&stash.sha) == picked)
        .unwrap_or(*at)
        .min(list.len().saturating_sub(1));

    state.stashes = Stashes {
        list,
        at,
        ..Stashes::default()
    };

    Ok(())
}

pub fn shown_section(state: &State) -> Section {
    let has = |section: Section| match section {
        Section::Files => !state.work.patch.files.is_empty(),
        Section::Stash => !state.stashes.list.is_empty(),
        Section::Branches => !state.history.rows().is_empty(),
    };

    [
        state.section,
        Section::Files,
        Section::Stash,
        Section::Branches,
    ]
    .into_iter()
    .find(|&section| has(section))
    .unwrap_or(Section::Files)
}

pub fn enter_section(state: &mut State, wanted: &[Section], edge: Edge) -> bool {
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = &mut state.work;

    for &section in wanted {
        match section {
            Section::Files => {
                let shown = visible(&patch.tree, collapsed);

                if shown.is_empty() {
                    continue;
                }

                pick(nav, &patch.tree, shown[edge.of(shown.len())]);
            }
            Section::Stash => {
                if state.stashes.list.is_empty() {
                    continue;
                }

                state.stashes.at = edge.of(state.stashes.list.len());
            }
            Section::Branches => {
                let rows = state.history.rows();

                if rows.is_empty() {
                    continue;
                }

                state.history.entry = rows[edge.of(rows.len())];
            }
        }

        state.section = section;

        return true;
    }

    false
}

pub fn jump_section(state: &mut State, is_down: bool) {
    let starts = section_starts(&state.work.patch, &state.stashes, &state.history);
    let current = (shown_section(state), state.work.nav.entry);

    let Some((section, entry)) = next_start(&starts, current, is_down) else {
        return;
    };

    match section {
        Section::Files => pick(&mut state.work.nav, &state.work.patch.tree, entry),
        Section::Stash => state.stashes.at = entry,
        Section::Branches => state.history.entry = entry,
    }

    state.section = section;
}

fn section_starts(patch: &Patch, stashes: &Stashes, history: &History) -> Vec<(Section, usize)> {
    let (changes_at, staged_at) = (patch.changes_at, patch.staged_at);
    let files = [
        0..changes_at,
        changes_at..staged_at,
        staged_at..patch.tree.len(),
    ];

    let files = files.into_iter().filter(|part| !part.is_empty());
    let stash = (!stashes.list.is_empty()).then_some(0);
    let branch = history.rows().first().copied();

    files
        .map(|part| (Section::Files, part.start))
        .chain(stash.map(|entry| (Section::Stash, entry)))
        .chain(branch.map(|entry| (Section::Branches, entry)))
        .collect()
}

fn next_start(
    starts: &[(Section, usize)],
    (section, file_entry): (Section, usize),
    is_down: bool,
) -> Option<(Section, usize)> {
    let at = starts
        .iter()
        .rposition(|&(of, start)| of == section && (of != Section::Files || start <= file_entry))?;

    if is_down {
        starts.get(at + 1).copied()
    } else {
        starts[..at].last().copied()
    }
}

pub fn stash_key(state: &mut State, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return;
    }

    state.section = Section::Stash;

    let Stashes { list, at, .. } = &state.stashes;
    let (at, last) = (*at, list.len().saturating_sub(1));

    match key.code {
        KeyCode::Char('j') | KeyCode::Down if at < last => state.stashes.at += 1,
        KeyCode::Char('j') | KeyCode::Down => {
            enter_section(state, &[Section::Branches], Edge::First);
        }
        KeyCode::Char('k') | KeyCode::Up if at > 0 => state.stashes.at -= 1,
        KeyCode::Char('k') | KeyCode::Up => {
            enter_section(state, &[Section::Files], Edge::Last);
        }
        KeyCode::Char('g') | KeyCode::Home => {
            enter_section(state, &[Section::Files, Section::Stash], Edge::First);
        }
        KeyCode::Char('G') | KeyCode::End => {
            enter_section(state, &[Section::Branches, Section::Stash], Edge::Last);
        }
        KeyCode::Enter | KeyCode::Char('l') => open_picked(state),
        KeyCode::Char(' ') => take_picked(state, false),
        KeyCode::Char('a') => take_picked(state, true),
        KeyCode::Char('d') => delete_picked(state),
        KeyCode::Esc => state.find.clear(),
        _ => {}
    }
}

fn open_picked(state: &mut State) {
    let Some(picked) = state.stashes.picked() else {
        return;
    };

    match stash_screen(picked) {
        Ok(screen) => state.opened.stash = Some(screen),
        Err(err) => state.notice = Some(failure(&err)),
    }
}

fn take_picked(state: &mut State, keeps_it: bool) {
    let Some(picked) = state.stashes.picked() else {
        return;
    };

    if let Some(running) = &state.job {
        state.notice = Some(format!("busy: {}…", running.doing));
        return;
    }

    state.job = Some(stash::take_back(diff::root(), picked, keeps_it));
}

fn delete_picked(state: &mut State) {
    let Some(picked) = state.stashes.picked().cloned() else {
        return;
    };

    if state.stashes.doomed.as_ref() != Some(&picked.sha) {
        state.notice = Some("d again deletes this stash".to_owned());
        state.stashes.doomed = Some(picked.sha);
        return;
    }

    let sha = &picked.sha[..picked.sha.len().min(10)];
    let deleted = stash::delete(diff::root(), &picked);
    let notice = match &deleted {
        Ok(()) => format!("deleted · git stash store {sha} brings it back"),
        Err(err) => failure(err),
    };
    let reloaded = load_stashes(state);

    state.notice = Some(notice);
    note_failed(state, reloaded);
}

fn stash_screen(picked: &Stash) -> io::Result<Screen> {
    let lines = stash::stash_lines(diff::root(), picked)?;
    let mut screen = Screen::new(Patch::new(diff::with_sizes(lines)));

    screen.head = stash_head(picked, &screen.patch.files);

    Ok(screen)
}

fn stash_head(picked: &Stash, files: &[FileStat]) -> Vec<Line<'static>> {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    let muted = palette::muted();
    let sha = picked.sha.get(..7).unwrap_or(&picked.sha).to_owned();

    vec![
        Line::styled(format!(" {}", printable(&picked.name, 0)), bold),
        Line::from(vec![
            Span::raw(" "),
            Span::styled("stash ", muted),
            Span::styled(sha, Style::new().fg(Color::Yellow)),
            Span::styled(
                format!(" · {} · {}", picked.age, plural(files.len(), "file")),
                muted,
            ),
        ]),
    ]
}

pub fn draw_stashes(
    frame: &mut Frame,
    area: Rect,
    below: Below,
    has_above: bool,
    top: &mut usize,
) -> Vec<(Rect, Spot)> {
    let Stashes { list, at, .. } = below.stashes;
    let tints = palette::tints();

    let title = format!(" Stash {}", list.len());
    let rows = draw_band(frame, area, &title, tints.tab_bands[1], has_above);

    *top = settled_top(*top, Some(*at), list.len(), rows.height);

    let shown = list.iter().enumerate().skip(*top);
    let mut spots = vec![(area, Spot::Stashes)];

    for (y, (k, stash)) in (rows.y..rows.bottom()).zip(shown) {
        let rect = row_rect(rows, y);
        let is_picked = below.in_stashes && k == *at;

        frame.render_widget(stash_label(stash, is_picked, rect.width.into()), rect);

        if is_picked {
            tint(frame, rect, tints.select);
        }

        spots.push((rect, Spot::Stash(k)));
    }

    spots
}

fn stash_label(stash: &Stash, is_picked: bool, cols: usize) -> Line<'static> {
    let marker = if is_picked { "▌" } else { " " };
    let age = stash.short_age();
    let room = cols.saturating_sub(age.width() + 5);

    let name = cut_end(&printable(&stash.name, 0), room);
    let gap = room.saturating_sub(name.width()) + 1;

    Line::from(vec![
        Span::styled(marker, Style::new().fg(Color::Yellow)),
        Span::raw(format!("  {name}{}", " ".repeat(gap))),
        Span::styled(age, palette::muted()),
    ])
}

pub fn ask_stash(state: &mut State) {
    let stages = &state.work.patch.stages;

    if let Some(running) = &state.job {
        state.notice = Some(format!("busy: {}…", running.doing));
    } else if stages.is_empty() {
        state.notice = Some("nothing to stash".to_owned());
    } else if stages.contains(&Stage::Unmerged) {
        state.notice = Some("resolve conflicts first".to_owned());
    } else {
        let entry = picked_entry(&state.work, shown_section(state));

        state.stash_ask = Some(StashAsk::new(&state.work.patch, entry));
    }
}

fn picked_entry(work: &Screen, section: Section) -> Option<usize> {
    let Screen { patch, nav, .. } = work;
    let of_file = |entry: &Entry| entry.file == Some(nav.selected);

    match nav.focus {
        Focus::Diff => patch.tree.iter().position(of_file),
        Focus::List if section == Section::Files => Some(nav.entry),
        Focus::List => None,
    }
}

impl StashAsk {
    fn new(patch: &Patch, entry: Option<usize>) -> StashAsk {
        let is_new = |stage: &Stage| *stage == Stage::Untracked;
        let has_both = patch.stages.iter().any(is_new) && !patch.stages.iter().all(is_new);

        let mut choices = vec![Choice {
            key: 'a',
            what: What::Everything,
            label: "everything".to_owned(),
        }];

        if has_both {
            choices.push(Choice {
                key: 't',
                what: What::Tracked,
                label: "without new files".to_owned(),
            });
        }

        let paths = entry.map_or(Vec::new(), |entry| paths_under(patch, entry));

        if let Some(entry) = entry.filter(|_| !paths.is_empty()) {
            let Entry { name, file, .. } = &patch.tree[entry];
            let slash = if file.is_none() { "/" } else { "" };

            choices.push(Choice {
                key: 'f',
                what: What::Paths(paths),
                label: format!("only {}{slash}", printable(name, 0)),
            });
        }

        StashAsk {
            choices,
            picked: None,
            typed: String::new(),
        }
    }

    pub fn hints(&self) -> &'static [&'static str] {
        match self.picked {
            Some(_) => &["enter stash", "esc cancel"],
            None => &["esc cancel"],
        }
    }

    fn title(&self) -> String {
        self.picked.map_or_else(
            || "stash".to_owned(),
            |picked| format!("stash {}", self.choices[picked].label),
        )
    }

    fn question(&self, cols: usize) -> String {
        if self.picked.is_none() {
            let choices = self
                .choices
                .iter()
                .map(|choice| format!("{} {}", choice.key, choice.label));
            let choices: Vec<String> = choices.collect();

            return format!(" {} · esc ", choices.join(" · "));
        }

        let room = cols.saturating_sub(" name: ▏".width());
        let mut typed = self.typed.as_str();

        while typed.width() > room {
            let first = typed.graphemes(true).next().map_or(0, str::len);

            typed = &typed[first..];
        }

        format!(" name: {typed}▏")
    }
}

fn paths_under(patch: &Patch, entry: usize) -> Vec<String> {
    let mut paths: Vec<&str> = files_under(&patch.tree, entry)
        .into_iter()
        .map(|file| patch.files[file])
        .flat_map(|stat| {
            iter::once(file_path(&patch.lines, stat)).chain(renamed_from(&patch.lines, stat))
        })
        .chain(hidden_under(patch, entry))
        .collect();

    paths.sort_unstable();
    paths.dedup();

    paths.into_iter().map(str::to_owned).collect()
}

pub fn stash_ask_key(state: &mut State, code: KeyCode) {
    let Some(mut ask) = state.stash_ask.take() else {
        return;
    };

    match (code, ask.picked) {
        (KeyCode::Esc, _) => return,
        (KeyCode::Enter, Some(picked)) => {
            let what = ask.choices.swap_remove(picked).what;
            let name = ask.typed.trim().to_owned();

            state.job = Some(stash::push(diff::root(), what, name));
            return;
        }
        (KeyCode::Char(key), None) => {
            ask.picked = ask.choices.iter().position(|choice| choice.key == key);
        }
        (KeyCode::Char(symbol), Some(_)) => ask.typed.push(symbol),
        (KeyCode::Backspace, Some(_)) => _ = ask.typed.pop(),
        _ => {}
    }

    state.stash_ask = Some(ask);
}

pub fn draw_stash_ask(frame: &mut Frame, ask: Option<&StashAsk>) -> Rect {
    let Some(ask) = ask else {
        return Rect::default();
    };

    let area = frame.area();
    let room = area.width.saturating_sub(4);
    let question = ask.question(ASK_COLS.min(room).saturating_sub(2).into());
    let title = cut_end(&ask.title(), room.saturating_sub(4).into());

    let cols = match ask.picked {
        Some(_) => ASK_COLS,
        None => question.width() as u16 + 2,
    };
    let cols = cols.max(title.width() as u16 + 4).min(room);
    let popup = centered(area, cols, 3.min(area.height));
    let inner = draw_popup(frame, popup, &title);

    frame.render_widget(Line::raw(question), inner);

    popup
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(sections: Vec<(Stage, Vec<diff::Line>)>, entry: Option<usize>) -> StashAsk {
        StashAsk::new(&Patch::work(sections), entry)
    }

    fn changed(path: &str) -> Vec<diff::Line> {
        let line = diff::Line::Add {
            new: 1,
            line: "x".into(),
        };

        vec![diff::Line::File(path.into(), Change::Modified), line]
    }

    #[test]
    fn brackets_go_to_the_first_entry_of_the_section_beside() {
        let conflict = diff::conflict_lines("z.txt", "<<<<<<< a\no\n=======\nt\n>>>>>>> b");
        let sections = vec![
            (Stage::Unmerged, conflict),
            (Stage::Staged, changed("src/s.rs")),
            (Stage::Unstaged, changed("src/a.rs")),
        ];
        let branches = diff::parse_branches(" \0refs/heads/main\n \0refs/remotes/origin/main");
        let mut history = History::new(Log::new(LogPage::default()), &branches);
        let mut stashes = Stashes {
            list: vec![stash::tests::named("wip", "1 day ago")],
            ..Stashes::default()
        };

        history.local_only = true;

        let starts = section_starts(&Patch::work(sections), &stashes, &history);
        let [conflicts, changes, staged] = [0, 1, 3].map(|entry| (Section::Files, entry));
        let (stash, branch) = ((Section::Stash, 0), (Section::Branches, 0));

        assert_eq!(starts, [conflicts, changes, staged, stash, branch]);

        for (from, up, down) in [
            (conflicts, None, Some(changes)),
            (changes, Some(conflicts), Some(staged)),
            ((Section::Files, 2), Some(conflicts), Some(staged)),
            ((Section::Files, 4), Some(changes), Some(stash)),
            ((Section::Stash, 4), Some(staged), Some(branch)),
            ((Section::Branches, 4), Some(stash), None),
        ] {
            assert_eq!(next_start(&starts, from, false), up, "{from:?}");
            assert_eq!(next_start(&starts, from, true), down, "{from:?}");
        }

        stashes.list.clear();

        let starts = section_starts(&Patch::work(Vec::new()), &stashes, &history);

        assert_eq!(starts, [branch]);
        assert_eq!(next_start(&starts, branch, true), None);
        assert_eq!(next_start(&[], (Section::Files, 0), true), None);
    }

    #[test]
    fn only_choices_that_differ_are_asked() {
        let keys = |ask: &StashAsk| -> String { ask.choices.iter().map(|it| it.key).collect() };
        let changes = || (Stage::Unstaged, changed("src/a.rs"));
        let new = || (Stage::Untracked, changed("src/new.rs"));

        assert_eq!(keys(&asked(vec![changes()], None)), "a");
        assert_eq!(keys(&asked(vec![new()], Some(1))), "af");
        assert_eq!(keys(&asked(vec![changes(), new()], None)), "at");

        let ask = asked(vec![changes(), new()], Some(0));
        let wanted = What::Paths(vec!["src/a.rs".to_owned(), "src/new.rs".to_owned()]);

        assert_eq!(keys(&ask), "atf");
        assert_eq!(ask.choices[2].what, wanted);
        assert_eq!(
            ask.question(80),
            " a everything · t without new files · f only src/ · esc "
        );
    }

    #[test]
    fn a_renamed_file_is_stashed_with_its_old_name() {
        let mut lines = changed("b.rs");

        lines.insert(1, diff::Line::Rename("a.rs".into()));

        let patch = Patch::work(vec![(Stage::Staged, lines)]);

        assert_eq!(paths_under(&patch, 0), ["a.rs", "b.rs"]);
    }

    #[test]
    fn a_long_name_shows_its_end_while_typing() {
        let mut ask = asked(vec![(Stage::Unstaged, changed("a.rs"))], None);

        ask.picked = Some(0);
        ask.typed = "0123456789漢字".to_owned();

        assert_eq!(ask.question(40), " name: 0123456789漢字▏");
        assert_eq!(ask.question(15), " name: 789漢字▏");
        assert_eq!(ask.question(3), " name: ▏");
        assert_eq!(ask.title(), "stash everything");
    }

    #[test]
    fn a_long_name_leaves_room_for_the_age() {
        let dir = stash::tests::repo();
        let root = dir.path();

        std::fs::write(root.join("a.txt"), "1\n").expect("write");
        stash::tests::run(
            root,
            &[
                "stash",
                "push",
                "-q",
                "-m",
                "a rather long name for a stash",
            ],
        );

        let list = stash::stashes(root).expect("stashes");

        for cols in [12, 24, 60] {
            let label = stash_label(&list[0], false, cols).to_string();

            assert!(label.width() < cols, "{label} in {cols}");
            assert!(label.ends_with('s'), "{label}");
        }
    }
}
