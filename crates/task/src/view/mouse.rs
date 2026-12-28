use ratatui::crossterm::event::{KeyCode, MouseEvent, MouseEventKind};
use rusqlite::Connection;

use super::{After, Mode, View};

impl View {
    pub fn on_mouse(&mut self, conn: &Connection, mouse: MouseEvent) -> After {
        match mouse.kind {
            MouseEventKind::ScrollDown => self.wheel(conn, KeyCode::Down),
            MouseEventKind::ScrollUp => self.wheel(conn, KeyCode::Up),
            _ => After::Nothing,
        }
    }

    fn wheel(&mut self, conn: &Connection, code: KeyCode) -> After {
        match self.mode {
            Mode::List | Mode::Choose { .. } | Mode::Help { .. } => self.on_key(conn, code.into()),
            Mode::Write { .. } | Mode::Search(_) | Mode::Delete { .. } => After::Nothing,
        }
    }
}
