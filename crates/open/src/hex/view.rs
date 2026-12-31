use std::{
    io::{self, Write},
    mem,
    time::Duration,
};

use ratatui::{
    Frame,
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    layout::{Position, Rect},
    style::{Style, Stylize},
    text::Line,
};
use text::{Drag, Pane, Released};

use super::{
    bytes::Bytes,
    line::{Grid, Side},
};
use crate::{
    Contents, Document,
    border::{Labels, border, place_cols},
    help::{HEX_KEYS, draw_help, help_key},
    input::Input,
    link::cols_of,
    notices::Notices,
    screen::{Go, Opened, Screen},
    sheet::REFRESH,
    view::PANE_MARGIN,
};

const HINTS: &[&str] = &["j/k", "^d/^u", "gg/G", "? help", "q quit"];
const HELP_HINTS: &[&str] = &["j/k", "esc close"];

const COPIED_MAX: usize = 1024 * 1024;
const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];

pub struct View {
    input: Input,
    name: String,

    bytes: Bytes,
    grid: Grid,
    shown: io::Result<Vec<u8>>,

    area: Rect,
    column: Rect,
    top: u64,

    pub is_first: bool,
    pending_g: bool,

    drag: Drag<u64>,
    side: Side,

    help: Option<usize>,
    notices: Notices,
}

impl View {
    pub fn new(input: Input, bytes: Bytes) -> View {
        View {
            name: input.name(),
            input,

            bytes,
            grid: Grid::default(),
            shown: Ok(Vec::new()),

            area: Rect::default(),
            column: Rect::default(),
            top: 0,

            is_first: true,
            pending_g: false,

            drag: Drag::default(),
            side: Side::default(),

            help: None,
            notices: Notices::default(),
        }
    }

    fn labels(&self, cols: usize) -> Labels<'_> {
        let (back, hints): (&[&str], _) = match self.help {
            Some(_) => (&[], HELP_HINTS),
            None if self.is_first => (&[], HINTS),
            None => (&["backspace back"], HINTS),
        };
        let hints = [back, hints].concat();

        Labels {
            name: &self.name,
            place: self.place(place_cols(&hints, cols)),

            find: None,
            message: self.notices.message(),
            hints,
        }
    }

    fn place(&self, cols: usize) -> String {
        let percent = self.percent_seen();
        let place = format!(" {percent}% ─ {} ", size_text(self.bytes.count));

        if text::text_cols(&place) <= cols {
            place
        } else {
            format!(" {percent}% ")
        }
    }

    fn percent_seen(&self) -> u64 {
        let seen = self.top + self.height() * self.per_row();
        let seen = u128::from(seen.min(self.bytes.count)) * 100;

        let percent = seen.checked_div(self.bytes.count.into()).unwrap_or(100);

        u64::try_from(percent).expect("at most 100")
    }

    fn draw_bytes(&self, frame: &mut Frame) {
        let note = match &self.shown {
            Ok(bytes) if !bytes.is_empty() => return self.draw_rows(frame, bytes),
            Ok(_) if self.bytes.count == 0 => "this file is empty".to_owned(),
            Ok(_) => "the file is shorter now, r reloads it".to_owned(),
            Err(err) => text::printable(&format!("can't read the file: {err}"), 0).into_owned(),
        };

        frame.render_widget(Line::styled(note, theme::muted()), self.column);
    }

    fn draw_rows(&self, frame: &mut Frame, bytes: &[u8]) {
        let rows = bytes.chunks(self.grid.per_row);
        let starts = (self.top..).step_by(self.grid.per_row);

        for ((row, start), area) in rows.zip(starts).zip(self.column.rows()) {
            frame.render_widget(self.grid.line(start, row), area);
            self.mark_selected(frame, start, row.len(), area);
        }
    }

    fn mark_selected(&self, frame: &mut Frame, start: u64, count: usize, area: Rect) {
        let Some(selection) = &self.drag.selection else {
            return;
        };

        let (first, last) = selection.ends();
        let nth = |byte: u64| usize::try_from(byte.saturating_sub(start)).unwrap_or(count);
        let bytes = nth(first).min(count)..nth(last + 1).min(count);

        if bytes.is_empty() {
            return;
        }

        let marked = Style::new().bg(theme::tints().select);

        for side in [Side::Numbers, Side::Letters] {
            let cols = self.grid.cols_of(side, &bytes);

            frame.buffer_mut().set_style(cols_of(area, &cols), marked);
        }
    }

    fn on_key(&mut self, key: KeyEvent) -> Go {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl && key.code == KeyCode::Char('c') {
            return Go::Quit;
        }

        if let Some(top) = self.help {
            self.help = help_key(key, top);
            return Go::Nowhere;
        }

        let after_g = mem::take(&mut self.pending_g);
        let half = (self.height() / 2).max(1);

        match key.code {
            KeyCode::Char('d') if is_ctrl => self.scroll(true, half),
            KeyCode::Char('u') if is_ctrl => self.scroll(false, half),
            _ if is_ctrl => {}

            KeyCode::Char('q') => return Go::Quit,
            KeyCode::Char('r') => return self.reload(),
            KeyCode::Backspace => return Go::Back,
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('e') => self.notices.say("bytes can't be edited here".red()),

            KeyCode::Char('j') | KeyCode::Down => self.scroll(true, 1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll(false, 1),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.go_to(0),
            KeyCode::Char('G') | KeyCode::End => self.go_to(u64::MAX),
            KeyCode::Esc => self.drag.selection = None,
            _ => {}
        }

        Go::Nowhere
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let pointer = Position::new(mouse.column, mouse.row);

        match mouse.kind {
            MouseEventKind::ScrollDown => self.scroll(true, 1),
            MouseEventKind::ScrollUp => self.scroll(false, 1),
            MouseEventKind::Down(MouseButton::Left) => self.press(pointer),
            MouseEventKind::Drag(MouseButton::Left) => self.drag_to(pointer),
            MouseEventKind::Up(MouseButton::Left) => {
                self.drag_to(pointer);

                if self.drag.release() == Released::Selected {
                    self.copy_selected();
                }
            }
            _ => {}
        }
    }

    fn press(&mut self, pointer: Position) {
        let col = pointer.x.saturating_sub(self.column.x);

        self.side = self.grid.side_at(col.into());
        self.drag.press(pointer, self.byte_at(pointer));
    }

    fn drag_to(&mut self, pointer: Position) {
        if self.drag.move_to(pointer) {
            self.select_to(pointer);
        }
    }

    fn select_to(&mut self, pointer: Position) {
        if let Some(byte) = self.byte_at(pointer) {
            self.drag.select_to(byte);
        }
    }

    fn byte_at(&self, pointer: Position) -> Option<u64> {
        let last = self.bytes.count.checked_sub(1)?;

        if pointer.y < self.column.top() {
            return Some(self.top.min(last));
        }

        let row = u64::from(pointer.y - self.column.top());

        if row >= self.height() {
            return Some((self.top + self.height() * self.per_row() - 1).min(last));
        }

        let col = pointer.x.saturating_sub(self.column.x);
        let nth = self.grid.byte_at(self.side, col.into());

        Some((self.top + row * self.per_row() + nth as u64).min(last))
    }

    fn copy_selected(&mut self) {
        match self.selected() {
            Ok(bytes) if bytes.is_empty() => {}
            Ok(bytes) => {
                let what = size_text(bytes.len() as u64);

                self.notices
                    .say_copied(text::copy(&self.side.text_of(&bytes), &what));
            }
            Err(err) => self.notices.say(format!("can't copy, {err}").red()),
        }
    }

    fn selected(&self) -> io::Result<Vec<u8>> {
        let Some(selection) = &self.drag.selection else {
            return Ok(Vec::new());
        };

        let (first, last) = selection.ends();
        let count = usize::try_from(last - first + 1).unwrap_or(usize::MAX);

        if count > COPIED_MAX {
            let most = size_text(COPIED_MAX as u64);

            return Err(io::Error::other(format!("{most} is the most at once")));
        }

        self.bytes.read_at(first, count)
    }

    fn pane(&self) -> Pane {
        Pane {
            area: self.column,
            can_go_up: self.top > 0,
            can_go_down: self.top < self.last_top(),
        }
    }

    fn scroll_drag(&mut self) -> bool {
        let Some(step) = self.drag.scroll(self.pane()) else {
            return false;
        };

        self.scroll(step.is_down, 1);
        self.select_to(step.pointer);

        true
    }

    fn scroll(&mut self, is_down: bool, row_count: u64) {
        let count = row_count * self.per_row();

        self.go_to(if is_down {
            self.top.saturating_add(count)
        } else {
            self.top.saturating_sub(count)
        });
    }

    fn go_to(&mut self, byte: u64) {
        let per_row = self.per_row();

        self.top = byte.min(self.last_top()) / per_row * per_row;
    }

    fn last_top(&self) -> u64 {
        let rows = self.bytes.count.div_ceil(self.per_row());

        rows.saturating_sub(self.height()) * self.per_row()
    }

    fn height(&self) -> u64 {
        u64::from(self.column.height).max(1)
    }

    fn per_row(&self) -> u64 {
        self.grid.per_row.max(1) as u64
    }
}

impl Screen for View {
    fn area(&self) -> Rect {
        self.area
    }

    fn resized(&mut self, cols: u16, rows: u16) {
        self.area = Rect::new(0, 0, cols, rows);
        self.column = self.area.inner(PANE_MARGIN);
        self.drag = Drag::default();

        self.grid = Grid::new(self.bytes.count, self.column.width.into());
        self.go_to(self.top);
    }

    fn update(&mut self, _: &mut dyn Write) -> io::Result<()> {
        let count = usize::from(self.column.height) * self.grid.per_row;
        self.shown = self.bytes.read_at(self.top, count);

        Ok(())
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let cols = area.width.into();

        frame.render_widget(border(self.labels(cols), cols), area);
        self.draw_bytes(frame);

        if let Some(top) = &mut self.help {
            draw_help(frame, HEX_KEYS, top);
        }
    }

    fn handle(&mut self, event: Event) -> Go {
        match event {
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            Event::Mouse(mouse) if self.help.is_none() => self.on_mouse(mouse),
            _ => {}
        }

        Go::Nowhere
    }

    fn reload(&mut self) -> Go {
        let Some(document) = Document::again(&self.input, &mut self.notices) else {
            return Go::Nowhere;
        };

        let opened = match document.contents {
            Contents::Hex(bytes) => {
                let mut view = View::new(document.input, bytes);
                view.top = self.top;

                Opened::Hex(Box::new(view))
            }
            _ => Opened::new(document),
        };

        opened.again(self.is_first, self.area)
    }

    fn wait(&self) -> Duration {
        REFRESH
            .min(self.notices.time_left())
            .min(self.drag.wait(self.pane()))
    }

    fn take_news(&mut self) -> bool {
        let has_news = self.notices.drop_old();

        self.scroll_drag() || has_news
    }

    fn notices(&mut self) -> &mut Notices {
        &mut self.notices
    }

    fn leave(&mut self, _: &mut dyn Write) -> io::Result<()> {
        Ok(())
    }
}

fn size_text(byte_count: u64) -> String {
    if byte_count < 1024 {
        return format!(
            "{byte_count} byte{}",
            if byte_count == 1 { "" } else { "s" }
        );
    }

    let mut size = byte_count as f64 / 1024.0;
    let mut unit = 0;

    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }

    format!("{size:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ratatui::{Terminal, backend::TestBackend};
    use text::DRAG_SCROLL;

    use super::*;

    fn draw(view: &mut View, cols: u16, rows: u16) -> String {
        view.update(&mut Vec::new()).expect("updated");

        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| view.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn view_of(bytes: Vec<u8>, cols: u16, rows: u16) -> View {
        let mut view = View::new(Input::of_file("a.db".as_ref()), Bytes::in_memory(bytes));
        view.resized(cols, rows);

        view
    }

    fn press(view: &mut View, keys: &str) -> u64 {
        for key in keys.chars() {
            assert!(matches!(
                view.on_key(KeyCode::Char(key).into()),
                Go::Nowhere
            ));
        }

        view.top
    }

    #[test]
    fn the_size_goes_before_the_hints_do() {
        let view = view_of(vec![0; 2048], 60, 5);

        assert_eq!(view.place(20), " 1% ─ 2.0 KB ");
        assert_eq!(view.place(12), " 1% ");
    }

    #[test]
    fn bytes_fill_the_pane() {
        let mut view = view_of((0..=255).collect(), 80, 6);
        let drawn = draw(&mut view, 80, 6);

        for shown in [
            "a.db",
            "00000030  30 31 32",
            "0123456789:;<=>?",
            "25% ─ 256 bytes",
        ] {
            assert!(drawn.contains(shown), "{drawn}");
        }

        press(&mut view, "?");
        assert!(draw(&mut view, 80, 24).contains("half a page down / up"));
    }

    #[test]
    fn moving_stays_inside_the_file() {
        let mut view = view_of(vec![7; 1000], 80, 12);

        assert_eq!(press(&mut view, "k"), 0);
        assert_eq!(press(&mut view, "jj"), 32);
        assert_eq!(press(&mut view, "G"), 53 * 16);
        assert_eq!(press(&mut view, "j"), 53 * 16);
        assert!(draw(&mut view, 80, 12).contains("100% ─ 1000 bytes"));
        assert_eq!(press(&mut view, "gg"), 0);

        press(&mut view, "jjj");
        view.resized(50, 12);
        assert_eq!((view.grid.per_row, view.top), (8, 48));

        view.resized(80, 200);
        assert_eq!(view.top, 0);
    }

    fn drag(view: &mut View, from: (u16, u16), to: (u16, u16)) -> String {
        view.press(from.into());
        view.drag_to(to.into());

        view.side.text_of(&view.selected().expect("bytes"))
    }

    #[test]
    fn dragging_selects_numbers_or_letters() {
        let bytes: Vec<u8> = (0x40..=0x7f).collect();
        let mut view = view_of(bytes, 80, 6);

        assert_eq!(drag(&mut view, (12, 1), (18, 1)), "40 41 42");
        assert_eq!(drag(&mut view, (18, 1), (13, 1)), "40 41 42");
        assert_eq!(drag(&mut view, (62, 1), (65, 1)), "@ABC");
        assert_eq!(drag(&mut view, (77, 1), (63, 2)), "OPQ");
        assert_eq!(drag(&mut view, (58, 1), (0, 2)), "4f 50");
        assert_eq!(drag(&mut view, (77, 4), (79, 5)), "·");
        assert_eq!(drag(&mut view, (12, 1), (12, 1)), "");

        drag(&mut view, (65, 1), (62, 2));
        view.update(&mut Vec::new()).expect("updated");

        let mut terminal = Terminal::new(TestBackend::new(80, 6)).expect("a test terminal");
        let drawn = terminal.draw(|frame| view.draw(frame)).expect("a frame");
        let select = theme::tints().select;
        let marked = |row: u16| -> String {
            let cells = (0..80).map(|col| &drawn.buffer[(col, row)]);
            let cells = cells.filter(|cell| cell.bg == select);

            cells.map(|cell| cell.symbol()).collect()
        };

        let first = "43 44 45 46 47  48 49 4a 4b 4c 4d 4e 4fCDEFGHIJKLMNO";
        assert_eq!(marked(1), first);
        assert_eq!(marked(2), "50P");
        assert_eq!(marked(3), "");

        view.on_key(KeyCode::Esc.into());
        assert_eq!(view.selected().expect("bytes"), b"");
    }

    #[test]
    fn dragging_scrolls_at_the_edges_and_has_a_limit() {
        let mut view = view_of(vec![1; 3_000_000], 80, 6);
        drag(&mut view, (12, 1), (12, 5));

        assert!(view.wait() <= DRAG_SCROLL);
        for _ in 0..3 {
            view.drag.scrolled_at -= DRAG_SCROLL;
            assert!(view.take_news());
        }

        assert_eq!(view.top, 48);
        assert_eq!(view.selected().expect("bytes").len(), 7 * 16);

        press(&mut view, "G");
        view.drag_to(Position::new(20, 3));
        let error = view.selected().expect_err("too much");
        assert_eq!(error.to_string(), "1.0 MB is the most at once");

        view.resized(80, 7);
        assert_eq!(view.drag.selection, None);

        let mut empty = view_of(Vec::new(), 80, 6);
        assert_eq!(drag(&mut empty, (12, 1), (30, 3)), "");
    }

    #[test]
    fn tiny_panes_and_empty_files_are_drawn() {
        for (cols, rows) in [(1, 1), (3, 3), (10, 4), (80, 1), (80, 24)] {
            for count in [0, 1, 500] {
                let mut view = view_of(vec![0; count], cols, rows);
                press(&mut view, "Gjkggj");
                draw(&mut view, cols, rows);
            }
        }

        assert!(draw(&mut view_of(Vec::new(), 80, 6), 80, 6).contains("this file is empty"));
    }

    #[test]
    fn a_file_that_gets_shorter_says_so_and_reloads() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.db");
        fs::write(&file, vec![0; 4000]).expect("a written file");

        let bytes = Bytes::of_file(&file).expect("a file");
        let mut view = View::new(Input::of_file(&file), bytes);
        view.resized(80, 12);
        press(&mut view, "G");

        fs::write(&file, b"\0\x01").expect("a shorter file");
        assert!(draw(&mut view, 80, 12).contains("the file is shorter now"));

        let Go::Again(Opened::Hex(mut view)) = view.reload() else {
            panic!("not reloaded");
        };
        assert!(draw(&mut view, 80, 12).contains("00000000  00 01 "));
    }

    #[test]
    fn sizes_are_short() {
        let sizes = [0, 1, 1023, 1024, 50_541_363, 1 << 40, u64::MAX].map(size_text);
        let expected = [
            "0 bytes",
            "1 byte",
            "1023 bytes",
            "1.0 KB",
            "48.2 MB",
            "1.0 TB",
            "16777216.0 TB",
        ];

        assert_eq!(sizes, expected);
    }
}
