use ratatui::text::{Line, Span};

const ADDRESS_COLS_MIN: usize = 8;
const GROUP: usize = 8;
const WIDTHS: [usize; 3] = [16, 8, 4];

const NO_LETTER: &str = "·";
const GAP: &str = "  ";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub per_row: usize,
    address_cols: usize,
}

impl Grid {
    pub fn new(byte_count: u64, cols: usize) -> Grid {
        let last = byte_count.saturating_sub(1);
        let address_cols = format!("{last:x}").len().max(ADDRESS_COLS_MIN);

        let grid = |per_row| Grid {
            per_row,
            address_cols,
        };
        let narrowest = grid(WIDTHS[WIDTHS.len() - 1]);

        WIDTHS
            .map(grid)
            .into_iter()
            .find(|grid| grid.cols() <= cols)
            .unwrap_or(narrowest)
    }

    fn cols(self) -> usize {
        self.address_cols + GAP.len() + self.byte_cols() + GAP.len() + self.per_row
    }

    fn byte_cols(self) -> usize {
        let gaps_in_groups = self.per_row - 1;
        let gaps_of_groups = (self.per_row - 1) / GROUP;

        self.per_row * 2 + gaps_in_groups + gaps_of_groups
    }

    pub fn line(self, start: u64, bytes: &[u8]) -> Line<'static> {
        assert!(!bytes.is_empty());
        assert!(bytes.len() <= self.per_row);

        let cols = self.address_cols;
        let address = Span::styled(format!("{start:0cols$x}{GAP}"), theme::muted());

        let numbers = bytes
            .iter()
            .enumerate()
            .map(|(nth, &byte)| number(nth, byte));
        let used = Grid {
            per_row: bytes.len(),
            ..self
        };
        let blank = self.byte_cols() - used.byte_cols() + GAP.len();

        let mut spans = vec![address];
        spans.extend(numbers);
        spans.push(Span::raw(" ".repeat(blank)));
        spans.extend(bytes.iter().map(|&byte| letter(byte)));

        Line::from(spans)
    }
}

fn number(nth: usize, byte: u8) -> Span<'static> {
    let gap = if nth == 0 {
        ""
    } else if nth.is_multiple_of(GROUP) {
        GAP
    } else {
        " "
    };
    let number = format!("{gap}{byte:02x}");

    if byte == 0 {
        Span::styled(number, theme::muted())
    } else {
        Span::raw(number)
    }
}

fn letter(byte: u8) -> Span<'static> {
    if byte == b' ' || byte.is_ascii_graphic() {
        Span::raw(char::from(byte).to_string())
    } else {
        Span::styled(NO_LETTER, theme::muted())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_shows_the_address_the_bytes_and_their_letters() {
        let grid = Grid::new(4096, 76);
        let row = |start, bytes: &[u8]| grid.line(start, bytes).to_string();

        assert_eq!(
            row(16, b"SQLite format 3\0"),
            "00000010  53 51 4c 69 74 65 20 66  6f 72 6d 61 74 20 33 00  SQLite format 3·"
        );
        assert_eq!(
            row(0, b"\x1b[31m\xff"),
            format!("00000000  1b 5b 33 31 6d ff{}·[31m·", " ".repeat(33))
        );
        assert_eq!(row(0, &[b'a'; 9]).len(), row(0, &[b'a'; 16]).len() - 7);
    }

    #[test]
    fn narrow_panes_show_fewer_bytes() {
        let per_row = |cols| Grid::new(100, cols).per_row;

        assert_eq!([200, 76, 75, 43, 42, 1].map(per_row), [16, 16, 8, 8, 4, 4]);

        for cols in [76, 43, 27] {
            let grid = Grid::new(100, cols);
            let line = grid.line(0, &vec![7; grid.per_row]);

            assert_eq!(line.width(), cols);
        }
    }

    #[test]
    fn a_long_address_has_room() {
        let grid = Grid::new(1 << 40, 100);
        let line = grid.line((1 << 40) - 16, &[0; 16]).to_string();

        assert!(line.starts_with("fffffffff0  00 "), "{line}");
        assert_eq!(grid.cols(), 78);
    }
}
