use super::*;

use crate::stash::{self, Stash};

const NAME_COLS_MAX: usize = 26;

#[derive(Default)]
pub struct Stashes {
    pub list: Vec<Stash>,
    pub at: usize,
    pub doomed: Option<String>,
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
) -> Vec<(Rect, Spot)> {
    let Stashes { list, at, .. } = below.stashes;
    let tints = palette::tints();

    let rows = draw_band(frame, area, " Stash", tints.tab_bands[1], has_above);
    let first = at.saturating_sub((rows.height as usize).saturating_sub(1));
    let mut spots = vec![(area, Spot::Stashes)];

    for (y, (k, stash)) in (rows.y..rows.bottom()).zip(list.iter().enumerate().skip(first)) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
