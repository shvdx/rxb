use super::*;

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DiffSide {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LineSpan {
    pub(super) path: String,
    pub(super) start: (DiffSide, u32),
    pub(super) end: (DiffSide, u32),
}

pub(super) fn permalink(base: &str, screen: &Screen) -> Option<String> {
    let Screen { patch, nav, .. } = screen;
    let stat = *patch.files.get(nav.selected)?;
    let path = file_path(&patch.lines, stat);

    if nav.focus == Focus::List {
        return Some(format!("{base}#diff-{}", path_hash(path)));
    }

    let span = picked_span(patch, *nav)?;
    let (start, end) = (side_line(span.start), side_line(span.end));
    let anchor = if span.start == span.end {
        start
    } else {
        format!("{start}-{end}")
    };

    Some(format!("{base}#diff-{}{anchor}", path_hash(&span.path)))
}

pub(super) fn picked_span(patch: &Patch, nav: Nav) -> Option<LineSpan> {
    let stat = *patch.files.get(nav.selected)?;
    let end = patch
        .files
        .get(nav.selected + 1)
        .map_or(patch.lines.len(), |next| next.line);
    let in_file = stat.line..end;
    let picked = selection(nav).unwrap_or(nav.cursor..=nav.cursor);

    let refs: Vec<(DiffSide, u32)> = picked
        .flat_map(|at| shown_lines(patch, nav, at))
        .filter(|at| in_file.contains(at))
        .filter_map(|at| line_ref(&patch.lines[at]))
        .collect();

    Some(LineSpan {
        path: file_path(&patch.lines, stat).to_owned(),
        start: *refs.first()?,
        end: *refs.last()?,
    })
}

fn shown_lines(patch: &Patch, nav: Nav, at: usize) -> Vec<usize> {
    if !nav.is_split {
        return vec![at];
    }

    match patch.rows[at] {
        Row::Wide(line) => vec![line],
        Row::Pair(old, new) => old.into_iter().chain(new).collect(),
    }
}

fn line_ref(line: &diff::Line) -> Option<(DiffSide, u32)> {
    match line {
        diff::Line::Same { new, .. } | diff::Line::Add { new, .. } => Some((DiffSide::Right, *new)),
        diff::Line::Del { old, .. } => Some((DiffSide::Left, *old)),
        _ => None,
    }
}

fn side_line((side, line): (DiffSide, u32)) -> String {
    let side = match side {
        DiffSide::Left => 'L',
        DiffSide::Right => 'R',
    };

    format!("{side}{line}")
}

fn path_hash(path: &str) -> String {
    let digest = Sha256::digest(path.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();

    assert_eq!(hex.len(), 64);

    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/src/x.rs b/src/x.rs\n--- a/src/x.rs\n+++ b/src/x.rs\n\
        @@ -1,3 +1,3 @@\n keep\n-old\n+new\n same\n";

    fn screen() -> Screen {
        Screen::new(Patch::new(diff::parse(PATCH)))
    }

    #[test]
    fn the_path_hash_matches_github_diff_anchors() {
        assert_eq!(
            path_hash("src/x.rs"),
            "0139bf704cdc55460a0c48da4582d91db987f818bdad8463c52d6c0ca787c869"
        );
    }

    #[test]
    fn lines_selections_and_files_link_to_their_anchors() {
        let base = "https://github.com/o/r/pull/12/files";
        let hash = "0139bf704cdc55460a0c48da4582d91db987f818bdad8463c52d6c0ca787c869";
        let mut screen = screen();
        let lines: Vec<String> = screen
            .patch
            .lines
            .iter()
            .map(|line| format!("{line:?}"))
            .collect();
        let at = |prefix: &str| {
            lines
                .iter()
                .position(|line| line.starts_with(prefix))
                .expect(prefix)
        };
        let (same, del, add) = (at("Same"), at("Del"), at("Add"));

        screen.nav.focus = Focus::Diff;
        screen.nav.cursor = del;

        assert_eq!(
            permalink(base, &screen),
            Some(format!("{base}#diff-{hash}L2"))
        );

        screen.nav.anchor = Some(same);
        screen.nav.cursor = add;

        assert_eq!(
            permalink(base, &screen),
            Some(format!("{base}#diff-{hash}R1-R2"))
        );

        screen.nav.focus = Focus::List;

        assert_eq!(
            permalink(base, &screen),
            Some(format!("{base}#diff-{hash}"))
        );
    }

    #[test]
    fn a_hunk_header_alone_has_no_line_to_link() {
        let mut screen = screen();
        let hunk = screen
            .patch
            .lines
            .iter()
            .position(|line| matches!(line, diff::Line::Hunk(_)))
            .expect("hunk");

        screen.nav.focus = Focus::Diff;
        screen.nav.cursor = hunk;

        assert_eq!(picked_span(&screen.patch, screen.nav), None);
    }
}
