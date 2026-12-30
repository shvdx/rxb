use std::{borrow::Cow, iter, mem, ops::Range};

use ratatui::buffer::CellWidth;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const RETURN_MARK: &str = "␍";

const TAB_COLS: usize = 4;

pub fn breaks(text: &str, cols: usize) -> Vec<Range<usize>> {
    if is_plain(text) {
        return plain_breaks(text.len(), cols);
    }

    symbol_breaks(text, cols)
}

fn is_plain(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b' '..=b'~'))
}

fn plain_breaks(length: usize, cols: usize) -> Vec<Range<usize>> {
    let cols = cols.max(1);
    let count = length.div_ceil(cols).max(1);

    (0..count)
        .map(|nth| nth * cols..length.min((nth + 1) * cols))
        .collect()
}

fn symbol_breaks(text: &str, cols: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut used) = (0, 0);

    for (i, symbol) in text.grapheme_indices(true) {
        let is_full = used + code_cols(symbol, used) > cols;

        if is_full && used > 0 {
            out.push(start..i);
            (start, used) = (i, 0);
        }

        used += code_cols(symbol, used);
    }

    out.push(start..text.len());

    out
}

pub fn printable(text: &str, column: usize) -> Cow<'_, str> {
    if !text.contains(char::is_control) {
        return Cow::Borrowed(text);
    }

    let mut out = String::with_capacity(text.len());
    let mut used = column;

    for symbol in text.graphemes(true) {
        let cols = code_cols(symbol, used);

        match symbol {
            "\t" => out.extend(iter::repeat_n(' ', cols)),
            _ if symbol.contains(char::is_control) => continue,
            _ => out.push_str(symbol),
        }

        used += cols;
    }

    Cow::Owned(out)
}

pub fn line_cols(text: &str) -> usize {
    text.graphemes(true)
        .fold(0, |used, symbol| used + code_cols(symbol, used))
}

pub fn code_cols(symbol: &str, column: usize) -> usize {
    match symbol {
        "\t" => TAB_COLS - column % TAB_COLS,
        "\r" => RETURN_MARK.width(),
        _ => symbol_cols(symbol),
    }
}

pub fn symbol_cols(symbol: &str) -> usize {
    if symbol.contains(char::is_control) {
        return 0;
    }

    usize::from(symbol.cell_width())
}

pub fn text_cols(text: &str) -> usize {
    if is_plain(text) {
        return text.len();
    }

    text.graphemes(true).map(symbol_cols).sum()
}

pub fn clip(text: &str, cols: usize) -> &str {
    let mut used = 0;

    for (i, symbol) in text.grapheme_indices(true) {
        used += symbol_cols(symbol);

        if used > cols {
            return &text[..i];
        }
    }

    text
}

pub fn word_wrap(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);

    let mut rows = Vec::new();

    for line in text.lines() {
        let line = printable(line, 0);
        let words = line.trim_start();
        let indent = &line[..line.len() - words.len()];

        let mut row = indent.to_owned();

        for word in words.split(' ') {
            let has_text = row.len() > indent.len();
            let gap = usize::from(has_text);

            if has_text && text_cols(&row) + gap + text_cols(word) > cols {
                rows.push(mem::replace(&mut row, indent.to_owned()));
            } else if has_text {
                row.push(' ');
            }

            row.push_str(word);

            while text_cols(&row) > cols {
                let Some(cut) = cut_at(&row, cols) else {
                    break;
                };

                let rest = row.split_off(cut);

                rows.push(mem::replace(&mut row, rest));
            }
        }

        rows.push(row);
    }

    rows
}

fn cut_at(row: &str, cols: usize) -> Option<usize> {
    let first = row.graphemes(true).next()?.len();
    let cut = clip(row, cols).len().max(first);

    (cut < row.len()).then_some(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_reach_the_next_stop_and_wrap_with_the_line() {
        assert_eq!(printable("\ta\tbcd\te\r", 0), "    a   bcd e");
        assert_eq!(printable("\tx", 3), " x");
        assert!(matches!(printable("plain", 2), Cow::Borrowed("plain")));

        assert_eq!(breaks("\tab", 6).len(), 1);
        assert_eq!(breaks("abc\td", 4), [0..4, 4..5]);
        assert_eq!(breaks("abcd\te", 6), [0..4, 4..6]);
        assert_eq!(breaks("\t\t", 2), [0..1, 1..2]);
    }

    #[test]
    fn plain_text_is_measured_like_any_other() {
        let mut state = 7_u32;
        let mut random = |count: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as usize % count
        };

        let letters = [
            "a", " ", "~", "{", "\t", "\r", "\n", "é", "漢", "❤️", "\u{301}", "\u{7f}",
        ];

        for round in 0..4000 {
            let kinds = if round % 2 == 0 { 4 } else { letters.len() };
            let count = random(30);
            let text: String = (0..count).map(|_| letters[random(kinds)]).collect();
            let cols = random(12);

            let measured: usize = text.graphemes(true).map(symbol_cols).sum();
            assert_eq!(text_cols(&text), measured, "{text:?}");
            assert_eq!(
                breaks(&text, cols),
                symbol_breaks(&text, cols),
                "{text:?} {cols}"
            );
        }
    }

    #[test]
    fn emoji_are_as_wide_as_they_are_drawn() {
        assert_eq!(text_cols("❤️"), 2);
        assert_eq!(text_cols("👨‍👩‍👧 🇮🇳"), 5);
        assert_eq!(breaks("a❤️b", 3).len(), 2);
        assert_eq!(breaks("👨‍👩‍👧b", 3).len(), 1);
    }

    #[test]
    fn wide_symbols_wrap_whole_and_never_loop() {
        assert_eq!(word_wrap("❤️❤️❤️", 4), ["❤️❤️", "❤️"]);
        assert_eq!(word_wrap("👨‍👩‍👧👨‍👩‍👧", 3), ["👨‍👩‍👧", "👨‍👩‍👧"]);
        assert_eq!(word_wrap("漢字 a", 1), ["漢", "字", "a"]);
        assert_eq!(word_wrap("  漢", 1), [" ", " ", "漢"]);
    }

    #[test]
    fn words_wrap_on_spaces_keep_indent_and_split_long_words() {
        let rows = word_wrap("one two three\r\n  - four five\n\nabcdefghij", 8);

        assert_eq!(
            rows,
            [
                "one two", "three", "  - four", "  five", "", "abcdefgh", "ij"
            ]
        );
    }
}
