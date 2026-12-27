use std::{
    fs::File,
    io::{self, Read},
    mem,
};

use crate::common::{
    keys::{self, Key, KeyPhase, tapped},
    screen::system::{forget_input, open_terminal},
};

const READS_MAX: usize = 16;
const SEQUENCE_MAX: usize = 256;
const COLORS_MAX: usize = 1024;
const LAST_COLOR: &str = "]4;5;";
const PASTE_MAX: usize = 1 << 20;

const CTRL_C: u8 = 0x03;
const CTRL_Q: u8 = 0x11;
const CTRL_X: u8 = 0x18;
const ESC: u8 = 0x1b;
const BELL: u8 = 0x07;

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
const REPORTS_RELEASES: u32 = 2;

const KEY_MODIFIERS: u8 = keys::SHIFT | keys::OPTION | keys::CONTROL | keys::COMMAND;

const MOTION: u32 = 32;
const WHEEL: u32 = 64;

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

#[derive(Default)]
struct Parser {
    bytes: Vec<u8>,
    is_in_pixels: bool,
    has_releases: bool,
    cell: Option<(f64, f64)>,
    colors: String,
    answered: Vec<u32>,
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

impl Parser {
    fn inputs(&mut self, cell: (f64, f64)) -> Vec<Input> {
        let bytes = mem::take(&mut self.bytes);
        let mut inputs = Vec::new();
        let mut rest = bytes.as_slice();

        while !rest.is_empty() {
            let is_paste = rest.starts_with(PASTE_START);
            let length = match is_paste {
                true => paste_length(rest),
                false => sequence_length(rest),
            };

            let Some(length) = length else {
                break;
            };

            let (sequence, next) = rest.split_at(length);
            rest = next;

            let input = match is_paste {
                true => pasted(sequence),
                false => self.input(sequence, cell),
            };

            match (inputs.last_mut(), input) {
                (Some(Input::Text(text)), Some(Input::Text(more))) => text.push_str(&more),
                (_, input) => inputs.extend(input),
            }
        }

        self.bytes = rest.to_vec();

        inputs
    }

    fn input(&mut self, sequence: &[u8], cell: (f64, f64)) -> Option<Input> {
        match sequence {
            [CTRL_C | CTRL_X] => Some(Input::Leave),
            [CTRL_Q] => Some(Input::ShutDown),
            b"\x1b[O" => Some(Input::FocusLost),
            b"\x1b[?1016;1$y" | b"\x1b[?1016;3$y" => {
                self.is_in_pixels = true;
                None
            }
            [ESC, b'[', b'?', flags @ .., b'u'] => {
                self.has_releases = number(flags).is_some_and(|it| it & REPORTS_RELEASES != 0);
                None
            }
            [ESC, b'[', b'6', b';', size @ .., b't'] => {
                self.cell = cell_size(size);
                None
            }
            [ESC, b'[', b'<', ..] => mouse(sequence, self.is_in_pixels, cell).map(Input::Mouse),
            [ESC, b'[', fields @ .., last] => key(fields, *last, self.has_releases),
            [ESC, b']', color @ ..] => {
                if self.colors.len() + sequence.len() <= COLORS_MAX {
                    self.colors.push(']');
                    self.colors.push_str(&String::from_utf8_lossy(color));
                }

                None
            }
            [ESC, answer @ ..] if answer.starts_with(b"_G") => {
                self.answered.extend(answered_id(answer));
                None
            }
            [ESC] => Some(Input::Key(tapped(keys::ESCAPE, 0, None))),
            [ESC, ..] => None,
            _ => typed(sequence),
        }
    }
}

fn answered_id(answer: &[u8]) -> Option<u32> {
    let answer = answer.strip_prefix(b"_G")?;
    let fields = str::from_utf8(answer).ok()?.split_once(';')?.0;
    let mut fields = fields.split(',');

    fields.find_map(|field| field.strip_prefix("i=")?.parse().ok())
}

fn paste_length(bytes: &[u8]) -> Option<usize> {
    let mut ends = bytes.windows(PASTE_END.len());

    match ends.position(|end| end == PASTE_END) {
        Some(index) => Some(index + PASTE_END.len()),
        None if bytes.len() > PASTE_MAX => Some(bytes.len()),
        None => None,
    }
}

fn pasted(sequence: &[u8]) -> Option<Input> {
    let text = sequence.strip_prefix(PASTE_START)?;
    let text = text.strip_suffix(PASTE_END)?;
    let text = String::from_utf8_lossy(text);

    let text = text.replace("\r\n", "\n").replace('\r', "\n");

    (!text.is_empty()).then_some(Input::Text(text))
}

fn sequence_length(bytes: &[u8]) -> Option<usize> {
    assert!(!bytes.is_empty());

    if bytes[0] != ESC {
        let length = match bytes[0] {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => 1,
        };

        return (bytes.len() >= length).then_some(length);
    }

    let end = match bytes.get(1)? {
        b'[' => bytes[2..]
            .iter()
            .position(|byte| (0x40..=0x7e).contains(byte))
            .map(|index| index + 3),
        b']' => color_length(bytes),
        b'_' | b'P' => bytes
            .windows(2)
            .position(|pair| pair == b"\x1b\\")
            .map(|index| index + 2),
        b'O' => (bytes.len() >= 3).then_some(3),
        &ESC => Some(1),
        _ => Some(2),
    };

    match end {
        None if bytes.len() > SEQUENCE_MAX => Some(1),
        end => end,
    }
}

fn color_length(bytes: &[u8]) -> Option<usize> {
    let is_end = |byte: &u8| [BELL, ESC].contains(byte);
    let end = bytes[2..].iter().position(is_end)? + 2;
    let length = if bytes[end] == BELL { end + 1 } else { end + 2 };

    (bytes.len() >= length).then_some(length)
}

fn number(digits: &[u8]) -> Option<u32> {
    str::from_utf8(digits).ok()?.parse().ok()
}

fn typed(sequence: &[u8]) -> Option<Input> {
    let text = str::from_utf8(sequence).ok()?.chars().next()?;
    let (code, modifiers) = match text {
        '\t' => (keys::TAB, 0),
        '\r' | '\n' => (keys::ENTER, 0),
        '\x08' | '\x7f' => (keys::BACKSPACE, 0),
        '\x01'..='\x1a' => (u32::from(text) + 0x60, keys::CONTROL),
        ' '..='~' => (u32::from(text), 0),
        '\0'..='\x1f' => return None,
        _ => return Some(Input::Text(text.to_string())),
    };

    let printed = (' '..='~').contains(&text).then_some(text);

    Some(Input::Key(tapped(code, modifiers, printed)))
}

fn key(fields: &[u8], last: u8, has_releases: bool) -> Option<Input> {
    let mut fields = str::from_utf8(fields).ok()?.split(';');
    let mut codes = fields.next()?.split(':');
    let mut states = fields.next().unwrap_or_default().split(':');

    let code = key_code(codes.next()?.parse().ok(), last)?;
    let modifiers: u32 = states.next()?.parse().unwrap_or(1);
    let modifiers = modifiers.saturating_sub(1) as u8;

    let phase = match states.next() {
        _ if !has_releases => KeyPhase::Tap,
        Some("2") => KeyPhase::Repeat,
        Some("3") => KeyPhase::Release,
        _ => KeyPhase::Press,
    };

    let text = fields.next().unwrap_or_default().split(':');
    let text = text.filter_map(|code| char::from_u32(code.parse().ok()?));
    let text: String = text.filter(|text| !text.is_control()).collect();

    let mut letters = text.chars();
    let key = Key {
        code,
        modifiers: modifiers & KEY_MODIFIERS,
        text: letters.next(),
        phase,
    };
    let is_one_key =
        key.text.is_none_or(|text| keys::usage_of(text).is_some()) && letters.next().is_none();

    if key.modifiers == keys::CONTROL
        && let Some(end) = ending(code)
    {
        return matches!(phase, KeyPhase::Press | KeyPhase::Tap).then_some(end);
    }

    if is_one_key || key.is_shortcut() || phase == KeyPhase::Release {
        return Some(Input::Key(key));
    }

    (phase != KeyPhase::Repeat).then_some(Input::Text(text))
}

fn ending(code: u32) -> Option<Input> {
    match char::from_u32(code)? {
        'c' | 'x' => Some(Input::Leave),
        'q' => Some(Input::ShutDown),
        _ => None,
    }
}

fn key_code(number: Option<u32>, last: u8) -> Option<u32> {
    match (last, number) {
        (b'u', Some(code)) => Some(code),
        (b'A', _) => Some(keys::UP),
        (b'B', _) => Some(keys::DOWN),
        (b'C', _) => Some(keys::RIGHT),
        (b'D', _) => Some(keys::LEFT),
        (b'H', _) | (b'~', Some(1 | 7)) => Some(keys::HOME),
        (b'F', _) | (b'~', Some(4 | 8)) => Some(keys::END),
        (b'~', Some(3)) => Some(keys::DELETE),
        (b'~', Some(5)) => Some(keys::PAGE_UP),
        (b'~', Some(6)) => Some(keys::PAGE_DOWN),
        _ => None,
    }
}

fn cell_size(fields: &[u8]) -> Option<(f64, f64)> {
    let (height, width) = str::from_utf8(fields).ok()?.split_once(';')?;
    let (width, height): (u16, u16) = (width.parse().ok()?, height.parse().ok()?);

    (width > 0 && height > 0).then_some((width.into(), height.into()))
}

fn mouse(sequence: &[u8], is_in_pixels: bool, cell: (f64, f64)) -> Option<Event> {
    let (last, fields) = sequence[3..].split_last()?;
    let mut fields = str::from_utf8(fields).ok()?.split(';');

    let code: u32 = fields.next()?.parse().ok()?;
    let x: f64 = fields.next()?.parse().ok()?;
    let y: f64 = fields.next()?.parse().ok()?;

    let (x, y) = if is_in_pixels {
        (x, y)
    } else {
        ((x - 0.5) * cell.0, (y - 0.5) * cell.1)
    };

    let action = match (code & WHEEL != 0, code & 3) {
        (true, 0) => wheel(0.0, -1.0),
        (true, 1) => wheel(0.0, 1.0),
        (true, 2) => wheel(-1.0, 0.0),
        (true, _) => wheel(1.0, 0.0),
        (false, 0) if *last == b'm' => Action::Release,
        (false, 0) if code & MOTION != 0 => Action::Drag,
        (false, 0) => Action::Press,
        _ => return None,
    };

    Some(Event { action, x, y })
}

fn wheel(right: f64, down: f64) -> Action {
    Action::Wheel { right, down }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: (f64, f64) = (10.0, 20.0);

    fn inputs(parser: &mut Parser, bytes: &[u8]) -> Vec<Input> {
        parser.bytes.extend_from_slice(bytes);

        parser.inputs(CELL)
    }

    fn read(parser: &mut Parser, bytes: &[u8]) -> Vec<(Action, f64, f64)> {
        let inputs = inputs(parser, bytes).into_iter();

        inputs
            .filter_map(|input| match input {
                Input::Mouse(event) => Some((event.action, event.x, event.y)),
                _ => None,
            })
            .collect()
    }

    fn key_input(code: u32, modifiers: u8, text: Option<char>, phase: KeyPhase) -> Input {
        Input::Key(Key {
            code,
            modifiers,
            text,
            phase,
        })
    }

    #[test]
    fn the_last_color_asked_for_ends_the_answer() {
        let asked = theme::ASK_COLORS.rsplit('\x1b').nth(1);

        assert!(asked.is_some_and(|asked| asked.starts_with(LAST_COLOR)));
    }

    #[test]
    fn a_mouse_reports_pixels_once_the_terminal_says_so() {
        let mut parser = Parser::default();

        assert_eq!(
            read(&mut parser, b"\x1b[<0;3;2M"),
            [(Action::Press, 25.0, 30.0)]
        );
        assert_eq!(read(&mut parser, b"\x1b[?1016;1$y"), []);
        assert_eq!(
            read(&mut parser, b"\x1b[<32;0;17M\x1b[<0;-4;17m"),
            [(Action::Drag, 0.0, 17.0), (Action::Release, -4.0, 17.0)]
        );
    }

    #[test]
    fn a_plain_escape_doesnt_break_the_answer_after_it() {
        let mut parser = Parser::default();

        assert!(inputs(&mut parser, b"\x1b").is_empty());
        assert_eq!(
            inputs(&mut parser, b"\x1b]10;rgb:ee/ee/ee\x1b\\a"),
            [
                key_input(keys::ESCAPE, 0, None, KeyPhase::Tap),
                key_input('a'.into(), 0, Some('a'), KeyPhase::Tap),
            ]
        );
        assert_eq!(parser.colors, "]10;rgb:ee/ee/ee\x1b\\");
    }

    #[test]
    fn colors_are_kept_until_the_last_one_is_there() {
        let mut parser = Parser::default();
        let first = b"\x1b]11;rgb:ff/ff/ff\x1b\\a\x1b]4;1;rgb:d0/40/40\x07b\x1b]4;5;rgb:b0/6";

        let typed = inputs(&mut parser, first);
        assert_eq!(typed.len(), 2);
        assert!(!parser.colors.contains(LAST_COLOR));

        assert_eq!(inputs(&mut parser, b"0/d0\x1b"), []);
        assert_eq!(inputs(&mut parser, b"\\"), []);
        assert_eq!(
            parser.colors,
            "]11;rgb:ff/ff/ff\x1b\\]4;1;rgb:d0/40/40\x07]4;5;rgb:b0/60/d0\x1b\\"
        );
    }

    #[test]
    fn a_terminal_tells_its_cell_size() {
        let mut parser = Parser::default();

        assert_eq!(read(&mut parser, b"\x1b[6;33;16t"), []);
        assert_eq!(parser.cell, Some((16.0, 33.0)));

        for wrong in [b"\x1b[6;0;16t".as_slice(), b"\x1b[6;33t", b"\x1b[6;;t"] {
            assert_eq!(read(&mut parser, wrong), []);
            assert_eq!(parser.cell, None);
        }
    }

    #[test]
    fn a_wheel_has_a_direction() {
        let mut parser = Parser::default();
        let events = read(&mut parser, b"\x1b[<64;1;1M\x1b[<65;1;1M\x1b[<67;1;1M");
        let actions: Vec<Action> = events.into_iter().map(|event| event.0).collect();

        assert_eq!(
            actions,
            [wheel(0.0, -1.0), wheel(0.0, 1.0), wheel(1.0, 0.0)]
        );
    }

    #[test]
    fn a_split_sequence_waits_for_its_end() {
        let mut parser = Parser::default();

        assert_eq!(read(&mut parser, b"x\x1b"), []);
        assert_eq!(read(&mut parser, b"[<0;3"), []);
        assert_eq!(read(&mut parser, b";2M").len(), 1);
        assert!(parser.bytes.is_empty());
    }

    #[test]
    fn only_real_presses_leave_or_shut_down() {
        let mut parser = Parser::default();

        assert_eq!(inputs(&mut parser, b"\x1b_Gi=1;OK\x11\x1b\\\x1b[2~"), []);
        assert_eq!(inputs(&mut parser, b"\x11"), [Input::ShutDown]);
        assert_eq!(inputs(&mut parser, b"\x18"), [Input::Leave]);
        assert_eq!(inputs(&mut parser, b"\x1b[113;5u"), [Input::ShutDown]);
        assert_eq!(inputs(&mut parser, b"\x1b[99;69u"), [Input::Leave]);
        assert_eq!(inputs(&mut parser, b"\x1b[120;5u"), [Input::Leave]);
        assert_eq!(inputs(&mut parser, b"\x1b[120;9u").len(), 1);
        assert_ne!(inputs(&mut parser, b"\x1b[120;9u"), [Input::Leave]);

        let not_alone = key_input(113, keys::CONTROL | keys::SHIFT, None, KeyPhase::Tap);
        assert_eq!(inputs(&mut parser, b"\x1b[113;6u"), [not_alone]);
    }

    #[test]
    fn a_key_goes_down_and_up() {
        let mut parser = Parser::default();

        assert_eq!(inputs(&mut parser, b"\x1b[?31u"), []);
        assert_eq!(
            inputs(&mut parser, b"\x1b[97:65;2;65u\x1b[97;2:2;65u\x1b[97;2:3u"),
            [
                key_input(97, keys::SHIFT, Some('A'), KeyPhase::Press),
                key_input(97, keys::SHIFT, Some('A'), KeyPhase::Repeat),
                key_input(97, keys::SHIFT, None, KeyPhase::Release),
            ]
        );
        assert_eq!(
            inputs(&mut parser, b"\x1b[1;1:1D\x1b[3;1:3~\x1b[13u\x1b[97;9u"),
            [
                key_input(keys::LEFT, 0, None, KeyPhase::Press),
                key_input(keys::DELETE, 0, None, KeyPhase::Release),
                key_input(keys::ENTER, 0, None, KeyPhase::Press),
                key_input(97, keys::COMMAND, None, KeyPhase::Press),
            ]
        );
    }

    #[test]
    fn a_simple_terminal_only_taps() {
        let mut parser = Parser::default();

        assert_eq!(
            inputs(&mut parser, b"a\r\x7f\x01\x1b[C\x1bOP"),
            [
                key_input(97, 0, Some('a'), KeyPhase::Tap),
                key_input(keys::ENTER, 0, None, KeyPhase::Tap),
                key_input(keys::BACKSPACE, 0, None, KeyPhase::Tap),
                key_input(97, keys::CONTROL, None, KeyPhase::Tap),
                key_input(keys::RIGHT, 0, None, KeyPhase::Tap),
            ]
        );
    }

    #[test]
    fn what_no_key_can_type_is_text() {
        let mut parser = Parser::default();
        let text = |text: &str| Input::Text(text.to_owned());

        assert_eq!(
            inputs(&mut parser, "\x1b[?31ué😀".as_bytes()),
            [text("é😀")]
        );
        assert_eq!(inputs(&mut parser, b"\xf0\x9f"), []);
        assert_eq!(inputs(&mut parser, b"\x98\x80"), [text("😀")]);
        assert_eq!(inputs(&mut parser, b"\x1b[0;;104:105u"), [text("hi")]);
        assert_eq!(
            inputs(&mut parser, b"\x1b[101;3;233u\x1b[101;3:2;233u"),
            [text("é")]
        );
    }

    #[test]
    fn a_paste_is_one_text() {
        let mut parser = Parser::default();

        assert_eq!(inputs(&mut parser, b"\x1b[200~one\r\x11"), []);
        assert_eq!(
            inputs(&mut parser, b"\x1b[Dtwo\x1b[201~\x1b[O"),
            [
                Input::Text("one\n\x11\x1b[Dtwo".to_owned()),
                Input::FocusLost
            ]
        );
        assert_eq!(inputs(&mut parser, b"\x1b[200~\x1b[201~"), []);
    }

    #[test]
    fn noise_does_not_pile_up() {
        let mut parser = Parser::default();

        read(&mut parser, b"\x1b[<x;1;1M\x1b[<0;1M\x1b[<2;1;1M");
        assert!(parser.bytes.is_empty());

        read(&mut parser, b"\x1b]");
        read(&mut parser, &[b'0'; 4096]);
        assert!(parser.bytes.is_empty());
    }
}
