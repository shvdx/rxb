use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::{
    db::Task,
    row::{Cell, Row},
    style::state_name,
    text::{ago, shorten},
};

const NOTE_ROWS: usize = 4;
pub const HEIGHT: u16 = NOTE_ROWS as u16 + 3;

pub fn rows(task: &Task, width: usize) -> Vec<Row> {
    let room = width.saturating_sub(2);
    let rule = Line::styled(format!(" {}", "─".repeat(room)), theme::rule());

    let mut rows = vec![
        Row::bare(rule),
        title_row(task, room),
        about_row(task, room),
    ];

    if task.notes.is_empty() {
        rows.push(Row::hint(" no notes yet, enter opens the task"));
    } else {
        rows.extend(note_rows(&task.notes, room));
    }

    rows
}

fn title_row(task: &Task, room: usize) -> Row {
    let title = shorten(&task.title, room);
    let line = Row::indented(title.clone()).bold().line;

    let cell = Cell {
        shown: &title,
        source: &task.title,
    };

    Row::cells(line, 1, &[cell])
}

pub fn about_row(task: &Task, room: usize) -> Row {
    let whole = about(task);

    let text = if whole.width() <= room {
        whole
    } else {
        shorten(&about_with(task, ""), room)
    };

    let line = Line::from(vec![Span::from(" "), Span::from(text)]);

    Row::new(line.style(theme::muted()), 1..2)
}

pub fn about(task: &Task) -> String {
    about_with(task, &format!(" · created {}", task.created))
}

fn about_with(task: &Task, created: &str) -> String {
    let parent = task.parent.as_ref();
    let under = parent.map_or(String::new(), |parent| format!(" · under {parent}"));

    format!(
        "{}{under} · {} · {}{created} · updated {}",
        task.id,
        state_name(task.state),
        task.project.name,
        ago(task.updated),
    )
}

fn note_rows(notes: &str, width: usize) -> Vec<Row> {
    let mut rows = Vec::new();

    for line in notes.lines() {
        rows.extend(Row::wrapped(line, width, Row::indented));

        if rows.len() > NOTE_ROWS {
            break;
        }
    }

    if rows.len() > NOTE_ROWS {
        rows.truncate(NOTE_ROWS);

        if let Some(last) = rows.pop() {
            let kept = shorten(last.shown(), width.saturating_sub(2));
            let kept = kept.trim_end_matches('…').trim_end().len();

            rows.push(last.ended_at(kept, " …"));
        }
    }

    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(notes: &str) -> Vec<String> {
        let rows = note_rows(notes, 10).into_iter();

        rows.map(|row| row.line.to_string()[1..].to_owned())
            .collect()
    }

    #[test]
    fn cut_notes_end_with_a_mark() {
        assert_eq!(shown("1\n2\n3\n4"), ["1", "2", "3", "4"]);
        assert_eq!(shown("1\n2\n3\n4\n5"), ["1", "2", "3", "4 …"]);
        assert_eq!(shown("1\n2\n3\n0123456789\n5")[3], "0123456 …");

        let rows = note_rows("1\n2\n3\n0123456789\n5", 10);
        assert_eq!(rows[3].shown(), "0123456");
    }
}
