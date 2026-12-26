use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType},
};

const HINTS_KEPT: usize = 2;

pub struct Labels<'a> {
    pub name: &'a str,
    pub place: String,

    pub find: Option<Line<'static>>,
    pub message: Option<&'a Span<'static>>,
    pub hints: Vec<&'static str>,
}

pub fn border(labels: Labels, cols: usize) -> Block<'static> {
    let name = format!(" {} ", labels.name);
    let room = cols.saturating_sub(text::text_cols(&labels.place) + 3);

    let find_cols = labels.find.as_ref().map_or(0, Line::width);
    let has_room = text::text_cols(&name) + find_cols + 3 <= cols;

    let mut border = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::rule())
        .title_style(Style::new().fg(Color::Reset))
        .title_bottom(labels.place);

    if has_room || labels.find.is_none() {
        border = border.title(name.bold());
    }

    if let Some(find) = labels.find {
        border = border.title(find);
    }

    if let Some(message) = labels.message {
        let text = text::clip(&message.content, room.saturating_sub(2));
        let line = Line::styled(format!(" {text} "), message.style);

        return border.title_bottom(line.right_aligned());
    }

    match hint_text(&labels.hints, room) {
        Some(text) => border.title_bottom(Line::styled(text, theme::muted()).right_aligned()),
        None => border,
    }
}

pub fn with_edit(hints: &[&'static str], is_editable: bool) -> Vec<&'static str> {
    let (optional, kept) = hints.split_at(hints.len().saturating_sub(HINTS_KEPT));
    let edit: &[&str] = if is_editable { &["e edit"] } else { &[] };

    [optional, edit, kept].concat()
}

fn hint_text(hints: &[&str], room: usize) -> Option<String> {
    let (optional, kept) = hints.split_at(hints.len().saturating_sub(HINTS_KEPT));

    (0..=optional.len()).rev().find_map(|count| {
        let shown = [&optional[..count], kept].concat();
        let text = format!(" {} ", shown.join("  "));

        (text::text_cols(&text) <= room).then_some(text)
    })
}
