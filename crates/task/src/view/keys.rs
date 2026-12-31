use std::mem;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rusqlite::Connection;

use super::{After, Choice, Mode, Tab, Target, View, mouse::Marking};
use crate::{
    NO_PROJECT, current_project,
    db::{self, Entry, Project, State},
    input::Input,
    page::Page,
};

pub const ONE_TASK: &str = "mark only one task for this";

impl View {
    pub fn on_key(&mut self, conn: &Connection, key: KeyEvent) -> After {
        let key = as_typed(key);
        let has_selection = self.marking.has_selection();

        self.said = None;

        if self.marking.is_held {
            self.marking = Marking::default();
        }

        if has_selection && key.code == KeyCode::Esc && matches!(self.mode, Mode::List) {
            self.marking = Marking::default();
            return After::Nothing;
        }

        if let Some(refusal) = self.refusal(key) {
            self.fail(refusal);
            return After::Nothing;
        }

        let after = self.run_key(conn, key);

        if matches!(self.mode, Mode::List) {
            self.marking = Marking::default();
        }

        after
    }

    fn refusal(&self, key: KeyEvent) -> Option<&'static str> {
        if !matches!(self.mode, Mode::List) || key.modifiers.contains(KeyModifiers::CONTROL) {
            return None;
        }

        let has_tasks = self.marking.ids.len() > 1;
        let has_items = self.marking.items.len() > 1;

        match (&self.page, key.code) {
            (Some(page), KeyCode::Char('a' | 'd'))
                if has_items && page.picked_activity().is_some() =>
            {
                Some("mark only one comment for this")
            }
            (Some(_), KeyCode::Char('m')) if has_tasks => Some(ONE_TASK),
            (_, KeyCode::Enter | KeyCode::Char('e' | 'A' | 'J' | 'K')) if has_tasks => {
                Some(ONE_TASK)
            }
            _ => None,
        }
    }

    fn run_key(&mut self, conn: &Connection, key: KeyEvent) -> After {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.ctrl_key(key.code);
        }

        self.action_error = None;
        self.notice = None;

        match self.mode {
            Mode::List if self.page.is_some() => return self.page_key(conn, key.code),
            Mode::List => return self.list_key(conn, key.code),
            Mode::Choose { .. } => self.choose_key(conn, key.code),
            Mode::Write { .. } => self.write_key(conn, key.code),
            Mode::Delete { .. } => self.delete_key(conn, key.code),
            Mode::Search(_) => self.search_key(conn, key.code),
            Mode::Help { .. } => self.help_key(key.code),
        }

        After::Nothing
    }

    fn ctrl_key(&mut self, code: KeyCode) -> After {
        let half = (self.list_rows / 2).max(1);

        if let (Mode::List, Some(page)) = (&self.mode, &mut self.page) {
            match code {
                KeyCode::Char('c') => return After::Quit,
                KeyCode::Char('d') => page.half_down(),
                KeyCode::Char('u') => page.half_up(),
                _ => {}
            }

            return After::Nothing;
        }

        match (&self.mode, code) {
            (_, KeyCode::Char('c')) => return After::Quit,
            (Mode::List, KeyCode::Char('d')) => self.pick(self.picked + half),
            (Mode::List, KeyCode::Char('u')) => self.pick(self.picked.saturating_sub(half)),
            _ => {}
        }

        After::Nothing
    }

    fn page_key(&mut self, conn: &Connection, code: KeyCode) -> After {
        self.mark_read(conn);

        let Some(page) = &mut self.page else {
            return After::Nothing;
        };

        let after_g = mem::take(&mut self.pending_g);

        match code {
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => page.go_top(),
            KeyCode::Char('G') | KeyCode::End => page.go_bottom(),
            KeyCode::Char('j') | KeyCode::Down => page.down(),
            KeyCode::Char('k') | KeyCode::Up => page.up(),
            KeyCode::Char('m') => return After::Comment,
            KeyCode::Char('a') => return self.start_comment_edit(),
            KeyCode::Char('d') => self.start_delete(),
            KeyCode::Char('e') => return After::EditPage,
            KeyCode::Esc => self.close_page(conn),
            KeyCode::Enter => {
                if let Some(sub) = page.picked_sub().cloned() {
                    self.open_page(conn, &sub);
                }
            }
            KeyCode::Char('/' | 'p' | 'J' | 'K') => {}
            KeyCode::Tab | KeyCode::BackTab => {
                self.close_page(conn);
                self.close_page(conn);
                return self.list_key(conn, code);
            }
            _ => return self.list_key(conn, code),
        }

        After::Nothing
    }

    fn list_key(&mut self, conn: &Connection, code: KeyCode) -> After {
        let after_g = mem::take(&mut self.pending_g);

        match code {
            KeyCode::Char('q') => return After::Quit,
            KeyCode::Enter => {
                if let Some(task) = self.tasks.get(self.picked).cloned() {
                    self.open_page(conn, &task);
                }
            }
            KeyCode::Tab | KeyCode::BackTab => match self.tab {
                Tab::Open => self.open_tab(conn, Tab::Closed),
                Tab::Closed => self.open_tab(conn, Tab::Open),
            },
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.pick(0),
            KeyCode::Char('G') | KeyCode::End => self.pick(usize::MAX),
            KeyCode::Char('/') => self.mode = Mode::Search(Input::new(&self.find)),
            KeyCode::Esc => self.search(conn, String::new()),
            KeyCode::Char('j') | KeyCode::Down => self.pick(self.picked + 1),
            KeyCode::Char('k') | KeyCode::Up => self.pick(self.picked.saturating_sub(1)),
            KeyCode::Char('J') => self.reorder(conn, true),
            KeyCode::Char('K') => self.reorder(conn, false),
            KeyCode::Char('a') => self.start_add(conn),
            KeyCode::Char('A') => self.start_sub(),
            KeyCode::Char('e') => self.start_edit(),
            KeyCode::Char('p') => self.start_show(conn),
            KeyCode::Char('b') => self.move_marked(conn, State::Backlog),
            KeyCode::Char('t' | 'n') => self.move_marked(conn, State::Todo),
            KeyCode::Char('s') => self.move_marked(conn, State::Progress),
            KeyCode::Char('r') => self.move_marked(conn, State::Review),
            KeyCode::Char(' ') => self.toggle_done(conn),
            KeyCode::Char('c') => self.start_close(),
            KeyCode::Char('?') => self.mode = Mode::Help { top: 0 },
            _ => {}
        }

        After::Nothing
    }

    fn start_add(&mut self, conn: &Connection) {
        if let Some(project) = &self.only {
            self.mode = Mode::add_to(project.clone());
            return;
        }

        let Some(mut projects) = self.projects(conn) else {
            return;
        };

        if projects.len() == 1 {
            self.mode = Mode::add_to(projects.remove(0));
            return;
        }

        let picked = self.likely_project(conn, &projects);

        self.mode = Mode::Choose {
            question: " new task in which project?".to_owned(),
            choices: projects.into_iter().map(Choice::AddTo).collect(),
            picked,
        };
    }

    fn projects(&mut self, conn: &Connection) -> Option<Vec<Project>> {
        match db::projects(conn) {
            Ok(projects) if projects.is_empty() => {
                self.fail(NO_PROJECT);
                None
            }
            Ok(projects) => Some(projects),
            Err(err) => {
                self.fail(err);
                None
            }
        }
    }

    fn likely_project(&self, conn: &Connection, projects: &[Project]) -> usize {
        let likely = match self.tasks.get(self.picked) {
            Some(task) => Some(task.project.id),
            None => current_project(conn).ok().map(|project| project.id),
        };

        projects
            .iter()
            .position(|project| Some(project.id) == likely)
            .unwrap_or(0)
    }

    fn start_sub(&mut self) {
        if let Some(task) = self.current() {
            let parent = task.parent.as_ref().unwrap_or(&task.id);

            self.mode = Mode::Write {
                target: Target::Under(parent.clone()),
                input: Input::default(),
            };
        }
    }

    fn start_edit(&mut self) {
        if let Some(task) = self.tasks.get(self.picked) {
            self.mode = Mode::Write {
                target: Target::TitleOf(task.id.clone()),
                input: Input::new(&task.title),
            };
        }
    }

    fn write_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Write { target, input } = &mut self.mode else {
            return;
        };

        match code {
            KeyCode::Esc => self.mode = Mode::List,
            KeyCode::Enter => match target.save(conn, input.text(), &self.author) {
                Ok(id) => self.end_write(conn, &id),
                Err(err) => self.fail(err),
            },
            _ => input.on_key(code),
        }
    }

    fn end_write(&mut self, conn: &Connection, id: &str) {
        self.mode = Mode::List;
        self.refresh(conn);

        if self.page.is_some() {
            return;
        }

        if !self.pick_id(id) {
            self.search(conn, String::new());
        }

        if !self.pick_id(id) {
            self.open_tab(conn, Tab::Open);
            self.pick_id(id);
        }
    }

    fn start_show(&mut self, conn: &Connection) {
        let Some(projects) = self.projects(conn) else {
            return;
        };

        let picked = match self.only {
            Some(_) => 0,
            None => self.likely_project(conn, &projects) + 1,
        };

        let mut choices = vec![Choice::ShowAll];
        choices.extend(projects.into_iter().map(Choice::Show));

        self.mode = Mode::Choose {
            question: " show which project?".to_owned(),
            choices,
            picked,
        };
    }

    fn start_close(&mut self) {
        let Some(task) = self.current() else {
            return;
        };

        let states = [State::Done, State::Canceled, State::Duplicate];
        let picked = states.iter().position(|state| *state == task.state);

        let ids = &self.marking.ids;
        let question = match ids.len() {
            0 | 1 => " close it as?".to_owned(),
            count => format!(" close {count} tasks as?"),
        };
        let choices = states.map(|state| Choice::CloseAs(state, ids.clone()));

        self.mode = Mode::Choose {
            question,
            choices: choices.into(),
            picked: picked.unwrap_or(0),
        };
    }

    fn choose_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Choose {
            choices, picked, ..
        } = &mut self.mode
        else {
            return;
        };

        match code {
            KeyCode::Char('j') | KeyCode::Down => *picked = (*picked + 1).min(choices.len() - 1),
            KeyCode::Char('k') | KeyCode::Up => *picked = picked.saturating_sub(1),
            KeyCode::Esc => self.mode = Mode::List,
            KeyCode::Enter => match choices.remove(*picked) {
                Choice::ShowAll => self.show(conn, None),
                Choice::Show(project) => self.show(conn, Some(project)),
                Choice::AddTo(project) => self.mode = Mode::add_to(project),
                Choice::CloseAs(state, ids) => {
                    self.mode = Mode::List;
                    self.move_all(conn, &ids, state);
                }
            },
            _ => {}
        }
    }

    fn start_comment_edit(&mut self) -> After {
        let picked = self.page.as_ref().and_then(Page::picked_activity);

        let Some(comment) = picked.filter(|activity| activity.is_comment()) else {
            self.fail("only comments can be edited with a");
            return After::Nothing;
        };

        if comment.author != self.author {
            self.fail("you can only edit your own comments");
            return After::Nothing;
        }

        After::EditComment
    }

    fn start_delete(&mut self) {
        let picked = self.page.as_ref().and_then(Page::picked_activity);

        let Some(activity) = picked else {
            self.fail("tasks can't be deleted, press c to close it");
            return;
        };

        match &activity.entry {
            Entry::Comment(text) => {
                let first = text.lines().next().unwrap_or_default();

                self.mode = Mode::Delete {
                    comment: activity.id,
                    name: format!("comment \"{first}\""),
                };
            }
            Entry::Added | Entry::State(_) => {
                self.fail("only comments can be deleted here");
            }
        }
    }

    fn delete_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Delete { comment, .. } = &self.mode else {
            return;
        };

        match code {
            KeyCode::Char('d') => {
                let result = db::delete_comment(conn, *comment);

                self.mode = Mode::List;
                self.refresh(conn);
                self.action_error = result.err().map(|err| err.to_string());
            }
            KeyCode::Esc => self.mode = Mode::List,
            _ => {}
        }
    }

    fn search_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Search(input) = &mut self.mode else {
            return;
        };

        match code {
            KeyCode::Enter => self.mode = Mode::List,
            KeyCode::Esc => {
                self.mode = Mode::List;
                self.search(conn, String::new());
            }
            _ => {
                input.on_key(code);

                let find = input.text().to_owned();
                self.search(conn, find);
            }
        }
    }

    fn help_key(&mut self, code: KeyCode) {
        let Mode::Help { top } = &mut self.mode else {
            return;
        };

        match code {
            KeyCode::Char('j') | KeyCode::Down => *top = top.saturating_add(1),
            KeyCode::Char('k') | KeyCode::Up => *top = top.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => *top = 0,
            KeyCode::Char('G') | KeyCode::End => *top = usize::MAX,
            KeyCode::Esc | KeyCode::Char('?' | 'q') => self.mode = Mode::List,
            _ => {}
        }
    }

    pub fn paste(&mut self, conn: &Connection, text: &str) {
        match &mut self.mode {
            Mode::Write { input, .. } => input.paste(text),
            Mode::Search(input) => {
                input.paste(text);

                let find = input.text().to_owned();
                self.search(conn, find);
            }
            _ => {}
        }
    }
}

fn as_typed(key: KeyEvent) -> KeyEvent {
    let is_alt_gr = key
        .modifiers
        .contains(KeyModifiers::CONTROL | KeyModifiers::ALT);

    match key.code {
        KeyCode::Char('h') if key.modifiers == KeyModifiers::CONTROL => KeyCode::Backspace.into(),
        KeyCode::Char(letter) if is_alt_gr && !letter.is_ascii_alphanumeric() && letter != ' ' => {
            key.code.into()
        }
        _ => key,
    }
}
