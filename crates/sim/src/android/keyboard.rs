use std::{
    io::{self, BufRead, BufReader, PipeReader, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
};

use crate::{android::live, common::keys::Stroke};

const WAITING_MAX: usize = 256;

const SHIFT: u32 = 59;
const ALT: u32 = 57;
const CONTROL: u32 = 113;

const USAGE_A: u32 = 0x04;
const USAGE_Z: u32 = 0x1d;
const USAGE_1: u32 = 0x1e;
const USAGE_9: u32 = 0x26;

const A: u32 = 29;
const ONE: u32 = 8;

const OTHERS: [(u32, u32); 26] = [
    (0x27, 7),
    (0x28, 66),
    (0x29, 4),
    (0x2a, 67),
    (0x2b, 61),
    (0x2c, 62),
    (0x2d, 69),
    (0x2e, 70),
    (0x2f, 71),
    (0x30, 72),
    (0x31, 73),
    (0x33, 74),
    (0x34, 75),
    (0x35, 68),
    (0x36, 55),
    (0x37, 56),
    (0x38, 76),
    (0x4a, 122),
    (0x4b, 92),
    (0x4c, 112),
    (0x4d, 123),
    (0x4e, 93),
    (0x4f, 22),
    (0x50, 21),
    (0x51, 20),
    (0x52, 19),
];

type Complaint = Arc<Mutex<Option<String>>>;

struct Shell {
    lines: SyncSender<String>,
    listener: JoinHandle<()>,
}

pub struct Keyboard {
    serial: String,
    held: Vec<u32>,

    shell: Option<Shell>,
    complaint: Complaint,
}

impl Keyboard {
    pub fn new(serial: &str) -> Keyboard {
        assert!(!serial.is_empty());

        Keyboard {
            serial: serial.to_owned(),
            held: Vec::new(),

            shell: None,
            complaint: Complaint::default(),
        }
    }

    pub fn key(&mut self, stroke: Stroke) -> io::Result<()> {
        match self.command(stroke) {
            Some(command) => self.send(command),
            None => Ok(()),
        }
    }

    fn command(&mut self, stroke: Stroke) -> Option<String> {
        if let Some(modifier) = modifier_of(stroke.usage) {
            self.held.retain(|held| *held != modifier);

            if stroke.is_down {
                self.held.push(modifier);
            }

            return None;
        }

        let code = code_of(stroke.usage).filter(|_| stroke.is_down)?;

        if self.held.is_empty() {
            return Some(format!("input keyevent {code}\n"));
        }

        let held: Vec<String> = self.held.iter().map(u32::to_string).collect();

        Some(format!("input keycombination {} {code}\n", held.join(" ")))
    }

    fn send(&mut self, command: String) -> io::Result<()> {
        let shell = match self.shell.take() {
            Some(shell) if !shell.listener.is_finished() => shell,
            _ => connect(&self.serial, &self.complaint)?,
        };

        let sent = shell.lines.try_send(command);
        self.shell = Some(shell);

        sent.map_err(|err| {
            io::Error::other(match err {
                TrySendError::Full(_) => "Android is still busy with older keys",
                TrySendError::Disconnected(_) => "adb closed the connection",
            })
        })
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.complaint).take()
    }
}

fn modifier_of(usage: u32) -> Option<u32> {
    match usage {
        0xe0 | 0xe3 => Some(CONTROL),
        0xe1 => Some(SHIFT),
        0xe2 => Some(ALT),
        _ => None,
    }
}

fn code_of(usage: u32) -> Option<u32> {
    match usage {
        USAGE_A..=USAGE_Z => Some(usage - USAGE_A + A),
        USAGE_1..=USAGE_9 => Some(usage - USAGE_1 + ONE),
        _ => {
            let mut others = OTHERS.iter();

            others.find(|other| other.0 == usage).map(|other| other.1)
        }
    }
}

fn connect(serial: &str, complaint: &Complaint) -> io::Result<Shell> {
    let (answers, output) = io::pipe()?;
    let mut command = live::shell(serial)?;
    command
        .stdin(Stdio::piped())
        .stdout(output.try_clone()?)
        .stderr(output);

    let adb = start(command)?;
    let complaint = Arc::clone(complaint);
    let (sender, lines) = mpsc::sync_channel(WAITING_MAX);

    thread::spawn(move || write_lines(adb, &lines));

    Ok(Shell {
        lines: sender,
        listener: thread::spawn(move || listen(answers, &complaint)),
    })
}

fn start(mut command: Command) -> io::Result<Child> {
    command
        .spawn()
        .map_err(|err| io::Error::other(format!("could not run adb: {err}")))
}

fn write_lines(mut adb: Child, lines: &Receiver<String>) {
    if let Some(mut input) = adb.stdin.take() {
        for line in lines {
            if input.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
    }

    let _ = adb.wait();
}

fn listen(answers: PipeReader, complaint: &Mutex<Option<String>>) {
    for line in BufReader::new(answers).lines().map_while(Result::ok) {
        if !line.trim().is_empty() {
            lock(complaint).get_or_insert_with(|| line.trim().to_owned());
        }
    }
}

fn lock(complaint: &Mutex<Option<String>>) -> MutexGuard<'_, Option<String>> {
    complaint.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::keys::{
        BACKSPACE, COMMAND, CONTROL, ESCAPE, Key, KeyPhase, Keys, LEFT, SHIFT, tapped,
    };

    fn commands(key: Key) -> Vec<String> {
        let mut keyboard = Keyboard::new("none");
        let strokes = Keys::default().take(key).into_iter();

        strokes
            .filter_map(|stroke| keyboard.command(stroke))
            .collect()
    }

    #[test]
    fn a_key_is_one_command() {
        let named = |code, modifiers| commands(tapped(code, modifiers, None));
        let typed = |text: char| commands(tapped(text.into(), 0, Some(text)));

        assert_eq!(typed('a'), ["input keyevent 29\n"]);
        assert_eq!(typed('9'), ["input keyevent 16\n"]);
        assert_eq!(typed('Z'), ["input keycombination 59 54\n"]);
        assert_eq!(typed('~'), ["input keycombination 59 68\n"]);

        assert_eq!(named(ESCAPE, 0), ["input keyevent 4\n"]);
        assert_eq!(
            named('a'.into(), COMMAND),
            ["input keycombination 113 29\n"]
        );
        assert_eq!(
            named(LEFT, CONTROL | SHIFT),
            ["input keycombination 113 59 21\n"]
        );
    }

    #[test]
    fn every_printable_character_has_its_own_command() {
        let mut all: Vec<Vec<String>> = (' '..='~')
            .map(|text| commands(tapped(text.into(), 0, Some(text))))
            .collect();
        all.sort_unstable();
        all.dedup();

        assert_eq!(all.len(), 95);
        assert!(all.iter().all(|commands| commands.len() == 1));
    }

    #[test]
    fn a_modifier_is_let_go() {
        let mut keyboard = Keyboard::new("none");
        let stroke = |usage, is_down| Stroke { usage, is_down };

        assert_eq!(keyboard.command(stroke(0xe1, true)), None);
        assert!(keyboard.command(stroke(0x04, true)).is_some());
        assert_eq!(keyboard.command(stroke(0x04, false)), None);
        assert_eq!(keyboard.command(stroke(0xe1, false)), None);

        assert_eq!(
            keyboard.command(stroke(0x04, true)).as_deref(),
            Some("input keyevent 29\n")
        );
    }

    #[test]
    fn a_repeated_key_is_sent_again() {
        let mut keyboard = Keyboard::new("none");
        let mut keys = Keys::repeating();
        let mut count = |phase| {
            let key = Key {
                phase,
                ..tapped(BACKSPACE, 0, None)
            };
            let strokes = keys.take(key).into_iter();

            strokes
                .filter_map(|stroke| keyboard.command(stroke))
                .count()
        };

        assert_eq!(count(KeyPhase::Press), 1);
        assert_eq!(count(KeyPhase::Repeat), 1);
        assert_eq!(count(KeyPhase::Release), 0);
    }
}
