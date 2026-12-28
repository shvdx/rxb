use std::{
    io::{self, Write},
    mem,
    time::Duration,
};

use ratatui::{
    Frame,
    crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind},
    layout::Rect,
    style::Stylize,
    text::Line,
};

use super::{bytes::Bytes, line::Grid};
use crate::{
    Contents, Document,
    border::{Labels, border},
    help::{HEX_KEYS, draw_help, help_key},
    input::Input,
    notices::Notices,
    screen::{Go, Opened, Screen},
    sheet::REFRESH,
    view::PANE_MARGIN,
};

const HINTS: &[&str] = &["j/k", "^d/^u", "gg/G", "? help", "q quit"];
const HELP_HINTS: &[&str] = &["j/k", "esc close"];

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

            help: None,
            notices: Notices::default(),
        }
    }

    fn labels(&self) -> Labels<'_> {
        let (back, hints): (&[&str], _) = match self.help {
            Some(_) => (&[], HELP_HINTS),
            None if self.is_first => (&[], HINTS),
            None => (&["backspace back"], HINTS),
        };
        let size = size_text(self.bytes.count);

        Labels {
            name: &self.name,
            place: format!(" {}% ─ {size} ", self.percent_seen()),

            find: None,
            message: self.notices.message(),
            hints: [back, hints].concat(),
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
            _ => {}
        }

        Go::Nowhere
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
        let rows = self.bytes.count.div_ceil(per_row);
        let last_top = rows.saturating_sub(self.height()) * per_row;

        self.top = byte.min(last_top) / per_row * per_row;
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

        frame.render_widget(border(self.labels(), area.width.into()), area);
        self.draw_bytes(frame);

        if let Some(top) = &mut self.help {
            draw_help(frame, HEX_KEYS, top);
        }
    }

    fn handle(&mut self, event: Event) -> Go {
        match event {
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            Event::Mouse(mouse) if self.help.is_none() => match mouse.kind {
                MouseEventKind::ScrollDown => self.scroll(true, 1),
                MouseEventKind::ScrollUp => self.scroll(false, 1),
                _ => {}
            },
            _ => {}
        }

        Go::Nowhere
    }

    fn reload(&mut self) -> Go {
        let document = match Document::again(&self.input) {
            Ok(document) => document,
            Err(err) => {
                self.notices.say(format!("can't reload: {err}").red());
                return Go::Nowhere;
            }
        };

        let mut opened = match document.contents {
            Contents::Hex(bytes) => {
                let mut view = View::new(document.input, bytes);
                view.top = self.top;

                Opened::Hex(Box::new(view))
            }
            _ => Opened::new(document),
        };

        opened.arrive(self.is_first, self.area);
        opened.screen().notices().say("reloaded".green());

        Go::Again(opened)
    }

    fn wait(&self) -> Duration {
        REFRESH.min(self.notices.time_left())
    }

    fn take_news(&mut self) -> bool {
        self.notices.drop_old()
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

    use super::*;

    fn draw(view: &mut View, cols: u16, rows: u16) -> String {
        view.update(&mut Vec::new()).expect("updated");

        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| view.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn view_of(bytes: Vec<u8>, cols: u16, rows: u16) -> View {
        let mut view = View::new(Input::of_file("a.db".as_ref()), Bytes::of_pipe(bytes));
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
