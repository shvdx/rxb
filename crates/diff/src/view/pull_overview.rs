use super::*;

use std::ops::Range;

pub type PageItem = (Range<usize>, OverviewItem);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewItem {
    Top,
    Note,
    Comment(usize),
    Draft(usize),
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
            item @ (OverviewItem::Comment(_) | OverviewItem::Draft(_)) => {
                return PullFlow::Jump(item);
            }
            OverviewItem::Top | OverviewItem::Note => {}
        },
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

pub fn draw_overview(
    frame: &mut Frame,
    area: Rect,
    page: (Vec<Line<'_>>, Vec<PageItem>),
    nav: &mut OverviewNav,
) {
    let (lines, items) = page;
    let height = area.height as usize;

    assert!(!items.is_empty());

    nav.rows = height;
    nav.cols = (area.width as usize).saturating_sub(1);
    nav.at = nav.at.min(items.len() - 1);

    let (range, item) = items[nav.at].clone();

    nav.top = shown_top(&range, nav.top, height).min(lines.len().saturating_sub(height));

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
            (3..4, OverviewItem::Note),
            (4..6, OverviewItem::Comment(7)),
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
            PullFlow::Jump(OverviewItem::Comment(7))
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

    #[test]
    fn a_clicked_line_picks_its_item_and_reports_a_second_click() {
        let items = [
            (0..2, OverviewItem::Top),
            (3..5, OverviewItem::Note),
            (5..8, OverviewItem::Comment(0)),
        ];
        let mut nav = OverviewNav::default();

        assert_eq!(nav.pick_line(&items, 6), Some(false));
        assert_eq!(nav.pick_line(&items, 7), Some(true));
        assert_eq!(nav.pick_line(&items, 2), None);
        assert_eq!(nav.pick_line(&items, 9), None);
        assert_eq!(nav.pick_line(&items, 3), Some(false));
    }
}
