use std::ops::Range;

use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

use crate::{
    ago,
    db::{Activity, Entry, Task},
    detail::{about_line, state_name, wrap},
    sub_cells, subs_heading,
    view::{UNREAD_COLOR, color_of, shorten},
};

const TEXT_WIDTH_MAX: usize = 100;

const AUTHOR_COLORS: [Color; 4] = [Color::Magenta, Color::Blue, Color::Green, Color::Yellow];

pub struct Page {
    pub task: Task,
    pub subs: Vec<Task>,
    pub activity: Vec<Activity>,
    pub picked: usize,
    pub top: usize,
    me: String,
    fresh: Vec<i64>,
    items: Vec<Range<usize>>,
    height: usize,
}

impl Page {
    pub fn new(task: Task, activity: Vec<Activity>, me: &str) -> Page {
        let mut page = Page {
            task,
            subs: Vec::new(),
            activity: Vec::new(),
            picked: 0,
            top: 0,
            me: me.to_owned(),
            fresh: Vec::new(),
            items: Vec::new(),
            height: 0,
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

    pub fn picked_activity(&self) -> Option<&Activity> {
        self.activity.get(self.picked.checked_sub(1)?)
    }

    pub fn go_top(&mut self) {
        (self.picked, self.top) = (0, 0);
    }

    pub fn go_bottom(&mut self) {
        (self.picked, self.top) = (self.activity.len(), usize::MAX);
    }

    pub fn down(&mut self) {
        let bottom = self.top.saturating_add(self.height);
        let has_more = self
            .items
            .get(self.picked)
            .is_some_and(|item| item.end > bottom);

        if has_more {
            self.top += 1;
        } else if self.picked < self.activity.len() {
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

    pub fn visible_lines(&mut self, width: usize, height: usize) -> Vec<Line<'static>> {
        let lines = self.lines(width);

        self.height = height;
        self.picked = self.picked.min(self.activity.len());
        self.top = self.top.min(lines.len().saturating_sub(height));

        lines.into_iter().skip(self.top).take(height).collect()
    }

    fn lines(&mut self, width: usize) -> Vec<Line<'static>> {
        let room = width.saturating_sub(2);
        let text_room = room.min(TEXT_WIDTH_MAX);
        let mut lines = task_lines(&self.task, text_room);
        lines.extend(sub_lines(&self.task, &self.subs, room));

        lines.extend([Line::default(), activity_heading(self.activity.len(), room)]);
        self.items.clear();
        self.items.push(0..lines.len());
        let others = self.others();

        for (index, activity) in self.activity.iter().enumerate() {
            let before = index.checked_sub(1).map(|index| &self.activity[index]);

            if before.is_some_and(|before| before.is_comment() || activity.is_comment()) {
                lines.push(Line::default());
            }

            let start = lines.len();
            let mark = if self.picked == index + 1 { "▌" } else { " " };
            let is_new = self.fresh.contains(&activity.id);

            let color = author_color(&others, &activity.author);
            lines.extend(activity_lines(activity, color, mark, is_new, text_room));
            self.items.push(start..lines.len());
        }

        lines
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

fn author_color(others: &[String], author: &str) -> Color {
    let index = others.iter().position(|name| name == author);

    index.map_or(Color::Reset, |index| {
        AUTHOR_COLORS[index % AUTHOR_COLORS.len()]
    })
}

fn task_lines(task: &Task, room: usize) -> Vec<Line<'static>> {
    let title = wrap(&task.title, room).into_iter();

    let mut lines: Vec<Line> = title
        .map(|row| Line::from(format!(" {row}")).bold())
        .collect();
    lines.extend([about_line(task), Line::default()]);

    if task.notes.is_empty() {
        let hint = " no notes yet, press e to write some";
        lines.push(Line::styled(hint, theme::muted()));
    } else {
        let rows = task.notes.lines().flat_map(|line| wrap(line, room));
        lines.extend(rows.map(|row| Line::from(format!(" {row}"))));
    }

    lines
}

fn activity_heading(count: usize, room: usize) -> Line<'static> {
    if count == 0 {
        return Line::styled(" no activity yet, press m to comment", theme::muted());
    }

    heading(&format!("Activity {count}"), room)
}

fn sub_lines(task: &Task, subs: &[Task], room: usize) -> Vec<Line<'static>> {
    if subs.is_empty() {
        return Vec::new();
    }

    let mut lines = vec![Line::default(), heading(&subs_heading(task), room)];

    for (sub, [id, state]) in subs.iter().zip(sub_cells(subs)) {
        let start = format!(" {id}   ");
        let title_room = room.saturating_sub(start.width() + state.width() + 2);
        let title = shorten(&sub.title, title_room);

        lines.push(Line::from(vec![
            Span::from(start),
            Span::from(state).fg(color_of(sub.state)),
            Span::from(format!("   {title}")),
        ]));
    }

    lines
}

fn heading(name: &str, room: usize) -> Line<'static> {
    let name = format!(" {name} ");
    let rule = "─".repeat((room + 1).saturating_sub(name.width()));

    Line::from(vec![
        Span::from(name).bold(),
        Span::styled(rule, theme::rule()),
    ])
}

fn activity_lines(
    activity: &Activity,
    color: Color,
    mark: &str,
    is_new: bool,
    room: usize,
) -> Vec<Line<'static>> {
    let author = Span::from(activity.author.clone()).fg(color);
    let age = Span::styled(format!(" · {}", ago(activity.at)), theme::muted());
    let mark = Span::from(mark.to_owned());
    let new = Span::from(if is_new { " · new" } else { "" }).fg(UNREAD_COLOR);

    match &activity.entry {
        Entry::Added => {
            let added = Span::styled(" added it", theme::muted());

            vec![Line::from(vec![mark, author, added, age, new])]
        }
        Entry::State(state) => {
            let moved = Span::styled(" moved it to ", theme::muted());
            let state = Span::styled(state_name(*state), Style::new().fg(color_of(*state)));

            vec![Line::from(vec![mark, author, moved, state, age, new])]
        }
        Entry::Comment(text) => {
            let rows = text
                .lines()
                .flat_map(|line| wrap(line, room.saturating_sub(2)));
            let mut lines = vec![Line::from(vec![mark.clone(), author.bold(), age, new])];

            lines.extend(rows.map(|row| {
                let bar = Span::from("│ ").fg(color);
                Line::from(vec![mark.clone(), bar, row.into()])
            }));
            lines
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem;

    use super::*;
    use crate::db::{Project, State};

    fn page(comments: &[&str]) -> Page {
        let task = Task {
            row_id: 1,
            id: "APP-1".to_owned(),
            title: "Title".to_owned(),
            project: Project {
                id: 1,
                key: "APP".to_owned(),
                name: "app".to_owned(),
            },
            state: State::Progress,
            created: String::new(),
            updated: 0,
            notes: "1\n2\n3\n4".to_owned(),
            is_unread: false,
            parent: None,
            subs_closed: 0,
            subs_total: 0,
        };
        let comments = comments.iter().map(|text| Activity {
            id: 1,
            author: "me".to_owned(),
            at: 0,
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
            is_unread: false,
            entry: Entry::State(state),
        });
        page.activity.extend(moves);

        let lines = page.lines(40);
        let rows: Vec<String> = lines[9..].iter().map(Line::to_string).collect();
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

        let colors = [9, 12, 15].map(|row: usize| lines[row].spans[1].style.fg);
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
        page.visible_lines(40, 4);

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
        page.visible_lines(40, 4);
        assert_eq!((page.picked, page.top), (2, 15));

        for _ in 0..20 {
            page.up();
        }
        assert_eq!((page.picked, page.top), (0, 0));
    }
}
