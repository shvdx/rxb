use std::{
    ffi::CString,
    io::{self, IsTerminal, Write},
    mem, panic, process, ptr, slice, thread,
    time::{Duration, Instant},
};

use ratatui::{
    crossterm::{
        cursor::{Hide, Show},
        execute,
        terminal::{
            EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
            window_size,
        },
    },
    style::Color as ThemeColor,
};

use crate::common::{
    canvas::{Canvas, Color, Rect},
    device::{Device, Platform},
    errands::Errand,
    finger::Point,
    input::{ASK_CELL, Event, Input, KEYS_OFF, KEYS_ON, MOUSE_OFF, MOUSE_ON, Reader},
    labels,
    phone::Phone,
    reduced::Reduced,
    skin::{Position, Skin, Usage},
    toolbar::{Tool, Toolbar},
    turn::Turn,
    zlib,
};

const CHECK_WAIT_MAX: Duration = Duration::from_secs(1);
const CELL_WAIT_MAX: Duration = Duration::from_millis(200);
const THEME_CHECK: Duration = Duration::from_secs(1);
const READ_WAIT_MAX: Duration = Duration::from_secs(5);
const READ_CHECK: Duration = Duration::from_millis(5);
const DONE_NOTE: Duration = Duration::from_secs(2);
const LAST_KEYS: Duration = Duration::from_millis(40);
const CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";
const CLEAR_TEXT: &str = "\x1b[2J";

const HEADER_ROWS: usize = 3;
const FOOTER_ROWS: usize = 3;
const CELLS_SHARE_MIN: f64 = 0.75;
const NO_THEME: Color = (128, 128, 128);

const MOVING_ROWS: f64 = 0.25;
const MOVING: Duration = Duration::from_millis(150);

const BODY_ID: u32 = 1;
const BODY_LEVEL: u32 = i32::MAX as u32;
const SCREEN_IDS: [u32; 2] = [2, 3];

struct SharedImage {
    name: CString,
    size: usize,
    sent_at: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Grid {
    columns: u16,
    rows: u16,
    width: u16,
    height: u16,
}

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

#[derive(PartialEq, Eq)]
struct Note {
    text: String,
    ends_at: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Rgb = 24,
    Rgba = 32,
}

pub struct Pane {
    platform: Platform,
    title: String,
    system: String,
    skin: Skin,
    reader: Reader,

    grid: Grid,
    asked_at: Instant,
    colors_asked_at: Instant,
    turn: Turn,

    pressed: Option<Usage>,
    errand: Option<Errand>,
    note: Option<Note>,

    layout: Option<Layout>,
    is_body_old: bool,
    is_soft: bool,
    moved_at: Option<Instant>,
    last_reduced: Vec<u8>,
    next_reduced: Vec<u8>,

    sent: Vec<SharedImage>,
    sent_count: u32,
}

impl Pane {
    pub fn open(device: &Device, skin: Skin) -> io::Result<Pane> {
        if !io::stdout().is_terminal() {
            return Err(io::Error::other("the screen needs a terminal"));
        }

        let reader = Reader::open()?;
        let grid = Grid::read()?;

        enter()?;
        theme::load();

        let mut pane = Pane {
            platform: device.platform,
            title: device.name.clone(),
            system: device.runtime.clone(),
            skin,
            reader,

            grid,
            asked_at: Instant::now(),
            colors_asked_at: Instant::now(),
            turn: Turn::Upright,

            pressed: None,
            errand: None,
            note: None,

            layout: None,
            is_body_old: false,
            is_soft: false,
            moved_at: None,
            last_reduced: Vec::new(),
            next_reduced: Vec::new(),

            sent: Vec::new(),
            sent_count: 0,
        };

        let checked = pane.check_images();
        let started = checked.and_then(|()| write_out(&format!("{MOUSE_ON}{KEYS_ON}")));

        match started.and_then(|()| pane.ask_cell()) {
            Ok(()) => Ok(pane),
            Err(err) => {
                pane.close()?;
                Err(err)
            }
        }
    }

    fn check_images(&mut self) -> io::Result<()> {
        let image = self.share(&[0; 4])?;
        let name = base64(image.name.as_bytes());

        write_out(&format!(
            "\x1b_Ga=q,i=1,f=32,t=s,o=z,s=1,v=1,S={},q=2;{name}\x1b\\",
            image.size
        ))?;

        while !image.is_read() {
            if image.sent_at.elapsed() >= CHECK_WAIT_MAX {
                image.remove();

                return Err(io::Error::other(
                    "this terminal can't show images from shared memory, Rex can",
                ));
            }

            thread::sleep(READ_CHECK);
        }

        Ok(())
    }

    fn ask_cell(&mut self) -> io::Result<()> {
        self.reader.forget_cell();
        self.asked_at = Instant::now();

        write_out(ASK_CELL)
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

        write_out(theme::ASK_COLORS)
    }

    fn share(&mut self, pixels: &[u8]) -> io::Result<SharedImage> {
        self.sent_count += 1;

        SharedImage::new(self.sent_count, pixels)
    }

    pub fn inputs(&mut self) -> io::Result<Vec<Input>> {
        let cell = self.layout.as_ref().map(|layout| layout.cell);

        self.reader.inputs(cell.unwrap_or((1.0, 1.0)))
    }

    pub fn refresh(&mut self) -> io::Result<bool> {
        self.sent.retain(|image| !image.is_read());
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
        let is_late = self.sent.iter().any(SharedImage::is_late);

        if is_resized || is_late {
            self.remove_sent();
            self.layout = None;
            write_out(&format!("{CLEAR_IMAGES}{CLEAR_TEXT}"))?;
        }

        Ok(is_resized || is_late)
    }

    pub fn tool_at(&self, event: Event) -> Option<Tool> {
        if self.note.is_some() {
            return None;
        }

        let toolbar = self.layout.as_ref()?.toolbar.as_ref()?;

        toolbar.tool_at(event.x, event.y)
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
            text,
            ends_at: None,
        }));
    }

    pub fn show_done(&mut self, text: &str) {
        self.set_note(Some(Note {
            text: text.to_owned(),
            ends_at: Some(Instant::now() + DONE_NOTE),
        }));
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

    pub fn draw(&mut self, phone: &mut Phone, is_still: bool) -> io::Result<bool> {
        assert!(self.sent.is_empty());

        let is_live = phone.size().is_some();
        let mut output = String::new();

        let drawn_live = self.layout.as_ref().map(|layout| layout.is_live);

        if self.is_body_old || drawn_live != Some(is_live) {
            output = self.body_command(is_live)?;
            self.is_body_old = false;
        }

        if is_live {
            output += &self.screen_command(phone, is_still)?;
        }

        if !output.is_empty() {
            write_out(&format!("\x1b[?2026h{output}\x1b[?2026l"))?;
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
        {
            let color = rgb(theme::tints().text);

            toolbar.draw(&mut canvas, color, |tool| self.is_lit(tool))?;
        }

        let image = self.share(&canvas.into_pixels()?)?;
        let texts = self.texts_command(&layout);
        let body = layout.command(&image, layout.whole(), Format::Rgba, BODY_ID, BODY_LEVEL);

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
            toolbar: Toolbar::fit(
                self.platform,
                Rect {
                    x: 0.0,
                    y: height - footer,
                    width,
                    height: footer,
                },
                cell.1,
            ),
            reduced: Reduced::new(screen, cell, self.grid.cells()),
            is_live,
        }
    }

    fn texts_command(&self, layout: &Layout) -> String {
        let (columns, rows) = self.grid.cells();
        let labels = labels::header(columns, &self.title, &self.system, layout.is_live);
        let header = labels::command(HEADER_ROWS / 2, labels);

        if rows < HEADER_ROWS + FOOTER_ROWS {
            return header;
        }

        let note = self.note.as_ref().map(|note| labels::Note {
            text: &note.text,
            is_error: note.ends_at.is_none(),
        });
        let toolbar = layout
            .toolbar
            .map(|toolbar| (toolbar.left() / layout.cell.0) as usize);
        let footer = labels::footer(columns, note, toolbar);

        header + &labels::command(rows - 1 - FOOTER_ROWS / 2, footer)
    }

    fn is_lit(&self, tool: Tool) -> bool {
        match tool {
            Tool::Button(usage) => self.pressed == Some(usage),
            Tool::Errand(errand) => self.errand == Some(errand),
        }
    }

    fn screen_command(&mut self, phone: &mut Phone, is_still: bool) -> io::Result<String> {
        let Some(layout) = self.layout.take() else {
            return Ok(String::new());
        };
        let place = layout.screen;

        if place.width < 1.0 || place.height < 1.0 {
            self.layout = Some(layout);
            return Ok(String::new());
        }

        phone.will_show((place.width as usize, place.height as usize))?;

        let moving = layout.reduced.filter(|_| !is_still);
        let soft = match moving {
            Some(reduced) if self.is_moving(phone, &reduced, layout.turn)? => Some(reduced),
            _ => None,
        };
        self.is_soft = soft.is_some();

        let colors = match soft {
            Some(_) => &self.last_reduced,
            None => {
                let size = (place.width as usize, place.height as usize);

                phone.copy_scaled(size, layout.turn)?
            }
        };

        self.sent_count += 1;
        let image = SharedImage::new(self.sent_count, colors)?;

        let [id, old_id] = match self.sent_count % 2 {
            0 => SCREEN_IDS,
            _ => [SCREEN_IDS[1], SCREEN_IDS[0]],
        };
        let show = match soft {
            Some(reduced) => reduced_command(&reduced, &image, id, self.sent_count),
            None => layout.command(&image, place, Format::Rgb, id, self.sent_count),
        };

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(format!("{show}\x1b_Ga=d,d=I,i={old_id},q=2\x1b\\"))
    }

    fn is_moving(&mut self, phone: &mut Phone, reduced: &Reduced, turn: Turn) -> io::Result<bool> {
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

        let quieted = write_out(KEYS_OFF);
        thread::sleep(LAST_KEYS);
        self.reader.discard();

        quieted.and(leave())
    }
}

fn enter() -> io::Result<()> {
    let previous = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        let _ = leave();
        previous(info);
    }));

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, Hide)
}

fn leave() -> io::Result<()> {
    let cleared = write_out(&format!("{KEYS_OFF}{MOUSE_OFF}{CLEAR_IMAGES}"));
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

fn reduced_command(reduced: &Reduced, image: &SharedImage, id: u32, level: u32) -> String {
    let (width, height) = reduced.size();
    let (column, row) = reduced.first_cell();
    let (columns, rows) = reduced.cells();
    let size = image.size;
    let name = base64(image.name.as_bytes());

    let cursor = format!("\x1b[{};{}H", row + 1, column + 1);
    let bits = Format::Rgb as u32;
    let pixels = format!("f={bits},t=s,o=z,s={width},v={height},S={size}");
    let place = format!("c={columns},r={rows},z={level},C=1");

    format!("{cursor}\x1b_Ga=T,{pixels},i={id},p=1,{place},q=2;{name}\x1b\\")
}

impl Grid {
    fn cells(&self) -> (usize, usize) {
        (self.columns.into(), self.rows.into())
    }

    fn read() -> io::Result<Grid> {
        let window = window_size()?;

        Ok(Grid {
            columns: window.columns,
            rows: window.rows,
            width: window.width,
            height: window.height,
        })
    }

    fn cell(&self, told: Option<(f64, f64)>) -> (f64, f64) {
        let (columns, rows) = (f64::from(self.columns), f64::from(self.rows));
        let (width, height) = (f64::from(self.width), f64::from(self.height));

        let fits = |count: f64, size: f64, whole: f64| {
            let covered = count * size;

            covered <= whole && covered >= whole * CELLS_SHARE_MIN
        };

        match told {
            Some(cell) if fits(columns, cell.0, width) && fits(rows, cell.1, height) => cell,
            _ => (width / columns, height / rows),
        }
    }

    fn size(&self, cell: (f64, f64)) -> (usize, usize) {
        let width = f64::from(self.columns) * cell.0;
        let height = f64::from(self.rows) * cell.1;

        (width.round() as usize, height.round() as usize)
    }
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

    fn command(
        &self,
        image: &SharedImage,
        place: Rect,
        format: Format,
        id: u32,
        level: u32,
    ) -> String {
        let column = (place.x / self.cell.0).floor();
        let row = (place.y / self.cell.1).floor();
        let left = (place.x - column * self.cell.0).round();
        let top = (place.y - row * self.cell.1).round();

        let (width, height) = (place.width as usize, place.height as usize);
        let size = image.size;
        let name = base64(image.name.as_bytes());

        let cursor = format!("\x1b[{};{}H", row + 1.0, column + 1.0);
        let bits = format as u32;
        let pixels = format!("f={bits},t=s,o=z,s={width},v={height},S={size}");
        let place = format!("X={left},Y={top},z={level},C=1");

        format!("{cursor}\x1b_Ga=T,{pixels},i={id},p=1,{place},q=2;{name}\x1b\\")
    }
}

impl SharedImage {
    fn new(count: u32, pixels: &[u8]) -> io::Result<SharedImage> {
        assert!(!pixels.is_empty());

        let name = CString::new(format!("/rxb-{}-{count}", process::id()))?;
        let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
        let file = unsafe { libc::shm_open(name.as_ptr(), flags, 0o600 as libc::c_uint) };

        if file < 0 {
            return Err(io::Error::last_os_error());
        }

        let image = SharedImage {
            name,
            size: zlib::stored_size(pixels.len()),
            sent_at: Instant::now(),
        };
        let filled = fill(file, pixels);
        unsafe { libc::close(file) };

        if let Err(err) = filled {
            image.remove();
            return Err(err);
        }

        Ok(image)
    }

    fn is_read(&self) -> bool {
        let file = unsafe { libc::shm_open(self.name.as_ptr(), libc::O_RDONLY) };

        if file < 0 {
            return io::Error::last_os_error().kind() == io::ErrorKind::NotFound;
        }

        unsafe { libc::close(file) };

        false
    }

    fn is_late(&self) -> bool {
        self.sent_at.elapsed() >= READ_WAIT_MAX
    }

    fn remove(&self) {
        unsafe { libc::shm_unlink(self.name.as_ptr()) };
    }
}

fn fill(file: i32, pixels: &[u8]) -> io::Result<()> {
    let size = zlib::stored_size(pixels.len());
    let file_size = libc::off_t::try_from(size).map_err(io::Error::other)?;

    if unsafe { libc::ftruncate(file, file_size) } != 0 {
        return Err(io::Error::last_os_error());
    }

    let access = libc::PROT_READ | libc::PROT_WRITE;
    let memory = unsafe { libc::mmap(ptr::null_mut(), size, access, libc::MAP_SHARED, file, 0) };

    if memory == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }

    unsafe {
        zlib::store(pixels, slice::from_raw_parts_mut(memory.cast(), size));
        libc::munmap(memory, size);
    }

    Ok(())
}

fn write_out(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout();

    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let group = |chunk: &[u8]| {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);

        (0..4)
            .map(move |index| {
                let letter = LETTERS[(bits >> (18 - 6 * index) & 63) as usize];

                if index <= chunk.len() {
                    char::from(letter)
                } else {
                    '='
                }
            })
            .collect::<String>()
    };

    bytes.chunks(3).map(group).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded() {
        assert_eq!(base64(b"/rxb-1-23"), "L3J4Yi0xLTIz");
        assert_eq!(base64(b"/rxb-1-2"), "L3J4Yi0xLTI=");
        assert_eq!(base64(b"/rxb-1-"), "L3J4Yi0xLQ==");
    }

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
        let image = SharedImage {
            name: c"/rxb".to_owned(),
            size: 80_011,
            sent_at: Instant::now(),
        };

        assert_eq!(
            layout.command(&image, layout.screen, Format::Rgb, 2, 7),
            "\x1b[3;3H\x1b_Ga=T,f=24,t=s,o=z,s=100,v=200,S=80011,i=2,p=1,X=5,Y=0,z=7,C=1,q=2;\
             L3J4Yg==\x1b\\"
        );
    }

    #[test]
    fn space_left_of_a_cell_is_not_part_of_the_cells() {
        let grid = Grid {
            columns: 102,
            rows: 73,
            width: 1644,
            height: 2422,
        };

        assert_eq!(grid.cell(Some((16.0, 33.0))), (16.0, 33.0));
        assert_eq!(grid.size((16.0, 33.0)), (1632, 2409));

        let divided = (1644.0 / 102.0, 2422.0 / 73.0);
        assert_eq!(grid.cell(None), divided);
        assert_eq!(grid.cell(Some((8.0, 16.0))), divided);
        assert_eq!(grid.cell(Some((17.0, 33.0))), divided);
        assert_eq!(grid.size(divided), (1644, 2422));

        let padded = Grid {
            columns: 30,
            rows: 20,
            width: 503,
            height: 700,
        };
        assert_eq!(padded.cell(Some((16.0, 35.0))), (16.0, 35.0));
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
