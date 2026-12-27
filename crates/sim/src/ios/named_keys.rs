use crate::common::keys::{
    BACKSPACE, COMMAND, CONTROL, DOWN, ENTER, ESCAPE, Key, LEFT, OPTION, RIGHT, SHIFT, TAB, UP,
    tapped, usage_of,
};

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

fn can_type(text: char) -> bool {
    usage_of(text).is_some()
}

#[cfg(test)]
mod tests {
    use crate::common::keys::Keys;

    use super::*;

    #[test]
    fn keys_are_found_by_name() {
        let strokes = |name| {
            let strokes = Keys::default().take(named(name).unwrap());
            let strokes = strokes.iter().map(|stroke| (stroke.usage, stroke.is_down));

            strokes.collect::<Vec<_>>()
        };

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
}
