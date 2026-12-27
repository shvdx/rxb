use std::{
    collections::VecDeque,
    io::{self, Write},
    mem,
    time::{Duration, Instant},
};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};

const FIRST_WAIT_MAX: Duration = Duration::from_millis(200);
const ANSWER_WAIT_MAX: Duration = Duration::from_secs(1);
const LATE_ANSWER_MAX: Duration = Duration::from_secs(10);
const HOLD_MAX: Duration = Duration::from_millis(100);

const ANSWER_LENGTH_MAX: usize = 64;
const ANSWER_LETTERS: &str = "0123456789abcdefABCDEF;rgb:/";
const LAST_ANSWER: &str = "4;5;";

#[derive(Default)]
pub struct Events {
    asked_at: Option<Instant>,
    has_answers: bool,
    early: VecDeque<Event>,

    is_after_esc: bool,
    held: Option<(KeyEvent, Instant)>,

    answer: Option<String>,
    answers: String,
    reply: Option<String>,
}

impl Events {
    pub fn start() -> io::Result<Events> {
        let mut events = Events::default();

        if cfg!(unix) {
            events.ask()?;

            if let Some(event) = events.next(FIRST_WAIT_MAX)? {
                events.early.push_front(event);
            }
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
        if let Some(event) = self.early.pop_front() {
            return Ok(Some(event));
        }

        let started_at = Instant::now();

        while event::poll(self.wait_left(wait, started_at))? {
            let event = event::read()?;

            let Event::Key(key) = event else {
                return Ok(Some(event));
            };

            if !self.take(key) {
                let Some(held) = self.release() else {
                    return Ok(Some(event));
                };

                self.early.push_back(event);
                return Ok(Some(held));
            }

            if let Some(reply) = self.reply.take()
                && crate::update(&reply)
            {
                return Ok(None);
            }

            if let Some(typed) = self.early.pop_front() {
                return Ok(Some(typed));
            }
        }

        Ok(self.release())
    }

    fn wait_left(&self, wait: Duration, started_at: Instant) -> Duration {
        match self.held {
            Some((_, held_at)) => HOLD_MAX.saturating_sub(held_at.elapsed()),
            None => wait.saturating_sub(started_at.elapsed()),
        }
    }

    fn release(&mut self) -> Option<Event> {
        let (key, _) = self.held.take()?;

        self.answer = None;

        Some(Event::Key(key))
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

        self.release();

        Ok(())
    }

    fn take(&mut self, key: KeyEvent) -> bool {
        let is_esc = key.code == KeyCode::Esc;
        let is_after_esc = mem::replace(&mut self.is_after_esc, is_esc);

        if key == KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT) {
            let typed = self.release();
            self.early.extend(typed);
        }

        if self.answer.is_some() {
            return self.continue_answer(key);
        }

        let has_esc = is_after_esc || key.modifiers.contains(KeyModifiers::ALT);
        let is_start = has_esc && key.code == KeyCode::Char(']') && self.is_answer_due();

        if is_start {
            self.answer = Some(String::new());
            self.held = Some((key, Instant::now()));
        }

        is_start
    }

    fn is_answer_due(&self) -> bool {
        self.asked_at
            .is_some_and(|asked_at| asked_at.elapsed() < LATE_ANSWER_MAX)
    }

    fn continue_answer(&mut self, key: KeyEvent) -> bool {
        let answer = self.answer.as_mut().expect("an answer has started");
        let is_bell = key == KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
        let has_begun = !answer.is_empty();

        match key.code {
            KeyCode::Esc if has_begun => {}
            KeyCode::Char('\\') if has_begun => self.end_answer(),
            _ if is_bell && has_begun => self.end_answer(),
            KeyCode::Char(letter) if continues(answer, letter) => {
                answer.push(letter);
                self.held = None;
            }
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
    fn a_bracket_typed_by_hand_comes_back() {
        for key in [KeyCode::Char('r'), KeyCode::Char(']'), KeyCode::Esc] {
            let mut events = asked();
            let bracket = KeyEvent::from(KeyCode::Char(']'));

            assert!(!events.take(KeyCode::Esc.into()));
            assert!(events.take(bracket));
            assert!(!events.take(key.into()));

            assert_eq!(events.release(), Some(Event::Key(bracket)));
            assert!(events.answer.is_none());
        }
    }

    #[test]
    fn an_answer_right_after_a_typed_bracket_is_no_key() {
        let mut events = asked();
        let typed = [KeyCode::Esc, KeyCode::Char(']')].map(KeyEvent::from);

        let keys = typed
            .into_iter()
            .chain([alt(']')])
            .chain(letters("4;5;rgb:80/80/80"))
            .chain([alt('\\')]);

        assert_eq!(untaken(&mut events, keys), [KeyCode::Esc]);
        assert_eq!(events.early, [Event::Key(typed[1])]);
        assert!(events.reply.is_some());
    }

    #[test]
    fn a_bracket_is_only_held_while_an_answer_is_due() {
        let keys = || [alt(']')].into_iter().chain(letters("4;5"));
        let late = Instant::now().checked_sub(LATE_ANSWER_MAX);
        let mut events = Events {
            asked_at: Some(late.expect("the clock runs long enough")),
            ..Events::default()
        };

        assert_eq!(untaken(&mut events, keys()).len(), 4);
        assert_eq!(untaken(&mut Events::default(), keys()).len(), 4);
        assert_eq!(untaken(&mut asked(), keys()).len(), 0);
    }
}
