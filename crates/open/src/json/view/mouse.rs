use std::time::{Duration, Instant};

use ratatui::{
    crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::Position,
};

use crate::{
    json::{
        select::{Selection, Spot, address_at},
        view::{After, View},
    },
    screen::Go,
    view::{DRAG_SCROLL, WHEEL_ROWS, lines_in},
};

pub struct Press {
    pointer: Position,
    moved_to: Position,

    spot: Spot,
    pub scrolled_at: Instant,
}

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
            MouseEventKind::Drag(MouseButton::Left) => self.drag(pointer),
            MouseEventKind::Up(MouseButton::Left) => return self.release(pointer),
            _ => {}
        }

        After::Nothing
    }

    fn row_at(&self, pointer: Position) -> Option<usize> {
        if !self.column.contains(pointer) {
            return None;
        }

        let row = self.top + usize::from(pointer.y - self.column.y);

        (row < self.listing.rows.len()).then_some(row)
    }

    fn open_at(&mut self, pointer: Position) -> Go {
        let Some(row) = self.row_at(pointer) else {
            return Go::Nowhere;
        };

        let col = usize::from(pointer.x - self.column.x);
        let address = address_at(&self.painter(), self.listing.rows[row], col);

        address.map_or(Go::Nowhere, Go::Browse)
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

    fn press(&mut self, pointer: Position) {
        self.selection = None;
        self.press = self.spot_at(pointer).map(|spot| Press {
            pointer,
            moved_to: pointer,

            spot,
            scrolled_at: Instant::now(),
        });
    }

    fn drag(&mut self, pointer: Position) {
        let Some(press) = &mut self.press else {
            return;
        };

        let is_moved = press.moved_to != pointer;
        press.moved_to = pointer;

        if is_moved {
            self.select_to(pointer);
        }
    }

    fn select_to(&mut self, pointer: Position) {
        if let (Some(head), Some(press)) = (self.spot_at(pointer), &self.press) {
            let anchor = press.spot;
            self.selection = Some(Selection { anchor, head });
        }
    }

    fn release(&mut self, pointer: Position) -> After {
        self.drag(pointer);

        let Some(press) = self.press.take() else {
            return After::Nothing;
        };

        let Some(selection) = &self.selection else {
            self.click(press.pointer);
            return After::Nothing;
        };

        let text = selection.text(&self.painter(), &self.listing.rows);

        if text.trim().is_empty() {
            return After::Nothing;
        }

        let what = lines_in(&text);

        After::Copy { text, what }
    }

    fn click(&mut self, pointer: Position) {
        if let Some(row) = self.row_at(pointer) {
            self.go_to(row);
            self.toggle();
        }
    }

    fn wheel(&mut self, is_down: bool) {
        match (&mut self.help, is_down) {
            (Some(top), true) => *top += WHEEL_ROWS,
            (Some(top), false) => *top = top.saturating_sub(WHEEL_ROWS),
            (None, is_down) => self.scroll(is_down, WHEEL_ROWS),
        }
    }

    pub fn drag_wait(&self) -> Duration {
        let press = self.press.as_ref();
        let outside = press.filter(|press| self.scroll_of(press.moved_to).is_some());

        outside.map_or(Duration::MAX, |press| {
            DRAG_SCROLL.saturating_sub(press.scrolled_at.elapsed())
        })
    }

    fn scroll_of(&self, pointer: Position) -> Option<bool> {
        self.selection.as_ref()?;

        if pointer.y < self.column.top() {
            return (self.top > 0).then_some(false);
        }

        let is_below = pointer.y >= self.column.bottom();

        (is_below && self.top < self.last_top()).then_some(true)
    }

    pub fn scroll_drag(&mut self) -> bool {
        if self.drag_wait() > Duration::ZERO {
            return false;
        }

        let Some(press) = &mut self.press else {
            return false;
        };

        press.scrolled_at = Instant::now();
        let pointer = press.moved_to;

        if let Some(is_down) = self.scroll_of(pointer) {
            self.scroll(is_down, 1);
            self.select_to(pointer);
        }

        true
    }
}
