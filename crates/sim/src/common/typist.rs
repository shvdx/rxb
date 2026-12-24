use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    common::keys::{self, Kind, Stroke},
    ios::simctl,
};

const COPY_WAIT_MAX: Duration = Duration::from_secs(5);
const PASTE_WAIT: Duration = Duration::from_millis(150);
const SWITCH_WAIT: Duration = Duration::from_millis(50);

pub type Clipboard = Arc<dyn Fn(&str) -> io::Result<()> + Send + Sync>;

enum Item {
    Stroke(Stroke),
    Paste(String),
}

struct Copying {
    result: Receiver<io::Result<()>>,
    started: Instant,
}

pub struct Typist {
    clipboard: Clipboard,
    items: VecDeque<Item>,

    copying: Option<Copying>,
    resume_at: Option<Instant>,
    last: Option<(Kind, Instant)>,
}

impl Typist {
    pub fn new(clipboard: Clipboard) -> Typist {
        Typist {
            clipboard,
            items: VecDeque::new(),

            copying: None,
            resume_at: None,
            last: None,
        }
    }

    pub fn strokes(&mut self, strokes: Vec<Stroke>) {
        self.items.extend(strokes.into_iter().map(Item::Stroke));
    }

    pub fn paste(&mut self, text: String) {
        if let Some(Item::Paste(waiting)) = self.items.back_mut() {
            waiting.push_str(&text);
        } else {
            self.items.push_back(Item::Paste(text));
        }
    }

    pub fn is_done(&self) -> bool {
        self.items.is_empty() && self.copying.is_none() && self.resume_at.is_none()
    }

    pub fn forget(&mut self) {
        self.items.clear();
        self.copying = None;
        self.resume_at = None;
        self.last = None;
    }

    pub fn ready(&mut self, now: Instant) -> io::Result<Vec<Stroke>> {
        if let Some(copying) = &self.copying {
            let result = match copying.result.try_recv() {
                Err(TryRecvError::Empty) if now - copying.started < COPY_WAIT_MAX => {
                    return Ok(Vec::new());
                }
                Err(_) => Err(io::Error::other("the simulator's clipboard doesn't answer")),
                Ok(result) => result,
            };

            self.copying = None;
            result?;
            self.resume_at = Some(now + PASTE_WAIT);

            return Ok(keys::paste());
        }

        if self.resume_at.is_some_and(|at| now < at) {
            return Ok(Vec::new());
        }

        self.resume_at = None;

        Ok(self.next_strokes(now))
    }

    fn next_strokes(&mut self, now: Instant) -> Vec<Stroke> {
        let mut strokes = Vec::new();

        while self.copying.is_none() {
            match self.items.pop_front() {
                Some(Item::Stroke(stroke)) if self.is_too_early(stroke, now) => {
                    self.items.push_front(Item::Stroke(stroke));
                    break;
                }
                Some(Item::Stroke(stroke)) => {
                    strokes.push(stroke);
                    self.last = stroke.kind().map(|kind| (kind, now)).or(self.last);
                }
                Some(Item::Paste(text)) => self.copying = Some(copy(&self.clipboard, text, now)),
                None => break,
            }
        }

        strokes
    }

    fn is_too_early(&self, stroke: Stroke, now: Instant) -> bool {
        match (stroke.kind(), self.last) {
            (Some(kind), Some((last, at))) => kind != last && now - at < SWITCH_WAIT,
            _ => false,
        }
    }
}

pub fn simulator_clipboard(udid: &str) -> Clipboard {
    assert!(!udid.is_empty());

    let udid = udid.to_owned();

    Arc::new(move |text| simctl::set_clipboard(&udid, text))
}

fn copy(clipboard: &Clipboard, text: String, now: Instant) -> Copying {
    let clipboard = Arc::clone(clipboard);
    let (sender, result) = mpsc::channel();

    thread::spawn(move || {
        let _ = sender.send(clipboard(&text));
    });

    Copying {
        result,
        started: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(usage: u32) -> Stroke {
        Stroke {
            usage,
            is_down: true,
        }
    }

    fn typist() -> Typist {
        Typist::new(Arc::new(|_| Ok(())))
    }

    #[test]
    fn keys_wait_for_a_paste_before_them() {
        let now = Instant::now();
        let mut typist = typist();
        let (sender, result) = mpsc::channel();

        typist.copying = Some(Copying {
            result,
            started: now,
        });
        typist.strokes(vec![stroke(4), stroke(5)]);
        assert!(typist.ready(now).unwrap().is_empty());

        sender.send(Ok(())).unwrap();
        assert_eq!(typist.ready(now).unwrap(), keys::paste());
        assert!(typist.ready(now).unwrap().is_empty());
        assert_eq!(
            typist.ready(now + PASTE_WAIT).unwrap(),
            [stroke(4), stroke(5)]
        );
    }

    #[test]
    fn a_failed_paste_says_why_and_typing_goes_on() {
        let now = Instant::now();
        let mut typist = typist();
        let (_sender, result) = mpsc::channel();

        typist.copying = Some(Copying {
            result,
            started: now,
        });
        typist.strokes(vec![stroke(4)]);

        assert!(typist.ready(now + COPY_WAIT_MAX).is_err());
        assert_eq!(typist.ready(now + COPY_WAIT_MAX).unwrap(), [stroke(4)]);
    }

    #[test]
    fn letters_and_arrows_keep_their_distance() {
        let now = Instant::now();
        let mut typist = typist();
        let (letter, left, shift) = (stroke(4), stroke(0x50), stroke(0xe1));

        typist.strokes(vec![letter, letter, shift, left, left, letter]);
        assert_eq!(typist.ready(now).unwrap(), [letter, letter, shift]);
        assert!(typist.ready(now).unwrap().is_empty());

        let now = now + SWITCH_WAIT;
        assert_eq!(typist.ready(now).unwrap(), [left, left]);
        assert_eq!(typist.ready(now + SWITCH_WAIT).unwrap(), [letter]);
    }

    #[test]
    fn texts_in_a_row_are_one_paste() {
        let mut typist = typist();

        typist.paste("é".to_owned());
        typist.paste("ü".to_owned());
        assert_eq!(typist.items.len(), 1);
        assert!(matches!(typist.items.front(), Some(Item::Paste(text)) if text == "éü"));

        typist.resume_at = Some(Instant::now() + PASTE_WAIT);
        typist.forget();
        typist.strokes(vec![stroke(5)]);
        assert_eq!(typist.ready(Instant::now()).unwrap(), [stroke(5)]);
    }
}
