use std::{
    mem,
    time::{SystemTime, UNIX_EPOCH},
};

use ::text::clip;
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

pub const TAB: &str = "    ";

pub struct Wrapped {
    pub text: String,
    pub hang: usize,
}

pub fn wrap(line: &str, width: usize) -> Vec<String> {
    let rows = wrapped(line, width).into_iter();

    rows.map(|row| row.text).collect()
}

pub fn wrapped(line: &str, width: usize) -> Vec<Wrapped> {
    let line = line.replace('\t', TAB).replace(char::is_control, " ");
    let indent = indent_of(&line);
    let hang = if indent * 2 > width { 0 } else { indent };

    let (start, text) = line.split_at(hang);
    let rows = wrap_words(text, width - hang).into_iter().enumerate();

    rows.map(|(index, row)| match index {
        0 => Wrapped {
            text: format!("{start}{row}"),
            hang: 0,
        },
        _ => Wrapped {
            text: format!("{}{row}", " ".repeat(hang)),
            hang,
        },
    })
    .collect()
}

fn indent_of(line: &str) -> usize {
    let text = line.trim_start_matches(' ');
    let number = text.trim_start_matches(|letter: char| letter.is_ascii_digit());
    let digits = text.len() - number.len();

    let marker = if text.starts_with("- ") || text.starts_with("* ") {
        2
    } else if digits > 0 && number.starts_with(". ") {
        digits + 2
    } else {
        0
    };

    line.len() - text.len() + marker
}

fn wrap_words(line: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();

    for word in line.split_inclusive(' ') {
        if !row.is_empty() && row.width() + word.trim_end().width() > width {
            rows.push(mem::take(&mut row));
        }

        for letter in word.chars() {
            let is_full = row.width() + letter.width().unwrap_or(0) > width;

            if is_full && letter != ' ' && !row.is_empty() {
                rows.push(mem::take(&mut row));
            }

            row.push(letter);
        }
    }

    rows.push(row);

    rows
}

pub fn shorten(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }

    let mut short = String::new();
    let mut used = 1;

    for letter in text.chars() {
        used += letter.width().unwrap_or(0);

        if used > width {
            break;
        }

        short.push(letter);
    }

    format!("{}…", short.trim_end())
}

pub fn cut_line(mut line: Line<'static>, width: usize) -> Line<'static> {
    if line.to_string().trim_end().width() <= width {
        return line;
    }

    let mut room = width.saturating_sub(1);
    let mut spans = Vec::new();

    for span in mem::take(&mut line.spans) {
        let kept = clip(&span.content, room).to_owned();
        let is_cut = kept.len() < span.content.len();

        room -= kept.width();
        spans.push(Span::styled(kept, span.style));

        if is_cut {
            spans.push(Span::styled("…", span.style));
            break;
        }
    }

    line.spans = spans;

    line
}

pub fn pad(text: &str, width: usize) -> String {
    let gap = width.saturating_sub(text.width());

    format!("{text}{}", " ".repeat(gap))
}

pub fn printable(text: &str) -> String {
    text.replace(
        |letter: char| letter.is_control() && !matches!(letter, '\n' | '\t'),
        " ",
    )
}

pub fn ago(updated: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |time| time.as_secs().cast_signed());

    age_text(now.saturating_sub(updated))
}

fn age_text(seconds: i64) -> String {
    match seconds {
        ..MINUTE => "just now".to_owned(),
        MINUTE..HOUR => format!("{}m ago", seconds / MINUTE),
        HOUR..DAY => format!("{}h ago", seconds / HOUR),
        _ if seconds < 30 * DAY => format!("{}d ago", seconds / DAY),
        _ if seconds < 365 * DAY => format!("{}mo ago", seconds / (30 * DAY)),
        _ => format!("{}y ago", seconds / (365 * DAY)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_wrap_at_words_and_split_long_ones() {
        assert_eq!(wrap("fix the crash", 8), ["fix the ", "crash"]);
        assert_eq!(wrap("a verylongword", 6), ["a ", "verylo", "ngword"]);
        assert_eq!(wrap("日本語", 4), ["日本", "語"]);
        assert_eq!(wrap("", 4), [""]);
    }

    #[test]
    fn list_items_wrap_under_their_text() {
        assert_eq!(wrap("- fix the crash", 10), ["- fix the ", "  crash"]);
        assert_eq!(
            wrap("  12. fix the crash", 15),
            ["  12. fix the ", "      crash"]
        );
        assert_eq!(wrap("- fix", 3), ["- ", "fix"]);
        assert_eq!(wrap("-fix the crash", 9), ["-fix the ", "crash"]);
        assert_eq!(wrap("   ", 9), ["   "]);
    }

    #[test]
    fn a_cut_line_says_so() {
        let line = || Line::from(vec![Span::from("日本 "), Span::from("moved it  ")]);
        let cut = |width| cut_line(line(), width).to_string();

        assert_eq!(cut(13), "日本 moved it  ");
        assert_eq!(cut(12), "日本 moved …");
        assert_eq!(cut(4), "日…");
        assert_eq!(cut(0), "…");
    }

    #[test]
    fn ages_use_the_largest_whole_unit() {
        let ages = [-5, 59, 60, 3599, 7200, 86_400, 2_592_000, 31_536_000].map(age_text);

        assert_eq!(
            ages,
            [
                "just now", "just now", "1m ago", "59m ago", "2h ago", "1d ago", "1mo ago",
                "1y ago"
            ]
        );
    }
}
