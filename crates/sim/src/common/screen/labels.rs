use std::iter;

use ratatui::{style::Color, text::Span};

const EDGE: usize = 2;

pub const FOOTER_ROWS: usize = 3;

const HINTS: [&[&str]; 3] = [
    &["ctrl+x background   ctrl+q shutdown"],
    &["ctrl+x background", "ctrl+q shutdown"],
    &["^x background", "^q shutdown"],
];

pub struct Label {
    column: usize,
    text: String,
    color: Color,
    is_bold: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Starting,
    Booting,
    Live,
    ShuttingDown,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Starting => "starting",
            Status::Booting => "booting",
            Status::Live => "live",
            Status::ShuttingDown => "shutting down",
        }
    }
}

pub struct Note<'a> {
    pub text: &'a str,
    pub is_error: bool,
}

impl Label {
    fn new(column: usize, text: impl Into<String>, color: Color) -> Label {
        Label {
            column,
            text: text.into(),
            color,
            is_bold: false,
        }
    }

    fn end(&self) -> usize {
        self.column + width(&self.text)
    }

    fn command(&self) -> String {
        let column = self.column + 1;
        let weight = if self.is_bold { "1" } else { "22" };
        let color = match self.color {
            Color::Rgb(red, green, blue) => format!("38;2;{red};{green};{blue}"),
            _ => "39".to_owned(),
        };

        format!("\x1b[{column}G\x1b[{weight};{color}m{}", self.text)
    }
}

pub fn header(columns: usize, title: &str, system: &str, status: Status) -> Vec<Label> {
    let colors = theme::tints();
    let [green, yellow, ..] = colors.tab_bands;

    let title = Label {
        is_bold: true,
        ..Label::new(EDGE, fitted(title, room(columns)), Color::Reset)
    };
    let system = Label::new(title.end() + 1, system, colors.muted);

    let color = match status {
        Status::Live => green.0,
        _ => yellow.0,
    };
    let status = status.label();

    let status_column = columns.saturating_sub(EDGE + status.len());
    let dot_column = status_column.saturating_sub(2);

    let has_system = system.end() + EDGE <= columns;
    let has_status = system.end() + EDGE <= dot_column;
    let mut labels = vec![title];

    if has_system {
        labels.push(system);
    }

    if has_status {
        labels.push(Label::new(dot_column, "●", color));
        labels.push(Label::new(status_column, status, colors.muted));
    }

    labels
}

pub fn footer(
    columns: usize,
    note: Option<Note>,
    toolbar: Option<usize>,
) -> [Option<Label>; FOOTER_ROWS] {
    let colors = theme::tints();

    if let Some(note) = note {
        let color = match note.is_error {
            true => colors.conflict_band.0,
            false => Color::Reset,
        };

        return [None, Some(centered(columns, note.text, color)), None];
    }

    let label = |line: &str| match toolbar {
        Some(_) => Label::new(EDGE, line, colors.muted),
        None => centered(columns, line, colors.muted),
    };

    match hints(columns, toolbar) {
        Some([line]) => [None, Some(label(line)), None],
        Some([first, second]) => [None, Some(label(first)), Some(label(second))],
        _ => [None, None, None],
    }
}

pub fn hints(columns: usize, toolbar: Option<usize>) -> Option<&'static [&'static str]> {
    let room = toolbar.map_or(room(columns), |left| left.saturating_sub(EDGE + 1));
    let mut hints = HINTS.into_iter();

    hints.find(|lines| lines.iter().all(|line| width(line) <= room))
}

pub fn command(row: usize, labels: impl IntoIterator<Item = Label>) -> String {
    let start = format!("\x1b[{};1H\x1b[0m\x1b[K", row + 1);
    let texts = labels.into_iter().map(|label| label.command());

    iter::once(start)
        .chain(texts)
        .chain(iter::once("\x1b[0m".to_owned()))
        .collect()
}

fn centered(columns: usize, text: &str, color: Color) -> Label {
    let text = fitted(text, room(columns));
    let column = columns.saturating_sub(width(&text)) / 2;

    Label::new(column, text, color)
}

fn room(columns: usize) -> usize {
    columns.saturating_sub(2 * EDGE)
}

fn fitted(text: &str, room: usize) -> String {
    let text: String = text.chars().filter(|letter| !letter.is_control()).collect();

    if width(&text) <= room {
        return text;
    }

    let mut short = String::new();

    for letter in text.chars() {
        short.push(letter);

        if width(&short) >= room {
            short.pop();
            break;
        }
    }

    if room > 0 {
        short.push('…');
    }

    short
}

fn width(text: &str) -> usize {
    Span::raw(text).width()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(columns: usize) -> Vec<(usize, String)> {
        let labels = header(columns, "iPhone 17", "iOS 27.0", Status::Live);

        labels
            .into_iter()
            .map(|label| (label.column, label.text))
            .collect()
    }

    #[test]
    fn a_narrow_header_drops_the_status_then_the_system() {
        let text = |column: usize, text: &str| (column, text.to_owned());
        let title = text(2, "iPhone 17");
        let system = text(12, "iOS 27.0");

        assert_eq!(
            texts(60),
            [
                title.clone(),
                system.clone(),
                text(52, "●"),
                text(54, "live")
            ]
        );
        assert_eq!(texts(30).len(), 4);
        assert_eq!(texts(29), [title.clone(), system.clone()]);
        assert_eq!(texts(22), [title.clone(), system]);
        assert_eq!(texts(21), [title]);
        assert_eq!(texts(10), [text(2, "iPhon…")]);
    }

    #[test]
    fn a_long_note_ends_with_dots() {
        let note = |text| Note {
            text,
            is_error: true,
        };

        let shown = |text, toolbar| {
            let [_, label, _] = footer(20, Some(note(text)), toolbar);

            label.unwrap()
        };

        let label = shown("no input: the simulator is gone", Some(9));
        assert_eq!((label.column, label.text.as_str()), (2, "no input: the s…"));

        let label = shown("saved\n", None);
        assert_eq!((label.column, label.text.as_str()), (7, "saved"));
    }

    #[test]
    fn the_hints_make_room_for_the_toolbar() {
        let shown = |columns, toolbar| {
            footer(columns, None, toolbar)
                .map(|label| label.map(|label| (label.column, label.text)))
        };
        let at = |column: usize, text: &str| Some((column, text.to_owned()));

        let line = "ctrl+x background   ctrl+q shutdown";
        assert_eq!(shown(120, Some(38)), [None, at(2, line), None]);

        let (first, second) = ("ctrl+x background", "ctrl+q shutdown");
        assert_eq!(shown(80, Some(37)), [None, at(2, first), at(2, second)]);
        assert_eq!(shown(66, Some(20)), [None, at(2, first), at(2, second)]);

        let (first, second) = ("^x background", "^q shutdown");
        assert_eq!(shown(60, Some(16)), [None, at(2, first), at(2, second)]);
        assert_eq!(shown(60, Some(15)), [None, None, None]);
        assert_eq!(shown(18, None), [None, at(2, first), at(3, second)]);
    }

    #[test]
    fn wide_letters_take_two_columns() {
        assert_eq!(fitted("日本語", 6), "日本語");
        assert_eq!(fitted("日本語", 5), "日本…");
        assert_eq!(fitted("日本語", 4), "日…");
        assert_eq!(fitted("ab", 1), "…");
        assert_eq!(fitted("ab", 0), "");
    }

    #[test]
    fn a_row_is_cleared_before_its_labels() {
        let label = Label::new(2, "live", Color::Rgb(1, 2, 3));

        assert_eq!(
            command(1, [label]),
            "\x1b[2;1H\x1b[0m\x1b[K\x1b[3G\x1b[22;38;2;1;2;3mlive\x1b[0m"
        );
    }
}
