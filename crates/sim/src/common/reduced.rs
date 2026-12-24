use crate::common::canvas::Rect;

const SHARE_MIN: f64 = 0.62;
const SHARE_MAX: f64 = 0.66;
const PIXELS_MIN: f64 = 600_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    first_cell: usize,
    cells: usize,

    size: usize,
    first: usize,
    count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reduced {
    columns: Span,
    rows: Span,
    cell: (f64, f64),
}

impl Reduced {
    pub fn new(screen: Rect, cell: (f64, f64), grid: (usize, usize)) -> Option<Reduced> {
        if screen.width * screen.height < PIXELS_MIN {
            return None;
        }

        Some(Reduced {
            columns: span_of(screen.x, screen.width, cell.0, grid.0)?,
            rows: span_of(screen.y, screen.height, cell.1, grid.1)?,
            cell,
        })
    }

    pub fn area(&self) -> Rect {
        Rect {
            x: self.columns.first_cell as f64 * self.cell.0,
            y: self.rows.first_cell as f64 * self.cell.1,
            width: self.columns.cells as f64 * self.cell.0,
            height: self.rows.cells as f64 * self.cell.1,
        }
    }

    pub fn first_cell(&self) -> (usize, usize) {
        (self.columns.first_cell, self.rows.first_cell)
    }

    pub fn cells(&self) -> (usize, usize) {
        (self.columns.cells, self.rows.cells)
    }

    pub fn size(&self) -> (usize, usize) {
        (self.columns.size, self.rows.size)
    }

    pub fn screen_size(&self) -> (usize, usize) {
        (self.columns.count, self.rows.count)
    }

    pub fn pad(&self, colors: &[u8], target: &mut Vec<u8>) {
        let row_bytes = self.columns.count * 3;
        let target_bytes = self.columns.size * 3;
        let left = self.columns.first * 3;

        assert!(colors.len() == row_bytes * self.rows.count);
        assert!(left + row_bytes <= target_bytes);

        target.clear();
        target.resize(target_bytes * self.rows.size, 0);

        let rows = target.chunks_exact_mut(target_bytes).skip(self.rows.first);

        for (target, source) in rows.zip(colors.chunks_exact(row_bytes)) {
            target[left..left + row_bytes].copy_from_slice(source);
        }
    }
}

fn span_of(start: f64, length: f64, cell: f64, cells_max: usize) -> Option<Span> {
    let first_cell = (start / cell).floor() as usize;
    let end_cell = ((start + length) / cell).ceil() as usize;

    let firsts = first_cell.saturating_sub(1)..=first_cell;
    let ends = end_cell..=(end_cell + 1).min(cells_max);

    let areas = firsts.flat_map(|first| ends.clone().map(move |end| (first, end - first)));
    let spans = areas.flat_map(|(first_cell, cells)| {
        let whole = cells as f64 * cell;
        let start = start - first_cell as f64 * cell;
        let sizes = (whole * SHARE_MIN).ceil() as usize..=(whole * SHARE_MAX) as usize;

        sizes.map(move |size| {
            let share = size as f64 / whole;
            let first = (start * share).round();
            let end = ((start + length) * share).round();

            let first_error = (first / share - start).abs();
            let end_error = (end / share - start - length).abs();
            let span = Span {
                first_cell,
                cells,

                size,
                first: first as usize,
                count: (end - first) as usize,
            };

            (first_error.max(end_error), span)
        })
    });

    let best = spans.min_by(|(error, _), (other, _)| error.total_cmp(other))?;

    (best.1.count > 0).then_some(best.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(span: Span, start: f64, length: f64, cell: f64) -> (f64, f64) {
        let share = span.size as f64 / (span.cells as f64 * cell);
        let origin = span.first_cell as f64 * cell;
        let end = (span.first + span.count) as f64 / share + origin;

        (
            (span.first as f64 / share + origin - start).abs(),
            (end - start - length).abs(),
        )
    }

    #[test]
    fn a_reduced_picture_stays_in_place() {
        for cell in [14.0, 16.0, 17.0, 30.0, 33.0, 34.0] {
            for start in (60..200).step_by(7) {
                for length in (700..2400).step_by(61) {
                    let (start, length) = (f64::from(start), f64::from(length));
                    let span = span_of(start, length, cell, 1000).unwrap();
                    let (first, end) = errors(span, start, length, cell);

                    assert!(first <= 0.4, "{first} at {start} {length} {cell}");
                    assert!(end <= 0.4, "{end} at {start} {length} {cell}");
                    assert!(span.first + span.count <= span.size);
                }
            }
        }
    }

    #[test]
    fn a_reduced_picture_stays_inside_the_window() {
        let span = span_of(15.0, 1000.0, 14.0, 73).unwrap();
        assert!(span.first_cell + span.cells <= 73);

        let small = Rect {
            x: 20.0,
            y: 40.0,
            width: 300.0,
            height: 650.0,
        };
        assert_eq!(Reduced::new(small, (14.0, 30.0), (40, 30)), None);
    }

    #[test]
    fn a_reduced_picture_is_padded() {
        let span = |size, first, count| Span {
            first_cell: 0,
            cells: 1,
            size,
            first,
            count,
        };
        let reduced = Reduced {
            columns: span(3, 1, 1),
            rows: span(2, 1, 1),
            cell: (4.0, 3.0),
        };

        let mut expected = [0; 18];
        expected[12..15].copy_from_slice(&[1, 2, 3]);

        let mut target = vec![9; 100];
        reduced.pad(&[1, 2, 3], &mut target);
        assert_eq!(target, expected);
    }
}
