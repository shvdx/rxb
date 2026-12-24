use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    android::pixel,
    common::{
        canvas::{Artwork, Canvas, Color, Rect},
        turn::Turn,
    },
};

const FRAMES: &str = "/Library/Developer/DeviceKit/Chrome";
const BUTTON_LIGHT: f64 = 0.25;
const BUTTON_REACH: f64 = 8.0;

const PLAIN_BORDER: f64 = 0.04;
const PLAIN_RIM: f64 = 0.2;
const PLAIN_CORNER: f64 = 0.055;
const GLASS_EDGE: f64 = 1.0;
const RIM_COLOR: Color = (72, 72, 76);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub page: u32,
    pub code: u32,
    pub is_switch: bool,
}

pub const BACK: Usage = Usage {
    page: 12,
    code: 0x224,
    is_switch: false,
};
pub const HOME: Usage = Usage {
    page: 12,
    code: 64,
    is_switch: false,
};
pub const POWER: Usage = Usage {
    page: 12,
    code: 48,
    is_switch: false,
};

struct Button {
    usage: Usage,
    artwork: Artwork,
    place: Rect,

    pressed_artwork: Artwork,
    pressed_place: Rect,

    is_on_top: bool,
    is_pressed_under: bool,
}

enum Shell {
    Tiles(Vec<Artwork>),
    Whole(Artwork),
    Plain,
}

enum Hole {
    Square,
    Masked(Artwork),
    Rounded { corner: f64, cover: Option<Artwork> },
}

pub struct Skin {
    shell: Shell,
    buttons: Vec<Button>,
    hole: Hole,

    body: Rect,
    screen: Rect,
    size: (f64, f64),
    scale_max: f64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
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
            shell: Shell::Tiles(read_tiles(&folder, images)?),
            buttons: read_buttons(&folder, &frame, size)?,
            hole: match &model.mask {
                Some(mask) => Hole::Masked(Artwork::open(mask)?),
                None => Hole::Square,
            },

            body,
            screen,
            size,
            scale_max: model.scale,
        })
    }

    pub fn of_android(display: (u32, u32), frame: Option<&Path>) -> io::Result<Skin> {
        let display = (f64::from(display.0), f64::from(display.1));
        let frame = frame.map(pixel::read).transpose()?;

        match frame.filter(|frame| frame.display == display) {
            Some(frame) => Skin::pixel(&frame),
            None => Ok(Skin::plain(display)),
        }
    }

    fn pixel(frame: &pixel::Frame) -> io::Result<Skin> {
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

    fn plain((width, height): (f64, f64)) -> Skin {
        let border = (width.min(height) * PLAIN_BORDER).round();
        let size = (width + 2.0 * border, height + 2.0 * border);

        Skin {
            shell: Shell::Plain,
            buttons: Vec::new(),
            hole: Hole::Rounded {
                corner: width.min(height) * PLAIN_CORNER,
                cover: None,
            },

            body: Rect {
                x: 0.0,
                y: 0.0,
                width: size.0,
                height: size.1,
            },
            screen: Rect {
                x: border,
                y: border,
                width,
                height,
            },
            size,
            scale_max: 1.0,
        }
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

    pub fn button_at(&self, position: Position, x: f64, y: f64) -> Option<Usage> {
        let is_near = |button: &&Button| {
            let place = position.place(Rect {
                x: button.place.x - BUTTON_REACH,
                y: button.place.y - BUTTON_REACH,
                width: button.place.width + 2.0 * BUTTON_REACH,
                height: button.place.height + 2.0 * BUTTON_REACH,
            });

            place.has(x, y)
        };

        self.buttons.iter().find(is_near).map(|button| button.usage)
    }

    pub fn draw(&self, canvas: &mut Canvas, position: Position, blur: f64, pressed: Option<Usage>) {
        for button in self.buttons.iter().filter(|button| !button.is_on_top) {
            let (artwork, place) = match pressed == Some(button.usage) {
                true => (&button.pressed_artwork, button.pressed_place),
                false => (&button.artwork, button.place),
            };

            canvas.lit_artwork(artwork, position.place(place), BUTTON_LIGHT);
        }

        canvas.shadowed(blur / 3.0, blur, 0.4, |canvas| {
            self.draw_body(canvas, position);
        });

        for button in self.buttons.iter().filter(|button| button.is_on_top) {
            let is_pressed = pressed == Some(button.usage);
            let place = position.place(button.place);

            if is_pressed {
                canvas.artwork(&button.pressed_artwork, place);
            }

            if !is_pressed || button.is_pressed_under {
                canvas.artwork(&button.artwork, place);
            }
        }
    }

    fn draw_body(&self, canvas: &mut Canvas, position: Position) {
        match &self.shell {
            Shell::Tiles(tiles) => self.draw_tiles(tiles, canvas, position),
            Shell::Whole(artwork) => {
                self.draw_glass(canvas, position);
                canvas.artwork(artwork, position.place(self.body));
            }
            Shell::Plain => self.draw_plain(canvas, position),
        }
    }

    fn draw_glass(&self, canvas: &mut Canvas, position: Position) {
        let Hole::Rounded { corner, .. } = self.hole else {
            return;
        };

        let glass = position.place(self.screen).grown(GLASS_EDGE);
        let corner = corner * position.scale + GLASS_EDGE;

        canvas.rounded(glass, corner, (0, 0, 0), 1.0);
    }

    fn draw_plain(&self, canvas: &mut Canvas, position: Position) {
        let body = position.place(self.body);
        let screen = position.place(self.screen);

        let border = screen.x - body.x;
        let rim = border * PLAIN_RIM;
        let corner = body.width.min(body.height) * PLAIN_CORNER + border;
        let inside = Rect {
            x: body.x + rim,
            y: body.y + rim,
            width: body.width - 2.0 * rim,
            height: body.height - 2.0 * rim,
        };

        canvas.rounded(body, corner, RIM_COLOR, 1.0);
        canvas.rounded(inside, corner - rim, (0, 0, 0), 1.0);
    }

    fn draw_tiles(&self, tiles: &[Artwork], canvas: &mut Canvas, position: Position) {
        let corner = tiles[0].size();
        let corner = (
            corner.0.min(self.body.width / 2.0),
            corner.1.min(self.body.height / 2.0),
        );

        let widths = [corner.0, self.body.width - 2.0 * corner.0, corner.0];
        let heights = [corner.1, self.body.height - 2.0 * corner.1, corner.1];
        let mut tiles = tiles.iter();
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

    pub fn corners(
        &self,
        (width, height): (usize, usize),
        turn: Turn,
    ) -> io::Result<Option<Vec<u8>>> {
        if matches!(self.hole, Hole::Square) {
            return Ok(None);
        }

        let mut canvas = Canvas::new(width, height)?;
        let (width, height) = turn.size((width as f64, height as f64));
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let scale = width / self.screen.width;

        canvas.turned(turn, |canvas| match &self.hole {
            Hole::Square => {}
            Hole::Masked(mask) => canvas.artwork(mask, whole),
            Hole::Rounded { corner, cover } => {
                canvas.rounded(whole, corner * scale, (0, 0, 0), 1.0);

                if let Some(cover) = cover {
                    canvas.cut_out(cover, whole);
                }
            }
        });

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
        let pressed_artwork = open_pdf(folder, input, "imageDown")?;
        let offsets = &input["offsets"];
        let raised = match &offsets["rollover"] {
            Value::Null => &offsets["normal"],
            raised => raised,
        };

        Ok(Button {
            usage: Usage {
                page: whole_number(input, "usagePage")?,
                code: whole_number(input, "usage")?,
                is_switch: input["type"] == "switch",
            },
            place: button_place(input, raised, artwork.size(), size)?,
            artwork,

            pressed_place: button_place(input, &offsets["normal"], pressed_artwork.size(), size)?,
            pressed_artwork,

            is_on_top: input["onTop"].as_bool().unwrap_or(false),
            is_pressed_under: input["imageDownDrawMode"] == "compositeUnder",
        })
    });

    buttons.collect()
}

fn button_place(
    input: &Value,
    offset: &Value,
    button: (f64, f64),
    size: (f64, f64),
) -> io::Result<Rect> {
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

fn whole_number(entry: &Value, key: &str) -> io::Result<u32> {
    let number = entry[key].as_u64().ok_or_else(|| incomplete(key))?;

    u32::try_from(number).map_err(|_| incomplete(key))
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
            let input = json!({"anchor": anchor, "align": align});
            let offset = json!({"x": x, "y": y});
            let rect = button_place(&input, &offset, (16.0, 64.0), (400.0, 900.0)).unwrap();

            (rect.x, rect.y)
        };

        assert_eq!(place("left", "leading", 3.0, 221.0), (3.0, 221.0));
        assert_eq!(place("right", "leading", -3.0, 262.0), (381.0, 262.0));
        assert_eq!(place("top", "trailing", -82.0, 3.0), (302.0, 3.0));
        assert_eq!(place("bottom", "center", 0.0, -90.0), (192.0, 810.0));
    }
}
