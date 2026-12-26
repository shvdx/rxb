use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
};

use crate::{
    folds::Folds,
    page::{Block, Content},
};

const WIDE_COLS_MIN: u16 = 140;
const PANE_COLS_MIN: u16 = 50;
const PART_OF_PANE: u16 = 3;
const COLS_MIN: usize = 14;
const COLS_MAX: usize = 36;

const INDENT: usize = 2;
const MARK: &str = "▌ ";
const MARK_COLS: usize = 2;
const BORDER_COLS: u16 = 3;

pub struct Outline {
    headings: Vec<Heading>,
    wish: Option<bool>,

    area: Option<Rect>,
    top: usize,
    current: Option<usize>,
}

struct Heading {
    block: usize,
    depth: usize,
    text: String,
}

impl Outline {
    pub fn new(blocks: &[Block]) -> Outline {
        Outline {
            headings: headings(blocks),
            wish: None,

            area: None,
            top: 0,
            current: None,
        }
    }

    pub fn keep_wish(&mut self, before: &Outline) {
        self.wish = before.wish;
    }

    pub fn is_useful(&self) -> bool {
        self.headings.len() > 1
    }

    pub fn toggle(&mut self) {
        self.wish = Some(self.area.is_none());
    }

    pub fn split(&mut self, pane: Rect) -> Rect {
        let is_wished = self.wish.unwrap_or(pane.width >= WIDE_COLS_MIN);

        if !is_wished || !self.is_useful() || pane.width < PANE_COLS_MIN {
            self.area = None;
            return pane;
        }

        let widest = self.headings.iter().map(Heading::cols).max().unwrap_or(0);
        let cols = u16::try_from(widest.clamp(COLS_MIN, COLS_MAX)).unwrap_or(u16::MAX);
        let cols = cols.min(pane.width / PART_OF_PANE);

        self.area = Some(Rect {
            width: cols,
            ..pane
        });

        Rect {
            x: pane.x + cols + BORDER_COLS,
            width: pane.width - cols - BORDER_COLS,
            ..pane
        }
    }

    pub fn follow(&mut self, block: usize, folds: &Folds) {
        let above = self
            .headings
            .partition_point(|heading| heading.block <= block);
        let current = (0..above)
            .rev()
            .find(|&nth| !folds.is_hidden(self.headings[nth].block));

        if current != self.current {
            self.current = current;
            self.show_current();
        }
    }

    fn show_current(&mut self) {
        let (Some(current), Some(area)) = (self.current, self.area) else {
            return;
        };

        let height = usize::from(area.height).max(1);
        let lowest = current.saturating_sub(height - 1);

        self.top = self.top.clamp(lowest, current);
    }

    pub fn current(&self) -> Option<usize> {
        self.current.map(|current| self.headings[current].block)
    }

    pub fn next(&self) -> Option<usize> {
        let next = self.current.map_or(0, |current| current + 1);

        self.headings.get(next).map(|heading| heading.block)
    }

    pub fn previous(&self) -> Option<usize> {
        let previous = self.current?.checked_sub(1)?;

        Some(self.headings[previous].block)
    }

    pub fn is_over(&self, column: u16, row: u16) -> bool {
        self.area
            .is_some_and(|area| area.contains(Position::new(column, row)))
    }

    pub fn block_at(&self, column: u16, row: u16) -> Option<usize> {
        let area = self.area.filter(|_| self.is_over(column, row))?;
        let pointed = self.top + usize::from(row - area.y);

        self.headings.get(pointed).map(|heading| heading.block)
    }

    pub fn scroll(&mut self, is_down: bool) {
        self.top = if is_down {
            self.top + 1
        } else {
            self.top.saturating_sub(1)
        };
    }

    pub fn draw(&mut self, buffer: &mut Buffer) {
        let Some(area) = self.area else {
            return;
        };

        let last_top = self.headings.len().saturating_sub(area.height.into());
        self.top = self.top.min(last_top);

        let shown = self.headings.iter().enumerate().skip(self.top);

        for ((nth, heading), line) in shown.zip(area.rows()) {
            let is_current = self.current == Some(nth);

            buffer.set_line(
                line.x,
                line.y,
                &heading.line(is_current, line.width.into()),
                line.width,
            );
        }

        draw_border(buffer, area.right() + 1);
    }
}

impl Heading {
    fn cols(&self) -> usize {
        MARK_COLS + self.depth * INDENT + text::text_cols(&self.text)
    }

    fn line(&self, is_current: bool, cols: usize) -> Line<'static> {
        let style = match (is_current, self.depth) {
            (true, _) => Style::new().bold().magenta(),
            (false, 0) => Style::new(),
            (false, _) => theme::muted(),
        };

        let indent = self.depth * INDENT;
        let room = cols.saturating_sub(MARK_COLS + indent);
        let shown = if text::text_cols(&self.text) > room {
            format!("{}…", text::clip(&self.text, room.saturating_sub(1)))
        } else {
            self.text.clone()
        };

        let mark = if is_current { MARK } else { "  " };

        Line::from(vec![
            Span::styled(mark, style),
            Span::raw(" ".repeat(indent)),
            Span::styled(shown, style),
        ])
    }
}

fn headings(blocks: &[Block]) -> Vec<Heading> {
    let mut parents = Vec::new();
    let mut out = Vec::new();

    for (index, block) in blocks.iter().enumerate() {
        let Content::Heading { level, text } = &block.content else {
            continue;
        };

        parents.retain(|parent| parent < level);

        out.push(Heading {
            block: index,
            depth: parents.len(),
            text: text.words(),
        });
        parents.push(*level);
    }

    out
}

fn draw_border(buffer: &mut Buffer, x: u16) {
    let area = buffer.area;

    for y in area.rows().map(|row| row.y) {
        let Some(cell) = buffer.cell_mut((x, y)) else {
            continue;
        };

        let line = if y == area.top() {
            "┬"
        } else if y + 1 == area.bottom() {
            "┴"
        } else {
            "│"
        };

        if line == "│" || cell.symbol() == "─" {
            cell.set_symbol(line).set_style(theme::rule());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::blocks;

    const PANE: Rect = Rect::new(2, 1, 150, 4);

    fn outline(source: &str) -> Outline {
        Outline::new(&blocks(source))
    }

    fn drawn(outline: &mut Outline) -> Vec<String> {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 154, 6));
        outline.draw(&mut buffer);

        let area = outline.area.expect("it is shown");
        let row = |line: Rect| -> String {
            let cells = line.columns().map(|cell| buffer[(cell.x, cell.y)].symbol());
            cells.collect::<String>().trim_end().to_owned()
        };

        area.rows().map(row).collect()
    }

    #[test]
    fn headings_are_nested_under_the_one_above() {
        let outline = outline("## a\n\n#### b `c`\n\n### d\n\ntext\n\n# e\n\n<h2>f</h2>\n\n> # g");
        let found: Vec<(usize, &str)> = outline
            .headings
            .iter()
            .map(|heading| (heading.depth, heading.text.as_str()))
            .collect();

        assert_eq!(
            found,
            [(0, "a"), (1, "b c"), (1, "d"), (0, "e"), (1, "f"), (0, "g")]
        );
    }

    #[test]
    fn it_takes_its_room_only_where_there_is_enough() {
        let mut few = outline("# only one\n\ntext");
        assert_eq!(few.split(PANE), PANE);

        let mut some = outline("# one\n\n# two");
        assert_eq!(some.split(PANE), Rect::new(19, 1, 133, 4));

        let narrow = Rect { width: 90, ..PANE };
        assert_eq!(some.split(narrow), narrow);
        some.toggle();
        assert!(some.split(narrow).width < 90);
        some.toggle();
        assert_eq!(some.split(PANE), PANE);

        some.toggle();
        let tiny = Rect { width: 40, ..PANE };
        assert_eq!(some.split(tiny), tiny);
    }

    #[test]
    fn it_follows_the_page_and_keeps_the_current_heading_in_view() {
        let source: Vec<String> = (0..9).map(|nth| format!("# h{nth}\n\ntext")).collect();
        let mut outline = outline(&format!("start\n\n{}", source.join("\n\n")));
        outline.split(PANE);

        outline.follow(0, &Folds::default());
        assert_eq!((outline.current(), outline.previous()), (None, None));
        assert_eq!(outline.next(), Some(1));

        outline.follow(12, &Folds::default());
        assert_eq!(outline.current(), Some(11));
        assert_eq!((outline.previous(), outline.next()), (Some(9), Some(13)));
        assert_eq!(drawn(&mut outline), ["  h2", "  h3", "  h4", "▌ h5"]);
        assert_eq!(outline.block_at(5, 2), Some(7));
        assert_eq!(outline.block_at(50, 2), None);

        outline.scroll(true);
        outline.follow(11, &Folds::default());
        assert_eq!(drawn(&mut outline)[3], "  h6");

        (0..99).for_each(|_| outline.scroll(true));
        assert_eq!(drawn(&mut outline)[3], "  h8");

        outline.follow(99, &Folds::default());
        assert_eq!(outline.next(), None);
    }

    #[test]
    fn long_headings_are_cut() {
        let mut outline = outline(&format!("# {}\n\n## b", "long ".repeat(30)));
        outline.split(PANE);

        let first = drawn(&mut outline).swap_remove(0);
        assert!(first.ends_with('…'));
        assert_eq!(text::text_cols(&first), COLS_MAX);
    }
}
