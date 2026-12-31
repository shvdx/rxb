use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use unicode_width::UnicodeWidthStr;

use super::{Choice, Mode, Tab, View, mouse::Sheet};
use crate::{
    db::{State, Task},
    detail, frame,
    input::Input,
    open_subs_note,
    page::Page,
    row::{Cell, Row},
    style::{UNREAD_COLOR, color_of, state_name},
    text::{ago, cut_line, pad, shorten, wrap},
    tree::{Branch, Columns, branches, group_name, root_count, title_note},
};

const TABS: [(Tab, &str); 2] = [(Tab::Open, "Open"), (Tab::Closed, "Closed")];

const LIST_ROWS_MIN: u16 = 8;
const CHOICE_ROWS_MAX: usize = 8;

const TITLE_WIDTH_MIN: usize = 24;
const SUB_TITLE_WIDTH_MIN: usize = 12;
const STATUS_WIDTH_MIN: usize = 8;
const MARK_COLS: usize = 3;

const LIST_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "space done",
    "c close",
    "b/t/s/r move",
    "a add",
    "A sub-issue",
    "e edit",
    "/ find",
    "p project",
    "J/K reorder",
    "tab tabs",
    "? help",
    "q quit",
];

const CLOSED_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "space reopen",
    "c close as",
    "/ find",
    "p project",
    "tab tabs",
    "? help",
    "q quit",
];

const PAGE_HINTS: &[&str] = &[
    "esc back",
    "e edit",
    "m comment",
    "space done",
    "c close",
    "b/t/s/r move",
    "A sub-issue",
    "j/k",
    "a edit comment",
    "d d delete comment",
    "? help",
    "q quit",
];

const CLOSED_PAGE_HINTS: &[&str] = &[
    "esc back",
    "e edit",
    "m comment",
    "space reopen",
    "c close as",
    "j/k",
    "a edit comment",
    "d d delete comment",
    "? help",
    "q quit",
];

const SUB_HINTS: &[&str] = &[
    "esc back",
    "enter open",
    "e edit",
    "m comment",
    "c close",
    "b/t/s/r move",
    "j/k",
    "? help",
    "q quit",
];

const CHOOSE_HINTS: &[&str] = &["j/k", "enter choose", "esc cancel"];
const WRITE_HINTS: &[&str] = &["enter save", "esc cancel"];
const SEARCH_HINTS: &[&str] = &["enter keep", "esc clear"];
const DELETE_HINTS: &[&str] = &["d delete", "esc cancel"];
const HELP_HINTS: &[&str] = &["j/k scroll", "esc close"];

pub fn draw(frame: &mut Frame, view: &mut View) {
    let area = frame.area();
    let hints = hints(view);
    let status = status(view, hints, area.width.into());
    let block = frame::outer(tab_line(view), &status, hints, area.width);
    let inside = block.inner(area);

    frame.render_widget(block, area);
    draw_inside(frame, view, inside);

    if let Mode::Help { top } = &mut view.mode {
        frame::draw_help(frame, top);
    }
}

pub fn tab_line(view: &View) -> Line<'static> {
    let [green, yellow, ..] = theme::tints().tab_bands;
    let mut spans = vec![Span::raw(" ")];

    for ((tab, name), (bg, text)) in TABS.into_iter().zip([yellow, green]) {
        let (style, dot) = if tab == view.tab {
            let style = Style::new().fg(text).bg(bg).bold();
            (style, style)
        } else {
            (Style::new(), Style::new().fg(UNREAD_COLOR))
        };

        let unread = match tab {
            Tab::Open => view.unread_open,
            Tab::Closed => view.unread_closed,
        };

        spans.push(Span::styled(format!(" {name} "), style));

        if unread > 0 {
            spans.push(Span::styled(format!("●{unread} "), dot));
        }

        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

fn status(view: &View, hints: &[&str], width: usize) -> String {
    let whole = summary(view);
    let room = width.saturating_sub(4);

    if let Some(message) = message(view) {
        return if whole.width() <= room {
            whole
        } else {
            shorten(message, room)
        };
    }

    let last_hints = frame::LAST_HINTS.join("  ").width() + 3;
    let beside_hints = room.saturating_sub(last_hints);

    if hints.ends_with(&frame::LAST_HINTS) && beside_hints >= STATUS_WIDTH_MIN {
        shorten(&whole, beside_hints)
    } else {
        shorten(&whole, room)
    }
}

fn message(view: &View) -> Option<&str> {
    let notice = view.notice.as_ref().filter(|_| view.page.is_none());

    view.said.as_ref().or(notice).map(String::as_str)
}

pub fn summary(view: &View) -> String {
    let said = view.said.as_ref();
    let said = said.map_or(String::new(), |said| format!(" · {said}"));

    format!("{}{said}", place(view))
}

fn place(view: &View) -> String {
    if let Some(page) = &view.page {
        if let Some(sub) = page.picked_sub() {
            let state = state_name(sub.state);

            return format!("{} › {} · {state}", page.task.id, sub.id);
        }

        let state = named_state(&page.task, page.task.state);

        return format!("{} · {state}", page.task.id);
    }

    let mut parts = Vec::new();

    if let Some(project) = &view.only {
        parts.push(project.name.clone());
    }

    parts.push(format!("{} open", view.open_count));
    parts.push(format!("{} closed", view.closed_count));

    if !view.find.is_empty() && matches!(view.mode, Mode::List) {
        parts.push(format!("/{} · esc clears", view.find));
    }

    parts.extend(view.notice.clone());

    parts.join(" · ")
}

pub fn named_state(task: &Task, state: State) -> String {
    let note = open_subs_note(task, state).map_or(String::new(), |note| format!(", {note}"));

    format!("{}{note}", state_name(state))
}

fn hints(view: &View) -> &'static [&'static str] {
    let page_state = view.page.as_ref().map(|page| page.task.state);
    let sub = view.page.as_ref().and_then(Page::picked_sub);

    match view.mode {
        Mode::List if sub.is_some() => SUB_HINTS,
        Mode::List if page_state.is_some_and(State::is_closed) => CLOSED_PAGE_HINTS,
        Mode::List if page_state.is_some() => PAGE_HINTS,
        Mode::List if view.tab == Tab::Closed => CLOSED_HINTS,
        Mode::List => LIST_HINTS,
        Mode::Choose { .. } => CHOOSE_HINTS,
        Mode::Write { .. } => WRITE_HINTS,
        Mode::Search(_) => SEARCH_HINTS,
        Mode::Delete { .. } => DELETE_HINTS,
        Mode::Help { .. } => HELP_HINTS,
    }
}

fn draw_inside(frame: &mut Frame, view: &mut View, area: Rect) {
    let (foot_lines, cursor) = foot_lines(view, area.width.into(), area.height.into());
    let foot_height = u16::try_from(foot_lines.len()).unwrap_or(u16::MAX);
    let has_gap = foot_height > 0 && foot_height.saturating_add(1) < area.height;

    let [above, _, foot] = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(has_gap.into()),
        Constraint::Length(foot_height),
    ])
    .areas(area);

    match &mut view.page {
        Some(page) => {
            let follows_picked = !view.marking.leads();
            let rows = page.fit(above.width.into(), above.height.into(), follows_picked);

            view.sheet = Sheet::new(above, page.top, rows);
            view.detail = Sheet::default();
        }
        None => draw_list(frame, view, above),
    }

    view.draw_sheets(frame);

    frame.render_widget(Paragraph::new(foot_lines), foot);

    if let Some(column) = cursor
        && foot.height > 0
    {
        frame.set_cursor_position((foot.x + column, foot.y));
    }
}

fn foot_lines(view: &View, width: usize, height: usize) -> (Vec<Line<'static>>, Option<u16>) {
    let mut lines = Vec::new();
    let mut cursor = None;

    match &view.mode {
        Mode::List | Mode::Help { .. } => {}
        Mode::Choose {
            question,
            choices,
            picked,
        } => {
            lines.push(Line::from(question.clone()).bold());
            lines.extend(choice_lines(
                choices,
                *picked,
                width,
                height.saturating_sub(2),
            ));
        }
        Mode::Write { target, input } => {
            let (line, column) = input_line(&target.label(), input, width);

            cursor = column;
            lines.push(line);
        }
        Mode::Search(input) => {
            let (line, column) = input_line(" / ", input, width);

            cursor = column;
            lines.push(line);
        }
        Mode::Delete { name, .. } => {
            let name = shorten(name, width.saturating_sub(" delete ? ".width()));

            lines.push(Line::from(format!(" delete {name}?")).bold());
        }
    }

    if let Some(error) = view.read_error.as_ref().or(view.action_error.as_ref()) {
        let rows = wrap(error, width.saturating_sub(2)).into_iter();
        lines.extend(rows.map(|row| Line::from(format!(" {row}")).fg(Color::Red)));
    }

    (lines, cursor)
}

fn choice_lines(
    choices: &[Choice],
    picked: usize,
    width: usize,
    room: usize,
) -> Vec<Line<'static>> {
    let key_width = choices.iter().map(|choice| choice.label().0.width()).max();

    let count = room.clamp(1, CHOICE_ROWS_MAX);
    let top = (picked + 1).saturating_sub(count);
    let visible = choices.iter().enumerate().skip(top).take(count);

    visible
        .map(|(index, choice)| {
            let (key, name) = choice.label();
            let key = pad(key, key_width.unwrap_or(0));
            let text = Span::from(format!("{key}   {name}"));

            cut_line(picked_line(text, Color::Magenta, index == picked), width)
        })
        .collect()
}

fn picked_line(text: Span<'static>, color: Color, is_picked: bool) -> Line<'static> {
    if is_picked {
        Line::from(vec![Span::from(" ▌ ").fg(color), text.bold()])
    } else {
        Line::from(vec![Span::from("   "), text])
    }
}

fn input_line(label: &str, input: &Input, width: usize) -> (Line<'static>, Option<u16>) {
    let room = width.saturating_sub(label.width() + 1);
    let (text, column) = input.visible(room);
    let column = (label.width() + column).min(width.saturating_sub(1));

    (
        Line::from(format!("{label}{text}")),
        u16::try_from(column).ok(),
    )
}

fn draw_list(frame: &mut Frame, view: &mut View, area: Rect) {
    let detail_rows = match view.tasks.get(view.picked) {
        Some(task) => detail::rows(task, area.width.into()),
        None => Vec::new(),
    };

    let rows_needed = 1 + LIST_ROWS_MIN + detail::HEIGHT;
    let has_detail = !detail_rows.is_empty() && area.height >= rows_needed;
    let detail_height = if has_detail { detail::HEIGHT } else { 0 };

    let [labels, body, detail] = Layout::vertical([
        Constraint::Length(u16::from(area.height > 1)),
        Constraint::Min(0),
        Constraint::Length(detail_height),
    ])
    .areas(area);

    let columns = fitted_columns(&view.tasks, body.width.into());
    let (rows, picked_row) = body_rows(view, &columns);

    view.list_rows = body.height.into();
    view.top = if view.marking.is_held {
        view.top.min(rows.len().saturating_sub(view.list_rows))
    } else {
        scroll_top(view.top, picked_row, rows.len(), view.list_rows)
    };

    view.sheet = Sheet::new(body, view.top, rows);
    view.detail = Sheet::new(detail, 0, detail_rows);

    frame.render_widget(date_labels(&columns), labels);
}

fn fitted_columns(tasks: &[Task], width: usize) -> Columns {
    let mut columns = Columns::of(tasks);
    let room = |columns: &Columns| width.saturating_sub(MARK_COLS + columns.width_beside_title());
    let title_min = columns.title.min(TITLE_WIDTH_MIN);

    if columns.updated > 0 {
        columns.updated = columns.updated.max("updated".width());
    }

    if room(&columns) < title_min {
        columns.created = 0;
    }

    if room(&columns) < title_min {
        columns.updated = 0;
    }

    if room(&columns) < title_min {
        columns.drop_project(tasks);
    }

    if room(&columns) < title_min.min(SUB_TITLE_WIDTH_MIN) {
        columns.project = 0;
    }

    columns.title = columns.title.min(room(&columns));

    columns
}

fn body_rows(view: &View, columns: &Columns) -> (Vec<Row>, usize) {
    if view.tasks.is_empty() {
        let hint = match (view.find.is_empty(), view.tab) {
            (false, _) => " nothing matches",
            (true, Tab::Open) => " no open tasks, press a to add one",
            (true, Tab::Closed) => " nothing closed yet",
        };

        return (vec![Row::bare(hint)], 0);
    }

    let branches = branches(&view.tasks);

    let mut rows = Vec::new();
    let mut picked_at = 0;
    let mut heading = None;

    for (index, (task, branch)) in view.tasks.iter().zip(&branches).enumerate() {
        if *branch == Branch::Root && heading != Some(task.state) {
            if heading.is_some() {
                rows.push(Row::bare(""));
            }

            let count = root_count(&view.tasks, &branches, task.state);
            rows.push(Row::bare(heading_line(task.state, count)));
            heading = Some(task.state);
        }

        let is_picked = index == view.picked;

        if is_picked {
            picked_at = rows.len();
        }

        rows.push(Row {
            item: Some(index),
            ..task_row(task, *branch, columns, is_picked)
        });
    }

    (rows, picked_at)
}

fn heading_line(state: State, count: usize) -> Line<'static> {
    let name = group_name(state);

    Line::from(vec![
        Span::styled(format!(" {name}"), Style::new().fg(color_of(state)).bold()),
        Span::from(format!(" {count}")),
    ])
}

fn task_row(task: &Task, branch: Branch, columns: &Columns, is_picked: bool) -> Row {
    let color = color_of(task.state);

    let note_width = title_note(task, branch).width();
    let title = shorten(
        &task.title,
        columns.title_of(branch).saturating_sub(note_width),
    );
    let [text, note, last] = columns.cells(task, branch, &title);
    let dates = columns.dates(&task.created, &ago(task.updated));

    let last = Span::from(last);
    let last = match branch {
        Branch::Root if is_picked => last.bold(),
        Branch::Root => last,
        Branch::Middle | Branch::Last => last.fg(color),
    };

    let id = &text[branch.mark().len()..text.len() - title.len()];
    let cells = [(id, task.id.as_str()), (&title, &task.title)];
    let cells = cells.map(|(shown, source)| Cell { shown, source });

    let lead = MARK_COLS + branch.mark().width();
    let copied = Row::cells(Line::default(), lead, &cells);

    let mut line = picked_line(text.clone().into(), color, is_picked);

    if task.is_unread {
        let mark = if is_picked { " ▌" } else { "  " };

        line.spans[0] = Span::from(mark).fg(color);
        line.spans.insert(1, Span::from("●").fg(UNREAD_COLOR));
    }

    line.push_span(Span::styled(note, theme::muted()));
    line.push_span(last);
    line.push_span(Span::styled(dates, theme::muted()));

    Row { line, ..copied }
}

fn scroll_top(top: usize, picked_line: usize, count: usize, height: usize) -> usize {
    let lowest = (picked_line + 1).saturating_sub(height);
    let highest = picked_line.saturating_sub(1).max(lowest);

    top.min(count.saturating_sub(height)).clamp(lowest, highest)
}

fn date_labels(columns: &Columns) -> Line<'static> {
    let before = MARK_COLS + columns.id + columns.title + columns.project + 6;
    let labels = columns.dates("created", "updated");

    Line::styled(format!("{}{labels}", " ".repeat(before)), theme::muted())
}
