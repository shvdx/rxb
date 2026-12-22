use std::mem;

use ratatui::{
    style::Stylize,
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    ago,
    db::{State, Task},
    view::shorten,
};

const NOTE_ROWS: usize = 4;
pub const HEIGHT: u16 = NOTE_ROWS as u16 + 3;

pub fn lines(task: &Task, width: usize) -> Vec<Line<'static>> {
    let room = width.saturating_sub(2);
    let title = shorten(&task.title, room);

    let mut lines = vec![
        Line::styled(format!(" {}", "─".repeat(room)), theme::rule()),
        Line::from(Span::from(format!(" {title}")).bold()),
        about_line(task),
    ];

    if task.notes.is_empty() {
        lines.push(Line::styled(
            " no notes yet, enter opens the task",
            theme::muted(),
        ));
    } else {
        let rows = note_rows(&task.notes, room);
        lines.extend(rows.into_iter().map(|row| Line::from(format!(" {row}"))));
    }

    lines
}

pub fn about_line(task: &Task) -> Line<'static> {
    Line::styled(format!(" {}", about(task)), theme::muted())
}

pub fn about(task: &Task) -> String {
    let parent = task.parent.as_ref();
    let under = parent.map_or(String::new(), |parent| format!(" · under {parent}"));

    format!(
        "{}{under} · {} · {} · created {} · updated {}",
        task.id,
        state_name(task.state),
        task.project.name,
        task.created,
        ago(task.updated),
    )
}

pub fn state_name(state: State) -> &'static str {
    match state {
        State::Backlog => "backlog",
        State::Todo => "todo",
        State::Progress => "in progress",
        State::Review => "in review",
        State::Done => "done",
        State::Canceled => "canceled",
        State::Duplicate => "duplicate",
    }
}

fn note_rows(notes: &str, width: usize) -> Vec<String> {
    let mut rows = Vec::new();

    for line in notes.lines() {
        rows.extend(wrap(line, width));

        if rows.len() > NOTE_ROWS {
            break;
        }
    }

    if rows.len() > NOTE_ROWS {
        rows.truncate(NOTE_ROWS);

        if let Some(last) = rows.last_mut() {
            let kept = shorten(last, width.saturating_sub(2));
            *last = format!("{} …", kept.trim_end_matches('…').trim_end());
        }
    }

    rows
}

pub fn wrap(line: &str, width: usize) -> Vec<String> {
    let line = line.replace('\t', "    ").replace(char::is_control, " ");
    let indent = indent_of(&line);

    if indent == 0 || indent * 2 > width {
        return wrap_words(&line, width);
    }

    let (start, text) = line.split_at(indent);
    let rows = wrap_words(text, width - indent).into_iter().enumerate();

    rows.map(|(index, row)| match index {
        0 => format!("{start}{row}"),
        _ => format!("{}{row}", " ".repeat(indent)),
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
    fn cut_notes_end_with_a_mark() {
        assert_eq!(note_rows("1\n2\n3\n4", 10), ["1", "2", "3", "4"]);
        assert_eq!(note_rows("1\n2\n3\n4\n5", 10), ["1", "2", "3", "4 …"]);
        assert_eq!(note_rows("1\n2\n3\n0123456789\n5", 10)[3], "0123456 …");
    }
}
