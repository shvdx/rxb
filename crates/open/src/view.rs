use std::{
    io::{self, Write},
    iter, mem,
    path::Path,
    sync::Arc,
    time::Duration,
};

use ratatui::{
    Frame,
    buffer::Buffer,
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
        MouseEventKind,
    },
    layout::{Constraint, Margin, Position, Rect},
    style::{Style, Stylize},
    text::Line,
};
use text::{Drag, Pane, Released};

use crate::{
    Contents, Document,
    border::{Labels, border, with_edit},
    find::Find,
    folds::Folds,
    help::{PAGE_KEYS, draw_help, help_key},
    img::album::{Album, can_show_pictures},
    input::Input,
    link::{Target, cols_of, draw_address, file_in, target_of},
    markdown::frame::{COPIED, COPY, draw_frame, is_on_button},
    notices::Notices,
    outline::Outline,
    page::{Block, Shape},
    rows::{Place, Row},
    screen::{Go, Opened, Screen},
    select::{Spot, address_at, selected_cols, selected_text, spot_at},
    sheet::Sheet,
};

const JUMPS_MAX: usize = 100;

pub const WHEEL_ROWS: usize = 1;

pub const NOTHING: &str = "this file has no text to show";
pub const PANE_MARGIN: Margin = Margin::new(2, 1);
pub const TEXT_COLS_MAX: u16 = 100;

const HINTS: &[&str] = &["j/k", "^d/^u", "gg/G", "/ find", "? help", "q quit"];
const HEADING_HINTS: &[&str] = &[
    "j/k",
    "]/[ heading",
    "t contents",
    "/ find",
    "? help",
    "q quit",
];

const CONTENTS_HINTS: &[&str] = &["enter go", "esc close", "j/k", "? help", "q quit"];
const STRIP_HINTS: &[&str] = &["j/k", "h/l sideways", "/ find", "? help", "q quit"];
const PICTURE_HINTS: &[&str] = &["? help", "q quit"];

const FOUND_HINTS: &[&str] = &["j/k", "n/N match", "esc clear", "? help", "q quit"];
const HELP_HINTS: &[&str] = &["j/k", "esc close"];
const TYPING_HINTS: &[&str] = &["enter keep", "esc cancel"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum After {
    Nothing,
    Copy(usize),
    CopySelected,
    Follow(Arc<Target>),
    Back,
    Edit,
    Reload,
    Quit,
}

pub struct View {
    input: Input,
    name: String,
    is_editable: bool,
    shape: Shape,

    sheet: Sheet,
    outline: Outline,

    area: Rect,
    pane: Rect,
    column: Rect,
    pending_g: bool,

    find: Find,
    before: Option<Before>,
    jumps: Vec<Place>,
    pub is_first: bool,

    help: Option<usize>,
    notices: Notices,

    drag: Drag<Spot>,
}

struct Before {
    find: Find,
    place: Place,
    folds: Folds,
}

impl View {
    pub fn of(input: Input, blocks: Vec<Block>, shape: Shape) -> View {
        let album = Album::new(can_show_pictures());
        let outline = Outline::new(&blocks);
        let sheet = Sheet::new(blocks, input.folder(), album);

        View {
            name: input.name(),
            is_editable: input.editable().is_ok(),
            input,
            ..View::new("", sheet, outline, shape)
        }
    }

    fn new(name: &str, sheet: Sheet, outline: Outline, shape: Shape) -> View {
        View {
            input: Input::default(),
            name: name.to_owned(),
            is_editable: false,
            shape,
            sheet,
            outline,

            area: Rect::default(),
            pane: Rect::default(),
            column: Rect::default(),
            pending_g: false,

            find: Find::default(),
            before: None,
            jumps: Vec::new(),
            is_first: true,

            help: None,
            notices: Notices::default(),

            drag: Drag::default(),
        }
    }

    fn draw_links(&self, buffer: &mut Buffer, column: Rect, covered: Rect) {
        for (index, line) in self.shown_rows(column) {
            for link in &self.sheet.rows[index].links {
                if let Target::Web(address) = link.target.as_ref() {
                    draw_address(buffer, link.area(line), address, covered);
                }
            }
        }
    }

    fn draw_text(&self, buffer: &mut Buffer, column: Rect) {
        for (index, area) in self.shown_rows(column) {
            let row = &self.sheet.rows[index];
            let line = row.seen_of(self.find.painted(index, row));
            buffer.set_line(area.x, area.y, &line, area.width);

            let is_copied = self.notices.copied() == Some(row.block);

            draw_frame(buffer, row, area, if is_copied { COPIED } else { COPY });
        }
    }

    fn draw_selection(&self, buffer: &mut Buffer, column: Rect) {
        let Some(selection) = &self.drag.selection else {
            return;
        };

        let select = theme::tints().select;

        for (index, line) in self.shown_rows(column) {
            if let Some(cols) = selected_cols(&self.sheet.rows, selection, index) {
                buffer.set_style(cols_of(line, &cols), Style::new().bg(select));
            }
        }
    }

    fn draw_pictures(&self, buffer: &mut Buffer, column: Rect, covered: Rect) {
        for (index, area) in self.shown_rows(column) {
            let pictures = self.sheet.rows[index].pictures.iter();

            for cells in pictures.filter(|cells| self.sheet.album.is_ready(cells.shown)) {
                cells.draw(buffer, area.x, area.y, covered);
            }
        }
    }

    fn shown_rows(&self, column: Rect) -> impl Iterator<Item = (usize, Rect)> {
        let pane = self.pane;
        let shown = self.sheet.rows.iter().enumerate().skip(self.sheet.top);

        shown.zip(column.rows()).map(move |((index, row), line)| {
            let area = match row.wide {
                Some(cols) => {
                    let cols = u16::try_from(cols).unwrap_or(u16::MAX);

                    Rect {
                        y: line.y,
                        height: 1,
                        ..pane.centered_horizontally(Constraint::Length(cols))
                    }
                }
                None => line,
            };

            (index, area)
        })
    }

    fn lay_out(&mut self, area: Rect) -> Rect {
        let inner = self.outline.split(area.inner(PANE_MARGIN));
        let column = match self.shape {
            Shape::Column => inner.centered_horizontally(Constraint::Max(TEXT_COLS_MAX)),
            Shape::Picture | Shape::Text => inner,
        };

        self.pane = inner;
        self.sheet.lay_out(column.width, inner.width, column.height);

        if mem::take(&mut self.sheet.has_new_rows) {
            self.find.search(&self.sheet.rows);
        }

        self.outline
            .follow(self.sheet.current_block(), &self.sheet.folds);

        self.column = match self.shape {
            Shape::Picture => self.around_picture(column),
            Shape::Column | Shape::Text => column,
        };

        self.column
    }

    fn around_picture(&self, area: Rect) -> Rect {
        let cols = self.sheet.rows.iter().map(Row::cols).max();
        let cells = |count: usize| Constraint::Length(u16::try_from(count).unwrap_or(u16::MAX));

        area.centered(cells(cols.unwrap_or(0)), cells(self.sheet.rows.len()))
    }

    fn labels(&self, cols: usize) -> Labels<'_> {
        let is_busy = self.help.is_some() || self.find.is_typing || self.outline.has_window();
        let can_go_back = !is_busy && (!self.is_first || !self.jumps.is_empty());
        let back: &[&str] = if can_go_back {
            &["backspace back"]
        } else {
            &[]
        };

        let can_edit = self.is_editable && !is_busy && self.find.query.is_empty();

        Labels {
            name: &self.name,
            place: format!(" {}% ", self.percent_seen()),

            find: self.find.title(cols.saturating_sub(2)),
            message: self.notices.message(),
            hints: [back, &with_edit(self.hints(), can_edit)].concat(),
        }
    }

    fn hints(&self) -> &'static [&'static str] {
        if self.help.is_some() {
            HELP_HINTS
        } else if self.find.is_typing {
            TYPING_HINTS
        } else if self.outline.has_window() {
            CONTENTS_HINTS
        } else if self.shape == Shape::Picture && self.is_whole() {
            PICTURE_HINTS
        } else if !self.find.query.is_empty() {
            FOUND_HINTS
        } else if self.sheet.shown_strip().is_some() {
            STRIP_HINTS
        } else if self.outline.is_useful() {
            HEADING_HINTS
        } else {
            HINTS
        }
    }

    fn is_whole(&self) -> bool {
        self.sheet.last_top() == 0 && self.sheet.shown_strip().is_none()
    }

    fn percent_seen(&self) -> usize {
        let count = self.sheet.rows.len();
        let seen = (self.sheet.top + self.sheet.height).min(count);

        (seen * 100).checked_div(count).unwrap_or(100)
    }

    fn edit(&mut self) -> Go {
        let shown = self.sheet.shown();
        let found = self.find.row().filter(|row| shown.contains(row));
        let line = self.sheet.line_at(found.unwrap_or(self.sheet.top));

        match self.input.editable() {
            Ok(file) => Go::Edit(file.to_owned(), line),
            Err(reason) => {
                self.notices.say(reason.red());
                Go::Nowhere
            }
        }
    }

    fn copy(&mut self, block: usize) {
        let code = self.sheet.code_in(block);
        let what = lines_in(code);

        let copied = text::copy(code, &what);
        let is_copied = copied.is_ok();
        self.notices.say_copied(copied);

        if is_copied {
            self.notices.mark_copied(block);
        }
    }

    fn copy_selected(&mut self) {
        let selected = self.drag.selection.as_ref();
        let text = selected.map_or_else(String::new, |it| selected_text(&self.sheet.rows, it));

        if !text.trim().is_empty() {
            self.notices.say_copied(text::copy(&text, &lines_in(&text)));
        }
    }

    fn follow(&mut self, target: &Target) -> Go {
        match target {
            Target::Heading(name) => self.jump_to(name),
            Target::Web(address) => return Go::Browse(address.clone()),
            Target::Unknown(address) => self.notices.say(format!("can't open {address}").red()),
            Target::File { path, heading } => {
                let file = file_in(self.input.folder(), path);

                if self.input.file.as_ref() != Some(&file) {
                    return self.go_to_file(&file, heading.as_deref());
                }

                self.jump_to(heading.as_deref().unwrap_or_default());
            }
        }

        Go::Nowhere
    }

    fn go_to_file(&mut self, file: &Path, heading: Option<&str>) -> Go {
        let document = match Document::open(Input::of_file(file)) {
            Ok(document) => document,
            Err(err) => {
                let name = file.file_name().unwrap_or(file.as_os_str());
                self.notices
                    .say(format!("{}: {err}", name.to_string_lossy()).red());

                return Go::Nowhere;
            }
        };

        let mut opened = Opened::new(document);
        opened.arrive(false, self.area);

        if let (Opened::Page(view), Some(heading)) = (&mut opened, heading) {
            view.lay_out(view.area);
            view.jump_to(heading);
            view.jumps.clear();
        }

        Go::To(opened)
    }

    fn followed(&mut self, mut view: View) -> View {
        let moves = view.sheet.follow(&self.sheet);
        let jumps = self.jumps.iter();

        view.jumps = jumps.map(|place| place.moved(&moves)).collect();
        view.find = mem::take(&mut self.find);
        view.outline.keep_wish(&self.outline);

        view
    }

    fn jump_to(&mut self, name: &str) {
        let Some(block) = self.sheet.heading_named(name) else {
            self.notices
                .say(format!("there is no heading #{name}").red());
            return;
        };

        if self.jumps.len() == JUMPS_MAX {
            self.jumps.remove(0);
        }

        self.jumps.push(self.sheet.place());
        self.sheet.go_to_block(block);
    }

    fn back(&mut self) -> After {
        let Some(place) = self.jumps.pop() else {
            return After::Back;
        };

        self.sheet.return_to(place);

        After::Nothing
    }

    fn on_event(&mut self, event: Event) -> After {
        match event {
            Event::Paste(text) => self.paste(&text),
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Mouse(mouse) => return self.on_mouse(mouse),
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            _ => {}
        }

        After::Nothing
    }

    fn on_key(&mut self, key: KeyEvent) -> After {
        if self.find.is_typing {
            return self.typing_key(key);
        }

        if let Some(top) = self.help {
            return self.help_key(key, top);
        }

        if self.outline.has_window() {
            return self.contents_key(key);
        }

        let after_g = mem::take(&mut self.pending_g);
        let half = (self.sheet.height / 2).max(1);

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => return After::Quit,
                KeyCode::Char('d') => self.sheet.scroll_down(half),
                KeyCode::Char('u') => self.sheet.scroll_up(half),
                _ => {}
            }

            return After::Nothing;
        }

        match key.code {
            KeyCode::Char('q') => return After::Quit,
            KeyCode::Char('e') => return After::Edit,
            KeyCode::Char('r') => return After::Reload,
            KeyCode::Char('j') | KeyCode::Down => self.sheet.scroll_down(1),
            KeyCode::Char('k') | KeyCode::Up => self.sheet.scroll_up(1),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.sheet.scroll_to(0),
            KeyCode::Char('G') | KeyCode::End => self.sheet.scroll_to(self.sheet.last_top()),
            KeyCode::Char('l') | KeyCode::Right => self.sheet.step_strip(true),
            KeyCode::Char('h') | KeyCode::Left => self.sheet.step_strip(false),
            KeyCode::Char(']') => self.go_to_heading(true),
            KeyCode::Char('[') => self.go_to_heading(false),
            KeyCode::Char('t') => self.toggle_contents(),
            KeyCode::Backspace => return self.back(),
            KeyCode::Char('/') => self.start_find(),
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('n') => {
                self.find.go_next(&self.sheet.shown());
                self.show_match();
            }
            KeyCode::Char('N') => {
                self.find.go_back(&self.sheet.shown());
                self.show_match();
            }
            KeyCode::Esc if self.drag.selection.is_some() => self.drag.selection = None,
            KeyCode::Esc => self.find = Find::default(),
            _ => {}
        }

        After::Nothing
    }

    fn contents_key(&mut self, key: KeyEvent) -> After {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let after_g = mem::take(&mut self.pending_g);
        let half = self.outline.half();

        match key.code {
            KeyCode::Char('c') if is_ctrl => return After::Quit,
            KeyCode::Char('d') if is_ctrl => self.outline.step(true, half),
            KeyCode::Char('u') if is_ctrl => self.outline.step(false, half),
            _ if is_ctrl => {}

            KeyCode::Char('q') => return After::Quit,
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('t') | KeyCode::Esc => self.outline.close(),
            KeyCode::Enter => self.go_to_contents(self.outline.picked()),

            KeyCode::Char('j') | KeyCode::Down => self.outline.step(true, 1),
            KeyCode::Char('k') | KeyCode::Up => self.outline.step(false, 1),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.outline.step(false, usize::MAX),
            KeyCode::Char('G') | KeyCode::End => self.outline.step(true, usize::MAX),
            _ => {}
        }

        After::Nothing
    }

    fn go_to_contents(&mut self, block: Option<usize>) {
        if let Some(block) = block {
            self.sheet.go_to_block(block);
            self.outline.close();
        }
    }

    fn toggle_contents(&mut self) {
        self.outline.toggle();

        if self.outline.has_window() {
            self.drag = Drag::default();
        }
    }

    fn go_to_heading(&mut self, is_next: bool) {
        self.outline
            .follow(self.sheet.current_block(), &self.sheet.folds);

        let started = self
            .outline
            .current()
            .filter(|&block| self.sheet.is_past_start_of(block));

        let target = if is_next {
            self.outline.next()
        } else {
            started.or_else(|| self.outline.previous())
        };

        if let Some(block) = target {
            self.sheet.go_to_block(block);
            self.outline.follow(block, &self.sheet.folds);
        }
    }

    fn help_key(&mut self, key: KeyEvent, top: usize) -> After {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl && key.code == KeyCode::Char('c') {
            return After::Quit;
        }

        self.help = help_key(key, top);

        After::Nothing
    }

    fn typing_key(&mut self, key: KeyEvent) -> After {
        let has = |modifier| key.modifiers.contains(modifier);
        let is_ctrl = has(KeyModifiers::CONTROL) && !has(KeyModifiers::ALT);

        match key.code {
            KeyCode::Char('c') if is_ctrl => return After::Quit,
            KeyCode::Enter => {
                self.find.is_typing = false;
                self.before = None;
            }
            KeyCode::Esc => self.cancel_find(),
            KeyCode::Backspace => self.erase(),
            KeyCode::Char('h') if is_ctrl => self.erase(),
            KeyCode::Char(letter) if !is_ctrl => {
                self.find.add(letter.encode_utf8(&mut [0; 4]));
                self.find_typed();
            }
            _ => {}
        }

        After::Nothing
    }

    fn erase(&mut self) {
        if self.find.query.pop().is_some() {
            self.find_typed();
        } else {
            self.cancel_find();
        }
    }

    fn paste(&mut self, text: &str) {
        if self.find.is_typing {
            self.find.add(text.trim());
            self.find_typed();
        }
    }

    fn start_find(&mut self) {
        self.before = Some(Before {
            find: mem::take(&mut self.find),
            place: self.sheet.place(),
            folds: self.sheet.folds.clone(),
        });
        self.find.is_typing = true;
    }

    fn find_typed(&mut self) {
        if let Some(before) = &self.before {
            self.sheet
                .open_for(&before.folds, |rows| self.find.blocks(rows));
            self.sheet.return_to(before.place);
        }

        self.find.search(&self.sheet.rows);
        self.find.go_down_from(self.sheet.top);
        self.show_match();
    }

    fn cancel_find(&mut self) {
        let Some(before) = self.before.take() else {
            return;
        };

        self.sheet.use_folds(before.folds);
        self.sheet.return_to(before.place);
        self.find = before.find;
        self.find.search(&self.sheet.rows);
    }

    fn show_match(&mut self) {
        let shown = self.sheet.shown();

        if let Some(row) = self.find.row()
            && !shown.contains(&row)
        {
            self.sheet
                .scroll_to(row.saturating_sub(self.sheet.height / 3));
        }

        if let Some((row, bytes)) = self.find.place() {
            self.sheet.show_text(row, &bytes);
        }
    }

    fn on_mouse(&mut self, mouse: MouseEvent) -> After {
        let pointer = Position::new(mouse.column, mouse.row);
        let is_sideways = mouse.modifiers.contains(KeyModifiers::SHIFT);
        let is_ctrl = mouse.modifiers.contains(KeyModifiers::CONTROL);
        let is_outline = self.help.is_none() && self.outline.is_over(mouse.column, mouse.row);

        if self.help.is_none() && self.outline.has_window() {
            self.contents_mouse(mouse);
            return After::Nothing;
        }

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if is_outline => {
                if let Some(block) = self.outline.block_at(mouse.column, mouse.row) {
                    self.sheet.go_to_block(block);
                }
            }
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
                if is_ctrl && self.help.is_none() =>
            {
                return self.open_at(pointer);
            }
            MouseEventKind::Down(MouseButton::Left) if self.help.is_none() => self.press(pointer),
            MouseEventKind::Drag(MouseButton::Left) => self.drag_to(pointer),
            MouseEventKind::Up(MouseButton::Left) => return self.release(pointer),
            MouseEventKind::ScrollDown if is_outline => self.outline.scroll(true),
            MouseEventKind::ScrollUp if is_outline => self.outline.scroll(false),
            MouseEventKind::ScrollRight => self.swipe(pointer, true),
            MouseEventKind::ScrollLeft => self.swipe(pointer, false),
            MouseEventKind::ScrollDown if is_sideways => self.swipe(pointer, true),
            MouseEventKind::ScrollUp if is_sideways => self.swipe(pointer, false),
            MouseEventKind::ScrollDown => self.wheel(true),
            MouseEventKind::ScrollUp => self.wheel(false),
            _ => {}
        }

        After::Nothing
    }

    fn contents_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.go_to_contents(self.outline.block_at(mouse.column, mouse.row));
            }
            MouseEventKind::ScrollDown => self.outline.scroll(true),
            MouseEventKind::ScrollUp => self.outline.scroll(false),
            _ => {}
        }
    }

    fn open_at(&self, pointer: Position) -> After {
        let address = || {
            self.row_at(pointer)?;

            let spot = self.spot_at(pointer)?;
            let address = address_at(&self.sheet.rows, spot)?;

            target_of(&address).map(Arc::new)
        };

        self.link_at(pointer)
            .or_else(address)
            .map_or(After::Nothing, After::Follow)
    }

    fn press(&mut self, pointer: Position) {
        self.drag.press(pointer, self.spot_at(pointer));
    }

    fn drag_to(&mut self, pointer: Position) {
        if self.drag.move_to(pointer) {
            self.select_to(pointer);
        }
    }

    fn release(&mut self, pointer: Position) -> After {
        self.drag_to(pointer);

        match self.drag.release() {
            Released::Nothing => After::Nothing,
            Released::Click(pointer) => self.click(pointer),
            Released::Selected => After::CopySelected,
        }
    }

    fn select_to(&mut self, pointer: Position) {
        if let Some(head) = self.spot_at(pointer) {
            self.drag.select_to(head);
        }
    }

    fn spot_at(&self, pointer: Position) -> Option<Spot> {
        let rows = &self.sheet.rows;
        let mut shown = self.shown_rows(self.column);

        let (first, line) = shown.next()?;

        if pointer.y < line.y {
            return Some(spot_at(rows, first, None));
        }

        let below = iter::once((first, line)).chain(shown);
        let (index, line) = below.take_while(|(_, line)| line.y <= pointer.y).last()?;

        let col = if pointer.y > line.y {
            Some(usize::MAX)
        } else {
            pointer.x.checked_sub(line.x).map(usize::from)
        };

        Some(spot_at(rows, index, col))
    }

    fn drag_wait(&self) -> Duration {
        self.drag.wait(self.pane_to_drag())
    }

    fn pane_to_drag(&self) -> Pane {
        Pane {
            area: self.column,
            can_go_up: self.sheet.top > 0,
            can_go_down: self.sheet.top < self.sheet.last_top(),
        }
    }

    fn scroll_drag(&mut self) -> bool {
        let Some(step) = self.drag.scroll(self.pane_to_drag()) else {
            return false;
        };

        if step.is_down {
            self.sheet.scroll_down(1);
        } else {
            self.sheet.scroll_up(1);
        }

        self.select_to(step.pointer);

        true
    }

    fn click(&mut self, pointer: Position) -> After {
        if let Some(block) = self.copy_button_at(pointer) {
            return After::Copy(block);
        }

        if let Some(target) = self.link_at(pointer) {
            return After::Follow(target);
        }

        if let Some(summary) = self.summary_at(pointer) {
            self.sheet.toggle(summary);
        }

        After::Nothing
    }

    fn copy_button_at(&self, pointer: Position) -> Option<usize> {
        self.shown_rows(self.column)
            .find(|(index, area)| is_on_button(&self.sheet.rows[*index], *area, pointer))
            .map(|(index, _)| self.sheet.rows[index].block)
    }

    fn link_at(&self, pointer: Position) -> Option<Arc<Target>> {
        let mut rows = self.shown_rows(self.column);

        rows.find_map(|(index, line)| {
            let mut links = self.sheet.rows[index].links.iter();
            let link = links.find(|link| link.area(line).contains(pointer))?;

            Some(Arc::clone(&link.target))
        })
    }

    fn summary_at(&self, pointer: Position) -> Option<usize> {
        self.sheet.summary_at(self.row_at(pointer)?)
    }

    fn row_at(&self, pointer: Position) -> Option<usize> {
        let mut shown = self.shown_rows(self.column);

        shown
            .find(|(_, area)| area.contains(pointer))
            .map(|(index, _)| index)
    }

    fn wheel(&mut self, is_down: bool) {
        match (&mut self.help, is_down) {
            (Some(top), true) => *top += WHEEL_ROWS,
            (Some(top), false) => *top = top.saturating_sub(WHEEL_ROWS),
            (None, true) => self.sheet.scroll_down(WHEEL_ROWS),
            (None, false) => self.sheet.scroll_up(WHEEL_ROWS),
        }
    }

    fn swipe(&mut self, pointer: Position, is_right: bool) {
        if let Some(row) = self.row_at(pointer) {
            self.sheet.swipe(row, is_right);
        }
    }
}

impl Screen for View {
    fn area(&self) -> Rect {
        self.area
    }

    fn resized(&mut self, cols: u16, rows: u16) {
        self.area = Rect::new(0, 0, cols, rows);
        self.sheet.measure_cells();

        self.drag = Drag::default();
    }

    fn update(&mut self, mut out: &mut dyn Write) -> io::Result<()> {
        self.sheet.take_done();
        self.lay_out(self.area);

        self.sheet.load(&mut out)
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let column = self.lay_out(area);

        let cols = area.width.into();
        frame.render_widget(border(self.labels(cols), cols), area);

        if self.sheet.rows.is_empty() {
            let note = Line::styled(NOTHING, theme::muted());
            frame.render_widget(note, column);
        }

        let is_seen = !self.outline.has_window();
        self.outline.draw(frame.buffer_mut());

        if is_seen {
            self.draw_text(frame.buffer_mut(), column);
            self.draw_selection(frame.buffer_mut(), column);
        }

        let covered = match &mut self.help {
            Some(top) => draw_help(frame, PAGE_KEYS, top),
            None => Rect::default(),
        };

        if is_seen {
            self.draw_pictures(frame.buffer_mut(), column, covered);
            self.draw_links(frame.buffer_mut(), column, covered);
        }
    }

    fn handle(&mut self, event: Event) -> Go {
        match self.on_event(event) {
            After::Nothing => Go::Nowhere,
            After::Copy(block) => {
                self.copy(block);
                Go::Nowhere
            }
            After::CopySelected => {
                self.copy_selected();
                Go::Nowhere
            }
            After::Follow(target) => self.follow(&target),
            After::Back => Go::Back,
            After::Edit => self.edit(),
            After::Reload => self.reload(),
            After::Quit => Go::Quit,
        }
    }

    fn reload(&mut self) -> Go {
        let Some(document) = Document::again(&self.input, &mut self.notices) else {
            return Go::Nowhere;
        };

        let opened = match document.contents {
            Contents::Page { blocks, shape } => {
                let view = self.followed(View::of(document.input, blocks, shape));

                Opened::Page(Box::new(view))
            }
            _ => Opened::new(document),
        };

        opened.again(self.is_first, self.area)
    }

    fn wait(&self) -> Duration {
        self.sheet
            .wait()
            .min(self.notices.time_left())
            .min(self.drag_wait())
    }

    fn take_news(&mut self) -> bool {
        let has_news = self.sheet.take_done() || self.sheet.album.is_behind();
        let has_news = self.notices.drop_old() || has_news;

        self.scroll_drag() || has_news
    }

    fn notices(&mut self) -> &mut Notices {
        &mut self.notices
    }

    fn leave(&mut self, mut out: &mut dyn Write) -> io::Result<()> {
        self.sheet.leave(&mut out)
    }
}

pub fn lines_in(text: &str) -> String {
    let count = text.split('\n').count();

    format!("{count} line{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ratatui::{Terminal, backend::TestBackend, text::Span};
    use text::DRAG_SCROLL;

    use super::*;
    use crate::markdown::blocks;

    fn view_of(name: &str, sheet: Sheet, shape: Shape) -> View {
        View::new(name, sheet, Outline::new(&[]), shape)
    }

    fn new_view(name: &str, blocks: Vec<Block>) -> View {
        let outline = Outline::new(&blocks);
        let sheet = Sheet::new(blocks, "".as_ref(), Album::new(false));

        View::new(name, sheet, outline, Shape::Column)
    }

    fn draw(view: &mut View, cols: u16, rows: u16) -> String {
        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| view.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn strip_start(view: &View) -> usize {
        let strip = view.sheet.shown_strip();

        strip.map_or(0, |(_, strip)| strip.start)
    }

    fn press(view: &mut View, keys: &str) {
        for key in keys.chars() {
            let after = view.on_key(KeyCode::Char(key).into());
            assert!(matches!(after, After::Nothing));
        }
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn click(view: &mut View, column: u16, row: u16) -> After {
        let after = view.on_event(mouse(MouseEventKind::Down(MouseButton::Left), column, row));
        assert_eq!(after, After::Nothing);

        view.on_event(mouse(MouseEventKind::Up(MouseButton::Left), column, row))
    }

    #[test]
    fn a_table_without_room_moves_sideways() {
        let source = "| one | two | three | four | five |\n|---|---|---|---|---|\n\
            | aaaaaaaa | bbbbbbbb | cccccccc | dddddddd | [eeeeeeee](https://a.b) |";
        let mut view = new_view("a", blocks(source));
        view.resized(34, 10);

        let shown = draw(&mut view, 34, 10);
        assert!(shown.contains("│ ╭──────────┬──────────┬─────── │"));
        assert!(shown.contains("│ │ aaaaaaaa │ bbbbbbbb │ cccccc │"));
        assert!(shown.contains("53% ›"));
        assert!(view.sheet.rows.iter().all(|row| row.links.is_empty()));

        press(&mut view, "ll");
        let shown = draw(&mut view, 34, 10);
        assert!(shown.contains("cc │ dddddddd │"));
        assert!(shown.contains("‹ 100%"));
        assert!(view.sheet.rows.iter().any(|row| !row.links.is_empty()));

        press(&mut view, "h/bbb");
        draw(&mut view, 34, 10);
        assert!(draw(&mut view, 34, 10).contains("bbbbbbbb"));

        assert!(!draw(&mut view, 80, 10).contains('›'));
    }

    #[test]
    fn contents_take_a_narrow_window_and_its_keys() {
        let source: Vec<String> = (0..9).map(|nth| format!("# h{nth}\n\ntext")).collect();
        let mut view = new_view("a", blocks(&source.join("\n\n")));
        view.resized(40, 8);

        assert!(draw(&mut view, 40, 8).contains("text"));
        press(&mut view, "tjj");
        let shown = draw(&mut view, 40, 8);
        assert!(shown.contains("▌ h2"));
        assert!(shown.contains("enter go"));
        assert!(!shown.contains("text"));

        press(&mut view, "/r]l");
        view.on_event(mouse(MouseEventKind::ScrollRight, 5, 3));
        assert_eq!((view.sheet.top, view.find.is_typing), (0, false));

        view.on_key(KeyCode::Enter.into());
        assert_eq!(view.sheet.current_block(), 4);
        assert!(draw(&mut view, 40, 8).contains("text"));

        press(&mut view, "t");
        draw(&mut view, 40, 8);
        view.on_event(mouse(MouseEventKind::Down(MouseButton::Left), 5, 1));
        assert!(!view.outline.has_window());
        assert_eq!(view.sheet.current_block(), 0);
    }

    #[test]
    fn contents_of_a_narrow_window_are_not_kept_for_a_wide_one() {
        let mut view = new_view("a", blocks("# a\n\n# b"));

        draw(&mut view, 40, 8);
        press(&mut view, "t");
        assert!(!draw(&mut view, 100, 8).contains("┬"));

        press(&mut view, "t");
        assert!(draw(&mut view, 100, 8).contains("┬"));
        assert!(!draw(&mut view, 40, 8).contains("enter go"));
    }

    #[test]
    fn dragging_selects_and_scrolls_at_the_edges() {
        let text: Vec<String> = (0..30).map(|nth| format!("line{nth}")).collect();
        let mut view = new_view("a.md", blocks(&text.join("  \n")));
        draw(&mut view, 30, 8);

        let drag = |view: &mut View, column, row| {
            view.on_event(mouse(MouseEventKind::Drag(MouseButton::Left), column, row))
        };
        let selected = |view: &View| {
            let selection = view.drag.selection.as_ref();
            selection.map(|it| selected_text(&view.sheet.rows, it))
        };

        view.on_event(mouse(MouseEventKind::Down(MouseButton::Left), 6, 2));
        drag(&mut view, 6, 2);
        assert_eq!(selected(&view), None);
        assert_eq!(view.drag_wait(), Duration::MAX);

        drag(&mut view, 3, 3);
        assert_eq!(selected(&view).as_deref(), Some("1\nli"));

        drag(&mut view, 3, 7);
        assert!(view.drag_wait() <= DRAG_SCROLL);

        for _ in 0..100 {
            view.drag.scrolled_at -= DRAG_SCROLL;
            view.scroll_drag();
            draw(&mut view, 30, 8);
        }

        assert_eq!(view.sheet.top, view.sheet.last_top());
        assert_eq!(view.drag_wait(), Duration::MAX);
        assert!(selected(&view).is_some_and(|text| text.ends_with("line28\nline29")));

        let up = mouse(MouseEventKind::Up(MouseButton::Left), 3, 7);
        assert_eq!(view.on_event(up), After::CopySelected);

        view.on_key(KeyCode::Esc.into());
        assert_eq!(selected(&view), None);
    }

    #[test]
    fn the_editor_opens_at_the_line_on_top_or_of_the_match() {
        let source = "# a\n\nb\nc\n\n```sh\nd\ne\n```\n\n- f\n- g\n\n<p>h</p>\n\ni";
        let mut view = new_view("a.md", blocks(source));
        draw(&mut view, 40, 6);

        let line = |view: &View| view.sheet.line_at(view.sheet.top);
        let mut lines = vec![line(&view)];

        while view.sheet.top < view.sheet.last_top() {
            view.sheet.scroll_down(1);
            lines.push(line(&view));
        }

        assert_eq!(lines, [1, 1, 3, 3, 6, 6, 7, 8, 9, 11, 11, 12, 14]);

        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.md");
        fs::write(&file, source).expect("a written file");
        view.input = Input::of_file(&file);

        press(&mut view, "gg/g");
        draw(&mut view, 40, 6);
        view.on_key(KeyCode::Enter.into());

        let go = view.handle(Event::Key(KeyCode::Char('e').into()));
        assert!(matches!(go, Go::Edit(found, 12) if found == file));

        view.input = Input::default();
        let go = view.handle(Event::Key(KeyCode::Char('e').into()));
        assert!(matches!(go, Go::Nowhere));
        assert!(draw(&mut view, 60, 6).contains("piped input can't be edited"));
    }

    #[test]
    fn keys_scroll_and_stop_at_both_ends() {
        let blocks = blocks("one\n\ntwo\n\nthree\n\nfour");
        let mut view = new_view("a.md", blocks);
        assert!(draw(&mut view, 40, 5).contains("one"));

        press(&mut view, "k");
        assert_eq!(view.sheet.top, 0);

        press(&mut view, "jj");
        assert!(draw(&mut view, 40, 5).contains("two"));

        press(&mut view, "Gj");
        assert_eq!(view.sheet.top, 4);
        assert!(draw(&mut view, 40, 5).contains(" 100% "));

        press(&mut view, "g");
        assert_eq!(view.sheet.top, 4);

        press(&mut view, "g");
        assert_eq!(view.sheet.top, 0);

        let after = view.on_key(KeyCode::Char('q').into());
        assert!(matches!(after, After::Quit));
    }

    #[test]
    fn a_picture_is_in_the_middle_of_the_pane() {
        let blocks = blocks("![](a.png)");
        let mut view = view_of(
            "a.png",
            Sheet::new(blocks, "".as_ref(), Album::new(false)),
            Shape::Picture,
        );

        let screen = draw(&mut view, 40, 7);
        let row = screen.lines().nth(3).expect("a row");

        assert!(row.contains("│            [image: a.png]            │"));
        assert!(screen.contains(" ? help  q quit "));
        assert!(!screen.contains("j/k"));

        press(&mut view, "jG");
        draw(&mut view, 3, 3);
    }

    #[test]
    fn a_large_diagram_moves_both_ways() {
        let steps: Vec<String> = (0..30).map(|nth| format!("a{nth} --> b{nth}")).collect();
        let source = format!("```mermaid\nflowchart LR\n{}\n```", steps.join("\n"));

        let blocks = blocks(&source);
        let mut view = view_of(
            "a.mmd",
            Sheet::new(blocks, "".as_ref(), Album::new(true)),
            Shape::Picture,
        );

        assert!(draw(&mut view, 36, 20).contains("j/k"));
        press(&mut view, "l");
        draw(&mut view, 36, 20);
        assert!(strip_start(&view) > 0);

        press(&mut view, "G");
        assert!(draw(&mut view, 36, 20).contains("‹ "));
        assert!(view.sheet.top > 0);
    }

    #[test]
    fn a_wide_diagram_is_in_the_middle_of_the_pane() {
        let blocks = blocks(
            "text\n\n```mermaid\nflowchart LR\nA --> B --> C --> D --> E --> F --> G --> H\n```",
        );
        let mut view = view_of(
            "a.md",
            Sheet::new(blocks, "".as_ref(), Album::new(true)),
            Shape::Column,
        );

        let screen = draw(&mut view, 200, 30);
        let edge = screen
            .lines()
            .find(|line| line.contains('╮') && !line.contains("a.md"));
        let edge = edge.expect("a border").trim_matches('"');

        let cells: Vec<char> = edge.chars().collect();
        let left = cells
            .iter()
            .position(|&cell| cell == '╭')
            .expect("a left edge");
        let right = cells
            .iter()
            .rev()
            .position(|&cell| cell == '╮')
            .expect("a right edge");

        assert!(left < 50);
        assert!(left.abs_diff(right) <= 1);
    }

    #[test]
    fn a_strip_moves_without_moving_the_page() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        image::DynamicImage::new_rgb8(160, 64)
            .save(folder.path().join("a.png"))
            .expect("a saved picture");

        let row = "| ![](a.png) ".repeat(4);
        let head = "| x ".repeat(4);
        let line = "|---".repeat(4);
        let text = format!("top\n\n{head}|\n{line}|\n{row}|\n\n{}", "end\n\n".repeat(9));

        let blocks = blocks(&text);
        let mut view = view_of(
            "a.md",
            Sheet::new(blocks, folder.path(), Album::new(true)),
            Shape::Column,
        );

        assert!(draw(&mut view, 52, 16).contains(" 1-2/4 ›"));
        press(&mut view, "jl");
        assert!(draw(&mut view, 52, 16).contains("‹ 2-3/4 ›"));
        assert_eq!(view.sheet.top, 1);

        press(&mut view, "llh");
        draw(&mut view, 52, 16);
        press(&mut view, "h");
        let screen = draw(&mut view, 52, 16);
        assert!(screen.contains("h/l sideways"));
        assert_eq!(view.sheet.top, 1);

        let wheel = |kind, modifiers| {
            Event::Mouse(MouseEvent {
                kind,
                column: 5,
                row: 5,
                modifiers,
            })
        };

        view.on_event(wheel(MouseEventKind::ScrollRight, KeyModifiers::NONE));
        assert!(draw(&mut view, 52, 16).contains("‹ 2/4 ›"));
        assert_eq!(strip_start(&view), 2);

        for _ in 0..50 {
            view.on_event(wheel(MouseEventKind::ScrollDown, KeyModifiers::SHIFT));
        }
        assert!(draw(&mut view, 52, 16).contains("‹ 3-4/4"));
        assert_eq!(view.sheet.top, 1);

        for (column, row) in [(5, 14), (0, 5), (51, 5)] {
            view.on_event(Event::Mouse(MouseEvent {
                kind: MouseEventKind::ScrollLeft,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        }
        assert!(draw(&mut view, 52, 16).contains("‹ 3-4/4"));

        view.on_event(wheel(MouseEventKind::ScrollDown, KeyModifiers::NONE));
        assert_eq!(view.sheet.top, 1 + WHEEL_ROWS);

        press(&mut view, "Gl");
        assert!(!draw(&mut view, 52, 16).contains("h/l pictures"));
    }

    #[test]
    fn code_moves_sideways_and_find_shows_its_match() {
        let words: Vec<String> = (0..40).map(|nth| format!("word{nth}")).collect();
        let source = format!("```sh\n{}\nls\n```", words.join(" "));
        let mut view = new_view("a.md", blocks(&source));

        let screen = draw(&mut view, 40, 8);
        assert!(screen.contains("word3"));
        assert!(screen.contains("% › ─"));

        view.on_event(mouse(MouseEventKind::ScrollRight, 10, 2));
        assert!(draw(&mut view, 40, 8).contains("│ rd0 word1"));

        press(&mut view, "h/word30");
        let screen = draw(&mut view, 40, 8);
        assert!(screen.contains(" word30 word31"));
        assert!(!screen.contains("word0"));

        view.on_key(KeyCode::Enter.into());
        press(&mut view, &"l".repeat(20));
        let screen = draw(&mut view, 40, 8);
        assert!(screen.contains("word39 │"));
        assert!(screen.contains("╰ ‹ 100% "));

        assert!(view.sheet.code_in(0).starts_with("word0 word1 "));
    }

    #[test]
    fn find_jumps_while_typing_and_esc_goes_back() {
        let blocks = blocks(&format!(
            "top\n\n{}Needle one\n\nneedle two",
            "x\n\n".repeat(40)
        ));
        let mut view = new_view("a.md", blocks);
        draw(&mut view, 60, 12);

        press(&mut view, "jj/needleq");
        assert!(draw(&mut view, 60, 12).contains(" /needleq▏  no match "));
        assert_eq!(view.sheet.top, 2);

        view.on_key(KeyCode::Backspace.into());
        let screen = draw(&mut view, 60, 12);
        assert!(screen.contains("Needle one"));
        assert!(screen.contains(" /needle▏  1/2 "));

        view.on_key(KeyCode::Esc.into());
        assert_eq!(view.sheet.top, 2);
        assert!(!draw(&mut view, 60, 12).contains("/needle"));

        press(&mut view, "/Need");
        view.on_key(KeyCode::Enter.into());
        press(&mut view, "n");
        assert!(draw(&mut view, 60, 12).contains(" /Need  1/1 "));

        press(&mut view, "/");
        view.paste("two\n");
        assert!(draw(&mut view, 60, 12).contains(" /two▏  1/1 "));

        view.on_key(KeyCode::Esc.into());
        assert!(draw(&mut view, 60, 12).contains(" /Need  1/1 "));

        view.on_key(KeyCode::Esc.into());
        assert!(!draw(&mut view, 60, 12).contains("/Need"));
    }

    #[test]
    fn help_opens_scrolls_and_closes_without_quitting() {
        let blocks = blocks("text");
        let mut view = new_view("a.md", blocks);

        press(&mut view, "?");
        let screen = draw(&mut view, 60, 24);
        assert!(screen.contains(" keys "));
        assert!(screen.contains("next / previous match"));

        draw(&mut view, 60, 8);
        press(&mut view, &"j".repeat(40));
        assert!(draw(&mut view, 60, 8).contains("quit"));

        press(&mut view, "q");
        assert!(!draw(&mut view, 60, 24).contains(" keys "));
    }

    #[test]
    fn the_text_is_in_the_middle_of_a_wide_pane() {
        let line_in = |cols| {
            let screen = draw(&mut new_view("a.md", blocks("***")), cols, 3);
            let row = screen.lines().nth(1).expect("a row").trim_matches('"');
            let text = row.trim_matches('│');

            let left = text.len() - text.trim_start().len();
            let right = text.len() - text.trim_end().len();
            (left, text.trim().chars().count(), right)
        };

        assert_eq!(line_in(60), (1, 56, 1));
        assert_eq!(line_in(104), (1, 100, 1));
        assert_eq!(line_in(144), (21, 100, 21));
    }

    #[test]
    fn many_new_widths_never_move_the_page() {
        let blocks = blocks(&format!(
            "start\n\n- a{}\n\nend",
            " long item\n- b".repeat(40)
        ));
        let mut view = new_view("a.md", blocks);

        draw(&mut view, 60, 12);
        press(&mut view, "jjjjjjjjjjj");
        let before = draw(&mut view, 60, 12);

        for cols in (6..60).rev().chain(6..60) {
            draw(&mut view, cols, 12);
        }

        assert_eq!(draw(&mut view, 60, 12), before);
    }

    #[test]
    fn every_size_can_be_drawn() {
        let text = "# a title\n\nsome text ❤️\n\n- a";

        for (cols, rows) in [(1, 1), (2, 2), (4, 3), (5, 4), (300, 80)] {
            let mut view = new_view("a.md", blocks(text));
            draw(&mut view, cols, rows);
            press(&mut view, "jG");
            draw(&mut view, cols, rows);
            press(&mut view, "?jjj");
            draw(&mut view, cols, rows);
        }

        let mut empty = new_view("a.md", Vec::new());
        assert!(draw(&mut empty, 60, 5).contains("this file has no text to show"));
        press(&mut empty, "jGgg");
    }

    #[test]
    fn brackets_go_from_heading_to_heading() {
        let part = |name: &str| format!("# {name}\n\n{}", "text\n\n".repeat(12));
        let source = format!("start\n\n{}{}{}# d\n\nend", part("a"), part("b"), part("c"));
        let mut view = new_view("a.md", blocks(&source));

        let marked = |view: &mut View| -> Option<String> {
            let screen = draw(view, 160, 12);
            let row = screen.lines().find(|line| line.contains('▌'))?;

            row.split('▌')
                .nth(1)?
                .split_whitespace()
                .next()
                .map(str::to_owned)
        };

        assert_eq!(marked(&mut view), None);
        for name in ["a", "b", "c", "d", "d"] {
            press(&mut view, "]");
            assert_eq!(marked(&mut view).as_deref(), Some(name));
        }

        press(&mut view, "[");
        assert_eq!(marked(&mut view).as_deref(), Some("c"));
        press(&mut view, "jjj[");
        assert_eq!(marked(&mut view).as_deref(), Some("c"));
        press(&mut view, "[");
        assert_eq!(marked(&mut view).as_deref(), Some("b"));

        click(&mut view, 5, 4);
        assert_eq!(marked(&mut view).as_deref(), Some("d"));
        click(&mut view, 5, 9);
        assert_eq!(marked(&mut view).as_deref(), Some("d"));

        press(&mut view, "t");
        assert_eq!(marked(&mut view), None);
        press(&mut view, "gg]");
        assert!(
            draw(&mut view, 160, 12)
                .lines()
                .nth(1)
                .is_some_and(|row| row.contains(" a "))
        );
    }

    #[test]
    fn a_code_block_is_copied_by_a_click() {
        let source = format!(
            "text\n\n```\na\n```\n\n```sh\nls\npwd\n```\n\n{}",
            "x\n\n".repeat(20)
        );
        let mut view = new_view("a.md", blocks(&source));
        let screen = draw(&mut view, 60, 20);

        let row = screen
            .lines()
            .position(|line| line.contains("╭ sh "))
            .expect("a row");
        let line: Vec<char> = screen
            .lines()
            .nth(row)
            .expect("a row")
            .trim_matches('"')
            .chars()
            .collect();
        let column = line
            .windows(4)
            .position(|part| part.iter().collect::<String>() == "copy");

        let column = column.expect("a button") as u16;

        assert_eq!(click(&mut view, column, row as u16), After::Copy(2));
        assert_eq!(click(&mut view, 10, row as u16), After::Nothing);
        assert_eq!(view.sheet.code_in(2), "ls\npwd");

        view.notices.say(Span::raw("copied 2 lines"));
        view.notices.mark_copied(2);
        let screen = draw(&mut view, 60, 20);
        assert_eq!(screen.matches(" copied ─╮").count(), 1);
        assert!(screen.contains(" copied 2 lines ╯"));
        assert!(!view.notices.drop_old());

        press(&mut view, "/copy");
        assert!(draw(&mut view, 60, 20).contains("no match"));
    }

    fn row_of(view: &mut View, text: &str) -> Option<u16> {
        let screen = draw(view, 60, 20);

        screen
            .lines()
            .position(|line| line.contains(text))
            .map(|row| row as u16)
    }

    fn click_on(view: &mut View, text: &str) {
        let row = row_of(view, text).expect("a row");

        assert_eq!(click(view, 10, row), After::Nothing);
    }

    const SECTIONS: &str = "# top\n\n<details><summary>one</summary>\n\napple\n\n## inner\n\n\
                            </details>\n\n<details><summary>two</summary>\n\npear\n\n</details>\n\n\
                            ## last";

    #[test]
    fn a_click_opens_and_closes_a_section_in_place() {
        let mut view = new_view("a.md", blocks(SECTIONS));
        let row = row_of(&mut view, "▶ one");
        assert_eq!(row_of(&mut view, "apple"), None);

        click_on(&mut view, "▶ one");
        assert_eq!(row_of(&mut view, "▼ one"), row);
        assert!(row_of(&mut view, "apple").is_some());
        assert!(row_of(&mut view, "▶ two").is_some());

        click_on(&mut view, "apple");
        click_on(&mut view, "▼ one");
        assert_eq!(row_of(&mut view, "▶ one"), row);
        assert_eq!(row_of(&mut view, "apple"), None);
    }

    #[test]
    fn find_opens_only_what_it_finds_and_esc_closes_it_again() {
        let mut view = new_view("a.md", blocks(SECTIONS));
        assert!(row_of(&mut view, "▶ two").is_some());

        press(&mut view, "/pear");
        assert!(row_of(&mut view, "▶ one").is_some());
        assert!(row_of(&mut view, "▼ two").is_some());
        assert!(row_of(&mut view, "1/1").is_some());

        view.on_key(KeyCode::Esc.into());
        assert!(row_of(&mut view, "▶ two").is_some());

        press(&mut view, "/pear");
        view.on_key(KeyCode::Enter.into());
        view.on_key(KeyCode::Esc.into());
        assert!(row_of(&mut view, "pear").is_some());
    }

    #[test]
    fn a_jump_to_a_heading_opens_its_section() {
        let mut view = new_view("a.md", blocks(SECTIONS));
        draw(&mut view, 60, 8);
        assert_eq!(view.outline.current(), Some(0));

        press(&mut view, "]");
        assert!(draw(&mut view, 60, 8).contains("inner"));
        assert!(view.sheet.folds.is_open(1));
        assert!(!view.sheet.folds.is_open(4));
    }

    #[test]
    fn a_link_to_a_heading_jumps_and_backspace_returns() {
        let far = "x\n\n".repeat(30);
        let source = format!("go [there](#the-end) or [away](#gone)\n\n{far}## The end\n\n{far}");
        let mut view = new_view("a.md", blocks(&source));
        draw(&mut view, 60, 20);

        let click = |view: &mut View, column| {
            view.on_event(mouse(MouseEventKind::Down(MouseButton::Left), column, 1));
            view.handle(mouse(MouseEventKind::Up(MouseButton::Left), column, 1))
        };

        press(&mut view, "j");
        press(&mut view, "k");
        click(&mut view, 2);
        assert_eq!(view.sheet.top, 0);

        click(&mut view, 6);
        assert!(
            draw(&mut view, 60, 20)
                .lines()
                .nth(1)
                .is_some_and(|row| row.contains("The end"))
        );

        view.on_key(KeyCode::Backspace.into());
        assert_eq!(view.sheet.top, 0);
        view.on_key(KeyCode::Backspace.into());

        click(&mut view, 15);
        assert_eq!(view.sheet.top, 0);
        let screen = draw(&mut view, 60, 20);
        assert!(screen.contains("there is no heading #gone"));
    }

    #[test]
    fn reloading_keeps_the_place_the_sections_and_the_search() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.md");
        let write = |text: &str| fs::write(&file, text).expect("a written file");

        let ends = "end\n\n".repeat(20);
        let section = "<details><summary>one</summary>\n\napple\n\n</details>\n\n";
        write(&format!("top\n\n{section}# two\n\n{ends}"));

        let document = Document::open(Input::of_file(&file)).expect("a document");
        let Opened::Page(mut view) = Opened::new(document) else {
            panic!("a page");
        };
        draw(&mut view, 40, 12);
        click_on(&mut view, "one");
        press(&mut view, "]/end");
        view.on_key(KeyCode::Enter.into());
        let before = draw(&mut view, 40, 12);
        assert!(before.contains("two") && !before.contains("apple"));

        write(&format!("new\n\ntop\n\nnew\n\n{section}# two\n\n{ends}"));
        let Go::Again(Opened::Page(mut again)) = view.reload() else {
            panic!("a new view");
        };

        let after = draw(&mut again, 40, 12);
        let rows = |screen: &str| screen.lines().take(11).skip(1).collect::<String>();
        assert_eq!(rows(&after), rows(&before));
        assert!(after.contains("reloaded"));
        assert_eq!(again.find.query, "end");

        press(&mut again, "gg");
        assert!(draw(&mut again, 40, 12).contains("apple"));

        fs::remove_file(&file).expect("a removed file");
        assert!(matches!(again.reload(), Go::Nowhere));
        assert!(draw(&mut again, 80, 12).contains("can't reload: No such file"));
    }

    #[test]
    fn a_file_opens_at_its_heading_and_others_are_refused() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let far = "x\n\n".repeat(30);
        let other = format!("{far}## Second\n\n[c](a.md#first)\n\n{far}");

        fs::write(folder.path().join("b.md"), other).expect("a written file");
        fs::write(folder.path().join("c.command"), "x").expect("a written file");

        let mut view = new_view("a.md", blocks("a"));
        view.input = Input::of_file(&folder.path().join("a.md"));
        view.area = Rect::new(0, 0, 60, 20);

        let target = |source: &str| crate::link::target_of(source).expect("a link");
        let Go::To(Opened::Page(mut other)) = view.follow(&target("b.md#second")) else {
            panic!("another file");
        };

        let screen = draw(&mut other, 60, 20);
        assert!(screen.contains(" b.md "));
        assert!(
            screen
                .lines()
                .nth(1)
                .is_some_and(|row| row.contains("Second"))
        );
        assert!(screen.contains("backspace back"));
        assert_eq!(other.on_key(KeyCode::Backspace.into()), After::Back);

        let web = view.follow(&target("https://a.b/c"));
        assert!(matches!(web, Go::Browse(address) if address == "https://a.b/c"));

        let script = view.follow(&target("c.command"));
        assert!(matches!(script, Go::To(Opened::Page(view)) if view.shape == Shape::Text));

        for (source, message) in [
            ("gone.md", "gone.md: No such file"),
            (".", "this is a folder"),
            ("file:///x.md", "can't open file:///x.md"),
        ] {
            assert!(matches!(view.follow(&target(source)), Go::Nowhere));
            assert!(draw(&mut view, 90, 20).contains(message), "{source}");
        }
    }

    #[test]
    fn a_text_file_keeps_its_line_when_it_changes_or_gets_narrower() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.log");
        let lines = |count: usize| -> String {
            let long = "word ".repeat(30);

            (1..=count)
                .map(|nth| match nth % 3 {
                    0 => "\n".to_owned(),
                    1 => format!("{nth} {long}\n"),
                    _ => format!("{nth}\n"),
                })
                .collect()
        };
        fs::write(&file, lines(300)).expect("a written file");

        let document = Document::open(Input::of_file(&file)).expect("a document");
        let Opened::Page(mut view) = Opened::new(document) else {
            panic!("not a page");
        };

        view.resized(200, 12);
        assert!(draw(&mut view, 200, 12).contains("│ 1 word word"));

        view.sheet.scroll_to(99);
        view.resized(60, 12);
        assert!(
            draw(&mut view, 60, 12)
                .lines()
                .nth(1)
                .is_some_and(|it| it.contains("100 word"))
        );
        assert_eq!(view.sheet.line_at(view.sheet.top), 100);
        assert_eq!(view.sheet.line_at(view.sheet.top + 1), 100);

        fs::write(&file, lines(900)).expect("a longer file");
        let Go::Again(Opened::Page(mut view)) = view.reload() else {
            panic!("not reloaded");
        };

        assert!(
            draw(&mut view, 60, 12)
                .lines()
                .nth(1)
                .is_some_and(|it| it.contains("100 word"))
        );

        fs::write(&file, b"\0").expect("a file of bytes");
        assert!(matches!(view.reload(), Go::Again(Opened::Hex(_))));
    }
}
