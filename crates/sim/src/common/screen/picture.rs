use std::{borrow::Cow, fs, io, path::Path};

use crate::common::screen::scale::scale_rgba;

type Size = (usize, usize);

#[derive(Clone)]
pub struct Picture {
    pub size: Size,
    pub colors: Vec<u8>,
}

impl Picture {
    pub fn open(path: &Path) -> io::Result<Picture> {
        let unreadable = |reason: String| {
            io::Error::other(format!("could not read {}: {reason}", path.display()))
        };

        let bytes = fs::read(path).map_err(|err| unreadable(err.to_string()))?;
        let image = image::load_from_memory(&bytes).map_err(|err| unreadable(err.to_string()))?;
        let image = image.into_rgba8();

        let size = (image.width() as usize, image.height() as usize);
        let mut colors = image.into_raw();

        for pixel in colors.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            *pixel = pixel.map(|value| faded(value, alpha));
            pixel[3] = alpha;
        }

        Ok(Picture { size, colors })
    }

    pub fn scaled(&self, size: Size) -> Cow<'_, Picture> {
        if size == self.size {
            return Cow::Borrowed(self);
        }

        Cow::Owned(Picture {
            size,
            colors: scale_rgba(&self.colors, self.size, size),
        })
    }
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
}
