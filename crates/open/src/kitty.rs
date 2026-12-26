use std::{num::NonZeroU16, ops::Range, sync::OnceLock};

use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::{Position, Rect},
    style::Color,
};

pub const SIDE_CELLS_MAX: usize = 297;

const PLACEHOLDER: char = '\u{10eeee}';
const CHUNK_SIZE: usize = 4096;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const POSITIONS: [(u32, u32); 86] = [
    (0x0305, 0x0305),
    (0x030d, 0x030e),
    (0x0310, 0x0310),
    (0x0312, 0x0312),
    (0x033d, 0x033f),
    (0x0346, 0x0346),
    (0x034a, 0x034c),
    (0x0350, 0x0352),
    (0x0357, 0x0357),
    (0x035b, 0x035b),
    (0x0363, 0x036f),
    (0x0483, 0x0487),
    (0x0592, 0x0595),
    (0x0597, 0x0599),
    (0x059c, 0x05a1),
    (0x05a8, 0x05a9),
    (0x05ab, 0x05ac),
    (0x05af, 0x05af),
    (0x05c4, 0x05c4),
    (0x0610, 0x0617),
    (0x0657, 0x065b),
    (0x065d, 0x065e),
    (0x06d6, 0x06dc),
    (0x06df, 0x06e2),
    (0x06e4, 0x06e4),
    (0x06e7, 0x06e8),
    (0x06eb, 0x06ec),
    (0x0730, 0x0730),
    (0x0732, 0x0733),
    (0x0735, 0x0736),
    (0x073a, 0x073a),
    (0x073d, 0x073d),
    (0x073f, 0x0741),
    (0x0743, 0x0743),
    (0x0745, 0x0745),
    (0x0747, 0x0747),
    (0x0749, 0x074a),
    (0x07eb, 0x07f1),
    (0x07f3, 0x07f3),
    (0x0816, 0x0819),
    (0x081b, 0x0823),
    (0x0825, 0x0827),
    (0x0829, 0x082d),
    (0x0951, 0x0951),
    (0x0953, 0x0954),
    (0x0f82, 0x0f83),
    (0x0f86, 0x0f87),
    (0x135d, 0x135f),
    (0x17dd, 0x17dd),
    (0x193a, 0x193a),
    (0x1a17, 0x1a17),
    (0x1a75, 0x1a7c),
    (0x1b6b, 0x1b6b),
    (0x1b6d, 0x1b73),
    (0x1cd0, 0x1cd2),
    (0x1cda, 0x1cdb),
    (0x1ce0, 0x1ce0),
    (0x1dc0, 0x1dc1),
    (0x1dc3, 0x1dc9),
    (0x1dcb, 0x1dcc),
    (0x1dd1, 0x1de6),
    (0x1dfe, 0x1dfe),
    (0x20d0, 0x20d1),
    (0x20d4, 0x20d7),
    (0x20db, 0x20dc),
    (0x20e1, 0x20e1),
    (0x20e7, 0x20e7),
    (0x20e9, 0x20e9),
    (0x20f0, 0x20f0),
    (0x2cef, 0x2cf1),
    (0x2de0, 0x2dff),
    (0xa66f, 0xa66f),
    (0xa67c, 0xa67d),
    (0xa6f0, 0xa6f1),
    (0xa8e0, 0xa8f1),
    (0xaab0, 0xaab0),
    (0xaab2, 0xaab3),
    (0xaab7, 0xaab8),
    (0xaabe, 0xaabf),
    (0xaac1, 0xaac1),
    (0xfe20, 0xfe26),
    (0x10a0f, 0x10a0f),
    (0x10a38, 0x10a38),
    (0x1d185, 0x1d189),
    (0x1d1aa, 0x1d1ad),
    (0x1d242, 0x1d244),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub id: u32,
    pub cols: u16,
    pub rows: u16,
}

impl Shown {
    pub fn place_command(self) -> String {
        let Shown { id, cols, rows } = self;

        format!("\x1b_Ga=p,U=1,i={id},p=1,c={cols},r={rows},q=2\x1b\\")
    }

    fn color(self) -> Color {
        let [_, red, green, blue] = self.id.to_be_bytes();

        Color::Rgb(red, green, blue)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cells {
    pub shown: Shown,
    pub row: usize,
    pub cols: Range<usize>,
    pub at: usize,
}

impl Cells {
    pub fn end(&self) -> usize {
        self.at + self.cols.len()
    }

    pub fn cut(&self, seen: &Range<usize>) -> Option<Cells> {
        let start = self.at.max(seen.start);
        let end = self.end().min(seen.end);

        (start < end).then(|| Cells {
            cols: self.cols.start + start - self.at..self.cols.start + end - self.at,
            at: start - seen.start,
            ..self.clone()
        })
    }

    pub fn draw(&self, buffer: &mut Buffer, left: u16, y: u16, covered: Rect) {
        assert!(self.cols.end <= SIDE_CELLS_MAX);
        assert!(self.row < SIDE_CELLS_MAX);

        let letters = position_letters();
        let mut is_run = false;

        for (x, col) in (usize::from(left) + self.at..).zip(self.cols.clone()) {
            let x = u16::try_from(x).unwrap_or(u16::MAX);
            let is_free = !covered.contains(Position { x, y });

            if let Some(cell) = buffer.cell_mut((x, y)).filter(|_| is_free) {
                cell.reset();
                cell.set_char(PLACEHOLDER)
                    .set_fg(self.shown.color())
                    .set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));

                if !is_run {
                    let position = [PLACEHOLDER, letters[self.row], letters[col]];
                    cell.set_symbol(&String::from_iter(position));
                }
            }

            is_run = is_free;
        }
    }
}

fn position_letters() -> &'static [char] {
    static LETTERS: OnceLock<Vec<char>> = OnceLock::new();

    LETTERS.get_or_init(|| {
        POSITIONS
            .iter()
            .flat_map(|&(first, last)| first..=last)
            .filter_map(char::from_u32)
            .collect()
    })
}

pub fn send_command(id: u32, png: &[u8]) -> String {
    let data = base64(png);
    let count = data.len().div_ceil(CHUNK_SIZE);
    let mut out = String::with_capacity(data.len() + 64 * count);

    for (nth, start) in (0..data.len()).step_by(CHUNK_SIZE).enumerate() {
        let part = &data[start..data.len().min(start + CHUNK_SIZE)];
        let more = u8::from(nth + 1 < count);

        if nth == 0 {
            out.push_str(&format!(
                "\x1b_Ga=t,f=100,t=d,i={id},q=2,m={more};{part}\x1b\\"
            ));
        } else {
            out.push_str(&format!("\x1b_Gq=2,m={more};{part}\x1b\\"));
        }
    }

    out
}

pub fn delete_command(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for group in bytes.chunks(3) {
        let byte = |index: usize| u32::from(group.get(index).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);

        for index in 0..4 {
            let letter = BASE64[(bits >> (18 - 6 * index) & 63) as usize];
            let is_used = index <= group.len();

            out.push(if is_used { char::from(letter) } else { '=' });
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(id: u32, at: usize) -> Cells {
        Cells {
            shown: Shown {
                id,
                cols: 4,
                rows: 2,
            },
            row: 1,
            cols: 0..4,
            at,
        }
    }

    #[test]
    fn only_the_first_cell_of_a_run_names_its_position() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 10, 1));
        let covered = Rect::new(2, 0, 1, 1);

        cells(0x01_02_03, 0).draw(&mut buffer, 1, 0, covered);
        cells(2, 4).draw(&mut buffer, 1, 0, covered);
        cells(3, 8).draw(&mut buffer, 1, 0, covered);

        let symbols: Vec<&str> = buffer.content.iter().map(|cell| cell.symbol()).collect();
        let first = "\u{10eeee}\u{30d}\u{305}";
        let third = "\u{10eeee}\u{30d}\u{30e}";
        let next = "\u{10eeee}";

        assert_eq!(
            symbols,
            [" ", first, " ", third, next, first, next, next, next, first]
        );
        assert_eq!(buffer[(1, 0)].fg, Color::Rgb(1, 2, 3));
        assert_eq!(position_letters().len(), SIDE_CELLS_MAX);
    }

    #[test]
    fn cells_are_cut_to_the_columns_that_are_seen() {
        let cells = cells(1, 5);
        let cut = |seen| cells.cut(&seen).map(|cells| (cells.cols, cells.at));

        assert_eq!(cut(0..20), Some((0..4, 5)));
        assert_eq!(cut(6..20), Some((1..4, 0)));
        assert_eq!(cut(3..7), Some((0..2, 2)));
        assert_eq!(cut(0..5), None);
        assert_eq!(cut(9..20), None);
    }

    #[test]
    fn pictures_are_sent_in_parts() {
        assert_eq!(base64(b"any carnal pleas"), "YW55IGNhcm5hbCBwbGVhcw==");
        assert_eq!(base64(b"abc"), "YWJj");

        let command = send_command(7, &[0; 3073]);
        let parts: Vec<&str> = command.split_terminator("\x1b\\").collect();

        assert_eq!(parts.len(), 2);
        assert!(parts[0].starts_with("\x1b_Ga=t,f=100,t=d,i=7,q=2,m=1;AAAA"));
        assert_eq!(parts[1], "\x1b_Gq=2,m=0;AA==");
    }
}
