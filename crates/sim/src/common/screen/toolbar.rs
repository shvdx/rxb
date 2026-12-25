use std::io;

use crate::common::{
    button::{BACK, HOME, POWER, Usage},
    device::Platform,
    screen::{
        canvas::{Canvas, Color},
        errands::Errand,
    },
    shape::Rect,
};

const BAR_HEIGHT: f64 = 2.0;
const BAR_CORNER: f64 = 0.6;
const BAR_END: f64 = 0.5;
const SLOT_WIDTH: f64 = 2.7;

const LIGHT_SIZE: f64 = 1.6;
const LIGHT_CORNER: f64 = 0.4;
const SYMBOL_SIZE: f64 = 1.0;

const BAR_ALPHA: f64 = 0.08;
const LIGHT_ALPHA: f64 = 0.16;

const TOOLS: [(&str, Tool); 6] = [
    ("chevron.left", Tool::Button(BACK)),
    ("house", Tool::Button(HOME)),
    ("lock", Tool::Button(POWER)),
    ("camera", Tool::Errand(Errand::Screenshot)),
    ("rotate.right", Tool::Errand(Errand::Rotation)),
    ("circle.lefthalf.filled", Tool::Errand(Errand::Appearance)),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Button(Usage),
    Errand(Errand),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Toolbar {
    tools: &'static [(&'static str, Tool)],
    bar: Rect,
    row: f64,
}

impl Toolbar {
    pub fn fit(platform: Platform, footer: Rect, row: f64) -> Option<Toolbar> {
        assert!(row > 0.0);

        let tools = match platform {
            Platform::Ios => &TOOLS[1..],
            Platform::Android => &TOOLS,
        };
        let width = (tools.len() as f64 * SLOT_WIDTH + 2.0 * BAR_END) * row;
        let height = BAR_HEIGHT * row;

        if width > footer.width || height > footer.height || footer.y < 0.0 {
            return None;
        }

        Some(Toolbar {
            tools,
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

    fn slots(&self) -> impl Iterator<Item = (&'static str, Tool, Rect)> {
        let start = self.bar.x + BAR_END * self.row;
        let width = SLOT_WIDTH * self.row;

        self.tools
            .iter()
            .enumerate()
            .map(move |(index, &(symbol, tool))| {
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
        canvas.rounded(self.bar, BAR_CORNER * self.row, color, BAR_ALPHA);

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

                canvas.rounded(light, LIGHT_CORNER * self.row, color, LIGHT_ALPHA);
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
        let toolbar = Toolbar::fit(Platform::Ios, FOOTER, 20.0).unwrap();
        let tool_at = |x| toolbar.tool_at(x, 930.0);

        assert_eq!(toolbar.left(), 355.0);
        assert_eq!(tool_at(364.0), None);
        assert_eq!(tool_at(366.0), Some(Tool::Button(HOME)));
        assert_eq!(tool_at(420.0), Some(Tool::Button(POWER)));
        assert_eq!(tool_at(474.0), Some(Tool::Errand(Errand::Screenshot)));
        assert_eq!(tool_at(528.0), Some(Tool::Errand(Errand::Rotation)));
        assert_eq!(tool_at(634.0), Some(Tool::Errand(Errand::Appearance)));
        assert_eq!(tool_at(636.0), None);

        assert_eq!(toolbar.tool_at(405.0, 909.0), None);
        assert_eq!(toolbar.tool_at(405.0, 951.0), None);
    }

    #[test]
    fn only_android_has_a_back_button() {
        let toolbar = Toolbar::fit(Platform::Android, FOOTER, 20.0).unwrap();
        let tool_at = |x| toolbar.tool_at(x, 930.0);

        assert_eq!(toolbar.left(), 328.0);
        assert_eq!(tool_at(339.0), Some(Tool::Button(BACK)));
        assert_eq!(tool_at(393.0), Some(Tool::Button(HOME)));
        assert_eq!(tool_at(661.0), Some(Tool::Errand(Errand::Appearance)));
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

        assert_eq!(Toolbar::fit(Platform::Ios, narrow, 20.0), None);
        assert_eq!(Toolbar::fit(Platform::Ios, low, 20.0), None);
        assert_eq!(Toolbar::fit(Platform::Ios, outside, 20.0), None);
    }

    #[test]
    fn every_symbol_can_be_drawn() {
        let mut canvas = Canvas::new(1000, 960).unwrap();
        let toolbar = Toolbar::fit(Platform::Android, FOOTER, 20.0).unwrap();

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
