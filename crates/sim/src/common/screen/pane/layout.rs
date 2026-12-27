use crate::common::{
    screen::{
        input::Event,
        kitty::{Format, SentImage},
        reduced::Reduced,
        skin::Position,
        toolbar::Toolbar,
    },
    shape::{Point, Rect},
    turn::Turn,
};

pub struct Layout {
    pub window: (usize, usize),
    pub cell: (f64, f64),

    pub turn: Turn,
    pub position: Position,
    pub screen: Rect,

    pub toolbar: Option<Toolbar>,
    pub reduced: Option<Reduced>,
    pub is_live: bool,
}

impl Layout {
    pub fn on_phone(&self, event: Event) -> Point {
        let window = (self.window.0 as f64, self.window.1 as f64);
        let at = Point {
            x: event.x,
            y: event.y,
        };

        self.turn.point_on_phone(at, window)
    }

    pub fn whole(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            width: self.window.0 as f64,
            height: self.window.1 as f64,
        }
    }

    pub fn command(&self, image: &SentImage, place: Rect, format: Format, level: u32) -> String {
        let column = (place.x / self.cell.0).floor();
        let row = (place.y / self.cell.1).floor();
        let left = (place.x - column * self.cell.0).round();
        let top = (place.y - row * self.cell.1).round();

        let first_cell = (column as usize, row as usize);
        let size = (place.width as usize, place.height as usize);
        let place = format!("X={left},Y={top},z={level},C=1");

        image.command(first_cell, format, size, &place)
    }
}

#[cfg(test)]
mod tests {
    use crate::common::screen::kitty::Way;

    use super::*;

    #[test]
    fn an_image_starts_at_its_exact_pixel() {
        let layout = Layout {
            window: (640, 384),
            cell: (8.0, 16.0),
            turn: Turn::Upright,
            position: Position::default(),
            screen: Rect {
                x: 21.0,
                y: 32.0,
                width: 100.0,
                height: 200.0,
            },
            toolbar: None,
            reduced: None,
            is_live: true,
        };
        let image = SentImage::new(Way::Terminal, 2, 1, &[0; 4]).unwrap();
        let command = layout.command(&image, layout.screen, Format::Rgb, 7);

        assert!(command.starts_with(
            "\x1b[3;3H\x1b_Ga=T,f=24,o=z,s=100,v=200,i=2,p=1,X=5,Y=0,z=7,C=1,t=d,m=0;"
        ));
    }
}
