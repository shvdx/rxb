use super::*;

const PANE_COLS_MIN: usize = 24;
const PANE_COLS_MAX: usize = 40;
const _: () = assert!(PANE_COLS_MIN <= PANE_COLS_MAX);
const SECTIONS_USUAL: usize = 4;
const SECTION_BANDS: [u16; 5] = [1, 0, 1, 1, 1];

#[derive(Clone, Copy)]
pub struct Below<'a> {
    pub history: &'a History,
    pub branches: &'a [Branch],
    pub in_branches: bool,

    pub stashes: &'a Stashes,
    pub in_stashes: bool,
}

pub fn sections_tree(
    lines: &[diff::Line],
    files: &[FileStat],
    stages: &[Stage],
) -> (Vec<Entry>, usize, usize) {
    let part = |is_in: fn(Stage) -> bool| -> Vec<usize> {
        (0..files.len())
            .filter(|&file| is_in(stages[file]))
            .collect()
    };

    let mut tree = part_tree(lines, files, part(|stage| stage == Stage::Unmerged));
    let changes_at = tree.len();

    tree.extend(part_tree(
        lines,
        files,
        part(|stage| matches!(stage, Stage::Unstaged | Stage::Untracked)),
    ));

    let staged_at = tree.len();

    tree.extend(part_tree(
        lines,
        files,
        part(|stage| stage == Stage::Staged),
    ));

    (tree, changes_at, staged_at)
}

fn part_tree(lines: &[diff::Line], files: &[FileStat], mut picked: Vec<usize>) -> Vec<Entry> {
    picked.sort_by(|&a, &b| file_path(lines, files[a]).cmp(file_path(lines, files[b])));

    let paths = picked.iter().map(|&file| file_path(lines, files[file]));

    diff::tree::entries(paths)
        .into_iter()
        .map(|entry| Entry {
            file: entry.file.map(|k| picked[k]),
            ..entry
        })
        .collect()
}

pub fn files_under(tree: &[Entry], entry: usize) -> Vec<usize> {
    if let Some(file) = tree[entry].file {
        return vec![file];
    }

    let depth = tree[entry].depth;

    tree[entry + 1..]
        .iter()
        .take_while(|entry| entry.depth > depth)
        .filter_map(|entry| entry.file)
        .collect()
}

pub fn hidden_under(patch: &Patch, entry: usize) -> Vec<&str> {
    let is_change = (patch.changes_at..patch.staged_at).contains(&entry);

    if !is_change || patch.tree[entry].file.is_some() || patch.is_more(entry) {
        return Vec::new();
    }

    let folder = format!("{}/", folder_path(&patch.tree, entry));

    patch
        .hidden
        .iter()
        .map(String::as_str)
        .filter(|path| path.starts_with(&folder))
        .collect()
}

fn folder_path(tree: &[Entry], entry: usize) -> String {
    let mut depth = tree[entry].depth;
    let mut names = vec![tree[entry].name.as_str()];

    for above in tree[..entry].iter().rev() {
        if above.depth < depth {
            depth = above.depth;
            names.push(&above.name);
        }
    }

    names.reverse();

    names.join("/")
}

pub fn reload_work(state: &mut State, keep_file: bool) -> io::Result<()> {
    let State { work, comments, .. } = state;
    let new_files_max = work.patch.new_files_max;
    let mut patch = Patch::of_work(diff::work(new_files_max)?, new_files_max);

    place_comments(&mut patch, comments);

    let old = mem::replace(work, Screen::new(patch));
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
        && let Some(entry) = tree.iter().position(|entry| entry.file == Some(file))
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
        .find(|&file| new.stages[file] == stage && file_path(&new.lines, new.files[file]) == path)
}

pub fn list_width(patch: &Patch, branch_cols: usize, width: usize) -> usize {
    let widest = patch
        .tree
        .iter()
        .map(|entry| entry_label(entry, patch, false, false, "").width())
        .chain([more_label(patch).width()])
        .max()
        .unwrap_or(0)
        .max(branch_cols);

    pane_width(widest, width)
}

fn more_label(patch: &Patch) -> Line<'static> {
    let count = patch.hidden.len();
    let page = count.min(diff::NEW_FILES_PAGE);

    if count == 0 {
        return Line::default();
    }

    Line::styled(
        format!("   … {count} more · enter loads {page}"),
        palette::muted(),
    )
}

fn entry_label<'a>(
    entry: &'a Entry,
    patch: &Patch,
    is_current: bool,
    is_collapsed: bool,
    find: &str,
) -> Line<'a> {
    let marker = if is_current { "▌" } else { " " };
    let marker_color = match entry.file.and_then(|file| patch.stages.get(file)) {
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
        let bold = Style::new().add_modifier(Modifier::BOLD);

        spans.push(Span::styled(chevron, palette::muted()));
        spans.extend(lit(&entry.name, bold, find));
        spans.push(Span::styled("/", bold));

        return Line::from(spans);
    };

    let stat = patch.files[file];
    let mut name_style = Style::new();

    if is_current {
        name_style = name_style.add_modifier(Modifier::BOLD);
    }

    if patch.stages.get(file) == Some(&Stage::Untracked) {
        name_style = name_style.fg(palette::tints().muted);
    }

    if patch.stages.get(file) == Some(&Stage::Unmerged) {
        name_style = name_style.fg(Color::Red);
    }

    spans.push(letter(stat.change, patch.stages.get(file)));
    spans.extend(lit(&entry.name, name_style, find));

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

fn letter(change: Change, stage: Option<&Stage>) -> Span<'static> {
    let color = |color: Color| Style::new().fg(color);

    let (letter, style) = match (stage, change) {
        (Some(Stage::Unmerged), _) => ("U ", color(Color::Red).add_modifier(Modifier::BOLD)),
        (Some(Stage::Untracked), _) => ("? ", palette::muted()),
        (_, Change::Modified) => ("M ", color(Color::Yellow)),
        (_, Change::Added) => ("A ", color(Color::Green)),
        (_, Change::Deleted) => ("D ", color(Color::Red)),
        (_, Change::Renamed) => ("R ", color(Color::Blue)),
    };

    Span::styled(letter, style)
}

pub fn pane_width(widest: usize, width: usize) -> usize {
    if width < 80 {
        return 0;
    }

    (widest + 2)
        .clamp(PANE_COLS_MIN, PANE_COLS_MAX)
        .min(width / 3)
}

pub fn draw_files(
    frame: &mut Frame,
    area: Rect,
    screen: &Screen,
    below: Option<Below>,
    find: &str,
    spots: &mut Vec<(Rect, Spot)>,
) {
    if area.width == 0 {
        return;
    }

    let Screen { patch, nav, .. } = screen;

    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(palette::rule());
    let inner = block.inner(area);

    let shown = visible(&patch.tree, &screen.collapsed);
    let changes_at = shown.partition_point(|&k| k < patch.changes_at);
    let staged_at = shown.partition_point(|&k| k < patch.staged_at);

    let conflicts = &shown[..changes_at];
    let changes = &shown[changes_at..staged_at];
    let staged = &shown[staged_at..];

    let branch_rows = below.map_or(Vec::new(), |below| below.history.rows());
    let counts = [
        conflicts.len(),
        changes.len(),
        staged.len(),
        below.map_or(0, |below| below.stashes.list.len()),
        branch_rows.len(),
    ];
    let areas = section_areas(inner, counts);

    let tints = palette::tints();
    let has_cursor = nav.focus == Focus::List;
    let in_files = !below.is_some_and(|below| below.in_branches || below.in_stashes);

    frame.render_widget(block, area);

    let conflict_list = draw_band(frame, areas[0], " Conflicts", tints.conflict_band, false);
    let staged_list = draw_band(frame, areas[2], " Staged", tints.staged_band, staged_at > 0);

    for (list, part, color) in [
        (conflict_list, conflicts, tints.conflict_select),
        (areas[1], changes, tints.select),
        (staged_list, staged, tints.staged_select),
    ] {
        let cursor = (has_cursor && in_files).then_some(color);

        spots.extend(draw_entries(frame, list, screen, part, cursor, find));
    }

    if let Some(below) = below {
        let has_files = !shown.is_empty();

        spots.extend(draw_stashes(frame, areas[3], below, has_files));
        spots.extend(draw_branch_section(
            frame,
            areas[4],
            below,
            has_files || counts[3] > 0,
            find,
        ));
    }
}

fn draw_branch_section(
    frame: &mut Frame,
    area: Rect,
    below: Below,
    has_above: bool,
    find: &str,
) -> Vec<(Rect, Spot)> {
    let Below {
        history, branches, ..
    } = below;
    let cursor = below.in_branches.then_some(palette::tints().branch_select);
    let list = draw_band(
        frame,
        area,
        " Branches",
        palette::tints().branch_band,
        has_above,
    );
    let head = branches.iter().position(|branch| branch.is_head);
    let mut spots = vec![(area, Spot::Branches)];

    spots.extend(draw_branch_rows(
        frame, list, history, branches, cursor, head, find,
    ));

    spots
}

fn section_areas(inner: Rect, counts: [usize; 5]) -> [Rect; 5] {
    let mut needs = [0; 5];
    let mut above = 0;

    for ((need, rows), band) in needs.iter_mut().zip(counts).zip(SECTION_BANDS) {
        if rows > 0 {
            *need = rows as u16 + band + u16::from(above > 0);
        }

        above += rows;
    }

    let mut y = inner.y;
    let mut areas = section_heights(inner.height, needs).map(|height| {
        let area = Rect { y, height, ..inner };

        y += height;
        area
    });
    let changes_gap = u16::from(counts[0] > 0 && areas[1].height >= 2);

    areas[1].y += changes_gap;
    areas[1].height -= changes_gap;

    areas
}

fn section_heights<const N: usize>(height: u16, needs: [u16; N]) -> [u16; N] {
    if needs.iter().sum::<u16>() <= height {
        return needs;
    }

    let shown = needs.iter().filter(|&&need| need > 0).count();
    let parts = shown.max(SECTIONS_USUAL).min(N);
    let cap = (height / parts as u16).max(3);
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

pub fn draw_band(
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
    screen: &Screen,
    part: &[usize],
    cursor: Option<Color>,
    find: &str,
) -> Vec<(Rect, Spot)> {
    let Screen {
        patch,
        nav,
        collapsed,
        ..
    } = screen;
    let at = part.iter().position(|&k| k == nav.entry);
    let first = at.map_or(0, |at| {
        at.saturating_sub((area.height as usize).saturating_sub(1))
    });
    let mut rows = Vec::new();

    for (y, &k) in (area.y..area.bottom()).zip(part.iter().skip(first)) {
        let rect = row_rect(area, y);
        let entry = &patch.tree[k];
        let is_current = entry.file == Some(nav.selected);
        let label = if patch.is_more(k) {
            more_label(patch)
        } else {
            entry_label(entry, patch, is_current, collapsed[k], find)
        };

        frame.render_widget(label, rect);

        if k == nav.entry
            && let Some(color) = cursor
        {
            tint(frame, rect, color);
        }

        rows.push((rect, Spot::File(k)));
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stash::tests::named;

    fn file(path: &str) -> diff::Line {
        diff::Line::File(path.into(), Change::Modified)
    }

    fn add() -> diff::Line {
        diff::Line::Add {
            new: 1,
            line: "x".into(),
        }
    }

    #[test]
    fn hidden_new_files_get_a_row_and_belong_to_their_folder() {
        let sections = vec![
            (Stage::Staged, vec![file("src/new/s.rs"), add()]),
            (Stage::Unstaged, vec![file("src/a.rs"), add()]),
            (Stage::Untracked, vec![file("src/new/b.rs"), add()]),
        ];
        let hidden = ["src/new/c.rs", "src/new2/d.rs", "srcs/e.rs"].map(String::from);
        let patch = Patch::of_work(
            Work {
                sections,
                hidden: hidden.to_vec(),
            },
            1,
        );

        let names: Vec<&str> = patch.tree.iter().map(|e| e.name.as_str()).collect();

        assert_eq!(names, ["src", "a.rs", "new", "b.rs", "", "src/new", "s.rs"]);
        assert!((0..patch.tree.len()).all(|k| patch.is_more(k) == (k == 4)));
        assert_eq!(patch.staged_at, 5);
        assert_eq!(
            more_label(&patch).to_string(),
            "   … 3 more · enter loads 3"
        );

        assert_eq!(hidden_under(&patch, 0), ["src/new/c.rs", "src/new2/d.rs"]);
        assert_eq!(hidden_under(&patch, 2), ["src/new/c.rs"]);

        for entry in [1, 3, 4, 5, 6] {
            assert!(hidden_under(&patch, entry).is_empty(), "{entry}");
        }

        assert!(files_under(&patch.tree, 4).is_empty());
    }

    #[test]
    fn changes_on_top_staged_below_untracked_marked() {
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

        let label = |k: usize| entry_label(&patch.tree[k], &patch, false, false, "");
        let name_style = |k: usize| {
            label(k)
                .spans
                .iter()
                .find(|span| span.content == patch.tree[k].name)
                .map(|span| span.style)
                .expect("name span")
        };

        assert!(label(1).to_string().ends_with("src/"));
        assert_eq!(name_style(0).fg, Some(palette::tints().muted));
        assert_eq!(name_style(2).fg, None);
    }

    #[test]
    fn staged_rule_sits_right_below_the_changes() {
        let patch = Patch::work(vec![
            (Stage::Staged, vec![file("src/a.rs"), add()]),
            (Stage::Unstaged, vec![file("src/b.rs"), add()]),
            (Stage::Untracked, vec![file("notes.md"), add()]),
        ]);
        let screen = Screen::new(patch);

        let buffer = rendered(30, 12, |f| {
            draw_files(f, f.area(), &screen, None, "", &mut Vec::new())
        });
        let row = |y: u16| row_text(&buffer, y);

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

        let four = section_heights(24, [0, 30, 9, 0, 30]);

        assert_eq!(four, [0, 12, 6, 0, 6]);
        assert_eq!(four.iter().sum::<u16>(), 24);
    }

    #[test]
    fn conflicts_come_first_with_a_red_mark() {
        let conflict = diff::conflict_lines("z.txt", "<<<<<<< a\no\n=======\nt\n>>>>>>> b");
        let patch = Patch::work(vec![
            (Stage::Unmerged, conflict),
            (Stage::Staged, vec![file("s.rs"), add()]),
            (Stage::Unstaged, vec![file("a.rs"), add()]),
            (Stage::Untracked, Vec::new()),
        ]);
        let names: Vec<&str> = patch.tree.iter().map(|e| e.name.as_str()).collect();
        let label = entry_label(&patch.tree[0], &patch, false, false, "");

        assert_eq!(names, ["z.txt", "a.rs", "s.rs"]);
        assert_eq!((patch.changes_at, patch.staged_at), (1, 2));
        assert_eq!(label.spans[2].content, "U ");
    }

    #[test]
    fn stashes_and_branches_sit_below_staged() {
        let patch = Patch::work(vec![
            (Stage::Staged, vec![file("a.rs"), add()]),
            (Stage::Unstaged, vec![file("b.rs"), add()]),
            (Stage::Untracked, Vec::new()),
        ]);
        let screen = Screen::new(patch);

        let branches = diff::parse_branches("*\0refs/heads/main\n \0refs/heads/feat");
        let history = History::new(Log::new(LogPage::default()), &branches);
        let mut stashes = Stashes::default();
        let rows = |stashes: &Stashes| -> Vec<String> {
            let below = Below {
                history: &history,
                branches: &branches,
                in_branches: false,

                stashes,
                in_stashes: true,
            };
            let buffer = rendered(30, 12, |f| {
                draw_files(f, f.area(), &screen, Some(below), "", &mut Vec::new())
            });

            (0..12).map(|y| row_text(&buffer, y)).collect()
        };
        let row = rows(&stashes);

        assert!(row[0].contains("b.rs"));
        assert!(row[2].starts_with(" Staged "));
        assert!(row[3].contains("a.rs"));
        assert!(row[5].starts_with(" Branches "));
        assert!(row[6].contains("feat") || row[6].contains("main"));
        assert!(row[7].contains("feat") || row[7].contains("main"));

        stashes.list = vec![named("wip text", "2 hours ago")];

        let row = rows(&stashes);

        assert!(row[3].contains("a.rs"));
        assert!(row[5].starts_with(" Stash "));
        assert!(row[6].starts_with("▌  wip text "), "{}", row[6]);
        assert!(row[6].contains(" 2h"), "{}", row[6]);
        assert!(row[8].starts_with(" Branches "));
    }

    #[test]
    fn every_file_has_the_letter_of_its_change() {
        let shown = |stage, change| letter(change, stage).content.trim().to_owned();

        for (stage, change, wanted) in [
            (Some(&Stage::Unstaged), Change::Modified, "M"),
            (Some(&Stage::Staged), Change::Added, "A"),
            (Some(&Stage::Staged), Change::Renamed, "R"),
            (Some(&Stage::Untracked), Change::Added, "?"),
            (Some(&Stage::Unmerged), Change::Modified, "U"),
            (None, Change::Deleted, "D"),
        ] {
            assert_eq!(shown(stage, change), wanted);
        }
    }

    #[test]
    fn side_panes_stay_between_min_and_max() {
        assert_eq!(pane_width(5, 79), 0);
        assert_eq!(pane_width(5, 80), PANE_COLS_MIN);
        assert_eq!(pane_width(30, 120), 32);
        assert_eq!(pane_width(90, 200), PANE_COLS_MAX);
        assert_eq!(pane_width(90, 90), 30);
    }
}
