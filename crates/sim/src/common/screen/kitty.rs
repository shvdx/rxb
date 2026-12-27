use std::{
    io,
    time::{Duration, Instant},
};

use crate::common::{
    screen::{
        system::SharedMemory,
        zlib::{FASTEST, pack, size_max},
    },
    shape::Size,
};

const READ_WAIT_MAX: Duration = Duration::from_secs(5);
const CHUNK_SIZE: usize = 4096;

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub const CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Memory,
    Terminal,
}

enum Pixels {
    Memory(SharedMemory),
    Terminal(String),
}

pub struct SentImage {
    id: u32,
    pixels: Pixels,
    sent_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Rgb = 24,
    Rgba = 32,
}

impl SentImage {
    pub fn new(way: Way, id: u32, count: u32, pixels: &[u8]) -> io::Result<SentImage> {
        assert!(!pixels.is_empty());

        let pixels = match way {
            Way::Memory => Pixels::Memory(SharedMemory::store(count, pixels)?),
            Way::Terminal => Pixels::Terminal(base64(&packed(pixels)?)),
        };

        Ok(SentImage {
            id,
            pixels,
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
        (width, height): Size,
        place: &str,
    ) -> String {
        let (id, bits) = (self.id, format as u32);
        let cursor = format!("\x1b[{};{}H", row + 1, column + 1);
        let image = format!("a=T,f={bits},o=z,s={width},v={height},i={id},p=1,{place}");

        cursor + &self.with_pixels(&image)
    }

    fn with_pixels(&self, image: &str) -> String {
        let data = match &self.pixels {
            Pixels::Memory(memory) => {
                let (size, name) = (memory.size, base64(memory.name()));

                return format!("\x1b_G{image},t=s,S={size},q=2;{name}\x1b\\");
            }
            Pixels::Terminal(data) => data,
        };

        let count = data.len().div_ceil(CHUNK_SIZE);
        let chunks = data.as_bytes().chunks(CHUNK_SIZE).enumerate();

        chunks
            .map(|(index, chunk)| {
                let chunk = String::from_utf8_lossy(chunk);
                let more = u8::from(index + 1 < count);

                match index {
                    0 => format!("\x1b_G{image},t=d,m={more};{chunk}\x1b\\"),
                    _ => format!("\x1b_Gm={more};{chunk}\x1b\\"),
                }
            })
            .collect()
    }

    pub fn is_read(&self, answered: &[u32]) -> bool {
        match &self.pixels {
            Pixels::Memory(memory) => memory.is_read(),
            Pixels::Terminal(_) => answered.contains(&self.id),
        }
    }

    pub fn is_older_than(&self, age: Duration) -> bool {
        self.sent_at.elapsed() >= age
    }

    pub fn is_late(&self) -> bool {
        self.is_older_than(READ_WAIT_MAX)
    }

    pub fn remove(&self) {
        if let Pixels::Memory(memory) = &self.pixels {
            memory.remove();
        }
    }
}

fn packed(pixels: &[u8]) -> io::Result<Vec<u8>> {
    let mut packed = vec![0; size_max(pixels.len())];
    let size = pack(pixels, &mut packed, FASTEST)?;
    packed.truncate(size);

    Ok(packed)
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
    fn a_picture_goes_through_the_terminal_in_chunks() {
        let mut noise = 1_u32;
        let pixels: Vec<u8> = (0..60_000)
            .map(|_| {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (noise >> 24) as u8
            })
            .collect();
        let image = SentImage::new(Way::Terminal, 2, 1, &pixels).expect("a sent picture");
        let command = image.command((4, 1), Format::Rgb, (200, 100), "z=1,C=1");

        let chunks: Vec<&str> = command.split("\x1b_G").collect();
        let datas = chunks[1..].iter().map(|chunk| {
            let (_, data) = chunk.split_once(';').expect("data");

            data.trim_end_matches("\x1b\\")
        });

        assert!(chunks.len() > 3);
        assert_eq!(chunks[0], "\x1b[2;5H");
        assert!(chunks[1].starts_with("a=T,f=24,o=z,s=200,v=100,i=2,p=1,z=1,C=1,t=d,m=1;"));
        assert!(chunks[2].starts_with("m=1;"));
        assert!(chunks.last().is_some_and(|last| last.starts_with("m=0;")));

        let data: String = datas.collect();
        assert_eq!(data, base64(&packed(&pixels).unwrap()));

        assert!(!image.is_read(&[3]));
        assert!(image.is_read(&[3, 2]));
    }

    #[test]
    fn names_are_encoded() {
        assert_eq!(base64(b"/rxb-1-23"), "L3J4Yi0xLTIz");
        assert_eq!(base64(b"/rxb-1-2"), "L3J4Yi0xLTI=");
        assert_eq!(base64(b"/rxb-1-"), "L3J4Yi0xLQ==");
    }
}
