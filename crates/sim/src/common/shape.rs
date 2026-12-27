pub type Size = (usize, usize);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn has(&self, x: f64, y: f64) -> bool {
        let is_across = x >= self.x && x < self.x + self.width;
        let is_down = y >= self.y && y < self.y + self.height;

        is_across && is_down
    }

    pub fn grown(self, by: f64) -> Rect {
        Rect {
            x: self.x - by,
            y: self.y - by,
            width: self.width + 2.0 * by,
            height: self.height + 2.0 * by,
        }
    }
}

pub fn whole((width, height): (f64, f64)) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    }
}

pub fn pixels((width, height): (f64, f64)) -> Size {
    (width.round() as usize, height.round() as usize)
}
