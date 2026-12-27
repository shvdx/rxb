use std::{
    fs::File,
    io::{self, Read},
    mem,
};

use crate::common::{
    keys::Key,
    screen::{
        grid::Grid,
        parser::{ESC, LAST_COLOR, Parser, answered_id},
        system::{forget_input, open_terminal},
    },
};

const READS_MAX: usize = 16;

pub const MOUSE_ON: &str = "\x1b[?1002h\x1b[?1006h\x1b[?1016h\x1b[?1016$p";
pub const MOUSE_OFF: &str = "\x1b[?1016l\x1b[?1006l\x1b[?1002l";
pub const KEYS_ON: &str = "\x1b[>31u\x1b[?u\x1b[?2004h\x1b[?1004h";
pub const KEYS_OFF: &str = "\x1b[?1004l\x1b[?2004l\x1b[<u";
pub const ASK_CELL: &str = "\x1b[16t";

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Leave,
    ShutDown,
    FocusLost,
    Key(Key),
    Text(String),
    Mouse(Event),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Press,
    Drag,
    Release,
    Wheel { right: f64, down: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    pub action: Action,
    pub x: f64,
    pub y: f64,
}

pub struct Reader {
    tty: File,
    parser: Parser,
}

impl Reader {
    pub fn open() -> io::Result<Reader> {
        Ok(Reader {
            tty: open_terminal()?,
            parser: Parser::default(),
        })
    }

    pub fn inputs(&mut self, cell: (f64, f64)) -> io::Result<Vec<Input>> {
        self.read_bytes()?;

        Ok(self.parser.inputs(cell))
    }

    fn read_bytes(&mut self) -> io::Result<()> {
        let mut chunk = [0; 4096];

        for _ in 0..READS_MAX {
            match self.tty.read(&mut chunk) {
                Ok(0) => return Err(io::Error::other("the terminal closed")),
                Ok(count) => self.parser.bytes.extend_from_slice(&chunk[..count]),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => return Err(err),
            }
        }

        Ok(())
    }

    pub fn grid(&self) -> io::Result<Grid> {
        Grid::read(&self.tty)
    }

    pub fn discard(&self) {
        forget_input(&self.tty);
    }

    pub fn cell(&self) -> Option<(f64, f64)> {
        self.parser.cell
    }

    pub fn forget_cell(&mut self) {
        self.parser.cell = None;
    }

    pub fn read_answers(&mut self) -> io::Result<()> {
        self.read_bytes()?;

        let answers = self.parser.bytes.split(|byte| *byte == ESC);
        self.parser.answered.extend(answers.filter_map(answered_id));

        Ok(())
    }

    pub fn answered(&self) -> &[u32] {
        &self.parser.answered
    }

    pub fn forget_answer(&mut self, id: u32) {
        self.parser.answered.retain(|answered| *answered != id);
    }

    pub fn colors(&mut self) -> Option<String> {
        let is_whole = self.parser.colors.contains(LAST_COLOR);

        is_whole.then(|| mem::take(&mut self.parser.colors))
    }

    pub fn forget_colors(&mut self) {
        self.parser.colors.clear();
    }
}
