use std::{fs::File, io};

use crate::common::{screen::system::window_size, shape::Size};

const CELLS_SHARE_MIN: f64 = 0.75;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub columns: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

impl Grid {
    pub fn read(terminal: &File) -> io::Result<Grid> {
        let window = window_size(terminal)?;

        Ok(Grid {
            columns: window.columns,
            rows: window.rows,
            width: window.width,
            height: window.height,
        })
    }

    pub fn cells(&self) -> (usize, usize) {
        (self.columns.into(), self.rows.into())
    }

    pub fn cell(&self, told: Option<(f64, f64)>) -> (f64, f64) {
        let (columns, rows) = (f64::from(self.columns), f64::from(self.rows));
        let (width, height) = (f64::from(self.width), f64::from(self.height));

        let fits = |count: f64, size: f64, whole: f64| {
            let covered = count * size;

            covered <= whole && covered >= whole * CELLS_SHARE_MIN
        };

        match told {
            Some(cell) if fits(columns, cell.0, width) && fits(rows, cell.1, height) => cell,
            _ => (width / columns, height / rows),
        }
    }

    pub fn size(&self, cell: (f64, f64)) -> Size {
        let width = f64::from(self.columns) * cell.0;
        let height = f64::from(self.rows) * cell.1;

        (width.round() as usize, height.round() as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_left_of_a_cell_is_not_part_of_the_cells() {
        let grid = Grid {
            columns: 102,
            rows: 73,
            width: 1644,
            height: 2422,
        };

        assert_eq!(grid.cell(Some((16.0, 33.0))), (16.0, 33.0));
        assert_eq!(grid.size((16.0, 33.0)), (1632, 2409));

        let divided = (1644.0 / 102.0, 2422.0 / 73.0);
        assert_eq!(grid.cell(None), divided);
        assert_eq!(grid.cell(Some((8.0, 16.0))), divided);
        assert_eq!(grid.cell(Some((17.0, 33.0))), divided);
        assert_eq!(grid.size(divided), (1644, 2422));

        let padded = Grid {
            columns: 30,
            rows: 20,
            width: 503,
            height: 700,
        };
        assert_eq!(padded.cell(Some((16.0, 35.0))), (16.0, 35.0));
    }
}
