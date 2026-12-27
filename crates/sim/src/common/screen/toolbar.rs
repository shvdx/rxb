use crate::common::{
    button::Usage,
    screen::{
        canvas::{Canvas, Color},
        errands::Errand,
        picture::Picture,
    },
    shape::Rect,
};

const BAR_HEIGHT: f64 = 2.0;
const BAR_CORNER: f64 = 0.6;
const BAR_END: f64 = 0.5;
const SLOT_WIDTH: f64 = 2.7;

const LIGHT_SIZE: f64 = 1.6;
const LIGHT_CORNER: f64 = 0.4;

const BAR_ALPHA: f64 = 0.08;
const LIGHT_ALPHA: f64 = 0.16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Button(Usage),
    Errand(Errand),
}

pub struct Item {
    pub tool: Tool,
    pub icon: Picture,
    pub icon_row: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Toolbar {
    count: usize,
    bar: Rect,
    row: f64,
}

impl Toolbar {
    pub fn fit(count: usize, footer: Rect, row: f64) -> Option<Toolbar> {
        assert!(row > 0.0);

        let width = (count as f64 * SLOT_WIDTH + 2.0 * BAR_END) * row;
        let height = BAR_HEIGHT * row;

        if width > footer.width || height > footer.height || footer.y < 0.0 {
            return None;
        }

        Some(Toolbar {
            count,
            bar: Rect {
                x: (footer.x + (footer.width - width) / 2.0).round(),
                y: (footer.y + (footer.height - height) / 2.0).round(),
                width,
                height,
            },
            row,
        })
    }

    pub fn lowered(self, by: f64) -> Toolbar {
        Toolbar {
            bar: Rect {
                y: (self.bar.y + by).round(),
                ..self.bar
            },
            ..self
        }
    }

    pub fn left(&self) -> f64 {
        self.bar.x
    }

    fn slots(&self) -> impl Iterator<Item = Rect> {
        let start = self.bar.x + BAR_END * self.row;
        let width = SLOT_WIDTH * self.row;

        (0..self.count).map(move |index| Rect {
            x: start + index as f64 * width,
            width,
            ..self.bar
        })
    }

    pub fn index_at(&self, x: f64, y: f64) -> Option<usize> {
        self.slots().position(|slot| slot.has(x, y))
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        items: &[Item],
        color: Color,
        is_lit: impl Fn(Tool) -> bool,
    ) {
        assert!(items.len() == self.count);

        canvas.rounded(self.bar, BAR_CORNER * self.row, color, BAR_ALPHA);

        for (item, slot) in items.iter().zip(self.slots()) {
            if is_lit(item.tool) {
                let size = LIGHT_SIZE * self.row;
                let light = middle_of(slot, (size, size));

                canvas.rounded(light, LIGHT_CORNER * self.row, color, LIGHT_ALPHA);
            }

            let scale = self.row / item.icon_row;
            let (width, height) = item.icon.size;
            let size = (width as f64 * scale, height as f64 * scale);
            let place = middle_of(slot, size);

            canvas.tinted(&item.icon, place, color);
        }
    }
}

fn middle_of(slot: Rect, (width, height): (f64, f64)) -> Rect {
    Rect {
        x: slot.x + (slot.width - width) / 2.0,
        y: slot.y + (slot.height - height) / 2.0,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOOTER: Rect = Rect {
        x: 0.0,
        y: 900.0,
        width: 1000.0,
        height: 60.0,
    };

    #[test]
    fn a_click_finds_its_tool() {
        let toolbar = Toolbar::fit(5, FOOTER, 20.0).unwrap();
        let index_at = |x| toolbar.index_at(x, 930.0);

        assert_eq!(toolbar.left(), 355.0);
        assert_eq!(index_at(364.0), None);
        assert_eq!(index_at(366.0), Some(0));
        assert_eq!(index_at(420.0), Some(1));
        assert_eq!(index_at(634.0), Some(4));
        assert_eq!(index_at(636.0), None);

        assert_eq!(toolbar.index_at(405.0, 909.0), None);
        assert_eq!(toolbar.index_at(405.0, 951.0), None);
    }

    #[test]
    fn a_small_footer_has_no_toolbar() {
        let narrow = Rect {
            width: 289.0,
            ..FOOTER
        };
        let low = Rect {
            height: 39.0,
            ..FOOTER
        };
        let outside = Rect { y: -1.0, ..FOOTER };

        assert_eq!(Toolbar::fit(5, narrow, 20.0), None);
        assert_eq!(Toolbar::fit(5, low, 20.0), None);
        assert_eq!(Toolbar::fit(5, outside, 20.0), None);
    }
}
