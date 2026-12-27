use std::io;

use crate::common::{
    button::Usage,
    screen::{
        canvas::Canvas,
        picture::Picture,
        shell::{plain_corner, plain_shell, rounded_hole},
    },
    shape::Rect,
    turn::Turn,
};

const BUTTON_REACH: f64 = 8.0;
const PLAIN_BORDER: f64 = 0.04;

pub struct Button {
    pub usage: Usage,
    pub picture: Picture,
    pub place: Rect,

    pub pressed_picture: Picture,
    pub pressed_place: Rect,

    pub is_on_top: bool,
    pub is_pressed_under: bool,
}

pub struct Skin {
    pub shell: Picture,
    pub buttons: Vec<Button>,
    pub hole: Option<Picture>,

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
            shell: plain_shell(size, border),
            buttons: Vec::new(),
            hole: Some(rounded_hole(
                (width, height),
                plain_corner((width, height)),
                None,
            )),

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
            let (picture, place) = match pressed == Some(button.usage) {
                true => (&button.pressed_picture, button.pressed_place),
                false => (&button.picture, button.place),
            };

            canvas.picture(picture, position.place(place));
        }

        canvas.shadowed(blur / 3.0, blur, 0.4, |canvas| {
            canvas.picture(&self.shell, position.place(self.body));
        });

        for button in self.buttons.iter().filter(|button| button.is_on_top) {
            let is_pressed = pressed == Some(button.usage);
            let place = position.place(button.place);

            if is_pressed {
                canvas.picture(&button.pressed_picture, place);
            }

            if !is_pressed || button.is_pressed_under {
                canvas.picture(&button.picture, place);
            }
        }
    }

    pub fn corners(
        &self,
        (width, height): (usize, usize),
        turn: Turn,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(hole) = &self.hole else {
            return Ok(None);
        };

        let mut canvas = Canvas::new(width, height)?;
        let (width, height) = turn.size((width as f64, height as f64));
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };

        canvas.turned(turn, |canvas| canvas.picture(hole, whole));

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
