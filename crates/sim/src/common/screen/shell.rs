use crate::common::{
    screen::{
        canvas::{Canvas, Color},
        picture::Picture,
    },
    shape::Rect,
};

const PLAIN_CORNER: f64 = 0.055;
const PLAIN_RIM: f64 = 0.2;
const RIM_COLOR: Color = (72, 72, 76);

pub fn plain_shell(size: (f64, f64), border: f64) -> Picture {
    Canvas::draw(pixels(size), |canvas| {
        let whole = whole(size);
        let rim = border * PLAIN_RIM;
        let corner = plain_corner(size) + border;

        canvas.rounded(whole, corner, RIM_COLOR, 1.0);
        canvas.rounded(whole.grown(-rim), corner - rim, (0, 0, 0), 1.0);
    })
}

pub fn plain_corner((width, height): (f64, f64)) -> f64 {
    width.min(height) * PLAIN_CORNER
}

pub fn rounded_hole(size: (f64, f64), corner: f64, cover: Option<&Picture>) -> Picture {
    Canvas::draw(pixels(size), |canvas| {
        let whole = whole(size);
        canvas.rounded(whole, corner, (0, 0, 0), 1.0);

        if let Some(cover) = cover {
            canvas.cut_out(cover, whole);
        }
    })
}

pub fn whole((width, height): (f64, f64)) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    }
}

pub fn pixels((width, height): (f64, f64)) -> (usize, usize) {
    (width.round() as usize, height.round() as usize)
}
