use crate::{
    common::{
        screen::{
            canvas::Canvas,
            picture::{Picture, faded},
            shell::pixels,
        },
        shape::Rect,
    },
    ios::pdf::Pdf,
};

const LIGHT: u8 = 64;

pub fn joined(tiles: &[Pdf], size: (f64, f64), scale: f64) -> Picture {
    let corner = tiles[0].size();
    let edges = |length: f64, corner: f64| {
        let corner = corner.min(length / 2.0);
        let edges = [0.0, corner, length - corner, length];

        edges.map(|edge| (edge * scale).round())
    };

    let columns = edges(size.0, corner.0);
    let rows = edges(size.1, corner.1);

    Canvas::draw(pixels((columns[3], rows[3])), |canvas| {
        let mut tiles = tiles.iter();

        for (row, y) in rows.windows(2).enumerate() {
            for (column, x) in columns.windows(2).enumerate() {
                let (width, height) = (x[1] - x[0], y[1] - y[0]);
                let place = Rect {
                    x: x[0],
                    y: y[0],
                    width,
                    height,
                };

                if (row, column) == (1, 1) {
                    canvas.fill_behind(place, (0, 0, 0));
                } else if let Some(tile) = tiles.next()
                    && width > 0.0
                    && height > 0.0
                {
                    canvas.picture(&tile.draw((width, height)), place);
                }
            }
        }

        assert!(tiles.next().is_none());
    })
}

pub fn lit(mut picture: Picture) -> Picture {
    for pixel in picture.colors.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        *pixel = pixel.map(|value| value + faded(alpha.saturating_sub(value), LIGHT));
    }

    picture
}
