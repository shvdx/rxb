pub const SHIFT: u8 = 1;
pub const OPTION: u8 = 2;
pub const CONTROL: u8 = 4;
pub const COMMAND: u8 = 8;

pub const TAB: u32 = 9;
pub const ENTER: u32 = 13;
pub const ESCAPE: u32 = 27;
pub const BACKSPACE: u32 = 127;

pub const DELETE: u32 = 57349;
pub const LEFT: u32 = 57350;
pub const RIGHT: u32 = 57351;
pub const UP: u32 = 57352;
pub const DOWN: u32 = 57353;
pub const PAGE_UP: u32 = 57354;
pub const PAGE_DOWN: u32 = 57355;
pub const HOME: u32 = 57356;
pub const END: u32 = 57357;
const PAD_ENTER: u32 = 57414;

const HELD_MAX: usize = 16;
const USAGE_A: u32 = 0x04;
const USAGE_V: u32 = 0x19;
const USAGE_HOME: u32 = 0x4a;
const USAGE_UP: u32 = 0x52;
const USAGE_CONTROL: u32 = 0xe0;

const MODIFIERS: [(u8, u32); 4] = [
    (CONTROL, USAGE_CONTROL),
    (SHIFT, 0xe1),
    (OPTION, 0xe2),
    (COMMAND, 0xe3),
];

const SYMBOLS: [(char, char, u32); 22] = [
    ('1', '!', 0x1e),
    ('2', '@', 0x1f),
    ('3', '#', 0x20),
    ('4', '$', 0x21),
    ('5', '%', 0x22),
    ('6', '^', 0x23),
    ('7', '&', 0x24),
    ('8', '*', 0x25),
    ('9', '(', 0x26),
    ('0', ')', 0x27),
    (' ', ' ', 0x2c),
    ('-', '_', 0x2d),
    ('=', '+', 0x2e),
    ('[', '{', 0x2f),
    (']', '}', 0x30),
    ('\\', '|', 0x31),
    (';', ':', 0x33),
    ('\'', '"', 0x34),
    ('`', '~', 0x35),
    (',', '<', 0x36),
    ('.', '>', 0x37),
    ('/', '?', 0x38),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPhase {
    Press,
    Repeat,
    Release,
    Tap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub code: u32,
    pub modifiers: u8,
    pub text: Option<char>,
    pub phase: KeyPhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub usage: u32,
    pub is_down: bool,
}

#[derive(Default)]
pub struct Keys {
    held: Vec<(u32, u32)>,
    modifiers: u8,
    is_repeating: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Cursor,
}

impl Stroke {
    pub fn kind(self) -> Option<Kind> {
        match self.usage {
            USAGE_CONTROL.. => None,
            USAGE_HOME..=USAGE_UP => Some(Kind::Cursor),
            _ => Some(Kind::Text),
        }
    }
}

impl Key {
    pub fn is_shortcut(&self) -> bool {
        self.modifiers & (CONTROL | COMMAND) != 0
    }

    fn chord(&self) -> Option<(u32, u8)> {
        if let Some(text) = self.text
            && !self.is_shortcut()
        {
            let (usage, is_shifted) = usage_of(text)?;
            return Some((usage, if is_shifted { SHIFT } else { 0 }));
        }

        let usage = match self.code {
            TAB => 0x2b,
            ENTER | PAD_ENTER => 0x28,
            ESCAPE => 0x29,
            BACKSPACE => 0x2a,

            DELETE => 0x4c,
            LEFT => 0x50,
            RIGHT => 0x4f,
            UP => 0x52,
            DOWN => 0x51,

            PAGE_UP => 0x4b,
            PAGE_DOWN => 0x4e,
            HOME => 0x4a,
            END => 0x4d,

            code => usage_of(char::from_u32(code)?)?.0,
        };

        Some((usage, self.modifiers))
    }
}

impl Keys {
    pub fn repeating() -> Keys {
        Keys {
            is_repeating: true,
            ..Keys::default()
        }
    }

    pub fn take(&mut self, key: Key) -> Vec<Stroke> {
        let mut strokes = Vec::new();

        if key.phase == KeyPhase::Release {
            self.release(key.code, &mut strokes);
            return strokes;
        }

        let Some((usage, modifiers)) = key.chord() else {
            return strokes;
        };

        match key.phase {
            KeyPhase::Press if !key.is_shortcut() => {
                self.hold(key.code, usage, modifiers, &mut strokes);
            }
            KeyPhase::Repeat if !key.is_shortcut() => {
                if self.is_repeating {
                    strokes.push(down(usage));
                }
            }
            _ => self.tap(usage, modifiers, &mut strokes),
        }

        strokes
    }

    pub fn lift(&mut self) -> Vec<Stroke> {
        let mut strokes: Vec<Stroke> = self.held.drain(..).map(|(_, usage)| up(usage)).collect();
        self.hold_modifiers(0, &mut strokes);

        strokes
    }

    fn hold(&mut self, code: u32, usage: u32, modifiers: u8, strokes: &mut Vec<Stroke>) {
        if self.held.iter().any(|held| held.0 == code) {
            return;
        }

        if self.held.len() >= HELD_MAX {
            strokes.extend(self.lift());
        }

        self.hold_modifiers(modifiers, strokes);
        self.held.push((code, usage));
        strokes.push(down(usage));
    }

    fn tap(&mut self, usage: u32, modifiers: u8, strokes: &mut Vec<Stroke>) {
        let before = self.modifiers;

        self.hold_modifiers(modifiers, strokes);
        strokes.extend([down(usage), up(usage)]);
        self.hold_modifiers(before, strokes);
    }

    fn release(&mut self, code: u32, strokes: &mut Vec<Stroke>) {
        if let Some(index) = self.held.iter().position(|held| held.0 == code) {
            strokes.push(up(self.held.remove(index).1));
        }

        if self.held.is_empty() {
            self.hold_modifiers(0, strokes);
        }
    }

    fn hold_modifiers(&mut self, modifiers: u8, strokes: &mut Vec<Stroke>) {
        for (bit, usage) in MODIFIERS {
            if (self.modifiers ^ modifiers) & bit != 0 {
                strokes.push(Stroke {
                    usage,
                    is_down: modifiers & bit != 0,
                });
            }
        }

        self.modifiers = modifiers;
    }
}

pub fn paste() -> Vec<Stroke> {
    let mut strokes = Vec::new();
    Keys::default().tap(USAGE_V, COMMAND, &mut strokes);

    strokes
}

pub fn typed(text: char) -> Option<Key> {
    match text {
        '\n' => Some(tapped(ENTER, 0, None)),
        '\t' => Some(tapped(TAB, 0, None)),
        _ if can_type(text) => Some(tapped(text.into(), 0, Some(text))),
        _ => None,
    }
}

pub fn named(name: &str) -> Option<Key> {
    let (modifiers, key) = match name.rsplit_once('+') {
        Some((modifiers, key)) if !key.is_empty() => (modifiers, key),
        _ => ("", name),
    };
    let mut held = 0;

    for modifier in modifiers.split('+').filter(|modifier| !modifier.is_empty()) {
        held |= match modifier {
            "cmd" => COMMAND,
            "ctrl" => CONTROL,
            "shift" => SHIFT,
            "option" => OPTION,
            _ => return None,
        };
    }

    let code = match key {
        "enter" => ENTER,
        "delete" => BACKSPACE,
        "tab" => TAB,
        "escape" => ESCAPE,
        "space" => ' '.into(),

        "left" => LEFT,
        "right" => RIGHT,
        "up" => UP,
        "down" => DOWN,

        key => {
            let mut letters = key.chars();
            let letter = letters.next().filter(|letter| can_type(*letter))?;

            if letters.next().is_some() {
                return None;
            }

            letter.into()
        }
    };

    Some(tapped(code, held, None))
}

pub fn tapped(code: u32, modifiers: u8, text: Option<char>) -> Key {
    Key {
        code,
        modifiers,
        text,
        phase: KeyPhase::Tap,
    }
}

pub fn can_type(text: char) -> bool {
    usage_of(text).is_some()
}

fn usage_of(text: char) -> Option<(u32, bool)> {
    if text.is_ascii_alphabetic() {
        let index = u32::from(text.to_ascii_lowercase()) - u32::from('a');
        return Some((USAGE_A + index, text.is_ascii_uppercase()));
    }

    let mut symbols = SYMBOLS.iter();
    let symbol = symbols.find(|symbol| symbol.0 == text || symbol.1 == text)?;

    Some((symbol.2, symbol.0 != text))
}

fn down(usage: u32) -> Stroke {
    Stroke {
        usage,
        is_down: true,
    }
}

fn up(usage: u32) -> Stroke {
    Stroke {
        usage,
        is_down: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: char, modifiers: u8, text: Option<char>, phase: KeyPhase) -> Key {
        Key {
            code: code.into(),
            modifiers,
            text,
            phase,
        }
    }

    fn short(strokes: &[Stroke]) -> Vec<(u32, bool)> {
        let strokes = strokes.iter();

        strokes
            .map(|stroke| (stroke.usage, stroke.is_down))
            .collect()
    }

    #[test]
    fn keys_are_found_by_name() {
        let strokes = |name| short(&Keys::default().take(named(name).unwrap()));

        assert_eq!(strokes("enter"), [(0x28, true), (0x28, false)]);
        assert_eq!(
            strokes("cmd+a"),
            [(0xe3, true), (0x04, true), (0x04, false), (0xe3, false)]
        );
        assert_eq!(named("shift+cmd+left").unwrap().modifiers, SHIFT | COMMAND);
        assert!(named("entr").is_none() && named("hyper+a").is_none() && named("").is_none());

        assert_eq!(typed('\n').unwrap().code, ENTER);
        assert_eq!(typed('A').unwrap().text, Some('A'));
        assert!(typed('é').is_none());
    }

    #[test]
    fn every_printable_character_has_one_key() {
        let mut chords: Vec<(u32, bool)> =
            (' '..='~').map(|text| usage_of(text).unwrap()).collect();
        chords.sort_unstable();
        chords.dedup();

        assert_eq!(chords.len(), 95);
        assert_eq!(usage_of('a'), Some((0x04, false)));
        assert_eq!(usage_of('Z'), Some((0x1d, true)));
        assert_eq!(usage_of('?'), Some((0x38, true)));
        assert_eq!(usage_of(' '), Some((0x2c, false)));
        assert!(!can_type('é') && !can_type('\n'));
    }

    #[test]
    fn a_key_is_held_as_long_as_the_finger_holds_it() {
        let mut keys = Keys::default();

        let strokes = keys.take(key('a', SHIFT, Some('A'), KeyPhase::Press));
        assert_eq!(short(&strokes), [(0xe1, true), (0x04, true)]);
        assert!(
            keys.take(key('a', SHIFT, Some('A'), KeyPhase::Repeat))
                .is_empty()
        );

        let strokes = keys.take(key('b', 0, Some('b'), KeyPhase::Press));
        assert_eq!(short(&strokes), [(0xe1, false), (0x05, true)]);

        let strokes = keys.take(key('a', 0, None, KeyPhase::Release));
        assert_eq!(short(&strokes), [(0x04, false)]);
        let strokes = keys.take(key('b', 0, None, KeyPhase::Release));
        assert_eq!(short(&strokes), [(0x05, false)]);
        assert!(keys.take(key('b', 0, None, KeyPhase::Release)).is_empty());
    }

    #[test]
    fn a_modifier_is_let_go_with_the_last_key() {
        let mut keys = Keys::default();

        keys.take(key('b', OPTION, None, KeyPhase::Press));
        let strokes = keys.take(key('b', OPTION, None, KeyPhase::Release));

        assert_eq!(short(&strokes), [(0x05, false), (0xe2, false)]);
    }

    #[test]
    fn a_shortcut_is_a_tap_that_can_repeat() {
        let mut keys = Keys::default();
        let expected = [(0xe3, true), (0x04, true), (0x04, false), (0xe3, false)];

        for phase in [KeyPhase::Press, KeyPhase::Repeat, KeyPhase::Tap] {
            let strokes = keys.take(key('a', COMMAND, None, phase));
            assert_eq!(short(&strokes), expected);
        }

        assert!(
            keys.take(key('a', COMMAND, None, KeyPhase::Release))
                .is_empty()
        );
    }

    #[test]
    fn the_typed_character_decides_the_key() {
        let mut keys = Keys::default();
        let strokes = keys.take(key('&', SHIFT, Some('1'), KeyPhase::Tap));

        assert_eq!(short(&strokes), [(0x1e, true), (0x1e, false)]);
        assert!(keys.take(key('é', 0, None, KeyPhase::Tap)).is_empty());
    }

    #[test]
    fn everything_can_be_let_go() {
        let mut keys = Keys::default();

        keys.take(key('a', 0, Some('a'), KeyPhase::Press));
        keys.take(key('b', SHIFT, Some('B'), KeyPhase::Press));

        let strokes = keys.lift();
        assert_eq!(
            short(&strokes),
            [(0x04, false), (0x05, false), (0xe1, false)]
        );
        assert!(keys.lift().is_empty());
    }
}
