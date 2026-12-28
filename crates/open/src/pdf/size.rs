pub const PAGES_MAX: usize = 10_000;
pub const SIZE_BYTES: usize = 2 * size_of::<f32>();

const SIDE_MAX: u32 = 10_000;
const PIXELS_MAX: u32 = 16 * 1024 * 1024;
pub const ROUNDED_PIXELS_MAX: u32 = PIXELS_MAX + SIDE_MAX + 1;

pub fn sizes_in(bytes: &[u8]) -> Option<Vec<(f32, f32)>> {
    let (sizes, rest) = bytes.as_chunks::<SIZE_BYTES>();

    if sizes.is_empty() || !rest.is_empty() {
        return None;
    }

    sizes.iter().map(size_in).collect()
}

fn size_in(bytes: &[u8; SIZE_BYTES]) -> Option<(f32, f32)> {
    let (sides, _) = bytes.as_chunks::<{ size_of::<f32>() }>();
    let [width, height] = [sides[0], sides[1]].map(f32::from_le_bytes);

    (is_side(width) && is_side(height)).then_some((width, height))
}

fn is_side(side: f32) -> bool {
    side.is_finite() && side > 0.0
}

pub fn pixels_for((width, height): (f32, f32), wish: u32) -> Option<(u16, u16)> {
    if !is_side(width) || !is_side(height) || wish == 0 {
        return None;
    }

    let scale = (wish as f32 / width)
        .min(SIDE_MAX as f32 / width)
        .min(SIDE_MAX as f32 / height)
        .min((PIXELS_MAX as f32 / width / height).sqrt());

    let pixels = |side: f32| (side * scale).round().max(1.0) as u16;

    Some((pixels(width), pixels(height)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_page_is_larger_than_the_limits() {
        for size in [
            (612.0, 792.0),
            (1.0, 100_000.0),
            (100_000.0, 1.0),
            (14_400.0, 14_400.0),
            (1_677.7, 10_000.0),
            (0.001, 0.001),
        ] {
            for wish in [1, 1600, u32::MAX] {
                let (width, height) = pixels_for(size, wish).expect("a size");

                let (width, height) = (u32::from(width), u32::from(height));

                assert!((1..=SIDE_MAX).contains(&width));
                assert!((1..=SIDE_MAX).contains(&height));
                assert!(width * height <= ROUNDED_PIXELS_MAX);
            }
        }

        assert_eq!(pixels_for((f32::NAN, 1.0), 9), None);
        assert_eq!(pixels_for((1.0, 1.0), 0), None);
    }

    #[test]
    fn sizes_that_make_no_sense_are_refused() {
        let bytes = |sides: [f32; 2]| sides.map(f32::to_le_bytes).concat();

        assert_eq!(sizes_in(&bytes([3.0, 4.0])), Some(vec![(3.0, 4.0)]));
        assert_eq!(sizes_in(&bytes([3.0, 0.0])), None);
        assert_eq!(sizes_in(&bytes([f32::NAN, 1.0])), None);
        assert_eq!(sizes_in(&bytes([3.0, 4.0])[..7]), None);
        assert_eq!(sizes_in(b""), None);
    }
}
