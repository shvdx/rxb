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
use crate::row::{Piece, Row, Text, copied_text, marked_cols, pieces};

#[derive(Default)]
pub struct Sheet {
    area: Rect,
    top: usize,
    rows: Vec<Row>,
}

struct Marked<'a> {
    index: usize,
    row: &'a Row,
    text: &'a Text,
    shown: Range<usize>,
}

#[derive(Default)]
pub struct Marking {
    drag: Drag<Spot<usize>>,
    is_in_detail: bool,
    marked: Vec<String>,

    pub items: Vec<usize>,
    pub ids: Vec<String>,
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
        self.marking.is_in_detail = self.detail.area.contains(pointer);

        let sheet = self.marked_sheet();

        if sheet.area.contains(pointer) {
            let spot = sheet.spot_at(pointer);

            self.marking.is_held = true;
            self.marking.drag.press(pointer, spot);
        }
    }

    fn marked_sheet(&self) -> &Sheet {
        self.marking.sheet(&self.sheet, &self.detail)
    }

    fn drag_to(&mut self, pointer: Position) {
        if self.marking.drag.move_to(pointer) {
            self.select_to(pointer);
        }
    }

    fn select_to(&mut self, pointer: Position) {
        if let Some(spot) = self.marked_sheet().spot_at(pointer) {
            self.marking.drag.select_to(spot);
        }
    }

    fn release(&mut self) -> After {
        self.marking.is_held = false;

        if self.marking.drag.release() != Released::Selected {
            return After::Nothing;
        }

        let marked = self.marking.rows(self.marked_sheet());
        let pieces = pieces_of(&marked);
        let copied = copied_text(&pieces);

        if copied.trim().is_empty() {
            self.marking = Marking::default();
            return After::Nothing;
        }

        let tinted = marked.iter().filter(|row| row.cols(&pieces).is_some());
        let mut items: Vec<usize> = tinted.filter_map(|marked| marked.row.item).collect();
        items.dedup();

        self.marking.marked = marked.iter().map(|row| row.text.shown.clone()).collect();
        self.marking.ids = self.marked_tasks(&items);
        self.pick_marked(&items);
        self.marking.items = items;

        After::Copy(copied)
    }

    fn marked_tasks(&self, items: &[usize]) -> Vec<String> {
        let task_at = |item: &usize| match &self.page {
            Some(page) => page.sub_at(*item),
            None => self.tasks.get(*item),
        };
        let ids = items.iter().map(|item| Some(task_at(item)?.id.clone()));

        ids.collect::<Option<_>>().unwrap_or_default()
    }

    fn pick_marked(&mut self, items: &[usize]) {
        let last = if self.marking.is_upward() {
            items.first()
        } else {
            items.last()
        };

        let Some(&last) = last else {
            return;
        };

        match &mut self.page {
            None => self.pick(last),
            Some(page) => {
                let is_task = |item: &&usize| page.sub_at(**item).is_none();
                let on_task = items.iter().rfind(is_task);

                page.picked = on_task.copied().unwrap_or(last);
            }
        }
    }

    pub fn say_copied(&mut self, copied: io::Result<String>) {
        match copied {
            Ok(message) => self.said = Some(message),
            Err(err) => self.fail(format!("can't copy, {err}")),
        }
    }

    pub fn drag_wait(&self) -> Duration {
        self.marking.drag.wait(self.marked_sheet().pane())
    }

    pub fn scroll_drag(&mut self) {
        let pane = self.marked_sheet().pane();

        if let Some(step) = self.marking.drag.scroll(pane) {
            self.scroll(step.is_down);
            self.select_to(step.pointer);
        }
    }

    fn scroll(&mut self, is_down: bool) {
        if self.marking.is_in_detail {
            return;
        }

        let pane = self.sheet.pane();

        if is_down && pane.can_go_down {
            self.sheet.top += 1;
        } else if !is_down && pane.can_go_up {
            self.sheet.top -= 1;
        }

        match &mut self.page {
            Some(page) => page.top = self.sheet.top,
            None => self.top = self.sheet.top,
        }
    }

    pub fn draw_sheets(&mut self, frame: &mut Frame) {
        self.sheet.draw(frame);
        self.detail.draw(frame);

        let sheet = self.marking.sheet(&self.sheet, &self.detail);
        self.marking.draw(frame, sheet);
    }
}

impl Sheet {
    pub fn new(area: Rect, top: usize, rows: Vec<Row>) -> Sheet {
        Sheet { area, top, rows }
    }

    fn draw(&self, frame: &mut Frame) {
        let visible = self.rows.iter().skip(self.top).take(self.height());
        let lines: Vec<Line> = visible.map(|row| row.line.clone()).collect();

        frame.render_widget(Paragraph::new(lines), self.area);
    }

    fn height(&self) -> usize {
        self.area.height.into()
    }

    fn area_of(&self, row: usize) -> Option<Rect> {
        let nth = row.checked_sub(self.top)?;

        self.area.rows().nth(nth)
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

    fn sheet<'a>(&self, sheet: &'a Sheet, detail: &'a Sheet) -> &'a Sheet {
        if self.is_in_detail { detail } else { sheet }
    }

    fn is_upward(&self) -> bool {
        let selection = self.drag.selection.as_ref();

        selection.is_some_and(|selection| selection.head < selection.anchor)
    }

    fn draw(&mut self, frame: &mut Frame, sheet: &Sheet) {
        if !self.is_held && self.is_changed(sheet) {
            *self = Marking::default();
        }

        let marked = self.rows(sheet);
        let pieces = pieces_of(&marked);
        let tint = Style::new().bg(theme::tints().select);

        for row in marked {
            let area = sheet.area_of(row.index);

            if let Some((area, cols)) = area.zip(row.cols(&pieces)) {
                frame.buffer_mut().set_style(part_of(area, &cols), tint);
            }
        }
    }

    fn is_changed(&self, sheet: &Sheet) -> bool {
        let marked = self.rows(sheet).into_iter().map(|row| &row.text.shown);

        !marked.eq(&self.marked)
    }

    fn rows<'a>(&self, sheet: &'a Sheet) -> Vec<Marked<'a>> {
        let Some(selection) = &self.drag.selection else {
            return Vec::new();
        };

        let rows = sheet.rows.iter().enumerate();
        let marked = rows.filter_map(|(index, row)| {
            let text = row.text.as_ref()?;
            let shown = marked_bytes(selection, index, text)?;

            Some(Marked {
                index,
                row,
                text,
                shown,
            })
        });

        marked.collect()
    }
}

impl Marked<'_> {
    fn cols(&self, pieces: &[Piece]) -> Option<Range<usize>> {
        marked_cols(pieces, self.text, &self.shown)
    }
}

fn pieces_of<'a>(marked: &[Marked<'a>]) -> Vec<Piece<'a>> {
    pieces(marked.iter().map(|row| (row.text, row.shown.clone())))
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
    use ratatui::{Terminal, backend::TestBackend, crossterm::event::KeyModifiers};
    use text::DRAG_SCROLL;

    use super::*;
    use crate::{
        add_comment, add_sub,
        db::State,
        save_text,
        tests::conn_with,
        view::{
            draw::{draw, summary},
            keys::ONE_TASK,
            tests::{press, screen},
        },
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

    fn line_of(rows: &[String], text: &str) -> u16 {
        let index = rows.iter().position(|row| row.contains(text));

        index.unwrap_or_else(|| panic!("no {text} in {rows:#?}")) as u16 + 1
    }

    fn tinted(view: &mut View, size: (u16, u16)) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(size.0, size.1)).unwrap();
        terminal.draw(|frame| draw(frame, view)).unwrap();

        let tint = theme::tints().select;
        let buffer = terminal.backend().buffer();
        let rows = buffer.content().chunks(size.0.into()).map(|row| {
            let cells = row.iter().filter(|cell| cell.bg == tint);
            cells.map(|cell| cell.symbol()).collect::<String>()
        });

        rows.filter(|row| !row.is_empty()).collect()
    }

    #[test]
    fn a_page_is_copied_without_wraps_and_frames() {
        let conn = conn_with(&["Login"]);
        let notes = "fix **the** crash when it starts\n\n```\ncargo test\n    -q\n```";
        let mut view = page_with(&conn, notes);
        let rows = screen(&mut view, 20, 24);
        assert_eq!(rows[3..6], [" fix the crash when", " it starts", ""]);

        let end = (19, line_of(&rows, "-q") + 1);
        let text = drag(&mut view, &conn, (2, 4), end);
        assert_eq!(text, "fix the crash when it starts\n\ncargo test\n    -q");
        let expected = ["fix the crash when", "it starts", "cargo test", "    -q"];
        assert_eq!(tinted(&mut view, (22, 26)), expected);

        assert_eq!(drag(&mut view, &conn, (6, 5), (12, 4)), "ash when it st");
        assert_eq!(drag(&mut view, &conn, (2, 1), (4, 1)), "Log");
        assert_eq!(drag(&mut view, &conn, (3, 1), (3, 1)), "");
        assert_eq!(drag(&mut view, &conn, (0, 0), (9, 5)), "");
    }

    #[test]
    fn a_drag_goes_from_the_notes_into_a_comment() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "- a *note*");
        for _ in 0..2 {
            add_comment(&conn, "APP-1", "claude", "same `text`").unwrap();
        }
        view.reload(&conn);
        let rows = screen(&mut view, 40, 24);

        let same = line_of(&rows, "│ same");
        let text = drag(&mut view, &conn, (4, 4), (7, line_of(&rows, "│ one") + 1));
        assert!(text.starts_with("a note\n\nActivity 4\n"), "{text}");
        assert!(text.ends_with("claude · just now\none\ntwo"), "{text}");

        assert_eq!(drag(&mut view, &conn, (9, same), (30, same)), "text");
        assert_eq!(tinted(&mut view, (42, 26)), ["text"]);
        assert_eq!(view.page.as_ref().unwrap().picked, 3);
    }

    #[test]
    fn text_that_markdown_hides_is_shown_as_it_is() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "<!-- not yet -->");
        add_comment(&conn, "APP-1", "claude", "<!-- a -->\n<!-- b -->").unwrap();
        view.reload(&conn);
        let rows = screen(&mut view, 40, 24);
        assert_eq!(rows[3], " <!-- not yet -->");

        let row = line_of(&rows, "│ <!-- a -->");
        let text = drag(&mut view, &conn, (4, row), (30, row + 1));
        assert_eq!(text, "<!-- a -->\n<!-- b -->");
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

    #[test]
    fn list_rows_are_copied_as_id_and_title() {
        let conn = conn_with(&["Login", "A title that is too long", "Upload"]);
        add_sub(&conn, "APP-1", "Form", "", "me").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();
        let rows = screen(&mut view, 34, 10);
        assert!(rows[4].contains("A title th…"), "{rows:#?}");

        let text = drag(&mut view, &conn, (1, 3), (30, 6));
        let expected = "APP-1 Login\nAPP-4 Form\nAPP-2 A title that is too long\nAPP-3 Upload";
        assert_eq!(text, expected);
        assert_eq!(view.picked, 3);

        assert_eq!(drag(&mut view, &conn, (16, 4), (6, 4)), "APP-4 For");
        assert_eq!(view.picked, 1);
        assert_eq!(drag(&mut view, &conn, (1, 1), (30, 2)), "");
    }

    #[test]
    fn the_pane_below_the_list_is_its_own() {
        let conn = conn_with(&["Login", "Upload"]);
        save_text(&conn, "APP-1", "Login\n\n1\n2\n3\nfour\n5").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();
        let rows = screen(&mut view, 60, 16);
        assert_eq!(rows[15], " four …");

        assert_eq!(drag(&mut view, &conn, (2, 15), (20, 17)), "3\nfour");
        assert_eq!(drag(&mut view, &conn, (3, 11), (1, 2)), "Lo");
        assert_eq!(view.picked, 0);
    }

    #[test]
    fn a_drag_scrolls_the_list_and_ends_in_view() {
        let titles: Vec<String> = (1..=30).map(|n| format!("task {n}")).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let conn = conn_with(&titles);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();
        screen(&mut view, 40, 10);

        hold(&mut view, &conn, (4, 4), (30, 11));

        for _ in 0..12 {
            view.marking.drag.scrolled_at -= DRAG_SCROLL;
            view.scroll_drag();
            screen(&mut view, 40, 10);
        }

        let up = MouseEventKind::Up(MouseButton::Left);
        let After::Copy(text) = mouse(&mut view, &conn, up, (30, 11)) else {
            panic!("nothing was copied");
        };
        assert!(text.starts_with("APP-2 task 2\n"));
        assert!(text.ends_with("APP-20 task 20"), "{text}");

        let rows = screen(&mut view, 40, 10);
        assert!(rows[9].starts_with(" ▌ APP-20"), "{rows:#?}");
        assert!(view.marking.has_selection());
    }

    fn states(view: &View) -> Vec<(&str, State)> {
        let states = view.tasks.iter().map(|task| (task.id.as_str(), task.state));

        states.collect()
    }

    #[test]
    fn keys_move_every_marked_task() {
        let conn = conn_with(&["a", "b", "c", "d"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();
        screen(&mut view, 60, 14);

        drag(&mut view, &conn, (4, 3), (12, 5));
        press(&mut view, &conn, "J");
        assert_eq!(view.action_error.as_deref(), Some(ONE_TASK));

        press(&mut view, &conn, "t");
        assert_eq!(
            states(&view),
            [
                ("APP-1", State::Todo),
                ("APP-2", State::Todo),
                ("APP-3", State::Todo),
                ("APP-4", State::Backlog)
            ]
        );
        assert_eq!(summary(&view), "4 open · 0 closed · 3 tasks are todo");
        assert!(!view.marking.has_selection());

        screen(&mut view, 60, 14);
        drag(&mut view, &conn, (12, 5), (4, 4));
        press(&mut view, &conn, "c");
        assert_eq!(screen(&mut view, 60, 16)[12], " close 2 tasks as?");
        view.reload(&conn);
        press(&mut view, &conn, "j");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(summary(&view), "2 open · 2 closed · 2 tasks are canceled");

        view.on_key(&conn, KeyCode::Tab.into());
        screen(&mut view, 60, 14);
        drag(&mut view, &conn, (4, 3), (12, 4));
        press(&mut view, &conn, " ");
        assert_eq!(
            summary(&view),
            "4 open · 0 closed · 2 tasks are in progress"
        );
    }

    #[test]
    fn a_failed_move_leaves_the_others_moved() {
        let conn = conn_with(&["a", "b", "c"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();
        screen(&mut view, 60, 14);

        drag(&mut view, &conn, (4, 3), (12, 5));
        conn.execute_batch("UPDATE task SET deleted_at = 1 WHERE num = 2;")
            .unwrap();
        press(&mut view, &conn, "s");

        assert_eq!(
            states(&view),
            [("APP-1", State::Progress), ("APP-3", State::Progress)]
        );
        assert_eq!(view.said.as_deref(), Some("2 tasks are in progress"));
        assert!(view.action_error.as_ref().unwrap().contains("APP-2"));
    }

    #[test]
    fn marked_sub_issues_move_without_their_parent() {
        let conn = conn_with(&["Login"]);
        for title in ["Form", "Token", "Logout"] {
            add_sub(&conn, "APP-1", title, "", "me").unwrap();
        }
        let mut view = page_with(&conn, "note");
        let rows = screen(&mut view, 60, 20);
        let head = rows.iter().position(|row| row.starts_with(" Sub-issues"));
        let head = head.unwrap() as u16 + 1;

        let text = drag(&mut view, &conn, (2, head), (40, head + 2));
        assert_eq!(
            text,
            "Sub-issues 0/3\nAPP-2 backlog Form\nAPP-3 backlog Token"
        );
        press(&mut view, &conn, "m");
        assert_eq!(view.action_error.as_deref(), Some(ONE_TASK));

        press(&mut view, &conn, " ");
        let page = view.page.as_ref().unwrap();
        let closed = page.subs.iter().filter(|sub| sub.state.is_closed());
        assert_eq!(closed.count(), 2);
        assert_eq!(page.task.state, State::Backlog);
        assert!(summary(&view).ends_with(" · 2 tasks are done"));

        screen(&mut view, 60, 20);
        drag(&mut view, &conn, (2, 4), (40, head + 2));
        press(&mut view, &conn, "s");
        let page = view.page.as_ref().unwrap();
        assert_eq!(page.task.state, State::Progress);
        assert_eq!(page.subs[0].state, State::Backlog);
    }

    #[test]
    fn several_marked_comments_are_not_deleted() {
        let conn = conn_with(&["Login"]);
        let mut view = page_with(&conn, "");
        add_comment(&conn, "APP-1", "claude", "three").unwrap();
        view.reload(&conn);
        let rows = screen(&mut view, 40, 20);
        let row = rows.iter().position(|row| row == " │ one").unwrap() as u16 + 1;

        drag(&mut view, &conn, (4, row), (6, row + 4));
        press(&mut view, &conn, "dd");
        assert!(matches!(view.mode, Mode::List));
        assert_eq!(view.page.as_ref().unwrap().activity.len(), 3);
    }
}
