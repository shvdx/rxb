use std::iter;

use ratatui::{style::Color, text::Span};

const EDGE: usize = 2;

const HINTS: [&[&str]; 3] = [
    &["ctrl+x background   ctrl+q shutdown"],
    &["ctrl+x background", "ctrl+q shutdown"],
    &["^x background", "^q shutdown"],
];
const HINTS_BELOW: [&[&str]; 2] = [
    &["ctrl+x background   ctrl+q shutdown"],
    &["^x background   ^q shutdown"],
];

const TEXT_ROWS: usize = 2;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hints {
    Beside(&'static [&'static str]),
    Below(&'static [&'static str]),
    Alone(&'static [&'static str]),
}

impl Hints {
    pub fn beside(toolbar_left: usize, lines_min: usize) -> Option<Hints> {
        let room = toolbar_left.saturating_sub(EDGE + 1);
        let hints = HINTS.into_iter().filter(|lines| lines.len() >= lines_min);

        fitting(hints, room).map(Hints::Beside)
    }

    pub fn below(columns: usize) -> Option<Hints> {
        fitting(HINTS_BELOW.into_iter(), room(columns)).map(Hints::Below)
    }

    pub fn alone(columns: usize) -> Hints {
        Hints::Alone(fitting(HINTS.into_iter(), room(columns)).unwrap_or(&[]))
    }
}

fn fitting(
    mut hints: impl Iterator<Item = &'static [&'static str]>,
    room: usize,
) -> Option<&'static [&'static str]> {
    hints.find(|lines| lines.iter().all(|line| width(line) <= room))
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

fn room(columns: usize) -> usize {
    columns.saturating_sub(2 * EDGE)
}

fn fitted(text: &str, room: usize) -> String {
    let text = printable(text);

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

fn printable(text: &str) -> String {
    text.chars().filter(|letter| !letter.is_control()).collect()
}

fn width(text: &str) -> usize {
    Span::raw(text).width()
}

pub fn footer(columns: usize, rows: usize, note: Option<Note>, hints: Hints) -> Vec<Option<Label>> {
    let colors = theme::tints();
    let texts_start = rows - TEXT_ROWS;

    let (start, texts) = if let Some(note) = note {
        let color = match note.is_error {
            true => colors.conflict_band.0,
            false => Color::Reset,
        };

        (texts_start, note_lines(columns, note.text, color))
    } else {
        let centered = |line: &&str| centered(columns, line, colors.muted);
        let beside = |line: &&str| Label::new(EDGE, *line, colors.muted);

        match hints {
            Hints::Beside(lines) => (texts_start, lines.iter().map(beside).collect()),
            Hints::Below(lines) => (rows - lines.len(), lines.iter().map(centered).collect()),
            Hints::Alone(lines) => (texts_start, lines.iter().map(centered).collect()),
        }
    };

    let mut labels: Vec<Option<Label>> = (0..start).map(|_| None).collect();
    labels.extend(texts.into_iter().map(Some));
    labels.resize_with(rows, || None);

    labels
}

fn note_lines(columns: usize, text: &str, color: Color) -> Vec<Label> {
    let mut lines = text::word_wrap(&printable(text), room(columns));

    if lines.len() > TEXT_ROWS {
        let rest = lines.split_off(TEXT_ROWS - 1);
        lines.push(rest.join(" "));
    }

    let lines = lines.iter();
    lines.map(|line| centered(columns, line, color)).collect()
}

pub fn centered(columns: usize, text: &str, color: Color) -> Label {
    let text = fitted(text, room(columns));
    let column = columns.saturating_sub(width(&text)) / 2;

    Label::new(column, text, color)
}

pub fn command(row: usize, labels: impl IntoIterator<Item = Label>) -> String {
    let start = format!("\x1b[{};1H\x1b[0m\x1b[K", row + 1);
    let texts = labels.into_iter().map(|label| label.command());

    iter::once(start)
        .chain(texts)
        .chain(iter::once("\x1b[0m".to_owned()))
        .collect()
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

    fn places(labels: Vec<Option<Label>>) -> Vec<Option<(usize, String)>> {
        let labels = labels.into_iter();

        labels
            .map(|label| label.map(|label| (label.column, label.text)))
            .collect()
    }

    fn at(column: usize, text: &str) -> Option<(usize, String)> {
        Some((column, text.to_owned()))
    }

    #[test]
    fn a_long_note_takes_two_rows_and_ends_with_dots() {
        let shown = |text| {
            let note = Note {
                text,
                is_error: true,
            };

            places(footer(20, 3, Some(note), Hints::alone(20)))
        };

        assert_eq!(shown("saved\n"), [None, at(7, "saved"), None]);
        assert_eq!(
            shown("no input: it is gone"),
            [None, at(2, "no input: it is"), at(8, "gone")]
        );
        assert_eq!(
            shown("no input: the simulator is gone"),
            [None, at(3, "no input: the"), at(2, "simulator is go…")]
        );
    }

    #[test]
    fn the_hints_make_room_for_the_toolbar() {
        let shown = |left| {
            let hints = Hints::beside(left, 1)?;

            Some(places(footer(80, 3, None, hints)))
        };

        let line = at(2, "ctrl+x background   ctrl+q shutdown");
        assert_eq!(shown(38), Some(vec![None, line, None]));

        let lines = vec![None, at(2, "ctrl+x background"), at(2, "ctrl+q shutdown")];
        assert_eq!(shown(37), Some(lines.clone()));
        assert_eq!(shown(20), Some(lines));

        let lines = vec![None, at(2, "^x background"), at(2, "^q shutdown")];
        assert_eq!(shown(16), Some(lines));
        assert_eq!(shown(15), None);

        assert_eq!(Hints::beside(60, 2), Hints::beside(37, 1));
    }

    #[test]
    fn hints_that_do_not_fit_beside_the_toolbar_go_below_it() {
        let shown = |columns| Some(places(footer(columns, 4, None, Hints::below(columns)?)));

        let line = at(2, "ctrl+x background   ctrl+q shutdown");
        assert_eq!(shown(39), Some(vec![None, None, None, line]));

        let line = at(2, "^x background   ^q shutdown");
        assert_eq!(shown(31), Some(vec![None, None, None, line]));
        assert_eq!(shown(30), None);
    }

    #[test]
    fn hints_without_a_toolbar_are_centered() {
        let shown = |columns, rows| places(footer(columns, rows, None, Hints::alone(columns)));
        let (first, second) = (at(2, "^x background"), at(3, "^q shutdown"));

        assert_eq!(shown(18, 3), [None, first.clone(), second.clone()]);
        assert_eq!(shown(18, 2), [first, second]);
        assert_eq!(shown(10, 2), [None, None]);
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
