use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr;

const HINTS_KEPT: usize = 2;

const HELP: [(&str, &[(&str, &str)]); 3] = [
    (
        "anywhere",
        &[
            ("tab / S-tab", "switch tab"),
            ("j / k", "move, or scroll a task"),
            ("enter", "open the task or sub-issue; esc goes back"),
            ("drag", "select text and copy it; esc clears"),
            ("gg / G", "top / bottom"),
            ("^d / ^u", "half page"),
            ("/", "find in ids, titles and notes; esc clears"),
            ("p", "show one project, or all"),
            ("?", "this help"),
            ("q", "quit"),
        ],
    ),
    (
        "task",
        &[
            ("space", "done; again to reopen"),
            ("c", "close as done, canceled or duplicate"),
            ("r", "move to in review"),
            ("s", "move to in progress"),
            ("t", "move to todo"),
            ("b", "move to backlog"),
            ("drag", "over several tasks: these keys move them all"),
            ("J / K", "move down / up in its group"),
        ],
    ),
    (
        "write",
        &[
            ("a", "add a task"),
            ("A", "add a sub-issue"),
            ("e", "edit the title"),
            ("e", "in an open task: title and notes, in your editor"),
            ("m", "in an open task: comment, in your editor"),
            ("a", "in an open task: edit your comment under the cursor"),
            (
                "d d",
                "in an open task: delete the comment under the cursor",
            ),
        ],
    ),
];

pub fn outer(tabs: Line<'static>, status: &str, hints: &[&str], width: u16) -> Block<'static> {
    let status = format!(" {status} ");
    let room = usize::from(width).saturating_sub(status.width() + 3);

    let block = bordered().title(tabs).title_bottom(Line::from(status));

    match hint_text(hints, room) {
        Some(text) => block.title_bottom(Line::styled(text, theme::muted()).right_aligned()),
        None => block,
    }
}

fn bordered() -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::rule())
        .title_style(Style::new().fg(Color::Reset))
}

fn hint_text(hints: &[&str], room: usize) -> Option<String> {
    let (optional, kept) = hints.split_at(hints.len().saturating_sub(HINTS_KEPT));

    (0..=optional.len()).rev().find_map(|count| {
        let shown = [&optional[..count], kept].concat();
        let text = format!(" {} ", shown.join("  "));

        (text.width() <= room).then_some(text)
    })
}

pub fn draw_help(frame: &mut Frame, top: &mut usize) {
    let lines = help_lines();
    let widest = lines.iter().map(Line::width).max().unwrap_or(0);
    let area = frame.area();

    let width = u16::try_from(widest + 3).unwrap_or(u16::MAX);
    let height = u16::try_from(lines.len() + 2).unwrap_or(u16::MAX);
    let popup = centered(
        area,
        width.min(area.width.saturating_sub(4)),
        height.min(area.height.saturating_sub(2)),
    );

    let block = bordered().title(" keys ");
    let inner = block.inner(popup);

    *top = (*top).min(lines.len().saturating_sub(inner.height.into()));
    let visible: Vec<Line> = lines.into_iter().skip(*top).collect();

    frame.render_widget(Clear, popup);
    frame.render_widget(block, popup);
    frame.render_widget(Paragraph::new(visible), inner);
}

fn help_lines() -> Vec<Line<'static>> {
    let mut lines = Vec::new();

    for (section, keys) in HELP {
        if !lines.is_empty() {
            lines.push(Line::default());
        }

        lines.push(Line::from(format!(" {section}")).bold());
        lines.extend(keys.iter().map(|(key, what)| {
            Line::from(vec![
                Span::from(format!("   {key:<11}")).fg(Color::Blue),
                Span::from(format!("  {what}")),
            ])
        }));
    }

    lines
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    assert!(width <= area.width);
    assert!(height <= area.height);

    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_drop_out_from_the_right_but_keep_the_last_two() {
        let hints = ["j/k", "a add", "? help", "q quit"];

        assert_eq!(
            hint_text(&hints, 28).as_deref(),
            Some(" j/k  a add  ? help  q quit ")
        );
        assert_eq!(
            hint_text(&hints, 27).as_deref(),
            Some(" j/k  ? help  q quit ")
        );
        assert_eq!(hint_text(&hints, 16).as_deref(), Some(" ? help  q quit "));
        assert_eq!(hint_text(&hints, 15), None);
    }
}
