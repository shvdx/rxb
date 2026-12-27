use std::{array, borrow::Cow, io, mem};

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::common::{
    screen::{
        blur::blur,
        picture::{Picture, faded},
    },
    shape::Rect,
    turn::Turn,
};

const ROUND: f32 = 0.5523;

pub type Color = (u8, u8, u8);

pub struct Canvas {
    pixmap: Pixmap,
    turn: Turn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blend {
    Over,
    CutOut,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> io::Result<Canvas> {
        assert!(width > 0);
        assert!(height > 0);

        let sides = (u32::try_from(width), u32::try_from(height));
        let pixmap = match sides {
            (Ok(width), Ok(height)) => Pixmap::new(width, height),
            _ => None,
        };
        let pixmap = pixmap
            .ok_or_else(|| io::Error::other(format!("can't draw a picture of {width}x{height}")))?;

        Ok(Canvas {
            pixmap,
            turn: Turn::Upright,
        })
    }

    pub fn draw(size: (usize, usize), draw: impl FnOnce(&mut Canvas)) -> Picture {
        let mut canvas = Canvas::new(size.0, size.1).expect("a size that fits on a screen");
        draw(&mut canvas);

        Picture {
            size,
            colors: canvas.pixmap.take(),
        }
    }

    fn size(&self) -> (usize, usize) {
        (self.pixmap.width() as usize, self.pixmap.height() as usize)
    }

    pub fn turned(&mut self, turn: Turn, draw: impl FnOnce(&mut Canvas)) {
        let before = mem::replace(&mut self.turn, turn);

        draw(self);
        self.turn = before;
    }

    pub fn fill_behind(&mut self, rect: Rect, (red, green, blue): Color) {
        let rect = self.in_window(rect);
        let whole = self.size();
        let (left, top) = (inside(rect.x).0, inside(rect.y).0);
        let right = inside(rect.x + rect.width).0.min(whole.0);
        let bottom = inside(rect.y + rect.height).0.min(whole.1);

        if right <= left {
            return;
        }

        let color = [red, green, blue, u8::MAX];
        let rows = self.pixmap.data_mut().chunks_exact_mut(whole.0 * 4);

        for row in rows.take(bottom).skip(top) {
            for pixel in row[left * 4..right * 4].as_chunks_mut::<4>().0 {
                *pixel = laid_over(color, *pixel);
            }
        }
    }

    fn in_window(&self, rect: Rect) -> Rect {
        let (width, height) = self.size();

        self.turn
            .rect_in_window(rect, (width as f64, height as f64))
    }

    pub fn rounded(&mut self, rect: Rect, corner: f64, color: Color, alpha: f64) {
        assert!(rect.width > 0.0);
        assert!(rect.height > 0.0);

        let rect = self.in_window(rect);
        let at = (rect.x as f32, rect.y as f32);
        let size = (rect.width as f32, rect.height as f32);

        let mut path = PathBuilder::new();
        add_rounded(&mut path, at, size, corner as f32);

        if let Some(path) = path.finish() {
            let paint = paint(color, alpha);

            self.pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }

    pub fn picture(&mut self, picture: &Picture, rect: Rect) {
        if let Some(fitted) = fitted(picture, rect) {
            self.put(&fitted, rect, Blend::Over);
        }
    }

    pub fn tinted(&mut self, picture: &Picture, rect: Rect, (red, green, blue): Color) {
        let Some(fitted) = fitted(picture, rect) else {
            return;
        };
        let mut fitted = fitted.into_owned();

        for pixel in fitted.colors.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            *pixel = [red, green, blue, u8::MAX].map(|value| faded(value, alpha));
        }

        self.put(&fitted, rect, Blend::Over);
    }

    pub fn cut_out(&mut self, picture: &Picture, rect: Rect) {
        if let Some(fitted) = fitted(picture, rect) {
            self.put(&fitted, rect, Blend::CutOut);
        }
    }

    fn put(&mut self, picture: &Picture, rect: Rect, blend: Blend) {
        let place = self.in_window(rect);
        let turned = turned(picture, self.turn);
        let width = self.turn.size(picture.size).0;
        let whole = self.size();

        let (left, skipped_left) = inside(place.x);
        let (top, skipped_top) = inside(place.y);
        let count = width
            .saturating_sub(skipped_left)
            .min(whole.0.saturating_sub(left));

        if count == 0 {
            return;
        }

        let sources = turned.chunks_exact(width * 4).skip(skipped_top);
        let targets = self.pixmap.data_mut().chunks_exact_mut(whole.0 * 4);

        for (target, source) in targets.skip(top).zip(sources) {
            let source = &source[skipped_left * 4..(skipped_left + count) * 4];

            blend_row(&mut target[left * 4..(left + count) * 4], source, blend);
        }
    }

    pub fn shadowed(&mut self, drop: f64, size: f64, alpha: f64, draw: impl FnOnce(&mut Canvas)) {
        let mut above = Canvas {
            pixmap: self.pixmap.clone(),
            turn: self.turn,
        };
        above.pixmap.fill(tiny_skia::Color::TRANSPARENT);
        draw(&mut above);

        let (width, height) = self.size();
        let mut shadow = above.alpha();
        blur(&mut shadow, (width, height), size / 2.0);

        let shade = (alpha * 255.0).round() as u8;
        self.put_shadow(&shadow, drop.round() as usize, shade);
        blend_row(self.pixmap.data_mut(), above.pixmap.data(), Blend::Over);
    }

    fn put_shadow(&mut self, shadow: &[u8], drop: usize, shade: u8) {
        let width = self.size().0;
        let rows = self.pixmap.data_mut().chunks_exact_mut(width * 4);

        for (row, shadow) in rows.skip(drop).zip(shadow.chunks_exact(width)) {
            for (pixel, value) in row.as_chunks_mut::<4>().0.iter_mut().zip(shadow) {
                let alpha = faded(*value, shade);

                *pixel = laid_over(*pixel, [0, 0, 0, alpha]);
            }
        }
    }

    pub fn alpha(&self) -> Vec<u8> {
        let pixels = self.pixmap.data().as_chunks::<4>().0;

        pixels.iter().map(|pixel| pixel[3]).collect()
    }

    pub fn cut_hole(&mut self, place: Rect, hole: Option<&[u8]>) {
        let (left, top) = (place.x as usize, place.y as usize);
        let (width, height) = (place.width as usize, place.height as usize);
        let whole = self.size();

        assert!(left + width <= whole.0);
        assert!(top + height <= whole.1);
        assert!(hole.is_none_or(|hole| hole.len() == width * height));

        for row in 0..height {
            let start = ((top + row) * whole.0 + left) * 4;
            let pixels = &mut self.pixmap.data_mut()[start..start + width * 4];

            for (column, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let open = hole.map_or(u8::MAX, |hole| hole[row * width + column]);

                *pixel = pixel.map(|value| faded(value, u8::MAX - open));
            }
        }
    }

    pub fn into_pixels(self) -> Vec<u8> {
        let mut pixels = self.pixmap.take();

        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);

            if (1..255).contains(&alpha) {
                let whole = |value: u8| (u32::from(value) * 255 + alpha / 2) / alpha;
                let [red, green, blue, _] = *pixel;

                pixel[0] = whole(red).min(255) as u8;
                pixel[1] = whole(green).min(255) as u8;
                pixel[2] = whole(blue).min(255) as u8;
            }
        }

        pixels
    }
}

fn add_rounded(
    path: &mut PathBuilder,
    (left, top): (f32, f32),
    (width, height): (f32, f32),
    corner: f32,
) {
    let (right, bottom) = (left + width, top + height);
    let corner = corner.min(width / 2.0).min(height / 2.0);
    let bend = corner * (1.0 - ROUND);

    if corner <= 0.0 {
        if let Some(rect) = tiny_skia::Rect::from_ltrb(left, top, right, bottom) {
            path.push_rect(rect);
        }

        return;
    }

    path.move_to(left + corner, top);
    path.line_to(right - corner, top);
    path.cubic_to(right - bend, top, right, top + bend, right, top + corner);
    path.line_to(right, bottom - corner);
    path.cubic_to(
        right,
        bottom - bend,
        right - bend,
        bottom,
        right - corner,
        bottom,
    );
    path.line_to(left + corner, bottom);
    path.cubic_to(
        left + bend,
        bottom,
        left,
        bottom - bend,
        left,
        bottom - corner,
    );
    path.line_to(left, top + corner);
    path.cubic_to(left, top + bend, left + bend, top, left + corner, top);
    path.close();
}

fn paint((red, green, blue): Color, alpha: f64) -> Paint<'static> {
    let alpha = (alpha * 255.0).round() as u8;
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color_rgba8(red, green, blue, alpha);

    paint
}

fn fitted(picture: &Picture, rect: Rect) -> Option<Cow<'_, Picture>> {
    let size = (rect.width.round() as usize, rect.height.round() as usize);

    (size.0 > 0 && size.1 > 0).then(|| picture.scaled(size))
}

fn inside(at: f64) -> (usize, usize) {
    let at = at.round();

    (at.max(0.0) as usize, (-at).max(0.0) as usize)
}

fn blend_row(target: &mut [u8], source: &[u8], blend: Blend) {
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

fn laid_over(below: [u8; 4], above: [u8; 4]) -> [u8; 4] {
    let rest = u8::MAX - above[3];

    array::from_fn(|part| above[part].saturating_add(faded(below[part], rest)))
}

fn turned(picture: &Picture, turn: Turn) -> Cow<'_, [u8]> {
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

#[cfg(test)]
mod tests {
    use super::*;

    const TURNS: [Turn; 4] = [Turn::Upright, Turn::Left, Turn::Down, Turn::Right];

    fn dots(width: usize, height: usize) -> Picture {
        let dots = 1..=(width * height) as u8;

        Picture {
            size: (width, height),
            colors: dots.flat_map(|dot| [dot, dot, dot, u8::MAX]).collect(),
        }
    }

    fn reds(canvas: Canvas) -> Vec<u8> {
        let pixels = canvas.into_pixels();

        pixels.as_chunks::<4>().0.iter().map(|it| it[0]).collect()
    }

    #[test]
    fn a_turned_drawing_lands_where_the_turn_says() {
        let place = Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 2.0,
        };

        for turn in TURNS {
            let mut canvas = Canvas::new(5, 4).unwrap();
            canvas.turned(turn, |canvas| canvas.fill_behind(place, (9, 9, 9)));

            let drawn = turn.rect_in_window(place, (5.0, 4.0));
            let expected = (0..20).map(|at| {
                let (x, y) = (f64::from(at % 5), f64::from(at / 5));

                if drawn.has(x, y) { u8::MAX } else { 0 }
            });

            assert_eq!(canvas.alpha(), expected.collect::<Vec<_>>(), "{turn:?}");
        }
    }

    #[test]
    fn a_picture_turns_like_the_phone() {
        let draw = |turn: Turn| {
            let (width, height) = turn.size((2, 3));
            let mut canvas = Canvas::new(width, height).unwrap();
            let place = Rect {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 3.0,
            };

            canvas.turned(turn, |canvas| canvas.picture(&dots(2, 3), place));
            reds(canvas)
        };

        assert_eq!(draw(Turn::Upright), [1, 2, 3, 4, 5, 6]);
        assert_eq!(draw(Turn::Left), [2, 4, 6, 1, 3, 5]);
        assert_eq!(draw(Turn::Right), [5, 3, 1, 6, 4, 2]);
        assert_eq!(draw(Turn::Down), [6, 5, 4, 3, 2, 1]);
    }

    #[test]
    fn a_drawing_is_cut_at_the_edge() {
        let place = |x, y| Rect {
            x,
            y,
            width: 3.0,
            height: 2.0,
        };
        let shown = |x, y| {
            let mut canvas = Canvas::new(3, 2).unwrap();
            canvas.picture(&dots(3, 2), place(x, y));

            reds(canvas)
        };
        let whole = shown(0.0, 0.0);

        assert_eq!(shown(-1.0, 0.0)[..2], whole[1..3]);
        assert_eq!(shown(1.0, 0.0)[1..3], whole[..2]);
        assert_eq!(shown(0.0, -1.0)[..3], whole[3..]);
        assert_eq!(shown(0.0, 1.0)[3..], whole[..3]);
        assert_eq!(shown(-3.0, 0.0), [0; 6]);
        assert_eq!(shown(3.0, 2.0), [0; 6]);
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

    #[test]
    fn a_hole_is_clear_and_its_edge_is_solid() {
        let mut canvas = Canvas::new(4, 3).unwrap();
        let row = |x, width| Rect {
            x,
            y: 1.0,
            width,
            height: 1.0,
        };

        canvas.fill_behind(row(0.0, 1.0), (0, 0, 0));
        canvas.fill_behind(row(0.0, 4.0), (10, 20, 30));
        canvas.cut_hole(row(1.0, 2.0), Some(&[0, 255]));

        let mut expected = [0; 48];
        expected[16..20].copy_from_slice(&[0, 0, 0, 255]);
        expected[20..24].copy_from_slice(&[10, 20, 30, 255]);
        expected[28..32].copy_from_slice(&[10, 20, 30, 255]);

        assert_eq!(canvas.into_pixels(), expected);
    }

    #[test]
    fn a_shadow_lies_under_the_drawing() {
        let mut canvas = Canvas::new(40, 40).unwrap();
        let place = Rect {
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
        };

        canvas.shadowed(2.0, 6.0, 0.4, |canvas| canvas.fill_behind(place, (9, 9, 9)));
        let alpha = canvas.alpha();

        assert_eq!(alpha[20 * 40 + 20], u8::MAX);
        assert!((1..102).contains(&alpha[31 * 40 + 20]));
        assert!(alpha[31 * 40 + 20] > alpha[8 * 40 + 20]);
        assert_eq!(alpha[0], 0);
    }
}
