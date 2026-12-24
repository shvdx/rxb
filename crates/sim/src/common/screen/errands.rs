use std::{
    collections::VecDeque,
    env, io,
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use crate::{
    android,
    common::{
        device::{Device, Platform},
        turn::Turn,
    },
    ios,
};

const WAIT_MAX: Duration = Duration::from_secs(10);
const WAITING_MAX: usize = 4;
const SAME_SECOND_MAX: u32 = 9;
const SIMCTL_ERROR: &str = "An error was encountered processing the command";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Errand {
    Screenshot,
    Rotation,
    Appearance,
    Direction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    Saved,
    Switched,
    Turned(Turn),
}

struct Running {
    errand: Errand,
    result: Receiver<io::Result<Done>>,
    started: Instant,
}

pub struct Errands {
    platform: Platform,
    udid: String,
    name: String,

    running: Option<Running>,
    waiting: VecDeque<Errand>,
}

impl Errands {
    pub fn new(device: &Device) -> Errands {
        assert!(!device.udid.is_empty());

        Errands {
            platform: device.platform,
            udid: device.udid.clone(),
            name: device.name.clone(),

            running: None,
            waiting: VecDeque::new(),
        }
    }

    pub fn add(&mut self, errand: Errand) {
        if self.waiting.len() < WAITING_MAX {
            self.waiting.push_back(errand);
        }

        self.start_next();
    }

    fn start_next(&mut self) {
        if self.running.is_some() {
            return;
        }

        let Some(errand) = self.waiting.pop_front() else {
            return;
        };

        let platform = self.platform;
        let (udid, name) = (self.udid.clone(), self.name.clone());
        let (sender, result) = mpsc::channel();

        thread::spawn(move || {
            let _ = sender.send(errand.run(platform, &udid, &name));
        });

        self.running = Some(Running {
            errand,
            result,
            started: Instant::now(),
        });
    }

    pub fn current(&self) -> Option<Errand> {
        self.running.as_ref().map(|running| running.errand)
    }

    pub fn finished(&mut self, now: Instant) -> Option<io::Result<Done>> {
        let running = self.running.as_ref()?;
        let errand = running.errand;

        let result = match running.result.try_recv() {
            Err(TryRecvError::Empty) if now - running.started < WAIT_MAX => return None,
            Err(_) => Err(no_answer()),
            Ok(result) => result,
        };

        self.running = None;
        self.start_next();

        Some(result.map_err(|err| errand.error(&err)))
    }

    pub fn finish(&mut self) -> io::Result<()> {
        while let Some(running) = self.running.take() {
            let result = running.result.recv_timeout(WAIT_MAX);
            let result = result.unwrap_or_else(|_| Err(no_answer()));

            result.map_err(|err| running.errand.error(&err))?;
            self.start_next();
        }

        Ok(())
    }
}

fn no_answer() -> io::Error {
    io::Error::other("the simulator doesn't answer")
}

impl Errand {
    fn run(self, platform: Platform, udid: &str, name: &str) -> io::Result<Done> {
        match platform {
            Platform::Ios => self.run_on_ios(udid, name),
            Platform::Android => self.run_on_android(udid, name),
        }
    }

    fn run_on_ios(self, udid: &str, name: &str) -> io::Result<Done> {
        match self {
            Errand::Screenshot => {
                ios::live::save_screenshot(udid, &screenshot_path("Simulator", name)?)?;
            }
            Errand::Rotation => ios::live::rotate_right(udid)?,
            Errand::Appearance => ios::live::switch_appearance(udid)?,
            Errand::Direction => {}
        }

        Ok(match self {
            Errand::Screenshot => Done::Saved,
            Errand::Appearance => Done::Switched,
            Errand::Rotation | Errand::Direction => {
                Done::Turned(Turn::of_device(ios::live::orientation(udid)?))
            }
        })
    }

    fn run_on_android(self, serial: &str, name: &str) -> io::Result<Done> {
        match self {
            Errand::Screenshot => {
                android::live::save_screenshot(serial, &screenshot_path("Emulator", name)?)?;

                return Ok(Done::Saved);
            }
            Errand::Rotation => android::live::rotate_right(serial)?,
            Errand::Appearance => android::live::switch_appearance(serial)?,
            Errand::Direction => {}
        }

        Ok(Done::Switched)
    }

    fn error(self, err: &io::Error) -> io::Error {
        let what = match self {
            Errand::Screenshot => "screenshot",
            Errand::Rotation | Errand::Direction => "rotation",
            Errand::Appearance => "dark mode",
        };

        io::Error::other(format!("no {what}: {}", reason(&err.to_string())))
    }
}

fn screenshot_path(program: &str, name: &str) -> io::Result<PathBuf> {
    let Some(home) = env::home_dir() else {
        return Err(io::Error::other("this Mac has no home folder"));
    };

    let output = Command::new("date").arg("+%Y-%m-%d at %H.%M.%S").output()?;
    let taken_at = String::from_utf8_lossy(&output.stdout);
    let title = screenshot_title(program, name, taken_at.trim());

    let folder = home.join("Desktop");

    if !folder.is_dir() {
        return Err(io::Error::other("there is no Desktop folder"));
    }

    let mut paths = (1..=SAME_SECOND_MAX).map(|count| match count {
        1 => folder.join(format!("{title}.png")),
        _ => folder.join(format!("{title} {count}.png")),
    });

    paths
        .find(|path| !path.exists())
        .ok_or_else(|| io::Error::other(format!("{title}.png is there already")))
}

fn screenshot_title(program: &str, name: &str, taken_at: &str) -> String {
    let name = name.replace(['/', ':'], "-");

    format!("{program} Screenshot - {name} - {taken_at}")
}

fn reason(text: &str) -> &str {
    let mut lines = text.lines();
    let found = lines.find(|line| line.starts_with(SIMCTL_ERROR));

    let line = match found {
        Some(_) => lines.next(),
        None => text.lines().next(),
    };

    let line = line.unwrap_or(text).trim();

    line.strip_prefix("ERROR: ").unwrap_or(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(errand: Errand) -> (Errands, mpsc::Sender<io::Result<Done>>) {
        let (sender, result) = mpsc::channel();
        let errands = Errands {
            platform: Platform::Ios,
            udid: "none".to_owned(),
            name: "iPhone".to_owned(),

            running: Some(Running {
                errand,
                result,
                started: Instant::now(),
            }),
            waiting: VecDeque::new(),
        };

        (errands, sender)
    }

    #[test]
    fn an_errand_ends_with_its_result() {
        let now = Instant::now();
        let (mut errands, sender) = running(Errand::Screenshot);

        assert!(errands.finished(now).is_none());
        assert_eq!(errands.current(), Some(Errand::Screenshot));

        sender.send(Ok(Done::Saved)).unwrap();
        assert_eq!(errands.finished(now).unwrap().unwrap(), Done::Saved);
        assert_eq!(errands.current(), None);
        assert!(errands.finished(now).is_none());
    }

    #[test]
    fn a_failed_errand_says_which_one_and_why() {
        let now = Instant::now();

        let (mut errands, sender) = running(Errand::Screenshot);
        sender.send(Err(io::Error::other("disk full"))).unwrap();
        let err = errands.finished(now).unwrap().unwrap_err();
        assert_eq!(err.to_string(), "no screenshot: disk full");

        let (mut errands, _sender) = running(Errand::Appearance);
        let err = errands.finished(now + 2 * WAIT_MAX).unwrap().unwrap_err();
        assert_eq!(
            err.to_string(),
            "no dark mode: the simulator doesn't answer"
        );
    }

    #[test]
    fn a_screenshot_is_named_like_apples() {
        assert_eq!(
            screenshot_title("Simulator", "iPhone 17", "2026-12-24 at 14.16.05"),
            "Simulator Screenshot - iPhone 17 - 2026-12-24 at 14.16.05"
        );
        assert_eq!(
            screenshot_title("Emulator", "../a:b", "now"),
            "Emulator Screenshot - ..-a-b - now"
        );
    }

    #[test]
    fn a_reason_is_one_line() {
        let text = "Detected file type from extension: PNG\n\
                    An error was encountered processing the command (domain=X, code=4):\n\
                    The disk is full.\nUnderlying error (domain=Y, code=2):";

        assert_eq!(reason(text), "The disk is full.");
        assert_eq!(reason("Invalid device: x\nmore"), "Invalid device: x");
        assert_eq!(reason("ERROR: Not found.\n  Name = x"), "Not found.");
        assert_eq!(reason(""), "");
    }

    #[test]
    fn clicks_wait_their_turn_up_to_a_limit() {
        let (mut errands, _sender) = running(Errand::Screenshot);

        for _ in 0..2 * WAITING_MAX {
            errands.add(Errand::Appearance);
        }

        assert_eq!(errands.current(), Some(Errand::Screenshot));
        assert_eq!(errands.waiting.len(), WAITING_MAX);
    }

    #[test]
    fn quitting_waits_for_the_last_errand() {
        let (mut errands, sender) = running(Errand::Screenshot);
        sender.send(Ok(Done::Saved)).unwrap();
        assert!(errands.finish().is_ok());

        let (mut errands, sender) = running(Errand::Screenshot);
        drop(sender);
        assert!(errands.finish().is_err());
    }
}
