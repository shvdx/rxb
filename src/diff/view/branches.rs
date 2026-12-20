use super::*;

pub(super) fn branch_entries(branches: &[Branch]) -> Vec<Entry> {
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

pub(super) fn branch_width(tree: &[Entry], width: usize) -> usize {
    let widest = tree
        .iter()
        .map(|entry| branch_label(entry, false, false, false).width())
        .max()
        .unwrap_or(0);

    pane_width(widest, width)
}

pub(super) fn branch_width_of(history: &History) -> usize {
    history
        .rows()
        .into_iter()
        .map(|k| branch_label(&history.tree[k], false, false, false).width())
        .max()
        .unwrap_or(0)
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

    let mut style = Style::new();

    if is_shown {
        style = style.fg(Color::Magenta);
    }

    if is_head {
        style = style.add_modifier(Modifier::BOLD);
    }

    spans.push(Span::raw("  "));
    spans.extend(lit(&entry.name, style));

    Line::from(spans)
}

pub(super) fn draw_branches(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    branches: &[Branch],
) -> Vec<(Rect, Spot)> {
    if area.width == 0 {
        return Vec::new();
    }

    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(palette::tints().rule));
    let inner = block.inner(area);
    let shown = history.rows();
    let cursor = (history.focus == Pane::Branches).then_some(palette::tints().branch_select);

    frame.render_widget(block, area);

    draw_branch_rows(
        frame,
        inner,
        history,
        branches,
        &shown,
        cursor,
        history.branch,
    )
}

pub(super) fn draw_branch_rows(
    frame: &mut Frame,
    area: Rect,
    history: &History,
    branches: &[Branch],
    shown: &[usize],
    cursor: Option<Color>,
    marked: Option<usize>,
) -> Vec<(Rect, Spot)> {
    let at = shown.iter().position(|&k| k == history.entry).unwrap_or(0);
    let first = at.saturating_sub((area.height as usize).saturating_sub(1));
    let mut rows = Vec::new();

    for (y, &k) in (area.y..area.bottom()).zip(shown.iter().skip(first)) {
        let rect = row_rect(area, y);
        let entry = &history.tree[k];
        let is_marked = match cursor {
            Some(_) => k == history.entry,
            None => entry.file.is_some() && entry.file == marked,
        };
        let is_head = entry.file.is_some_and(|branch| branches[branch].is_head);
        let label = branch_label(entry, is_marked, is_head, history.collapsed[k]);

        frame.render_widget(label, rect);

        if k == history.entry
            && let Some(color) = cursor
        {
            tint(frame, rect, color);
        }

        rows.push((rect, Spot::Branch(k)));
    }

    rows
}

pub(super) fn jump_to_branches(state: &mut State) {
    let history = &mut state.history;
    let rows = history.rows();
    let head = rows.iter().copied().find(|&k| {
        history.tree[k]
            .file
            .is_some_and(|branch| state.branches[branch].is_head)
    });

    if let Some(entry) = head.or(rows.first().copied()) {
        history.entry = entry;
        state.on_branches = true;
        state.work.nav.show_tree = true;
        state.work.nav.focus = Focus::List;
    }
}

pub(super) fn branches_key(state: &mut State, code: KeyCode) {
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
        (KeyCode::Char(' ') | KeyCode::Enter, Some(branch)) => {
            state.notice = start_switch(&mut state.job, history, &state.branches, branch);
        }
        (KeyCode::Char('l'), Some(_)) => {}
        (code, _) => {
            if let Err(err) = branch_key(history, code, &state.branches) {
                state.notice = Some(failure(&err));
            }
        }
    }
}

pub(super) fn branch_key(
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
            let query = diff::find::query();
            let hit = |k: usize| name_hit(&history.tree[shown[k]], &query);

            if let Some(k) = step(shown.len(), at, code == KeyCode::Char('n'), hit) {
                history.entry = shown[k];
            }
        }
        KeyCode::Esc => diff::find::set(""),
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

pub(super) fn start_switch(
    job: &mut Option<Job>,
    history: &mut History,
    branches: &[Branch],
    branch: usize,
) -> Option<String> {
    if branches[branch].is_head {
        return Some(format!("already on {}", branches[branch].name));
    }

    if let Some(running) = job {
        return Some(format!("busy: {}…", running.doing));
    }

    *job = Some(diff::switch(&branches[branch], branches));
    history.branch = None;
    history.at = 0;
    history.top = 0;

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_branches_are_flat_and_remotes_fold_by_remote() {
        let branches = diff::parse_branches(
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
}
