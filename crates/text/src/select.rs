use std::{
    ops::Range,
    time::{Duration, Instant},
};

use ratatui::layout::{Position, Rect};
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{code_cols, line_cols};

pub const DRAG_SCROLL: Duration = Duration::from_millis(50);

pub struct Drag<S> {
    pressed: Option<Pressed<S>>,
    pub selection: Option<Selection<S>>,
    pub scrolled_at: Instant,
}

struct Pressed<S> {
    spot: S,
    pressed_at: Position,
    pointer: Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection<S> {
    pub anchor: S,
    pub head: S,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot<R> {
    pub row: R,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Released {
    Nothing,
    Click(Position),
    Selected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pane {
    pub area: Rect,
    pub can_go_up: bool,
    pub can_go_down: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub is_down: bool,
    pub pointer: Position,
}

impl<S> Default for Drag<S> {
    fn default() -> Drag<S> {
        Drag {
            pressed: None,
            selection: None,
            scrolled_at: Instant::now(),
        }
    }
}

impl<S: Copy + Ord> Drag<S> {
    pub fn press(&mut self, pointer: Position, spot: Option<S>) {
        self.selection = None;
        self.scrolled_at = Instant::now();

        self.pressed = spot.map(|spot| Pressed {
            spot,
            pressed_at: pointer,
            pointer,
        });
    }

    pub fn move_to(&mut self, pointer: Position) -> bool {
        let Some(pressed) = &mut self.pressed else {
            return false;
        };

        let is_moved = pressed.pointer != pointer;
        pressed.pointer = pointer;

        is_moved
    }

    pub fn select_to(&mut self, head: S) {
        if let Some(pressed) = &self.pressed {
            let anchor = pressed.spot;
            self.selection = Some(Selection { anchor, head });
        }
    }

    pub fn release(&mut self) -> Released {
        match self.pressed.take() {
            None => Released::Nothing,
            Some(_) if self.selection.is_some() => Released::Selected,
            Some(pressed) => Released::Click(pressed.pressed_at),
        }
    }

    pub fn wait(&self, pane: Pane) -> Duration {
        match self.step(pane) {
            Some(_) => DRAG_SCROLL.saturating_sub(self.scrolled_at.elapsed()),
            None => Duration::MAX,
        }
    }

    pub fn scroll(&mut self, pane: Pane) -> Option<Step> {
        if self.wait(pane) > Duration::ZERO {
            return None;
        }

        self.scrolled_at = Instant::now();

        self.step(pane)
    }

    fn step(&self, pane: Pane) -> Option<Step> {
        self.selection.as_ref()?;

        let pointer = self.pressed.as_ref()?.pointer;
        let step = |is_down| Step { is_down, pointer };

        if pointer.y < pane.area.top() {
            pane.can_go_up.then(|| step(false))
        } else if pointer.y >= pane.area.bottom() {
            pane.can_go_down.then(|| step(true))
        } else {
            None
        }
    }
}

impl<S: Copy + Ord> Selection<S> {
    pub fn ends(&self) -> (S, S) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }
}

impl<R: Copy + Ord> Selection<Spot<R>> {
    pub fn bytes(&self, row: R, text: &str) -> Option<Range<usize>> {
        let (first, last) = self.ends();

        if row < first.row || row > last.row {
            return None;
        }

        let start = if row == first.row { first.start } else { 0 };
        let end = if row == last.row {
            last.end
        } else {
            text.len()
        };

        let start = text.floor_char_boundary(start);
        let end = text.ceil_char_boundary(end).max(start);

        Some(start..end)
    }

    pub fn cols(&self, row: R, text: &str) -> Option<Range<usize>> {
        let bytes = self.bytes(row, text)?;

        Some(line_cols(&text[..bytes.start])..line_cols(&text[..bytes.end]))
    }
}

impl<R> Spot<R> {
    pub fn at(row: R, text: &str, col: Option<usize>) -> Spot<R> {
        let bytes = col.map_or(0..0, |col| symbol_at(text, col));

        Spot {
            row,
            start: bytes.start,
            end: bytes.end,
        }
    }

    pub fn on<T>(self, row: T) -> Spot<T> {
        Spot {
            row,
            start: self.start,
            end: self.end,
        }
    }
}

fn symbol_at(text: &str, col: usize) -> Range<usize> {
    let mut used = 0;

    for (at, symbol) in text.grapheme_indices(true) {
        used += code_cols(symbol, used);

        if used > col {
            return at..at + symbol.len();
        }
    }

    text.len()..text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: Pane = Pane {
        area: Rect::new(2, 1, 20, 5),
        can_go_up: true,
        can_go_down: true,
    };

    fn dragged(from: (u16, u16), to: (u16, u16)) -> Drag<usize> {
        let mut drag = Drag::default();
        drag.press(from.into(), Some(from.1.into()));

        if drag.move_to(to.into()) {
            drag.select_to(to.1.into());
        }

        drag
    }

    #[test]
    fn a_press_without_a_move_is_a_click() {
        let mut still = dragged((3, 2), (3, 2));
        assert_eq!(still.selection, None);
        assert_eq!(still.release(), Released::Click(Position::new(3, 2)));
        assert_eq!(still.release(), Released::Nothing);

        let mut moved = dragged((3, 4), (3, 2));
        assert_eq!(moved.selection.map(|it| it.ends()), Some((2, 4)));
        assert_eq!(moved.release(), Released::Selected);
        assert!(moved.selection.is_some());

        moved.press(Position::new(0, 0), None);
        moved.select_to(7);
        assert_eq!(moved.selection, None);
        assert_eq!(moved.release(), Released::Nothing);
    }

    #[test]
    fn it_scrolls_only_past_an_edge_with_more_behind_it() {
        let mut below = dragged((3, 2), (3, 6));
        assert!(below.wait(PANE) <= DRAG_SCROLL);
        assert_eq!(below.scroll(PANE), None);

        below.scrolled_at -= DRAG_SCROLL;
        let step = Step {
            is_down: true,
            pointer: Position::new(3, 6),
        };
        assert_eq!(below.scroll(PANE), Some(step));
        assert_eq!(below.scroll(PANE), None);

        let mut above = dragged((3, 2), (3, 0));
        above.scrolled_at -= DRAG_SCROLL;
        assert!(above.scroll(PANE).is_some_and(|step| !step.is_down));

        let at_end = Pane {
            can_go_up: false,
            can_go_down: false,
            ..PANE
        };

        for drag in [&below, &above, &dragged((3, 2), (3, 5))] {
            assert_eq!(drag.wait(at_end), Duration::MAX);
        }
        assert_eq!(dragged((3, 2), (3, 5)).wait(PANE), Duration::MAX);

        below.release();
        assert_eq!(below.wait(PANE), Duration::MAX);
    }

    #[test]
    fn a_spot_is_the_symbol_under_the_pointer() {
        let bytes = |text, col| {
            let spot = Spot::at((), text, col);
            spot.start..spot.end
        };

        assert_eq!(bytes("abc", Some(1)), 1..2);
        assert_eq!(bytes("abc", None), 0..0);
        assert_eq!(bytes("abc", Some(usize::MAX)), 3..3);
        assert_eq!(bytes("a漢b", Some(1)), 1..4);
        assert_eq!(bytes("a漢b", Some(2)), 1..4);
        assert_eq!(bytes("a\tb", Some(3)), 1..2);
        assert_eq!(bytes("a\tb", Some(4)), 2..3);
    }

    #[test]
    fn rows_between_the_ends_are_whole() {
        let spot = |row: usize, col| Spot::at(row, "one 漢字", Some(col));
        let selection = Selection {
            anchor: spot(3, 5),
            head: spot(1, 2),
        };

        assert_eq!(selection.cols(0, "one 漢字"), None);
        assert_eq!(selection.cols(1, "one 漢字"), Some(2..8));
        assert_eq!(selection.cols(2, "\tx"), Some(0..5));
        assert_eq!(selection.cols(3, "one 漢字"), Some(0..6));
        assert_eq!(selection.cols(4, "one 漢字"), None);

        assert_eq!(selection.bytes(3, "é"), Some(0..2));
        assert_eq!(selection.bytes(1, "é"), Some(2..2));
    }
}
