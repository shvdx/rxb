use std::io;

use crate::{
    android::{
        frame::{self, Frame},
        live::Look,
    },
    common::{
        screen::{
            canvas::Canvas,
            picture::Picture,
            shell::{pixels, rounded_hole, whole},
            skin::Skin,
        },
        shape::Rect,
    },
};

const GLASS_EDGE: f64 = 1.0;

pub fn skin(look: &Look) -> io::Result<Skin> {
    let (width, height) = look.display;
    let display = (f64::from(width), f64::from(height));
    let frame = look.frame.as_deref().map(frame::read).transpose()?;

    match frame.filter(|frame| frame.display == display) {
        Some(frame) => framed(&frame),
        None => Ok(Skin::plain(display)),
    }
}

fn framed(frame: &Frame) -> io::Result<Skin> {
    let cover = frame.mask.as_deref().map(Picture::open).transpose()?;
    let screen = Rect {
        x: frame.at.0,
        y: frame.at.1,
        width: frame.display.0,
        height: frame.display.1,
    };

    Ok(Skin {
        shell: shell(frame, screen)?,
        buttons: Vec::new(),
        hole: Some(rounded_hole(frame.display, frame.corner, cover.as_ref())),

        body: whole(frame.size),
        screen,
        size: frame.size,
        scale_max: 1.0,
    })
}

fn shell(frame: &Frame, screen: Rect) -> io::Result<Picture> {
    let back = Picture::open(&frame.back)?;

    Ok(Canvas::draw(pixels(frame.size), |canvas| {
        let corner = frame.corner + GLASS_EDGE;

        canvas.rounded(screen.grown(GLASS_EDGE), corner, (0, 0, 0), 1.0);
        canvas.picture(&back, whole(frame.size));
    }))
}
