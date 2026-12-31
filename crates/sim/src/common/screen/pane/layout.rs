use crate::common::{
    screen::{
        input::Event,
        kitty::{Format, SentImage},
        labels::Hints,
        reduced::Reduced,
        skin::Position,
        toolbar::Toolbar,
    },
    shape::{Point, Rect, Size, whole},
    turn::Turn,
};

const LOW_ROWS: usize = 24;
const PHONE_ROWS_MIN: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
    pub header: usize,
    pub phone: usize,
    pub footer: usize,
}

impl Rows {
    pub fn new(rows: usize, hint_rows: usize) -> Rows {
        let (header, footer) = if is_low(rows) { (1, 2) } else { (3, 3) };
        let footer = footer + hint_rows;

        Rows {
            header,
            phone: rows.saturating_sub(header + footer),
            footer,
        }
    }

    pub fn has_phone(&self) -> bool {
        self.phone >= PHONE_ROWS_MIN
    }
}

pub fn is_low(rows: usize) -> bool {
    rows < LOW_ROWS
}

pub struct Layout {
    pub window: Size,
    pub cell: (f64, f64),

    pub rows: Rows,
    pub hints: Hints,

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
        whole((self.window.0 as f64, self.window.1 as f64))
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
    fn a_low_pane_gives_its_rows_to_the_phone() {
        let rows = |rows, hint_rows| {
            let Rows {
                header,
                phone,
                footer,
            } = Rows::new(rows, hint_rows);

            (header, phone, footer)
        };

        assert_eq!(rows(24, 0), (3, 18, 3));
        assert_eq!(rows(36, 1), (3, 29, 4));
        assert_eq!(rows(23, 0), (1, 20, 2));
        assert_eq!(rows(2, 0), (1, 0, 2));

        assert!(Rows::new(9, 0).has_phone());
        assert!(!Rows::new(8, 0).has_phone());
        assert!(!Rows::new(9, 1).has_phone());
    }

    #[test]
    fn an_image_starts_at_its_exact_pixel() {
        let layout = Layout {
            window: (640, 384),
            cell: (8.0, 16.0),
            rows: Rows::new(24, 0),
            hints: Hints::alone(80),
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
