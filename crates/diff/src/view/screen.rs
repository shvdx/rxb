use super::*;

#[derive(Debug, Clone, Copy)]
pub struct Nav {
    pub focus: Focus,
    pub entry: usize,
    pub selected: usize,
    pub list_tops: [usize; 5],
    pub top: usize,

    pub cursor: usize,
    pub anchor: Option<usize>,

    pub is_split: bool,
    pub show_tree: bool,
    center: bool,
    keep_top: bool,
}

pub struct Patch {
    pub lines: Vec<diff::Line>,
    pub marks: Vec<Vec<Range<usize>>>,
    pub colors: Vec<Vec<(Range<usize>, Color)>>,
    pub rows: Vec<Row>,
    pub notes: Vec<Vec<LineNote>>,

    pub stages: Vec<Stage>,
    pub changes_at: usize,
    pub staged_at: usize,

    pub files: Vec<FileStat>,
    pub tree: Vec<Entry>,

    pub new_files_max: usize,
    pub hidden: Vec<String>,
}

pub struct LineNote {
    pub head: String,
    pub body: String,
    pub kind: NoteKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteKind {
    Posted,
    Pending,
    Resolved,
}

impl Patch {
    pub fn of_work(work: Work, new_files_max: usize) -> Patch {
        let mut patch = Patch::work(work.sections);

        patch.new_files_max = new_files_max;
        patch.hidden = work.hidden;

        if !patch.hidden.is_empty() {
            let more = Entry {
                depth: 0,
                name: String::new(),
                file: None,
            };

            patch.tree.insert(patch.staged_at, more);
            patch.staged_at += 1;
        }

        patch
    }

    pub fn is_more(&self, entry: usize) -> bool {
        !self.hidden.is_empty() && entry + 1 == self.staged_at
    }

    pub fn work(sections: Vec<(Stage, Vec<diff::Line>)>) -> Patch {
        let mut lines = Vec::new();
        let mut stages = Vec::new();

        for (stage, part) in sections {
            let count = part
                .iter()
                .filter(|line| matches!(line, diff::Line::File(..)))
                .count();

            stages.extend(iter::repeat_n(stage, count));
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

    pub fn new(lines: Vec<diff::Line>) -> Patch {
        let marks = diff::emphasis::marks(&lines);
        let rows = split_rows(&lines);
        let colors = diff::syntax::colors(&lines);
        let notes = iter::repeat_with(Vec::new).take(lines.len()).collect();

        let files = file_stats(&lines);
        let tree = diff::tree::entries(files.iter().map(|&stat| file_path(&lines, stat)));

        Patch {
            lines,
            marks,
            colors,
            rows,
            notes,

            stages: Vec::new(),
            changes_at: 0,
            staged_at: tree.len(),

            files,
            tree,

            new_files_max: diff::NEW_FILES_PAGE,
            hidden: Vec::new(),
        }
    }
}

pub struct Screen {
    pub patch: Patch,
    pub nav: Nav,
    pub collapsed: Vec<bool>,
    pub head: Vec<Line<'static>>,
    pub text_drag: TextDrag,
}

impl Screen {
    pub fn new(patch: Patch) -> Screen {
        let entry = patch
            .tree
            .iter()
            .position(|entry| entry.file.is_some())
            .unwrap_or(0);
        let nav = Nav {
            focus: Focus::List,
            entry,
            selected: patch.tree.get(entry).and_then(|at| at.file).unwrap_or(0),
            list_tops: [0; 5],
            top: 0,

            cursor: 0,
            anchor: None,

            is_split: false,
            show_tree: true,
            center: false,
            keep_top: false,
        };
        let collapsed = vec![false; patch.tree.len()];

        Screen {
            patch,
            nav,
            collapsed,
            head: Vec::new(),
            text_drag: TextDrag::default(),
        }
    }

    pub fn clear_dragged(&mut self) {
        if self.text_drag.has_selection() {
            self.nav.anchor = None;
        }

        self.text_drag = TextDrag::default();
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FileStat {
    pub line: usize,
    pub change: Change,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, Copy)]
pub enum Row {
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

    pub fn focus_line(self) -> usize {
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

pub fn split_rows(lines: &[diff::Line]) -> Vec<Row> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;

    while i < lines.len() {
        match lines[i] {
            diff::Line::Same { .. } => {
                out.push(Row::Pair(Some(i), Some(i)));
                i += 1;
            }
            diff::Line::Del { .. } | diff::Line::Add { .. } => {
                let dels = i;

                while i < lines.len() && matches!(lines[i], diff::Line::Del { .. }) {
                    i += 1;
                }

                let adds = i;

                while i < lines.len() && matches!(lines[i], diff::Line::Add { .. }) {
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

fn file_stats(lines: &[diff::Line]) -> Vec<FileStat> {
    let mut out: Vec<FileStat> = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        match (line, out.last_mut()) {
            (diff::Line::File(_, change), _) => out.push(FileStat {
                line: i,
                change: *change,
                added: 0,
                removed: 0,
            }),
            (diff::Line::Add { .. }, Some(file)) => file.added += 1,
            (diff::Line::Del { .. }, Some(file)) => file.removed += 1,
            _ => {}
        }
    }

    out
}

pub fn file_path(lines: &[diff::Line], stat: FileStat) -> &str {
    let diff::Line::File(path, _) = &lines[stat.line] else {
        unreachable!("stat points at a file line");
    };

    path
}

pub fn renamed_from(lines: &[diff::Line], stat: FileStat) -> Option<&str> {
    match lines.get(stat.line + 1) {
        Some(diff::Line::Rename(from)) => Some(from),
        _ => None,
    }
}

pub fn code(line: &diff::Line) -> Option<&str> {
    match line {
        diff::Line::Same { line, .. }
        | diff::Line::Add { line, .. }
        | diff::Line::Del { line, .. } => Some(line),
        _ => None,
    }
}

pub fn is_change(line: &diff::Line) -> bool {
    matches!(line, diff::Line::Add { .. } | diff::Line::Del { .. })
}

pub fn visible(tree: &[Entry], collapsed: &[bool]) -> Vec<usize> {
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

pub fn pick(nav: &mut Nav, tree: &[Entry], entry: usize) {
    nav.entry = entry;

    if let Some(file) = tree[entry].file {
        open(nav, file);
    }
}

pub fn open(nav: &mut Nav, file: usize) {
    nav.selected = file;
    nav.top = 0;
    nav.cursor = 0;
    nav.anchor = None;
}

pub fn jump(
    lines: &[diff::Line],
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

fn is_change_row(lines: &[diff::Line], split_rows: Option<&[Row]>, at: usize) -> bool {
    match split_rows {
        Some(rows) => match rows[at] {
            Row::Pair(old, new) => old.or(new).is_some_and(|i| is_change(&lines[i])),
            Row::Wide(_) => false,
        },
        None => is_change(&lines[at]),
    }
}

pub fn land(nav: &mut Nav, at: usize) {
    if at == nav.cursor {
        return;
    }

    nav.cursor = at;
    nav.center = true;
}

pub fn toggle_split(nav: &mut Nav, rows: &[Row]) {
    if nav.is_split {
        nav.top = rows[nav.top].first();
        nav.cursor = rows[nav.cursor].focus_line();
    } else {
        nav.top = rows
            .iter()
            .position(|row| row.first() >= nav.top)
            .unwrap_or(0);
        nav.cursor = rows
            .iter()
            .position(|row| row.contains(nav.cursor))
            .unwrap_or(0);
    }

    nav.is_split = !nav.is_split;
    nav.anchor = None;
}

pub fn file_range(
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
    let end = files.get(file + 1).map_or(line_count, |next| next.line);

    if is_split {
        rows.partition_point(|row| row.first() < start)
            ..rows.partition_point(|row| row.first() < end)
    } else {
        start..end
    }
}

pub fn settle(
    nav: &mut Nav,
    range: Range<usize>,
    height: usize,
    row_height: impl Fn(usize) -> usize,
) {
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
        .clamp(range.start, last_top(range.clone(), height, &row_height));

    if nav.keep_top {
        nav.keep_top = false;
        nav.cursor = nav
            .cursor
            .clamp(nav.top, last_shown(nav.top, range.end, height, &row_height));
        return;
    }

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

fn last_shown(top: usize, end: usize, height: usize, row_height: impl Fn(usize) -> usize) -> usize {
    let mut used = 0;
    let mut last = top;

    for at in top..end {
        used += row_height(at);

        if used > height {
            break;
        }

        last = at;
    }

    last
}

pub fn scroll_view(nav: &mut Nav, down: bool) {
    nav.top = if down {
        nav.top + WHEEL_ROWS
    } else {
        nav.top.saturating_sub(WHEEL_ROWS)
    };
    nav.keep_top = true;
}

pub fn split_widths(width: usize) -> (usize, usize) {
    let half = width / 2;

    (half, width.saturating_sub(half + 1))
}

pub fn pair_height(
    lines: &[diff::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    row: Row,
    width: usize,
) -> usize {
    let (left_cols, right_cols) = split_widths(width);

    match row {
        Row::Wide(_) => 1,
        Row::Pair(old, new) => {
            let left = old.map_or(0, |i| {
                side(&lines[i], &marks[i], &colors[i], true, "", left_cols).len()
            });
            let right = new.map_or(0, |i| {
                side(&lines[i], &marks[i], &colors[i], false, "", right_cols).len()
            });

            left.max(right)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_moves_the_view_and_pulls_the_cursor_along() {
        let mut nav = Screen::new(Patch::new(Vec::new())).nav;
        let one_row = |_: usize| 1;

        nav.cursor = 5;
        scroll_view(&mut nav, true);
        settle(&mut nav, 0..100, 10, one_row);
        assert_eq!((nav.top, nav.cursor), (3, 5));

        nav.cursor = 3;
        scroll_view(&mut nav, true);
        settle(&mut nav, 0..100, 10, one_row);
        assert_eq!((nav.top, nav.cursor), (6, 6));

        nav.cursor = 15;
        scroll_view(&mut nav, false);
        settle(&mut nav, 0..100, 10, one_row);
        assert_eq!((nav.top, nav.cursor), (3, 12));

        for _ in 0..40 {
            scroll_view(&mut nav, true);
            settle(&mut nav, 0..100, 10, one_row);
        }

        assert_eq!(nav.top, 90);
    }

    #[test]
    fn collapsed_folder_hides_only_its_own_rows() {
        let tree = diff::tree::entries(["x/y/a/b/c/d/test.txt", "x/y/a/dump.txt", "z.txt"]);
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
            diff::Line::File(t("x.rs"), Change::Modified),
            diff::Line::Hunk(t("@@ -1,4 +1,4 @@")),
            diff::Line::Same {
                old: 1,
                new: 1,
                line: t("a"),
            },
            diff::Line::Del {
                old: 2,
                line: t("b"),
            },
            diff::Line::Add {
                new: 2,
                line: t("B"),
            },
            diff::Line::Same {
                old: 3,
                new: 3,
                line: t("c"),
            },
            diff::Line::Add {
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
}
