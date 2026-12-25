mod events;

pub use events::Events;

use std::sync::{
    RwLock,
    atomic::{AtomicBool, Ordering},
};

use ratatui::style::{Color, Style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tints {
    pub add: Color,
    pub del: Color,
    pub add_mark: Color,
    pub del_mark: Color,

    pub select: Color,
    pub conflict_select: Color,
    pub staged_select: Color,
    pub branch_select: Color,

    pub background: Color,
    pub text: Color,
    pub muted: Color,
    pub rule: Color,
    pub found: Color,

    pub conflict_band: (Color, Color),
    pub staged_band: (Color, Color),
    pub branch_band: (Color, Color),
    pub tab_bands: [(Color, Color); 4],
}

impl Tints {
    pub fn mark(self, bg: Option<Color>) -> Option<Color> {
        match bg {
            Some(bg) if bg == self.add => Some(self.add_mark),
            Some(bg) if bg == self.del => Some(self.del_mark),
            _ => bg,
        }
    }
}

pub const ASK_COLORS: &str = "\x1b]10;?\x1b\\\x1b]11;?\x1b\\\
    \x1b]4;1;?\x1b\\\x1b]4;2;?\x1b\\\x1b]4;4;?\x1b\\\x1b]4;3;?\x1b\\\
    \x1b]4;5;?\x1b\\";
const ASK_END: &str = "\x1b[c";

const FALLBACK: Tints = Tints {
    add: Color::Rgb(0x17, 0x33, 0x24),
    del: Color::Rgb(0x3d, 0x1a, 0x1e),
    add_mark: Color::Rgb(0x2a, 0x5c, 0x40),
    del_mark: Color::Rgb(0x6e, 0x2c, 0x33),

    select: Color::Rgb(0x1e, 0x2e, 0x4a),
    conflict_select: Color::Rgb(0x4a, 0x1e, 0x22),
    staged_select: Color::Rgb(0x1c, 0x40, 0x2c),
    branch_select: Color::Rgb(0x3e, 0x22, 0x48),

    background: Color::Reset,
    text: Color::Reset,
    muted: Color::DarkGray,
    rule: Color::DarkGray,
    found: Color::Rgb(0x4a, 0x40, 0x12),

    conflict_band: (Color::Red, Color::Reset),
    staged_band: (Color::Green, Color::Reset),
    branch_band: (Color::Magenta, Color::Reset),
    tab_bands: [
        (Color::Green, Color::Reset),
        (Color::Yellow, Color::Reset),
        (Color::Blue, Color::Reset),
        (Color::Magenta, Color::Reset),
    ],
};

static TINTS: RwLock<Tints> = RwLock::new(FALLBACK);
static ANSWERS: AtomicBool = AtomicBool::new(false);

pub fn load() {
    if let Some(fresh) = query() {
        *TINTS.write().expect("tints lock") = fresh;
        ANSWERS.store(true, Ordering::Relaxed);
    }
}

pub fn reload() -> bool {
    if !ANSWERS.load(Ordering::Relaxed) {
        return false;
    }

    query().is_some_and(replace)
}

pub fn update(reply: &str) -> bool {
    read(reply).is_some_and(replace)
}

fn replace(fresh: Tints) -> bool {
    let mut tints = TINTS.write().expect("tints lock");
    let changed = *tints != fresh;

    *tints = fresh;

    changed
}

pub fn tints() -> Tints {
    *TINTS.read().expect("tints lock")
}

pub fn muted() -> Style {
    Style::new().fg(tints().muted)
}

pub fn rule() -> Style {
    Style::new().fg(tints().rule)
}

fn query() -> Option<Tints> {
    let reply = tty::ask(format!("{ASK_COLORS}{ASK_END}").as_bytes())?;

    read(&reply)
}

fn read(reply: &str) -> Option<Tints> {
    let fg = rgb(reply, "]10;")?;
    let bg = rgb(reply, "]11;")?;
    let is_light = luminance(bg) > luminance(fg);
    let pick = if is_light { 1 } else { 2 };

    let red = rgb(reply, "]4;1;")?;
    let green = rgb(reply, "]4;2;")?;
    let blue = rgb(reply, "]4;4;")?;
    let yellow = rgb(reply, "]4;3;")?;
    let magenta = rgb(reply, "]4;5;").unwrap_or(blue);

    Some(Tints {
        add: mix(bg, green, 1, 5),
        del: mix(bg, red, 1, 5),
        add_mark: mix(bg, green, 2, 5),
        del_mark: mix(bg, red, 2, 5),

        select: mix(bg, blue, pick, 5),
        conflict_select: mix(bg, red, pick, 5),
        staged_select: mix(bg, green, pick, 5),
        branch_select: mix(bg, magenta, pick, 5),

        background: Color::Rgb(bg.0, bg.1, bg.2),
        text: Color::Rgb(fg.0, fg.1, fg.2),
        muted: mix(bg, fg, 3, 5),
        rule: mix(bg, fg, 2, 5),
        found: mix(bg, yellow, 2, 5),

        conflict_band: solid(red, fg, bg),
        staged_band: solid(green, fg, bg),
        branch_band: solid(magenta, fg, bg),
        tab_bands: [
            solid(green, fg, bg),
            solid(yellow, fg, bg),
            solid(blue, fg, bg),
            solid(magenta, fg, bg),
        ],
    })
}

fn rgb(reply: &str, key: &str) -> Option<(u8, u8, u8)> {
    let start = reply.find(key)? + key.len();
    let body = reply[start..].strip_prefix("rgb:")?;
    let end = body.find(['\x1b', '\x07'])?;
    let mut parts = body[..end].split('/').map(channel);

    Some((parts.next()??, parts.next()??, parts.next()??))
}

fn channel(hex: &str) -> Option<u8> {
    if hex.is_empty() || hex.len() > 4 {
        return None;
    }

    let value = u32::from_str_radix(hex, 16).ok()?;
    let max = (1u32 << (4 * hex.len())) - 1;

    Some((value * 255 / max) as u8)
}

fn luminance((r, g, b): (u8, u8, u8)) -> f32 {
    let linear = |c: u8| {
        let c = c as f32 / 255.0;

        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };

    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

fn mix(bg: (u8, u8, u8), fg: (u8, u8, u8), part: u16, whole: u16) -> Color {
    assert!(whole > 0);
    assert!(part <= whole);

    let blend =
        |back: u8, front: u8| ((back as u16 * (whole - part) + front as u16 * part) / whole) as u8;

    Color::Rgb(blend(bg.0, fg.0), blend(bg.1, fg.1), blend(bg.2, fg.2))
}

fn solid(color: (u8, u8, u8), fg: (u8, u8, u8), bg: (u8, u8, u8)) -> (Color, Color) {
    let (r, g, b) = color;

    (Color::Rgb(r, g, b), readable_on(color, fg, bg))
}

fn readable_on(surface: (u8, u8, u8), fg: (u8, u8, u8), bg: (u8, u8, u8)) -> Color {
    let (r, g, b) = if contrast(surface, fg) >= contrast(surface, bg) {
        fg
    } else {
        bg
    };

    Color::Rgb(r, g, b)
}

fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));

    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(unix)]
mod tty {
    use std::{
        fs::OpenOptions,
        io::{Read, Write},
        os::fd::AsRawFd,
        time::{Duration, Instant},
    };

    const WAIT: Duration = Duration::from_millis(200);

    pub fn ask(query: &[u8]) -> Option<String> {
        let mut tty = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .ok()?;

        tty.write_all(query).ok()?;
        tty.flush().ok()?;

        let deadline = Instant::now() + WAIT;
        let mut reply = Vec::new();
        let mut chunk = [0u8; 512];

        while !answered(&reply) {
            let left = deadline.checked_duration_since(Instant::now())?;

            if !readable(tty.as_raw_fd(), left) {
                return None;
            }

            let count = tty.read(&mut chunk).ok()?;

            if count == 0 {
                return None;
            }

            reply.extend_from_slice(&chunk[..count]);
        }

        String::from_utf8(reply).ok()
    }

    fn answered(reply: &[u8]) -> bool {
        let Some(at) = reply.windows(3).position(|window| window == b"\x1b[?") else {
            return false;
        };

        reply[at..].contains(&b'c')
    }

    fn readable(fd: i32, wait: Duration) -> bool {
        let mut poll = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = wait.as_millis().min(i32::MAX as u128) as i32;

        unsafe { libc::poll(&mut poll, 1, ms) > 0 }
    }
}

#[cfg(not(unix))]
mod tty {
    pub fn ask(_: &[u8]) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_replies_in_any_width_and_terminator() {
        let reply = "\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b]4;1;rgb:f3/8b/a8\x07\
                     \x1b]4;2;rgb:a/e/a\x1b\\\x1b[?62;22c";
        assert_eq!(rgb(reply, "]11;"), Some((0x1e, 0x1e, 0x2e)));
        assert_eq!(rgb(reply, "]4;1;"), Some((0xf3, 0x8b, 0xa8)));
        assert_eq!(rgb(reply, "]4;2;"), Some((0xaa, 0xee, 0xaa)));
        assert_eq!(rgb(reply, "]4;3;"), None);
    }

    #[test]
    fn band_text_picks_the_higher_contrast_side() {
        let light_fg = (0x1a, 0x1a, 0x1a);
        let light_bg = (0xfa, 0xfa, 0xfa);
        assert_eq!(
            readable_on((0x1a, 0x8a, 0x6a), light_fg, light_bg),
            Color::Rgb(0xfa, 0xfa, 0xfa)
        );

        let dark_fg = (0xff, 0xff, 0xff);
        let dark_bg = (0x10, 0x10, 0x10);
        assert_eq!(
            readable_on((0x99, 0xff, 0xe4), dark_fg, dark_bg),
            Color::Rgb(0x10, 0x10, 0x10)
        );
        assert_eq!(
            readable_on((0x20, 0x30, 0x60), dark_fg, dark_bg),
            Color::Rgb(0xff, 0xff, 0xff)
        );
    }

    #[test]
    fn mix_moves_part_of_whole_toward_fg() {
        assert_eq!(mix((0, 0, 0), (255, 100, 5), 1, 5), Color::Rgb(51, 20, 1));
        assert_eq!(mix((0, 0, 0), (255, 100, 5), 2, 5), Color::Rgb(102, 40, 2));
        assert_eq!(
            mix((10, 10, 10), (255, 100, 5), 0, 5),
            Color::Rgb(10, 10, 10)
        );
        assert_eq!(
            mix((250, 250, 250), (26, 26, 26), 1, 8),
            Color::Rgb(222, 222, 222)
        );
    }

    #[test]
    fn mark_follows_the_row_tint() {
        let t = FALLBACK;
        assert_eq!(t.mark(Some(t.add)), Some(t.add_mark));
        assert_eq!(t.mark(Some(t.del)), Some(t.del_mark));
        assert_eq!(t.mark(None), None);
    }
}
