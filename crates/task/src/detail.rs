use ratatui::{
    style::Stylize,
    text::{Line, Span},
};

use crate::{
    db::{State, Task},
    text::{ago, shorten, wrap},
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_notes_end_with_a_mark() {
        assert_eq!(note_rows("1\n2\n3\n4", 10), ["1", "2", "3", "4"]);
        assert_eq!(note_rows("1\n2\n3\n4\n5", 10), ["1", "2", "3", "4 …"]);
        assert_eq!(note_rows("1\n2\n3\n0123456789\n5", 10)[3], "0123456 …");
    }
}
