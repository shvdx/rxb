use std::ops::Range;

const NUMBER: u8 = 0;
const FIXED_64: u8 = 1;
const BYTES: u8 = 2;
const FIXED_32: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Number(u64),
    Bytes(Range<usize>),
}

#[derive(Default)]
pub struct Message(Vec<u8>);

pub struct Fields<'a> {
    bytes: &'a [u8],
    at: usize,
    end: usize,
}

impl Message {
    pub fn number(mut self, field: u8, value: u64) -> Message {
        self.0.push(field << 3 | NUMBER);
        put_varint(&mut self.0, value);
        self
    }

    pub fn bytes(mut self, field: u8, value: &[u8]) -> Message {
        self.0.push(field << 3 | BYTES);
        put_varint(&mut self.0, value.len() as u64);
        self.0.extend_from_slice(value);
        self
    }

    pub fn message(self, field: u8, value: Message) -> Message {
        self.bytes(field, &value.0)
    }

    pub fn done(self) -> Vec<u8> {
        self.0
    }
}

pub fn fields(bytes: &[u8], within: Range<usize>) -> Fields<'_> {
    assert!(within.end <= bytes.len());

    Fields {
        bytes,
        at: within.start,
        end: within.end,
    }
}

impl Fields<'_> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0;

        for shift in (0..64).step_by(7) {
            let byte = *self.bytes[..self.end].get(self.at)?;
            self.at += 1;
            value |= u64::from(byte & 0x7f) << shift;

            if byte & 0x80 == 0 {
                return Some(value);
            }
        }

        None
    }

    fn skip(&mut self, count: u64) -> Option<Range<usize>> {
        let start = self.at;
        let end = start.checked_add(usize::try_from(count).ok()?)?;

        if end > self.end {
            return None;
        }

        self.at = end;

        Some(start..end)
    }
}

impl Iterator for Fields<'_> {
    type Item = (u64, Value);

    fn next(&mut self) -> Option<(u64, Value)> {
        let tag = self.varint()?;

        let value = match tag as u8 & 7 {
            NUMBER => Value::Number(self.varint()?),
            FIXED_64 => Value::Bytes(self.skip(8)?),
            FIXED_32 => Value::Bytes(self.skip(4)?),
            BYTES => {
                let count = self.varint()?;
                Value::Bytes(self.skip(count)?)
            }
            _ => return None,
        };

        Some((tag >> 3, value))
    }
}

fn put_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push(value as u8 | 0x80);
        value >>= 7;
    }

    bytes.push(value as u8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_can_be_read() {
        let inner = Message::default().number(3, 300);
        let bytes = Message::default()
            .number(1, 0)
            .message(2, inner)
            .number(7, u64::MAX)
            .done();

        assert_eq!(bytes[..7], [0x08, 0, 0x12, 3, 0x18, 0xac, 0x02]);

        let read: Vec<_> = fields(&bytes, 0..bytes.len()).collect();
        assert_eq!(
            read,
            [
                (1, Value::Number(0)),
                (2, Value::Bytes(4..7)),
                (7, Value::Number(u64::MAX)),
            ]
        );

        let inner: Vec<_> = fields(&bytes, 4..7).collect();
        assert_eq!(inner, [(3, Value::Number(300))]);
    }

    #[test]
    fn a_cut_message_ends_early() {
        for bytes in [
            b"\x08".as_slice(),
            b"\x12\x05ab",
            b"\x09\x01",
            b"\x0b",
            &[0x80; 12],
            b"\x12\xff\xff\xff\xff\xff\xff\xff\xff\xff\x01",
        ] {
            assert_eq!(fields(bytes, 0..bytes.len()).next(), None);
        }
    }
}
