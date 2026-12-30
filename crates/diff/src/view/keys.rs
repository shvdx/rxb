use super::*;

pub fn on_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    layout: &Layout,
    key: KeyEvent,
) -> io::Result<Flow> {
    state.notice = None;

    if key.code != KeyCode::Char('d') {
        state.stashes.doomed = None;
    }

    let was_dragged = keep_dragged(state, key.code);

    if popup_key(terminal, state, layout, key.code)? {
        return Ok(Flow::Done);
    }

    if state.tab == Tab::Prs && state.pulls.is_asking() {
        prs_key(terminal, state, key, layout.height)?;
        return Ok(Flow::Done);
    }

    if was_dragged && key.code == KeyCode::Esc {
        return Ok(Flow::Done);
    }

    match global_key(terminal, state, key)? {
        Flow::Pass => {}
        flow => return Ok(flow),
    }

    if in_review(state) {
        review_key(terminal, state, key)?;
    } else if layout.in_log {
        log_key(state, key.code);
    } else if state.tab == Tab::Issues {
        issues_key(terminal, state, key.code, layout.height)?;
    } else if state.tab != Tab::Prs || !prs_key(terminal, state, key, layout.height)? {
        screen_key(terminal, state, layout, key)?;
    }

    Ok(Flow::Done)
}

fn popup_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    layout: &Layout,
    code: KeyCode,
) -> io::Result<bool> {
    if state.prompt.is_some() {
        prompt_key(state, layout, code)?;
        return Ok(true);
    }

    if state.stash_ask.is_some() {
        stash_ask_key(state, code);
        return Ok(true);
    }

    if state.command.is_some() {
        command_key(terminal, state, code)?;
        return Ok(true);
    }

    if state.output.is_some() {
        output_key(state, code)?;
        return Ok(true);
    }

    if let Some(top) = state.help {
        state.help = match code {
            KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => None,
            KeyCode::Char('j') | KeyCode::Down => Some(top.saturating_add(1)),
            KeyCode::Char('k') | KeyCode::Up => Some(top.saturating_sub(1)),
            KeyCode::Char('g') | KeyCode::Home => Some(0),
            KeyCode::Char('G') | KeyCode::End => Some(usize::MAX),
            _ => Some(top),
        };

        return Ok(true);
    }

    Ok(false)
}

fn keep_dragged(state: &mut State, code: KeyCode) -> bool {
    let had_text = clear_texts(state) | state.head_drag.clear();
    let screen = screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    );
    let had_selection = screen.text_drag.has_selection();

    if had_selection && matches!(code, KeyCode::Char(' ' | 'c' | 'y' | 'Y')) {
        screen.text_drag.pick_rows(&mut screen.nav);
    } else {
        screen.clear_dragged();
    }

    had_selection || had_text
}

fn clear_texts(state: &mut State) -> bool {
    open_texts(state).fold(false, |had_text, (page, _)| {
        page.clear_selection() || had_text
    })
}

fn global_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    key: KeyEvent,
) -> io::Result<Flow> {
    let after_g = mem::take(&mut state.pending_g);
    let after_quit = mem::take(&mut state.pending_quit);
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

    let in_diff_tab = on_work(state);
    let has_code = !state.work.patch.files.is_empty();
    let on_code = in_diff_tab && has_code && state.work.nav.focus == Focus::Diff;
    let in_list = in_diff_tab && state.work.nav.focus == Focus::List;

    match key.code {
        KeyCode::Char('q') if after_quit || !is_sending(state) => return Ok(Flow::Quit),
        KeyCode::Char('q') => {
            state.pending_quit = true;
            state.notice = Some("q again quits without waiting for it".to_owned());
        }
        KeyCode::Char('?') => state.help = Some(0),
        KeyCode::Char(':') => {
            state.command = Some(CommandLine {
                typed: String::new(),
                pick: None,
            });
        }
        KeyCode::Char('r') if !ctrl => state.reloading = true,
        KeyCode::Char(side @ (']' | '[')) if in_list => jump_section(state, side == ']'),
        KeyCode::Char('c') if !ctrl && on_code => comment_on_lines(terminal, state)?,
        KeyCode::Char('c') if !ctrl && in_diff_tab => commit_staged(terminal, state)?,
        KeyCode::Char('R') if in_diff_tab => open_review(state),
        KeyCode::Char('S') if in_diff_tab => ask_stash(state),
        KeyCode::Char(c @ ('f' | 'p' | 'P')) if !ctrl && in_diff_tab => start_sync(state, c)?,
        KeyCode::Char('g') if !after_g => state.pending_g = true,
        KeyCode::Tab if !state.prs_only => {
            state.tab = shift(state.tab, 1);
            mouse(true)?;
        }
        KeyCode::BackTab if !state.prs_only => {
            state.tab = shift(state.tab, TAGS.len() - 1);
            mouse(true)?;
        }
        _ => return Ok(Flow::Pass),
    }

    Ok(Flow::Done)
}

fn is_sending(state: &State) -> bool {
    let is_job = state.job.as_ref().is_some_and(|job| job.title.is_some());

    is_job || state.pulls.sending().is_some() || state.issues.sending().is_some()
}

fn commit_staged(terminal: &mut DefaultTerminal, state: &mut State) -> io::Result<()> {
    let stages = &state.work.patch.stages;

    if stages.contains(&Stage::Unmerged) {
        state.notice = Some("resolve conflicts first".to_owned());
    } else if stages.contains(&Stage::Staged) || diff::is_merging() {
        let line = "git commit";

        let ended = step_out(terminal, state, Some(line), || diff::shell(line))?;

        state.notice = Some(ending(&ended));
        mouse(true)?;

        let reloaded = reload_all(state);

        note_failed(state, reloaded);
    } else {
        state.notice = Some("nothing staged".to_owned());
    }

    Ok(())
}

fn start_sync(state: &mut State, key: char) -> io::Result<()> {
    if let Some(running) = &state.job {
        state.notice = Some(format!("busy: {}…", running.doing));
        return Ok(());
    }

    let started = match key {
        'f' => diff::fetch_all(),
        'p' => diff::pull(),
        _ => diff::push(),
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

    Ok(())
}

fn shift(tab: Tab, by: usize) -> Tab {
    let at = TAGS
        .iter()
        .position(|(t, _)| *t == tab)
        .expect("tab listed");

    TAGS[(at + by) % TAGS.len()].0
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

    let closes = code == KeyCode::Esc && nav.focus == Focus::List && state.find.is_empty();

    if closes && close_opened(state) {
        return Ok(());
    }

    if code == KeyCode::Char('\\') {
        toggle_tree(&mut screen_mut(tab, &mut state.opened, &mut state.pulls, &mut state.work).nav);
        return Ok(());
    }

    let has_files = !current(state).patch.files.is_empty();

    if code == KeyCode::Char('/') && (layout.in_branches || has_files) {
        find_in_screen(state, layout, nav);
        return Ok(());
    }

    if layout.in_stashes {
        stash_key(state, key);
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

    if on_work(state) && code == KeyCode::Char('e') {
        state.notice = Some(edit_file(terminal, state)?);
        return Ok(());
    }

    if on_work(state)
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

fn close_opened(state: &mut State) -> bool {
    match state.tab {
        Tab::Diff => state.opened.stash.take().is_some(),
        Tab::Commits => state.opened.commit.take().is_some(),
        Tab::Prs | Tab::Issues => false,
    }
}

fn find_in_screen(state: &mut State, layout: &Layout, nav: Nav) {
    let target = target_of(false, layout.in_branches, state.history.focus, nav.focus);

    if layout.in_stashes {
        state.section = Section::Files;
    }

    open_prompt(state, target, nav);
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
    let screen = screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    );

    state.notice = if screen.text_drag.has_selection() {
        copy_dragged(screen)?
    } else {
        copy_picked(&screen.patch.lines, &screen.patch.rows, screen.nav)?
    };

    screen.clear_dragged();
    screen.nav.anchor = None;

    Ok(())
}

fn edit_file(terminal: &mut DefaultTerminal, state: &mut State) -> io::Result<String> {
    let Screen { patch, nav, .. } = &state.work;
    let picked = match nav.focus {
        Focus::List => patch.tree[nav.entry].file,
        Focus::Diff => Some(nav.selected),
    };

    let Some(file) = picked else {
        return Ok("pick a file".to_owned());
    };

    let at = (nav.focus == Focus::Diff).then(|| line_at(&patch.rows, *nav));
    let jump = edit_line(patch, file, at);
    let path = file_path(&patch.lines, patch.files[file]).to_owned();

    let ended = step_out(terminal, state, None, || diff::edit(&path, jump))?;

    mouse(true)?;

    if let Err(err) = reload_all(state) {
        return Ok(failure(&err));
    }

    if ended.as_ref().is_ok_and(ExitStatus::success) {
        Ok(format!("edited {path}"))
    } else {
        Ok(ending(&ended))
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
    let body = &patch.lines[start..range.end];

    let is_conflict = patch.stages.get(file) == Some(&Stage::Unmerged);
    let changed = |line: &diff::Line| match line {
        diff::Line::Add { new, .. } => Some(*new),
        diff::Line::Del { old, .. } if is_conflict => Some(*old),
        _ => None,
    };

    if at.is_none()
        && let Some(line) = body.iter().find_map(changed)
    {
        return Some(line);
    }

    let any = |line: &diff::Line| match line {
        diff::Line::Same { new, .. } => Some(*new),
        _ => changed(line),
    };

    body.iter().find_map(any)
}

fn take_conflict_side(state: &mut State, side: char) -> String {
    let Screen { patch, nav, .. } = &state.work;
    let picked = match nav.focus {
        Focus::List => files_under(&patch.tree, nav.entry),
        Focus::Diff => vec![nav.selected],
    };
    let paths: Vec<&str> = picked
        .iter()
        .filter(|&&file| patch.stages.get(file) == Some(&Stage::Unmerged))
        .map(|&file| file_path(&patch.lines, patch.files[file]))
        .collect();

    if paths.is_empty() {
        return "no conflicts here".to_owned();
    }

    let name = if side == 'o' { "ours" } else { "theirs" };
    let count = paths.len();
    let taken = diff::take_side(&paths, side == 'o');

    match taken.and(reload_work(state, false)) {
        Ok(()) => format!("took {name}: {count} file(s)"),
        Err(err) => failure(&err),
    }
}

fn list_focus_key(state: &mut State, code: KeyCode) {
    if on_work(state) && leave_files(state, code) {
        return;
    }

    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    );

    if patch.is_more(nav.entry) && matches!(code, KeyCode::Enter | KeyCode::Char('l')) {
        load_new_files(state);
        return;
    }

    let picked = list_key(
        nav,
        code,
        &patch.tree,
        collapsed,
        &patch.rows,
        &mut state.find,
    );

    if let Some(picked) = picked
        && !patch.stages.is_empty()
    {
        let staged = toggle_stage(patch, &picked, hidden_under(patch, nav.entry));
        let reloaded = reload_work(state, false);

        note_failed(state, staged.and(reloaded));
    }
}

fn leave_files(state: &mut State, code: KeyCode) -> bool {
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = &state.work;
    let is_last = visible(&patch.tree, collapsed).last() == Some(&nav.entry);

    match code {
        KeyCode::Char('j') | KeyCode::Down if is_last => {
            enter_section(state, &[Section::Stash, Section::Branches], Edge::First)
        }
        KeyCode::Char('G') | KeyCode::End => {
            enter_section(state, &[Section::Branches, Section::Stash], Edge::Last)
        }
        _ => false,
    }
}

fn load_new_files(state: &mut State) {
    state.work.patch.new_files_max += diff::NEW_FILES_PAGE;

    let reloaded = reload_work(state, false);

    note_failed(state, reloaded);
}

fn list_key(
    nav: &mut Nav,
    code: KeyCode,
    tree: &[Entry],
    collapsed: &mut [bool],
    rows: &[Row],
    find: &mut String,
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
            let hit = |k: usize| name_hit(&tree[shown[k]], find);

            if let Some(k) = step(shown.len(), at, code == KeyCode::Char('n'), hit) {
                pick(nav, tree, shown[k]);
            }
        }
        KeyCode::Esc => find.clear(),
        KeyCode::Char('s') => toggle_split(nav, rows),
        _ => {}
    }

    None
}

fn toggle_stage(patch: &Patch, picked: &[usize], hidden: Vec<&str>) -> io::Result<()> {
    for &file in picked
        .iter()
        .filter(|&&file| patch.stages[file] == Stage::Unmerged)
    {
        let path = file_path(&patch.lines, patch.files[file]);
        let text =
            diff::conflict_text(path).map_err(|err| io::Error::other(format!("{path}: {err}")))?;

        if diff::has_markers(&text) {
            return Err(io::Error::other(format!(
                "{path} still has conflict markers"
            )));
        }
    }

    let (staged, rest): (Vec<usize>, Vec<usize>) = picked
        .iter()
        .partition(|&&file| patch.stages[file] == Stage::Staged);

    let paths = |set: &[usize]| -> Vec<&str> {
        set.iter()
            .map(|&file| file_path(&patch.lines, patch.files[file]))
            .collect()
    };

    diff::stage(&[paths(&rest), hidden].concat())?;

    if !staged.is_empty() {
        let mut paths = paths(&staged);

        paths.extend(
            staged
                .iter()
                .filter_map(|&file| renamed_from(&patch.lines, patch.files[file])),
        );
        diff::unstage(&paths)?;
    }

    Ok(())
}

fn diff_focus_key(state: &mut State, layout: &Layout, key: KeyEvent) {
    let Screen { patch, nav, .. } = screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    );
    let range = layout.range.clone();
    let picked = diff_key(
        nav,
        key,
        layout.height,
        range,
        &patch.lines,
        &patch.rows,
        &mut state.find,
    );

    if let Some(picked) = picked
        && !picked.is_empty()
        && !patch.stages.is_empty()
    {
        let staged = stage_lines(patch, nav.selected, &picked);
        let reloaded = reload_work(state, true);

        note_failed(state, staged.and(reloaded));
    }
}

fn diff_key(
    nav: &mut Nav,
    key: KeyEvent,
    height: usize,
    range: Range<usize>,
    lines: &[diff::Line],
    rows: &[Row],
    find: &mut String,
) -> Option<Vec<usize>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let split_rows = if nav.is_split { Some(rows) } else { None };

    match key.code {
        KeyCode::Char(' ') => return Some(picked_lines(*nav, lines, rows)),
        KeyCode::Esc if nav.anchor.is_some() => nav.anchor = None,
        KeyCode::Esc if !find.is_empty() => find.clear(),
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
            if let Some(at) = seek(lines, split_rows, range, nav.cursor + 1, true, find) {
                land(nav, at);
            }
        }
        KeyCode::Char('N') => {
            let from = if nav.cursor > range.start {
                nav.cursor - 1
            } else {
                range.end.saturating_sub(1)
            };

            if let Some(at) = seek(lines, split_rows, range, from, false, find) {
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

fn picked_lines(nav: Nav, lines: &[diff::Line], rows: &[Row]) -> Vec<usize> {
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
        Stage::Untracked => return diff::stage(&[path]),
        Stage::Staged => true,
        Stage::Unstaged => false,
    };

    let range = file_range(patch.lines.len(), &patch.rows, &patch.files, file, false);

    match diff::partial_patch(path, &patch.lines, range, picked, reverse) {
        Some(text) => diff::apply_cached(&text, reverse),
        None => Ok(()),
    }
}

pub fn on_mouse(state: &mut State, layout: &Layout, event: MouseEvent) -> io::Result<()> {
    if let Some(top) = state.help.as_mut() {
        *top = match event.kind {
            MouseEventKind::ScrollDown => top.saturating_add(WHEEL_ROWS),
            MouseEventKind::ScrollUp => top.saturating_sub(WHEEL_ROWS),
            _ => *top,
        };
        return Ok(());
    }

    if state.command.is_some() || state.stash_ask.is_some() {
        return Ok(());
    }

    if event.kind == MouseEventKind::Down(MouseButton::Left) {
        clear_dragged(state);
    }

    if drag_held(state, layout, event)? {
        return Ok(());
    }

    let is_done = match state.tab {
        Tab::Diff => in_review(state) && review_mouse(state, event),
        Tab::Commits => false,
        Tab::Prs => pulls_mouse(state, layout.height, event),
        Tab::Issues => issues_mouse(state, layout.height, event),
    };

    if is_done {
        return Ok(());
    }

    if event.kind == MouseEventKind::Down(MouseButton::Left)
        && let Some(head) = shown_head(state, layout)
        && state
            .head_drag
            .press(head, Position::new(event.column, event.row))
    {
        return Ok(());
    }

    let spot = spot_under(&state.spots, event.column, event.row);

    match (event.kind, spot) {
        (MouseEventKind::ScrollDown, _) => wheel(state, layout, spot, true),
        (MouseEventKind::ScrollUp, _) => wheel(state, layout, spot, false),
        (
            MouseEventKind::Down(MouseButton::Left),
            Some(
                spot @ (Spot::Tab(_)
                | Spot::File(_)
                | Spot::Stash(_)
                | Spot::Branch(_)
                | Spot::Commit(_)),
            ),
        ) => click(state, layout, spot),
        _ => drag(state, layout, event),
    }
}

fn clear_dragged(state: &mut State) {
    screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    )
    .clear_dragged();
    clear_texts(state);
    state.head_drag.clear();
}

fn drag_held(state: &mut State, layout: &Layout, event: MouseEvent) -> io::Result<bool> {
    let is_dragging = matches!(
        event.kind,
        MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
    );

    if !is_dragging {
        return Ok(false);
    }

    let is_held = |(page, _): (&mut OverviewPage, &mut OverviewNav)| page.is_held();

    if state.head_drag.is_held {
        drag_head(state, layout, event)?;
    } else if state.pulls.text().is_some_and(is_held) {
        drag_pull_text(state, event)?;
    } else if state.issues.text().is_some_and(is_held) {
        drag_issue_text(state, event)?;
    } else if current(state).text_drag.is_held {
        drag(state, layout, event)?;
    } else {
        return Ok(false);
    }

    Ok(true)
}

fn drag_head(state: &mut State, layout: &Layout, event: MouseEvent) -> io::Result<()> {
    if let Some(head) = shown_head(state, layout) {
        state
            .head_drag
            .drag_to(&head, Position::new(event.column, event.row));
    }

    if event.kind == MouseEventKind::Up(MouseButton::Left)
        && let Some(notice) = state.head_drag.release()?
    {
        state.notice = Some(notice);
    }

    Ok(())
}

fn spot_under(spots: &[(Rect, Spot)], column: u16, row: u16) -> Option<Spot> {
    let at = Position::new(column, row);

    spots
        .iter()
        .rev()
        .find(|(rect, _)| rect.contains(at))
        .map(|&(_, spot)| spot)
}

fn wheel(state: &mut State, layout: &Layout, spot: Option<Spot>, down: bool) -> io::Result<()> {
    let step = if down {
        KeyCode::Char('j')
    } else {
        KeyCode::Char('k')
    };

    match spot {
        Some(Spot::View) => scroll_view(
            &mut screen_mut(
                state.tab,
                &mut state.opened,
                &mut state.pulls,
                &mut state.work,
            )
            .nav,
            down,
        ),
        Some(Spot::Log | Spot::Commit(_)) => scroll_log(&mut state.history, layout.height, down),
        Some(Spot::Files | Spot::File(_)) => {
            let Screen {
                patch,
                nav,
                collapsed,
                ..
            } = screen_mut(
                state.tab,
                &mut state.opened,
                &mut state.pulls,
                &mut state.work,
            );

            if !visible(&patch.tree, collapsed).is_empty() {
                state.section = Section::Files;
                nav.focus = Focus::List;
                list_key(
                    nav,
                    step,
                    &patch.tree,
                    collapsed,
                    &patch.rows,
                    &mut state.find,
                );
            }
        }
        Some(Spot::Branches | Spot::Branch(_)) if layout.in_log => {
            state.history.focus = Pane::Branches;
            history_key(&mut state.history, step, &state.branches, &mut state.find)?;
        }
        Some(Spot::Branches | Spot::Branch(_)) if !state.history.rows().is_empty() => {
            state.work.nav.focus = Focus::List;
            branches_key(state, step);
        }
        Some(Spot::Stashes | Spot::Stash(_)) => {
            state.section = Section::Stash;
            state.work.nav.focus = Focus::List;
            stash_key(state, KeyEvent::from(step));
        }
        Some(Spot::Tab(_) | Spot::Branches | Spot::Branch(_)) | None => {}
    }

    Ok(())
}

fn click(state: &mut State, layout: &Layout, spot: Spot) -> io::Result<()> {
    match spot {
        Spot::Tab(tab) => state.tab = tab,
        Spot::File(k) => {
            let Screen {
                patch,
                nav,
                collapsed,
                ..
            } = screen_mut(
                state.tab,
                &mut state.opened,
                &mut state.pulls,
                &mut state.work,
            );

            let is_more = patch.is_more(k);

            if patch.tree[k].file.is_none() && !is_more {
                collapsed[k] = !collapsed[k];
            }

            state.section = Section::Files;
            nav.focus = Focus::List;
            pick(nav, &patch.tree, k);

            if is_more {
                load_new_files(state);
            }
        }
        Spot::Branch(k) if layout.in_log => {
            state.history.focus = Pane::Branches;
            pick_branch(&mut state.history, k);
            follow_branch(&mut state.history, &state.branches)?;
        }
        Spot::Branch(k) => {
            state.section = Section::Branches;
            state.work.nav.focus = Focus::List;
            pick_branch(&mut state.history, k);
        }
        Spot::Stash(k) => {
            state.section = Section::Stash;
            state.work.nav.focus = Focus::List;
            state.stashes.at = k;
        }
        Spot::Commit(k) => {
            state.history.focus = Pane::Commits;
            state.history.at = k;
        }
        Spot::View | Spot::Files | Spot::Stashes | Spot::Branches | Spot::Log => {}
    }

    Ok(())
}

fn pick_branch(history: &mut History, k: usize) {
    if history.tree[k].file.is_none() {
        history.collapsed[k] = !history.collapsed[k];
    }

    history.entry = k;
}

fn drag(state: &mut State, layout: &Layout, event: MouseEvent) -> io::Result<()> {
    let has_code = match state.tab {
        Tab::Diff => true,
        Tab::Commits => !layout.in_log,
        Tab::Prs => state.pulls.screen().is_some(),
        Tab::Issues => false,
    };

    if !has_code {
        return Ok(());
    }

    let screen = screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    );
    let pointer = Position::new(event.column, event.row);

    match event.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if press_code(screen, &state.drawn, pointer) {
                state.pulls.leave_commits();
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => drag_code(screen, &state.drawn, pointer),
        MouseEventKind::Up(MouseButton::Left) => {
            drag_code(screen, &state.drawn, pointer);

            if let Some(notice) = release_code(screen)? {
                state.notice = Some(notice);
            }
        }
        _ => {}
    }

    Ok(())
}

pub fn scroll_dragged(state: &mut State, layout: &Layout) -> bool {
    if open_texts(state).any(|(page, nav)| page.scroll(nav)) {
        return true;
    }

    let pane = drag_pane(&state.drawn, layout);
    let screen = screen_mut(
        state.tab,
        &mut state.opened,
        &mut state.pulls,
        &mut state.work,
    );

    scroll_code(screen, &state.drawn, pane)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_opens_on_the_first_change_or_the_cursor() {
        let conflict = diff::conflict_lines("z.txt", "a\n<<<<<<< x\no\n=======\nt\n>>>>>>> y\nb");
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
}
