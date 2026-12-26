use std::ops::Range;

use image::{DynamicImage, RgbImage, RgbaImage};

pub fn shrunk(picture: &DynamicImage, side_max: u32) -> DynamicImage {
    let (width, height) = small_size(picture, side_max);

    match picture {
        DynamicImage::ImageRgb8(pixels) => {
            let small = averages::<3>(pixels.as_raw(), picture.width(), width, height);

            RgbImage::from_raw(width, height, small)
                .expect("three bytes per pixel")
                .into()
        }
        DynamicImage::ImageRgba8(pixels) => {
            let small = averages::<4>(pixels.as_raw(), picture.width(), width, height);

            RgbaImage::from_raw(width, height, small)
                .expect("four bytes per pixel")
                .into()
        }
        _ => unreachable!("pixels have 8 bits per color here"),
    }
}

fn small_size(picture: &DynamicImage, side_max: u32) -> (u32, u32) {
    let (width, height) = (picture.width(), picture.height());
    let longest = f64::from(width.max(height));

    let small = |side: u32| {
        let side = f64::from(side) * f64::from(side_max) / longest;

        (side.round() as u32).max(1)
    };

    if width.max(height) <= side_max {
        (width, height)
    } else {
        (small(width), small(height))
    }
}

fn averages<const COLORS: usize>(
    pixels: &[u8],
    source_width: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let source_width = source_width as usize;
    let (width, height) = (width as usize, height as usize);

    let row_size = source_width * COLORS;
    let source_height = pixels.len() / row_size;
    assert!(width <= source_width && height <= source_height);

    let mut out = Vec::with_capacity(width * height * COLORS);
    let mut sums = vec![0_u32; row_size];

    for row in 0..height {
        let down = part(row, height, source_height);
        let rows = &pixels[down.start * row_size..down.end * row_size];

        sums.fill(0);
        for source in rows.chunks_exact(row_size) {
            for (sum, value) in sums.iter_mut().zip(source) {
                *sum += u32::from(*value);
            }
        }

        for col in 0..width {
            let across = part(col, width, source_width);
            let sums = &sums[across.start * COLORS..across.end * COLORS];

            out.extend(average::<COLORS>(sums, down.len() * across.len()));
        }
    }

    out
}

fn part(nth: usize, count: usize, length: usize) -> Range<usize> {
    nth * length / count..(nth + 1) * length / count
}

fn average<const COLORS: usize>(sums: &[u32], count: usize) -> [u8; COLORS] {
    let count = count as u64;
    let mut totals = [count / 2; COLORS];

    for sums in sums.as_chunks::<COLORS>().0 {
        for (total, sum) in totals.iter_mut().zip(sums) {
            *total += u64::from(*sum);
        }
    }

    totals.map(|total| (total / count) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pixel_is_the_average_of_its_part() {
        let gray = |values: &[u8]| values.iter().flat_map(|&value| [value; 3]).collect();
        let pixels: Vec<u8> = gray(&[0, 10, 20, 30, 40, 100, 50, 60, 70, 80]);
        let picture = RgbImage::from_raw(5, 2, pixels).expect("ten pixels");

        let small = shrunk(&picture.into(), 2);
        let expected: Vec<u8> = gray(&[40, 50]);

        assert_eq!((small.width(), small.height()), (2, 1));
        assert_eq!(small.as_bytes(), expected);
    }

    #[test]
    fn any_shape_fits_and_keeps_its_colors() {
        let color = [9, 200, 77, 128];

        for (width, height) in [(1, 1), (1, 900), (900, 1), (333, 250), (31, 30), (64, 64)] {
            let picture = RgbaImage::from_pixel(width, height, color.into());

            for side in [1, 7, 31, 400] {
                let small = shrunk(&picture.clone().into(), side);
                let longest = small.width().max(small.height());

                assert_eq!(longest, side.min(width.max(height)));
                assert!(small.to_rgba8().pixels().all(|pixel| pixel.0 == color));
            }
        }
    }
}
