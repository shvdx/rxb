use std::io;

use crate::common::{
    screen::scale_mac::{ImageBuffer, check},
    turn::Turn,
};

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImageRotate90_ARGB8888(
        source: *const ImageBuffer,
        target: *const ImageBuffer,
        quarters: u8,
        background: *const u8,
        flags: u32,
    ) -> isize;
}

pub fn rotate(
    pixels: &[u8],
    turned: &mut [u8],
    (width, height): (usize, usize),
    turn: Turn,
) -> io::Result<()> {
    assert!(pixels.len() == width * height * 4);
    assert!(turned.len() == pixels.len());

    let source = ImageBuffer::new(pixels.as_ptr(), turn.size((width, height)), 4);
    let target = ImageBuffer::new(turned.as_mut_ptr(), (width, height), 4);

    let quarters = match turn {
        Turn::Upright => 0,
        Turn::Left => 1,
        Turn::Down => 2,
        Turn::Right => 3,
    };
    let black = [0, 0, 0, u8::MAX];

    let status = unsafe { vImageRotate90_ARGB8888(&source, &target, quarters, black.as_ptr(), 0) };

    check(status, "turn")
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
}
