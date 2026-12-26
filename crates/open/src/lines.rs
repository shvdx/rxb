use std::collections::HashMap;

use ratatui::text::Line;

use crate::{
    folds::Folds,
    img::{album::Album, picture::Room},
    markdown::blocks_with_breaks,
    page::Content,
    rows::rows,
    sheet::CELL_RATIO,
};

pub fn markdown_lines(source: &str, cols: usize) -> Vec<Line<'static>> {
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
        has_frames: false,
    };

    let mut album = Album::new(false);
    let folds = Folds::new(&blocks).all_open();
    let rows = rows(
        &blocks,
        0..blocks.len(),
        room,
        &mut album,
        &HashMap::new(),
        &folds,
    );

    rows.into_iter()
        .map(|row| {
            assert!(row.pictures.is_empty());
            assert!(row.seen.is_none());

            row.line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;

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
    fn code_wraps_without_a_frame_and_has_its_colors() {
        assert_eq!(
            shown("- ```rust\n  let a = \"0123456789\";\n  ```", 16),
            ["•   rust", "    let a = \"012", "    3456789\";"]
        );

        let lines = markdown_lines("```rust\nlet a = 1;\n```", 40);
        let colors = lines[1].spans.iter().filter_map(|span| span.style.fg);
        assert!(colors.into_iter().any(|color| color != Color::Reset));
    }

    #[test]
    fn pictures_and_diagrams_are_text_and_sections_are_open() {
        let lines = shown(COMMENT, 40);
        let has = |line: &str| lines.iter().any(|shown| shown == line);

        assert!(has("[image: shot]"));
        assert!(has("  graph TD; A-->B"));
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

    #[test]
    fn nothing_to_show_has_no_lines() {
        assert!(shown("", 9).is_empty());
        assert!(shown("\n \n", 9).is_empty());
        assert!(shown("<!-- a -->", 9).is_empty());
    }
}
