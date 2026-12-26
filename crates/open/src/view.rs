use std::{
    io::{self, Write},
    iter, mem, panic,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal, Frame, Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    buffer::Buffer,
    crossterm::{
        cursor::MoveTo,
        event::{
            DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
            Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent,
            MouseEventKind,
        },
        execute,
        style::Print,
        terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, size},
    },
    layout::{Constraint, Margin, Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block as Border, BorderType},
};
use theme::Events;

use crate::{
    Document, browser,
    find::Find,
    folds::Folds,
    help::draw_help,
    img::album::{Album, can_show_pictures},
    link::{Target, cols_of, draw_address, file_in, target_of},
    markdown::frame::{COPIED, COPY, draw_frame, is_on_button},
    outline::Outline,
    rows::{Place, Row},
    select::{Selection, Spot},
    sheet::{FRAME, REFRESH, Sheet},
    workers::is_working,
};

const FRAME_EVENTS_MAX: usize = 1000;
const NOTICE_TIME: Duration = Duration::from_secs(2);
const JUMPS_MAX: usize = 100;
const BEHIND_MAX: usize = 20;

const WHEEL_ROWS: usize = 1;
const MOUSE_EVENTS: &str = "\x1b[?1002h\x1b[?1006h";
const DRAG_SCROLL: Duration = Duration::from_millis(50);

const PANE_MARGIN: Margin = Margin::new(2, 1);
pub const TEXT_COLS_MAX: u16 = 100;
const HINTS_KEPT: usize = 2;

const HINTS: &[&str] = &["j/k", "^d/^u", "gg/G", "/ find", "? help", "q quit"];
const HEADING_HINTS: &[&str] = &[
    "j/k",
    "]/[ heading",
    "t contents",
    "/ find",
    "? help",
    "q quit",
];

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
    Reload,
    Quit,
}

enum Go {
    Nowhere,
    To(Box<View>),
    Again(Box<View>),
    Browse(String),
    Back,
    Quit,
}

struct View {
    file: PathBuf,
    name: String,
    is_alone: bool,
    sheet: Sheet,
    outline: Outline,

    area: Rect,
    pane: Rect,
    column: Rect,
    pending_g: bool,

    find: Find,
    before: Option<Before>,
    jumps: Vec<Place>,
    is_first: bool,

    help: Option<usize>,
    notice: Option<Notice>,

    press: Option<Press>,
    selection: Option<Selection>,
}

struct Press {
    mouse: MouseEvent,
    pointer: Position,

    spot: Spot,
    scrolled_at: Instant,
}

struct Notice {
    message: Span<'static>,
    copied: Option<usize>,
    shown_at: Instant,
}

struct Before {
    find: Find,
    place: Place,
    folds: Folds,
}

pub fn run(document: Document) -> io::Result<()> {
    let mut view = View::of(document);

    theme::watch_end();
    ratatui::try_init()?;
    let_go_on_panic();

    let result = execute!(io::stdout(), Clear(ClearType::All), EnableBracketedPaste)
        .and_then(|()| take_mouse())
        .and_then(|()| event_loop(&mut view));

    let deleted = view.sheet.leave(&mut io::stdout());
    let released = let_go();
    let restored = ratatui::try_restore();

    result.and(deleted).and(released).and(restored)
}

fn take_mouse() -> io::Result<()> {
    if cfg!(windows) {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), Print(MOUSE_EVENTS))
    }
}

fn let_go() -> io::Result<()> {
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)
}

fn let_go_on_panic() {
    let hook = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        if is_working() {
            return;
        }

        _ = let_go();
        hook(info);
    }));
}

fn event_loop(view: &mut View) -> io::Result<()> {
    let mut events = Events::start()?;

    let (cols, rows) = size()?;
    view.resized(cols, rows);
    let mut terminal = empty_terminal(view.area)?;
    let mut behind: Vec<View> = Vec::new();

    while !theme::is_asked_to_end() {
        view.update(&mut io::stdout())?;
        draw_at_once(&mut terminal, view)?;

        let drawn_at = Instant::now();

        let Some(event) = next_event(&mut events, view)? else {
            continue;
        };
        let mut go = view.handle(event);

        for _ in 0..FRAME_EVENTS_MAX {
            if !matches!(go, Go::Nowhere) {
                break;
            }

            let wait = FRAME.saturating_sub(drawn_at.elapsed());
            let Some(event) = events.next(wait)? else {
                break;
            };
            go = view.handle(event);
        }

        match go {
            Go::Nowhere => {}
            Go::To(next) => {
                view.sheet.leave(&mut io::stdout())?;

                if behind.len() == BEHIND_MAX {
                    behind.remove(0);
                }

                behind.push(mem::replace(view, *next));
            }
            Go::Again(next) => {
                view.sheet.leave(&mut io::stdout())?;
                *view = *next;
            }
            Go::Browse(address) => view.browse(&address),
            Go::Back => {
                if let Some(mut previous) = behind.pop() {
                    view.sheet.leave(&mut io::stdout())?;

                    previous.resized(view.area.width, view.area.height);
                    *view = previous;
                }
            }
            Go::Quit => break,
        }
    }

    events.settle()
}

fn empty_terminal(area: Rect) -> io::Result<DefaultTerminal> {
    execute!(io::stdout(), MoveTo(0, 0), Clear(ClearType::FromCursorDown))?;

    Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Fixed(area),
        },
    )
}

fn next_event(events: &mut Events, view: &mut View) -> io::Result<Option<Event>> {
    let drawn_in = theme::tints();

    while !theme::is_asked_to_end() {
        let wait = view
            .sheet
            .wait()
            .min(view.notice_time())
            .min(view.drag_wait());

        if let Some(event) = events.next(wait)? {
            return Ok(Some(event));
        }

        let has_news = view.sheet.take_done() || view.sheet.album.is_behind();
        let has_news = view.drop_old_notice() || has_news;
        let has_news = view.scroll_drag() || has_news;

        if has_news || theme::tints() != drawn_in {
            break;
        }

        if wait == REFRESH {
            events.ask_again()?;
        }
    }

    Ok(None)
}

fn draw_at_once(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    execute!(io::stdout(), BeginSynchronizedUpdate)?;

    let drawn = draw(terminal, view);
    let shown = execute!(io::stdout(), EndSynchronizedUpdate);

    drawn.and(shown)
}

fn draw(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    if terminal.get_frame().area() != view.area {
        *terminal = empty_terminal(view.area)?;
    }

    terminal.draw(|frame| view.draw(frame)).map(|_| ())
}

impl View {
    fn of(document: Document) -> View {
        let Document {
            file,
            blocks,
            is_alone,
        } = document;

        let name = file.file_name().unwrap_or(file.as_os_str());
        let name = text::printable(&name.to_string_lossy(), 0).into_owned();
        let folder = file.parent().unwrap_or(Path::new(""));

        let album = Album::new(can_show_pictures());
        let outline = Outline::new(&blocks);
        let sheet = Sheet::new(blocks, folder, album);

        View {
            file,
            ..View::new(&name, sheet, outline, is_alone)
        }
    }

    fn new(name: &str, sheet: Sheet, outline: Outline, is_alone: bool) -> View {
        View {
            file: PathBuf::new(),
            name: name.to_owned(),
            is_alone,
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
            notice: None,

            press: None,
            selection: None,
        }
    }

    fn resized(&mut self, cols: u16, rows: u16) {
        self.area = Rect::new(0, 0, cols, rows);
        self.sheet.measure_cells();

        self.press = None;
        self.selection = None;
    }

    fn update(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.sheet.take_done();
        self.lay_out(self.area);

        self.sheet.load(out)
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let column = self.lay_out(area);

        frame.render_widget(self.border(area.width.into()), area);

        if self.sheet.rows.is_empty() {
            let note = Line::styled("this file has no text to show", theme::muted());
            frame.render_widget(note, column);
        }

        self.outline.draw(frame.buffer_mut());
        self.draw_text(frame.buffer_mut(), column);
        self.draw_selection(frame.buffer_mut(), column);

        let covered = match &mut self.help {
            Some(top) => draw_help(frame, top),
            None => Rect::default(),
        };

        self.draw_pictures(frame.buffer_mut(), column, covered);
        self.draw_links(frame.buffer_mut(), column, covered);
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

            let notice = self.notice.as_ref();
            let is_copied = notice.is_some_and(|notice| notice.copied == Some(row.block));

            draw_frame(buffer, row, area, if is_copied { COPIED } else { COPY });
        }
    }

    fn draw_selection(&self, buffer: &mut Buffer, column: Rect) {
        let Some(selection) = &self.selection else {
            return;
        };

        let select = theme::tints().select;

        for (index, line) in self.shown_rows(column) {
            if let Some(cols) = selection.cols(&self.sheet.rows, index) {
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
        let column = if self.is_alone {
            inner
        } else {
            inner.centered_horizontally(Constraint::Max(TEXT_COLS_MAX))
        };

        self.pane = inner;
        self.sheet.lay_out(column.width, inner.width, column.height);

        if mem::take(&mut self.sheet.has_new_rows) {
            self.find.search(&self.sheet.rows);
        }

        self.outline
            .follow(self.sheet.current_block(), &self.sheet.folds);

        self.column = if self.is_alone {
            self.around_picture(column)
        } else {
            column
        };

        self.column
    }

    fn around_picture(&self, area: Rect) -> Rect {
        let cols = self.sheet.rows.iter().map(Row::cols).max();
        let cells = |count: usize| Constraint::Length(u16::try_from(count).unwrap_or(u16::MAX));

        area.centered(cells(cols.unwrap_or(0)), cells(self.sheet.rows.len()))
    }

    fn border(&self, cols: usize) -> Border<'static> {
        let name = format!(" {} ", self.name);
        let progress = format!(" {}% ", self.percent_seen());
        let room = cols.saturating_sub(text::text_cols(&progress) + 3);

        let find = self.find.title(cols.saturating_sub(2));
        let find_cols = find.as_ref().map_or(0, Line::width);
        let has_room = text::text_cols(&name) + find_cols + 3 <= cols;

        let mut border = Border::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme::rule())
            .title_style(Style::new().fg(Color::Reset))
            .title_bottom(progress);

        if has_room || find.is_none() {
            border = border.title(name.bold());
        }

        if let Some(find) = find {
            border = border.title(find);
        }

        if let Some(notice) = &self.notice {
            let text = text::clip(&notice.message.content, room.saturating_sub(2));
            let line = Line::styled(format!(" {text} "), notice.message.style);

            return border.title_bottom(line.right_aligned());
        }

        let is_busy = self.help.is_some() || self.find.is_typing;
        let can_go_back = !is_busy && (!self.is_first || !self.jumps.is_empty());
        let hints = match self.hints() {
            hints if can_go_back => [&["backspace back"], hints].concat(),
            hints => hints.to_vec(),
        };

        match hint_text(&hints, room) {
            Some(text) => border.title_bottom(Line::styled(text, theme::muted()).right_aligned()),
            None => border,
        }
    }

    fn hints(&self) -> &'static [&'static str] {
        if self.help.is_some() {
            HELP_HINTS
        } else if self.find.is_typing {
            TYPING_HINTS
        } else if self.is_alone && self.is_whole() {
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
            After::Reload => self.reload(),
            After::Quit => Go::Quit,
        }
    }

    fn copy(&mut self, block: usize) {
        let code = self.sheet.code_in(block);
        let what = lines_in(code);

        let copied = text::copy(code, &what);
        let is_copied = copied.is_ok();
        self.say_copied(copied);

        if let Some(notice) = self.notice.as_mut().filter(|_| is_copied) {
            notice.copied = Some(block);
        }
    }

    fn copy_selected(&mut self) {
        let selected = self.selection.as_ref();
        let text = selected.map_or_else(String::new, |it| it.text(&self.sheet.rows));

        if !text.trim().is_empty() {
            self.say_copied(text::copy(&text, &lines_in(&text)));
        }
    }

    fn say_copied(&mut self, copied: io::Result<String>) {
        self.say(match copied {
            Ok(message) => message.green(),
            Err(err) => format!("can't copy, {err}").red(),
        });
    }

    fn say(&mut self, message: Span<'static>) {
        let text = text::printable(&message.content, 0).into_owned();

        self.notice = Some(Notice {
            message: Span::styled(text, message.style),
            copied: None,
            shown_at: Instant::now(),
        });
    }

    fn follow(&mut self, target: &Target) -> Go {
        match target {
            Target::Heading(name) => self.jump_to(name),
            Target::Web(address) => return Go::Browse(address.clone()),
            Target::Unknown(address) => self.say(format!("can't open {address}").red()),
            Target::File { path, heading } => {
                let folder = self.file.parent().unwrap_or(Path::new(""));
                let file = file_in(folder, path);

                if file != self.file {
                    return self.go_to_file(&file, heading.as_deref());
                }

                self.jump_to(heading.as_deref().unwrap_or_default());
            }
        }

        Go::Nowhere
    }

    fn browse(&mut self, address: &str) {
        self.say(match browser::open(address) {
            Ok(()) => format!("opened {address}").green(),
            Err(err) => format!("can't open {address}: {err}").red(),
        });
    }

    fn go_to_file(&mut self, file: &Path, heading: Option<&str>) -> Go {
        let document = match Document::open(file) {
            Ok(document) => document,
            Err(err) => {
                let name = file.file_name().unwrap_or(file.as_os_str());
                self.say(format!("{}: {err}", name.to_string_lossy()).red());

                return Go::Nowhere;
            }
        };

        let mut view = View::of(document);
        view.is_first = false;

        view.resized(self.area.width, self.area.height);
        view.lay_out(view.area);

        if let Some(heading) = heading {
            view.jump_to(heading);
            view.jumps.clear();
        }

        Go::To(Box::new(view))
    }

    fn reload(&mut self) -> Go {
        let document = match Document::open(&self.file) {
            Ok(document) => document,
            Err(err) => {
                self.say(format!("can't reload: {err}").red());
                return Go::Nowhere;
            }
        };

        let mut view = View::of(document);
        let moves = view.sheet.follow(&self.sheet);
        let jumps = self.jumps.iter();

        view.is_first = self.is_first;
        view.jumps = jumps.map(|place| place.moved(&moves)).collect();
        view.find = mem::take(&mut self.find);
        view.outline.keep_wish(&self.outline);

        view.resized(self.area.width, self.area.height);
        view.say("reloaded".green());

        Go::Again(Box::new(view))
    }

    fn jump_to(&mut self, name: &str) {
        let Some(block) = self.sheet.heading_named(name) else {
            self.say(format!("there is no heading #{name}").red());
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

    fn notice_time(&self) -> Duration {
        self.notice.as_ref().map_or(Duration::MAX, |notice| {
            NOTICE_TIME.saturating_sub(notice.shown_at.elapsed())
        })
    }

    fn drop_old_notice(&mut self) -> bool {
        let is_old = self.notice_time().is_zero();

        if is_old {
            self.notice = None;
        }

        is_old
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
            KeyCode::Char('t') => self.outline.toggle(),
            KeyCode::Backspace => return self.back(),
            KeyCode::Char('/') => self.start_find(),
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('n') => {
                self.find
                    .go_next(&(self.sheet.top..self.sheet.top + self.sheet.height));
                self.show_match();
            }
            KeyCode::Char('N') => {
                self.find
                    .go_back(&(self.sheet.top..self.sheet.top + self.sheet.height));
                self.show_match();
            }
            KeyCode::Esc if self.selection.is_some() => self.selection = None,
            KeyCode::Esc => self.find = Find::default(),
            _ => {}
        }

        After::Nothing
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

        match key.code {
            KeyCode::Char('c') if is_ctrl => return After::Quit,
            KeyCode::Char('j') | KeyCode::Down => self.help = Some(top + 1),
            KeyCode::Char('k') | KeyCode::Up => self.help = Some(top.saturating_sub(1)),
            KeyCode::Char('?' | 'q') | KeyCode::Esc => self.help = None,
            _ => {}
        }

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
        let shown = self.sheet.top..self.sheet.top + self.sheet.height;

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
        let is_sideways = mouse.modifiers.contains(KeyModifiers::SHIFT);
        let is_ctrl = mouse.modifiers.contains(KeyModifiers::CONTROL);
        let is_outline = self.help.is_none() && self.outline.is_over(mouse.column, mouse.row);

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if is_outline => {
                if let Some(block) = self.outline.block_at(mouse.column, mouse.row) {
                    self.sheet.go_to_block(block);
                }
            }
            MouseEventKind::Down(MouseButton::Left | MouseButton::Right)
                if is_ctrl && self.help.is_none() =>
            {
                return self.open_at(mouse);
            }
            MouseEventKind::Down(MouseButton::Left) if self.help.is_none() => self.press(mouse),
            MouseEventKind::Drag(MouseButton::Left) => self.drag(mouse),
            MouseEventKind::Up(MouseButton::Left) => return self.release(mouse),
            MouseEventKind::ScrollDown if is_outline => self.outline.scroll(true),
            MouseEventKind::ScrollUp if is_outline => self.outline.scroll(false),
            MouseEventKind::ScrollRight => self.swipe(mouse, true),
            MouseEventKind::ScrollLeft => self.swipe(mouse, false),
            MouseEventKind::ScrollDown if is_sideways => self.swipe(mouse, true),
            MouseEventKind::ScrollUp if is_sideways => self.swipe(mouse, false),
            MouseEventKind::ScrollDown => self.wheel(true),
            MouseEventKind::ScrollUp => self.wheel(false),
            _ => {}
        }

        After::Nothing
    }

    fn open_at(&self, mouse: MouseEvent) -> After {
        let address = || {
            self.row_at(mouse)?;

            let spot = self.spot_at(Position::new(mouse.column, mouse.row))?;
            let address = spot.address(&self.sheet.rows)?;

            target_of(&address).map(Arc::new)
        };

        self.link_at(mouse)
            .or_else(address)
            .map_or(After::Nothing, After::Follow)
    }

    fn press(&mut self, mouse: MouseEvent) {
        let pointer = Position::new(mouse.column, mouse.row);

        self.selection = None;
        self.press = self.spot_at(pointer).map(|spot| Press {
            mouse,
            pointer,

            spot,
            scrolled_at: Instant::now(),
        });
    }

    fn drag(&mut self, mouse: MouseEvent) {
        let pointer = Position::new(mouse.column, mouse.row);

        let Some(press) = &mut self.press else {
            return;
        };

        let is_moved = press.pointer != pointer;
        press.pointer = pointer;

        if is_moved {
            self.select_to(pointer);
        }
    }

    fn release(&mut self, mouse: MouseEvent) -> After {
        self.drag(mouse);

        let Some(press) = self.press.take() else {
            return After::Nothing;
        };

        if self.selection.is_some() {
            After::CopySelected
        } else {
            self.click(press.mouse)
        }
    }

    fn select_to(&mut self, pointer: Position) {
        let Some(head) = self.spot_at(pointer) else {
            return;
        };

        if let Some(press) = &self.press {
            let anchor = press.spot;
            self.selection = Some(Selection { anchor, head });
        }
    }

    fn spot_at(&self, pointer: Position) -> Option<Spot> {
        let rows = &self.sheet.rows;
        let mut shown = self.shown_rows(self.column);

        let (first, line) = shown.next()?;

        if pointer.y < line.y {
            return Some(Spot::at(rows, first, None));
        }

        let below = iter::once((first, line)).chain(shown);
        let (index, line) = below.take_while(|(_, line)| line.y <= pointer.y).last()?;

        let col = if pointer.y > line.y {
            Some(usize::MAX)
        } else {
            pointer.x.checked_sub(line.x).map(usize::from)
        };

        Some(Spot::at(rows, index, col))
    }

    fn drag_wait(&self) -> Duration {
        let press = self.press.as_ref();
        let outside = press.filter(|press| self.scroll_of(press.pointer).is_some());

        outside.map_or(Duration::MAX, |press| {
            DRAG_SCROLL.saturating_sub(press.scrolled_at.elapsed())
        })
    }

    fn scroll_of(&self, pointer: Position) -> Option<bool> {
        self.selection.as_ref()?;

        if pointer.y < self.column.top() {
            (self.sheet.top > 0).then_some(false)
        } else {
            let is_below = pointer.y >= self.column.bottom();

            (is_below && self.sheet.top < self.sheet.last_top()).then_some(true)
        }
    }

    fn scroll_drag(&mut self) -> bool {
        if self.drag_wait() > Duration::ZERO {
            return false;
        }

        let Some(press) = &mut self.press else {
            return false;
        };

        press.scrolled_at = Instant::now();
        let pointer = press.pointer;

        match self.scroll_of(pointer) {
            Some(true) => self.sheet.scroll_down(1),
            Some(false) => self.sheet.scroll_up(1),
            None => return false,
        }

        self.select_to(pointer);

        true
    }

    fn click(&mut self, mouse: MouseEvent) -> After {
        if let Some(block) = self.copy_button_at(mouse) {
            return After::Copy(block);
        }

        if let Some(target) = self.link_at(mouse) {
            return After::Follow(target);
        }

        if let Some(summary) = self.summary_at(mouse) {
            self.sheet.toggle(summary);
        }

        After::Nothing
    }

    fn copy_button_at(&self, mouse: MouseEvent) -> Option<usize> {
        let spot = Position::new(mouse.column, mouse.row);

        self.shown_rows(self.column)
            .find(|(index, area)| is_on_button(&self.sheet.rows[*index], *area, spot))
            .map(|(index, _)| self.sheet.rows[index].block)
    }

    fn link_at(&self, mouse: MouseEvent) -> Option<Arc<Target>> {
        let spot = Position::new(mouse.column, mouse.row);
        let mut rows = self.shown_rows(self.column);

        rows.find_map(|(index, line)| {
            let mut links = self.sheet.rows[index].links.iter();
            let link = links.find(|link| link.area(line).contains(spot))?;

            Some(Arc::clone(&link.target))
        })
    }

    fn summary_at(&self, mouse: MouseEvent) -> Option<usize> {
        self.sheet.summary_at(self.row_at(mouse)?)
    }

    fn row_at(&self, mouse: MouseEvent) -> Option<usize> {
        let spot = Position::new(mouse.column, mouse.row);
        let mut shown = self.shown_rows(self.column);

        shown
            .find(|(_, area)| area.contains(spot))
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

    fn swipe(&mut self, mouse: MouseEvent, is_right: bool) {
        if let Some(row) = self.row_at(mouse) {
            self.sheet.swipe(row, is_right);
        }
    }
}

fn lines_in(text: &str) -> String {
    let count = text.split('\n').count();

    format!("{count} line{}", if count == 1 { "" } else { "s" })
}

fn hint_text(hints: &[&str], room: usize) -> Option<String> {
    let (optional, kept) = hints.split_at(hints.len().saturating_sub(HINTS_KEPT));

    (0..=optional.len()).rev().find_map(|count| {
        let shown = [&optional[..count], kept].concat();
        let text = format!(" {} ", shown.join("  "));

        (text::text_cols(&text) <= room).then_some(text)
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::{markdown::blocks, page::Block};

    fn view_of(name: &str, sheet: Sheet, is_alone: bool) -> View {
        View::new(name, sheet, Outline::new(&[]), is_alone)
    }

    fn new_view(name: &str, blocks: Vec<Block>) -> View {
        let outline = Outline::new(&blocks);
        let sheet = Sheet::new(blocks, "".as_ref(), Album::new(false));

        View::new(name, sheet, outline, false)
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
    fn dragging_selects_and_scrolls_at_the_edges() {
        let text: Vec<String> = (0..30).map(|nth| format!("line{nth}")).collect();
        let mut view = new_view("a.md", blocks(&text.join("  \n")));
        draw(&mut view, 30, 8);

        let drag = |view: &mut View, column, row| {
            view.on_event(mouse(MouseEventKind::Drag(MouseButton::Left), column, row))
        };
        let selected = |view: &View| {
            let selection = view.selection.as_ref();
            selection.map(|it| it.text(&view.sheet.rows))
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
            view.press.as_mut().expect("a press").scrolled_at -= DRAG_SCROLL;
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
            true,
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
            true,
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
            false,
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
            false,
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

        view.notice = Some(Notice {
            message: Span::raw("copied 2 lines"),
            copied: Some(2),
            shown_at: Instant::now(),
        });
        let screen = draw(&mut view, 60, 20);
        assert_eq!(screen.matches(" copied ─╮").count(), 1);
        assert!(screen.contains(" copied 2 lines ╯"));
        assert!(!view.drop_old_notice());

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

        let mut view = View::of(Document::open(&file).expect("a document"));
        draw(&mut view, 40, 12);
        click_on(&mut view, "one");
        press(&mut view, "]/end");
        view.on_key(KeyCode::Enter.into());
        let before = draw(&mut view, 40, 12);
        assert!(before.contains("two") && !before.contains("apple"));

        write(&format!("new\n\ntop\n\nnew\n\n{section}# two\n\n{ends}"));
        let Go::Again(mut again) = view.reload() else {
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
        view.file = folder.path().join("a.md");
        view.area = Rect::new(0, 0, 60, 20);

        let target = |source: &str| crate::link::target_of(source).expect("a link");
        let Go::To(mut other) = view.follow(&target("b.md#second")) else {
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

        for (source, message) in [
            ("c.command", "c.command: can't show .command files yet"),
            ("gone.md", "gone.md: No such file"),
            (".", "this is a folder"),
            ("file:///x.md", "can't open file:///x.md"),
        ] {
            assert!(matches!(view.follow(&target(source)), Go::Nowhere));
            assert!(draw(&mut view, 90, 20).contains(message), "{source}");
        }
    }
}
