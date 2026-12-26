use std::{collections::HashMap, mem, ops::Range};

use pulldown_cmark::{CowStr, Event};

pub const NOTE_ANCHOR: &str = "fn-";

pub type NoteEvents<'a> = Vec<(Event<'a>, Range<usize>)>;

#[derive(Default)]
pub struct Notes<'a> {
    names: Vec<CowStr<'a>>,
    numbers: HashMap<CowStr<'a>, usize>,

    written: Vec<CowStr<'a>>,
    events: HashMap<CowStr<'a>, NoteEvents<'a>>,
}

impl<'a> Notes<'a> {
    pub fn number(&mut self, name: &CowStr<'a>) -> usize {
        if let Some(number) = self.numbers.get(name) {
            return *number;
        }

        self.names.push(name.clone());
        self.numbers.insert(name.clone(), self.names.len());

        self.names.len()
    }

    pub fn keep(&mut self, name: CowStr<'a>, events: NoteEvents<'a>) {
        if !self.events.contains_key(&name) {
            self.written.push(name.clone());
            self.events.insert(name, events);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.written.is_empty()
    }

    pub fn number_the_rest(&mut self) {
        for name in mem::take(&mut self.written) {
            self.number(&name);
        }
    }

    pub fn take(&mut self, nth: usize) -> Option<(String, NoteEvents<'a>)> {
        let name = self.names.get(nth)?;

        Some((anchor(name), self.events.remove(name).unwrap_or_default()))
    }
}

pub fn anchor(name: &str) -> String {
    format!("{NOTE_ANCHOR}{name}")
}
