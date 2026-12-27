use std::{ffi::c_void, io, ptr};

type Size = (usize, usize);

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    pub fn vImageScale_ARGB8888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        scratch: *mut c_void,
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

impl ImageBuffer {
    pub fn new(
        bytes: *const u8,
        (width, height): (usize, usize),
        pixel_bytes: usize,
    ) -> ImageBuffer {
        ImageBuffer {
            data: bytes.cast_mut().cast(),
            height,
            width,
            row_bytes: width * pixel_bytes,
        }
    }
}

pub fn scale_rgb(
    (colors, (source_width, source_height)): (&[u8], (usize, usize)),
    pixels: &mut Vec<u8>,
    (target, (width, height)): (&mut [u8], (usize, usize)),
) -> io::Result<()> {
    assert!(colors.len() == source_width * source_height * 3);

    let source_size = source_width * source_height * 4;
    pixels.resize(source_size + width * height * 4, 0);
    let (whole, scaled) = pixels.split_at_mut(source_size);

    let source = ImageBuffer::new(colors.as_ptr(), (source_width, source_height), 3);
    let whole = ImageBuffer::new(whole.as_mut_ptr(), (source_width, source_height), 4);
    let small = ImageBuffer::new(scaled.as_mut_ptr(), (width, height), 4);

    let status =
        unsafe { vImageConvert_RGB888toBGRA8888(&source, ptr::null(), u8::MAX, &whole, false, 0) };
    check(status, "convert")?;

    let status = unsafe { vImageScale_ARGB8888(&whole, &small, ptr::null_mut(), 0) };
    check(status, "scale")?;

    to_rgb(scaled, target, (width, height))
}

pub fn scale_rgba(
    (colors, source_size): (&[u8], Size),
    (target, size): (&mut [u8], Size),
) -> io::Result<()> {
    assert!(colors.len() == source_size.0 * source_size.1 * 4);
    assert!(target.len() == size.0 * size.1 * 4);

    let source = ImageBuffer::new(colors.as_ptr(), source_size, 4);
    let target = ImageBuffer::new(target.as_mut_ptr(), size, 4);
    let status = unsafe { vImageScale_ARGB8888(&source, &target, ptr::null_mut(), 0) };

    check(status, "scale")
}

pub fn to_rgb(pixels: &[u8], colors: &mut [u8], (width, height): (usize, usize)) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);
    assert!(colors.len() == width * height * 3);

    let source = ImageBuffer::new(pixels.as_ptr(), (width, height), 4);
    let target = ImageBuffer::new(colors.as_mut_ptr(), (width, height), 3);
    let status = unsafe { vImageConvert_BGRA8888toRGB888(&source, &target, 0) };

    check(status, "convert")
}

pub fn check(status: isize, action: &str) -> io::Result<()> {
    match status {
        0 => Ok(()),
        status => Err(io::Error::other(format!(
            "could not {action} the picture, vImage error {status}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
