use super::*;

use text::{Drag, Released, Spot};

const LEAD_COLS: u16 = 1;

#[derive(Default)]
pub struct HeadDrag {
    drag: Drag<Spot<usize>>,
    texts: Vec<Option<HeadText>>,
    pub is_held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadText {
    pub text: String,
    joint: &'static str,
}

pub struct HeadTexts {
    pub drawn: Vec<Option<usize>>,
    pub texts: Vec<Option<HeadText>>,
}

pub struct Head {
    rows: Vec<(usize, Rect)>,
    texts: Vec<Option<HeadText>>,
}

impl HeadText {
    pub fn line(text: &str) -> HeadText {
        HeadText {
            text: text.to_owned(),
            joint: "\n",
        }
    }

    pub fn of(line: &Line) -> HeadText {
        let text = line.to_string();
        let text = text.strip_prefix(' ').unwrap_or(&text);

        HeadText::line(text.trim_end())
    }

    pub fn wrapped(line: &str, cols: usize) -> Vec<HeadText> {
        let line = printable(line, 0);
        let mut rest = line.as_ref();

        word_wrap(&line, cols)
            .into_iter()
            .enumerate()
            .map(|(nth, text)| {
                let is_word_end = rest.starts_with(' ');
                let joint = match (nth, is_word_end) {
                    (0, _) => "\n",
                    (_, true) => " ",
                    (_, false) => "",
                };
                let words = text.trim_start();
                let end = rest.find(words).map_or(0, |at| at + words.len());

                rest = &rest[end..];

                HeadText { text, joint }
            })
            .collect()
    }
}

impl HeadTexts {
    pub fn of(lines: &[Line]) -> HeadTexts {
        HeadTexts {
            drawn: (0..lines.len()).map(Some).collect(),
            texts: lines.iter().map(HeadText::of).map(Some).collect(),
        }
    }
}

impl Head {
    fn new(area: Rect, head: HeadTexts) -> Head {
        let HeadTexts { drawn, texts } = head;
        let rows = head_rows(area, drawn.len())
            .into_iter()
            .filter_map(|(line, rect)| Some((drawn[line?]?, rect)))
            .collect();

        Head { rows, texts }
    }

    fn text(&self, line: usize) -> &str {
        self.texts[line].as_ref().map_or("", |line| &line.text)
    }
}

pub fn shown_head(state: &State, layout: &Layout) -> Option<Head> {
    let width = layout.list_cols + layout.view_width;

    let (head, height) = match state.tab {
        Tab::Prs => state.pulls.head_texts(width, layout.head_rows)?,
        Tab::Issues => state.issues.opened.as_ref()?.head_texts(width)?,
        Tab::Commits if !layout.in_log => (HeadTexts::of(&current(state).head), layout.head_rows),
        _ => return None,
    };

    let height = height.min(layout.head_rows + layout.height);
    let area = Rect::new(1, 1, width as u16, height as u16);

    Some(Head::new(area, head))
}

impl HeadDrag {
    pub fn press(&mut self, head: Head, pointer: Position) -> bool {
        let under = head.rows.iter().find(|(_, rect)| rect.contains(pointer));
        let has_text = under.is_some_and(|&(line, _)| head.texts[line].is_some());

        if !has_text {
            return false;
        }

        let spot = spot_at(&head, pointer);

        self.texts = head.texts;
        self.is_held = true;
        self.drag.press(pointer, spot);

        true
    }

    pub fn drag_to(&mut self, head: &Head, pointer: Position) {
        if self.drag.move_to(pointer)
            && let Some(spot) = spot_at(head, pointer)
        {
            self.drag.select_to(spot);
        }
    }

    pub fn release(&mut self) -> io::Result<Option<String>> {
        self.is_held = false;

        match self.drag.release() {
            Released::Selected => copy_text(&self.selected_text()),
            Released::Nothing | Released::Click(_) => Ok(None),
        }
    }

    pub fn is_idle(&self) -> bool {
        !self.is_held && self.drag.selection.is_none()
    }

    pub fn clear(&mut self) -> bool {
        let had_selection = self.drag.selection.is_some();

        *self = HeadDrag::default();

        had_selection
    }

    pub fn mark(&mut self, frame: &mut Frame, head: Option<Head>) {
        let Some(head) = head.filter(|head| head.texts == self.texts) else {
            self.clear();
            return;
        };

        let Some(selection) = &self.drag.selection else {
            return;
        };

        for &(line, rect) in &head.rows {
            let Some(cols) = selection.cols(line, head.text(line)) else {
                continue;
            };

            let marked = Rect {
                x: rect.x + LEAD_COLS + cols.start as u16,
                width: cols.len() as u16,
                ..rect
            };

            tint(frame, marked.intersection(rect), palette::tints().select);
        }
    }

    fn selected_text(&self) -> String {
        let Some(selection) = &self.drag.selection else {
            return String::new();
        };

        let mut out = String::new();

        for (line, text) in self.texts.iter().enumerate() {
            let Some(HeadText { text, joint }) = text else {
                continue;
            };

            let Some(bytes) = selection.bytes(line, text) else {
                continue;
            };

            let picked = &text[bytes];
            let is_joined = *joint == " " && !out.is_empty();

            out.push_str(joint);
            out.push_str(if is_joined {
                picked.trim_start()
            } else {
                picked
            });
        }

        out.trim_matches('\n').to_owned()
    }
}

fn spot_at(head: &Head, pointer: Position) -> Option<Spot<usize>> {
    let &(first, top) = head.rows.first()?;
    if pointer.y < top.y {
        return Some(Spot::at(first, head.text(first), None));
    }

    let above = head.rows.iter().rev().find(|(_, rect)| rect.y <= pointer.y);
    let &(line, rect) = above?;

    let col = if pointer.y < rect.bottom() {
        let col = pointer.x.checked_sub(rect.x + LEAD_COLS);

        col.map(usize::from)
    } else {
        Some(usize::MAX)
    };

    Some(Spot::at(line, head.text(line), col))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(1, 1, 30, 7);

    fn head(lines: &[Option<&str>]) -> Head {
        let head = HeadTexts {
            drawn: (0..lines.len()).map(Some).collect(),
            texts: lines.iter().map(|line| line.map(HeadText::line)).collect(),
        };

        Head::new(AREA, head)
    }

    fn dragged(lines: &[Option<&str>], from: (u16, u16), to: (u16, u16)) -> Option<String> {
        let mut drag = HeadDrag::default();

        if !drag.press(head(lines), from.into()) {
            return None;
        }

        drag.drag_to(&head(lines), to.into());

        Some(drag.selected_text())
    }

    #[test]
    fn a_drag_picks_letters_and_leaves_out_the_first_column() {
        let lines = ["fix: 漢字", "", "Why it is.", "", "abc1234 · al"].map(Some);
        let picked = |from, to| dragged(&lines, from, to).expect("text");

        assert_eq!(picked((2, 5), (8, 5)), "abc1234");
        assert_eq!(picked((8, 5), (2, 5)), "abc1234");
        assert_eq!(picked((7, 1), (4, 3)), "漢字\n\nWhy");
        assert_eq!(picked((2, 1), (2, 1)), "");
        assert_eq!(picked((6, 3), (1, 0)), "fix: 漢字\n\nWhy i");
        assert_eq!(picked((12, 5), (9, 20)), "al");
        assert_eq!(dragged(&lines, (2, 6), (9, 6)), None);
    }

    #[test]
    fn hidden_lines_are_copied_with_the_ones_around_them() {
        let lines = ["1", "2", "3", "4", "5", "6", "7", "8"].map(Some);
        let shown: Vec<usize> = head(&lines).rows.iter().map(|(line, _)| *line).collect();

        assert_eq!(shown, [0, 1, 5, 6, 7]);
        assert_eq!(dragged(&lines, (2, 2), (2, 4)).unwrap(), "2\n3\n4\n5\n6");
        assert_eq!(dragged(&lines, (2, 1), (2, 3)).unwrap(), "1\n2");
        assert_eq!(dragged(&lines, (2, 3), (2, 4)), None);
    }

    #[test]
    fn a_wrapped_line_is_copied_as_one() {
        let copied = |line: &str, cols: usize| -> String {
            let texts = HeadText::wrapped(line, cols);
            let last = texts.len() - 1;
            let end = Spot::at(last, &texts[last].text, Some(usize::MAX));

            let mut drag = HeadDrag {
                texts: texts.into_iter().map(Some).collect(),
                ..HeadDrag::default()
            };
            drag.drag
                .press(Position::ORIGIN, Some(Spot::at(0, "x", None)));
            drag.drag.select_to(end);

            drag.selected_text()
        };

        for line in [
            "one two three four",
            "  - a point that wraps a lot",
            "a_very_long_word_without_any_space and more",
            "two  spaces  stay  as  they  are",
            "漢字漢字漢字漢字 and",
        ] {
            for cols in [9, 12, 80] {
                assert_eq!(copied(line, cols), line, "{cols}");
            }
        }
    }

    #[test]
    fn rows_to_click_on_are_no_text() {
        let lines = [Some("#1 title"), None, Some("message")];

        assert_eq!(dragged(&lines, (2, 2), (9, 2)), None);
        assert_eq!(dragged(&lines, (2, 1), (9, 2)).unwrap(), "#1 title");
        assert_eq!(dragged(&lines, (5, 1), (3, 3)).unwrap(), "title\nme");
    }

    #[test]
    fn what_is_marked_is_what_is_copied_until_the_text_changes() {
        let lines = ["fix: one", "", "two three"].map(Some);
        let mut terminal = Terminal::new(TestBackend::new(40, 9)).unwrap();
        let mut drag = HeadDrag::default();

        assert!(drag.press(head(&lines), (7, 1).into()));
        drag.drag_to(&head(&lines), (4, 3).into());

        let mut marked = |drag: &mut HeadDrag, shown: Head| -> usize {
            let drawn = terminal.draw(|frame| drag.mark(frame, Some(shown)));
            let buffer = drawn.unwrap().buffer.clone();
            let select = palette::tints().select;

            buffer
                .content
                .iter()
                .filter(|cell| cell.bg == select)
                .count()
        };

        assert_eq!(drag.selected_text(), "one\n\ntwo");
        assert_eq!(marked(&mut drag, head(&lines)), 6);
        assert!(!drag.is_idle());

        assert_eq!(marked(&mut drag, head(&[Some("other")])), 0);
        assert!(drag.is_idle());
    }
}
