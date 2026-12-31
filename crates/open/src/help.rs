use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::{Constraint, Margin, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Block as Border, BorderType, Clear, Paragraph},
};

const POPUP_COLS: usize = 3;
const KEY_COLS: usize = 10;
const WHAT_AT: usize = 3 + KEY_COLS + 2;

type Keys = [(&'static str, &'static [(&'static str, &'static str)])];

pub const PAGE_KEYS: &Keys = &[
    (
        "move",
        &[
            ("j / k", "one row down / up; the arrows too"),
            ("^d / ^u", "half a page down / up"),
            ("gg / G", "top / bottom"),
            ("] / [", "next / previous heading"),
            ("t", "show or hide the contents"),
            ("backspace", "back to where you clicked the last link"),
            (
                "h / l",
                "move pictures, diagrams or long code sideways; the arrows too",
            ),
        ],
    ),
    (
        "find",
        &[
            ("/", "find; a capital letter makes it exact"),
            ("enter", "keep the search"),
            ("n / N", "next / previous match"),
            ("esc", "clear the search"),
        ],
    ),
    (
        "mouse",
        &[
            ("wheel", "scroll; sideways moves what is under the pointer"),
            (
                "click",
                "open a link or a section, go to a heading, copy code",
            ),
            ("ctrl click", "open an address in code"),
            ("drag", "select text and copy it"),
            ("shift drag", "select like the terminal does"),
        ],
    ),
    (
        "other",
        &[
            ("e", "edit the file at this place, in $EDITOR"),
            ("r", "reload the file"),
            ("?", "this help"),
            ("q", "quit"),
        ],
    ),
];

pub const PDF_KEYS: &Keys = &[
    (
        "move",
        &[
            ("j / k", "scroll down / up; the arrows and the wheel too"),
            ("^d / ^u", "half a screen down / up"),
            ("] / [", "next / previous page"),
            ("gg / G", "top / bottom"),
            ("z", "the whole page, or its full width"),
            ("backspace", "back to the file with the link"),
        ],
    ),
    (
        "other",
        &[("r", "reload the file"), ("?", "this help"), ("q", "quit")],
    ),
];

pub const HEX_KEYS: &Keys = &[
    (
        "move",
        &[
            ("j / k", "one row down / up; the arrows and the wheel too"),
            ("^d / ^u", "half a page down / up"),
            ("gg / G", "top / bottom"),
            ("backspace", "back to the file with the link"),
        ],
    ),
    (
        "mouse",
        &[
            ("drag", "select bytes and copy them, as numbers or letters"),
            ("shift drag", "select like the terminal does"),
        ],
    ),
    (
        "other",
        &[("r", "reload the file"), ("?", "this help"), ("q", "quit")],
    ),
];

pub const JSON_KEYS: &Keys = &[
    (
        "move",
        &[
            ("j / k", "one line down / up; the arrows too"),
            ("^d / ^u", "half a page down / up"),
            ("gg / G", "top / bottom"),
            ("] / [", "next / previous value of the same block"),
            ("backspace", "back to the file with the link"),
        ],
    ),
    (
        "open",
        &[
            ("enter", "open or close a block or a long string"),
            ("l / h", "open and go in / close or go out; the arrows too"),
            ("E / C", "open / close everything"),
        ],
    ),
    (
        "find",
        &[
            (
                "/",
                "find in keys and values; a capital letter makes it exact",
            ),
            ("enter", "keep the search"),
            (".", "go to a path like .files[0]; .items[].name finds all"),
            ("tab", "complete the key while typing a path"),
            ("n / N", "next / previous match"),
            ("esc", "clear the search"),
        ],
    ),
    (
        "copy",
        &[
            ("y", "copy the value, a string without its quotes"),
            ("Y", "copy the path"),
        ],
    ),
    (
        "mouse",
        &[
            ("wheel", "scroll"),
            ("click", "go to a line, open or close it"),
            ("ctrl click", "open an address"),
            ("drag", "select text and copy it"),
            ("shift drag", "select like the terminal does"),
        ],
    ),
    (
        "other",
        &[
            ("e", "edit the file at this line, in $EDITOR"),
            ("r", "reload the file"),
            ("?", "this help"),
            ("q", "quit"),
        ],
    ),
];

pub fn help_key(key: KeyEvent, top: usize) -> Option<usize> {
    match key.code {
        KeyCode::Char('j') | KeyCode::Down => Some(top + 1),
        KeyCode::Char('k') | KeyCode::Up => Some(top.saturating_sub(1)),
        KeyCode::Char('?' | 'q') | KeyCode::Esc => None,
        _ => Some(top),
    }
}

pub fn draw_help(frame: &mut Frame, keys: &Keys, top: &mut usize) -> Rect {
    let room = frame.area().inner(Margin::new(2, 1));
    let lines = lines(keys, usize::from(room.width).saturating_sub(POPUP_COLS));
    let widest = lines.iter().map(Line::width).max().unwrap_or(0);

    let popup = room.centered(
        Constraint::Max(u16::try_from(widest + POPUP_COLS).unwrap_or(u16::MAX)),
        Constraint::Max(u16::try_from(lines.len() + 2).unwrap_or(u16::MAX)),
    );

    let border = Border::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::rule())
        .title(Span::raw(" keys ").reset());
    let inner = border.inner(popup);

    *top = (*top).min(lines.len().saturating_sub(inner.height.into()));
    let shown: Vec<Line> = lines.into_iter().skip(*top).collect();

    frame.render_widget(Clear, popup);
    frame.render_widget(border, popup);
    frame.render_widget(Paragraph::new(shown), inner);

    popup
}

fn lines(keys: &Keys, cols: usize) -> Vec<Line<'static>> {
    let what_cols = cols.saturating_sub(WHAT_AT);
    let mut out = Vec::new();

    for (section, keys) in keys {
        if !out.is_empty() {
            out.push(Line::default());
        }

        out.push(Line::from(format!(" {section}")).bold());

        for (key, what) in *keys {
            out.extend(key_lines(key, what, what_cols));
        }
    }

    out
}

fn key_lines(key: &str, what: &str, cols: usize) -> impl Iterator<Item = Line<'static>> {
    let rows = text::word_wrap(what, cols).into_iter().enumerate();

    rows.map(move |(nth, row)| {
        let key = if nth == 0 { key } else { "" };

        Line::from(vec![
            Span::from(format!("   {key:<KEY_COLS$}")).blue(),
            Span::from(format!("  {row}")),
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_wrap_beside_their_key() {
        let keys: &Keys = &[("move", &[("j / k", "one row down / up"), ("q", "quit")])];
        let shown = |cols| -> Vec<String> {
            let lines = lines(keys, cols);
            lines.iter().map(Line::to_string).collect()
        };

        assert_eq!(
            shown(26),
            [
                " move",
                "   j / k       one row",
                "               down / up",
                "   q           quit",
            ]
        );
        assert_eq!(shown(80)[1], "   j / k       one row down / up");
    }
}
