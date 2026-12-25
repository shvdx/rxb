use std::{
    io::{self, Write},
    mem,
    time::{Duration, Instant},
};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};

const FIRST_WAIT_MAX: Duration = Duration::from_millis(200);
const ANSWER_WAIT_MAX: Duration = Duration::from_secs(1);

const ANSWER_LENGTH_MAX: usize = 64;
const ANSWER_LETTERS: &str = "0123456789abcdefABCDEF;rgb:/";
const LAST_ANSWER: &str = "4;5;";

#[derive(Default)]
pub struct Events {
    asked_at: Option<Instant>,
    has_answers: bool,
    is_after_esc: bool,
    early: Option<Event>,

    answer: Option<String>,
    answers: String,
    reply: Option<String>,
}

impl Events {
    pub fn start() -> io::Result<Events> {
        let mut events = Events::default();

        if cfg!(unix) {
            events.ask()?;
            events.early = events.next(FIRST_WAIT_MAX)?;
        }

        Ok(events)
    }

    pub fn ask_again(&mut self) -> io::Result<()> {
        if self.has_answers {
            return self.ask();
        }

        Ok(())
    }

    fn ask(&mut self) -> io::Result<()> {
        self.asked_at = Some(Instant::now());
        self.answers.clear();

        let mut out = io::stdout();
        out.write_all(crate::ASK_COLORS.as_bytes())?;
        out.flush()
    }

    pub fn next(&mut self, wait: Duration) -> io::Result<Option<Event>> {
        if let Some(event) = self.early.take() {
            return Ok(Some(event));
        }

        let started_at = Instant::now();

        while event::poll(wait.saturating_sub(started_at.elapsed()))? {
            let event = event::read()?;

            let is_answer = match &event {
                Event::Key(key) => self.take(*key),
                _ => false,
            };

            if !is_answer {
                return Ok(Some(event));
            }

            if let Some(reply) = self.reply.take()
                && crate::update(&reply)
            {
                return Ok(None);
            }
        }

        Ok(None)
    }

    pub fn settle(&mut self) -> io::Result<()> {
        while let Some(asked_at) = self.asked_at {
            let left = ANSWER_WAIT_MAX.saturating_sub(asked_at.elapsed());

            if left.is_zero() || !event::poll(left)? {
                break;
            }

            if let Event::Key(key) = event::read()? {
                self.take(key);
            }
        }

        Ok(())
    }

    fn take(&mut self, key: KeyEvent) -> bool {
        let is_esc = key.code == KeyCode::Esc;
        let is_after_esc = mem::replace(&mut self.is_after_esc, is_esc);

        let Some(answer) = &mut self.answer else {
            let has_esc = is_after_esc || key.modifiers.contains(KeyModifiers::ALT);
            let is_start = has_esc && key.code == KeyCode::Char(']') && self.asked_at.is_some();

            if is_start {
                self.answer = Some(String::new());
            }

            return is_start;
        };

        let is_bell = key == KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);

        match key.code {
            KeyCode::Esc => {}
            KeyCode::Char('\\') => self.end_answer(),
            _ if is_bell => self.end_answer(),
            KeyCode::Char(letter) if continues(answer, letter) => answer.push(letter),
            _ => {
                self.answer = None;
                return false;
            }
        }

        true
    }

    fn end_answer(&mut self) {
        let answer = self.answer.take().unwrap_or_default();
        self.answers.push_str(&format!("\x1b]{answer}\x07"));

        if answer.starts_with(LAST_ANSWER) {
            self.asked_at = None;
            self.has_answers = true;
            self.reply = Some(mem::take(&mut self.answers));
        }
    }
}

fn continues(answer: &str, letter: char) -> bool {
    if answer.is_empty() {
        return letter == '1' || letter == '4';
    }

    answer.len() < ANSWER_LENGTH_MAX && ANSWER_LETTERS.contains(letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked() -> Events {
        Events {
            asked_at: Some(Instant::now()),
            ..Events::default()
        }
    }

    fn untaken(events: &mut Events, keys: impl IntoIterator<Item = KeyEvent>) -> Vec<KeyCode> {
        let left = keys.into_iter().filter(|key| !events.take(*key));

        left.map(|key| key.code).collect()
    }

    fn alt(letter: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(letter), KeyModifiers::ALT)
    }

    fn letters(text: &str) -> impl Iterator<Item = KeyEvent> {
        text.chars().map(|letter| KeyCode::Char(letter).into())
    }

    #[test]
    fn answers_never_become_keys() {
        let bell = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        let mut events = asked();

        let keys = letters("j")
            .chain([alt(']')])
            .chain(letters("10;rgb:ee/ab/11"))
            .chain([alt('\\')])
            .chain(letters("b"))
            .chain([alt(']')])
            .chain(letters("4;5;rgb:80/80/80"))
            .chain([bell])
            .chain(letters("r"));

        let left = ['j', 'b', 'r'].map(KeyCode::Char);
        assert_eq!(untaken(&mut events, keys), left);

        let reply = "\x1b]10;rgb:ee/ab/11\x07\x1b]4;5;rgb:80/80/80\x07";
        assert_eq!(events.reply.as_deref(), Some(reply));
        assert!(events.asked_at.is_none());
    }

    #[test]
    fn an_answer_can_be_split_after_its_esc() {
        let esc = KeyEvent::from(KeyCode::Esc);
        let mut events = asked();

        let keys = [esc]
            .into_iter()
            .chain(letters("]4;5;rgb:80/80/80"))
            .chain([esc])
            .chain(letters("\\"));

        assert_eq!(untaken(&mut events, keys), [KeyCode::Esc]);
        assert!(events.reply.is_some());
    }

    #[test]
    fn typed_keys_are_kept() {
        let mut events = asked();
        let keys = [alt(']')].into_iter().chain(letters("r1"));
        assert_eq!(
            untaken(&mut events, keys),
            ['r', '1'].map(KeyCode::Char),
            "only `]` is lost when no answer follows"
        );

        let keys = [alt(']')].into_iter().chain(letters("4;5"));
        assert_eq!(untaken(&mut Events::default(), keys).len(), 4);
    }
}
