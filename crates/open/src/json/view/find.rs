use std::mem;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::{
    find::matches,
    json::{
        rows::{Opened, Row},
        search::{Search, What},
        view::View,
    },
};

pub struct Before {
    row: Option<Row>,
    above: usize,

    opened: Opened,
    search: Search,
}

impl View {
    pub fn start_search(&mut self) {
        self.before = Some(Before {
            row: self.row(),
            above: self.current - self.top,

            opened: self.listing.opened.clone(),
            search: mem::take(&mut self.search),
        });
        self.search.is_typing = true;
    }

    pub fn start_path(&mut self) {
        self.start_search();

        self.search = Search::of_path(".".to_owned());
        self.search.is_typing = true;
    }

    pub fn typing_key(&mut self, key: KeyEvent) {
        let is_alt = key.modifiers.contains(KeyModifiers::ALT);
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL) && !is_alt;

        match key.code {
            KeyCode::Tab => self.complete(),
            KeyCode::Enter => {
                self.complete();
                self.search.is_typing = false;
                self.before = None;
            }
            KeyCode::Esc => self.cancel_search(),
            KeyCode::Backspace => self.erase(),
            KeyCode::Char('h') if is_ctrl => self.erase(),
            KeyCode::Char(letter) if !is_ctrl => {
                self.search.add(letter.encode_utf8(&mut [0; 4]));
                self.search_typed();
            }
            _ => {}
        }
    }

    fn complete(&mut self) {
        let query = self.search.query.clone();
        self.search.complete(&self.tree);

        if self.search.query != query {
            self.search_typed();
        }
    }

    fn cancel_search(&mut self) {
        self.return_to_before();

        if let Some(before) = self.before.take() {
            self.search = before.search;
        }
    }

    fn erase(&mut self) {
        if self.search.query.pop().is_some() {
            self.search_typed();
        } else {
            self.cancel_search();
        }
    }

    pub fn search_typed(&mut self) {
        self.return_to_before();
        self.search.run(&self.tree);

        let node = self.row().map_or(0, Row::node);

        if let Some(found) = self.search.at_or_after(node) {
            self.show_match(found);
        }
    }

    fn return_to_before(&mut self) {
        let Some(Before {
            row: Some(row),
            above,
            opened,
            ..
        }) = &self.before
        else {
            return;
        };

        let (row, above) = (*row, *above);

        self.listing.opened.clone_from(opened);
        self.listing.list(&self.tree, self.cols());

        self.current = self.listing.index_of(&self.tree, row);
        self.top = self.current.saturating_sub(above);
        self.go_to(self.current);
    }

    pub fn go_to_match(&mut self, is_next: bool) {
        let Some(row) = self.row() else {
            return;
        };

        let found = if is_next {
            self.search.next(&self.tree, row)
        } else {
            self.search.previous(&self.tree, row)
        };

        if let Some(found) = found {
            self.show_match(found);
        }
    }

    pub fn show_match(&mut self, node: usize) {
        if self.listing.open_around(&self.tree, node) {
            self.list_again();
        }

        self.search.show(&self.tree, node);

        let shown = self.top..self.top + self.height();
        let row = self
            .listing
            .index_of(&self.tree, Row::showing(&self.tree, node));

        if !shown.contains(&row) {
            self.top = row.saturating_sub(self.height() / 3);
        }

        self.go_to(row);

        if self.search.what == What::Text {
            self.show_hidden_text(node);
        }
    }

    fn show_hidden_text(&mut self, node: usize) {
        let has_match = |view: &View, row: Row| {
            let line = view.painter().line(row, false).to_string();

            !matches(&line, view.search.marked()).is_empty()
        };

        let start = Row::start(node);

        if has_match(self, start) || !self.listing.can_open(&self.tree, node) {
            return;
        }

        self.set_open(node, true);

        let texts = self.listing.rows[self.current..].iter();
        let mut texts = texts.take_while(|row| row.node() == node);

        if let Some(nth) = texts.position(|row| has_match(self, *row)) {
            self.go_to(self.current + nth);
        }
    }
}
