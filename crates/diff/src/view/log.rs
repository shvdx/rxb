use super::*;

use std::sync::mpsc::{self, Receiver, TryRecvError};

const WIDTH_ROWS: usize = 500;

pub struct Log {
    pub commits: Vec<Commit>,
    pub graph: Vec<Vec<Cell>>,
    pub is_cut: bool,

    rest: Rest,
}

enum Rest {
    Idle,
    Wanted,
    Loading(Receiver<io::Result<Log>>),
}

impl Log {
    pub fn new(page: LogPage) -> Log {
        let LogPage { commits, is_cut } = page;

        Log {
            graph: graph_rows(&commits),
            commits,
            is_cut,

            rest: if is_cut { Rest::Wanted } else { Rest::Idle },
        }
    }

    pub fn wants_rest(&self) -> bool {
        matches!(self.rest, Rest::Wanted)
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.rest, Rest::Loading(_))
    }

    pub fn count(&self) -> String {
        let more = if self.is_cut { "+" } else { "" };

        format!("{}{more}", self.commits.len())
    }

    pub fn width_rows(&self, shown: Range<usize>) -> Range<usize> {
        let count = self.commits.len();
        let start = shown.start / WIDTH_ROWS * WIDTH_ROWS;
        let end = shown.end.div_ceil(WIDTH_ROWS) * WIDTH_ROWS;

        start.min(count)..end.min(count)
    }

    fn starts_with(&self, first: &[Commit]) -> bool {
        let mut pairs = self.commits.iter().zip(first);

        self.commits.len() >= first.len() && pairs.all(|(old, new)| old.sha == new.sha)
    }
}

impl History {
    pub fn rev(&self, branches: &[Branch]) -> String {
        self.branch.map_or_else(
            || "HEAD".to_owned(),
            |branch| branches[branch].refname.clone(),
        )
    }

    pub fn load_rest(&mut self, rev: String) {
        let (sender, receiver) = mpsc::channel();

        thread::spawn(move || {
            let log = diff::log(&rev, diff::LOG_MAX).map(Log::new);

            _ = sender.send(log);
        });

        self.log.rest = Rest::Loading(receiver);
    }

    pub fn land_rest(&mut self) -> io::Result<()> {
        let Rest::Loading(receiver) = &self.log.rest else {
            return Ok(());
        };

        let landed = match receiver.try_recv() {
            Ok(landed) => landed,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => {
                Err(io::Error::other("reading the older commits stopped"))
            }
        };

        self.log.rest = Rest::Idle;

        let log = Log {
            rest: Rest::Idle,
            ..landed?
        };

        self.replace(log);

        Ok(())
    }

    pub fn refresh(&mut self, first: LogPage) {
        let count = first.commits.len();
        let has_more = first.is_cut && self.log.commits.len() > count;

        if !has_more {
            self.replace(Log::new(first));
            return;
        }

        if self.log.starts_with(&first.commits) {
            self.log.commits.splice(..count, first.commits);
        }

        self.log.rest = Rest::Wanted;
    }

    fn replace(&mut self, log: Log) {
        let old = mem::replace(&mut self.log, log);
        let commits = &self.log.commits;

        let at = old
            .commits
            .get(self.at)
            .and_then(|picked| commits.iter().position(|commit| commit.sha == picked.sha))
            .unwrap_or(self.at)
            .min(commits.len().saturating_sub(1));

        if self.top > 0 {
            self.top = (self.top + at).saturating_sub(self.at);
        }

        self.at = at;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(shas: impl IntoIterator<Item = usize>, is_cut: bool) -> LogPage {
        let commit = |sha: usize| Commit {
            sha: sha.to_string(),
            parents: vec![(sha + 1).to_string()],

            author: String::new(),
            age: String::new(),
            refs: String::new(),
            subject: String::new(),
        };

        LogPage {
            commits: shas.into_iter().map(commit).collect(),
            is_cut,
        }
    }

    fn history(shas: Range<usize>, is_cut: bool) -> History {
        History::new(Log::new(page(shas, is_cut)), &[])
    }

    fn at(history: &History) -> &str {
        &history.log.commits[history.at].sha
    }

    fn land(history: &mut History, page: LogPage) {
        let (sender, receiver) = mpsc::channel();

        sender.send(Ok(Log::new(page))).expect("receiver");
        history.log.rest = Rest::Loading(receiver);
        history.land_rest().expect("landed");
    }

    #[test]
    fn older_commits_land_below_the_picked_one() {
        let mut history = history(10..15, true);

        assert!(history.log.wants_rest());
        assert_eq!(history.log.count(), "5+");

        (history.at, history.top) = (4, 2);
        land(&mut history, page(10..30, false));

        assert_eq!(history.log.count(), "20");
        assert_eq!((at(&history), history.top), ("14", 2));
        assert!(!history.log.wants_rest());
        assert_eq!(history.log.graph.len(), 20);
    }

    #[test]
    fn a_log_over_the_limit_is_read_once() {
        let mut history = history(10..15, true);

        land(&mut history, page(10..30, true));

        assert_eq!(history.log.count(), "20+");
        assert!(!history.log.wants_rest());
    }

    #[test]
    fn a_reload_keeps_the_whole_list_until_the_new_one_lands() {
        let mut history = history(10..30, false);

        (history.at, history.top) = (12, 10);
        history.refresh(page(9..14, true));

        assert_eq!(history.log.commits.len(), 20);
        assert!(history.log.wants_rest());

        land(&mut history, page(9..30, false));

        assert_eq!((at(&history), history.at, history.top), ("22", 13, 11));
    }

    #[test]
    fn a_new_commit_shows_when_the_list_is_at_its_top() {
        let mut history = history(10..15, false);

        history.at = 2;
        history.refresh(page(9..15, false));

        assert_eq!((at(&history), history.at, history.top), ("12", 3, 0));
    }

    #[test]
    fn a_short_log_is_replaced_and_a_gone_commit_keeps_its_row() {
        let mut history = history(10..15, false);

        history.at = 4;
        history.refresh(page([10, 11, 90], false));

        assert_eq!((at(&history), history.at), ("90", 2));

        history.refresh(page([], false));

        assert_eq!((history.at, history.log.commits.len()), (0, 0));
    }

    #[test]
    fn a_dead_reader_is_reported_once() {
        let mut history = history(10..15, true);
        let (sender, receiver) = mpsc::channel();

        drop(sender);
        history.log.rest = Rest::Loading(receiver);

        assert!(history.land_rest().is_err());
        assert!(history.land_rest().is_ok());
        assert!(!history.log.wants_rest());
    }

    #[test]
    fn widths_come_from_the_rows_around_the_screen() {
        let log = Log::new(page(0..1200, false));

        assert_eq!(log.width_rows(0..40), 0..500);
        assert_eq!(log.width_rows(480..520), 0..1000);
        assert_eq!(log.width_rows(1190..1230), 1000..1200);
    }
}
