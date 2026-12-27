use std::io;

use zlib_rs::{DeflateConfig, ReturnCode, compress_slice};

pub use zlib_rs::compress_bound as size_max;

pub const UNCOMPRESSED: i32 = 0;
pub const FASTEST: i32 = 1;

pub fn pack(pixels: &[u8], target: &mut [u8], level: i32) -> io::Result<usize> {
    assert!(!pixels.is_empty());
    assert!(target.len() >= size_max(pixels.len()));

    match compress_slice(target, pixels, DeflateConfig::new(level)) {
        (packed, ReturnCode::Ok) => Ok(packed.len()),
        (_, code) => Err(io::Error::other(format!(
            "could not pack the picture, zlib error {code:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use zlib_rs::{InflateConfig, decompress_slice};

    use super::*;

    #[test]
    fn a_packed_picture_can_be_read_back() {
        let pixels: Vec<u8> = (0..300_000).map(|index| (index * 7 % 251) as u8).collect();

        for level in [UNCOMPRESSED, FASTEST] {
            let mut packed = vec![0; size_max(pixels.len())];
            let size = pack(&pixels, &mut packed, level).unwrap();

            let mut back = vec![0; pixels.len()];
            let (back, code) =
                decompress_slice(&mut back, &packed[..size], InflateConfig::default());

            assert_eq!(code, ReturnCode::Ok);
            assert!(back == pixels);
        }
    }
}
