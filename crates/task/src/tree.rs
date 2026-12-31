use std::collections::{HashMap, HashSet};

use unicode_width::UnicodeWidthStr;

use crate::{
    db::{State, Task},
    style::state_name,
    text::{ago, pad},
};

const GROUPS: [(&str, State); 7] = [
    ("In review", State::Review),
    ("In progress", State::Progress),
    ("Todo", State::Todo),
    ("Backlog", State::Backlog),
    ("Done", State::Done),
    ("Canceled", State::Canceled),
    ("Duplicate", State::Duplicate),
];

const TITLE_WIDTH_MAX: usize = 60;
const GAP: &str = "   ";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Branch {
    Root,
    Middle,
    Last,
}

impl Branch {
    pub fn mark(self) -> &'static str {
        match self {
            Branch::Root => "",
            Branch::Middle => "├ ",
            Branch::Last => "└ ",
        }
    }
}

pub struct Columns {
    pub id: usize,
    pub title: usize,
    pub project: usize,
    pub created: usize,
    pub updated: usize,

    has_project: bool,
}

impl Columns {
    pub fn of(tasks: &[Task]) -> Columns {
        let branches = branches(tasks);
        let widest = |text: fn(&Task, Branch) -> String| {
            let rows = tasks.iter().zip(&branches);
            let widths = rows.map(|(task, branch)| text(task, *branch).width());
            widths.max().unwrap_or(0)
        };

        Columns {
            id: widest(|task, branch| format!("{}{}", branch.mark(), task.id)),
            title: widest(|task, branch| format!("{}{}", task.title, title_note(task, branch))),
            project: widest(|task, branch| last_cell(task, branch).to_owned()),
            created: widest(|task, _| task.created.clone()),
            updated: widest(|task, _| ago(task.updated)),

            has_project: true,
        }
    }

    pub fn drop_project(&mut self, tasks: &[Task]) {
        let rows = tasks.iter().zip(branches(tasks));
        let subs = rows.filter(|(_, branch)| *branch != Branch::Root);
        let states = subs.map(|(task, _)| state_name(task.state).width());

        self.project = states.max().unwrap_or(0);
        self.has_project = false;
    }

    pub fn title_of(&self, branch: Branch) -> usize {
        if self.has_last(branch) {
            self.title
        } else {
            self.title + GAP.len() + self.project
        }
    }

    fn has_last(&self, branch: Branch) -> bool {
        self.has_project || (branch != Branch::Root && self.project > 0)
    }

    pub fn cells(&self, task: &Task, branch: Branch, title: &str) -> [String; 3] {
        let id = pad(&format!("{}{}", branch.mark(), task.id), self.id);
        let note = pad(
            &title_note(task, branch),
            self.title_of(branch).saturating_sub(title.width()),
        );
        let last = if self.has_last(branch) {
            format!("{GAP}{}", pad(last_cell(task, branch), self.project))
        } else {
            String::new()
        };

        [format!("{id}{GAP}{title}"), note, last]
    }

    pub fn dates(&self, created: &str, updated: &str) -> String {
        let mut dates = String::new();

        for (text, width) in [(created, self.created), (updated, self.updated)] {
            if width > 0 {
                dates.push_str(GAP);
                dates.push_str(&pad(text, width));
            }
        }

        dates.trim_end().to_owned()
    }

    pub fn width_beside_title(&self) -> usize {
        let dates = [self.created, self.updated].into_iter();
        let dates: usize = dates
            .filter(|width| *width > 0)
            .map(|width| width + GAP.len())
            .sum();

        self.id + self.project + 2 * GAP.len() + dates
    }
}

pub fn branches(tasks: &[Task]) -> Vec<Branch> {
    let mut branches = Vec::new();
    let mut root = None;

    for (index, task) in tasks.iter().enumerate() {
        let is_under = |task: &Task| root.is_some() && task.parent.as_deref() == root;

        branches.push(if !is_under(task) {
            root = Some(task.id.as_str());
            Branch::Root
        } else if tasks.get(index + 1).is_some_and(is_under) {
            Branch::Middle
        } else {
            Branch::Last
        });
    }

    branches
}

pub fn title_note(task: &Task, branch: Branch) -> String {
    match &task.parent {
        _ if task.subs_total > 0 => format!("  {}/{}", task.subs_closed, task.subs_total),
        Some(parent) if branch == Branch::Root => format!("  ‹ {parent}"),
        _ => String::new(),
    }
}

fn last_cell(task: &Task, branch: Branch) -> &str {
    match branch {
        Branch::Root => &task.project.name,
        Branch::Middle | Branch::Last => state_name(task.state),
    }
}

pub fn task_list(tasks: Vec<Task>) -> String {
    let tasks = tree_order(tasks);
    let branches = branches(&tasks);

    let mut columns = Columns::of(&tasks);
    columns.title = columns.title.min(TITLE_WIDTH_MAX);

    let mut text = String::new();
    let mut heading = None;

    for (task, branch) in tasks.iter().zip(&branches) {
        if *branch == Branch::Root && heading != Some(task.state) {
            let gap = if heading.is_some() { "\n" } else { "" };
            let count = root_count(&tasks, &branches, task.state);

            text.push_str(&format!("{gap}{} {count}\n", group_name(task.state)));
            heading = Some(task.state);
        }

        let row = columns.cells(task, *branch, &task.title).concat();
        let dates = columns.dates(&task.created, &ago(task.updated));

        text.push_str(&format!("  {row}{dates}\n"));
    }

    text
}

pub fn tree_order(mut tasks: Vec<Task>) -> Vec<Task> {
    tasks.sort_by_key(|task| group_of(task.state));

    let ids: HashSet<String> = tasks.iter().map(|task| task.id.clone()).collect();
    let is_in = |ids: &HashSet<String>, task: &Task| {
        let parent = task.parent.as_ref();
        parent.is_some_and(|parent| ids.contains(parent))
    };
    let tops = tasks.iter().filter(|task| !is_in(&ids, task));
    let tops: HashSet<String> = tops.map(|task| task.id.clone()).collect();

    let (subs, roots): (Vec<Task>, Vec<Task>) =
        tasks.into_iter().partition(|task| is_in(&tops, task));
    let mut subs_of: HashMap<String, Vec<Task>> = HashMap::new();

    for sub in subs {
        let parent = sub.parent.clone().unwrap_or_default();
        subs_of.entry(parent).or_default().push(sub);
    }

    let mut ordered = Vec::new();

    for root in roots {
        let subs = subs_of.remove(&root.id).unwrap_or_default();

        ordered.push(root);
        ordered.extend(subs);
    }

    ordered
}

fn group_of(state: State) -> usize {
    let index = GROUPS.iter().position(|(_, group)| *group == state);

    index.expect("every state has a group")
}

pub fn root_count(tasks: &[Task], branches: &[Branch], state: State) -> usize {
    let rows = tasks.iter().zip(branches);

    rows.filter(|(task, branch)| **branch == Branch::Root && task.state == state)
        .count()
}

pub fn group_name(state: State) -> &'static str {
    GROUPS[group_of(state)].0
}

pub fn subs_of(tasks: &[Task], id: &str) -> Vec<Task> {
    let subs = tasks
        .iter()
        .filter(|task| task.parent.as_deref() == Some(id));
    let mut subs: Vec<Task> = subs.cloned().collect();

    subs.sort_by_key(|task| group_of(task.state));

    subs
}

pub fn subs_heading(task: &Task) -> String {
    format!("Sub-issues {}/{}", task.subs_closed, task.subs_total)
}

pub fn sub_cells(subs: &[Task]) -> Vec<[String; 2]> {
    let states = subs.iter().map(|sub| state_name(sub.state));
    let state_width = states.map(UnicodeWidthStr::width).max().unwrap_or(0);
    let id_width = subs.iter().map(|sub| sub.id.width()).max().unwrap_or(0);

    let cells = subs.iter().map(|sub| {
        let state = state_name(sub.state);
        [pad(&sub.id, id_width), pad(state, state_width)]
    });

    cells.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        add_sub, db, move_task, moved_text,
        tests::{conn_with, task},
    };

    #[test]
    fn groups_come_in_order_and_empty_ones_are_left_out() {
        let tasks = [
            task("APP-1", "日本", State::Backlog),
            task("APP-10", "Login", State::Progress),
        ];

        let expected = "In progress 1\n  APP-10   Login   app   2026-12-20   just now\n\n\
                        Backlog 1\n  APP-1    日本    app   2026-12-20   just now\n";

        assert_eq!(task_list(tasks.into()), expected);
    }

    #[test]
    fn sub_issues_follow_their_task() {
        let conn = conn_with(&["Login", "Upload"]);
        for title in ["Form", "Token", "Logout"] {
            add_sub(&conn, "app-1", title, "", "me").unwrap();
        }
        move_task(&conn, "APP-4", State::Progress, "me").unwrap();
        move_task(&conn, "APP-5", State::Done, "me").unwrap();

        let tasks = tree_order(db::open_tasks(&conn, "me").unwrap());
        let rows = tasks.iter().zip(branches(&tasks)).map(|(task, branch)| {
            let note = title_note(task, branch);
            format!("{}{}{note}", branch.mark(), task.id)
        });
        let expected = ["APP-1  1/3", "├ APP-4", "└ APP-3", "APP-2"];
        assert_eq!(rows.collect::<Vec<_>>(), expected);

        let err = add_sub(&conn, "APP-3", "deeper", "", "me").unwrap_err();
        assert!(err.to_string().contains("sub-issue of APP-1"));
        assert!(add_sub(&conn, "APP-9", "no parent", "", "me").is_err());

        let moved = |state| moved_text(&conn, "APP-1", state, "me", "me").unwrap();
        assert_eq!(moved(State::Todo), "APP-1 => todo");
        assert_eq!(moved(State::Done), "APP-1 => done\n2 sub-issues still open");

        let text = task_list(db::open_tasks(&conn, "me").unwrap());
        assert!(text.contains("APP-4   Token  ‹ APP-1"));
    }

    #[test]
    fn a_task_two_levels_down_is_still_shown() {
        let below = |id: &str, parent: &str| Task {
            parent: Some(parent.to_owned()),
            ..task(id, id, State::Todo)
        };
        let tasks = vec![
            below("APP-3", "APP-2"),
            below("APP-2", "APP-1"),
            task("APP-1", "Top", State::Todo),
        ];

        let tasks = tree_order(tasks);
        let ids: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids, ["APP-3", "APP-1", "APP-2"]);
        assert!(branches(&tasks) == [Branch::Root, Branch::Root, Branch::Last]);
    }
}
