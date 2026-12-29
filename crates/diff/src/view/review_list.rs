use super::*;

use crate::comments::{self, Comment};

const NONE_YET: &str = "no comments yet: c on a line of a diff adds one";

pub struct ReviewList {
    nav: OverviewNav,
    codes: Vec<Code>,
}

struct Code {
    lines: Vec<diff::Line>,
    marks: Vec<Vec<Range<usize>>>,
    colors: Vec<Vec<(Range<usize>, Color)>>,
}

impl Code {
    fn new(comment: &Comment) -> Code {
        let head = [
            diff::Line::File(comment.path.as_str().into(), Change::Modified),
            diff::Line::Hunk("".into()),
        ];
        let lines: Vec<diff::Line> = head.into_iter().chain(comment.lines.clone()).collect();

        Code {
            marks: diff::emphasis::marks(&lines),
            colors: diff::syntax::colors(&lines),
            lines,
        }
    }

    fn rows(&self, cols: usize) -> impl Iterator<Item = Line<'_>> {
        (0..self.lines.len())
            .filter(|&at| line_ref(&self.lines[at]).is_some())
            .flat_map(move |at| row(&self.lines[at], &self.marks[at], &self.colors[at], "", cols))
    }
}

pub fn load_comments(state: &mut State) {
    match comments::load() {
        Ok(comments) => set_comments(state, comments),
        Err(err) => state.notice = Some(format!("comments not read: {err}")),
    }
}

fn set_comments(state: &mut State, comments: Vec<Comment>) {
    place_comments(&mut state.work.patch, &comments);

    if let Some(review) = state.review.as_mut() {
        review.codes = comments.iter().map(Code::new).collect();
    }

    state.comments = comments;
}

pub fn place_comments(patch: &mut Patch, comments: &[Comment]) {
    patch.notes.iter_mut().for_each(Vec::clear);

    for comment in comments {
        if let Some(at) = place_of(patch, comment) {
            patch.notes[at].push(note_of(comment));
        }
    }

    assert_eq!(patch.notes.len(), patch.lines.len());
}

fn note_of(comment: &Comment) -> LineNote {
    LineNote {
        head: "comment".to_owned(),
        body: comment.body.clone(),
        kind: NoteKind::Pending,
    }
}

fn place_of(patch: &Patch, comment: &Comment) -> Option<usize> {
    let Patch {
        lines, rows, files, ..
    } = patch;

    (0..files.len())
        .filter(|&file| file_path(lines, files[file]) == comment.path)
        .find_map(|file| {
            let mut shown = file_range(lines.len(), rows, files, file, false);
            let places: Option<Vec<usize>> = comment
                .lines
                .iter()
                .map(|wanted| shown.find(|&at| is_same_line(&lines[at], wanted)))
                .collect();

            places?.last().copied()
        })
}

fn is_same_line(shown: &diff::Line, wanted: &diff::Line) -> bool {
    let text = |line: &diff::Line| match line {
        diff::Line::Same { line, .. }
        | diff::Line::Add { line, .. }
        | diff::Line::Del { line, .. } => Some(line.clone()),
        _ => None,
    };

    line_ref(shown) == line_ref(wanted) && text(shown) == text(wanted)
}

pub fn comment_on_lines(terminal: &mut DefaultTerminal, state: &mut State) -> io::Result<()> {
    let Screen { patch, nav, .. } = &state.work;

    let Some(span) = picked_span(patch, *nav) else {
        state.notice = Some("pick a code line to comment on".to_owned());
        return Ok(());
    };

    let mut comment = Comment {
        path: span.path,
        lines: picked_code(patch, *nav),
        body: String::new(),
    };

    let Some(body) = write_comment(terminal, state, &comment, "no comment added")? else {
        return Ok(());
    };

    if body.is_empty() {
        state.notice = Some("comment discarded".to_owned());
        return Ok(());
    }

    comment.body = body.clone();

    let label = comment.label();
    let saved = comments::change(|list| list.push(comment));

    if land_saved(state, saved, &body)? {
        state.notice = Some(format!("commented on {label}"));
        state.work.clear_dragged();
        state.work.nav.anchor = None;
    }

    Ok(())
}

fn write_comment(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    comment: &Comment,
    undone: &str,
) -> io::Result<Option<String>> {
    let template = comment_template(&comment.label(), &comment.lines);
    let text = format!("{}{template}", comment.body);

    match write_text(terminal, &mut state.events, &text, undone)? {
        Written::Text(body) => Ok(Some(body)),
        Written::Stopped(why) => {
            tell(state, why)?;
            Ok(None)
        }
    }
}

fn land_saved(state: &mut State, saved: io::Result<Vec<Comment>>, body: &str) -> io::Result<bool> {
    match saved {
        Ok(comments) => {
            set_comments(state, comments);
            Ok(true)
        }
        Err(err) => {
            tell(state, not_sent("comment not saved", &err, body))?;
            Ok(false)
        }
    }
}

pub fn open_review(state: &mut State) {
    if state.comments.is_empty() {
        state.notice = Some(NONE_YET.to_owned());
        return;
    }

    state.review = Some(ReviewList {
        nav: OverviewNav::default(),
        codes: state.comments.iter().map(Code::new).collect(),
    });
}

pub fn draw_review(frame: &mut Frame, area: Rect, state: &mut State) {
    let ReviewList { nav, codes } = state.review.as_mut().expect("the review is open");
    let cols = (area.width as usize).saturating_sub(1);
    let (lines, items) = review_page(codes, &state.comments, &state.work.patch, cols);

    draw_items(frame, area, &lines, &items, nav, false);
}

fn review_page<'a>(
    codes: &'a [Code],
    comments: &[Comment],
    patch: &Patch,
    cols: usize,
) -> (Vec<Line<'a>>, Vec<PageItem>) {
    assert_eq!(codes.len(), comments.len());

    let title = Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD);

    let mut lines = Vec::new();
    let mut items = Vec::new();

    for (index, (comment, code)) in comments.iter().zip(codes).enumerate() {
        let start = lines.len();
        let mut head = vec![Span::styled(comment.label(), title)];

        if place_of(patch, comment).is_none() {
            head.push(Span::styled(" · changed since", palette::muted()));
        }

        lines.push(Line::from(head));
        lines.extend(code.rows(cols));
        lines.extend(note_rows(&[note_of(comment)], cols));

        items.push((start..lines.len(), OverviewItem::Draft(index)));
        lines.push(Line::raw(""));
    }

    (lines, items)
}

pub fn review_status(state: &State, notice: Option<&str>) -> Line<'static> {
    let review = state.review.as_ref().expect("the review is open");
    let count = state.comments.len();
    let note = notice.map_or(String::new(), |notice| format!(" · {notice}"));

    Line::from(format!(
        " comment {}/{count}{note} ",
        review.nav.at(count) + 1
    ))
}

pub fn review_key(
    terminal: &mut DefaultTerminal,
    state: &mut State,
    key: KeyEvent,
) -> io::Result<()> {
    if key.modifiers.contains(KeyModifiers::CONTROL) || walk_review(state, key.code) {
        return Ok(());
    }

    let review = state.review.as_ref().expect("the review is open");
    let at = review.nav.at(state.comments.len());

    match key.code {
        KeyCode::Char('x') => remove_comment(state, at)?,
        KeyCode::Char('a') => amend_comment(terminal, state, at)?,
        KeyCode::Char('y') => {
            let text = comments::copied(&state.comments);
            let count = plural(state.comments.len(), "comment");

            state.notice = Some(copy(&text, &count)?);
        }
        KeyCode::Esc => state.review = None,
        _ => {}
    }

    Ok(())
}

fn walk_review(state: &mut State, code: KeyCode) -> bool {
    let (nav, items) = review_items(state);

    nav.walk(&items, code)
}

fn review_items(state: &mut State) -> (&mut OverviewNav, Vec<PageItem>) {
    let ReviewList { nav, codes } = state.review.as_mut().expect("the review is open");
    let (_, items) = review_page(codes, &state.comments, &state.work.patch, nav.cols);

    (nav, items)
}

fn remove_comment(state: &mut State, at: usize) -> io::Result<()> {
    let gone = state.comments[at].clone();
    let saved = comments::change(|list| list.retain(|comment| *comment != gone));

    if !land_saved(state, saved, "")? {
        return Ok(());
    }

    state.notice = Some(format!("removed the comment on {}", gone.label()));

    if state.comments.is_empty() {
        state.review = None;
    }

    Ok(())
}

fn amend_comment(terminal: &mut DefaultTerminal, state: &mut State, at: usize) -> io::Result<()> {
    let old = state.comments[at].clone();

    let Some(body) = write_comment(terminal, state, &old, "the comment is unchanged")? else {
        return Ok(());
    };

    if body.is_empty() {
        state.notice = Some("the comment is unchanged, the new text was empty".to_owned());
        return Ok(());
    }

    let new = Comment {
        body: body.clone(),
        ..old.clone()
    };
    let saved = comments::change(|list| match list.iter_mut().find(|kept| **kept == old) {
        Some(kept) => *kept = new,
        None => list.push(new),
    });

    if land_saved(state, saved, &body)? {
        state.notice = Some(format!("amended the comment on {}", old.label()));
    }

    Ok(())
}

pub fn review_mouse(state: &mut State, event: MouseEvent) -> bool {
    let Some(row) = (event.row as usize).checked_sub(1) else {
        return false;
    };

    match event.kind {
        MouseEventKind::ScrollDown => _ = walk_review(state, KeyCode::Char('j')),
        MouseEventKind::ScrollUp => _ = walk_review(state, KeyCode::Char('k')),
        MouseEventKind::Down(MouseButton::Left) => {
            let (nav, items) = review_items(state);

            if row < nav.rows {
                nav.pick_line(&items, nav.top() + row);
            }
        }
        _ => {}
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n\
        @@ -1,3 +1,3 @@\n a\n-b\n+c\n d\n";

    fn picked(patch: &Patch, from: &str, to: &str) -> Comment {
        let at = |text: &str| {
            let wanted = |line: &diff::Line| comments::marked(line).as_deref() == Some(text);

            patch.lines.iter().position(wanted).expect(text)
        };
        let mut nav = Screen::new(Patch::new(diff::parse(PATCH))).nav;

        nav.cursor = at(to);
        nav.anchor = Some(at(from));

        Comment {
            path: "f".to_owned(),
            lines: picked_code(patch, nav),
            body: "why".to_owned(),
        }
    }

    #[test]
    fn a_comment_sits_under_its_last_line() {
        let mut patch = Patch::new(diff::parse(PATCH));
        let comment = picked(&patch, " a", "+c");

        assert_eq!(comment.lines.len(), 3);
        assert_eq!(comment.label(), "f:1-2");

        place_comments(&mut patch, &[comment]);

        let noted: Vec<_> = patch
            .lines
            .iter()
            .zip(&patch.notes)
            .filter(|(_, notes)| !notes.is_empty())
            .map(|(line, _)| comments::marked(line).expect("code"))
            .collect();

        assert_eq!(noted, ["+c"]);
    }

    #[test]
    fn a_comment_is_not_moved_to_a_line_that_changed() {
        let comment = picked(&Patch::new(diff::parse(PATCH)), "-b", "+c");

        for (changed, is_kept) in [
            (PATCH.to_owned(), true),
            (PATCH.replace("+c", "+C"), false),
            (PATCH.replace("-b", "-B"), false),
            (PATCH.replace("-1,3 +1,3", "-1,3 +2,3"), false),
            (PATCH.replace("/f", "/g"), false),
        ] {
            let patch = Patch::new(diff::parse(&changed));

            assert_eq!(place_of(&patch, &comment).is_some(), is_kept, "{changed}");
        }
    }
}
