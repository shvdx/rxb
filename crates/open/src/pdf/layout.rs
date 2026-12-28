use std::ops::Range;

use ratatui::layout::{Constraint, Rect};

use super::{
    bands::{band_height, bands_in},
    size::pixels_for,
};
use crate::view::TEXT_COLS_MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pixels {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub from: (u32, u32),
    pub to: Pixels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Width,
    Page,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    page: usize,
    share: f64,
}

#[derive(Debug)]
pub struct Layout {
    pub cell: CellSize,
    pub column: Rect,

    pages: Vec<Sheet>,
    height: u64,
}

#[derive(Debug, Clone, Copy)]
struct Sheet {
    top: u64,
    wish: u32,
    width: u32,
    height: u32,
}

impl Layout {
    pub fn new(sizes: &[(f32, f32)], pane: Rect, cell: CellSize, fit: Fit) -> Layout {
        assert!(cell.width > 0);
        assert!(cell.height > 0);

        let column = match fit {
            Fit::Width => pane.centered_horizontally(Constraint::Max(TEXT_COLS_MAX)),
            Fit::Page => pane,
        };
        let width = u32::from(column.width) * cell.width;
        let height = u32::from(column.height) * cell.height;

        let mut pages = Vec::with_capacity(sizes.len());
        let mut top = 0;

        for &size in sizes {
            let wish = match fit {
                Fit::Width => width,
                Fit::Page => width.min((height as f32 * size.0 / size.1) as u32),
            }
            .max(1);
            let (width, height) = pixels_for(size, wish).unwrap_or((1, 1));

            pages.push(Sheet {
                top,
                wish,
                width: width.into(),
                height: height.into(),
            });
            top += u64::from(height) + u64::from(cell.height);
        }

        Layout {
            cell,
            column,

            pages,
            height: top.saturating_sub(cell.height.into()),
        }
    }

    pub fn width(&self) -> u32 {
        u32::from(self.column.width) * self.cell.width
    }

    pub fn view_height(&self) -> u32 {
        u32::from(self.column.height) * self.cell.height
    }

    pub fn end(&self) -> u64 {
        self.height.saturating_sub(self.view_height().into())
    }

    pub fn count(&self) -> usize {
        self.pages.len()
    }

    pub fn wish(&self, page: usize) -> u32 {
        self.pages[page].wish
    }

    pub fn page_after(&self, at: u64) -> u64 {
        let next = self.pages.partition_point(|page| page.top <= at);

        self.pages.get(next).map_or(self.end(), |page| page.top)
    }

    pub fn page_before(&self, at: u64) -> u64 {
        let next = self.pages.partition_point(|page| page.top < at);

        self.pages[..next].last().map_or(0, |page| page.top)
    }

    pub fn start_of(&self, page: usize) -> Place {
        assert!(page < self.pages.len());

        Place { page, share: 0.0 }
    }

    pub fn pixels(&self, page: usize) -> u64 {
        let Sheet { width, height, .. } = self.pages[page];

        u64::from(width) * u64::from(height)
    }

    pub fn seen(&self, at: u64) -> Range<usize> {
        let end = at + u64::from(self.view_height());

        let first = self
            .pages
            .partition_point(|page| page.top + u64::from(page.height) <= at);
        let last = self.pages.partition_point(|page| page.top < end);

        first..last.max(first)
    }

    pub fn page_at(&self, at: u64) -> usize {
        let middle = at + u64::from(self.view_height() / 2);

        self.pages
            .partition_point(|page| page.top <= middle)
            .saturating_sub(1)
    }

    pub fn place(&self, at: u64) -> Place {
        let page = self
            .pages
            .partition_point(|page| page.top <= at)
            .saturating_sub(1);
        let sheet = self.pages[page];

        Place {
            page,
            share: (at - sheet.top) as f64 / f64::from(sheet.height),
        }
    }

    pub fn at(&self, place: Place) -> u64 {
        let page = place.page.min(self.pages.len() - 1);
        let sheet = self.pages[page];
        let inside = (place.share * f64::from(sheet.height)).round() as u64;

        (sheet.top + inside).min(self.end())
    }

    pub fn part(&self, page: usize, at: u64) -> Option<Part> {
        let sheet = self.pages[page];
        let view = u64::from(self.view_height());

        let top = sheet.top.max(at);
        let bottom = (sheet.top + u64::from(sheet.height)).min(at + view);

        if top >= bottom {
            return None;
        }

        let left = u32::from(self.column.x) * self.cell.width;
        let above = u32::from(self.column.y) * self.cell.height;

        Some(Part {
            from: (0, small(top - sheet.top)),
            to: Pixels {
                x: left + self.width().saturating_sub(sheet.width) / 2,
                y: above + small(top - at),
                width: sheet.width,
                height: small(bottom - top),
            },
        })
    }

    pub fn band_parts(&self, page: usize, at: u64) -> Vec<(u32, Part)> {
        let Some(part) = self.part(page, at) else {
            return Vec::new();
        };

        let Sheet { width, height, .. } = self.pages[page];
        let each = band_height(width, height);

        let first = part.from.1;
        let last = first + part.to.height;

        bands_in(width, height, first..last)
            .map(|band| {
                let start = first.max(band * each);
                let end = last.min((band + 1) * each);

                let band_part = Part {
                    from: (part.from.0, start - band * each),
                    to: Pixels {
                        y: part.to.y + start - first,
                        height: end - start,
                        ..part.to
                    },
                };

                (band, band_part)
            })
            .collect()
    }

    pub fn pixels_of(&self, cells: Rect) -> Pixels {
        Pixels {
            x: u32::from(cells.x) * self.cell.width,
            y: u32::from(cells.y) * self.cell.height,
            width: u32::from(cells.width) * self.cell.width,
            height: u32::from(cells.height) * self.cell.height,
        }
    }
}

impl Part {
    pub fn around(self, hole: Pixels) -> Vec<Part> {
        let Pixels {
            x,
            y,
            width,
            height,
        } = self.to;
        let (right, bottom) = (x + width, y + height);

        let hole_x = hole.x.clamp(x, right)..(hole.x + hole.width).clamp(x, right);
        let hole_y = hole.y.clamp(y, bottom)..(hole.y + hole.height).clamp(y, bottom);

        if hole_x.is_empty() || hole_y.is_empty() {
            return vec![self];
        }

        [
            (x..right, y..hole_y.start),
            (x..hole_x.start, hole_y.clone()),
            (hole_x.end..right, hole_y.clone()),
            (x..right, hole_y.end..bottom),
        ]
        .into_iter()
        .filter(|(across, down)| !across.is_empty() && !down.is_empty())
        .map(|(across, down)| self.cut(across, down))
        .collect()
    }

    fn cut(self, across: Range<u32>, down: Range<u32>) -> Part {
        let (from_x, from_y) = self.from;

        Part {
            from: (
                from_x + across.start - self.to.x,
                from_y + down.start - self.to.y,
            ),
            to: Pixels {
                x: across.start,
                y: down.start,
                width: across.end - across.start,
                height: down.end - down.start,
            },
        }
    }
}

fn small(pixels: u64) -> u32 {
    u32::try_from(pixels).expect("a part is no larger than the pane or a page")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: CellSize = CellSize {
        width: 10,
        height: 20,
    };
    const PANE: Rect = Rect {
        x: 2,
        y: 1,
        width: 50,
        height: 30,
    };

    fn layout() -> Layout {
        Layout::new(
            &[(100.0, 200.0), (100.0, 50.0), (50.0, 100.0)],
            PANE,
            CELL,
            Fit::Width,
        )
    }

    #[test]
    fn pages_are_below_each_other_with_one_row_between() {
        let layout = layout();
        let tops: Vec<u64> = layout.pages.iter().map(|page| page.top).collect();

        assert_eq!((layout.width(), layout.view_height()), (500, 600));
        assert_eq!(tops, [0, 1020, 1290]);
        assert_eq!(layout.end(), 2290 - 600);

        assert_eq!(layout.seen(0), 0..1);
        assert_eq!(layout.seen(1005), 1..3);
        assert_eq!(layout.seen(layout.end()), 2..3);
        assert_eq!(layout.page_at(0), 0);
        assert_eq!(layout.page_at(800), 1);
        assert_eq!(layout.page_at(layout.end()), 2);
    }

    #[test]
    fn only_the_part_in_the_pane_is_placed() {
        let layout = layout();
        let to = |y, height| Pixels {
            x: 20,
            y,
            width: 500,
            height,
        };

        let first = layout.part(0, 7).expect("a part");
        assert_eq!((first.from, first.to), ((0, 7), to(20, 600)));

        let left = layout.part(0, 900).expect("a part");
        assert_eq!((left.from, left.to), ((0, 900), to(20, 100)));

        let next = layout.part(1, 900).expect("a part");
        assert_eq!((next.from, next.to), ((0, 0), to(140, 250)));

        assert_eq!(layout.part(0, 1000), None);
        assert_eq!(layout.part(2, 0), None);
    }

    #[test]
    fn parts_never_leave_the_pane() {
        let layout = layout();
        let pane = layout.pixels_of(PANE);

        for at in 0..=layout.end() {
            for page in layout.seen(at) {
                let part = layout.part(page, at).expect("a seen page has a part");
                let sheet = layout.pages[page];

                assert!(part.to.y >= pane.y);
                assert!(part.to.y + part.to.height <= pane.y + pane.height);
                assert!(part.from.1 + part.to.height <= sheet.height);
            }
        }
    }

    #[test]
    fn bands_cover_the_part_without_gaps() {
        let cell = CellSize {
            width: 17,
            height: 34,
        };
        let layout = Layout::new(
            &[(612.0, 792.0); 3],
            Rect::new(1, 1, 100, 60),
            cell,
            Fit::Width,
        );

        for at in (0..=layout.end()).step_by(7) {
            for page in layout.seen(at) {
                let whole = layout.part(page, at).expect("a part");
                let bands = layout.band_parts(page, at);
                let mut y = whole.to.y;

                for (band, part) in &bands {
                    let each = band_height(whole.to.width, layout.pages[page].height);

                    assert_eq!(part.to.y, y);
                    assert_eq!(
                        band * each + part.from.1,
                        whole.from.1 + part.to.y - whole.to.y
                    );
                    assert!(part.from.1 + part.to.height <= each);

                    y += part.to.height;
                }

                assert_eq!(y, whole.to.y + whole.to.height);
            }
        }
    }

    #[test]
    fn a_popup_leaves_the_parts_around_it() {
        let part = layout().part(0, 100).expect("a part");
        let area = |part: &Part| part.to.width * part.to.height;

        let hole = Pixels {
            x: 100,
            y: 200,
            width: 200,
            height: 100,
        };
        let parts = part.around(hole);
        let left: u32 = parts.iter().map(area).sum();

        assert_eq!(parts.len(), 4);
        assert_eq!(left, area(&part) - 200 * 100);

        for each in &parts {
            assert_eq!(each.to.x - each.from.0, part.to.x);
            assert_eq!(each.from.1 as i64 - each.to.y as i64, 100 - 20);
            assert_eq!(each.around(hole), [*each]);
        }

        let all = Pixels {
            x: 0,
            y: 0,
            width: 5000,
            height: 5000,
        };
        assert_eq!(part.around(all), []);
        assert_eq!(part.around(Pixels { width: 0, ..hole }), [part]);
    }

    #[test]
    fn another_width_keeps_the_place() {
        let wide = layout();
        let narrow = Layout::new(
            &[(100.0, 200.0), (100.0, 50.0), (50.0, 100.0)],
            Rect {
                width: 23,
                height: 5,
                ..PANE
            },
            CELL,
            Fit::Width,
        );

        for at in [0, 500, 1020, 1100] {
            let there = narrow.at(wide.place(at));
            let back = wide.at(narrow.place(there));

            assert!(back.abs_diff(at) <= 3, "{at} => {there} => {back}");
        }

        let fewer = Layout::new(&[(1.0, 1.0)], PANE, CELL, Fit::Width);
        assert_eq!(fewer.at(wide.place(wide.end())), fewer.end());
    }

    #[test]
    fn a_whole_page_fits_the_pane() {
        let sizes = [(100.0, 200.0), (300.0, 100.0), (1.0, 90_000.0)];
        let layout = Layout::new(&sizes, PANE, CELL, Fit::Page);
        let sides: Vec<(u32, u32)> = layout
            .pages
            .iter()
            .map(|page| (page.width, page.height))
            .collect();

        assert_eq!(sides[..2], [(300, 600), (500, 167)]);
        assert_eq!(layout.wish(0), 300);

        let first = layout.part(0, 0).expect("a part");
        assert_eq!((first.to.x, first.to.y, first.to.height), (120, 20, 600));
    }

    #[test]
    fn the_next_and_the_last_page_start_at_the_top() {
        let layout = layout();

        assert_eq!(layout.page_after(0), 1020);
        assert_eq!(layout.page_after(1019), 1020);
        assert_eq!(layout.page_after(1020), 1290);
        assert_eq!(layout.page_after(1290), layout.end());

        assert_eq!(layout.page_before(1290), 1020);
        assert_eq!(layout.page_before(1021), 1020);
        assert_eq!(layout.page_before(1020), 0);
        assert_eq!(layout.page_before(0), 0);
    }

    #[test]
    fn no_room_is_no_problem() {
        for (width, height) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let pane = Rect {
                width,
                height,
                ..PANE
            };
            let layout = Layout::new(&[(9.0, 9.0), (1.0, 90_000.0)], pane, CELL, Fit::Width);

            for at in [0, layout.end()] {
                let parts = layout.seen(at).filter_map(|page| layout.part(page, at));

                assert!(parts.count() <= 2);
                assert!(layout.page_at(at) < 2);
            }
        }
    }
}
