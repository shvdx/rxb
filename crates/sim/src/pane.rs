use std::{
    ffi::CString,
    io::{self, IsTerminal, Write},
    panic, process, ptr, slice, thread,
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

use crate::{
    canvas::{Canvas, Color, Rect, Text},
    finger::Point,
    input::{ASK_CELL, Event, MOUSE_OFF, MOUSE_ON, Reader},
    screen::Screen,
    skin::{Position, Skin, Usage},
    zlib,
};

const CHECK_WAIT_MAX: Duration = Duration::from_secs(1);
const CELL_WAIT_MAX: Duration = Duration::from_millis(200);
const READ_WAIT_MAX: Duration = Duration::from_secs(5);
const READ_CHECK: Duration = Duration::from_millis(5);
const CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

const BAR_ROWS: f64 = 2.0;
const NO_THEME: Color = (128, 128, 128);

const SHARP_PIXELS_MAX: usize = 600_000;
const MOVING_ROWS: f64 = 0.25;
const MOVING: Duration = Duration::from_millis(150);

const BODY_ID: u32 = 1;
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
    position: Position,
    screen: Rect,
    corners: Option<Vec<u8>>,
    half: Option<Half>,
    is_live: bool,
}

struct Half {
    cells: Rect,
    size: (usize, usize),

    offset: (usize, usize),
    screen: (usize, usize),
    corners: Option<Vec<u8>>,
}

pub struct Pane {
    title: String,
    system: String,
    skin: Skin,
    reader: Reader,

    grid: Grid,
    asked_at: Instant,

    pressed: Option<Usage>,
    note: Option<String>,

    layout: Option<Layout>,
    is_body_old: bool,
    is_soft: bool,
    moved_at: Option<Instant>,
    last_half: Vec<u8>,

    sent: Vec<SharedImage>,
    sent_count: u32,
}

impl Pane {
    pub fn open(title: &str, system: &str, skin: Skin) -> io::Result<Pane> {
        if !io::stdout().is_terminal() {
            return Err(io::Error::other("the screen needs a terminal"));
        }

        let reader = Reader::open()?;
        let grid = Grid::read()?;

        enter()?;
        theme::load();

        let mut pane = Pane {
            title: title.to_owned(),
            system: system.to_owned(),
            skin,
            reader,

            grid,
            asked_at: Instant::now(),

            pressed: None,
            note: None,

            layout: None,
            is_body_old: false,
            is_soft: false,
            moved_at: None,
            last_half: Vec::new(),

            sent: Vec::new(),
            sent_count: 0,
        };

        let checked = pane.check_images();
        let started = checked.and_then(|()| write_out(MOUSE_ON));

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

    fn share(&mut self, pixels: &[u8]) -> io::Result<SharedImage> {
        self.sent_count += 1;

        SharedImage::new(self.sent_count, pixels)
    }

    pub fn events(&mut self) -> io::Result<Vec<Event>> {
        let cell = self.layout.as_ref().map(|layout| layout.cell);

        self.reader.events(cell.unwrap_or((1.0, 1.0)))
    }

    pub fn refresh(&mut self) -> io::Result<bool> {
        self.sent.retain(|image| !image.is_read());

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
            write_out(CLEAR_IMAGES)?;
        }

        Ok(is_resized || is_late)
    }

    pub fn button_at(&self, event: Event) -> Option<Usage> {
        let layout = self.layout.as_ref()?;

        if layout.screen.has(event.x, event.y) {
            return None;
        }

        self.skin.button_at(layout.position, event.x, event.y)
    }

    pub fn is_on_screen(&self, event: Event) -> bool {
        let layout = self.layout.as_ref();

        layout.is_some_and(|layout| layout.screen.has(event.x, event.y))
    }

    pub fn point_of(&self, event: Event) -> Option<Point> {
        let screen = self.layout.as_ref()?.screen;

        if screen.width < 1.0 || screen.height < 1.0 {
            return None;
        }

        Some(Point {
            x: ((event.x - screen.x) / screen.width).clamp(0.0, 1.0),
            y: ((event.y - screen.y) / screen.height).clamp(0.0, 1.0),
        })
    }

    pub fn row_size(&self) -> Option<Point> {
        let layout = self.layout.as_ref()?;

        Some(Point {
            x: layout.cell.1 / layout.screen.width.max(1.0),
            y: layout.cell.1 / layout.screen.height.max(1.0),
        })
    }

    pub fn is_body_old(&self) -> bool {
        self.is_body_old
    }

    pub fn show_pressed(&mut self, pressed: Option<Usage>) {
        if self.pressed != pressed {
            self.pressed = pressed;
            self.is_body_old = true;
        }
    }

    pub fn show_note(&mut self, note: Option<String>) {
        if self.note != note {
            self.note = note;
            self.is_body_old = true;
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

    pub fn draw(&mut self, screen: &mut Screen, is_still: bool) -> io::Result<bool> {
        assert!(self.sent.is_empty());

        let is_live = screen.size().is_some();
        let mut output = String::new();

        let drawn_live = self.layout.as_ref().map(|layout| layout.is_live);

        if self.is_body_old || drawn_live != Some(is_live) {
            output = self.body_command(is_live)?;
            self.is_body_old = false;
        }

        if is_live {
            output += &self.screen_command(screen, is_still)?;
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

        let cell = self.grid.cell(self.reader.cell());
        let window = self.grid.size(cell);
        let (width, height) = (window.0 as f64, window.1 as f64);

        let bar = BAR_ROWS * cell.1;
        let position = self.skin.fit(Rect {
            x: cell.0,
            y: bar,
            width: (width - 2.0 * cell.0).max(0.0),
            height: (height - 2.0 * bar).max(0.0),
        });
        let position = position.moved(even_shift(self.skin.screen_at(position), cell));
        let screen = even_size(self.skin.screen_at(position));
        let has_room = screen.width >= 1.0 && screen.height >= 1.0;

        let layout = Layout {
            window,
            cell,
            position,
            screen,
            corners: match has_room {
                true => self
                    .skin
                    .corners(screen.width as usize, screen.height as usize)?,
                false => None,
            },
            half: self.half_of(screen, cell)?,
            is_live,
        };
        let mut canvas = Canvas::new(layout.window.0, layout.window.1)?;

        if has_room {
            self.skin.draw(&mut canvas, position, cell.1, self.pressed);
        }

        self.draw_header(&mut canvas, &layout)?;
        self.draw_footer(&mut canvas, &layout)?;

        let image = self.share(&canvas.into_pixels()?)?;
        let command = layout.command(&image, layout.whole(), BODY_ID, 0);

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(command)
    }

    fn half_of(&self, screen: Rect, cell: (f64, f64)) -> io::Result<Option<Half>> {
        let (width, height) = (screen.width as usize, screen.height as usize);

        if width * height <= SHARP_PIXELS_MAX {
            return Ok(None);
        }

        let cells = cells_around(screen, cell);
        let left = screen.x - cells.x * cell.0;
        let top = screen.y - cells.y * cell.1;
        let screen = (width / 2, height / 2);

        Ok(Some(Half {
            cells,
            size: (
                (cells.width * cell.0 / 2.0).round() as usize,
                (cells.height * cell.1 / 2.0).round() as usize,
            ),

            offset: (left as usize / 2, top as usize / 2),
            screen,
            corners: self.skin.corners(screen.0, screen.1)?,
        }))
    }

    fn draw_header(&self, canvas: &mut Canvas, layout: &Layout) -> io::Result<()> {
        let colors = theme::tints();
        let (gap, size) = (layout.cell.0, layout.cell.1 * 0.8);
        let center = layout.cell.1 * BAR_ROWS / 2.0;
        let width = layout.window.0 as f64;

        let title = Text::new(&self.title, size, true)?;
        let system = Text::new(&self.system, size, false)?;
        let status = Text::new(
            if layout.is_live { "live" } else { "starting" },
            size,
            false,
        )?;

        let system_x = 2.0 * gap + title.width + gap;
        let status_x = width - 2.0 * gap - status.width;
        let dot = size * 0.45;
        let dot_x = status_x - gap - dot;

        canvas.text(&title, 2.0 * gap, center, rgb(colors.text));

        if system_x + system.width + gap <= width {
            canvas.text(&system, system_x, center, rgb(colors.muted));
        }

        if system_x + system.width + 2.0 * gap <= dot_x {
            let [green, yellow, ..] = colors.tab_bands;
            let color = if layout.is_live { green.0 } else { yellow.0 };
            let place = Rect {
                x: dot_x,
                y: center - dot / 2.0,
                width: dot,
                height: dot,
            };

            canvas.dot(place, rgb(color));
            canvas.text(&status, status_x, center, rgb(colors.muted));
        }

        Ok(())
    }

    fn draw_footer(&self, canvas: &mut Canvas, layout: &Layout) -> io::Result<()> {
        let colors = theme::tints();
        let (text, color) = match &self.note {
            Some(note) => (note.as_str(), colors.conflict_band.0),
            None => ("ctrl+q quit", colors.muted),
        };

        let text = Text::new(text, layout.cell.1 * 0.7, false)?;
        let (width, height) = (layout.window.0 as f64, layout.window.1 as f64);

        if height >= 2.0 * BAR_ROWS * layout.cell.1 {
            let x = ((width - text.width) / 2.0).max(layout.cell.0);
            let center = height - layout.cell.1 * BAR_ROWS / 2.0;

            canvas.text(&text, x, center, rgb(color));
        }

        Ok(())
    }

    fn screen_command(&mut self, screen: &mut Screen, is_still: bool) -> io::Result<String> {
        let Some(layout) = self.layout.take() else {
            return Ok(String::new());
        };
        let place = layout.screen;

        if place.width < 1.0 || place.height < 1.0 {
            self.layout = Some(layout);
            return Ok(String::new());
        }

        let soft = match &layout.half {
            Some(half) if !is_still => self.moving_pixels(screen, half)?,
            _ => None,
        };
        self.is_soft = soft.is_some();

        let pixels = match soft {
            Some(pixels) => pixels,
            None => screen.copy_scaled(
                place.width as usize,
                place.height as usize,
                layout.corners.as_deref(),
            )?,
        };
        let image = self.share(&pixels)?;

        let [id, old_id] = match self.sent_count % 2 {
            0 => SCREEN_IDS,
            _ => [SCREEN_IDS[1], SCREEN_IDS[0]],
        };
        let show = match &layout.half {
            Some(half) if self.is_soft => half.command(&image, id, self.sent_count),
            _ => layout.command(&image, place, id, self.sent_count),
        };

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(format!("{show}\x1b_Ga=d,d=I,i={old_id},q=2\x1b\\"))
    }

    fn moving_pixels(&mut self, screen: &mut Screen, half: &Half) -> io::Result<Option<Vec<u8>>> {
        let (width, height) = half.screen;
        let pixels = screen.copy_scaled(width, height, half.corners.as_deref())?;

        if moved_rows(&self.last_half, &pixels, width * 4) > MOVING_ROWS {
            self.moved_at = Some(Instant::now());
        }

        let is_moving = self.moved_at.is_some_and(|at| at.elapsed() < MOVING);

        let padded = is_moving.then(|| half.padded(&pixels));
        self.last_half = pixels;

        Ok(padded)
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.remove_sent();

        leave()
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
    let cleared = write_out(&format!("{MOUSE_OFF}{CLEAR_IMAGES}"));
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

fn cells_around(rect: Rect, cell: (f64, f64)) -> Rect {
    let x = (rect.x / cell.0).floor();
    let y = (rect.y / cell.1).floor();

    let even = |count: f64, size: f64| match (count * size) as usize % 2 {
        0 => count,
        _ => count + 1.0,
    };

    Rect {
        x,
        y,
        width: even(((rect.x + rect.width) / cell.0).ceil() - x, cell.0),
        height: even(((rect.y + rect.height) / cell.1).ceil() - y, cell.1),
    }
}

fn even_shift(rect: Rect, cell: (f64, f64)) -> (f64, f64) {
    let left = rect.x - (rect.x / cell.0).floor() * cell.0;
    let top = rect.y - (rect.y / cell.1).floor() * cell.1;

    (-(left.floor() % 2.0), -(top.floor() % 2.0))
}

fn even_size(rect: Rect) -> Rect {
    Rect {
        width: rect.width + rect.width % 2.0,
        height: rect.height + rect.height % 2.0,
        ..rect
    }
}

impl Grid {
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

        match told {
            Some(cell)
                if (width / cell.0).floor() == columns && (height / cell.1).floor() == rows =>
            {
                cell
            }
            _ => (width / columns, height / rows),
        }
    }

    fn size(&self, cell: (f64, f64)) -> (usize, usize) {
        let width = f64::from(self.columns) * cell.0;
        let height = f64::from(self.rows) * cell.1;

        (width.round() as usize, height.round() as usize)
    }
}

impl Half {
    fn padded(&self, pixels: &[u8]) -> Vec<u8> {
        let row_bytes = self.screen.0 * 4;
        let target_bytes = self.size.0 * 4;
        let left = self.offset.0 * 4;

        assert!(left + row_bytes <= target_bytes);
        assert!(self.offset.1 + self.screen.1 <= self.size.1);

        let mut target = vec![0; target_bytes * self.size.1];
        let rows = target.chunks_exact_mut(target_bytes).skip(self.offset.1);

        for (target, source) in rows.zip(pixels.chunks_exact(row_bytes)) {
            target[left..left + row_bytes].copy_from_slice(source);
        }

        target
    }

    fn command(&self, image: &SharedImage, id: u32, level: u32) -> String {
        let (width, height) = self.size;
        let size = image.size;
        let name = base64(image.name.as_bytes());

        let cells = self.cells;
        let cursor = format!("\x1b[{};{}H", cells.y + 1.0, cells.x + 1.0);
        let pixels = format!("f=32,t=s,o=z,s={width},v={height},S={size}");
        let place = format!("c={},r={},z={level},C=1", cells.width, cells.height);

        format!("{cursor}\x1b_Ga=T,{pixels},i={id},p=1,{place},q=2;{name}\x1b\\")
    }
}

fn rgb(color: ThemeColor) -> Color {
    match color {
        ThemeColor::Rgb(red, green, blue) => (red, green, blue),
        _ => NO_THEME,
    }
}

impl Layout {
    fn whole(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: self.window.0 as f64,
            height: self.window.1 as f64,
        }
    }

    fn command(&self, image: &SharedImage, place: Rect, id: u32, level: u32) -> String {
        let column = (place.x / self.cell.0).floor();
        let row = (place.y / self.cell.1).floor();
        let left = (place.x - column * self.cell.0).round();
        let top = (place.y - row * self.cell.1).round();

        let (width, height) = (place.width as usize, place.height as usize);
        let size = image.size;
        let name = base64(image.name.as_bytes());

        let cursor = format!("\x1b[{};{}H", row + 1.0, column + 1.0);
        let pixels = format!("f=32,t=s,o=z,s={width},v={height},S={size}");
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
            position: Position::default(),
            screen: Rect {
                x: 21.0,
                y: 32.0,
                width: 100.0,
                height: 200.0,
            },
            corners: None,
            half: None,
            is_live: true,
        };
        let image = SharedImage {
            name: c"/rxb".to_owned(),
            size: 80_011,
            sent_at: Instant::now(),
        };

        assert_eq!(
            layout.command(&image, layout.screen, 2, 7),
            "\x1b[3;3H\x1b_Ga=T,f=32,t=s,o=z,s=100,v=200,S=80011,i=2,p=1,X=5,Y=0,z=7,C=1,q=2;\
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
    }

    #[test]
    fn a_blinking_cursor_is_not_movement() {
        let before = vec![0; 100 * 8];
        let mut after = before.clone();
        after[8 * 40..8 * 45].fill(1);

        assert_eq!(moved_rows(&before, &after, 8), 0.05);
        assert_eq!(moved_rows(&before, &before, 8), 0.0);
        assert_eq!(moved_rows(&[], &after, 8), 0.0);
        assert_eq!(moved_rows(&before, &[1; 800], 8), 1.0);
    }

    #[test]
    fn a_half_picture_covers_the_same_pixels() {
        let cell = (17.0, 34.0);
        let screen = Rect {
            x: 141.0,
            y: 103.0,
            width: 700.0,
            height: 1500.0,
        };

        let shift = even_shift(screen, cell);
        let screen = Rect {
            x: screen.x + shift.0,
            y: screen.y + shift.1,
            ..screen
        };
        let cells = cells_around(screen, cell);

        assert_eq!((screen.x - cells.x * cell.0) % 2.0, 0.0);
        assert_eq!((screen.y - cells.y * cell.1) % 2.0, 0.0);
        assert_eq!((cells.width * cell.0) % 2.0, 0.0);
        assert!(cells.x * cell.0 <= screen.x);
        assert!((cells.x + cells.width) * cell.0 >= screen.x + screen.width);
    }

    #[test]
    fn a_screen_has_an_even_size() {
        let screen = Rect {
            x: 141.0,
            y: 103.0,
            width: 700.0,
            height: 1501.0,
        };

        let even = even_size(screen);
        assert_eq!((even.x, even.y), (141.0, 103.0));
        assert_eq!((even.width, even.height), (700.0, 1502.0));
    }

    #[test]
    fn a_half_picture_is_padded_with_nothing() {
        let half = Half {
            cells: Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            size: (3, 2),
            offset: (1, 1),
            screen: (1, 1),
            corners: None,
        };

        let mut expected = vec![0; 24];
        expected[16..20].copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(half.padded(&[1, 2, 3, 4]), expected);
    }
}
