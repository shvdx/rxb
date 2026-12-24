use std::{ffi::c_void, io, ptr};

use crate::common::turn::Turn;

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    pub fn vImageScale_ARGB8888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        scratch: *mut c_void,
        flags: u32,
    ) -> isize;
    fn vImageRotate90_ARGB8888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        quarters: u8,
        background: *const u8,
        flags: u32,
    ) -> isize;
    fn vImageConvert_RGB888toBGRA8888(
        source: *const ImageBuffer,
        alpha: *const ImageBuffer,
        alpha_value: u8,
        target: *const ImageBuffer,
        premultiply: bool,
        flags: u32,
    ) -> isize;
    fn vImageConvert_BGRA8888toRGB888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        flags: u32,
    ) -> isize;
}

#[repr(C)]
pub struct ImageBuffer {
    pub data: *mut c_void,
    pub height: usize,
    pub width: usize,
    pub row_bytes: usize,
}

pub fn rotate(
    pixels: &[u8],
    turned: &mut [u8],
    (width, height): (usize, usize),
    turn: Turn,
) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);
    assert!(turned.len() == pixels.len());

    let (phone_width, phone_height) = turn.size((width, height));
    let source = ImageBuffer {
        data: pixels.as_ptr().cast_mut().cast(),
        height: phone_height,
        width: phone_width,
        row_bytes: phone_width * 4,
    };
    let target = ImageBuffer {
        data: turned.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 4,
    };

    let quarters = match turn {
        Turn::Upright => 0,
        Turn::Left => 1,
        Turn::Down => 2,
        Turn::Right => 3,
    };
    let black = [0, 0, 0, u8::MAX];

    match unsafe { vImageRotate90_ARGB8888(&source, &target, quarters, black.as_ptr(), 0) } {
        0 => Ok(()),
        status => Err(io::Error::other(format!(
            "could not turn the screen, vImage error {status}"
        ))),
    }
}

pub fn to_rgb(pixels: &[u8], colors: &mut [u8], (width, height): (usize, usize)) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);
    assert!(colors.len() == width * height * 3);

    let source = ImageBuffer {
        data: pixels.as_ptr().cast_mut().cast(),
        height,
        width,
        row_bytes: width * 4,
    };
    let target = ImageBuffer {
        data: colors.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 3,
    };

    match unsafe { vImageConvert_BGRA8888toRGB888(&source, &target, 0) } {
        0 => Ok(()),
        status => Err(io::Error::other(format!("vImage error {status}"))),
    }
}

#[derive(Default)]
pub struct Scaler {
    pixels: Vec<u8>,
    colors: Vec<u8>,
}

impl Scaler {
    pub fn scale(
        &mut self,
        source: &[u8],
        source_size: (usize, usize),
        size: (usize, usize),
    ) -> io::Result<()> {
        assert!(size.0 > 0);
        assert!(size.1 > 0);

        self.colors.resize(size.0 * size.1 * 3, 0);

        if to_whole(source, source_size, &mut self.colors, size) {
            return Ok(());
        }

        scale_rgb(
            (source, source_size),
            &mut self.pixels,
            (&mut self.colors, size),
        )
    }

    pub fn colors(&self) -> &[u8] {
        &self.colors
    }
}

fn to_whole(
    source: &[u8],
    (source_width, source_height): (usize, usize),
    target: &mut [u8],
    (width, height): (usize, usize),
) -> bool {
    assert!(source.len() == source_width * source_height * 3);
    assert!(target.len() == width * height * 3);

    if source_width.abs_diff(width) > 1 || source_height.abs_diff(height) > 1 {
        return false;
    }

    let shared = width.min(source_width) * 3;
    let last_row = source_height - 1;

    for (index, row) in target.chunks_exact_mut(width * 3).enumerate() {
        let start = index.min(last_row) * source_width * 3;
        row[..shared].copy_from_slice(&source[start..start + shared]);

        if width > source_width {
            row.copy_within(shared - 3..shared, shared);
        }
    }

    true
}

fn scale_rgb(
    (colors, (source_width, source_height)): (&[u8], (usize, usize)),
    pixels: &mut Vec<u8>,
    (target, (width, height)): (&mut [u8], (usize, usize)),
) -> io::Result<()> {
    assert!(colors.len() == source_width * source_height * 3);

    let source_size = source_width * source_height * 4;
    pixels.resize(source_size + width * height * 4, 0);
    let (whole, scaled) = pixels.split_at_mut(source_size);

    let source = ImageBuffer {
        data: colors.as_ptr().cast_mut().cast(),
        height: source_height,
        width: source_width,
        row_bytes: source_width * 3,
    };
    let whole = ImageBuffer {
        data: whole.as_mut_ptr().cast(),
        height: source_height,
        width: source_width,
        row_bytes: source_width * 4,
    };
    let small = ImageBuffer {
        data: scaled.as_mut_ptr().cast(),
        height,
        width,
        row_bytes: width * 4,
    };

    let status = unsafe {
        match vImageConvert_RGB888toBGRA8888(&source, ptr::null(), u8::MAX, &whole, false, 0) {
            0 => vImageScale_ARGB8888(&whole, &small, ptr::null_mut(), 0),
            status => status,
        }
    };

    if status != 0 {
        return Err(io::Error::other(format!(
            "could not scale the screen, vImage error {status}"
        )));
    }

    to_rgb(scaled, target, (width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_turns_like_the_phone() {
        let pixels = [1, 2, 3, 4, 5, 6].map(|value| [value; 4]);
        let turned = |size, turn| {
            let mut turned = [0; 24];
            rotate(pixels.as_flattened(), &mut turned, size, turn).unwrap();

            turned
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[0])
                .collect::<Vec<_>>()
        };

        assert_eq!(turned((3, 2), Turn::Left), [2, 4, 6, 1, 3, 5]);
        assert_eq!(turned((3, 2), Turn::Right), [5, 3, 1, 6, 4, 2]);
        assert_eq!(turned((2, 3), Turn::Down), [6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn a_picture_one_pixel_off_is_not_scaled() {
        let source = [1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4];
        let mut wider = [0; 27];

        assert!(to_whole(&source, (2, 2), &mut wider, (3, 3)));
        assert_eq!(wider[..9], [1, 1, 1, 2, 2, 2, 2, 2, 2]);
        assert_eq!(wider[9..18], wider[18..]);

        let mut smaller = [0; 3];
        assert!(to_whole(&source, (2, 2), &mut smaller, (1, 1)));
        assert_eq!(smaller, [1; 3]);

        assert!(!to_whole(&source, (2, 2), &mut [0; 24], (4, 2)));
    }

    #[test]
    fn a_scaled_picture_keeps_its_colors() {
        let colors = [10, 20, 30].repeat(40 * 20);
        let mut target = [0; 20 * 10 * 3];

        scale_rgb(
            (&colors, (40, 20)),
            &mut Vec::new(),
            (&mut target, (20, 10)),
        )
        .unwrap();
        assert_eq!(target.to_vec(), [10, 20, 30].repeat(20 * 10));
    }

    #[test]
    fn colors_are_reordered_and_lose_their_alpha() {
        let mut colors = [0; 12];
        to_rgb(
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            &mut colors,
            (2, 2),
        )
        .unwrap();

        assert_eq!(colors, [3, 2, 1, 7, 6, 5, 11, 10, 9, 15, 14, 13]);
    }
}
