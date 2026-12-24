use std::io;

use crate::common::{
    canvas::{Artwork, Canvas, Color, Rect},
    turn::Turn,
};

const BUTTON_LIGHT: f64 = 0.25;
const BUTTON_REACH: f64 = 8.0;

const PLAIN_BORDER: f64 = 0.04;
const PLAIN_RIM: f64 = 0.2;
const PLAIN_CORNER: f64 = 0.055;
const GLASS_EDGE: f64 = 1.0;
const RIM_COLOR: Color = (72, 72, 76);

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

pub struct Button {
    pub usage: Usage,
    pub artwork: Artwork,
    pub place: Rect,

    pub pressed_artwork: Artwork,
    pub pressed_place: Rect,

    pub is_on_top: bool,
    pub is_pressed_under: bool,
}

pub enum Shell {
    Tiles(Vec<Artwork>),
    Whole(Artwork),
    Plain,
}

pub enum Hole {
    Square,
    Masked(Artwork),
    Rounded { corner: f64, cover: Option<Artwork> },
}

pub struct Skin {
    pub shell: Shell,
    pub buttons: Vec<Button>,
    pub hole: Hole,

    pub body: Rect,
    pub screen: Rect,
    pub size: (f64, f64),
    pub scale_max: f64,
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
    pub fn plain((width, height): (f64, f64)) -> Skin {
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

#[cfg(test)]
mod tests {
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
}
