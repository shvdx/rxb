use std::{
    collections::VecDeque,
    io,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use crate::{
    device::{self, Device},
    turn::Turn,
};

const WAIT_MAX: Duration = Duration::from_secs(10);
const WAITING_MAX: usize = 4;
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
    udid: String,
    name: String,

    running: Option<Running>,
    waiting: VecDeque<Errand>,
}

impl Errand {
    fn run(self, udid: &str, name: &str) -> io::Result<Done> {
        match self {
            Errand::Screenshot => device::save_screenshot(udid, name)?,
            Errand::Rotation => device::rotate_right(udid)?,
            Errand::Appearance => device::switch_appearance(udid)?,
            Errand::Direction => {}
        }

        Ok(match self {
            Errand::Screenshot => Done::Saved,
            Errand::Appearance => Done::Switched,
            Errand::Rotation | Errand::Direction => {
                Done::Turned(Turn::of_device(device::orientation(udid)?))
            }
        })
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

impl Errands {
    pub fn new(device: &Device) -> Errands {
        assert!(!device.udid.is_empty());

        Errands {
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

        let (udid, name) = (self.udid.clone(), self.name.clone());
        let (sender, result) = mpsc::channel();

        thread::spawn(move || {
            let _ = sender.send(errand.run(&udid, &name));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn running(errand: Errand) -> (Errands, mpsc::Sender<io::Result<Done>>) {
        let (sender, result) = mpsc::channel();
        let errands = Errands {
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
