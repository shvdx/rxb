use std::{borrow::Cow, fs, io, path::Path};

use crate::common::{
    screen::{blend::faded, scale::scale_rgba},
    turn::Turn,
};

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

pub fn turned(picture: &Picture, turn: Turn) -> Cow<'_, [u8]> {
    if turn == Turn::Upright {
        return Cow::Borrowed(&picture.colors);
    }

    let (source_width, source_height) = picture.size;
    let (width, height) = turn.size(picture.size);
    let colors = picture.colors.as_chunks::<4>().0;

    assert!(colors.len() == width * height);

    let mut turned = Vec::with_capacity(picture.colors.len());

    for y in 0..height {
        for x in 0..width {
            let (column, row) = match turn {
                Turn::Upright => (x, y),
                Turn::Left => (source_width - 1 - y, x),
                Turn::Down => (source_width - 1 - x, source_height - 1 - y),
                Turn::Right => (y, source_height - 1 - x),
            };

            turned.extend_from_slice(&colors[row * source_width + column]);
        }
    }

    Cow::Owned(turned)
}
