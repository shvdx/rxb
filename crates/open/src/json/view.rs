use std::{
    io::{self, Write},
    mem,
    path::{Path, PathBuf},
    time::Duration,
};

use ratatui::{
    Frame,
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    layout::{Margin, Position, Rect},
    style::{Style, Stylize},
    text::Line,
};

use crate::{
    Contents, Document,
    border::{Labels, border},
    help::{Keys, draw_help, help_key},
    json::{
        line::line_of,
        rows::{Listing, Part, Row},
        tree::Tree,
    },
    notices::Notices,
    screen::{Go, Opened, Screen},
    sheet::REFRESH,
    view::{NOTHING, PANE_MARGIN, WHEEL_ROWS},
};

const HINTS: &[&str] = &[
    "j/k",
    "enter open/close",
    "h/l out/in",
    "e/c all",
    "? help",
    "q quit",
];
const HELP_HINTS: &[&str] = &["j/k", "esc close"];

const KEYS: &Keys = &[
    (
        "move",
        &[
            ("j / k", "one line down / up; the arrows too"),
            ("^d / ^u", "half a page down / up"),
            ("gg / G", "top / bottom"),
            ("] / [", "next / previous value of the same block"),
            ("backspace", "back to the file with the link"),
        ],
    ),
    (
        "open",
        &[
            ("enter", "open or close a block or a long string"),
            ("l / h", "open and go in / close or go out; the arrows too"),
            ("e / c", "open / close everything"),
        ],
    ),
    (
        "mouse",
        &[
            ("wheel", "scroll"),
            ("click", "go to a line, open or close it"),
        ],
    ),
    (
        "other",
        &[("r", "reload the file"), ("?", "this help"), ("q", "quit")],
    ),
];

pub struct View {
    file: PathBuf,
    name: String,
    tree: Tree,
    listing: Listing,

    area: Rect,
    column: Rect,
    is_laid_out: bool,

    top: usize,
    current: usize,

    pub is_first: bool,
    pending_g: bool,
    press: Option<Position>,

    help: Option<usize>,
    pub notices: Notices,
}

impl View {
    pub fn new(file: &Path, tree: Tree) -> View {
        let name = file.file_name().unwrap_or(file.as_os_str());
        let name = text::printable(&name.to_string_lossy(), 0).into_owned();
        let listing = Listing::new(&tree);

        View {
            file: file.to_owned(),
            name,
            tree,
            listing,

            area: Rect::default(),
            column: Rect::default(),
            is_laid_out: false,

            top: 0,
            current: 0,

            is_first: true,
            pending_g: false,
            press: None,

            help: None,
            notices: Notices::default(),
        }
    }

    fn height(&self) -> usize {
        usize::from(self.column.height).max(1)
    }

    fn cols(&self) -> usize {
        usize::from(self.column.width).max(1)
    }

    fn lay_out(&mut self) {
        self.column = self.area.inner(PANE_MARGIN);

        if !self.is_laid_out {
            self.listing.open_levels(&self.tree, self.height());
            self.is_laid_out = true;
        }

        self.list_again();
    }

    fn row(&self) -> Option<Row> {
        self.listing.rows.get(self.current).copied()
    }

    fn list_again(&mut self) {
        let row = self.row();
        let above = self.current.saturating_sub(self.top);

        self.listing.list(&self.tree, self.cols());

        let current = row.map_or(0, |row| self.listing.index_of(&self.tree, row));
        self.top = current.saturating_sub(above);
        self.go_to(current);
    }

    fn last_top(&self) -> usize {
        self.listing.rows.len().saturating_sub(self.height())
    }

    fn go_to(&mut self, row: usize) {
        self.current = row.min(self.listing.rows.len().saturating_sub(1));

        let first = (self.current + 1).saturating_sub(self.height());
        self.top = self.top.clamp(first, self.current).min(self.last_top());
    }

    fn go_to_node(&mut self, node: usize) {
        let row = self.listing.index_of(&self.tree, Row::start(node));

        self.go_to(row);
    }

    fn scroll(&mut self, is_down: bool, count: usize) {
        self.top = if is_down {
            (self.top + count).min(self.last_top())
        } else {
            self.top.saturating_sub(count)
        };

        let last = self.top + self.height().saturating_sub(1);
        self.go_to(self.current.clamp(self.top, last));
    }

    fn move_half(&mut self, is_down: bool) {
        let half = (self.height() / 2).max(1);

        if is_down {
            self.top = (self.top + half).min(self.last_top());
            self.go_to(self.current + half);
        } else {
            self.top = self.top.saturating_sub(half);
            self.go_to(self.current.saturating_sub(half));
        }
    }

    fn go_to_neighbor(&mut self, is_next: bool) {
        let Some(node) = self.row().map(Row::node) else {
            return;
        };

        let others = || self.tree.children(self.tree.parent(node));

        let found = if is_next {
            others().find(|&other| other > node)
        } else {
            others().take_while(|&other| other < node).last()
        };

        if let Some(found) = found {
            self.go_to_node(found);
        }
    }

    fn set_open(&mut self, node: usize, is_open: bool) {
        self.go_to_node(node);
        self.listing.set_open(&self.tree, node, is_open);
        self.list_again();
    }

    fn toggle(&mut self) {
        let Some(node) = self.row().map(Row::node) else {
            return;
        };

        if self.listing.is_open(&self.tree, node) {
            self.set_open(node, false);
        } else if self.listing.can_open(&self.tree, node) {
            self.set_open(node, true);
        }
    }

    fn go_in(&mut self) {
        let Some(row) = self.row().filter(|row| row.part == Part::Start) else {
            return;
        };
        let node = row.node();

        if self.listing.can_open(&self.tree, node) {
            self.set_open(node, true);
        }

        if self.tree.has_inside(node) {
            self.go_to(self.current + 1);
        }
    }

    fn go_out(&mut self) {
        let Some(node) = self.row().map(Row::node) else {
            return;
        };

        if self.listing.is_open(&self.tree, node) {
            self.set_open(node, false);
        } else if let Some(parent) = self.tree.parent(node) {
            self.go_to_node(parent);
        }
    }

    fn open_all(&mut self, is_open: bool) {
        if is_open {
            self.listing.open_all(&self.tree);
        } else {
            self.listing.close_all(&self.tree);
        }

        self.list_again();
    }

    fn labels(&self, cols: usize) -> Labels<'_> {
        let is_back = !self.is_first && self.help.is_none();
        let back: &[&str] = if is_back { &["backspace back"] } else { &[] };

        let hints = if self.help.is_some() {
            HELP_HINTS
        } else {
            HINTS
        };

        Labels {
            name: &self.name,
            place: self.place(cols / 2),

            find: None,
            message: self.notices.message(),
            hints: [back, hints].concat(),
        }
    }

    fn place(&self, cols: usize) -> String {
        let count = self.listing.rows.len();
        let seen = (self.top + self.height()).min(count);
        let percent = (seen * 100).checked_div(count).unwrap_or(100);

        let Some(row) = self.row() else {
            return format!(" {percent}% ");
        };

        let progress = format!(" {percent}% ─ ");
        let path = self.tree.path(row.node());
        let room = cols.saturating_sub(text::text_cols(&progress) + 1);

        format!("{progress}{} ", end_of(&path, room))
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

        if is_ctrl {
            match key.code {
                KeyCode::Char('d') => self.move_half(true),
                KeyCode::Char('u') => self.move_half(false),
                _ => {}
            }

            return Go::Nowhere;
        }

        match key.code {
            KeyCode::Char('q') => return Go::Quit,
            KeyCode::Char('r') => return self.reload(),
            KeyCode::Backspace => return Go::Back,
            KeyCode::Char('?') => self.help = Some(0),

            KeyCode::Char('j') | KeyCode::Down => self.go_to(self.current + 1),
            KeyCode::Char('k') | KeyCode::Up => self.go_to(self.current.saturating_sub(1)),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.go_to(0),
            KeyCode::Char('G') | KeyCode::End => self.go_to(usize::MAX),
            KeyCode::Char(']') => self.go_to_neighbor(true),
            KeyCode::Char('[') => self.go_to_neighbor(false),

            KeyCode::Enter => self.toggle(),
            KeyCode::Char('l') | KeyCode::Right => self.go_in(),
            KeyCode::Char('h') | KeyCode::Left => self.go_out(),
            KeyCode::Char('e') => self.open_all(true),
            KeyCode::Char('c') => self.open_all(false),
            _ => {}
        }

        Go::Nowhere
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let pointer = Position::new(mouse.column, mouse.row);

        match mouse.kind {
            MouseEventKind::ScrollDown => self.wheel(true),
            MouseEventKind::ScrollUp => self.wheel(false),
            MouseEventKind::Down(MouseButton::Left) if self.help.is_none() => {
                self.press = Some(pointer);
            }
            MouseEventKind::Up(MouseButton::Left) if self.press.take() == Some(pointer) => {
                self.click(pointer);
            }
            _ => {}
        }
    }

    fn wheel(&mut self, is_down: bool) {
        match (&mut self.help, is_down) {
            (Some(top), true) => *top += WHEEL_ROWS,
            (Some(top), false) => *top = top.saturating_sub(WHEEL_ROWS),
            (None, is_down) => self.scroll(is_down, WHEEL_ROWS),
        }
    }

    fn click(&mut self, pointer: Position) {
        if !self.column.contains(pointer) {
            return;
        }

        let row = self.top + usize::from(pointer.y - self.column.y);

        if row < self.listing.rows.len() {
            self.go_to(row);
            self.toggle();
        }
    }

    fn reload(&mut self) -> Go {
        let document = match Document::open(&self.file) {
            Ok(document) => document,
            Err(err) => {
                self.notices.say(format!("can't reload: {err}").red());
                return Go::Nowhere;
            }
        };

        let mut opened = match document.contents {
            Contents::Json(tree) => Opened::Json(Box::new(self.followed(tree))),
            Contents::Page { .. } => Opened::new(document),
        };

        opened.arrive(self.is_first, self.area);
        opened.screen().notices().say("reloaded".green());

        Go::Again(opened)
    }

    fn followed(&self, tree: Tree) -> View {
        let mut view = View::new(&self.file, tree);
        let moved = view.listing.follow(&view.tree, &self.tree, &self.listing);
        view.listing.list(&view.tree, self.cols());

        let mut node = self.row().map(Row::node);

        while let Some(at) = node {
            if let Some(new) = moved[at] {
                let row = Row {
                    node: new,
                    ..self.listing.rows[self.current]
                };
                view.current = view.listing.index_of(&view.tree, row);

                break;
            }

            node = self.tree.parent(at);
        }

        view.top = view.current.saturating_sub(self.current - self.top);
        view.is_laid_out = true;

        view
    }
}

impl Screen for View {
    fn area(&self) -> Rect {
        self.area
    }

    fn resized(&mut self, cols: u16, rows: u16) {
        self.area = Rect::new(0, 0, cols, rows);
        self.press = None;

        self.lay_out();
    }

    fn update(&mut self, _: &mut dyn Write) -> io::Result<()> {
        Ok(())
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let cols = area.width.into();
        frame.render_widget(border(self.labels(cols), cols), area);

        if self.listing.rows.is_empty() {
            let note = Line::styled(NOTHING, theme::muted());
            frame.render_widget(note, self.column);
        }

        let shown = self.listing.rows.iter().enumerate().skip(self.top);

        for ((index, row), line) in shown.zip(self.column.rows()) {
            let text = line_of(&self.tree, &self.listing, *row, self.cols());
            let buffer = frame.buffer_mut();
            buffer.set_line(line.x, line.y, &text, line.width);

            if index == self.current {
                let whole = Rect {
                    x: area.x,
                    width: area.width,
                    ..line
                };
                let select = Style::new().bg(theme::tints().select);

                buffer.set_style(whole.inner(Margin::new(1, 0)), select);
            }
        }

        if let Some(top) = &mut self.help {
            draw_help(frame, KEYS, top);
        }
    }

    fn handle(&mut self, event: Event) -> Go {
        match event {
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Mouse(mouse) => self.on_mouse(mouse),
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            _ => {}
        }

        Go::Nowhere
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

fn end_of(path: &str, cols: usize) -> String {
    if text::text_cols(path) <= cols {
        return path.to_owned();
    }

    let mut starts = path.char_indices().map(|(at, _)| at);
    let start = starts.find(|&at| text::text_cols(&path[at..]) < cols);

    start.map_or_else(String::new, |start| format!("…{}", &path[start..]))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    const SOURCE: &str = r#"{"a": [1, [2, 3]], "b": {}, "c": {"d": 4}, "e": "one two three four"}"#;

    fn view_of(source: &str, cols: u16, rows: u16) -> View {
        let tree = Tree::read(source.to_owned()).expect("valid JSON");
        let mut view = View::new("a.json".as_ref(), tree);
        view.resized(cols, rows);

        view
    }

    fn draw(screen: &mut dyn Screen, cols: u16, rows: u16) -> String {
        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| screen.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn press(view: &mut View, keys: &str) -> String {
        for key in keys.chars() {
            let code = match key {
                '\n' => KeyCode::Enter,
                key => KeyCode::Char(key),
            };
            assert!(matches!(view.on_key(code.into()), Go::Nowhere));
        }

        let row = view.row().expect("a row");
        let end = if row.part == Part::End { " end" } else { "" };

        view.tree.path(row.node()) + end
    }

    #[test]
    fn keys_go_through_the_file() {
        let mut view = view_of(SOURCE, 40, 40);

        assert_eq!(press(&mut view, "j"), ".a");
        assert_eq!(press(&mut view, "]"), ".b");
        assert_eq!(press(&mut view, "]]]]"), ".e");
        assert_eq!(press(&mut view, "["), ".c");
        assert_eq!(press(&mut view, "l"), ".c.d");
        assert_eq!(press(&mut view, "l"), ".c.d");
        assert_eq!(press(&mut view, "h"), ".c");
        assert_eq!(press(&mut view, "h"), ".c");
        assert_eq!(press(&mut view, "h"), ".");
        assert_eq!(press(&mut view, "G"), ". end");
        assert_eq!(press(&mut view, "\n"), ".");
        assert_eq!(view.listing.rows.len(), 1);
        assert_eq!(press(&mut view, "l"), ".a");
        assert_eq!(press(&mut view, "Gjgg"), ".");
    }

    #[test]
    fn everything_opens_and_closes_around_the_current_line() {
        let mut view = view_of(SOURCE, 40, 40);

        assert_eq!(press(&mut view, "jljl"), ".a[1][0]");
        assert_eq!(press(&mut view, "c"), ".a");
        assert_eq!(view.listing.rows.len(), 6);
        assert_eq!(press(&mut view, "e"), ".a");
        assert_eq!(view.listing.rows.len(), 14);
        assert_eq!(press(&mut view, "k]]]"), ".");
        assert_eq!(press(&mut view, "]G"), ". end");
    }

    #[test]
    fn a_click_opens_and_the_wheel_takes_the_line_along() {
        let mut view = view_of(SOURCE, 40, 8);
        assert!(draw(&mut view, 40, 8).contains("▶ \"a\": [ 2 items ],"));

        let mouse = |view: &mut View, kind, row| {
            view.on_mouse(MouseEvent {
                kind,
                column: 6,
                row,
                modifiers: KeyModifiers::NONE,
            });
        };
        let left = MouseButton::Left;

        mouse(&mut view, MouseEventKind::Down(left), 2);
        mouse(&mut view, MouseEventKind::Up(left), 3);
        assert_eq!(press(&mut view, ""), ".");

        mouse(&mut view, MouseEventKind::Down(left), 2);
        mouse(&mut view, MouseEventKind::Up(left), 2);
        assert_eq!(press(&mut view, ""), ".a");
        assert!(draw(&mut view, 40, 8).contains("▼ \"a\": ["));

        for _ in 0..50 {
            mouse(&mut view, MouseEventKind::ScrollDown, 2);
        }
        assert_eq!(view.top, view.last_top());
        assert_eq!(view.current, view.top);
        assert!(draw(&mut view, 40, 8).contains(" 100% ─ "));
    }

    #[test]
    fn a_reload_stays_at_the_same_value() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.json");
        let write = |source: &str| fs::write(&file, source).expect("a written file");

        write(SOURCE);
        let document = Document::open(&file).expect("a document");
        let Opened::Json(mut view) = Opened::new(document) else {
            panic!("a JSON screen");
        };
        view.resized(40, 40);
        assert_eq!(press(&mut view, "cej]]l"), ".c.d");

        write(r#"{"z": 1, "c": {"d": 5}, "a": [1]}"#);
        let Go::Again(Opened::Json(mut again)) = view.reload() else {
            panic!("the same screen");
        };
        assert_eq!(press(&mut again, ""), ".c.d");
        assert!(draw(again.as_mut(), 60, 20).contains("reloaded"));

        write("{\"z\": 1,\n  oops}");
        let Go::Again(mut broken) = again.reload() else {
            panic!("a page with the mistake");
        };
        let screen = draw(broken.screen(), 60, 20);
        assert!(screen.contains("line 2, column 3: a key in double quotes is missing here"));

        write("[1]");
        let after = broken
            .screen()
            .handle(Event::Key(KeyCode::Char('r').into()));
        assert!(matches!(after, Go::Again(Opened::Json(_))));
    }

    #[test]
    fn any_size_and_any_key_is_fine() {
        let mut state = 7_u32;
        let mut random = |count: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as usize % count
        };
        let keys: Vec<char> = "jk\n]][[lhecgG?".chars().collect();

        assert!(draw(&mut view_of("", 40, 4), 40, 4).contains(NOTHING));

        for source in [SOURCE, "", "// a", "1 2 [3, {}]", "[[[[[[1]]]]]] // b"] {
            let mut view = view_of(source, 40, 10);

            for _ in 0..3000 {
                let key = keys[random(keys.len())];
                let code = if key == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(key)
                };
                view.on_key(code.into());

                if random(9) == 0 {
                    let (cols, rows) = (1 + random(50) as u16, 1 + random(14) as u16);
                    view.resized(cols, rows);
                    draw(&mut view, cols, rows);
                }

                let rows = view.listing.rows.len();
                assert!(view.current < rows.max(1));
                assert!(view.top <= view.current);
            }
        }
    }
}
