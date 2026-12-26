use pulldown_cmark::HeadingLevel;
use ratatui::style::Stylize;

use crate::{
    json::read::Mistake,
    page::{Block, Content, Page},
};

const LINES_BEFORE: usize = 2;
const COLS_AROUND: usize = 30;
const LANGUAGE: &str = "json";

pub fn page_of(source: &str, mistake: Mistake) -> Vec<Block> {
    let (line, column) = mistake.place(source);
    let mut page = Page::default();
    page.line = number_of(line);

    page.add(Content::Heading {
        level: HeadingLevel::H4,
        text: vec!["This is not valid JSON".into()].into(),
    });

    let reason = format!("line {line}, column {column}: {}", mistake.what);
    page.add(Content::Paragraph(vec![reason.red()].into()));

    page.line = number_of(line.saturating_sub(LINES_BEFORE + 1));
    page.add_code("", &excerpt(source, line, column));

    page.line = 0;
    page.add_code(LANGUAGE, source);

    page.finish()
}

fn number_of(line: usize) -> u32 {
    u32::try_from(line).expect("a file has a size limit")
}

fn excerpt(source: &str, line: usize, column: usize) -> String {
    let first = line.saturating_sub(LINES_BEFORE + 1);
    let skipped = column.saturating_sub(COLS_AROUND + 1);
    let number_cols = line.to_string().len();

    let mut out = String::new();
    let mut caret_at = 0;

    for (nth, text) in source.split('\n').enumerate().take(line).skip(first) {
        let mut letters = text.chars().skip(skipped);

        let before: String = letters.by_ref().take(column - 1 - skipped).collect();
        let after: String = letters.take(COLS_AROUND).collect();

        let before = text::printable(&before, 0);
        caret_at = text::text_cols(&before);

        let number = nth + 1;
        out.push_str(&format!("{number:>number_cols$}  {before}{after}\n"));
    }

    let blank = " ".repeat(number_cols + 2 + caret_at);

    format!("{out}{blank}^")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::tree::Tree;

    fn shown(source: &str) -> String {
        let mistake = Tree::read(source.to_owned()).expect_err("a mistake");
        let (line, column) = mistake.place(source);

        excerpt(source, line, column)
    }

    #[test]
    fn the_mistake_is_marked() {
        assert_eq!(
            shown("{\n  \"a\": 1,\n  \"b\": 2\n\t\"c\": 3\n}"),
            "2    \"a\": 1,\n3    \"b\": 2\n4      \"c\": 3\n       ^"
        );
        assert_eq!(shown("nope"), "1  nope\n   ^");

        let long = format!("[{}x]", "1,".repeat(500));
        let around = format!("1  {}x]\n{}^", "1,".repeat(15), " ".repeat(33));
        assert_eq!(shown(&long), around);
    }
}
