use std::io;

use crate::common::{screen::scale_system, shape::Size};

#[derive(Default)]
pub struct Scaler {
    scratch: Vec<u8>,
    colors: Vec<u8>,
}

impl Scaler {
    pub fn scale(&mut self, source: &[u8], source_size: Size, size: Size) -> io::Result<()> {
        assert!(source.len() == source_size.0 * source_size.1 * 3);
        assert!(size.0 > 0);
        assert!(size.1 > 0);

        self.colors.resize(size.0 * size.1 * 3, 0);
        let (source, target) = ((source, source_size), (self.colors.as_mut_slice(), size));

        if is_close(source_size, size) {
            copy_with_edge(source, target);
            Ok(())
        } else {
            scale_system::scale_rgb(source, &mut self.scratch, target)
        }
    }

    pub fn colors(&self) -> &[u8] {
        &self.colors
    }
}

fn is_close(source_size: Size, size: Size) -> bool {
    source_size.0.abs_diff(size.0) <= 1 && source_size.1.abs_diff(size.1) <= 1
}

fn copy_with_edge(
    (source, (source_width, source_height)): (&[u8], Size),
    (target, (width, height)): (&mut [u8], Size),
) {
    assert!(source.len() == source_width * source_height * 3);
    assert!(target.len() == width * height * 3);

    let shared = width.min(source_width) * 3;
    let last_row = source_height - 1;

    for (index, row) in target.chunks_exact_mut(width * 3).enumerate() {
        let start = index.min(last_row) * source_width * 3;
        row[..shared].copy_from_slice(&source[start..start + shared]);

        if width > source_width {
            row.copy_within(shared - 3..shared, shared);
        }
    }
}

pub fn scale_rgba(source: &[u8], source_size: Size, size: Size) -> Vec<u8> {
    let mut colors = vec![0; size.0 * size.1 * 4];

    scale_system::scale_rgba((source, source_size), (&mut colors, size))
        .expect("a picture that fits into memory");

    for pixel in colors.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        *pixel = pixel.map(|value| value.min(alpha));
    }

    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_one_pixel_off_is_not_scaled() {
        let source = [1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4];
        let mut wider = [0; 27];

        copy_with_edge((&source, (2, 2)), (&mut wider, (3, 3)));
        assert_eq!(wider[..9], [1, 1, 1, 2, 2, 2, 2, 2, 2]);
        assert_eq!(wider[9..18], wider[18..]);

        let mut smaller = [0; 3];
        copy_with_edge((&source, (2, 2)), (&mut smaller, (1, 1)));
        assert_eq!(smaller, [1; 3]);

        assert!(is_close((2, 2), (3, 1)));
        assert!(!is_close((2, 2), (4, 2)));
        assert!(!is_close((2, 2), (2, 4)));
    }

    #[test]
    fn a_scaled_picture_keeps_its_colors() {
        let colors = [255, 20, 0].repeat(41 * 23);
        let mut scaler = Scaler::default();

        scaler.scale(&colors, (41, 23), (20, 11)).unwrap();
        assert_eq!(scaler.colors(), [255, 20, 0].repeat(20 * 11));
    }

    #[test]
    fn a_color_is_never_brighter_than_its_alpha() {
        let edge = |index: usize| if index % 40 < 20 { [0; 4] } else { [255; 4] };
        let colors: Vec<u8> = (0..40 * 40).flat_map(edge).collect();
        let scaled = scale_rgba(&colors, (40, 40), (23, 23));

        for pixel in scaled.as_chunks::<4>().0 {
            assert!(pixel.iter().all(|value| *value <= pixel[3]));
        }
    }
}
