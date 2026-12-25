use super::*;

use std::{io::Write, sync::mpsc::Receiver};

use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::review::{self, Draft, Side};

pub const COMMENT_HEAD: &str =
    "# Lines starting with # are dropped; an empty comment is discarded.";
const REVIEW_PICK: &str = " c comment · a approve · r request changes · esc cancel ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSpan {
    pub path: String,
    pub start: (Side, u32),
    pub end: (Side, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewAsk {
    Pick,
    ApproveBare,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Written {
    Text(String),
    Stopped(Synced),
}

pub struct Submitting {
    pub receiver: Receiver<io::Result<()>>,
    pub body: String,
    pub sent: Vec<Draft>,
}

pub fn permalink(base: &str, screen: &Screen) -> Option<String> {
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

pub fn picked_span(patch: &Patch, nav: Nav) -> Option<LineSpan> {
    let stat = *patch.files.get(nav.selected)?;
    let end = patch
        .files
        .get(nav.selected + 1)
        .map_or(patch.lines.len(), |next| next.line);
    let in_file = stat.line..end;
    let picked = selection(nav).unwrap_or(nav.cursor..=nav.cursor);

    let refs: Vec<(Side, u32)> = picked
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

pub fn shown_lines(patch: &Patch, nav: Nav, at: usize) -> Vec<usize> {
    if !nav.is_split {
        return vec![at];
    }

    match patch.rows[at] {
        Row::Wide(line) => vec![line],
        Row::Pair(old, new) => old.into_iter().chain(new).collect(),
    }
}

fn line_ref(line: &diff::Line) -> Option<(Side, u32)> {
    match line {
        diff::Line::Same { new, .. } | diff::Line::Add { new, .. } => Some((Side::Right, *new)),
        diff::Line::Del { old, .. } => Some((Side::Left, *old)),
        _ => None,
    }
}

fn side_line((side, line): (Side, u32)) -> String {
    let side = match side {
        Side::Left => 'L',
        Side::Right => 'R',
    };

    format!("{side}{line}")
}

fn path_hash(path: &str) -> String {
    let digest = Sha256::digest(path.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();

    assert_eq!(hex.len(), 64);

    hex
}

pub fn comment_template(span: &LineSpan, patch: &Patch, nav: Nav) -> String {
    let picked = selection(nav).unwrap_or(nav.cursor..=nav.cursor);
    let code: Vec<String> = picked
        .flat_map(|at| shown_lines(patch, nav, at))
        .filter_map(|at| match &patch.lines[at] {
            diff::Line::Same { line, .. } => Some(format!("#  {line}")),
            diff::Line::Add { line, .. } => Some(format!("# +{line}")),
            diff::Line::Del { line, .. } => Some(format!("# -{line}")),
            _ => None,
        })
        .collect();

    format!(
        "\n# Comment on {}\n{COMMENT_HEAD}\n#\n{}\n",
        span_label(span),
        code.join("\n")
    )
}

pub fn span_label(span: &LineSpan) -> String {
    let (start, end) = (side_line(span.start), side_line(span.end));

    if span.start == span.end {
        format!("{} {start}", span.path)
    } else {
        format!("{} {start}-{end}", span.path)
    }
}

pub fn write_text(terminal: &mut DefaultTerminal, template: &str) -> io::Result<Written> {
    let file = match template_file(template) {
        Ok(file) => file,
        Err(err) => {
            let text = format!("nothing sent, no file for the editor: {err}");

            return Ok(Written::Stopped(Synced::Notice(text)));
        }
    };

    let path = file.path().to_string_lossy();
    let ended = suspend(terminal, None, || diff::edit(&path, Some(1)))?;

    mouse(true)?;

    if !ended.as_ref().is_ok_and(ExitStatus::success) {
        let text = format!("nothing sent, the editor failed: {}", ending(&ended));

        return Ok(Written::Stopped(Synced::Notice(text)));
    }

    Ok(match fs::read(file.path()) {
        Ok(bytes) => written(bytes),
        Err(err) => {
            let text = format!("nothing sent, the text is unreadable: {err}");

            Written::Stopped(Synced::Notice(text))
        }
    })
}

fn template_file(template: &str) -> io::Result<NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix("rxb-comment-")
        .suffix(".md")
        .tempfile()?;

    file.write_all(template.as_bytes())?;
    file.flush()?;

    Ok(file)
}

fn written(bytes: Vec<u8>) -> Written {
    match String::from_utf8(bytes) {
        Ok(text) => Written::Text(comment_body(&text)),
        Err(err) => Written::Stopped(Synced::Failed {
            title: "nothing sent".to_owned(),
            text: format!("the text is not UTF-8\n\n{}", unsent_note(err.as_bytes())),
        }),
    }
}

pub fn unsent_note(text: &[u8]) -> String {
    match review::keep_unsent(text) {
        Ok(path) => format!("your text is in {}", path.display()),
        Err(err) => format!(
            "your text could not be saved ({err}):\n\n{}",
            String::from_utf8_lossy(text)
        ),
    }
}

pub fn review_question(ask: ReviewAsk, number: u32, drafts: usize) -> String {
    match (ask, drafts) {
        (ReviewAsk::Pick, _) => REVIEW_PICK.to_owned(),
        (ReviewAsk::ApproveBare, 0) => {
            format!(" approve #{number} without a comment? enter confirms · esc cancels ")
        }
        (ReviewAsk::ApproveBare, _) => format!(
            " approve #{number} with {} and no summary? enter confirms · esc cancels ",
            plural(drafts, "pending comment")
        ),
    }
}

pub fn comment_body(text: &str) -> String {
    let kept: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();

    kept.join("\n").trim().to_owned()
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
    fn a_comment_template_quotes_the_lines_and_its_body_drops_them() {
        let mut screen = screen();
        let at = |wanted: fn(&diff::Line) -> bool| {
            screen.patch.lines.iter().position(wanted).expect("line")
        };
        let same = at(|line| matches!(line, diff::Line::Same { .. }));
        let add = at(|line| matches!(line, diff::Line::Add { .. }));

        screen.nav.focus = Focus::Diff;
        screen.nav.anchor = Some(same);
        screen.nav.cursor = add;

        let span = picked_span(&screen.patch, screen.nav).expect("span");
        let template = comment_template(&span, &screen.patch, screen.nav);

        assert_eq!(span_label(&span), "src/x.rs R1-R2");
        assert!(template.contains("# Comment on src/x.rs R1-R2\n"));
        assert!(template.contains("#  keep\n# -old\n# +new\n"));
        assert_eq!(comment_body(&template), "");
        assert_eq!(
            comment_body(&format!("Use a slice.\n\nThen sort.{template}")),
            "Use a slice.\n\nThen sort."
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
