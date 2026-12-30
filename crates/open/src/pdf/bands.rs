use std::{
    io::{self, Write},
    ops::Range,
};

use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use tempfile::TempPath;
use text::base64;
use zlib_rs::{DeflateConfig, ReturnCode, compress_bound, compress_slice};

use super::size::ROUNDED_PIXELS_MAX;
use crate::img::kitty::Upload;

pub const BANDS_MAX: u32 = 32;
const BAND_PIXELS: u32 = 512 * 1024;

pub const RGB_BYTES: usize = 3;
const SIDE_BYTES: usize = size_of::<u32>();
const HEAD_BYTES: usize = 2 * SIDE_BYTES;
pub const PICTURE_SIZE_MAX: u64 = HEAD_BYTES as u64 + ROUNDED_PIXELS_MAX as u64 * RGB_BYTES as u64;

const FASTEST: i32 = 1;
const FILE_START: &str = "tty-graphics-protocol-";

#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub colors: Vec<u8>,
}

pub struct Band {
    size: (u32, u32),
    data: Data,
    file: Option<TempPath>,
}

enum Data {
    Packed(Vec<u8>),
    Png(String),
}

pub fn picture_in(mut bytes: Vec<u8>) -> Option<Picture> {
    let ([width, height], colors) =
        bytes
            .split_first_chunk::<HEAD_BYTES>()
            .map(|(size, rest)| {
                let (sides, _) = size.as_chunks::<SIDE_BYTES>();

                ([sides[0], sides[1]].map(u32::from_le_bytes), rest)
            })?;

    let count = u64::from(width) * u64::from(height);
    let size = count.checked_mul(RGB_BYTES as u64)?;

    if size == 0 || colors.len() as u64 != size {
        return None;
    }

    bytes.drain(..HEAD_BYTES);

    Some(Picture {
        width,
        height,
        colors: bytes,
    })
}

pub fn band_height(width: u32, height: u32) -> u32 {
    assert!(width > 0);

    (BAND_PIXELS / width).max(height.div_ceil(BANDS_MAX)).max(1)
}

pub fn bands_in(width: u32, height: u32, rows: Range<u32>) -> Range<u32> {
    let each = band_height(width, height);

    rows.start / each..rows.end.div_ceil(each)
}

impl Picture {
    pub fn bands(&self, is_remote: bool) -> io::Result<Vec<Band>> {
        let row_size = self.width as usize * RGB_BYTES;
        assert_eq!(self.colors.len(), row_size * self.height as usize);

        let band_size = row_size * band_height(self.width, self.height) as usize;

        self.colors
            .chunks(band_size)
            .map(|colors| {
                let size = (self.width, (colors.len() / row_size) as u32);

                Band::new(colors, size, is_remote)
            })
            .collect()
    }
}

impl Band {
    fn new(colors: &[u8], size: (u32, u32), is_remote: bool) -> io::Result<Band> {
        let data = if is_remote {
            Data::Png(base64(&png_of(colors, size)?))
        } else {
            Data::Packed(packed(colors)?)
        };

        Ok(Band {
            size,
            data,
            file: None,
        })
    }

    pub fn command(&mut self, id: u32) -> io::Result<Vec<u8>> {
        let (width, height) = self.size;
        let mut out = Vec::new();

        match &self.data {
            Data::Packed(data) => {
                let file = self.file.insert(file_of(data)?);
                let name = base64(file.as_os_str().as_encoded_bytes());

                write!(
                    out,
                    "\x1b_Ga=t,f=24,o=z,s={width},v={height},t=t,i={id},q=2;{name}\x1b\\"
                )?;
            }
            Data::Png(data) => {
                Upload::new(id, data.clone()).write_some(usize::MAX, &mut out)?;
            }
        }

        Ok(out)
    }
}

fn file_of(data: &[u8]) -> io::Result<TempPath> {
    let written = tempfile::Builder::new()
        .prefix(FILE_START)
        .tempfile()
        .and_then(|mut file| file.write_all(data).map(|()| file));

    match written {
        Ok(file) => Ok(file.into_temp_path()),
        Err(err) => Err(io::Error::other(format!(
            "can't write a temporary file: {err}"
        ))),
    }
}

fn packed(colors: &[u8]) -> io::Result<Vec<u8>> {
    let mut packed = vec![0; compress_bound(colors.len())];
    let config = DeflateConfig::new(FASTEST);

    match compress_slice(&mut packed, colors, config) {
        (written, ReturnCode::Ok) => Ok(written.to_vec()),
        (_, code) => Err(io::Error::other(format!("can't pack the page: {code:?}"))),
    }
}

fn png_of(colors: &[u8], (width, height): (u32, u32)) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();

    PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive)
        .write_image(colors, width, height, ExtendedColorType::Rgb8)
        .map_err(io::Error::other)?;

    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use zlib_rs::{InflateConfig, decompress_slice};

    use super::*;

    fn picture(width: u32, height: u32) -> Picture {
        let bytes = width * height * RGB_BYTES as u32;

        Picture {
            width,
            height,
            colors: (0..bytes).map(|at| (at % 251) as u8).collect(),
        }
    }

    fn unpacked(packed: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
        let mut colors = vec![0; (width * height) as usize * RGB_BYTES];
        let (_, code) = decompress_slice(&mut colors, packed, InflateConfig::default());
        assert_eq!(code, ReturnCode::Ok);

        colors
    }

    #[test]
    fn bands_hold_every_row_once() {
        for (width, height) in [(1700, 2200), (1, 1), (3, 9000), (4000, 3), (100, 524)] {
            let picture = picture(width, height);
            let bands = picture.bands(false).expect("bands");
            let rows: u32 = bands.iter().map(|band| band.size.1).sum();

            assert_eq!(rows, height);
            assert_eq!(bands_in(width, height, 0..height), 0..bands.len() as u32);
            assert!(bands.len() as u32 <= BANDS_MAX);

            let written = bands.iter().flat_map(|band| match &band.data {
                Data::Packed(data) => unpacked(data, band.size),
                Data::Png(_) => panic!("a png"),
            });
            assert!(written.eq(picture.colors.iter().copied()));
        }
    }

    #[test]
    fn a_large_page_has_no_more_bands_than_ids() {
        for (width, height) in [(4096, 4096), (10_000, 1677), (1677, 10_000), (1, 10_000)] {
            let bands = bands_in(width, height, 0..height);

            assert!(bands.end <= BANDS_MAX, "{bands:?}");
        }
    }

    #[test]
    fn a_band_is_a_file_only_from_its_command_until_it_is_dropped() {
        let picture = picture(40, 30);
        let mut near = picture.bands(false).expect("bands");
        assert!(near[0].file.is_none());

        let command = near[0].command(7).expect("a command");
        assert!(command.starts_with(b"\x1b_Ga=t,f=24,o=z,s=40,v=30,t=t,i=7,q=2;"));

        let file = near[0].file.as_ref().expect("a file").to_path_buf();
        let written = fs::read(&file).expect("a file");
        assert_eq!(unpacked(&written, near[0].size), picture.colors);

        drop(near);
        assert!(!file.exists());
    }

    #[test]
    fn a_remote_band_is_a_png() {
        let mut far = picture(40, 30).bands(true).expect("bands");

        let command = far[0].command(7).expect("a command");
        assert!(command.starts_with(b"\x1b_Ga=t,f=100,t=d,i=7,q=2,m="));
        assert!(far[0].file.is_none());
    }

    #[test]
    fn a_picture_has_as_many_colors_as_pixels() {
        let answer = |width: u32, height: u32, count: usize| {
            let mut answer = [width, height].map(u32::to_le_bytes).concat();
            answer.resize(HEAD_BYTES + count, 0);

            picture_in(answer)
        };

        assert!(answer(2, 3, 18).is_some());
        assert!(answer(2, 3, 17).is_none());
        assert!(answer(0, 3, 0).is_none());
        assert!(answer(u32::MAX, u32::MAX, 3).is_none());
        assert!(picture_in(vec![0; 7]).is_none());
    }
}
