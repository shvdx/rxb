use std::{
    io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};

use crate::{
    android::{
        emulator::{self, Emulator},
        grpc::{Connection, Event},
        keyboard::Keyboard,
        protobuf::{Message, Value, fields},
    },
    common::{
        device::Device,
        finger::{Phase, Touch},
        keys::Stroke,
        picture::{scale_rgb, to_whole},
        skin::{BACK, HOME, POWER, Usage},
        turn::Turn,
        typist::Clipboard,
    },
};

const RGB: u64 = 2;
const FIRST_SIZE: (usize, usize) = (600, 600);

const PRESSURE: u64 = 512;
const NEVER_EXPIRES: u64 = 1;

const KEY_DOWN: u64 = 0;
const KEY_UP: u64 = 1;

const CLIPBOARD_WAIT: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Picture {
    call: u32,
    count: u64,

    size: (usize, usize),
    turn: Turn,
    colors: Vec<u8>,

    error: Option<String>,
    is_closed: bool,
}

pub struct Droid {
    connection: Arc<Connection>,
    display: (u32, u32),
    input: Option<u32>,
    keyboard: Keyboard,

    picture: Arc<Mutex<Picture>>,
    changes: Receiver<()>,

    asked: (usize, usize),
    copied: u64,
    pixels: Vec<u8>,
    colors: Vec<u8>,
}

struct Frame<'a> {
    size: (usize, usize),
    turn: Turn,
    colors: &'a [u8],
}

impl Droid {
    pub fn connect(device: &Device) -> io::Result<(Droid, Emulator)> {
        let emulator = emulator::find(device)?;
        let picture = Arc::new(Mutex::new(Picture::default()));
        let shown = Arc::clone(&picture);
        let (sender, changes) = mpsc::sync_channel(1);

        let connection = Connection::open(emulator.port, &emulator.token, move |call, event| {
            take_event(&mut lock(&shown), call, event);
            let _ = sender.try_send(());
        })?;

        let mut droid = Droid {
            connection: Arc::new(connection),
            display: emulator.display,
            input: None,
            keyboard: Keyboard::new(&device.udid),

            picture,
            changes,

            asked: (0, 0),
            copied: 0,
            pixels: Vec::new(),
            colors: Vec::new(),
        };
        droid.ask(FIRST_SIZE)?;

        Ok((droid, emulator))
    }

    pub fn ask(&mut self, size: (usize, usize)) -> io::Result<()> {
        assert!(size.0 > 0);
        assert!(size.1 > 0);

        if self.asked == size {
            return Ok(());
        }

        let request = Message::default()
            .number(1, RGB)
            .number(3, size.0 as u64)
            .number(4, size.1 as u64);

        let call = self.connection.call("streamScreenshot")?;
        let old = std::mem::replace(&mut lock(&self.picture).call, call);

        if old != 0 {
            self.connection.cancel(old)?;
        }

        self.asked = size;
        self.connection.send(call, &request.done(), true)
    }

    pub fn is_booted(&self) -> bool {
        !lock(&self.picture).is_closed
    }

    pub fn has_changed(&self, wait: Duration) -> io::Result<bool> {
        let _ = self.changes.recv_timeout(wait);
        let picture = lock(&self.picture);

        match &picture.error {
            Some(error) if !picture.is_closed => Err(io::Error::other(error.clone())),
            _ => Ok(picture.count != self.copied),
        }
    }

    pub fn size(&self) -> Option<(usize, usize)> {
        let picture = lock(&self.picture);

        (!picture.colors.is_empty()).then_some(picture.size)
    }

    pub fn turn(&self) -> Turn {
        lock(&self.picture).turn
    }

    pub fn copy_scaled(&mut self, size: (usize, usize)) -> io::Result<&[u8]> {
        assert!(size.0 > 0);
        assert!(size.1 > 0);

        let picture = lock(&self.picture);

        if picture.colors.is_empty() {
            return Err(io::Error::other("the emulator has no screen yet"));
        }

        self.colors.resize(size.0 * size.1 * 3, 0);

        if !to_whole(&picture.colors, picture.size, &mut self.colors, size) {
            let source = (picture.colors.as_slice(), picture.size);
            scale_rgb(source, &mut self.pixels, (&mut self.colors, size))?;
        }

        self.copied = picture.count;

        Ok(&self.colors)
    }

    pub fn touch(&mut self, touch: Touch) -> io::Result<()> {
        let along = |part: f64, count: u32| {
            let last = f64::from(count.saturating_sub(1));

            (part.clamp(0.0, 1.0) * last).round() as u64
        };
        let pressure = if touch.phase == Phase::Up {
            0
        } else {
            PRESSURE
        };

        let contact = Message::default()
            .number(1, along(touch.at.x, self.display.0))
            .number(2, along(touch.at.y, self.display.1))
            .number(3, 1)
            .number(4, pressure)
            .number(7, NEVER_EXPIRES);
        let event = Message::default().message(2, Message::default().message(1, contact));

        self.send(&event.done())
    }

    pub fn button(&mut self, usage: Usage, is_down: bool) -> io::Result<()> {
        let name = match usage {
            BACK => "GoBack",
            HOME => "GoHome",
            POWER => "Power",
            _ => return Err(io::Error::other("Android has no such button")),
        };

        let phase = if is_down { KEY_DOWN } else { KEY_UP };
        let key = Message::default()
            .number(2, phase)
            .bytes(4, name.as_bytes());

        self.send(&Message::default().message(1, key).done())
    }

    pub fn key(&mut self, stroke: Stroke) -> io::Result<()> {
        self.keyboard.key(stroke)
    }

    pub fn input_error(&self) -> Option<String> {
        self.keyboard.error()
    }

    pub fn clipboard(&self) -> Clipboard {
        let connection = Arc::clone(&self.connection);

        Arc::new(move |text| {
            let call = connection.call("setClipboard")?;
            let content = Message::default().bytes(1, text.as_bytes());

            connection.send(call, &content.done(), true)?;
            thread::sleep(CLIPBOARD_WAIT);

            Ok(())
        })
    }

    fn send(&mut self, event: &[u8]) -> io::Result<()> {
        let input = match self.input {
            Some(input) => input,
            None => self.connection.call("streamInputEvent")?,
        };

        let sent = self.connection.send(input, event, false);
        self.input = sent.is_ok().then_some(input);

        sent
    }
}

fn lock(picture: &Mutex<Picture>) -> MutexGuard<'_, Picture> {
    picture.lock().unwrap_or_else(PoisonError::into_inner)
}

fn take_event(picture: &mut Picture, call: u32, event: Event) {
    match event {
        Event::Ended(_) if call == 0 => picture.is_closed = true,
        Event::Ended(reason) if call == picture.call => picture.error = Some(reason),
        Event::Message(bytes) if call == picture.call => {
            picture.count += 1;

            match read_frame(bytes) {
                Some(frame) => {
                    picture.size = frame.size;
                    picture.turn = frame.turn;
                    picture.colors.clear();
                    picture.colors.extend_from_slice(frame.colors);
                }
                None => picture.colors.fill(0),
            }
        }
        _ => {}
    }
}

fn read_frame(bytes: &[u8]) -> Option<Frame<'_>> {
    let mut size = (0, 0);
    let mut turn = 0;
    let mut colors = 0..0;

    for (field, value) in fields(bytes, 0..bytes.len()) {
        match (field, value) {
            (1, Value::Bytes(format)) => {
                for (field, value) in fields(bytes, format) {
                    match (field, value) {
                        (2, Value::Bytes(rotation)) => turn = first_number(bytes, rotation),
                        (3, Value::Number(width)) => size.0 = usize::try_from(width).ok()?,
                        (4, Value::Number(height)) => size.1 = usize::try_from(height).ok()?,
                        _ => {}
                    }
                }
            }
            (4, Value::Bytes(image)) => colors = image,
            _ => {}
        }
    }

    let colors = &bytes[colors];
    let is_whole = size.0.checked_mul(size.1)?.checked_mul(3)? == colors.len();

    (is_whole && !colors.is_empty()).then_some(Frame {
        size,
        turn: match turn {
            1 => Turn::Left,
            2 => Turn::Down,
            3 => Turn::Right,
            _ => Turn::Upright,
        },
        colors,
    })
}

fn first_number(bytes: &[u8], message: std::ops::Range<usize>) -> u64 {
    let mut found = fields(bytes, message).filter_map(|field| match field {
        (1, Value::Number(value)) => Some(value),
        _ => None,
    });

    found.next().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(turn: u64, size: (u64, u64), colors: &[u8]) -> Vec<u8> {
        let rotation = Message::default().number(1, turn);
        let format = Message::default()
            .number(1, RGB)
            .message(2, rotation)
            .number(3, size.0)
            .number(4, size.1);

        Message::default()
            .message(1, format)
            .bytes(4, colors)
            .done()
    }

    #[test]
    fn a_frame_is_shown_and_an_empty_one_is_black() {
        let mut picture = Picture {
            call: 3,
            ..Picture::default()
        };

        take_event(
            &mut picture,
            1,
            Event::Message(&message(0, (1, 1), &[9; 3])),
        );
        assert_eq!(picture.count, 0);

        take_event(
            &mut picture,
            3,
            Event::Message(&message(3, (2, 1), &[7; 6])),
        );
        assert_eq!((picture.size, picture.turn), ((2, 1), Turn::Right));
        assert_eq!(picture.colors, [7; 6]);

        take_event(&mut picture, 3, Event::Message(&message(0, (0, 0), &[])));
        assert_eq!((picture.count, picture.size), (2, (2, 1)));
        assert_eq!(picture.colors, [0; 6]);
    }

    #[test]
    fn a_frame_with_missing_pixels_is_not_read() {
        assert!(read_frame(&message(0, (2, 2), &[1; 12])).is_some());
        assert!(read_frame(&message(0, (2, 2), &[1; 11])).is_none());
        assert!(read_frame(&message(0, (u64::MAX, 2), &[1; 12])).is_none());
    }

    #[test]
    fn only_the_shown_call_can_fail() {
        let mut picture = Picture {
            call: 3,
            ..Picture::default()
        };

        take_event(&mut picture, 1, Event::Ended("old".to_owned()));
        assert_eq!(picture.error, None);

        take_event(&mut picture, 3, Event::Ended("gone".to_owned()));
        assert_eq!(picture.error.as_deref(), Some("gone"));
        assert!(!picture.is_closed);

        take_event(&mut picture, 0, Event::Ended("closed".to_owned()));
        assert!(picture.is_closed);
    }
}
