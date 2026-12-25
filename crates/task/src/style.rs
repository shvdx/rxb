use ratatui::style::Color;

use crate::db::State;

pub const UNREAD_COLOR: Color = Color::Cyan;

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

pub fn color_of(state: State) -> Color {
    match state {
        State::Progress => Color::Yellow,
        State::Todo => Color::Blue,
        State::Backlog => Color::Magenta,
        State::Review | State::Done => Color::Green,
        State::Canceled | State::Duplicate => theme::tints().muted,
    }
}
