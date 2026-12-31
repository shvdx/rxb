use super::*;

use open::{Markdown, MarkdownSpot};
use text::{Drag, Pane, Released};
use theme::Tints;

pub type PageItem = (Range<usize>, OverviewItem);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewItem {
    Top,
    Note(usize),
    Comment(usize, usize),
    Draft(usize),
}

pub struct OverviewPage {
    pub lines: Vec<Line<'static>>,
    pub items: Vec<PageItem>,
    texts: Vec<PageText>,

    pub width: usize,
    tints: Tints,

    drag: Drag<MarkdownSpot>,
    held: Option<Held>,
}

struct PageText {
    lines: Range<usize>,
    indent: usize,
    markdown: Markdown,
}

#[derive(Debug, Clone, Copy)]
struct Held {
    text: usize,
    origin: Position,
    is_down: bool,
    was_picked: bool,
}

impl OverviewPage {
    pub fn new(width: usize) -> OverviewPage {
        OverviewPage {
            lines: Vec::new(),
            items: Vec::new(),
            texts: Vec::new(),

            width,
            tints: palette::tints(),

            drag: Drag::default(),
            held: None,
        }
    }

    pub fn is_fresh(&self, width: usize) -> bool {
        self.width == width && self.tints == palette::tints()
    }

    pub fn push_markdown(&mut self, source: &str, indent: usize) -> bool {
        let cols = self.width.saturating_sub(indent + 1).max(1);
        let markdown = Markdown::new(source, cols);
        let start = self.lines.len();

        for mut line in markdown.lines() {
            line.spans.insert(0, Span::raw(" ".repeat(indent)));
            self.lines.push(line);
        }

        let lines = start..self.lines.len();

        if lines.is_empty() {
            return false;
        }

        self.texts.push(PageText {
            lines,
            indent,
            markdown,
        });

        true
    }

    pub fn press(
        &mut self,
        nav: &mut OverviewNav,
        line: usize,
        left: u16,
        pointer: Position,
    ) -> bool {
        let on_line = |text: &PageText| text.lines.contains(&line);
        let Some(text) = self.texts.iter().position(on_line) else {
            return false;
        };

        let row = (line - nav.top) as u16;
        let origin = Position::new(left, pointer.y - row);

        self.held = Some(Held {
            text,
            origin,
            is_down: true,
            was_picked: nav.pick_line(&self.items, line) == Some(true),
        });

        let spot = self.spot_at(nav, pointer);

        self.drag.press(pointer, spot);

        true
    }

    pub fn drag_to(&mut self, nav: &OverviewNav, pointer: Position) {
        if self.drag.move_to(pointer)
            && let Some(spot) = self.spot_at(nav, pointer)
        {
            self.drag.select_to(spot);
        }
    }

    pub fn scroll(&mut self, nav: &mut OverviewNav) -> bool {
        let Some(step) = self.pane(nav).and_then(|pane| self.drag.scroll(pane)) else {
            return false;
        };

        nav.top = if step.is_down {
            nav.top + 1
        } else {
            nav.top - 1
        };

        if let Some(spot) = self.spot_at(nav, step.pointer) {
            self.drag.select_to(spot);
        }

        true
    }

    pub fn wait(&self, nav: &OverviewNav) -> Duration {
        self.pane(nav)
            .map_or(Duration::MAX, |pane| self.drag.wait(pane))
    }

    pub fn release(&mut self) -> bool {
        let was_picked = self.held.as_mut().is_some_and(|held| {
            held.is_down = false;
            held.was_picked
        });

        matches!(self.drag.release(), Released::Click(_)) && was_picked
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some_and(|held| held.is_down)
    }

    pub fn clear_selection(&mut self) -> bool {
        let had_selection = self.drag.selection.is_some();

        self.drag = Drag::default();
        self.held = None;

        had_selection
    }

    pub fn selected_text(&self) -> String {
        let text = self.held.map(|held| &self.texts[held.text]);
        let Some((text, selection)) = text.zip(self.drag.selection.as_ref()) else {
            return String::new();
        };

        text.markdown.selected_text(selection)
    }

    fn pane(&self, nav: &OverviewNav) -> Option<Pane> {
        let held = self.held?;
        let lines = &self.texts[held.text].lines;

        Some(Pane {
            area: Rect::new(held.origin.x, held.origin.y, 1, nav.rows as u16),
            can_go_up: nav.top > lines.start,
            can_go_down: nav.top + nav.rows < lines.end,
        })
    }

    fn spot_at(&self, nav: &OverviewNav, pointer: Position) -> Option<MarkdownSpot> {
        let Held { text, origin, .. } = self.held?;
        let PageText {
            lines,
            indent,
            markdown,
        } = &self.texts[text];

        let past_end = Some(usize::MAX);
        let col = pointer.x.checked_sub(origin.x + *indent as u16);
        let (line, col) = match pointer.y.checked_sub(origin.y).map(usize::from) {
            None => (nav.top, None),
            Some(row) if row >= nav.rows => ((nav.top + nav.rows).saturating_sub(1), past_end),
            Some(row) => (nav.top + row, col.map(usize::from)),
        };

        Some(if line < lines.start {
            markdown.spot_at(0, None)
        } else if line >= lines.end {
            markdown.spot_at(lines.len() - 1, past_end)
        } else {
            markdown.spot_at(line - lines.start, col)
        })
    }

    fn mark_selected(&self, frame: &mut Frame, area: Rect, top: usize) {
        let text = self.held.map(|held| &self.texts[held.text]);
        let Some((text, selection)) = text.zip(self.drag.selection.as_ref()) else {
            return;
        };

        for (y, line) in (area.y..area.bottom()).zip(top..text.lines.end) {
            let Some(nth) = line.checked_sub(text.lines.start) else {
                continue;
            };

            let Some(cols) = text.markdown.selected_cols(selection, nth) else {
                continue;
            };

            let marked = Rect {
                x: area.x + (1 + text.indent + cols.start) as u16,
                y,
                width: cols.len() as u16,
                height: 1,
            };

            tint(frame, marked.intersection(area), palette::tints().select);
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OverviewNav {
    at: usize,
    top: usize,
    pub rows: usize,
    pub cols: usize,
}

impl OverviewNav {
    pub fn top(&self) -> usize {
        self.top
    }

    pub fn at(&self, count: usize) -> usize {
        assert!(count > 0);

        self.at.min(count - 1)
    }

    pub fn walk(&mut self, items: &[PageItem], code: KeyCode) -> bool {
        let ranges: Vec<Range<usize>> = items.iter().map(|(range, _)| range.clone()).collect();
        let last = items.len() - 1;

        self.at = self.at(items.len());

        match code {
            KeyCode::Char('j') | KeyCode::Down => {
                (self.at, self.top) = page_step(&ranges, self.at, self.top, self.rows, true);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                (self.at, self.top) = page_step(&ranges, self.at, self.top, self.rows, false);
            }
            KeyCode::Char('g') | KeyCode::Home => (self.at, self.top) = (0, 0),
            KeyCode::Char('G') | KeyCode::End => {
                self.at = last;
                self.top = shown_top(&ranges[last], usize::MAX, self.rows);
            }
            _ => return false,
        }

        true
    }

    pub fn pick_line(&mut self, items: &[PageItem], line: usize) -> Option<bool> {
        let at = items.iter().position(|(range, _)| range.contains(&line))?;
        let was_picked = self.at == at;

        self.at = at;

        Some(was_picked)
    }
}

pub fn overview_key(nav: &mut OverviewNav, items: &[PageItem], code: KeyCode) -> PullFlow {
    assert!(!items.is_empty());

    if nav.walk(items, code) {
        return PullFlow::Done;
    }

    match code {
        KeyCode::Enter => match items[nav.at].1 {
            item @ (OverviewItem::Comment(..) | OverviewItem::Draft(_)) => {
                return PullFlow::Jump(item);
            }
            OverviewItem::Top | OverviewItem::Note(_) => {}
        },
        KeyCode::Char('a') => return PullFlow::Amend(items[nav.at].1),
        KeyCode::Char('d') => {
            if let OverviewItem::Draft(draft) = items[nav.at].1 {
                return PullFlow::Delete(draft);
            }
        }
        KeyCode::Esc => return PullFlow::Close,
        _ => {}
    }

    PullFlow::Done
}

fn page_step(
    ranges: &[Range<usize>],
    at: usize,
    top: usize,
    height: usize,
    down: bool,
) -> (usize, usize) {
    assert!(at < ranges.len());

    let item = &ranges[at];

    if down {
        if item.end > top + height {
            return (at, top + 1);
        }

        if at + 1 == ranges.len() {
            return (at, top);
        }

        return (at + 1, shown_top(&ranges[at + 1], top, height));
    }

    if item.start < top {
        return (at, top - 1);
    }

    if at == 0 {
        return (at, top);
    }

    (at - 1, shown_top(&ranges[at - 1], top, height))
}

fn shown_top(range: &Range<usize>, top: usize, height: usize) -> usize {
    if range.len() <= height {
        return top.min(range.start).max(range.end.saturating_sub(height));
    }

    top.clamp(range.start, range.end - height)
}

pub fn converse_template(number: u32) -> String {
    assert!(number > 0);

    format!("\n# Comment on #{number}; it posts right away.\n{COMMENT_HEAD}\n")
}

pub fn draw_overview(frame: &mut Frame, area: Rect, page: &OverviewPage, nav: &mut OverviewNav) {
    let keeps_top = page.is_held() || page.drag.selection.is_some();

    draw_items(frame, area, &page.lines, &page.items, nav, keeps_top);
    page.mark_selected(frame, area, nav.top);
}

pub fn draw_items(
    frame: &mut Frame,
    area: Rect,
    lines: &[Line<'_>],
    items: &[PageItem],
    nav: &mut OverviewNav,
    keeps_top: bool,
) {
    let height = area.height as usize;

    assert!(!items.is_empty());

    nav.rows = height;
    nav.cols = (area.width as usize).saturating_sub(1);
    nav.at = nav.at.min(items.len() - 1);

    let (range, item) = items[nav.at].clone();

    if !keeps_top {
        nav.top = shown_top(&range, nav.top, height);
    }

    nav.top = nav.top.min(lines.len().saturating_sub(height));

    let text = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(1),
        ..area
    };
    let bar = Line::styled("▌", Style::new().fg(Color::Blue));

    for (y, at) in (text.y..text.bottom()).zip(nav.top..lines.len()) {
        frame.render_widget(lines[at].clone(), row_rect(text, y));

        if item != OverviewItem::Top && range.contains(&at) {
            frame.render_widget(
                bar.clone(),
                Rect {
                    width: 1,
                    ..row_rect(area, y)
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_walk_items_and_scroll_through_tall_ones() {
        let ranges = [0..3, 4..14, 15..16];

        assert_eq!(page_step(&ranges, 0, 0, 5, true), (1, 4));
        assert_eq!(page_step(&ranges, 1, 4, 5, true), (1, 5));
        assert_eq!(page_step(&ranges, 1, 9, 5, true), (2, 11));
        assert_eq!(page_step(&ranges, 2, 12, 5, true), (2, 12));
        assert_eq!(page_step(&ranges, 2, 12, 5, false), (1, 9));
        assert_eq!(page_step(&ranges, 1, 9, 5, false), (1, 8));
        assert_eq!(page_step(&ranges, 1, 4, 5, false), (0, 0));
        assert_eq!(page_step(&ranges, 0, 0, 5, false), (0, 0));
    }

    #[test]
    fn a_shown_item_stays_in_view() {
        assert_eq!(shown_top(&(4..6), 0, 5), 1);
        assert_eq!(shown_top(&(4..6), 9, 5), 4);
        assert_eq!(shown_top(&(4..6), 3, 5), 3);
        assert_eq!(shown_top(&(4..14), 0, 5), 4);
        assert_eq!(shown_top(&(4..14), 99, 5), 9);
    }

    #[test]
    fn enter_jumps_only_from_review_comments() {
        let items = [
            (0..2, OverviewItem::Top),
            (3..4, OverviewItem::Note(0)),
            (4..6, OverviewItem::Comment(7, 0)),
        ];
        let mut nav = OverviewNav {
            rows: 10,
            ..OverviewNav::default()
        };

        assert_eq!(
            overview_key(&mut nav, &items, KeyCode::Enter),
            PullFlow::Done
        );
        assert_eq!(
            overview_key(&mut nav, &items, KeyCode::Char('G')),
            PullFlow::Done
        );
        assert_eq!(
            overview_key(&mut nav, &items, KeyCode::Enter),
            PullFlow::Jump(OverviewItem::Comment(7, 0))
        );
        assert_eq!(
            overview_key(&mut nav, &items, KeyCode::Char('k')),
            PullFlow::Done
        );
        assert_eq!(
            overview_key(&mut nav, &items, KeyCode::Enter),
            PullFlow::Done
        );
        assert_eq!(
            overview_key(&mut nav, &items, KeyCode::Esc),
            PullFlow::Close
        );
    }

    const LEFT: u16 = 2;
    const TOP: u16 = 5;

    fn page(sources: &[&str]) -> OverviewPage {
        let mut page = OverviewPage::new(24);

        for source in sources {
            let start = page.lines.len();

            page.lines.push(Line::raw("al · 1 hour ago"));
            page.push_markdown(source, NOTE_INDENT);
            page.items
                .push((start..page.lines.len(), OverviewItem::Note(0)));
            page.lines.push(Line::raw(""));
        }

        page
    }

    fn dragged(page: &mut OverviewPage, nav: &mut OverviewNav, from: (u16, u16), to: (u16, u16)) {
        let at = |(x, y): (u16, u16)| Position::new(LEFT + x, TOP + y);

        page.clear_selection();
        assert!(page.press(nav, nav.top + usize::from(from.1), LEFT, at(from)));
        page.drag_to(nav, at(to));
    }

    #[test]
    fn a_selection_stays_in_the_text_it_started_in() {
        let mut page = page(&["one two", "```rs\nlet a;\nlet b;\n```\n\nend"]);
        let mut nav = OverviewNav {
            rows: 12,
            cols: 24,
            ..OverviewNav::default()
        };
        let shown: Vec<String> = page.lines.iter().map(Line::to_string).collect();

        assert_eq!(shown[1], "  one two");
        assert!(shown[4].starts_with("  ╭ rs"), "{shown:?}");
        assert!(shown[5].contains("let a;"), "{shown:?}");

        for (from, to, wanted) in [
            ((6, 1), (8, 1), "two"),
            ((6, 1), (0, 9), "two"),
            ((4, 1), (0, 0), "one"),
            ((4, 5), (23, 6), "let a;\nlet b;"),
            ((0, 8), (0, 0), "let a;\nlet b;"),
        ] {
            dragged(&mut page, &mut nav, from, to);
            assert_eq!(page.selected_text(), wanted, "{from:?} to {to:?}");
            assert!(!page.release());
        }

        assert!(page.clear_selection());
        assert!(!page.clear_selection());
        assert!(!page.press(&mut nav, 0, LEFT, Position::new(LEFT, TOP)));
    }

    #[test]
    fn a_second_click_on_a_text_is_told_when_it_ends() {
        let mut page = page(&["one", "two"]);
        let mut nav = OverviewNav {
            rows: 9,
            ..OverviewNav::default()
        };
        let mut click = |line: usize, moves: bool| {
            let from = (2, line as u16);

            dragged(&mut page, &mut nav, from, (2 + u16::from(moves), from.1));
            page.release()
        };

        assert!(!click(4, false));
        assert!(click(4, false));
        assert!(!click(4, true));
        assert!(!click(1, false));
        assert!(click(1, false));
    }

    #[test]
    fn dragging_past_an_edge_scrolls_to_the_end_of_the_text() {
        let mut page = page(&["a\nb\nc\nd\ne\nf", "next"]);
        let mut nav = OverviewNav {
            rows: 3,
            ..OverviewNav::default()
        };

        dragged(&mut page, &mut nav, (2, 1), (2, 3));

        for _ in 0..9 {
            page.drag.scrolled_at -= text::DRAG_SCROLL;
            page.scroll(&mut nav);
        }

        assert_eq!(nav.top, 4);
        assert_eq!(page.wait(&nav), Duration::MAX);
        assert_eq!(page.selected_text(), "a\nb\nc\nd\ne\nf");

        let shrunk = OverviewNav::default();

        page.drag_to(&shrunk, Position::new(LEFT, TOP + 1));
        assert_eq!(page.selected_text(), "a");
    }

    #[test]
    fn what_is_marked_is_what_is_copied() {
        let mut page = page(&[
            "x",
            "- one two three four five\n\n```\nlong_code_that_wraps\n```",
        ]);
        let mut nav = OverviewNav::default();
        let area = Rect::new(LEFT - 1, TOP, 25, 14);
        let mut terminal = Terminal::new(TestBackend::new(40, 24)).unwrap();

        let mut marked = |page: &OverviewPage, nav: &mut OverviewNav| -> String {
            let drawn = terminal.draw(|frame| draw_overview(frame, area, page, nav));
            let buffer = drawn.unwrap().buffer.clone();
            let select = palette::tints().select;

            area.positions()
                .filter(|&at| buffer[at].bg == select)
                .map(|at| buffer[at].symbol())
                .collect()
        };

        assert_eq!(marked(&page, &mut nav), "");

        dragged(&mut page, &mut nav, (8, 4), (9, 8));

        let plain = |text: &str| text.replace([' ', '\n'], "");
        let text = page.selected_text();

        assert!(text.contains("long_"), "{text:?}");
        assert_eq!(plain(&marked(&page, &mut nav)), plain(&text));
    }

    #[test]
    fn a_clicked_line_picks_its_item_and_reports_a_second_click() {
        let items = [
            (0..2, OverviewItem::Top),
            (3..5, OverviewItem::Note(0)),
            (5..8, OverviewItem::Comment(0, 0)),
        ];
        let mut nav = OverviewNav::default();

        assert_eq!(nav.pick_line(&items, 6), Some(false));
        assert_eq!(nav.pick_line(&items, 7), Some(true));
        assert_eq!(nav.pick_line(&items, 2), None);
        assert_eq!(nav.pick_line(&items, 9), None);
        assert_eq!(nav.pick_line(&items, 3), Some(false));
    }
}
