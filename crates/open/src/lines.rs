use std::{collections::HashMap, ops::Range};

use ratatui::text::Line;

use crate::{
    folds::Folds,
    img::{album::Album, picture::Room},
    markdown::{blocks_with_breaks, frame::framed_line},
    page::Content,
    rows::{Row, rows},
    select::{Selection, Spot, selected_cols, selected_text, spot_at},
    sheet::CELL_RATIO,
};

pub struct Markdown {
    rows: Vec<Row>,
}

impl Markdown {
    pub fn new(source: &str, cols: usize) -> Markdown {
        let rows = markdown_rows(source, cols);

        for row in &rows {
            assert!(row.pictures.is_empty());
            assert!(row.seen.is_none());
        }

        Markdown { rows }
    }

    pub fn lines(&self) -> Vec<Line<'static>> {
        self.rows.iter().map(framed_line).collect()
    }

    pub fn spot_at(&self, line: usize, col: Option<usize>) -> Spot {
        spot_at(&self.rows, line, col)
    }

    pub fn selected_cols(&self, selection: &Selection, line: usize) -> Option<Range<usize>> {
        selected_cols(&self.rows, selection, line)
    }

    pub fn selected_text(&self, selection: &Selection) -> String {
        selected_text(&self.rows, selection)
    }
}

pub fn markdown_lines(source: &str, cols: usize) -> Vec<Line<'static>> {
    Markdown::new(source, cols).lines()
}

fn markdown_rows(source: &str, cols: usize) -> Vec<Row> {
    assert!(cols > 0);

    let blocks = blocks_with_breaks(source);

    for block in &blocks {
        if let Content::Code(code) = &block.content {
            code.color();
        }
    }

    let room = Room {
        cols,
        wide_cols: cols,
        rows: 1,
        cell_ratio: CELL_RATIO,
        wraps_code: true,
    };

    let mut album = Album::new(false);
    let folds = Folds::new(&blocks).all_open();

    rows(
        &blocks,
        0..blocks.len(),
        room,
        &mut album,
        &HashMap::new(),
        &folds,
    )
}

#[cfg(test)]
mod tests {
    use ratatui::{buffer::Buffer, layout::Rect, style::Color};

    use super::*;

    const BORDERS: &str = "╭┬╮├┼┤╰┴╯─│ ";
    const COMMENT: &str = "one\ntwo **three** https://a.b/c\n\n- [x] d\n  e\n\n\
                           > ```rust\n> let a = \"0123456789012345678901234567890123456789\";\n\
                           > ```\n\n![shot](https://a.b/c.png)\n\n```mermaid\ngraph TD; A-->B\n\
                           ```\n\n| a | b |\n|---|---|\n| one two three four | five six |\n\n\
                           <details><summary>Log</summary>\n\nhidden\n\n</details>";

    fn shown(source: &str, cols: usize) -> Vec<String> {
        markdown_lines(source, cols)
            .iter()
            .map(Line::to_string)
            .collect()
    }

    #[test]
    fn line_breaks_are_kept() {
        assert_eq!(shown("a\nb  \nc\n\nd", 9), ["a", "b", "c", "", "d"]);
        assert_eq!(shown("- a\n  b\n- c", 9), ["• a", "  b", "• c"]);
        assert_eq!(shown("a[^1]\n\n[^1]: b\nc", 9)[4..], ["1. b", "   c"]);
        assert_eq!(
            shown("a\n![b](c.png)\n![d](e.png)\nf", 12),
            ["a", "[image: b]", "[image: d]", "f"]
        );
    }

    #[test]
    fn code_wraps_in_its_frame_and_has_its_colors() {
        assert_eq!(
            shown("- ```rust\n  let a = \"漢字0123456\";\n  ```", 18),
            [
                "• ╭ rust ────────╮",
                "  │ let a = \"漢  │",
                "  │ 字0123456\";  │",
                "  ╰──────────────╯"
            ]
        );

        let lines = markdown_lines("```rust\nlet a = 1;\n```", 40);
        let colors = lines[1].spans.iter().filter_map(|span| span.style.fg);
        assert!(colors.into_iter().any(|color| color != Color::Reset));
    }

    #[test]
    fn a_frame_is_closed_at_every_width() {
        for cols in 2..=60 {
            let lines = shown("```rust\nlet a = \"漢字 0123456789\";\n\n```", cols);
            let has_frame = lines[0].starts_with('╭');
            assert_eq!(has_frame, cols >= 12, "at {cols}");

            for line in lines.iter().filter(|_| has_frame) {
                assert_eq!(text::text_cols(line), cols, "{line} at {cols}");
                assert!(line.starts_with(['╭', '│', '╰']), "{line} at {cols}");
                assert!(line.ends_with(['╮', '│', '╯']), "{line} at {cols}");
            }
        }
    }

    #[test]
    fn pictures_and_diagrams_are_text_and_sections_are_open() {
        let lines = shown(COMMENT, 40);
        let has = |line: &str| lines.iter().any(|shown| shown == line);

        assert!(has("[image: shot]"));
        assert!(has(&format!("│ graph TD; A-->B{}│", " ".repeat(22))));
        assert!(has("▼ Log"));
        assert!(has("hidden"));
    }

    #[test]
    fn no_line_is_wider_than_asked() {
        for cols in 2..=120 {
            for line in markdown_lines(COMMENT, cols) {
                assert!(line.width() <= cols, "{line} at {cols}");
            }
        }
    }

    fn selection(markdown: &Markdown, from: (usize, usize), to: (usize, usize)) -> Selection {
        let spot = |(line, col)| markdown.spot_at(line, Some(col));

        Selection {
            anchor: spot(from),
            head: spot(to),
        }
    }

    #[test]
    fn a_selection_has_the_text_without_borders_and_wraps() {
        let code = "- ```rust\n  let a = \"漢字0123456\";\n\n    b\n  ```";
        let markdown = Markdown::new(code, 18);
        let last = markdown.lines().len() - 1;

        let text = |from, to| markdown.selected_text(&selection(&markdown, from, to));
        let code = "let a = \"漢字0123456\";\n\n  b";

        assert_eq!(text((1, 0), (last, 17)), code);
        assert_eq!(text((1, 8), (2, 4)), "a = \"漢字");
        assert_eq!(text((1, 17), (2, 17)), "字0123456\";");

        let all = selection(&markdown, (0, 0), (last, 17));
        let marked = |line| markdown.selected_cols(&all, line);

        assert_eq!([0, last].map(marked), [None, None]);
        assert_eq!(marked(1), Some(4..15));

        let table = "one two three four\nfive\n\n| a | b |\n|---|---|\n| c d | e |";
        let markdown = Markdown::new(table, 14);
        let last = markdown.lines().len() - 1;
        let all = selection(&markdown, (0, 0), (last, usize::MAX));

        assert_eq!(
            markdown.selected_text(&all),
            "one two three four\nfive\n\na\tb\nc d\te"
        );
    }

    #[test]
    fn what_is_marked_is_what_is_copied() {
        for cols in [12, 24, 60] {
            let markdown = Markdown::new(COMMENT, cols);

            for (index, line) in markdown.lines().iter().enumerate() {
                let mut buffer = Buffer::empty(Rect::new(0, 0, 60, 1));
                buffer.set_line(0, 0, line, 60);

                for col in 0..60 {
                    let one = selection(&markdown, (index, col), (index, col));
                    let marked = markdown.selected_cols(&one, index).unwrap_or_default();
                    let symbol = marked.clone().next().map_or("", |at| {
                        let at = u16::try_from(at).expect("a small column");
                        buffer[(at, 0)].symbol()
                    });

                    let copied = markdown.selected_text(&one);
                    let is_border = !symbol.is_empty() && copied.is_empty();

                    assert!(
                        marked.is_empty() || marked.contains(&col),
                        "{line} at {col}"
                    );
                    assert!(copied == symbol || is_border && BORDERS.contains(symbol));
                }
            }
        }
    }

    #[test]
    fn nothing_to_show_has_no_lines() {
        assert!(shown("", 9).is_empty());
        assert!(shown("\n \n", 9).is_empty());
        assert!(shown("<!-- a -->", 9).is_empty());
    }
}
