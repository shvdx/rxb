use std::{
    ffi::CString,
    io::{self, IsTerminal, Write},
    panic, process, ptr, thread,
    time::{Duration, Instant},
};

use ratatui::{
    crossterm::{
        cursor::{Hide, Show},
        event::{self, Event, KeyCode, KeyModifiers},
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
    screen::Screen,
    skin::Skin,
};

const CHECK_WAIT_MAX: Duration = Duration::from_secs(1);
const READ_WAIT_MAX: Duration = Duration::from_secs(5);
const READ_CHECK: Duration = Duration::from_millis(5);
const CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

const BAR_ROWS: f64 = 2.0;
const NO_THEME: Color = (128, 128, 128);

const BODY_ID: u32 = 1;
const SCREEN_IDS: [u32; 2] = [2, 3];

pub enum Request {
    Nothing,
    Redraw,
    Quit,
}

struct SharedImage {
    name: CString,
    sent_at: Instant,
}

struct Layout {
    window: (usize, usize),
    cell: (f64, f64),
    screen: Rect,
    corners: Option<Vec<u8>>,
    is_live: bool,
}

pub struct Pane {
    title: String,
    system: String,
    skin: Skin,

    layout: Option<Layout>,
    sent: Vec<SharedImage>,
    sent_count: u32,
}

impl Pane {
    pub fn open(title: &str, system: &str, skin: Skin) -> io::Result<Pane> {
        if !io::stdout().is_terminal() {
            return Err(io::Error::other("the screen needs a terminal"));
        }

        enter()?;
        theme::load();

        let mut pane = Pane {
            title: title.to_owned(),
            system: system.to_owned(),
            skin,

            layout: None,
            sent: Vec::new(),
            sent_count: 0,
        };

        match pane.check_images() {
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
            "\x1b_Ga=q,i=1,f=32,t=s,s=1,v=1,S=4,q=2;{name}\x1b\\"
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

    fn share(&mut self, pixels: &[u8]) -> io::Result<SharedImage> {
        self.sent_count += 1;

        SharedImage::new(self.sent_count, pixels)
    }

    pub fn request(&mut self) -> io::Result<Request> {
        let mut request = Request::Nothing;

        while event::poll(Duration::ZERO)? {
            match event::read()? {
                Event::Key(key) if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let KeyCode::Char('q' | 'c') = key.code {
                        return Ok(Request::Quit);
                    }
                }
                Event::Resize(..) => request = Request::Redraw,
                _ => {}
            }
        }

        self.sent.retain(|image| !image.is_read());

        if self.sent.iter().any(SharedImage::is_late) {
            request = Request::Redraw;
        }

        if let Request::Redraw = request {
            self.remove_sent();
            self.layout = None;
            write_out(CLEAR_IMAGES)?;
        }

        Ok(request)
    }

    fn remove_sent(&mut self) {
        for image in self.sent.drain(..) {
            image.remove();
        }
    }

    pub fn is_ready(&self) -> bool {
        self.sent.is_empty()
    }

    pub fn draw(&mut self, screen: &mut Screen) -> io::Result<bool> {
        assert!(self.sent.is_empty());

        let is_live = screen.size().is_some();
        let mut output = String::new();

        if self.layout.as_ref().map(|layout| layout.is_live) != Some(is_live) {
            output = self.body_command(is_live)?;
        }

        if is_live {
            output += &self.screen_command(screen)?;
        }

        if !output.is_empty() {
            write_out(&format!("\x1b[?2026h{output}\x1b[?2026l"))?;
        }

        Ok(is_live)
    }

    fn body_command(&mut self, is_live: bool) -> io::Result<String> {
        let window = window_size()?;

        if window.width == 0 || window.height == 0 {
            return Err(io::Error::other(
                "this terminal doesn't say how large it is in pixels",
            ));
        }

        let (width, height) = (f64::from(window.width), f64::from(window.height));
        let cell = (
            width / f64::from(window.columns),
            height / f64::from(window.rows),
        );

        let bar = BAR_ROWS * cell.1;
        let position = self.skin.fit(Rect {
            x: cell.0,
            y: bar,
            width: (width - 2.0 * cell.0).max(0.0),
            height: (height - 2.0 * bar).max(0.0),
        });
        let screen = self.skin.screen_at(position);
        let has_room = screen.width >= 1.0 && screen.height >= 1.0;

        let layout = Layout {
            window: (window.width.into(), window.height.into()),
            cell,
            screen,
            corners: match has_room {
                true => self
                    .skin
                    .corners(screen.width as usize, screen.height as usize)?,
                false => None,
            },
            is_live,
        };
        let mut canvas = Canvas::new(layout.window.0, layout.window.1)?;

        if has_room {
            self.skin.draw(&mut canvas, position, cell.1);
        }

        self.draw_header(&mut canvas, &layout)?;
        draw_footer(&mut canvas, &layout)?;

        let image = self.share(&canvas.into_pixels()?)?;
        let command = layout.command(&image, layout.whole(), BODY_ID, 0);

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(command)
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

    fn screen_command(&mut self, screen: &mut Screen) -> io::Result<String> {
        let Some(layout) = self.layout.take() else {
            return Ok(String::new());
        };
        let place = layout.screen;

        if place.width < 1.0 || place.height < 1.0 {
            self.layout = Some(layout);
            return Ok(String::new());
        }

        let corners = layout.corners.as_deref();
        let pixels = screen.copy_scaled(place.width as usize, place.height as usize, corners)?;
        let image = self.share(&pixels)?;

        let [id, old_id] = match self.sent_count % 2 {
            0 => SCREEN_IDS,
            _ => [SCREEN_IDS[1], SCREEN_IDS[0]],
        };
        let show = layout.command(&image, place, id, self.sent_count);

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(format!("{show}\x1b_Ga=d,d=I,i={old_id},q=2\x1b\\"))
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
    let cleared = write_out(CLEAR_IMAGES);
    let left = execute!(io::stdout(), Show, LeaveAlternateScreen);

    cleared.and(left).and(disable_raw_mode())
}

fn draw_footer(canvas: &mut Canvas, layout: &Layout) -> io::Result<()> {
    let text = Text::new("ctrl+q quit", layout.cell.1 * 0.7, false)?;
    let (width, height) = (layout.window.0 as f64, layout.window.1 as f64);

    if text.width <= width && height >= 2.0 * BAR_ROWS * layout.cell.1 {
        let center = height - layout.cell.1 * BAR_ROWS / 2.0;
        let color = rgb(theme::tints().muted);

        canvas.text(&text, (width - text.width) / 2.0, center, color);
    }

    Ok(())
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
        let size = width * height * 4;
        let name = base64(image.name.as_bytes());

        let cursor = format!("\x1b[{};{}H", row + 1.0, column + 1.0);
        let pixels = format!("f=32,t=s,s={width},v={height},S={size}");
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
    let size = libc::off_t::try_from(pixels.len()).map_err(io::Error::other)?;

    if unsafe { libc::ftruncate(file, size) } != 0 {
        return Err(io::Error::last_os_error());
    }

    let access = libc::PROT_READ | libc::PROT_WRITE;
    let memory = unsafe {
        libc::mmap(
            ptr::null_mut(),
            pixels.len(),
            access,
            libc::MAP_SHARED,
            file,
            0,
        )
    };

    if memory == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }

    unsafe {
        ptr::copy_nonoverlapping(pixels.as_ptr(), memory.cast(), pixels.len());
        libc::munmap(memory, pixels.len());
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
            screen: Rect {
                x: 21.0,
                y: 32.0,
                width: 100.0,
                height: 200.0,
            },
            corners: None,
            is_live: true,
        };
        let image = SharedImage {
            name: c"/rxb".to_owned(),
            sent_at: Instant::now(),
        };

        assert_eq!(
            layout.command(&image, layout.screen, 2, 7),
            "\x1b[3;3H\x1b_Ga=T,f=32,t=s,s=100,v=200,S=80000,i=2,p=1,X=5,Y=0,z=7,C=1,q=2;\
             L3J4Yg==\x1b\\"
        );
    }
}
