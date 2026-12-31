use std::{iter, mem, ops::Range, rc::Rc};

use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

use crate::{
    age_of,
    db::{Activity, Entry, Task},
    detail::about_row,
    drawn::Drawn,
    row::{Cell, Row},
    style::{UNREAD_COLOR, color_of, state_name},
    text::shorten,
    tree::{sub_cells, subs_heading},
};

const TEXT_WIDTH_MAX: usize = 100;
const BAR: &str = "│ ";

const AUTHOR_COLORS: [Color; 4] = [Color::Magenta, Color::Blue, Color::Green, Color::Yellow];

pub struct Page {
    pub task: Task,
    pub subs: Vec<Task>,
    pub activity: Vec<Activity>,
    fresh: Vec<i64>,
    me: String,

    pub picked: usize,
    pub top: usize,
    height: usize,
    items: Vec<Range<usize>>,
    drawn: Vec<Rc<Drawn>>,
}

impl Page {
    pub fn new(task: Task, activity: Vec<Activity>, me: &str) -> Page {
        let mut page = Page {
            task,
            subs: Vec::new(),
            activity: Vec::new(),
            fresh: Vec::new(),
            me: me.to_owned(),

            picked: 0,
            top: 0,
            height: 0,
            items: Vec::new(),
            drawn: Vec::new(),
        };

        page.set_activity(activity);

        page
    }

    pub fn set_activity(&mut self, activity: Vec<Activity>) {
        self.fresh
            .retain(|id| activity.iter().any(|entry| entry.id == *id));

        let unread = activity.iter().filter(|entry| entry.is_unread);
        let fresh = unread
            .map(|entry| entry.id)
            .filter(|id| !self.fresh.contains(id));

        self.fresh.extend(fresh.collect::<Vec<_>>());

        self.activity = activity;
    }

    pub fn newest_unread(&self) -> Option<i64> {
        let unread = self.activity.iter().filter(|entry| entry.is_unread);

        unread.map(|entry| entry.id).max()
    }

    pub fn set_subs(&mut self, subs: Vec<Task>) {
        let picked_id = self.picked_sub().map(|sub| sub.id.clone());
        let entry = self.picked.checked_sub(self.subs.len() + 1);

        self.subs = subs;

        if let Some(entry) = entry {
            self.picked = entry + self.subs.len() + 1;
        } else if let Some(id) = picked_id {
            let index = self.subs.iter().position(|sub| sub.id == id);
            self.picked = index.map_or(0, |index| index + 1);
        }
    }

    pub fn picked_sub(&self) -> Option<&Task> {
        self.sub_at(self.picked)
    }

    pub fn sub_at(&self, item: usize) -> Option<&Task> {
        self.subs.get(item.checked_sub(1)?)
    }

    pub fn picked_activity(&self) -> Option<&Activity> {
        self.activity
            .get(self.picked.checked_sub(self.subs.len() + 1)?)
    }

    fn last_item(&self) -> usize {
        self.subs.len() + self.activity.len()
    }

    pub fn go_top(&mut self) {
        (self.picked, self.top) = (0, 0);
    }

    pub fn go_bottom(&mut self) {
        (self.picked, self.top) = (self.last_item(), usize::MAX);
    }

    pub fn down(&mut self) {
        let bottom = self.top.saturating_add(self.height);
        let has_more = self
            .items
            .get(self.picked)
            .is_some_and(|item| item.end > bottom);

        if has_more {
            self.top += 1;
        } else if self.picked < self.last_item() {
            self.picked += 1;
            self.show_picked();
        }
    }

    pub fn up(&mut self) {
        let has_more = self
            .items
            .get(self.picked)
            .is_some_and(|item| item.start < self.top);

        if has_more {
            self.top -= 1;
        } else if self.picked > 0 {
            self.picked -= 1;
            self.show_picked();
        }
    }

    pub fn half_down(&mut self) {
        let target = self.top.saturating_add((self.height / 2).max(1));

        for _ in 0..self.height {
            if self.top >= target {
                break;
            }

            self.down();
        }
    }

    pub fn half_up(&mut self) {
        let target = self.top.saturating_sub((self.height / 2).max(1));

        for _ in 0..self.height {
            if self.top <= target && self.top > 0 {
                break;
            }

            self.up();
        }
    }

    fn show_picked(&mut self) {
        let Some(item) = self.items.get(self.picked) else {
            return;
        };

        if item.end > self.top.saturating_add(self.height) {
            self.top = item.end - self.height;
        }

        self.top = self.top.min(item.start);
    }

    pub fn fit(&mut self, width: usize, height: usize, follows_picked: bool) -> Vec<Row> {
        self.picked = self.picked.min(self.last_item());

        let rows = self.rows(width);

        self.height = height;
        self.top = self.top.min(rows.len().saturating_sub(height));

        if follows_picked && !self.is_picked_in_view() {
            self.show_picked();
        }

        rows
    }

    fn is_picked_in_view(&self) -> bool {
        let bottom = self.top + self.height;
        let picked = self.items.get(self.picked);

        picked.is_some_and(|item| item.start < bottom && item.end > self.top)
    }

    fn rows(&mut self, width: usize) -> Vec<Row> {
        let room = width.saturating_sub(2);
        let text_room = room.min(TEXT_WIDTH_MAX);

        self.draw_markdown(text_room);
        let mut drawn = self.drawn.iter();

        let mut rows = numbered(task_rows(&self.task, drawn.next(), text_room), 0);
        self.items.clear();

        if !self.subs.is_empty() {
            rows.extend([Row::gap(), heading(subs_heading(&self.task), room)]);
        }

        let subs = sub_rows(&self.subs, self.picked, room);

        for (index, row) in subs.into_iter().enumerate() {
            self.items.push(self.items_end()..rows.len());
            rows.extend(numbered(vec![row], index + 1));
        }

        rows.extend([Row::gap(), activity_heading(self.activity.len(), room)]);
        self.items.push(self.items_end()..rows.len());

        let others = self.others();

        for (index, activity) in self.activity.iter().enumerate() {
            let before = index.checked_sub(1).map(|index| &self.activity[index]);

            if before.is_some_and(|before| before.is_comment() || activity.is_comment()) {
                rows.push(Row::gap());
            }

            let item = index + self.subs.len() + 1;
            let is_picked = self.picked == item;
            let mark = if is_picked { "▌" } else { " " };
            let is_new = self.fresh.contains(&activity.id);
            let color = author_color(&others, &activity.author);

            let start = rows.len();
            let entry = activity_rows(activity, color, mark, is_new, &mut drawn);
            rows.extend(numbered(entry, item));
            self.items.push(start..rows.len());
        }

        rows
    }

    fn draw_markdown(&mut self, room: usize) {
        let comments = self.activity.iter().filter_map(|activity| {
            let Entry::Comment(text) = &activity.entry else {
                return None;
            };

            Some((text, room.saturating_sub(BAR.width())))
        });
        let texts = iter::once((&self.task.notes, room)).chain(comments);

        let mut kept = mem::take(&mut self.drawn).into_iter();
        let drawn = texts.map(|(text, cols)| Drawn::of(text, cols, kept.next()));

        self.drawn = drawn.collect();
    }

    fn items_end(&self) -> usize {
        self.items.last().map_or(0, |item| item.end)
    }

    fn others(&self) -> Vec<String> {
        let mut others: Vec<String> = Vec::new();

        for Activity { author, .. } in &self.activity {
            if *author != self.me && !others.contains(author) {
                others.push(author.clone());
            }
        }

        others
    }
}

fn numbered(mut rows: Vec<Row>, item: usize) -> Vec<Row> {
    for row in &mut rows {
        row.item = Some(item);
    }

    rows
}

fn task_rows(task: &Task, notes: Option<&Rc<Drawn>>, room: usize) -> Vec<Row> {
    let mut rows = Row::wrapped(&task.title, room, |text| Row::indented(text).bold());
    rows.extend([about_row(task, room), Row::gap()]);

    if task.notes.is_empty() {
        rows.push(Row::hint(" no notes yet, press e to write some"));
    } else {
        rows.extend(text_rows(notes, &[Span::from(" ")]));
    }

    rows
}

fn text_rows(drawn: Option<&Rc<Drawn>>, lead: &[Span<'static>]) -> Vec<Row> {
    let drawn = drawn.expect("every text is drawn");

    Row::markdown(drawn, lead)
}

fn heading(name: String, room: usize) -> Row {
    let rule = "─".repeat((room + 1).saturating_sub(name.width() + 2));

    let line = Line::from(vec![
        Span::from(" ").bold(),
        Span::from(name).bold(),
        Span::from(" ").bold(),
        Span::styled(rule, theme::rule()),
    ]);

    Row::new(line, 1..2)
}

fn sub_rows(subs: &[Task], picked: usize, room: usize) -> Vec<Row> {
    let rows = subs.iter().zip(sub_cells(subs)).enumerate();

    rows.map(|(index, (sub, [id, state]))| {
        let mark = if picked == index + 1 { "▌" } else { " " };
        let dot = if sub.is_unread { "●" } else { " " };

        let title_room = room.saturating_sub(id.width() + state.width() + 8);
        let title = shorten(&sub.title, title_room);
        let [id, state_cell] = [&id, &state].map(|cell| format!("{cell}   "));

        let cells = [
            (&id, sub.id.as_str()),
            (&state_cell, state_name(sub.state)),
            (&title, &sub.title),
        ];
        let cells = cells.map(|(shown, source)| Cell { shown, source });

        let line = Line::from(vec![
            Span::from(mark),
            Span::from(dot).fg(UNREAD_COLOR),
            Span::from(id.clone()),
            Span::from(state).fg(color_of(sub.state)),
            Span::from(format!("   {title}")),
        ]);

        Row::cells(line, 2, &cells)
    })
    .collect()
}

fn activity_heading(count: usize, room: usize) -> Row {
    if count == 0 {
        return Row::hint(" no activity yet, press m to comment");
    }

    heading(format!("Activity {count}"), room)
}

fn author_color(others: &[String], author: &str) -> Color {
    let index = others.iter().position(|name| name == author);

    index.map_or(Color::Reset, |index| {
        AUTHOR_COLORS[index % AUTHOR_COLORS.len()]
    })
}

fn activity_rows<'a>(
    activity: &Activity,
    color: Color,
    mark: &str,
    is_new: bool,
    drawn: &mut impl Iterator<Item = &'a Rc<Drawn>>,
) -> Vec<Row> {
    let author = Span::from(activity.author.clone()).fg(color);
    let age = Span::styled(format!(" · {}", age_of(activity)), theme::muted());
    let mark = Span::from(mark.to_owned());
    let new = Span::from(if is_new { " · new" } else { "" }).fg(UNREAD_COLOR);

    match &activity.entry {
        Entry::Added => {
            let added = Span::styled(" added it", theme::muted());

            vec![Row::new(vec![mark, author, added, age, new].into(), 1..4)]
        }
        Entry::State(state) => {
            let moved = Span::styled(" moved it to ", theme::muted());
            let state = Span::styled(state_name(*state), Style::new().fg(color_of(*state)));
            let spans = vec![mark, author, moved, state, age, new];

            vec![Row::new(spans.into(), 1..5)]
        }
        Entry::Comment(_) => {
            let bar = Span::from(BAR).fg(color);
            let head = vec![mark.clone(), author.bold(), age, new];

            let mut rows = vec![Row::new(head.into(), 1..3)];
            rows.extend(text_rows(drawn.next(), &[mark, bar]));

            rows
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::State, tests::task};

    fn page(comments: &[&str]) -> Page {
        let task = Task {
            notes: "1\n2\n3\n4".to_owned(),
            ..task("APP-1", "Title", State::Progress)
        };
        let comments = comments.iter().map(|text| Activity {
            id: 1,
            author: "me".to_owned(),
            at: 0,
            edited_at: None,
            is_unread: false,
            entry: Entry::Comment((*text).to_owned()),
        });

        Page::new(task, comments.collect(), "me")
    }

    #[test]
    fn comments_stand_apart_and_others_have_colors() {
        let mut page = page(&["look", "done"]);
        page.activity[1].author = "claude".to_owned();
        let moves = [State::Progress, State::Done].map(|state| Activity {
            id: 1,
            author: "codex".to_owned(),
            at: 0,
            edited_at: None,
            is_unread: false,
            entry: Entry::State(state),
        });
        page.activity.extend(moves);

        let drawn = page.rows(40);
        let rows: Vec<String> = drawn[9..].iter().map(|row| row.line.to_string()).collect();
        let starts = rows.iter().map(|row| row.split(" · ").next().unwrap());
        let expected = [
            " me",
            " │ look",
            "",
            " claude",
            " │ done",
            "",
            " codex moved it to in progress",
            " codex moved it to done",
        ];
        assert_eq!(starts.collect::<Vec<_>>(), expected);

        let colors = [9, 12, 15].map(|row: usize| drawn[row].line.spans[1].style.fg);
        let expected = [Color::Reset, Color::Magenta, Color::Blue].map(Some);
        assert_eq!(colors, expected);
    }

    #[test]
    fn a_reused_id_is_not_new() {
        let mut page = page(&["theirs"]);
        page.activity[0].is_unread = true;
        let activity = mem::take(&mut page.activity);
        page.set_activity(activity);
        assert_eq!(page.fresh, [1]);

        page.set_activity(Vec::new());
        assert!(page.fresh.is_empty());
    }

    #[test]
    fn moving_scrolls_through_long_items_first() {
        let mut page = page(&["a\nb\nc\nd\ne\nf", "g"]);
        page.fit(40, 4, true);

        for _ in 0..5 {
            page.down();
        }
        assert_eq!((page.picked, page.top), (0, 5));

        page.down();
        assert_eq!((page.picked, page.top), (1, 9));

        for _ in 0..3 {
            page.down();
        }
        assert_eq!((page.picked, page.top), (1, 12));

        page.down();
        assert_eq!((page.picked, page.top), (2, 15));

        page.go_bottom();
        page.down();
        page.half_down();
        page.fit(40, 4, true);
        assert_eq!((page.picked, page.top), (2, 15));

        for _ in 0..20 {
            page.up();
        }
        assert_eq!((page.picked, page.top), (0, 0));
    }

    #[test]
    fn the_picked_item_stays_in_view_when_the_window_changes() {
        let mut page = page(&["a long comment that wraps", "last"]);
        page.fit(80, 40, true);
        page.go_bottom();

        for (width, height) in [(80, 40), (80, 6), (12, 5), (12, 1), (80, 3)] {
            page.fit(width, height, true);
            assert!(page.is_picked_in_view(), "{width}x{height}");
        }

        page.top = 0;
        page.fit(80, 3, false);
        assert_eq!(page.top, 0);
    }
}
