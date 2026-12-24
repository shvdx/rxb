use std::io;

use crate::{
    canvas::{Canvas, Color, Rect},
    errands::Errand,
    skin::Usage,
};

const BAR_HEIGHT: f64 = 2.0;
const BAR_END: f64 = 0.4;
const SLOT_WIDTH: f64 = 2.4;

const LIGHT_SIZE: f64 = 1.7;
const SYMBOL_SIZE: f64 = 0.8;

const BAR_ALPHA: f64 = 0.08;
const LIGHT_ALPHA: f64 = 0.16;

const HOME: Usage = Usage {
    page: 12,
    code: 64,
    is_switch: false,
};
const POWER: Usage = Usage {
    page: 12,
    code: 48,
    is_switch: false,
};

const TOOLS: [(&str, Tool); 4] = [
    ("house", Tool::Button(HOME)),
    ("lock", Tool::Button(POWER)),
    ("camera", Tool::Errand(Errand::Screenshot)),
    ("circle.lefthalf.filled", Tool::Errand(Errand::Appearance)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Button(Usage),
    Errand(Errand),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Toolbar {
    bar: Rect,
    row: f64,
}

impl Toolbar {
    pub fn fit(footer: Rect, row: f64) -> Option<Toolbar> {
        assert!(row > 0.0);

        let width = (TOOLS.len() as f64 * SLOT_WIDTH + 2.0 * BAR_END) * row;
        let height = BAR_HEIGHT * row;

        if width > footer.width || height > footer.height || footer.y < 0.0 {
            return None;
        }

        Some(Toolbar {
            bar: Rect {
                x: (footer.x + (footer.width - width) / 2.0).round(),
                y: (footer.y + (footer.height - height) / 2.0).round(),
                width,
                height,
            },
            row,
        })
    }

    pub fn left(&self) -> f64 {
        self.bar.x
    }

    fn slots(&self) -> impl Iterator<Item = (&'static str, Tool, Rect)> {
        let start = self.bar.x + BAR_END * self.row;
        let width = SLOT_WIDTH * self.row;

        TOOLS
            .into_iter()
            .enumerate()
            .map(move |(index, (symbol, tool))| {
                let slot = Rect {
                    x: start + index as f64 * width,
                    width,
                    ..self.bar
                };

                (symbol, tool, slot)
            })
    }

    pub fn tool_at(&self, x: f64, y: f64) -> Option<Tool> {
        let mut slots = self.slots();

        slots
            .find(|(_, _, slot)| slot.has(x, y))
            .map(|(_, tool, _)| tool)
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        color: Color,
        is_lit: impl Fn(Tool) -> bool,
    ) -> io::Result<()> {
        canvas.pill(self.bar, color, BAR_ALPHA);

        for (symbol, tool, slot) in self.slots() {
            let center = (slot.x + slot.width / 2.0, slot.y + slot.height / 2.0);

            if is_lit(tool) {
                let size = LIGHT_SIZE * self.row;
                let light = Rect {
                    x: center.0 - size / 2.0,
                    y: center.1 - size / 2.0,
                    width: size,
                    height: size,
                };

                canvas.pill(light, color, LIGHT_ALPHA);
            }

            canvas.symbol(symbol, center, SYMBOL_SIZE * self.row, color)?;
        }

        Ok(())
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
        let toolbar = Toolbar::fit(FOOTER, 20.0).unwrap();
        let tool_at = |x| toolbar.tool_at(x, 930.0);

        assert_eq!(toolbar.left(), 396.0);
        assert_eq!(tool_at(403.0), None);
        assert_eq!(tool_at(405.0), Some(Tool::Button(HOME)));
        assert_eq!(tool_at(453.0), Some(Tool::Button(POWER)));
        assert_eq!(tool_at(501.0), Some(Tool::Errand(Errand::Screenshot)));
        assert_eq!(tool_at(595.0), Some(Tool::Errand(Errand::Appearance)));
        assert_eq!(tool_at(597.0), None);

        assert_eq!(toolbar.tool_at(405.0, 909.0), None);
        assert_eq!(toolbar.tool_at(405.0, 951.0), None);
    }

    #[test]
    fn a_small_footer_has_no_toolbar() {
        let narrow = Rect {
            width: 207.0,
            ..FOOTER
        };
        let low = Rect {
            height: 39.0,
            ..FOOTER
        };
        let outside = Rect { y: -1.0, ..FOOTER };

        assert_eq!(Toolbar::fit(narrow, 20.0), None);
        assert_eq!(Toolbar::fit(low, 20.0), None);
        assert_eq!(Toolbar::fit(outside, 20.0), None);
    }

    #[test]
    fn every_symbol_can_be_drawn() {
        let mut canvas = Canvas::new(1000, 960).unwrap();
        let toolbar = Toolbar::fit(FOOTER, 20.0).unwrap();

        toolbar
            .draw(&mut canvas, (255, 255, 255), |_| false)
            .unwrap();

        let alpha = canvas.alpha();
        let bar_alpha = (BAR_ALPHA * 255.0).round() as u8;

        for (symbol, _, slot) in toolbar.slots() {
            let rows = slot.y as usize..(slot.y + slot.height) as usize;
            let columns = slot.x as usize..(slot.x + slot.width) as usize;
            let mut pixels = rows.flat_map(|row| columns.clone().map(move |x| row * 1000 + x));

            assert!(pixels.any(|at| alpha[at] > 2 * bar_alpha), "{symbol}");
        }
    }
}
