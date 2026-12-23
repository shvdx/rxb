use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::canvas::{Artwork, Canvas, Rect};

const FRAMES: &str = "/Library/Developer/DeviceKit/Chrome";
const BUTTON_LIGHT: f64 = 0.25;

const TILES: [&str; 8] = [
    "topLeft",
    "top",
    "topRight",
    "left",
    "right",
    "bottomLeft",
    "bottom",
    "bottomRight",
];

pub struct Model {
    pub frame_id: String,
    pub mask: Option<PathBuf>,

    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

struct Edges {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

struct Button {
    artwork: Artwork,
    place: Rect,
    is_on_top: bool,
}

pub struct Skin {
    tiles: Vec<Artwork>,
    buttons: Vec<Button>,
    mask: Option<Artwork>,

    body: Rect,
    screen: Rect,
    size: (f64, f64),
    scale_max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    x: f64,
    y: f64,
    scale: f64,
}

impl Position {
    fn place(&self, rect: Rect) -> Rect {
        let x = (self.x + rect.x * self.scale).round();
        let y = (self.y + rect.y * self.scale).round();

        Rect {
            x,
            y,
            width: (self.x + (rect.x + rect.width) * self.scale).round() - x,
            height: (self.y + (rect.y + rect.height) * self.scale).round() - y,
        }
    }
}

impl Skin {
    pub fn load(model: &Model) -> io::Result<Skin> {
        assert!(model.scale > 0.0);

        let name = model.frame_id.rsplit('.').next().unwrap_or_default();
        let folder = Path::new(FRAMES).join(format!("{name}.devicechrome/Contents/Resources"));
        let frame = read_frame(&folder.join("chrome.json"))?;

        let images = &frame["images"];
        let sizing = &images["sizing"];
        let border = Edges {
            top: number(sizing, "topHeight")?,
            left: number(sizing, "leftWidth")?,
            bottom: number(sizing, "bottomHeight")?,
            right: number(sizing, "rightWidth")?,
        };

        let padding = &images["devicePadding"];
        let margin = Edges {
            top: number(padding, "top")?,
            left: number(padding, "left")?,
            bottom: number(padding, "bottom")?,
            right: number(padding, "right")?,
        };

        let screen = Rect {
            x: margin.left + border.left,
            y: margin.top + border.top,
            width: model.width / model.scale,
            height: model.height / model.scale,
        };
        let body = Rect {
            x: margin.left,
            y: margin.top,
            width: border.left + screen.width + border.right,
            height: border.top + screen.height + border.bottom,
        };
        let size = (
            margin.left + body.width + margin.right,
            margin.top + body.height + margin.bottom,
        );

        Ok(Skin {
            tiles: read_tiles(&folder, images)?,
            buttons: read_buttons(&folder, &frame, size)?,
            mask: model.mask.as_deref().map(Artwork::open).transpose()?,

            body,
            screen,
            size,
            scale_max: model.scale,
        })
    }

    pub fn fit(&self, room: Rect) -> Position {
        let scale = (room.width / self.size.0).min(room.height / self.size.1);
        let scale = scale.clamp(0.0, self.scale_max);

        Position {
            x: room.x + (room.width - self.size.0 * scale) / 2.0,
            y: room.y + (room.height - self.size.1 * scale) / 2.0,
            scale,
        }
    }

    pub fn screen_at(&self, position: Position) -> Rect {
        position.place(self.screen)
    }

    pub fn draw(&self, canvas: &mut Canvas, position: Position, blur: f64) {
        for button in self.buttons.iter().filter(|button| !button.is_on_top) {
            let place = position.place(button.place);

            canvas.lit_artwork(&button.artwork, place, BUTTON_LIGHT);
        }

        canvas.shadowed(blur / 3.0, blur, 0.4, |canvas| {
            self.draw_body(canvas, position);
        });

        for button in self.buttons.iter().filter(|button| button.is_on_top) {
            canvas.artwork(&button.artwork, position.place(button.place));
        }
    }

    fn draw_body(&self, canvas: &mut Canvas, position: Position) {
        let corner = self.tiles[0].size();
        let corner = (
            corner.0.min(self.body.width / 2.0),
            corner.1.min(self.body.height / 2.0),
        );

        let widths = [corner.0, self.body.width - 2.0 * corner.0, corner.0];
        let heights = [corner.1, self.body.height - 2.0 * corner.1, corner.1];
        let mut tiles = self.tiles.iter();
        let mut y = self.body.y;

        for (row, height) in heights.into_iter().enumerate() {
            let mut x = self.body.x;

            for (column, width) in widths.into_iter().enumerate() {
                let place = position.place(Rect {
                    x,
                    y,
                    width,
                    height,
                });

                if (row, column) == (1, 1) {
                    canvas.fill(place, (0, 0, 0));
                } else if let Some(tile) = tiles.next() {
                    canvas.artwork(tile, place);
                }

                x += width;
            }

            y += height;
        }

        assert!(tiles.next().is_none());
    }

    pub fn corners(&self, width: usize, height: usize) -> io::Result<Option<Vec<u8>>> {
        let Some(mask) = &self.mask else {
            return Ok(None);
        };

        let mut canvas = Canvas::new(width, height)?;
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width: width as f64,
            height: height as f64,
        };
        canvas.artwork(mask, whole);

        Ok(Some(canvas.alpha()))
    }
}

fn read_frame(path: &Path) -> io::Result<Value> {
    let unreadable = |reason: String| {
        io::Error::other(format!(
            "could not read the device frame {}: {reason}",
            path.display()
        ))
    };
    let text = fs::read(path).map_err(|err| unreadable(err.to_string()))?;

    serde_json::from_slice(&text).map_err(|err| unreadable(err.to_string()))
}

fn read_tiles(folder: &Path, images: &Value) -> io::Result<Vec<Artwork>> {
    let tiles = TILES.iter().map(|tile| open_pdf(folder, images, tile));

    tiles.collect()
}

fn read_buttons(folder: &Path, frame: &Value, size: (f64, f64)) -> io::Result<Vec<Button>> {
    let Some(inputs) = frame["inputs"].as_array() else {
        return Err(incomplete("inputs"));
    };

    let buttons = inputs.iter().map(|input| {
        let artwork = open_pdf(folder, input, "image")?;

        Ok(Button {
            place: button_place(input, artwork.size(), size)?,
            is_on_top: input["onTop"].as_bool().unwrap_or(false),
            artwork,
        })
    });

    buttons.collect()
}

fn button_place(input: &Value, button: (f64, f64), size: (f64, f64)) -> io::Result<Rect> {
    let offsets = &input["offsets"];
    let offset = match &offsets["rollover"] {
        Value::Null => &offsets["normal"],
        rollover => rollover,
    };
    let (x, y) = (number(offset, "x")?, number(offset, "y")?);

    let room = (size.0 - button.0, size.1 - button.1);
    let along = |room: f64| match input["align"].as_str() {
        Some("trailing") => room,
        Some("center") => room / 2.0,
        _ => 0.0,
    };

    let (x, y) = match input["anchor"].as_str() {
        Some("left") => (x, y + along(room.1)),
        Some("right") => (x + room.0, y + along(room.1)),
        Some("top") => (x + along(room.0), y),
        Some("bottom") => (x + along(room.0), y + size.1),
        _ => return Err(incomplete("anchor")),
    };

    Ok(Rect {
        x,
        y,
        width: button.0,
        height: button.1,
    })
}

fn open_pdf(folder: &Path, entry: &Value, key: &str) -> io::Result<Artwork> {
    let name = entry[key].as_str().ok_or_else(|| incomplete(key))?;

    Artwork::open(&folder.join(format!("{name}.pdf")))
}

fn number(entry: &Value, key: &str) -> io::Result<f64> {
    entry[key].as_f64().ok_or_else(|| incomplete(key))
}

fn incomplete(key: &str) -> io::Error {
    io::Error::other(format!("the device frame has no {key}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn neighbours_share_a_pixel_edge() {
        let position = Position {
            x: 3.3,
            y: 7.7,
            scale: 1.37,
        };
        let rect = |x: f64, width: f64| Rect {
            x,
            y: 0.0,
            width,
            height: 10.0,
        };

        let left = position.place(rect(9.0, 110.0));
        let right = position.place(rect(119.0, 218.0));

        assert_eq!(left.x + left.width, right.x);
        assert_eq!(left.x.fract(), 0.0);
    }

    #[test]
    fn buttons_sit_on_their_side() {
        let place = |anchor: &str, align: &str, x: f64, y: f64| {
            let input = json!({
                "anchor": anchor,
                "align": align,
                "offsets": {"normal": {"x": 99, "y": 99}, "rollover": {"x": x, "y": y}},
            });
            let rect = button_place(&input, (16.0, 64.0), (400.0, 900.0)).unwrap();

            (rect.x, rect.y)
        };

        assert_eq!(place("left", "leading", 3.0, 221.0), (3.0, 221.0));
        assert_eq!(place("right", "leading", -3.0, 262.0), (381.0, 262.0));
        assert_eq!(place("top", "trailing", -82.0, 3.0), (302.0, 3.0));
        assert_eq!(place("bottom", "center", 0.0, -90.0), (192.0, 810.0));
    }
}
