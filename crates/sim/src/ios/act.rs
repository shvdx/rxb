use std::{
    io::{self, Write},
    ops::RangeInclusive,
    thread,
    time::{Duration, Instant},
};

use crate::{
    common::{
        act::Act,
        button::{HOME, POWER, Usage},
        device::Device,
        finger::{Finger, Phase},
        keys::Keys,
        prompt::print_result,
        shape::Point,
        turn::Turn,
        typist::Typist,
    },
    ios::{
        accessibility::Reader,
        elements::Reading,
        hid::Hid,
        live, named_keys,
        screen::{Screen, model},
    },
};

const TICK: Duration = Duration::from_millis(8);
const LAST_SEND: Duration = Duration::from_millis(80);
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(5);
const TYPE_WAIT_MAX: Duration = Duration::from_secs(60);

const STILL: Duration = Duration::from_millis(600);
const STILL_WAIT_MAX: Duration = Duration::from_secs(3);
const NEXT_READ: Duration = Duration::from_millis(100);
const FIND_WAIT_MAX: Duration = Duration::from_secs(4);
const SHOW_WAIT_MAX: Duration = Duration::from_secs(15);

const TAP: Duration = Duration::from_millis(60);
const HOLD_SECONDS: RangeInclusive<f64> = 0.1..=10.0;
const PRESS: Duration = Duration::from_millis(100);
const SWIPE: Duration = Duration::from_millis(300);
const SWIPE_REST: Duration = Duration::from_millis(120);
const FINGER_WAIT_MAX: Duration = Duration::from_secs(2);

const BUTTONS: [(&str, Usage); 5] = [
    ("home", HOME),
    ("lock", POWER),
    ("volume-up", button(12, 233)),
    ("volume-down", button(12, 234)),
    ("action", button(11, 45)),
];

const fn button(page: u32, code: u32) -> Usage {
    Usage {
        page,
        code,
        is_switch: false,
    }
}

struct Phone {
    screen: Screen,
    glass: (f64, f64),
    turn: Turn,
}

struct Stroke {
    from: Point,
    to: Point,
    duration: Duration,
    rest: Duration,
}

impl Phone {
    fn connect(device: &Device) -> io::Result<Phone> {
        let mut screen = Screen::connect(&device.udid)?;
        let started = Instant::now();

        while screen.size().is_none() {
            screen.has_changed(TICK)?;

            if started.elapsed() >= SCREEN_WAIT_MAX {
                return Err(io::Error::other(format!("{} shows no screen", device.name)));
            }
        }

        let model = model(&device.udid)?;

        Ok(Phone {
            turn: screen.picture_turn()?,
            glass: (model.width / model.scale, model.height / model.scale),
            screen,
        })
    }

    fn size(&self) -> (f64, f64) {
        self.turn.size(self.glass)
    }

    fn read(&mut self) -> io::Result<Reading> {
        let reader = Reader::connect(self.screen.device())?;
        let started = Instant::now();

        let mut changed_at = Instant::now();
        let mut reading = reader.read()?;

        while started.elapsed() < STILL_WAIT_MAX {
            let is_whole = !reading.elements.is_empty() && reading.fits(self.size());

            if is_whole && changed_at.elapsed() >= STILL {
                break;
            }

            thread::sleep(NEXT_READ);
            let (turn, next) = (self.screen.picture_turn()?, reader.read()?);

            if turn != self.turn || next != reading {
                changed_at = Instant::now();
                self.turn = turn;
                reading = next;
            }
        }

        if reading.is_systems() {
            reading.size = self.glass;
            reader.look_into_groups(&mut reading, Turn::Upright)?;
            reading.turn(self.turn);
        } else {
            reading.size = self.size();
            reader.look_into_groups(&mut reading, self.turn)?;
        }

        Ok(reading)
    }

    fn find(&mut self, target: &str) -> io::Result<(String, Point)> {
        let started = Instant::now();

        loop {
            let found = self.read()?.find(target);

            if found.is_ok() || started.elapsed() >= FIND_WAIT_MAX {
                return found;
            }

            thread::sleep(NEXT_READ);
        }
    }

    fn on_glass(&self, at: Point) -> io::Result<Point> {
        let (width, height) = self.size();
        let is_inside = (0.0..=width).contains(&at.x) && (0.0..=height).contains(&at.y);

        if !is_inside {
            return Err(io::Error::other(format!(
                "{},{} is not on the screen, it is {width:.0}x{height:.0}",
                at.x, at.y
            )));
        }

        let at = self.turn.point_on_phone(at, self.size());

        Ok(Point {
            x: at.x / self.glass.0,
            y: at.y / self.glass.1,
        })
    }

    fn draw(&self, stroke: &Stroke) -> io::Result<()> {
        let (from, to) = (self.on_glass(stroke.from)?, self.on_glass(stroke.to)?);
        let hid = self.screen.input()?;

        let started = Instant::now();
        let mut finger = Finger::default();
        let (mut is_released, mut is_up) = (false, false);
        finger.press(from, None, started);

        while !is_up {
            let now = Instant::now();
            let passed = now - started;
            let done = (passed.as_secs_f64() / stroke.duration.as_secs_f64()).min(1.0);

            if from != to && !is_released {
                finger.drag(between(from, to, done), now);
            }

            if !is_released && passed >= stroke.duration + stroke.rest {
                finger.release(to, now);
                is_released = true;
            }

            if passed >= stroke.duration + stroke.rest + FINGER_WAIT_MAX {
                finger.lift();
            }

            for touch in finger.touches(now) {
                hid.touch(touch)?;
                is_up |= touch.phase == Phase::Up;
            }

            thread::sleep(TICK);
        }

        sent(&hid)
    }
}

fn between(from: Point, to: Point, done: f64) -> Point {
    Point {
        x: from.x + (to.x - from.x) * done,
        y: from.y + (to.y - from.y) * done,
    }
}

fn sent(hid: &Hid) -> io::Result<()> {
    thread::sleep(LAST_SEND);

    match hid.error() {
        Some(error) => Err(io::Error::other(error)),
        None => Ok(()),
    }
}

pub fn run(device: &Device, act: Act) -> io::Result<()> {
    match act {
        Act::Ui { wait, .. } => show(device, wait.as_deref()),
        Act::Tap { target, hold, .. } => tap(device, &target, hold),
        Act::Type { text, .. } => type_text(device, &text),
        Act::Swipe { path, .. } => swipe(device, &path),
        Act::Press { name, .. } => press(device, &name),
    }
}

fn show(device: &Device, awaited: Option<&str>) -> io::Result<()> {
    let mut phone = Phone::connect(device)?;
    let started = Instant::now();
    let mut reading = phone.read()?;

    while let Some(text) = awaited
        && !reading.shows(text)
    {
        if started.elapsed() >= SHOW_WAIT_MAX {
            let app = reading.app.trim();
            return Err(io::Error::other(format!(
                "{text} didn't appear, in front is {app}"
            )));
        }

        thread::sleep(NEXT_READ);
        reading = phone.read()?;
    }

    print_result(&reading.to_string())
}

fn tap(device: &Device, target: &[String], hold: Option<f64>) -> io::Result<()> {
    let hold = match hold {
        None => TAP,
        Some(seconds) if HOLD_SECONDS.contains(&seconds) => Duration::from_secs_f64(seconds),
        Some(_) => return Err(io::Error::other("hold for 0.1 to 10 seconds")),
    };

    let mut phone = Phone::connect(device)?;
    let (what, at) = match numbers(target).as_deref() {
        Some([x, y]) => (format!("{x},{y}"), Point { x: *x, y: *y }),
        _ => phone.find(&target.join(" "))?,
    };

    phone.draw(&Stroke {
        from: at,
        to: at,
        duration: hold,
        rest: Duration::ZERO,
    })?;

    writeln!(io::stdout(), "tapped {what}")
}

fn numbers(texts: &[String]) -> Option<Vec<f64>> {
    let texts = texts.iter().flat_map(|text| text.split(','));
    let numbers: Option<Vec<f64>> = texts.map(|text| text.trim().parse().ok()).collect();

    numbers.filter(|numbers| numbers.iter().all(|number| number.is_finite()))
}

fn type_text(device: &Device, text: &str) -> io::Result<()> {
    let mut typist = Typist::new(live::clipboard(&device.udid));
    let mut keys = Keys::default();
    let has_keys = text
        .chars()
        .all(|letter| named_keys::typed(letter).is_some());

    let typed = if has_keys && live::has_us_keys(&device.udid) {
        text
    } else {
        let words = text.trim_end_matches('\n');

        if !words.is_empty() {
            typist.paste(words.to_owned());
        }

        &text[words.len()..]
    };

    for key in typed.chars().filter_map(named_keys::typed) {
        typist.strokes(keys.take(key));
    }

    send_keys(device, typist)
}

fn send_keys(device: &Device, mut typist: Typist) -> io::Result<()> {
    let screen = Screen::connect(&device.udid)?;
    let hid = screen.input()?;
    let started = Instant::now();

    screen.keep_keyboard()?;

    while !typist.is_done() {
        for stroke in typist.ready(Instant::now())? {
            hid.key(stroke)?;
        }

        if started.elapsed() >= TYPE_WAIT_MAX {
            return Err(io::Error::other("typing took too long"));
        }

        thread::sleep(TICK);
    }

    sent(&hid)
}

fn swipe(device: &Device, path: &[String]) -> io::Result<()> {
    let phone = Phone::connect(device)?;
    let (width, height) = phone.size();
    let at = |x: f64, y: f64| Point {
        x: x * width,
        y: y * height,
    };

    let (from, to) = match (numbers(path).as_deref(), path) {
        (Some([x, y, to_x, to_y]), _) => (Point { x: *x, y: *y }, Point { x: *to_x, y: *to_y }),
        (_, [direction]) => match direction.as_str() {
            "up" => (at(0.5, 0.75), at(0.5, 0.25)),
            "down" => (at(0.5, 0.25), at(0.5, 0.75)),
            "left" => (at(0.8, 0.5), at(0.2, 0.5)),
            "right" => (at(0.2, 0.5), at(0.8, 0.5)),
            _ => return Err(swipe_error()),
        },
        _ => return Err(swipe_error()),
    };

    phone.draw(&Stroke {
        from,
        to,
        duration: SWIPE,
        rest: SWIPE_REST,
    })
}

fn swipe_error() -> io::Error {
    io::Error::other("swipe up, down, left or right, or from one point to another: 200 600 200 200")
}

fn press(device: &Device, name: &str) -> io::Result<()> {
    let name = name.to_lowercase();
    let mut buttons = BUTTONS.iter();

    if let Some((_, usage)) = buttons.find(|(button, _)| *button == name) {
        let hid = Screen::connect(&device.udid)?.input()?;

        hid.button(*usage, true)?;
        thread::sleep(PRESS);
        hid.button(*usage, false)?;

        return sent(&hid);
    }

    let Some(key) = named_keys::named(&name) else {
        let buttons: Vec<&str> = BUTTONS.iter().map(|(button, _)| *button).collect();

        return Err(io::Error::other(format!(
            "nothing to press is called {name}, there are the buttons {} \
             and keys like enter, delete, tab, escape, left or cmd+a",
            buttons.join(", ")
        )));
    };

    let mut typist = Typist::new(live::clipboard(&device.udid));
    typist.strokes(Keys::default().take(key));

    send_keys(device, typist)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn a_position_is_two_numbers_or_one_pair() {
        assert_eq!(numbers(&texts(&["20", "30.5"])), Some(vec![20.0, 30.5]));
        assert_eq!(numbers(&texts(&["20,30"])), Some(vec![20.0, 30.0]));
        assert_eq!(numbers(&texts(&["Save", "2"])), None);
        assert_eq!(numbers(&texts(&["nan", "2"])), None);
    }
}
