use ratatui::text::{Line, Span};

use crate::{
    img::{album::Album, kitty::Cells, picture::Room},
    markdown::{
        inline::{Inline, MUTED, Text, clean},
        laid::laid,
    },
    rows::{Part, wrap, wrap_laid},
};

const GAP: usize = 2;
const PART_OF_COLS: usize = 3;
const VALUE_COLS_MIN: usize = 10;

#[derive(Debug, PartialEq)]
pub struct Facts {
    all: Vec<(String, Text)>,
    pub source: String,
}

struct Entry<'a> {
    name: &'a str,
    value: String,
    joint: Joint,
}

#[derive(Clone, Copy)]
enum Joint {
    Line,
    Space,
}

impl Facts {
    pub fn read(source: &str) -> Option<Facts> {
        let inner = source.trim().strip_prefix("---")?.strip_suffix("---")?;
        let mut entries: Vec<Entry> = Vec::new();

        for line in inner.lines() {
            let text = line.trim();
            let is_inner = line.starts_with([' ', '\t', '-']);

            if text.is_empty() || text.starts_with('#') {
                continue;
            }

            if is_inner {
                entries.last_mut()?.add(text);
            } else {
                entries.push(Entry::read(line)?);
            }
        }

        let all = entries.into_iter().map(|entry| {
            let value = text_of(entry.value.trim());
            (clean(entry.name), value)
        });

        Some(Facts {
            all: all.collect(),
            source: source.to_owned(),
        })
    }

    pub fn parts(&self, room: Room, album: &mut Album) -> Option<Vec<Part>> {
        let names = self.all.iter().map(|(name, _)| text::text_cols(name));
        let name_cols = names.max()?.min(room.cols / PART_OF_COLS).max(1);

        let value_start = name_cols + GAP;
        let value_cols = room.cols.checked_sub(value_start)?;

        if value_cols < VALUE_COLS_MIN {
            return None;
        }

        let mut out = Vec::new();

        for (name, value) in &self.all {
            let name = Span::raw(name.clone()).style(theme::muted());
            let mut names = wrap(&[name], name_cols).into_iter();

            let value_room = Room {
                cols: value_cols,
                ..room
            };
            let mut values = wrap_laid(&laid(value, value_room, album), value_cols).into_iter();

            loop {
                let (name, value) = match (names.next(), values.next()) {
                    (None, None) => break,
                    (name, value) => (name.unwrap_or_default(), value.unwrap_or_default()),
                };

                out.push(side_by_side(name, value, value_start));
            }
        }

        Some(out)
    }
}

fn side_by_side(name: Part, value: Part, value_start: usize) -> Part {
    let free = value_start.saturating_sub(name.line.width());
    let mut spans = name.line.spans;

    spans.push(Span::raw(" ".repeat(free)));
    spans.extend(value.line.spans);

    let moved = |cells: &Cells| Cells {
        at: cells.at + value_start,
        ..cells.clone()
    };

    Part {
        pictures: value.pictures.iter().map(moved).collect(),
        links: value
            .links
            .iter()
            .map(|link| link.moved(value_start))
            .collect(),
        ..Part::new_line(Line::from(spans))
    }
}

fn text_of(value: &str) -> Text {
    let mut inline = Inline::default();

    for (nth, line) in value.lines().enumerate() {
        if nth > 0 {
            inline.break_line();
        }

        inline.add_text(line);
    }

    let mut text = inline.text();

    for span in &mut text.spans {
        span.style.fg = span.style.fg.or(Some(MUTED));
    }

    text
}

impl<'a> Entry<'a> {
    fn read(line: &'a str) -> Option<Entry<'a>> {
        let (name, value) = line.split_once(':')?;
        let is_name = !name.is_empty() && !name.contains(['{', '[', '"', '\'']);

        if !is_name || !(value.is_empty() || value.starts_with([' ', '\t'])) {
            return None;
        }

        let value = value.trim();
        let (value, joint) = match value.trim_end_matches(['+', '-']) {
            "|" => ("", Joint::Line),
            ">" => ("", Joint::Space),
            "" => ("", Joint::Line),
            _ => (value, Joint::Space),
        };

        Some(Entry {
            name: name.trim(),
            value: without_quotes(value).to_owned(),
            joint,
        })
    }

    fn add(&mut self, text: &str) {
        let item = text.strip_prefix("- ").map(str::trim);

        let joint = match (item, self.joint) {
            _ if self.value.is_empty() => "",
            (Some(_), _) => ", ",
            (None, Joint::Line) => "\n",
            (None, Joint::Space) => " ",
        };

        self.value.push_str(joint);
        self.value.push_str(without_quotes(item.unwrap_or(text)));
    }
}

fn without_quotes(value: &str) -> &str {
    let quoted = |quote: char| value.strip_prefix(quote)?.strip_suffix(quote);

    quoted('"').or_else(|| quoted('\'')).unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use crate::{markdown::blocks, rows::text_rows};

    fn shown(source: &str, cols: usize) -> Vec<String> {
        text_rows(&blocks(source), cols)
            .iter()
            .map(|row| row.line.to_string().trim_end().to_owned())
            .collect()
    }

    #[test]
    fn the_front_of_a_file_is_a_small_table() {
        let source = "---\n# note\nname: \"rxb\"\ntags:\n  - one\n  - 'two'\ntext: >-\n  a long\n  \
                      line\nmeta:\n  a: 1\n  b: 2\nempty:\n---\n\n# Title";
        let expected = [
            "name   rxb",
            "tags   one, two",
            "text   a long line",
            "meta   a: 1",
            "       b: 2",
            "empty",
            "",
            "Title",
        ];

        assert_eq!(shown(source, 40)[..8], expected);
    }

    #[test]
    fn long_values_wrap_beside_their_name() {
        let source = "---\ndescription: one two three four\n---";
        let expected = ["descri  one two", "ption   three four"];

        assert_eq!(shown(source, 18), expected);
    }

    #[test]
    fn what_is_not_a_plain_list_of_names_stays_as_it_is() {
        for source in [
            "---\n{a: 1}\n---",
            "---\n- a\n---",
            "---\nhttps://a.b\n---",
            "---\na: 1\n---",
        ] {
            assert_eq!(shown(source, 9).concat(), source.replace('\n', ""));
        }
    }
}
