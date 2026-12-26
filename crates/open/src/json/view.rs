use std::{
    io::{self, Write},
    mem,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    buffer::Buffer,
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    layout::{Position, Rect},
    style::{Style, Stylize},
    text::Line,
};

use crate::{
    Contents, Document,
    border::{Labels, border},
    find::matches,
    help::{Keys, draw_help, help_key},
    input::Input,
    json::{
        line::Painter,
        rows::{Listing, Opened as OpenedRows, Part, Row},
        search::{Search, What},
        select::{Selection, Spot, address_at},
        tree::Tree,
    },
    link::cols_of,
    notices::Notices,
    screen::{Go, Opened, Screen},
    sheet::REFRESH,
    view::{DRAG_SCROLL, NOTHING, PANE_MARGIN, WHEEL_ROWS, lines_in},
};

const HINTS: &[&str] = &[
    "j/k",
    "enter open/close",
    "h/l out/in",
    "y copy",
    "/ find",
    "? help",
    "q quit",
];
const FOUND_HINTS: &[&str] = &["j/k", "n/N match", "esc clear", "? help", "q quit"];
const TYPING_HINTS: &[&str] = &["enter keep", "esc cancel"];
const PATH_HINTS: &[&str] = &["tab complete", "enter keep", "esc cancel"];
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
        "find",
        &[
            (
                "/",
                "find in keys and values; a capital letter makes it exact",
            ),
            ("enter", "keep the search"),
            (".", "go to a path like .files[0]; .items[].name finds all"),
            ("tab", "complete the key while typing a path"),
            ("n / N", "next / previous match"),
            ("esc", "clear the search"),
        ],
    ),
    (
        "copy",
        &[
            ("y", "copy the value, a string without its quotes"),
            ("Y", "copy the path"),
        ],
    ),
    (
        "mouse",
        &[
            ("wheel", "scroll"),
            ("click", "go to a line, open or close it"),
            ("ctrl click", "open an address"),
            ("drag", "select text and copy it"),
            ("shift drag", "select like the terminal does"),
        ],
    ),
    (
        "other",
        &[("r", "reload the file"), ("?", "this help"), ("q", "quit")],
    ),
];

pub struct View {
    input: Input,
    name: String,
    tree: Tree,
    listing: Listing,

    area: Rect,
    column: Rect,
    is_laid_out: bool,
    start: Option<String>,

    top: usize,
    current: usize,

    pub is_first: bool,
    pending_g: bool,
    press: Option<Press>,

    search: Search,
    before: Option<Before>,
    selection: Option<Selection>,

    help: Option<usize>,
    pub notices: Notices,
}

enum After {
    Nothing,
    Copy { text: String, what: String },
    Go(Go),
}

struct Press {
    pointer: Position,
    moved_to: Position,

    spot: Spot,
    scrolled_at: Instant,
}

struct Before {
    row: Option<Row>,
    above: usize,

    opened: OpenedRows,
    search: Search,
}

impl View {
    pub fn new(input: Input, tree: Tree, start: Option<String>) -> View {
        let listing = Listing::new(&tree);

        View {
            name: input.name(),
            input,
            tree,
            listing,

            area: Rect::default(),
            column: Rect::default(),
            is_laid_out: false,
            start,

            top: 0,
            current: 0,

            is_first: true,
            pending_g: false,
            press: None,

            search: Search::default(),
            before: None,
            selection: None,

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

        if let Some(path) = self.start.take() {
            self.start_at(path);
        }
    }

    fn start_at(&mut self, path: String) {
        self.search = Search::of_path(path);
        self.search.run(&self.tree);

        if let Some(node) = self.search.at_or_after(0) {
            self.show_match(node);
        }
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

    fn value_to_copy(&self) -> After {
        self.row().map_or(After::Nothing, |row| After::Copy {
            text: self.tree.text(row.node()).into_owned(),
            what: self.tree.path(row.node()),
        })
    }

    fn path_to_copy(&self) -> After {
        self.row().map_or(After::Nothing, |row| {
            let text = self.tree.path(row.node());
            let what = format!("the path {text}");

            After::Copy { text, what }
        })
    }

    fn painter(&self) -> Painter<'_> {
        Painter {
            tree: &self.tree,
            listing: &self.listing,

            cols: self.cols(),
            query: self.search.marked(),
        }
    }

    fn start_path(&mut self) {
        self.start_search();

        self.search = Search::of_path(".".to_owned());
        self.search.is_typing = true;
    }

    fn start_search(&mut self) {
        self.before = Some(Before {
            row: self.row(),
            above: self.current - self.top,

            opened: self.listing.opened.clone(),
            search: mem::take(&mut self.search),
        });
        self.search.is_typing = true;
    }

    fn search_typed(&mut self) {
        self.return_to_before();
        self.search.run(&self.tree);

        let node = self.row().map_or(0, Row::node);

        if let Some(found) = self.search.at_or_after(node) {
            self.show_match(found);
        }
    }

    fn return_to_before(&mut self) {
        let Some(Before {
            row: Some(row),
            above,
            opened,
            ..
        }) = &self.before
        else {
            return;
        };
        let (row, above) = (*row, *above);

        self.listing.opened.clone_from(opened);
        self.listing.list(&self.tree, self.cols());

        self.current = self.listing.index_of(&self.tree, row);
        self.top = self.current.saturating_sub(above);
        self.go_to(self.current);
    }

    fn cancel_search(&mut self) {
        self.return_to_before();

        if let Some(before) = self.before.take() {
            self.search = before.search;
        }
    }

    fn complete(&mut self) {
        let query = self.search.query.clone();
        self.search.complete(&self.tree);

        if self.search.query != query {
            self.search_typed();
        }
    }

    fn erase(&mut self) {
        if self.search.query.pop().is_some() {
            self.search_typed();
        } else {
            self.cancel_search();
        }
    }

    fn go_to_match(&mut self, is_next: bool) {
        let Some(row) = self.row() else {
            return;
        };

        let found = if is_next {
            self.search.next(&self.tree, row)
        } else {
            self.search.previous(&self.tree, row)
        };

        if let Some(found) = found {
            self.show_match(found);
        }
    }

    fn show_match(&mut self, node: usize) {
        if self.listing.open_around(&self.tree, node) {
            self.list_again();
        }

        self.search.show(&self.tree, node);

        let shown = self.top..self.top + self.height();
        let row = self
            .listing
            .index_of(&self.tree, Row::showing(&self.tree, node));

        if !shown.contains(&row) {
            self.top = row.saturating_sub(self.height() / 3);
        }

        self.go_to(row);

        if self.search.what == What::Text {
            self.show_hidden_text(node);
        }
    }

    fn show_hidden_text(&mut self, node: usize) {
        let has_match = |view: &View, row: Row| {
            let line = view.painter().line(row, false).to_string();

            !matches(&line, view.search.marked()).is_empty()
        };

        let start = Row::start(node);

        if has_match(self, start) || !self.listing.can_open(&self.tree, node) {
            return;
        }

        self.set_open(node, true);

        let texts = self.listing.rows[self.current..].iter();
        let mut texts = texts.take_while(|row| row.node() == node);

        if let Some(nth) = texts.position(|row| has_match(self, *row)) {
            self.go_to(self.current + nth);
        }
    }

    fn typing_key(&mut self, key: KeyEvent) {
        let is_alt = key.modifiers.contains(KeyModifiers::ALT);
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL) && !is_alt;

        match key.code {
            KeyCode::Tab => self.complete(),
            KeyCode::Enter => {
                self.complete();
                self.search.is_typing = false;
                self.before = None;
            }
            KeyCode::Esc => self.cancel_search(),
            KeyCode::Backspace => self.erase(),
            KeyCode::Char('h') if is_ctrl => self.erase(),
            KeyCode::Char(letter) if !is_ctrl => {
                self.search.add(letter.encode_utf8(&mut [0; 4]));
                self.search_typed();
            }
            _ => {}
        }
    }

    fn labels(&self, cols: usize) -> Labels<'_> {
        let is_busy = self.help.is_some() || self.search.is_typing;
        let is_back = !self.is_first && !is_busy;
        let back: &[&str] = if is_back { &["backspace back"] } else { &[] };

        let hints = if self.help.is_some() {
            HELP_HINTS
        } else if self.search.is_typing && self.search.what == What::Path {
            PATH_HINTS
        } else if self.search.is_typing {
            TYPING_HINTS
        } else if !self.search.query.is_empty() {
            FOUND_HINTS
        } else {
            HINTS
        };

        Labels {
            name: &self.name,
            place: self.place(cols / 2),

            find: self
                .search
                .title(&self.tree, self.row(), cols.saturating_sub(2)),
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

    fn on_event(&mut self, event: Event) -> After {
        match event {
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Mouse(mouse) => return self.on_mouse(mouse),
            Event::Paste(text) if self.search.is_typing => {
                self.search.add(text.trim());
                self.search_typed();
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            _ => {}
        }

        After::Nothing
    }

    fn on_key(&mut self, key: KeyEvent) -> After {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl && key.code == KeyCode::Char('c') {
            return After::Go(Go::Quit);
        }

        if self.search.is_typing {
            self.typing_key(key);
            return After::Nothing;
        }

        if let Some(top) = self.help {
            self.help = help_key(key, top);
            return After::Nothing;
        }

        self.navigate(key)
    }

    fn navigate(&mut self, key: KeyEvent) -> After {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let after_g = mem::take(&mut self.pending_g);

        if is_ctrl {
            match key.code {
                KeyCode::Char('d') => self.move_half(true),
                KeyCode::Char('u') => self.move_half(false),
                _ => {}
            }

            return After::Nothing;
        }

        match key.code {
            KeyCode::Char('q') => return After::Go(Go::Quit),
            KeyCode::Char('r') => return After::Go(self.reload()),
            KeyCode::Backspace => return After::Go(Go::Back),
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

            KeyCode::Char('/') => self.start_search(),
            KeyCode::Char('.') => self.start_path(),
            KeyCode::Char('n') => self.go_to_match(true),
            KeyCode::Char('N') => self.go_to_match(false),
            KeyCode::Char('y') => return self.value_to_copy(),
            KeyCode::Char('Y') => return self.path_to_copy(),
            KeyCode::Esc if self.selection.is_some() => self.selection = None,
            KeyCode::Esc => self.search = Search::default(),
            _ => {}
        }

        After::Nothing
    }

    fn on_mouse(&mut self, mouse: MouseEvent) -> After {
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

    fn drag_wait(&self) -> Duration {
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

    fn scroll_drag(&mut self) -> bool {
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

    fn wheel(&mut self, is_down: bool) {
        match (&mut self.help, is_down) {
            (Some(top), true) => *top += WHEEL_ROWS,
            (Some(top), false) => *top = top.saturating_sub(WHEEL_ROWS),
            (None, is_down) => self.scroll(is_down, WHEEL_ROWS),
        }
    }

    fn draw_row(&self, buffer: &mut Buffer, index: usize, line: Rect) {
        let Some(row) = self.listing.rows.get(index) else {
            return;
        };

        let is_current = index == self.current;
        let text = self.painter().line(*row, is_current);
        let marked = Style::new().bg(theme::tints().select);

        if is_current && self.selection.is_none() {
            let around = Rect {
                x: line.x - 1,
                width: line.width + 2,
                ..line
            };

            buffer.set_style(around, marked);
        }

        buffer.set_line(line.x, line.y, &text, line.width);

        let selection = self.selection.as_ref();

        if let Some(cols) = selection.and_then(|it| it.cols(index, text.width())) {
            buffer.set_style(cols_of(line, &cols), marked);
        }
    }

    fn click(&mut self, pointer: Position) {
        if let Some(row) = self.row_at(pointer) {
            self.go_to(row);
            self.toggle();
        }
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
            Contents::Json(tree) => Opened::Json(Box::new(self.followed(tree))),
            Contents::Page { .. } => Opened::new(document),
        };

        opened.arrive(self.is_first, self.area);
        opened.screen().notices().say("reloaded".green());

        Go::Again(opened)
    }

    fn followed(&mut self, tree: Tree) -> View {
        let mut view = View::new(self.input.clone(), tree, None);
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

        view.search = mem::take(&mut self.search);
        view.search.run(&view.tree);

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
        self.selection = None;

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

        for (nth, line) in self.column.rows().enumerate() {
            self.draw_row(frame.buffer_mut(), self.top + nth, line);
        }

        if let Some(top) = &mut self.help {
            draw_help(frame, KEYS, top);
        }
    }

    fn handle(&mut self, event: Event) -> Go {
        match self.on_event(event) {
            After::Nothing => {}
            After::Copy { text, what } => self.notices.say_copied(text::copy(&text, &what)),
            After::Go(go) => return go,
        }

        Go::Nowhere
    }

    fn wait(&self) -> Duration {
        REFRESH.min(self.notices.time_left()).min(self.drag_wait())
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
        let mut view = View::new(Input::of_file("a.json".as_ref()), tree, None);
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
            assert!(matches!(view.on_key(code.into()), After::Nothing));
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
            })
        };
        let left = MouseButton::Left;

        mouse(&mut view, MouseEventKind::Down(left), 2);
        let after = mouse(&mut view, MouseEventKind::Up(left), 3);
        assert!(matches!(after, After::Copy { what, .. } if what == "2 lines"));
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
    fn finding_opens_what_hides_a_match_and_esc_closes_it() {
        let source = r#"{"a": {"b": {"needle": 1}}, "c": "one two three four needle",
                         "d": 2 // needle
                        }"#;
        let mut view = view_of(source, 30, 7);
        let key = |view: &mut View, code: KeyCode| {
            view.on_key(code.into());
            press(view, "")
        };

        press(&mut view, "c");
        assert_eq!(view.listing.rows.len(), 5);

        assert_eq!(press(&mut view, "/"), ".");
        for letter in "needle".chars() {
            key(&mut view, KeyCode::Char(letter));
        }
        assert_eq!(press_path(&view), ".a.b.needle");
        assert!(draw(&mut view, 30, 7).contains("/needle▏  1/3"));

        assert_eq!(key(&mut view, KeyCode::Esc), ".");
        assert_eq!(view.listing.rows.len(), 5);

        press(&mut view, "/");
        view.handle(Event::Paste("needle\n".to_owned()));
        assert_eq!(key(&mut view, KeyCode::Enter), ".a.b.needle");

        assert_eq!(press(&mut view, "n"), ".c");
        let row = view.row().expect("a row");
        assert!(view.listing.text(row).expect("text").contains("needle"));

        assert_eq!(press(&mut view, "n"), ".d");
        assert!(draw(&mut view, 30, 7).contains("/needle  3/3"));
        assert_eq!(press(&mut view, "n"), ".a.b.needle");
        assert_eq!(press(&mut view, "NN"), ".c");

        assert_eq!(key(&mut view, KeyCode::Esc), ".c");
        assert!(!draw(&mut view, 30, 7).contains("/needle"));
        assert_eq!(press(&mut view, "/x"), ".c");
    }

    fn press_path(view: &View) -> String {
        view.tree.path(view.row().expect("a row").node())
    }

    #[test]
    fn a_path_is_followed_while_it_is_typed() {
        let mut view = view_of(SOURCE, 60, 20);
        press(&mut view, "c");

        assert_eq!(press(&mut view, ".c"), ".c");
        assert!(draw(&mut view, 60, 20).contains(" .c▏  1/1 "));
        assert_eq!(press(&mut view, ".d"), ".c.d");

        view.on_key(KeyCode::Esc.into());
        assert_eq!(press(&mut view, ""), ".");
        assert_eq!(view.listing.rows.len(), 6);

        let source = r#"[{"name": 1, "x y": 2}, {"name": 3}]"#;
        let mut view = view_of(source, 60, 20);
        assert_eq!(press(&mut view, ".[].na"), ".[0].name");
        view.on_key(KeyCode::Tab.into());
        assert_eq!(view.search.query, ".[].name");
        assert_eq!(press(&mut view, "\nn"), ".[1].name");
        assert_eq!(press(&mut view, "n"), ".[0].name");

        assert_eq!(press(&mut view, ".[0].x\n"), r#".[0]["x y"]"#);
        assert_eq!(view.search.query, r#".[0]["x y"]"#);
        assert_eq!(press(&mut view, ".[7]\n"), r#".[0]["x y"]"#);
        assert!(draw(&mut view, 60, 20).contains("no match"));
    }

    #[test]
    fn dragging_marks_and_scrolls_at_the_edges() {
        let numbers: Vec<String> = (0..30).map(|nth| nth.to_string()).collect();
        let mut view = view_of(&format!("[{}]", numbers.join(",")), 30, 8);
        let drag = |view: &mut View, kind, column, row| {
            view.on_mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
        };
        let selected = |view: &View| {
            let selection = view.selection.as_ref();
            selection.map(|it| it.text(&view.painter(), &view.listing.rows))
        };
        let left = MouseButton::Left;

        drag(&mut view, MouseEventKind::Down(left), 6, 2);
        assert_eq!(selected(&view), None);
        drag(&mut view, MouseEventKind::Drag(left), 6, 3);
        assert_eq!(selected(&view).as_deref(), Some("0,\n    1"));

        drag(&mut view, MouseEventKind::Drag(left), 6, 7);
        assert!(view.drag_wait() <= DRAG_SCROLL);

        for _ in 0..100 {
            view.press.as_mut().expect("a press").scrolled_at -= DRAG_SCROLL;
            view.take_news();
            draw(&mut view, 30, 8);
        }

        assert_eq!(view.top, view.last_top());
        assert_eq!(view.drag_wait(), Duration::MAX);
        assert!(selected(&view).is_some_and(|text| text.ends_with("29\n  ]")));

        view.on_key(KeyCode::Esc.into());
        assert_eq!(selected(&view), None);
    }

    #[test]
    fn values_and_paths_are_copied() {
        let mut view = view_of(r#"{"a": "b\u00e9\n", "c": [1,  2]}"#, 40, 40);
        let copied = |view: &mut View, key| match view.on_key(KeyCode::Char(key).into()) {
            After::Copy { text, what } => (text, what),
            _ => panic!("something to copy"),
        };
        let both = |text: &str, what: &str| (text.to_owned(), what.to_owned());

        press(&mut view, "j");
        assert_eq!(copied(&mut view, 'y'), both("b\u{e9}\n", ".a"));
        assert_eq!(copied(&mut view, 'Y'), both(".a", "the path .a"));

        press(&mut view, "j");
        assert_eq!(copied(&mut view, 'y'), both("[1,  2]", ".c"));
    }

    #[test]
    fn a_reload_stays_at_the_same_value() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.json");
        let write = |source: &str| fs::write(&file, source).expect("a written file");

        write(SOURCE);
        let document = Document::open(Input::of_file(&file)).expect("a document");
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
        let keys: Vec<char> = "jk\n]][[lhecgG?/nN1\"yY.d".chars().collect();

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
