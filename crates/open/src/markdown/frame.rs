use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
};

use crate::{markdown::table::spans_cols, page::CODE_INDENT, rows::Row};

pub const COPY: &str = " copy ";
pub const COPIED: &str = " copied ";

const LABEL_ROOM: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub edge: Edge,
    pub at: usize,
    pub cols: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Side,
    Bottom,
}

impl Edge {
    fn symbols(self) -> [&'static str; 3] {
        match self {
            Edge::Top => ["╭", "─", "╮"],
            Edge::Side => ["│", " ", "│"],
            Edge::Bottom => ["╰", "─", "╯"],
        }
    }
}

impl Frame {
    fn area(self, line: Rect) -> Rect {
        let at = u16::try_from(self.at).unwrap_or(u16::MAX);
        let cols = u16::try_from(self.cols).unwrap_or(u16::MAX);

        Rect {
            x: line.x.saturating_add(at),
            width: cols,
            ..line
        }
        .intersection(line)
    }
}

pub fn draw_frame(buffer: &mut Buffer, row: &Row, line: Rect, button: &str) {
    let Some(frame) = row.frame else {
        return;
    };

    let area = frame.area(line);

    match frame.edge {
        Edge::Top => draw_top(buffer, row, line, area, button),
        Edge::Side => draw_side(buffer, area),
        Edge::Bottom => {
            draw_edge(buffer, area, label_end(row, line), frame.edge.symbols());
        }
    }
}

pub fn framed_line(row: &Row) -> Line<'static> {
    let Some(frame) = row.frame else {
        return row.line.clone();
    };

    let [left, fill, right] = frame.edge.symbols();
    let gap = if row.content().is_empty() { fill } else { " " };
    let end_cols = text::text_cols(gap) + text::text_cols(right);
    let used = CODE_INDENT + spans_cols(row.content()) + end_cols;
    let rest = fill.repeat(frame.cols.saturating_sub(used));

    let mut spans = row.line.spans[..row.lead].to_vec();
    let indent = spans.pop().expect("code is indented");
    assert_eq!(indent.width(), CODE_INDENT);

    spans.push(Span::styled(format!("{left}{gap}"), theme::rule()));
    spans.extend_from_slice(row.content());
    spans.push(Span::styled(format!("{gap}{rest}{right}"), theme::rule()));

    Line::from(spans)
}

fn draw_top(buffer: &mut Buffer, row: &Row, line: Rect, area: Rect, button: &str) {
    draw_edge(buffer, area, label_end(row, line), Edge::Top.symbols());

    if let Some(button_area) = button_area(row, line, button) {
        let style = if button == COPIED {
            Style::new().green()
        } else {
            theme::muted()
        };

        buffer.set_line(
            button_area.x,
            button_area.y,
            &Line::styled(button.to_owned(), style),
            button_area.width,
        );
    }
}

fn label_end(row: &Row, line: Rect) -> u16 {
    if row.content().is_empty() {
        return line.x;
    }

    let cols = u16::try_from(row.line.width()).unwrap_or(u16::MAX);

    line.x.saturating_add(cols).saturating_add(1)
}

fn draw_edge(buffer: &mut Buffer, area: Rect, line_start: u16, [left, line, right]: [&str; 3]) {
    let Some(last) = area.right().checked_sub(1) else {
        return;
    };

    for x in area.left()..area.right() {
        let symbol = if x == area.left() {
            left
        } else if x == last {
            right
        } else if x >= line_start {
            line
        } else {
            continue;
        };

        buffer[(x, area.y)]
            .set_symbol(symbol)
            .set_style(theme::rule());
    }
}

fn draw_side(buffer: &mut Buffer, area: Rect) {
    let [side, ..] = Edge::Side.symbols();

    for x in [Some(area.left()), area.right().checked_sub(1)]
        .into_iter()
        .flatten()
    {
        if let Some(cell) = buffer.cell_mut((x, area.y)) {
            cell.set_symbol(side).set_style(theme::rule());
        }
    }
}

fn button_area(row: &Row, line: Rect, button: &str) -> Option<Rect> {
    let frame = row.frame.filter(|frame| frame.edge == Edge::Top)?;
    let cols = text::text_cols(button);
    let label_cols = row.line.width().saturating_sub(frame.at);

    if frame.cols < label_cols + cols + LABEL_ROOM {
        return None;
    }

    let area = frame.area(line);
    let cols = u16::try_from(cols).unwrap_or(u16::MAX);

    Some(Rect {
        x: area.right().checked_sub(cols + 2)?,
        width: cols,
        ..area
    })
}

pub fn is_on_button(row: &Row, line: Rect, spot: Position) -> bool {
    button_area(row, line, COPIED).is_some_and(|area| area.contains(spot))
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;
    use crate::{markdown::blocks, rows::text_rows};

    fn drawn(source: &str, cols: u16, button: &str) -> Vec<String> {
        let rows = text_rows(&blocks(source), cols.into());
        let area = Rect::new(0, 0, cols, rows.len() as u16);
        let mut buffer = Buffer::empty(area);

        for (row, line) in rows.iter().zip(area.rows()) {
            buffer.set_line(line.x, line.y, &row.line, line.width);
            draw_frame(&mut buffer, row, line, button);
        }

        area.rows()
            .map(|line| {
                line.columns()
                    .map(|cell| buffer[(cell.x, cell.y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn code_is_drawn_in_its_frame() {
        assert_eq!(
            drawn("```rust\nfn a() {}\n\n```", 24, COPY),
            [
                "╭ rust ───────── copy ─╮",
                "│ fn a() {}            │",
                "│                      │",
                "╰──────────────────────╯",
            ]
        );
        assert_eq!(
            drawn("- ```\n  a\n  ```", 24, COPIED)[0],
            "• ╭─────────── copied ─╮"
        );
        assert_eq!(drawn("```rust\na\n```", 14, COPY)[0], "╭ rust ──────╮");
    }

    #[test]
    fn a_framed_line_is_what_is_drawn() {
        let source = "> - ```rust\n>   let a = \"漢字\";\n>\n>   ```\n\n```\n```\n\nend";
        let seen = |buffer: &Buffer| -> Vec<(String, Option<Color>)> {
            let cells = buffer.content.iter();

            cells
                .map(|cell| (cell.symbol(), cell.fg))
                .map(|(symbol, color)| (symbol.to_owned(), (symbol != " ").then_some(color)))
                .collect()
        };

        for cols in 24..60 {
            let area = Rect::new(0, 0, cols, 1);

            for row in text_rows(&blocks(source), cols.into()) {
                let mut drawn = Buffer::empty(area);
                drawn.set_line(0, 0, &row.line, cols);
                draw_frame(&mut drawn, &row, area, "");

                let mut framed = Buffer::empty(area);
                framed.set_line(0, 0, &framed_line(&row), cols);

                assert_eq!(seen(&framed), seen(&drawn));
            }
        }
    }

    #[test]
    fn the_button_is_where_it_is_drawn() {
        let rows = text_rows(&blocks("```rust\na\n```"), 24);
        let line = Rect::new(3, 5, 24, 1);
        let is_on = |x, y| is_on_button(&rows[0], line, Position::new(x, y));

        let found: Vec<u16> = (0..40).filter(|&x| is_on(x, 5)).collect();
        assert_eq!(found, (17..25).collect::<Vec<u16>>());
        assert!(!is_on(18, 4));
        assert!(!is_on_button(&rows[1], line, Position::new(18, 5)));
    }
}
