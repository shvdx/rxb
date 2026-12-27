use std::array;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Over,
    CutOut,
}

pub fn blend_row(target: &mut [u8], source: &[u8], blend: Blend) {
    assert!(target.len() == source.len());

    let pixels = target.as_chunks_mut::<4>().0.iter_mut();
    let pixels = pixels.zip(source.as_chunks::<4>().0);

    match blend {
        Blend::Over => {
            for (below, above) in pixels {
                *below = laid_over(*below, *above);
            }
        }
        Blend::CutOut => {
            for (below, above) in pixels {
                let rest = u8::MAX - above[3];
                *below = below.map(|value| faded(value, rest));
            }
        }
    }
}

pub fn laid_over(below: [u8; 4], above: [u8; 4]) -> [u8; 4] {
    let rest = u8::MAX - above[3];

    array::from_fn(|part| above[part].saturating_add(faded(below[part], rest)))
}

pub fn faded(value: u8, share: u8) -> u8 {
    let whole = u16::from(value) * u16::from(share) + 128;

    ((whole + (whole >> 8)) >> 8) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_fades_to_nothing() {
        assert_eq!(faded(200, 51), 40);
        assert_eq!(faded(255, 255), 255);
        assert_eq!(faded(255, 0), 0);
    }

    #[test]
    fn a_color_only_shows_behind_what_is_clear() {
        assert_eq!(
            laid_over([200, 100, 0, 255], [0, 0, 0, 0]),
            [200, 100, 0, 255]
        );
        assert_eq!(
            laid_over([200, 100, 0, 255], [9, 8, 7, 255]),
            [9, 8, 7, 255]
        );
        assert_eq!(
            laid_over([200, 100, 0, 255], [0, 0, 0, 51]),
            [160, 80, 0, 255]
        );
    }
}
