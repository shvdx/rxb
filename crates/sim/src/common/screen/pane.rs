use std::{
    io::{self, IsTerminal},
    mem, panic, thread,
    time::{Duration, Instant},
};

use ratatui::{
    crossterm::{
        cursor::{Hide, Show},
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    },
    style::Color as ThemeColor,
};

use crate::common::{
    button::Usage,
    device::Device,
    prompt::print,
    screen::{
        canvas::{Canvas, Color},
        errands::Errand,
        grid::Grid,
        input::{ASK_CELL, Event, Input, KEYS_OFF, KEYS_ON, MOUSE_OFF, MOUSE_ON, Reader},
        kitty::{CLEAR_IMAGES, Format, SentImage, Way},
        labels::{self, FOOTER_ROWS, Status},
        phone::Phone,
        reduced::Reduced,
        skin::{Position, Skin},
        system,
        toolbar::{Item, Tool, Toolbar},
    },
    shape::{Point, Rect},
    turn::Turn,
};

const CHECK_WAIT_MAX: Duration = Duration::from_secs(1);
const CELL_WAIT_MAX: Duration = Duration::from_millis(200);
const THEME_CHECK: Duration = Duration::from_secs(1);
const READ_CHECK: Duration = Duration::from_millis(5);
const DONE_NOTE: Duration = Duration::from_secs(2);
const QUESTION_NOTE: Duration = Duration::from_secs(3);
const LAST_KEYS: Duration = Duration::from_millis(40);
const CLEAR_TEXT: &str = "\x1b[2J";

const HEADER_ROWS: usize = 3;
const NO_THEME: Color = (128, 128, 128);

const MOVING_ROWS: f64 = 0.25;
const MOVING: Duration = Duration::from_millis(150);

const CHECK_ID: u32 = 4;
const BODY_ID: u32 = 1;
const BODY_LEVEL: u32 = i32::MAX as u32;
const SCREEN_IDS: [u32; 2] = [2, 3];

struct Layout {
    window: (usize, usize),
    cell: (f64, f64),

    turn: Turn,
    position: Position,
    screen: Rect,

    toolbar: Option<Toolbar>,
    reduced: Option<Reduced>,
    is_live: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoteKind {
    Error,
    Done,
    Question,
}

#[derive(PartialEq, Eq)]
struct Note {
    kind: NoteKind,
    text: String,
    ends_at: Option<Instant>,
}

pub struct Pane {
    title: String,
    system: String,
    skin: Skin,
    tools: Vec<Item>,
    reader: Reader,

    grid: Grid,
    asked_at: Instant,
    colors_asked_at: Instant,
    turn: Turn,
    status: Status,

    pressed: Option<Usage>,
    errand: Option<Errand>,
    note: Option<Note>,

    layout: Option<Layout>,
    is_body_old: bool,

    is_soft: bool,
    moved_at: Option<Instant>,
    last_reduced: Vec<u8>,
    next_reduced: Vec<u8>,

    way: Way,
    sent: Vec<SentImage>,
    sent_count: u32,
}

impl Pane {
    pub fn open(device: &Device, skin: Skin, tools: Vec<Item>) -> io::Result<Pane> {
        if !io::stdout().is_terminal() {
            return Err(io::Error::other("the screen needs a terminal"));
        }

        let reader = Reader::open()?;
        let grid = Grid::read()?;

        enter()?;
        theme::load();

        let mut pane = Pane {
            title: device.name.clone(),
            system: device.runtime.clone(),
            skin,
            tools,
            reader,

            grid,
            asked_at: Instant::now(),
            colors_asked_at: Instant::now(),
            turn: Turn::Upright,
            status: Status::Starting,

            pressed: None,
            errand: None,
            note: None,

            layout: None,
            is_body_old: false,

            is_soft: false,
            moved_at: None,
            last_reduced: Vec::new(),
            next_reduced: Vec::new(),

            way: Way::Memory,
            sent: Vec::new(),
            sent_count: 0,
        };

        let checked = pane.check_images();
        let started = checked.and_then(|()| print(&format!("{MOUSE_ON}{KEYS_ON}")));

        match started.and_then(|()| pane.ask_cell()) {
            Ok(()) => Ok(pane),
            Err(err) => {
                pane.close()?;
                Err(err)
            }
        }
    }

    fn check_images(&mut self) -> io::Result<()> {
        for way in [Way::Memory, Way::Terminal] {
            self.way = way;

            if self.shows_images()? {
                return Ok(());
            }
        }

        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this terminal can't show images, Rex, Ghostty and kitty can",
        ))
    }

    fn shows_images(&mut self) -> io::Result<bool> {
        let image = self.send(CHECK_ID, &[0; 4])?;
        print(&image.check_command())?;

        while !image.is_read(self.reader.answered()) {
            if image.is_older_than(CHECK_WAIT_MAX) {
                image.remove();

                return Ok(false);
            }

            thread::sleep(READ_CHECK);
            self.reader.read_answers()?;
        }

        Ok(true)
    }

    fn ask_cell(&mut self) -> io::Result<()> {
        self.reader.forget_cell();
        self.asked_at = Instant::now();

        print(ASK_CELL)
    }

    fn follow_theme(&mut self) -> io::Result<()> {
        if let Some(reply) = self.reader.colors()
            && theme::update(&reply)
        {
            self.is_body_old = true;
        }

        if self.colors_asked_at.elapsed() < THEME_CHECK {
            return Ok(());
        }

        self.colors_asked_at = Instant::now();
        self.reader.forget_colors();

        print(theme::ASK_COLORS)
    }

    fn send(&mut self, id: u32, pixels: &[u8]) -> io::Result<SentImage> {
        self.sent_count += 1;
        self.reader.forget_answer(id);

        SentImage::new(self.way, id, self.sent_count, pixels)
    }

    fn forget_read(&mut self) {
        let answered = self.reader.answered();

        self.sent.retain(|image| !image.is_read(answered));
    }

    pub fn inputs(&mut self) -> io::Result<Vec<Input>> {
        if system::is_asked_to_end() {
            return Ok(vec![Input::Leave]);
        }

        let cell = self.layout.as_ref().map(|layout| layout.cell);

        self.reader.inputs(cell.unwrap_or((1.0, 1.0)))
    }

    pub fn refresh(&mut self) -> io::Result<bool> {
        self.forget_read();
        self.end_note(Instant::now());
        self.follow_theme()?;

        let grid = Grid::read()?;

        if grid != self.grid {
            self.grid = grid;
            self.ask_cell()?;
        }

        let cell = grid.cell(self.reader.cell());
        let is_resized = self
            .layout
            .as_ref()
            .is_some_and(|layout| layout.cell != cell || layout.window != grid.size(cell));
        let is_late = self.sent.iter().any(SentImage::is_late);

        if is_resized || is_late {
            self.remove_sent();
            self.layout = None;
            print(&format!("{CLEAR_IMAGES}{CLEAR_TEXT}"))?;
        }

        Ok(is_resized || is_late)
    }

    pub fn tool_at(&self, event: Event) -> Option<Tool> {
        let layout = self.layout.as_ref()?;

        if self.note.is_some() || !layout.is_live {
            return None;
        }

        let index = layout.toolbar?.index_at(event.x, event.y)?;

        Some(self.tools[index].tool)
    }

    pub fn button_at(&self, event: Event) -> Option<Usage> {
        let layout = self.layout.as_ref()?;

        if layout.screen.has(event.x, event.y) {
            return None;
        }

        let at = layout.on_phone(event);

        self.skin.button_at(layout.position, at.x, at.y)
    }

    pub fn is_on_screen(&self, event: Event) -> bool {
        let layout = self.layout.as_ref();

        layout.is_some_and(|layout| layout.screen.has(event.x, event.y))
    }

    pub fn point_of(&self, event: Event) -> Option<Point> {
        let layout = self.layout.as_ref()?;
        let screen = self.skin.screen_at(layout.position);

        if screen.width < 1.0 || screen.height < 1.0 {
            return None;
        }

        let at = layout.on_phone(event);

        Some(Point {
            x: ((at.x - screen.x) / screen.width).clamp(0.0, 1.0),
            y: ((at.y - screen.y) / screen.height).clamp(0.0, 1.0),
        })
    }

    pub fn rows_on_phone(&self, right: f64, down: f64) -> Option<(f64, f64)> {
        let layout = self.layout.as_ref()?;
        let screen = self.skin.screen_at(layout.position);
        let (right, down) = layout.turn.move_on_phone(right, down);

        Some((
            right * layout.cell.1 / screen.width.max(1.0),
            down * layout.cell.1 / screen.height.max(1.0),
        ))
    }

    pub fn is_body_old(&self) -> bool {
        self.is_body_old
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn show_status(&mut self, status: Status) {
        if self.status != status {
            self.status = status;
            self.is_body_old = true;
        }
    }

    pub fn show_turn(&mut self, turn: Turn) {
        if self.turn != turn {
            self.turn = turn;
            self.is_body_old = true;
        }
    }

    pub fn show_pressed(&mut self, pressed: Option<Usage>) {
        if self.pressed != pressed {
            self.pressed = pressed;
            self.is_body_old = true;
        }
    }

    pub fn show_errand(&mut self, errand: Option<Errand>) {
        if self.errand != errand {
            self.errand = errand;
            self.is_body_old = true;
        }
    }

    pub fn show_error(&mut self, text: String) {
        self.set_note(Some(Note {
            kind: NoteKind::Error,
            text,
            ends_at: None,
        }));
    }

    pub fn show_done(&mut self, text: &str) {
        self.set_note(Some(Note {
            kind: NoteKind::Done,
            text: text.to_owned(),
            ends_at: Some(Instant::now() + DONE_NOTE),
        }));
    }

    pub fn ask_to_shut_down(&mut self) {
        self.set_note(Some(Note {
            kind: NoteKind::Question,
            text: format!("ctrl+q again shuts down {}", self.title),
            ends_at: Some(Instant::now() + QUESTION_NOTE),
        }));
    }

    pub fn is_asking(&self) -> bool {
        let note = self.note.as_ref();

        note.is_some_and(|note| note.kind == NoteKind::Question)
    }

    pub fn clear_note(&mut self) {
        self.set_note(None);
    }

    fn set_note(&mut self, note: Option<Note>) {
        if self.note != note {
            self.note = note;
            self.is_body_old = true;
        }
    }

    fn end_note(&mut self, now: Instant) {
        let ends_at = self.note.as_ref().and_then(|note| note.ends_at);

        if ends_at.is_some_and(|at| now >= at) {
            self.clear_note();
        }
    }

    fn remove_sent(&mut self) {
        for image in self.sent.drain(..) {
            image.remove();
        }
    }

    pub fn is_ready(&self) -> bool {
        let is_cell_known =
            self.reader.cell().is_some() || self.asked_at.elapsed() >= CELL_WAIT_MAX;

        self.sent.is_empty() && is_cell_known
    }

    pub fn is_soft(&self) -> bool {
        self.is_soft
    }

    pub fn draw(&mut self, phone: Option<&mut dyn Phone>, is_still: bool) -> io::Result<bool> {
        assert!(self.sent.is_empty());

        let phone = phone.filter(|phone| phone.size().is_some());
        let is_live = phone.is_some();
        let mut output = String::new();
        let drawn_live = self.layout.as_ref().map(|layout| layout.is_live);

        if self.is_body_old || drawn_live != Some(is_live) {
            output = self.body_command(is_live)?;
            self.is_body_old = false;
        }

        if let Some(phone) = phone {
            output += &self.screen_command(phone, is_still)?;
        }

        if !output.is_empty() {
            print(&format!("\x1b[?2026h{output}\x1b[?2026l"))?;
        }

        Ok(is_live)
    }

    fn body_command(&mut self, is_live: bool) -> io::Result<String> {
        if self.grid.width == 0 || self.grid.height == 0 {
            return Err(io::Error::other(
                "this terminal doesn't say how large it is in pixels",
            ));
        }

        let layout = self.new_layout(is_live);
        let (turn, position, screen) = (layout.turn, layout.position, layout.screen);
        let has_room = screen.width >= 1.0 && screen.height >= 1.0;
        let mut canvas = Canvas::new(layout.window.0, layout.window.1)?;

        if has_room {
            canvas.turned(turn, |canvas| {
                self.skin
                    .draw(canvas, position, layout.cell.1, self.pressed);
            });
        }

        if has_room && is_live {
            let size = (screen.width as usize, screen.height as usize);
            let hole = self.skin.corners(size, turn)?;
            let area = layout.reduced.map_or(screen, |reduced| reduced.area());

            canvas.fill_behind(area, rgb(theme::tints().background));
            canvas.cut_hole(screen, hole.as_deref());
        }

        if let Some(toolbar) = &layout.toolbar
            && self.note.is_none()
            && is_live
        {
            let color = rgb(theme::tints().text);

            toolbar.draw(&mut canvas, &self.tools, color, |tool| self.is_lit(tool));
        }

        let image = self.send(BODY_ID, &canvas.into_pixels())?;
        let texts = self.texts_command(&layout);
        let body = layout.command(&image, layout.whole(), Format::Rgba, BODY_LEVEL);

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(texts + &body)
    }

    fn new_layout(&self, is_live: bool) -> Layout {
        let cell = self.grid.cell(self.reader.cell());
        let window = self.grid.size(cell);
        let (width, height) = (window.0 as f64, window.1 as f64);

        let (header, footer) = (HEADER_ROWS as f64 * cell.1, FOOTER_ROWS as f64 * cell.1);
        let room = Rect {
            x: cell.0,
            y: header,
            width: (width - 2.0 * cell.0).max(0.0),
            height: (height - header - footer).max(0.0),
        };

        let turn = self.turn;
        let position = self.skin.fit(turn.rect_on_phone(room, (width, height)));
        let screen = turn.rect_in_window(self.skin.screen_at(position), (width, height));

        Layout {
            window,
            cell,

            turn,
            position,
            screen,

            toolbar: self.new_toolbar(cell, (width, height)),
            reduced: Reduced::new(screen, cell, self.grid.cells()),
            is_live,
        }
    }

    fn new_toolbar(&self, cell: (f64, f64), (width, height): (f64, f64)) -> Option<Toolbar> {
        let footer = FOOTER_ROWS as f64 * cell.1;
        let place = Rect {
            x: 0.0,
            y: height - footer,
            width,
            height: footer,
        };

        let toolbar = Toolbar::fit(self.tools.len(), place, cell.1)?;
        let left = left_column(toolbar, cell);

        Some(match labels::hints(self.grid.cells().0, Some(left)) {
            Some([_, _]) => toolbar.lowered(cell.1 / 2.0),
            _ => toolbar,
        })
    }

    fn texts_command(&self, layout: &Layout) -> String {
        let (columns, rows) = self.grid.cells();
        let status = if layout.is_live {
            Status::Live
        } else {
            self.status
        };
        let labels = labels::header(columns, &self.title, &self.system, status);
        let header = labels::command(HEADER_ROWS / 2, labels);

        if rows < HEADER_ROWS + FOOTER_ROWS {
            return header;
        }

        let note = self.note.as_ref().map(|note| labels::Note {
            text: &note.text,
            is_error: note.kind == NoteKind::Error,
        });
        let toolbar = layout.toolbar;
        let left = toolbar.map(|toolbar| left_column(toolbar, layout.cell));

        let footer = labels::footer(columns, note, left).into_iter();
        let lines = footer
            .enumerate()
            .map(|(row, label)| labels::command(rows - FOOTER_ROWS + row, label));

        header + &lines.collect::<String>()
    }

    fn is_lit(&self, tool: Tool) -> bool {
        match tool {
            Tool::Button(usage) => self.pressed == Some(usage),
            Tool::Errand(errand) => self.errand == Some(errand),
        }
    }

    fn screen_command(&mut self, phone: &mut dyn Phone, is_still: bool) -> io::Result<String> {
        let Some(layout) = self.layout.take() else {
            return Ok(String::new());
        };

        let place = layout.screen;
        let size = (place.width as usize, place.height as usize);

        if place.width < 1.0 || place.height < 1.0 {
            self.layout = Some(layout);
            return Ok(String::new());
        }

        phone.will_show(size)?;

        let moving = layout.reduced.filter(|_| !is_still);
        let soft = match moving {
            Some(reduced) if self.is_moving(phone, &reduced, layout.turn)? => Some(reduced),
            _ => None,
        };
        self.is_soft = soft.is_some();

        let colors = match soft {
            Some(_) => &self.last_reduced,
            None => phone.copy_scaled(size, layout.turn)?,
        };

        self.sent_count += 1;

        let [id, old_id] = match self.sent_count % 2 {
            0 => SCREEN_IDS,
            _ => [SCREEN_IDS[1], SCREEN_IDS[0]],
        };
        self.reader.forget_answer(id);
        let image = SentImage::new(self.way, id, self.sent_count, colors)?;
        let show = match soft {
            Some(reduced) => reduced_command(&reduced, &image, self.sent_count),
            None => layout.command(&image, place, Format::Rgb, self.sent_count),
        };

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(format!("{show}\x1b_Ga=d,d=I,i={old_id},q=2\x1b\\"))
    }

    fn is_moving(
        &mut self,
        phone: &mut dyn Phone,
        reduced: &Reduced,
        turn: Turn,
    ) -> io::Result<bool> {
        let colors = phone.copy_scaled(reduced.screen_size(), turn)?;
        let row_bytes = reduced.size().0 * 3;

        reduced.pad(colors, &mut self.next_reduced);

        if moved_rows(&self.last_reduced, &self.next_reduced, row_bytes) > MOVING_ROWS {
            self.moved_at = Some(Instant::now());
        }

        mem::swap(&mut self.last_reduced, &mut self.next_reduced);

        Ok(self.moved_at.is_some_and(|at| at.elapsed() < MOVING))
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.remove_sent();

        let quieted = print(KEYS_OFF);
        thread::sleep(LAST_KEYS);
        self.reader.discard();

        quieted.and(leave())
    }
}

fn left_column(toolbar: Toolbar, cell: (f64, f64)) -> usize {
    (toolbar.left() / cell.0) as usize
}

fn enter() -> io::Result<()> {
    let previous = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        let _ = leave();
        previous(info);
    }));

    system::watch_hangup();
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, Hide)
}

fn leave() -> io::Result<()> {
    let cleared = print(&format!("{KEYS_OFF}{MOUSE_OFF}{CLEAR_IMAGES}"));
    let left = execute!(io::stdout(), Show, LeaveAlternateScreen);

    cleared.and(left).and(disable_raw_mode())
}

fn moved_rows(before: &[u8], after: &[u8], row_bytes: usize) -> f64 {
    assert!(row_bytes > 0);

    if before.len() != after.len() {
        return 0.0;
    }

    let rows = after.chunks_exact(row_bytes);
    let count = rows.len().max(1);
    let moved = rows
        .zip(before.chunks_exact(row_bytes))
        .filter(|(after, before)| after != before);

    moved.count() as f64 / count as f64
}

fn reduced_command(reduced: &Reduced, image: &SentImage, level: u32) -> String {
    let (columns, rows) = reduced.cells();
    let place = format!("c={columns},r={rows},z={level},C=1");

    image.command(reduced.first_cell(), Format::Rgb, reduced.size(), &place)
}

fn rgb(color: ThemeColor) -> Color {
    match color {
        ThemeColor::Rgb(red, green, blue) => (red, green, blue),
        _ => NO_THEME,
    }
}

impl Layout {
    fn on_phone(&self, event: Event) -> Point {
        let window = (self.window.0 as f64, self.window.1 as f64);
        let at = Point {
            x: event.x,
            y: event.y,
        };

        self.turn.point_on_phone(at, window)
    }

    fn whole(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: self.window.0 as f64,
            height: self.window.1 as f64,
        }
    }

    fn command(&self, image: &SentImage, place: Rect, format: Format, level: u32) -> String {
        let column = (place.x / self.cell.0).floor();
        let row = (place.y / self.cell.1).floor();
        let left = (place.x - column * self.cell.0).round();
        let top = (place.y - row * self.cell.1).round();

        let first_cell = (column as usize, row as usize);
        let size = (place.width as usize, place.height as usize);
        let place = format!("X={left},Y={top},z={level},C=1");

        image.command(first_cell, format, size, &place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_starts_at_its_exact_pixel() {
        let layout = Layout {
            window: (640, 384),
            cell: (8.0, 16.0),
            turn: Turn::Upright,
            position: Position::default(),
            screen: Rect {
                x: 21.0,
                y: 32.0,
                width: 100.0,
                height: 200.0,
            },
            toolbar: None,
            reduced: None,
            is_live: true,
        };
        let image = SentImage::new(Way::Terminal, 2, 1, &[0; 4]).unwrap();
        let command = layout.command(&image, layout.screen, Format::Rgb, 7);

        assert!(command.starts_with(
            "\x1b[3;3H\x1b_Ga=T,f=24,o=z,s=100,v=200,i=2,p=1,X=5,Y=0,z=7,C=1,t=d,m=0;"
        ));
    }

    #[test]
    fn a_blinking_cursor_is_not_movement() {
        let before = vec![0; 100 * 9];
        let mut after = before.clone();
        after[9 * 40..9 * 45].fill(1);

        assert_eq!(moved_rows(&before, &after, 9), 0.05);
        assert_eq!(moved_rows(&before, &before, 9), 0.0);
        assert_eq!(moved_rows(&[], &after, 9), 0.0);
        assert_eq!(moved_rows(&before, &[1; 900], 9), 1.0);
    }
}
