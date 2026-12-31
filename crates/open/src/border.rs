use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType},
};

const HINTS_KEPT: usize = 2;
const EDGE_COLS: usize = 2;
const GAP_COLS: usize = 1;

pub struct Labels<'a> {
    pub name: &'a str,
    pub place: String,

    pub find: Option<Line<'static>>,
    pub message: Option<&'a Span<'static>>,
    pub hints: Vec<&'static str>,
}

pub fn with_edit(hints: &[&'static str], is_editable: bool) -> Vec<&'static str> {
    let (optional, kept) = split_hints(hints);
    let edit: &[&str] = if is_editable { &["e edit"] } else { &[] };

    [optional, edit, kept].concat()
}

pub fn place_cols(hints: &[&str], cols: usize) -> usize {
    cols.saturating_sub(kept_cols(hints) + EDGE_COLS + GAP_COLS)
}

fn kept_cols(hints: &[&str]) -> usize {
    let (_, kept) = split_hints(hints);

    text::text_cols(&joined(kept))
}

fn split_hints<'a, 'b>(hints: &'a [&'b str]) -> (&'a [&'b str], &'a [&'b str]) {
    hints.split_at(hints.len().saturating_sub(HINTS_KEPT))
}

fn joined(hints: &[&str]) -> String {
    format!(" {} ", hints.join("  "))
}

pub fn border(labels: Labels, cols: usize) -> Block<'static> {
    let inner = cols.saturating_sub(EDGE_COLS);
    let name = format!(" {} ", cut_end(labels.name, inner.saturating_sub(2)));

    let find_cols = labels.find.as_ref().map_or(0, Line::width);
    let has_room = text::text_cols(&name) + find_cols + 3 <= cols;

    let mut border = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::rule())
        .title_style(Style::new().fg(Color::Reset));

    if has_room || labels.find.is_none() {
        border = border.title(name.bold());
    }

    if let Some(find) = labels.find {
        border = border.title(find);
    }

    let room = inner.saturating_sub(text::text_cols(&labels.place) + GAP_COLS);
    let needed = match labels.message {
        Some(message) => text::text_cols(&message.content) + 2,
        None => kept_cols(&labels.hints),
    };

    let is_beside = needed <= room;
    let room = if is_beside { room } else { inner };

    let line = match labels.message {
        Some(message) => {
            let text = cut_end(&message.content, room.saturating_sub(2));

            Some(Line::styled(format!(" {text} "), message.style))
        }
        None => hint_line(&labels.hints, room),
    };

    if is_beside || line.is_none() {
        border = border.title_bottom(labels.place);
    }

    match line {
        Some(line) => border.title_bottom(line.right_aligned()),
        None => border,
    }
}

fn cut_end(text: &str, cols: usize) -> String {
    if text::text_cols(text) <= cols {
        return text.to_owned();
    }

    let kept = text::clip(text, cols.saturating_sub(1));

    format!("{}…", kept.trim_end())
}

fn hint_line(hints: &[&str], room: usize) -> Option<Line<'static>> {
    let (optional, kept) = split_hints(hints);

    (0..=optional.len()).rev().find_map(|count| {
        let text = joined(&[&optional[..count], kept].concat());

        (text::text_cols(&text) <= room).then(|| Line::styled(text, theme::muted()))
    })
}

#[cfg(test)]
mod tests {
    use ratatui::{buffer::Buffer, layout::Rect, widgets::Widget};

    use super::*;

    const HINTS: &[&str] = &["j/k", "? help", "q quit"];

    fn drawn(name: &str, message: Option<&str>, cols: u16) -> [String; 2] {
        let area = Rect::new(0, 0, cols, 2);
        let mut buffer = Buffer::empty(area);
        let message = message.map(|text| Span::raw(text.to_owned()));

        let labels = Labels {
            name,
            place: " 50% ".to_owned(),
            find: None,
            message: message.as_ref(),
            hints: HINTS.to_vec(),
        };
        border(labels, cols.into()).render(area, &mut buffer);

        [0, 1].map(|y| (0..cols).map(|x| buffer[(x, y)].symbol()).collect())
    }

    #[test]
    fn help_and_quit_stay_longer_than_the_place() {
        assert_eq!(drawn("a", None, 32)[1], "╰ 50% ──── j/k  ? help  q quit ╯");
        assert_eq!(drawn("a", None, 24)[1], "╰ 50% ─ ? help  q quit ╯");
        assert_eq!(drawn("a", None, 23)[1], "╰ j/k  ? help  q quit ╯");
        assert_eq!(drawn("a", None, 18)[1], "╰ ? help  q quit ╯");
        assert_eq!(drawn("a", None, 17)[1], "╰ 50% ──────────╯");

        assert_eq!(place_cols(HINTS, 40), 40 - 16 - 3);
    }

    #[test]
    fn a_message_takes_the_whole_line_before_it_is_cut() {
        let shown = |cols| drawn("a", Some("can't be edited"), cols)[1].clone();

        assert_eq!(shown(26), "╰ 50% ── can't be edited ╯");
        assert_eq!(shown(20), "╰─ can't be edited ╯");
        assert_eq!(shown(16), "╰ can't be ed… ╯");
    }

    #[test]
    fn a_long_name_ends_in_an_ellipsis() {
        assert_eq!(drawn("a long name.md", None, 14)[0], "╭ a long na… ╮");
    }
}
