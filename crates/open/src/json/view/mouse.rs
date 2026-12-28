use std::time::Duration;

use ratatui::{
    crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::Position,
};
use text::{Pane, Released};

use crate::{
    json::{
        select::{Spot, address_at, selected_text},
        view::{After, View},
    },
    screen::Go,
    view::{WHEEL_ROWS, lines_in},
};

impl View {
    pub fn on_mouse(&mut self, mouse: MouseEvent) -> After {
        let pointer = Position::new(mouse.column, mouse.row);
        let is_ctrl = mouse.modifiers.contains(KeyModifiers::CONTROL);

        match mouse.kind {
            MouseEventKind::ScrollDown => self.wheel(true),
            MouseEventKind::ScrollUp => self.wheel(false),
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
                if is_ctrl && self.help.is_none() =>
            {
                return After::Go(self.open_at(pointer));
            }
            MouseEventKind::Down(MouseButton::Left) if self.help.is_none() => self.press(pointer),
            MouseEventKind::Drag(MouseButton::Left) => self.drag_to(pointer),
            MouseEventKind::Up(MouseButton::Left) => return self.release(pointer),
            _ => {}
        }

        After::Nothing
    }

    fn wheel(&mut self, is_down: bool) {
        match (&mut self.help, is_down) {
            (Some(top), true) => *top += WHEEL_ROWS,
            (Some(top), false) => *top = top.saturating_sub(WHEEL_ROWS),
            (None, is_down) => self.scroll(is_down, WHEEL_ROWS),
        }
    }

    fn open_at(&mut self, pointer: Position) -> Go {
        let Some(row) = self.row_at(pointer) else {
            return Go::Nowhere;
        };

        let col = usize::from(pointer.x - self.column.x);
        let address = address_at(&self.painter(), self.listing.rows[row], col);

        address.map_or(Go::Nowhere, Go::Browse)
    }

    fn row_at(&self, pointer: Position) -> Option<usize> {
        if !self.column.contains(pointer) {
            return None;
        }

        let row = self.top + usize::from(pointer.y - self.column.y);

        (row < self.listing.rows.len()).then_some(row)
    }

    fn press(&mut self, pointer: Position) {
        self.drag.press(pointer, self.spot_at(pointer));
    }

    fn spot_at(&self, pointer: Position) -> Option<Spot> {
        let last = self.listing.rows.len().checked_sub(1)?;
        let below = pointer.y.saturating_sub(self.column.y);

        let shown = usize::from(below).min(self.height() - 1);
        let col = pointer.x.saturating_sub(self.column.x);

        Some(Spot {
            row: (self.top + shown).min(last),
            col: col.into(),
        })
    }

    fn drag_to(&mut self, pointer: Position) {
        if self.drag.move_to(pointer) {
            self.select_to(pointer);
        }
    }

    fn select_to(&mut self, pointer: Position) {
        if let Some(head) = self.spot_at(pointer) {
            self.drag.select_to(head);
        }
    }

    fn release(&mut self, pointer: Position) -> After {
        self.drag_to(pointer);

        match self.drag.release() {
            Released::Nothing => After::Nothing,
            Released::Click(pointer) => {
                self.click(pointer);
                After::Nothing
            }
            Released::Selected => self.selected_to_copy(),
        }
    }

    fn click(&mut self, pointer: Position) {
        if let Some(row) = self.row_at(pointer) {
            self.go_to(row);
            self.toggle();
        }
    }

    fn selected_to_copy(&self) -> After {
        let selection = self.drag.selection.as_ref();
        let text = selection.map(|it| selected_text(it, &self.painter()));

        match text {
            Some(text) if !text.trim().is_empty() => {
                let what = lines_in(&text);

                After::Copy { text, what }
            }
            _ => After::Nothing,
        }
    }

    pub fn drag_wait(&self) -> Duration {
        self.drag.wait(self.pane())
    }

    fn pane(&self) -> Pane {
        Pane {
            area: self.column,
            can_go_up: self.top > 0,
            can_go_down: self.top < self.last_top(),
        }
    }

    pub fn scroll_drag(&mut self) -> bool {
        let Some(step) = self.drag.scroll(self.pane()) else {
            return false;
        };

        self.scroll(step.is_down, 1);
        self.select_to(step.pointer);

        true
    }
}
