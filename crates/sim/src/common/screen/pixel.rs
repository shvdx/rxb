use std::io;

use crate::{
    android::{
        frame::{self, Frame},
        live::Emulator,
    },
    common::{
        screen::{
            canvas::Artwork,
            skin::{Hole, Shell, Skin},
        },
        shape::Rect,
    },
};

pub fn skin(emulator: &Emulator) -> io::Result<Skin> {
    let (width, height) = emulator.display;
    let display = (f64::from(width), f64::from(height));
    let frame = emulator.frame.as_deref().map(frame::read).transpose()?;

    match frame.filter(|frame| frame.display == display) {
        Some(frame) => framed(&frame),
        None => Ok(Skin::plain(display)),
    }
}

fn framed(frame: &Frame) -> io::Result<Skin> {
    let cover = frame.mask.as_deref().map(Artwork::open_image);

    Ok(Skin {
        shell: Shell::Whole(Artwork::open_image(&frame.back)?),
        buttons: Vec::new(),
        hole: Hole::Rounded {
            corner: frame.corner,
            cover: cover.transpose()?,
        },

        body: Rect {
            x: 0.0,
            y: 0.0,
            width: frame.size.0,
            height: frame.size.1,
        },
        screen: Rect {
            x: frame.at.0,
            y: frame.at.1,
            width: frame.display.0,
            height: frame.display.1,
        },
        size: frame.size,
        scale_max: 1.0,
    })
}
