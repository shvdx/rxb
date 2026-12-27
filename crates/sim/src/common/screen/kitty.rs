use std::{
    io,
    time::{Duration, Instant},
};

use crate::common::screen::system::SharedMemory;

const READ_WAIT_MAX: Duration = Duration::from_secs(5);

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub const CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

pub struct SentImage {
    id: u32,
    memory: SharedMemory,
    sent_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Rgb = 24,
    Rgba = 32,
}

impl SentImage {
    pub fn new(id: u32, count: u32, pixels: &[u8]) -> io::Result<SentImage> {
        assert!(!pixels.is_empty());

        Ok(SentImage {
            id,
            memory: SharedMemory::store(count, pixels)?,
            sent_at: Instant::now(),
        })
    }

    pub fn check_command(&self) -> String {
        self.with_pixels(&format!("a=q,i={},f=32,o=z,s=1,v=1", self.id))
    }

    pub fn command(
        &self,
        (column, row): (usize, usize),
        format: Format,
        (width, height): (usize, usize),
        place: &str,
    ) -> String {
        let (id, bits) = (self.id, format as u32);
        let cursor = format!("\x1b[{};{}H", row + 1, column + 1);
        let image = format!("a=T,f={bits},o=z,s={width},v={height},i={id},p=1,{place}");

        cursor + &self.with_pixels(&image)
    }

    fn with_pixels(&self, image: &str) -> String {
        let (size, name) = (self.memory.size, base64(self.memory.name()));

        format!("\x1b_G{image},t=s,S={size},q=2;{name}\x1b\\")
    }

    pub fn is_read(&self) -> bool {
        self.memory.is_read()
    }

    pub fn is_older_than(&self, age: Duration) -> bool {
        self.sent_at.elapsed() >= age
    }

    pub fn is_late(&self) -> bool {
        self.is_older_than(READ_WAIT_MAX)
    }

    pub fn remove(&self) {
        self.memory.remove();
    }
}

fn base64(bytes: &[u8]) -> String {
    let group = |chunk: &[u8]| {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);

        (0..4)
            .map(move |index| {
                let letter = LETTERS[(bits >> (18 - 6 * index) & 63) as usize];

                if index <= chunk.len() {
                    char::from(letter)
                } else {
                    '='
                }
            })
            .collect::<String>()
    };

    bytes.chunks(3).map(group).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded() {
        assert_eq!(base64(b"/rxb-1-23"), "L3J4Yi0xLTIz");
        assert_eq!(base64(b"/rxb-1-2"), "L3J4Yi0xLTI=");
        assert_eq!(base64(b"/rxb-1-"), "L3J4Yi0xLQ==");
    }
}
