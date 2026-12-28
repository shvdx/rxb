use std::{io, ops::Range, time::Duration};

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
    style::Style,
    text::Line,
    widgets::Paragraph,
};
use rusqlite::Connection;
use text::{Drag, Pane, Released, Selection, Spot};

use super::{After, Mode, View};
use crate::row::{Row, Text, copied_text};

#[derive(Default)]
pub struct Sheet {
    area: Rect,
    top: usize,
    rows: Vec<Row>,
}

#[derive(Default)]
pub struct Marking {
    drag: Drag<Spot<usize>>,
    marked: Vec<Text>,
    pub is_held: bool,
}

impl View {
    pub fn on_mouse(&mut self, conn: &Connection, mouse: MouseEvent) -> After {
        let pointer = Position::new(mouse.column, mouse.row);

        match mouse.kind {
            MouseEventKind::ScrollDown => return self.wheel(conn, pointer, true),
            MouseEventKind::ScrollUp => return self.wheel(conn, pointer, false),
            MouseEventKind::Down(MouseButton::Left) => self.press(pointer),
            MouseEventKind::Drag(MouseButton::Left) => self.drag_to(pointer),
            MouseEventKind::Up(MouseButton::Left) => {
                self.drag_to(pointer);
                return self.release();
            }
            _ => {}
        }

        After::Nothing
    }

    fn wheel(&mut self, conn: &Connection, pointer: Position, is_down: bool) -> After {
        if self.marking.is_held {
            self.scroll(is_down);
            self.select_to(pointer);

            return After::Nothing;
        }

        let code = if is_down { KeyCode::Down } else { KeyCode::Up };

        match self.mode {
            Mode::List | Mode::Choose { .. } | Mode::Help { .. } => self.on_key(conn, code.into()),
            Mode::Write { .. } | Mode::Search(_) | Mode::Delete { .. } => After::Nothing,
        }
    }

    fn press(&mut self, pointer: Position) {
        if !matches!(self.mode, Mode::List) {
            return;
        }

        self.said = None;
        self.marking = Marking::default();

        if self.sheet.area.contains(pointer) {
            self.marking.is_held = true;
            self.marking
                .drag
                .press(pointer, self.sheet.spot_at(pointer));
        }
    }

    fn drag_to(&mut self, pointer: Position) {
        if self.marking.drag.move_to(pointer) {
            self.select_to(pointer);
        }
    }

    fn select_to(&mut self, pointer: Position) {
        if let Some(spot) = self.sheet.spot_at(pointer) {
            self.marking.drag.select_to(spot);
        }
    }

    fn release(&mut self) -> After {
        self.marking.is_held = false;

        if self.marking.drag.release() != Released::Selected {
            return After::Nothing;
        }

        let marked = self.marking.rows(&self.sheet);
        let text = copied_text(marked.iter().map(|(_, text, shown)| (*text, shown.clone())));

        if text.trim().is_empty() {
            self.marking = Marking::default();
            return After::Nothing;
        }

        let mut items: Vec<usize> = marked.iter().filter_map(|(row, ..)| row.item).collect();
        items.dedup();

        self.marking.marked = marked.iter().map(|(_, text, _)| (*text).clone()).collect();

        if let ([item], Some(page)) = (items.as_slice(), &mut self.page) {
            page.picked = *item;
        }

        After::Copy(text)
    }

    pub fn say_copied(&mut self, copied: io::Result<String>) {
        match copied {
            Ok(message) => self.said = Some(message),
            Err(err) => self.fail(format!("can't copy, {err}")),
        }
    }

    pub fn drag_wait(&self) -> Duration {
        self.marking.drag.wait(self.sheet.pane())
    }

    pub fn scroll_drag(&mut self) {
        if let Some(step) = self.marking.drag.scroll(self.sheet.pane()) {
            self.scroll(step.is_down);
            self.select_to(step.pointer);
        }
    }

    fn scroll(&mut self, is_down: bool) {
        let pane = self.sheet.pane();

        if is_down && pane.can_go_down {
            self.sheet.top += 1;
        } else if !is_down && pane.can_go_up {
            self.sheet.top -= 1;
        }

        if let Some(page) = &mut self.page {
            page.top = self.sheet.top;
        }
    }
}

impl Sheet {
    pub fn new(area: Rect, top: usize, rows: Vec<Row>) -> Sheet {
        Sheet { area, top, rows }
    }

    pub fn draw(&self, frame: &mut Frame) {
        let visible = self.rows.iter().skip(self.top).take(self.height());
        let lines: Vec<Line> = visible.map(|row| row.line.clone()).collect();

        frame.render_widget(Paragraph::new(lines), self.area);
    }

    fn height(&self) -> usize {
        self.area.height.into()
    }

    fn pane(&self) -> Pane {
        Pane {
            area: self.area,
            can_go_up: self.top > 0,
            can_go_down: self.top + self.height() < self.rows.len(),
        }
    }

    fn spot_at(&self, pointer: Position) -> Option<Spot<usize>> {
        let last = (self.top + self.height()).min(self.rows.len());
        let last = last.checked_sub(1)?;

        let Some(down) = pointer.y.checked_sub(self.area.y) else {
            return Some(Spot::at(self.top, self.rows[self.top].shown(), None));
        };

        let row = self.top + usize::from(down);

        if row > last {
            return Some(Spot::at(last, self.rows[last].shown(), Some(usize::MAX)));
        }

        let lead = self.rows[row].text.as_ref().map_or(0, |text| text.lead);
        let col = usize::from(pointer.x).checked_sub(usize::from(self.area.x) + lead);

        Some(Spot::at(row, self.rows[row].shown(), col))
    }
}

impl Marking {
    pub fn has_selection(&self) -> bool {
        self.drag.selection.is_some()
    }

    pub fn draw(&mut self, frame: &mut Frame, sheet: &Sheet) {
        if !self.is_held && self.is_changed(sheet) {
            *self = Marking::default();
        }

        let Some(selection) = &self.drag.selection else {
            return;
        };

        let marked = Style::new().bg(theme::tints().select);
        let rows = sheet.rows.iter().enumerate().skip(sheet.top);

        for ((index, row), area) in rows.zip(sheet.area.rows()) {
            let Some(text) = &row.text else {
                continue;
            };
            let Some(cols) = selection.cols(index, &text.shown) else {
                continue;
            };

            let cols = text.lead + cols.start..text.lead + cols.end;
            frame.buffer_mut().set_style(part_of(area, &cols), marked);
        }
    }

    fn is_changed(&self, sheet: &Sheet) -> bool {
        let marked = self.rows(sheet).into_iter().map(|(_, text, _)| text);

        !marked.eq(&self.marked)
    }

    fn rows<'a>(&self, sheet: &'a Sheet) -> Vec<(&'a Row, &'a Text, Range<usize>)> {
        let Some(selection) = &self.drag.selection else {
            return Vec::new();
        };

        let rows = sheet.rows.iter().enumerate();
        let marked = rows.filter_map(|(index, row)| {
            let text = row.text.as_ref()?;
            let bytes = marked_bytes(selection, index, text)?;

            Some((row, text, bytes))
        });

        marked.collect()
    }
}

fn marked_bytes(
    selection: &Selection<Spot<usize>>,
    index: usize,
    text: &Text,
) -> Option<Range<usize>> {
    let bytes = selection.bytes(index, &text.shown)?;

    (!bytes.is_empty() || text.shown.is_empty()).then_some(bytes)
}

fn part_of(row: Rect, cols: &Range<usize>) -> Rect {
    let side = |col: usize| u16::try_from(col).unwrap_or(u16::MAX);

    Rect {
        x: row.x.saturating_add(side(cols.start)),
        width: side(cols.len()),
        ..row
    }
    .intersection(row)
}

pub fn line_count(text: &str) -> String {
    let count = text.split('\n').count();

    format!("{count} line{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::KeyModifiers;
    use text::DRAG_SCROLL;

    use super::*;
    use crate::{
        add_comment, save_text,
        tests::conn_with,
        view::tests::{press, screen},
    };

    fn mouse(view: &mut View, conn: &Connection, kind: MouseEventKind, at: (u16, u16)) -> After {
        let mouse = MouseEvent {
            kind,
            column: at.0,
            row: at.1,
            modifiers: KeyModifiers::NONE,
        };

        view.on_mouse(conn, mouse)
    }

    fn hold(view: &mut View, conn: &Connection, from: (u16, u16), to: (u16, u16)) {
        mouse(view, conn, MouseEventKind::Down(MouseButton::Left), from);
        mouse(view, conn, MouseEventKind::Drag(MouseButton::Left), to);
    }

    fn drag(view: &mut View, conn: &Connection, from: (u16, u16), to: (u16, u16)) -> String {
        hold(view, conn, from, to);

        match mouse(view, conn, MouseEventKind::Up(MouseButton::Left), to) {
            After::Copy(text) => text,
            _ => String::new(),
        }
    }

    fn page_with(conn: &Connection, notes: &str) -> View {
        save_text(conn, "APP-1", &format!("Login\n\n{notes}")).unwrap();
        add_comment(conn, "APP-1", "claude", "one\n  two").unwrap();

        let mut view = View::new("me".to_owned());
        view.load(conn).unwrap();
        view.on_key(conn, KeyCode::Enter.into());

        view
    }

    #[test]
    fn a_page_is_copied_as_it_was_written() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "fix the crash when it starts\n\n\tcargo test");
        let rows = screen(&mut view, 20, 16);
        assert_eq!(
            rows[3..7],
            [" fix the crash when", " it starts", "", "     cargo test"]
        );

        let text = drag(&mut view, &conn, (2, 4), (20, 7));
        assert_eq!(text, "fix the crash when it starts\n\n\tcargo test");
        assert_eq!(drag(&mut view, &conn, (6, 5), (12, 4)), "ash when it st");
        assert_eq!(drag(&mut view, &conn, (2, 1), (4, 1)), "Log");
        assert_eq!(drag(&mut view, &conn, (3, 1), (3, 1)), "");
        assert_eq!(drag(&mut view, &conn, (0, 0), (9, 5)), "");

        let bar = rows.iter().position(|row| row == " │ one").unwrap() as u16 + 1;
        assert_eq!(
            drag(&mut view, &conn, (1, bar), (19, bar + 1)),
            "one\n  two"
        );
    }

    #[test]
    fn keys_act_on_the_marked_comment() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "");
        let rows = screen(&mut view, 40, 16);
        let row = rows.iter().position(|row| row == " │ one").unwrap() as u16 + 1;

        drag(&mut view, &conn, (4, row), (6, row));
        press(&mut view, &conn, "dd");
        assert_eq!(view.page.as_ref().unwrap().activity.len(), 1);
    }

    #[test]
    fn esc_clears_the_selection_first() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "note");
        screen(&mut view, 40, 16);

        drag(&mut view, &conn, (2, 1), (4, 1));
        assert!(view.marking.has_selection());

        view.on_key(&conn, KeyCode::Esc.into());
        assert!(!view.marking.has_selection());
        assert!(view.page.is_some());

        view.on_key(&conn, KeyCode::Esc.into());
        assert!(view.page.is_none());
    }

    #[test]
    fn a_selection_goes_when_its_text_changes() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "note");
        screen(&mut view, 40, 16);

        drag(&mut view, &conn, (2, 4), (5, 4));
        add_comment(&conn, "APP-1", "claude", "three").unwrap();
        view.reload(&conn);
        screen(&mut view, 40, 16);
        assert!(view.marking.has_selection());

        save_text(&conn, "APP-1", "Login\n\nnew\nnote").unwrap();
        view.reload(&conn);
        screen(&mut view, 40, 16);
        assert!(!view.marking.has_selection());

        hold(&mut view, &conn, (2, 4), (5, 4));
        save_text(&conn, "APP-1", "Login\n\nother").unwrap();
        view.reload(&conn);
        assert_eq!(screen(&mut view, 40, 16)[3], " new");

        let up = MouseEventKind::Up(MouseButton::Left);
        let after = mouse(&mut view, &conn, up, (5, 4));
        assert!(matches!(after, After::Copy(text) if text == "new"));
    }

    #[test]
    fn a_drag_past_the_edge_scrolls() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "1\n2\n3\n4\n5\n6\n7\n8\n9");
        screen(&mut view, 40, 5);

        hold(&mut view, &conn, (2, 4), (2, 6));
        assert!(view.drag_wait() <= DRAG_SCROLL);

        for _ in 0..3 {
            view.marking.drag.scrolled_at -= DRAG_SCROLL;
            view.scroll_drag();
            screen(&mut view, 40, 5);
        }

        let up = MouseEventKind::Up(MouseButton::Left);
        let after = mouse(&mut view, &conn, up, (2, 6));
        assert!(matches!(after, After::Copy(text) if text == "1\n2\n3\n4\n5"));
        assert_eq!(view.drag_wait(), Duration::MAX);
    }
}
