use std::ops::Range;

use crate::json::tree::{Kind, Node};

const DEPTH_MAX: usize = 1024;
const WORDS: &[&str] = &["true", "false", "null"];
const ESCAPES: &[u8] = b"\"\\/bfnrt";
const HEX_DIGITS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mistake {
    pub at: usize,
    pub what: &'static str,
}

struct Reader<'a> {
    source: &'a str,
    bytes: &'a [u8],
    at: usize,

    nodes: Vec<Node>,
    open: Vec<u32>,
    roots: u32,

    needs_comma: bool,
    row_end: Option<usize>,
}

pub fn read(source: &str) -> Result<Vec<Node>, Mistake> {
    assert!(u32::try_from(source.len()).is_ok());

    let mut reader = Reader {
        source,
        bytes: source.as_bytes(),
        at: 0,

        nodes: Vec::new(),
        open: Vec::new(),
        roots: 0,

        needs_comma: false,
        row_end: None,
    };

    while let Some(byte) = reader.next_byte()? {
        reader.step(byte)?;
    }

    match reader.open.last() {
        Some(&block) => Err(Mistake {
            at: reader.nodes[block as usize].value.start as usize,
            what: "this block is never closed",
        }),
        None => Ok(reader.nodes),
    }
}

impl Mistake {
    pub fn place(self, source: &str) -> (usize, usize) {
        let before = &source[..source.floor_char_boundary(self.at)];
        let line_start = before.rfind('\n').map_or(0, |at| at + 1);

        let line = before.matches('\n').count() + 1;
        let column = before[line_start..].chars().count() + 1;

        (line, column)
    }
}

impl Reader<'_> {
    fn step(&mut self, byte: u8) -> Result<(), Mistake> {
        if matches!(byte, b'}' | b']') {
            return self.close(byte);
        }

        if self.needs_comma {
            if byte != b',' {
                return Err(self.mistake("a comma is missing before this"));
            }

            self.at += 1;
            self.needs_comma = false;

            return Ok(());
        }

        let is_in_object = self
            .open
            .last()
            .is_some_and(|&block| self.nodes[block as usize].kind == Kind::Object);
        let key = if is_in_object { self.key()? } else { 0..0 };

        self.value(key)
    }

    fn key(&mut self) -> Result<Range<usize>, Mistake> {
        if self.bytes[self.at] != b'"' {
            return Err(self.mistake("a key in double quotes is missing here"));
        }

        let start = self.at;
        self.string()?;

        let key = start..self.at;
        self.row_end = None;

        if self.next_byte()? != Some(b':') {
            return Err(self.mistake("a colon is missing after the key"));
        }

        self.at += 1;
        self.next_byte()?;

        Ok(key)
    }

    fn value(&mut self, key: Range<usize>) -> Result<(), Mistake> {
        let start = self.at;

        let kind = match self.bytes.get(start) {
            Some(b'{') => Kind::Object,
            Some(b'[') => Kind::Array,
            Some(b'"') => Kind::String,
            Some(b'-' | b'0'..=b'9') => Kind::Number,
            Some(byte) if byte.is_ascii_alphabetic() => Kind::Word,
            _ => return Err(self.mistake("a value is missing here")),
        };

        match kind {
            Kind::String => self.string()?,
            Kind::Number => self.number()?,
            Kind::Word => self.word()?,
            _ => self.at += 1,
        }

        self.add(kind, key, start..self.at);
        self.row_end = Some(self.at);

        if kind.is_block() {
            if self.open.len() == DEPTH_MAX {
                return Err(Mistake {
                    at: start,
                    what: "this is nested too deep",
                });
            }

            self.open.push(index_of(self.nodes.len() - 1));
        }

        self.needs_comma = !kind.is_block() && !self.open.is_empty();

        Ok(())
    }

    fn close(&mut self, byte: u8) -> Result<(), Mistake> {
        let Some(&block) = self.open.last() else {
            return Err(self.mistake("this closes nothing"));
        };

        let count = index_of(self.nodes.len());
        let node = &mut self.nodes[block as usize];

        let expected = if node.kind == Kind::Object {
            b'}'
        } else {
            b']'
        };

        if byte != expected {
            return Err(self.mistake("this closes another kind of block"));
        }

        self.at += 1;
        node.value.end = index_of(self.at);
        node.end = count;

        self.open.pop();
        self.needs_comma = !self.open.is_empty();
        self.row_end = Some(self.at);

        Ok(())
    }

    fn add(&mut self, kind: Kind, key: Range<usize>, value: Range<usize>) {
        let parent = self.open.last().copied();
        let count = match parent {
            Some(parent) => &mut self.nodes[parent as usize].count,
            None => &mut self.roots,
        };

        let nth = *count;
        *count += u32::from(!kind.is_comment());

        let depth = u16::try_from(self.open.len()).expect("the depth has a limit");
        let end = index_of(self.nodes.len() + 1);

        self.nodes.push(Node {
            kind,
            depth,

            key: index_of(key.start)..index_of(key.end),
            value: index_of(value.start)..index_of(value.end),

            parent,
            end,

            nth,
            count: 0,
        });
    }

    fn next_byte(&mut self) -> Result<Option<u8>, Mistake> {
        loop {
            match self.bytes.get(self.at) {
                Some(b' ' | b'\t' | b'\n' | b'\r') => self.at += 1,
                Some(b'/') => self.comment()?,
                byte => return Ok(byte.copied()),
            }
        }
    }

    fn comment(&mut self) -> Result<(), Mistake> {
        let start = self.at;
        let rest = &self.source[start..];

        let length = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(inner) = rest.strip_prefix("/*") {
            let end = inner.find("*/").ok_or(Mistake {
                at: start,
                what: "this comment is never closed",
            })?;

            end + "/**/".len()
        } else {
            return Err(self.mistake("a value is missing here"));
        };

        self.at += length;
        let comment = &self.source[start..self.at];

        let is_beside = self
            .row_end
            .is_some_and(|end| !self.source[end..self.at].contains('\n'));

        if is_beside {
            self.add(Kind::Remark, 0..0, trimmed(comment, start));
            self.row_end = Some(self.at);

            return Ok(());
        }

        self.row_end = None;
        let mut line_start = start;

        for line in comment.split('\n') {
            let bytes = trimmed(line, line_start);
            line_start += line.len() + 1;

            if !bytes.is_empty() {
                self.add(Kind::Comment, 0..0, bytes);
            }
        }

        Ok(())
    }

    fn string(&mut self) -> Result<(), Mistake> {
        let start = self.at;
        self.at += 1;

        while let Some(&byte) = self.bytes.get(self.at) {
            match byte {
                b'"' => {
                    self.at += 1;
                    return Ok(());
                }
                b'\\' => self.escape()?,
                b'\n' => break,
                0..=0x1f => return Err(self.mistake("this must be escaped in a string")),
                _ => self.at += 1,
            }
        }

        Err(Mistake {
            at: start,
            what: "this string has no closing quote",
        })
    }

    fn escape(&mut self) -> Result<(), Mistake> {
        let letters = &self.bytes[self.at + 1..];

        let length = match letters.first() {
            Some(b'u') => {
                let digits = letters.iter().skip(1).take(HEX_DIGITS);
                let count = digits.take_while(|digit| digit.is_ascii_hexdigit()).count();

                (count == HEX_DIGITS).then_some(1 + HEX_DIGITS)
            }
            Some(letter) if ESCAPES.contains(letter) => Some(1),
            _ => None,
        };

        let Some(length) = length else {
            return Err(self.mistake("this is no known escape"));
        };

        self.at += 1 + length;

        Ok(())
    }

    fn number(&mut self) -> Result<(), Mistake> {
        let start = self.at;
        self.at += usize::from(self.has(b"-"));

        let has_zero = self.has(b"0");
        let count = self.digits();
        let mut is_right = count > 0 && !(has_zero && count > 1);

        if self.has(b".") {
            self.at += 1;
            is_right &= self.digits() > 0;
        }

        if self.has(b"eE") {
            self.at += 1;
            self.at += usize::from(self.has(b"+-"));
            is_right &= self.digits() > 0;
        }

        if is_right && self.is_at_end_of_word() {
            Ok(())
        } else {
            Err(Mistake {
                at: start,
                what: "this is not a number",
            })
        }
    }

    fn has(&self, any_of: &[u8]) -> bool {
        self.bytes
            .get(self.at)
            .is_some_and(|byte| any_of.contains(byte))
    }

    fn digits(&mut self) -> usize {
        let rest = self.bytes[self.at..].iter();
        let count = rest.take_while(|byte| byte.is_ascii_digit()).count();
        self.at += count;

        count
    }

    fn word(&mut self) -> Result<(), Mistake> {
        let rest = &self.bytes[self.at..];
        let word = WORDS.iter().find(|word| rest.starts_with(word.as_bytes()));
        let start = self.at;

        self.at += word.map_or(0, |word| word.len());

        if word.is_some() && self.is_at_end_of_word() {
            Ok(())
        } else {
            Err(Mistake {
                at: start,
                what: "a string needs double quotes",
            })
        }
    }

    fn is_at_end_of_word(&self) -> bool {
        self.bytes
            .get(self.at)
            .is_none_or(|byte| b" \t\r\n,:]}[{/\"".contains(byte))
    }

    fn mistake(&self, what: &'static str) -> Mistake {
        let is_at_end = self.at >= self.bytes.len();

        Mistake {
            at: self.at,
            what: if is_at_end {
                "the file ends too early"
            } else {
                what
            },
        }
    }
}

fn trimmed(text: &str, start: usize) -> Range<usize> {
    let words = text.trim_start();
    let start = start + text.len() - words.len();

    start..start + words.trim_end().len()
}

fn index_of(at: usize) -> u32 {
    u32::try_from(at).expect("a file has a size limit")
}

#[cfg(test)]
mod tests {
    use serde_json::{Deserializer, Value};

    use super::*;

    fn shown(source: &str) -> Vec<(Kind, u16, &str, &str)> {
        let nodes = read(source).expect("valid JSON");
        let text = |range: &Range<u32>| &source[range.start as usize..range.end as usize];

        nodes
            .iter()
            .map(|node| (node.kind, node.depth, text(&node.key), text(&node.value)))
            .collect()
    }

    fn mistake(source: &str) -> (&'static str, (usize, usize)) {
        let mistake = read(source).expect_err("a mistake");

        (mistake.what, mistake.place(source))
    }

    #[test]
    fn values_keep_their_text_and_order() {
        let source = r#"{"b": 1.0E5, "a": [true, "x\"\u00e9"], "a": 12345678901234567890123}"#;

        assert_eq!(
            shown(source),
            [
                (Kind::Object, 0, "", source),
                (Kind::Number, 1, "\"b\"", "1.0E5"),
                (Kind::Array, 1, "\"a\"", r#"[true, "x\"\u00e9"]"#),
                (Kind::Word, 2, "", "true"),
                (Kind::String, 2, "", r#""x\"\u00e9""#),
                (Kind::Number, 1, "\"a\"", "12345678901234567890123"),
            ]
        );

        let nodes = read(source).expect("valid JSON");
        let ends: Vec<u32> = nodes.iter().map(|node| node.end).collect();
        assert_eq!(ends, [6, 2, 5, 4, 5, 6]);
        assert_eq!((nodes[0].count, nodes[2].count, nodes[5].nth), (3, 2, 2));
    }

    #[test]
    fn comments_stand_alone_or_beside_a_value() {
        let source =
            "/* a\n\n b */\n{ // c\n  \"d\": /* e */ 1, // f\n  // g\n  \"h\": [] /* i */,\n}";
        let kinds: Vec<(Kind, &str)> = shown(source)
            .iter()
            .map(|&(kind, _, _, value)| (kind, value))
            .filter(|(kind, _)| !kind.is_block())
            .collect();

        assert_eq!(
            kinds,
            [
                (Kind::Comment, "/* a"),
                (Kind::Comment, "b */"),
                (Kind::Remark, "// c"),
                (Kind::Comment, "/* e */"),
                (Kind::Number, "1"),
                (Kind::Remark, "// f"),
                (Kind::Comment, "// g"),
                (Kind::Remark, "/* i */"),
            ]
        );
    }

    #[test]
    fn several_values_and_last_commas_are_fine() {
        assert_eq!(shown("{\"a\": 1}\r\n{\"a\": 2}\n\n[3,]\n").len(), 6);
        assert!(shown(" \n").is_empty());
    }

    #[test]
    fn a_mistake_says_what_and_where() {
        assert_eq!(
            mistake("{\n  \"é\": 1\n  \"b\": 2\n}"),
            ("a comma is missing before this", (3, 3))
        );
        assert_eq!(mistake("[1, 2"), ("this block is never closed", (1, 1)));
        assert_eq!(mistake("{\"é\": }"), ("a value is missing here", (1, 7)));
        assert_eq!(mistake("{\"a\":"), ("the file ends too early", (1, 6)));
        assert_eq!(
            mistake("[1}"),
            ("this closes another kind of block", (1, 3))
        );
        assert_eq!(mistake("1]"), ("this closes nothing", (1, 2)));
        assert_eq!(
            mistake("[\"a\n\"]"),
            ("this string has no closing quote", (1, 2))
        );
        assert_eq!(mistake("[\"\\x\"]"), ("this is no known escape", (1, 3)));
        assert_eq!(mistake("[,]"), ("a value is missing here", (1, 2)));
        assert_eq!(
            mistake("{a: 1}"),
            ("a key in double quotes is missing here", (1, 2))
        );
        assert_eq!(mistake("[yes]"), ("a string needs double quotes", (1, 2)));
        assert_eq!(mistake("[01]"), ("this is not a number", (1, 2)));
        assert_eq!(mistake("/* a"), ("this comment is never closed", (1, 1)));

        let deep = "[".repeat(DEPTH_MAX + 1);
        assert_eq!(mistake(&deep), ("this is nested too deep", (1, 1025)));
        assert!(read(&format!("{}{}", &deep[1..], "]".repeat(DEPTH_MAX))).is_ok());
    }

    #[test]
    fn it_accepts_what_serde_json_accepts() {
        let parts = [
            "{", "}", "[", "]", ",", ":", "\"a\"", "\"b\\n\"", "1", "-0.5e3", "01", "true", "nul",
            " ", "\n", "\"", "\\", "é",
        ];

        let mut state = 7_u32;
        let mut random = |count: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as usize % count
        };
        let mut valid = 0;

        for _ in 0..200_000 {
            let count = 1 + random(9);
            let source: String = (0..count).map(|_| parts[random(parts.len())]).collect();

            let without_blanks = source.replace([' ', '\n'], "");
            let has_last_comma = [",]", ",}"].iter().any(|end| without_blanks.contains(end));

            if has_last_comma {
                continue;
            }

            let mut values = Deserializer::from_str(&source).into_iter::<Value>();
            let error = values.find_map(Result::err).map(|err| err.to_string());

            if error
                .as_ref()
                .is_some_and(|err| err.contains("out of range"))
            {
                continue;
            }

            let expected = error.is_none();
            assert_eq!(read(&source).is_ok(), expected, "{source:?}");
            valid += usize::from(expected);
        }

        assert!(valid > 1000);
    }
}
