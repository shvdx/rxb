use std::sync::{Arc, OnceLock};

use ratatui::text::Span;

use crate::{
    img::{kitty::SIDE_CELLS_MAX, web::is_address},
    link::Target,
    view::TEXT_COLS_MAX,
};

const PX_PER_COL: u32 = 8;
const SHRINK_MIN: f64 = 0.8;
const CELLS_SHRINK_MIN: f64 = 0.5;
const SECOND_ROW_MIN: f64 = 1.5;

#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub dark: Arc<Source>,
    pub light: Arc<Source>,

    pub label: String,
    pub link: Option<Arc<Target>>,
    pub width: Option<Width>,
    pub caption: Vec<Span<'static>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub address: Address,
    pub found: OnceLock<Found>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Address {
    File(String),
    Web(String),
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Picture {
        size: (u32, u32),
        fetched: Option<Vec<u8>>,
    },
    Nothing,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Width {
    Pixels(u32),
    Percent(u32),
    AtHeight(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Room {
    pub cols: usize,
    pub wide_cols: usize,
    pub rows: usize,
    pub cell_ratio: f64,
}

impl Picture {
    pub fn new(dark: Address, light: Address, label: String) -> Picture {
        let source = |address| {
            Arc::new(Source {
                address,
                found: OnceLock::new(),
            })
        };

        let is_one = dark == light;
        let dark = source(dark);

        Picture {
            light: if is_one {
                Arc::clone(&dark)
            } else {
                source(light)
            },
            dark,

            label,
            link: None,
            width: None,
            caption: Vec::new(),
        }
    }

    pub fn is_known(&self) -> bool {
        self.dark.address != Address::Unknown && self.light.address != Address::Unknown
    }

    pub fn source(&self, is_light: bool) -> &Arc<Source> {
        if is_light { &self.light } else { &self.dark }
    }
}

impl Width {
    pub fn read(text: &str) -> Option<Width> {
        let text = text.trim();

        if let Some(percent) = text.strip_suffix('%') {
            return percent.trim().parse().ok().map(Width::Percent);
        }

        pixels(text).map(Width::Pixels)
    }

    pub fn at_height(text: &str) -> Option<Width> {
        pixels(text).map(Width::AtHeight)
    }

    fn cols(self, room: usize, (width, height): (u32, u32)) -> usize {
        match self {
            Width::Pixels(pixels) => pixels.div_ceil(PX_PER_COL) as usize,
            Width::Percent(percent) => room * percent.min(100) as usize / 100,
            Width::AtHeight(pixels) => {
                let pixels = u64::from(pixels) * u64::from(width) / u64::from(height);

                pixels.div_ceil(PX_PER_COL.into()) as usize
            }
        }
    }

    pub fn zoom(self, size: (u32, u32)) -> f32 {
        let pixels = self.cols(TEXT_COLS_MAX.into(), size) as f32 * PX_PER_COL as f32;

        pixels / size.0 as f32
    }
}

fn pixels(text: &str) -> Option<u32> {
    let text = text.trim();

    text.strip_suffix("px").unwrap_or(text).trim().parse().ok()
}

impl Room {
    pub fn fit(self, (width, height): (u32, u32), wish: Option<Width>) -> (u16, u16) {
        assert!(width > 0);
        assert!(height > 0);
        assert!(self.cell_ratio > 0.0);

        let cols_max = self.cols.min(SIDE_CELLS_MAX) as f64;
        let rows_max = self.rows.min(SIDE_CELLS_MAX) as f64;

        let wish = wish.unwrap_or(Width::Pixels(width));
        let wish = wish.cols(self.cols, (width, height));
        let rows_per_col = f64::from(height) / f64::from(width) * self.cell_ratio;

        let cols = (wish as f64).min(cols_max).min(rows_max / rows_per_col);
        let rows = cols * rows_per_col;

        let cols = if rows < SECOND_ROW_MIN {
            cols.min(1.0 / rows_per_col)
        } else {
            cols
        };

        let cells = |count: f64, max: f64| count.round().min(max).max(1.0) as u16;

        (cells(cols, cols_max), cells(rows, rows_max))
    }

    pub fn fit_diagram(self, (width, height): (u32, u32)) -> Option<(u16, u16)> {
        let cols = f64::from(width) / f64::from(PX_PER_COL);
        let rows = cols * f64::from(height) / f64::from(width) * self.cell_ratio;

        if cols.max(rows) * CELLS_SHRINK_MIN > SIDE_CELLS_MAX as f64 {
            return None;
        }

        let room_cols = if cols <= self.cols as f64 {
            self.cols
        } else {
            self.wide_cols
        };

        let shrink = (room_cols as f64 / cols)
            .min(self.rows as f64 / rows)
            .clamp(SHRINK_MIN, 1.0);

        let wish = if shrink < 1.0 {
            (cols * shrink).floor() as u32 * PX_PER_COL
        } else {
            width
        };
        let room = Room {
            cols: SIDE_CELLS_MAX,
            rows: SIDE_CELLS_MAX,
            ..self
        };

        Some(room.fit((width, height), Some(Width::Pixels(wish))))
    }
}

pub fn address_of(source: &str) -> Address {
    let path = source.split(['?', '#']).next().unwrap_or_default();

    if path.is_empty() || source.starts_with("data:") {
        return Address::Unknown;
    }

    if let Some(address) = source
        .strip_prefix("http:")
        .unwrap_or(source)
        .strip_prefix("//")
    {
        return web_address(format!("https://{address}"));
    }

    if source.contains("://") {
        return web_address(source.to_owned());
    }

    Address::File(without_percents(path))
}

fn web_address(address: String) -> Address {
    if is_address(&address) {
        Address::Web(address)
    } else {
        Address::Unknown
    }
}

pub fn without_percents(path: &str) -> String {
    let mut out = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();

    while let Some((&byte, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .filter(|code| byte == b'%' && code.iter().all(u8::is_ascii_hexdigit))
            .and_then(|code| str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());

        out.push(code.unwrap_or(byte));
        rest = if code.is_some() { &after[2..] } else { after };
    }

    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        cols: 100,
        wide_cols: 200,
        rows: 40,
        cell_ratio: 0.5,
    };

    #[test]
    fn pictures_fit_the_room_and_keep_their_shape() {
        assert_eq!(ROOM.fit((2268, 1287), None), (100, 28));
        assert_eq!(ROOM.fit((960, 1242), None), (62, 40));
        assert_eq!(ROOM.fit((960, 1242), Some(Width::Pixels(333))), (42, 27));
        assert_eq!(ROOM.fit((2268, 1287), Some(Width::Percent(49))), (49, 14));
        assert_eq!(ROOM.fit((16, 16), None), (2, 1));
        assert_eq!(ROOM.fit((512, 256), Some(Width::AtHeight(32))), (8, 2));
    }

    #[test]
    fn a_badge_is_one_row_high_and_has_no_room_beside_it() {
        assert_eq!(ROOM.fit((90, 20), None), (9, 1));
        assert_eq!(ROOM.fit((90, 28), None), (12, 2));
        assert_eq!(ROOM.fit((90, 12), None), (12, 1));
    }

    #[test]
    fn odd_pictures_have_at_least_one_cell() {
        assert_eq!(ROOM.fit((100_000, 1), None), (100, 1));
        assert_eq!(ROOM.fit((1, 100_000), None), (1, 40));
        assert_eq!(ROOM.fit((9, 9), Some(Width::Pixels(0))), (1, 1));

        let large = Room {
            cols: 900,
            wide_cols: 900,
            rows: 900,
            cell_ratio: 0.5,
        };
        assert_eq!(large.fit((90_000, 90_000), None), (297, 149));
    }

    #[test]
    fn diagrams_fit_the_pane_as_long_as_they_stay_readable() {
        assert_eq!(ROOM.fit_diagram((400, 160)), Some((50, 10)));
        assert_eq!(ROOM.fit_diagram((1200, 400)), Some((150, 25)));

        assert_eq!(ROOM.fit_diagram((2000, 400)), Some((200, 20)));
        assert_eq!(ROOM.fit_diagram((1600, 800)), Some((160, 40)));
        assert_eq!(ROOM.fit_diagram((1600, 1700)), Some((160, 85)));

        assert_eq!(ROOM.fit_diagram((800, 2000)), Some((80, 100)));
        assert_eq!(ROOM.fit_diagram((2200, 400)), Some((220, 20)));
        assert_eq!(ROOM.fit_diagram((4000, 1600)), Some((297, 59)));

        assert_eq!(ROOM.fit_diagram((5000, 100)), None);
        assert_eq!(ROOM.fit_diagram((100, 10_000)), None);
    }

    #[test]
    fn widths_are_pixels_or_percent() {
        assert_eq!(Width::read("333"), Some(Width::Pixels(333)));
        assert_eq!(Width::read(" 20px "), Some(Width::Pixels(20)));
        assert_eq!(Width::read("49%"), Some(Width::Percent(49)));
        assert_eq!(Width::read("auto"), None);
        assert_eq!(Width::read("-3"), None);
        assert_eq!(Width::at_height("20px"), Some(Width::AtHeight(20)));
        assert_eq!(Width::at_height("50%"), None);
    }

    #[test]
    fn files_and_https_addresses_can_be_pictures() {
        let file = |name: &str| Address::File(name.to_owned());

        assert_eq!(address_of("a/b%20c.png?raw=true"), file("a/b c.png"));
        assert_eq!(address_of("100%.png"), file("100%.png"));
        assert_eq!(address_of("%C3%A9%2.png"), file("é%2.png"));

        let web = "https://a.b/c%20d.png?raw=true";
        assert_eq!(address_of(web), Address::Web(web.to_owned()));

        let safe = Address::Web("https://a.b/c.png".to_owned());
        assert_eq!(address_of("http://a.b/c.png"), safe);
        assert_eq!(address_of("//a.b/c.png"), safe);

        for source in ["", "#a", "ftp://a.b/c.png", "http://", "data:image/png,a"] {
            assert_eq!(address_of(source), Address::Unknown);
        }
    }
}
