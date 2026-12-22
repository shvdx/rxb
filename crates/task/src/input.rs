use ratatui::crossterm::event::KeyCode;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Default)]
pub struct Input {
    text: String,
    cursor: usize,
}

impl Input {
    pub fn new(text: &str) -> Input {
        Input {
            text: text.to_owned(),
            cursor: text.len(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn on_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char(letter) => self.insert(letter.encode_utf8(&mut [0; 4])),
            KeyCode::Left => self.cursor = self.before(),
            KeyCode::Right => self.cursor = self.after(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::Backspace => {
                let start = self.before();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Delete => {
                let end = self.after();
                self.text.replace_range(self.cursor..end, "");
            }
            _ => {}
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.insert(&text.replace(char::is_control, " "));
    }

    fn insert(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    fn before(&self) -> usize {
        let letter = self.text[..self.cursor].chars().next_back();

        self.cursor - letter.map_or(0, char::len_utf8)
    }

    fn after(&self) -> usize {
        let letter = self.text[self.cursor..].chars().next();

        self.cursor + letter.map_or(0, char::len_utf8)
    }

    pub fn visible(&self, width: usize) -> (String, usize) {
        let (left, right) = self.text.split_at(self.cursor);
        let left = tail(left, width);
        let column = left.width();
        let mut shown = left.to_owned();
        let mut used = column;

        for letter in right.chars() {
            used += letter.width().unwrap_or(0);

            if used > width {
                break;
            }

            shown.push(letter);
        }

        (shown, column)
    }
}

fn tail(text: &str, width: usize) -> &str {
    let mut used = 0;

    for (index, letter) in text.char_indices().rev() {
        used += letter.width().unwrap_or(0);

        if used > width {
            return &text[index + letter.len_utf8()..];
        }
    }

    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(input: &mut Input, codes: &[KeyCode]) {
        for code in codes {
            input.on_key(*code);
        }
    }

    #[test]
    fn edits_happen_at_the_cursor() {
        use KeyCode::{Backspace, Char, Delete, End, Home, Left, Right};

        let mut input = Input::new("日é");

        press(
            &mut input,
            &[Right, Left, Char('x'), Left, Left, Left, Delete],
        );
        assert_eq!(input.text(), "xé");

        press(&mut input, &[Backspace, Char('a'), End, Delete, Backspace]);
        assert_eq!(input.text(), "ax");

        press(&mut input, &[Home, Right]);
        input.paste("1\n2");
        assert_eq!(input.text(), "a1 2x");
    }

    #[test]
    fn the_cursor_stays_visible() {
        let mut input = Input::new("0123456789");
        assert_eq!(input.visible(4), ("6789".to_owned(), 4));

        press(&mut input, &[KeyCode::Left; 3]);
        assert_eq!(input.visible(4), ("3456".to_owned(), 4));

        press(&mut input, &[KeyCode::Home]);
        assert_eq!(input.visible(4), ("0123".to_owned(), 0));
    }
}
