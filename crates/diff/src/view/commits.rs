use super::*;

pub const AUTHOR_COLS_MAX: usize = 20;
const TITLE_COLS_MIN: usize = 28;
const REFS_COLS_MIN: usize = 4;
const HEAD_TAIL: usize = 3;

const LANES_MAX: usize = 12;
const LANE_COLORS: [Color; 6] = [
    Color::Blue,
    Color::Magenta,
    Color::Green,
    Color::Yellow,
    Color::Cyan,
    Color::Red,
];

const TRAILER_WORDS: [&str; 4] = ["Closes", "Fixes", "Refs", "Resolves"];

pub type Cell = (&'static str, &'static str, usize);

#[derive(Debug, Clone, Copy)]
struct LogCols {
    graph: usize,
    age: usize,
    author: usize,
    is_narrow: bool,
}

impl LogCols {
    fn narrowed(mut self, width: usize) -> LogCols {
        let sha_cols = " 0123456  ".len();
        let room = width.saturating_sub(sha_cols + 2 * self.graph + 1);

        self.is_narrow = true;
        (self.age, self.author) = narrow_cols(self.age, self.author, room);

        self
    }
}

pub struct History {
    pub log: Log,
    pub at: usize,
    pub top: usize,

    pub tree: Vec<Entry>,
    pub collapsed: Vec<bool>,
    pub entry: usize,
    pub tree_top: usize,

    pub branch: Option<usize>,
    pub focus: Pane,
    pub show_branches: bool,

    pub head: Option<String>,
    pub sync: Option<(u32, u32)>,
    is_local: Vec<bool>,
    pub local_only: bool,
}

impl History {
    pub fn new(log: Log, branches: &[Branch]) -> History {
        let head = branches
            .iter()
            .find(|branch| branch.is_head)
            .map(|branch| branch.refname.as_str());
        let mut history = History {
            log,
            at: 0,
            top: 0,

            tree: Vec::new(),
            collapsed: Vec::new(),
            entry: 0,
            tree_top: 0,

            branch: None,
            focus: Pane::Branches,
            show_branches: true,

            head: None,
            sync: None,
            is_local: Vec::new(),
            local_only: false,
        };

        history.set_branches(branches, head);

        history
    }

    pub fn rows(&self) -> Vec<usize> {
        let mut rows = visible(&self.tree, &self.collapsed);

        if self.local_only {
            rows.retain(|&k| self.is_local[k]);
        }

        rows
    }

    pub fn settled_top(&self, rows: &[usize], top: usize, height: u16) -> usize {
        let at = rows.iter().position(|&k| k == self.entry);

        settled_top(top, at, rows.len(), height)
    }

    pub fn set_branches(&mut self, branches: &[Branch], shown: Option<&str>) {
        self.tree = branch_entries(branches);
        self.collapsed = vec![false; self.tree.len()];
        self.is_local = (0..self.tree.len())
            .map(|k| {
                files_under(&self.tree, k)
                    .into_iter()
                    .any(|branch| branches[branch].refname.starts_with("refs/heads/"))
            })
            .collect();
        self.branch =
            shown.and_then(|refname| branches.iter().position(|branch| branch.refname == refname));
        self.entry = self
            .tree
            .iter()
            .position(|entry| entry.file.is_some() && entry.file == self.branch)
            .unwrap_or(0);
    }
}

pub fn draw_log(
    frame: &mut Frame,
    area: Rect,
    history: &mut History,
    branches: &[Branch],
    find: &str,
    spots: &mut Vec<(Rect, Spot)>,
) {
    let pane_cols = if history.show_branches {
        let in_pane = history.focus == Pane::Branches;

        branch_width(&history.tree, area.width as usize, in_pane)
    } else {
        0
    };
    let pane = Rect {
        width: pane_cols as u16,
        ..area
    };
    let log = Rect {
        x: area.x + pane_cols as u16,
        width: area.width.saturating_sub(pane_cols as u16),
        ..area
    };

    spots.push((pane, Spot::Branches));
    spots.push((log, Spot::Log));
    spots.extend(draw_branches(frame, pane, history, branches, find));
    spots.extend(draw_commits(
        frame,
        log,
        &history.log,
        history.top,
        history.at,
        find,
    ));
}

fn draw_commits(
    frame: &mut Frame,
    area: Rect,
    log: &Log,
    top: usize,
    at: usize,
    find: &str,
) -> Vec<(Rect, Spot)> {
    if area.width == 0 {
        return Vec::new();
    }

    let mut cols = log_cols(log, top..top + area.height as usize);

    if in_narrow(frame) {
        cols = cols.narrowed(area.width.into());
    }

    let shown = log.commits.iter().enumerate().skip(top);
    let mut rows = Vec::new();

    for (y, (k, commit)) in (area.y..area.bottom()).zip(shown) {
        let rect = row_rect(area, y);
        let refs_rect = Rect {
            width: rect.width.saturating_sub(1),
            ..rect
        };
        let (line, refs) = commit_line(commit, &log.graph[k], cols, area.width as usize, find);

        frame.render_widget(line, rect);
        frame.render_widget(refs.right_aligned(), refs_rect);

        if k == at {
            tint(frame, rect, palette::tints().select);
        }

        rows.push((rect, Spot::Commit(k)));
    }

    rows
}

fn log_cols(log: &Log, shown: Range<usize>) -> LogCols {
    let near = log.width_rows(shown);
    let graph = &log.graph[near.clone()];
    let commits = &log.commits[near];

    LogCols {
        graph: graph.iter().map(Vec::len).max().unwrap_or(0),
        age: commits.iter().map(|c| c.age.len()).max().unwrap_or(0),
        author: commits
            .iter()
            .map(|c| text_cols(&c.author))
            .max()
            .unwrap_or(0)
            .min(AUTHOR_COLS_MAX),
        is_narrow: false,
    }
}

pub fn narrow_cols(age: usize, author: usize, room: usize) -> (usize, usize) {
    if age + author + 4 + TITLE_COLS_MIN <= room {
        (age, author)
    } else if age + 2 + TITLE_COLS_MIN <= room {
        (age, 0)
    } else {
        (0, 0)
    }
}

pub fn side_cols(
    age: &str,
    author: &str,
    (age_cols, author_cols): (usize, usize),
    find: &str,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();

    if age_cols > 0 {
        let age = format!("{age:<age_cols$}");

        spans.extend([Span::styled(age, palette::muted()), Span::raw("  ")]);
    }

    if author_cols > 0 {
        let author = padded(author, author_cols);

        spans.extend(lit(&author, Style::new().fg(Color::Blue), find));
        spans.push(Span::raw("  "));
    }

    spans
}

fn commit_line(
    commit: &Commit,
    cells: &[Cell],
    cols: LogCols,
    width: usize,
    find: &str,
) -> (Line<'static>, Line<'static>) {
    let sha = commit.sha.get(..7).unwrap_or(&commit.sha);
    let mut spans = vec![Span::raw(" ")];

    spans.extend(lit(sha, Style::new().fg(Color::Yellow), find));
    spans.push(Span::raw("  "));
    spans.extend(side_cols(
        &commit.age,
        &commit.author,
        (cols.age, cols.author),
        find,
    ));

    for &(glyph, fill, lane) in cells {
        let style = Style::new().fg(LANE_COLORS[lane % LANE_COLORS.len()]);

        spans.push(Span::styled(glyph, style));
        spans.push(Span::styled(fill, style));
    }

    spans.push(Span::raw(" ".repeat(2 * (cols.graph - cells.len()) + 1)));

    let used: usize = spans.iter().map(Span::width).sum();
    let room = width.saturating_sub(used + 1);
    let refs_cols = if cols.is_narrow { room / 3 } else { room / 2 };
    let refs = refs_label(&commit.refs, refs_cols);
    let gap = if refs.is_empty() { 0 } else { 1 };

    let subject_cols = room.saturating_sub(refs.width() + gap);
    let subject = fitted_text(&commit.subject, subject_cols, cols.is_narrow);

    spans.extend(lit(&subject, Style::new(), find));

    let refs = Line::from(lit(&refs, Style::new().fg(Color::Magenta), find));

    (Line::from(spans), refs)
}

pub fn fitted_text(text: &str, cols: usize, is_narrow: bool) -> String {
    if is_narrow {
        cut_end(text, cols)
    } else {
        clip(text, cols).to_owned()
    }
}

pub fn padded(text: &str, cols: usize) -> String {
    let kept = clip(text, cols);
    let gap = cols - text_cols(kept);

    format!("{kept}{}", " ".repeat(gap))
}

pub fn graph_rows(commits: &[Commit]) -> Vec<Vec<Cell>> {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut out = Vec::with_capacity(commits.len());

    for commit in commits {
        let sha = Some(commit.sha.as_str());
        let col = match lanes.iter().position(|held| *held == sha) {
            Some(col) => col,
            None => free_lane(&mut lanes),
        };
        let merging: Vec<usize> = (0..lanes.len())
            .filter(|&lane| lane != col && lanes[lane] == sha)
            .collect();

        for &lane in &merging {
            lanes[lane] = None;
        }

        lanes[col] = commit.parents.first().map(String::as_str);

        let mut joined = Vec::new();

        for parent in commit.parents.iter().skip(1) {
            match lanes.iter().position(|held| *held == Some(parent.as_str())) {
                Some(lane) => joined.push((lane, false)),
                None => {
                    let lane = free_lane(&mut lanes);

                    lanes[lane] = Some(parent);
                    joined.push((lane, true));
                }
            }
        }

        out.push(graph_cells(&lanes, col, &merging, &joined));

        while lanes.last() == Some(&None) {
            lanes.pop();
        }
    }

    out
}

fn free_lane(lanes: &mut Vec<Option<&str>>) -> usize {
    match lanes.iter().position(Option::is_none) {
        Some(i) => i,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

fn graph_cells(
    lanes: &[Option<&str>],
    col: usize,
    merging: &[usize],
    joined: &[(usize, bool)],
) -> Vec<Cell> {
    let edges = merging.iter().chain(joined.iter().map(|(i, _)| i));
    let low = edges.clone().fold(col, |low, &i| low.min(i));
    let high = edges.fold(col, |high, &i| high.max(i));

    (0..lanes.len().min(LANES_MAX))
        .map(|i| {
            let joint = joined.iter().find(|&&(j, _)| j == i);
            let glyph = if i == col {
                "●"
            } else if merging.contains(&i) {
                if i > col { "╯" } else { "╰" }
            } else if let Some(&(_, is_new)) = joint {
                match (is_new, i > col) {
                    (true, true) => "╮",
                    (true, false) => "╭",
                    (false, true) => "┤",
                    (false, false) => "├",
                }
            } else if lanes[i].is_some() {
                "│"
            } else if low < i && i < high {
                "─"
            } else {
                " "
            };
            let fill = if low <= i && i < high { "─" } else { " " };

            (glyph, fill, i)
        })
        .collect()
}

fn refs_label(refs: &str, cols: usize) -> String {
    if refs.is_empty() || cols < REFS_COLS_MIN {
        return String::new();
    }

    let full = format!("({refs})");

    if full.width() <= cols {
        full
    } else {
        format!("({}…)", clip(refs, cols - 3))
    }
}

pub fn draw_head(frame: &mut Frame, area: Rect, head: &[Line<'static>]) {
    if area.height == 0 {
        return;
    }

    let block = Block::new()
        .borders(Borders::BOTTOM)
        .border_style(palette::rule());
    let more = Line::styled(" …", palette::muted());

    frame.render_widget(block, area);

    for (pick, rect) in head_rows(area, head.len()) {
        let mut line = pick.map_or_else(|| more.clone(), |k| head[k].clone());

        if in_narrow(frame) {
            line = cut_line(line, rect.width.into());
        }

        frame.render_widget(line, rect);
    }
}

pub fn cut_line(mut line: Line<'static>, cols: usize) -> Line<'static> {
    if line.width() <= cols {
        return line;
    }

    let mut room = cols;

    for span in &mut line.spans {
        if room > 0 && span.width() < room {
            room -= span.width();
            continue;
        }

        let text = if room == 0 {
            String::new()
        } else {
            cut_end(&format!("{}…", span.content), room)
        };

        span.content = text.into();
        room = 0;
    }

    line
}

pub fn head_rows(area: Rect, len: usize) -> Vec<(Option<usize>, Rect)> {
    let room = area.height.saturating_sub(1);
    let picks = head_picks(len, room.into());

    picks
        .into_iter()
        .zip(area.y..area.y + room)
        .map(|(pick, y)| (pick, row_rect(area, y)))
        .collect()
}

fn head_picks(len: usize, room: usize) -> Vec<Option<usize>> {
    if len <= room || room <= HEAD_TAIL + 1 {
        return (0..len.min(room)).map(Some).collect();
    }

    let top = room - HEAD_TAIL - 1;
    let mut out: Vec<Option<usize>> = (0..top).map(Some).collect();

    out.push(None);
    out.extend((len - HEAD_TAIL..len).map(Some));
    assert_eq!(out.len(), room);

    out
}

pub fn log_key(state: &mut State, code: KeyCode) {
    if code == KeyCode::Char('/') {
        let nav = state.work.nav;
        let target = target_of(true, false, state.history.focus, nav.focus);

        open_prompt(state, target, nav);
        return;
    }

    match history_key(&mut state.history, code, &state.branches, &mut state.find) {
        Ok(Act::Open) => {
            if let Some(commit) = state.history.log.commits.get(state.history.at) {
                match open_commit(commit) {
                    Ok(screen) => state.opened.commit = Some(screen),
                    Err(err) => state.notice = Some(failure(&err)),
                }
            }
        }
        Ok(Act::Switch(branch)) => {
            let history = &mut state.history;

            state.notice = start_switch(&mut state.job, history, &state.branches, branch);
        }
        Ok(Act::Stay) => {}
        Err(err) => state.notice = Some(failure(&err)),
    }
}

pub fn history_key(
    history: &mut History,
    code: KeyCode,
    branches: &[Branch],
    find: &mut String,
) -> io::Result<Act> {
    if code == KeyCode::Char('\\') {
        history.show_branches = !history.show_branches;
        history.focus = if history.show_branches {
            Pane::Branches
        } else {
            Pane::Commits
        };
        return Ok(Act::Stay);
    }

    match history.focus {
        Pane::Commits => match code {
            KeyCode::Enter => return Ok(Act::Open),
            KeyCode::Char('n') | KeyCode::Char('N') => {
                let hit = |k: usize| commit_hit(&history.log.commits[k], find);
                let forward = code == KeyCode::Char('n');

                if let Some(k) = step(history.log.commits.len(), history.at, forward, hit) {
                    history.at = k;
                }
            }
            KeyCode::Esc if !find.is_empty() => find.clear(),
            KeyCode::Esc | KeyCode::Char('h') if history.show_branches => {
                history.focus = Pane::Branches
            }
            _ => {
                if let Some(at) = moved(history.at, history.log.commits.len(), code) {
                    history.at = at;
                }
            }
        },
        Pane::Branches => {
            if let Some(branch) = branch_key(history, code, branches, find)? {
                return Ok(Act::Switch(branch));
            }

            follow_branch(history, branches)?;
        }
    }

    Ok(Act::Stay)
}

pub fn follow_branch(history: &mut History, branches: &[Branch]) -> io::Result<()> {
    if let Some(branch) = history.tree.get(history.entry).and_then(|entry| entry.file)
        && history.branch != Some(branch)
    {
        show_branch(history, branches, branch)?;
    }

    Ok(())
}

pub fn show_branch(history: &mut History, branches: &[Branch], branch: usize) -> io::Result<()> {
    history.log = Log::new(diff::log(&branches[branch].refname, diff::LOG_FIRST)?);
    history.branch = Some(branch);
    history.at = 0;
    history.top = 0;

    Ok(())
}

fn open_commit(commit: &Commit) -> io::Result<Screen> {
    let lines = diff::commit_lines(commit)?;
    let detail = diff::commit_detail(commit)?;
    let mut screen = Screen::new(Patch::new(lines));

    screen.head = commit_head(commit, &detail, &screen.patch.files);

    Ok(screen)
}

fn commit_head(commit: &Commit, detail: &Detail, files: &[FileStat]) -> Vec<Line<'static>> {
    let sha = commit.sha.get(..7).unwrap_or(&commit.sha).to_owned();
    let pr = detail
        .pr
        .map_or(String::new(), |number| format!(" · #{number}"));
    let added: u32 = files.iter().map(|stat| stat.added).sum();
    let removed: u32 = files.iter().map(|stat| stat.removed).sum();

    let muted = palette::muted();
    let mut out = vec![Line::styled(
        format!(" {}", commit.subject),
        Style::new().add_modifier(Modifier::BOLD),
    )];

    if !detail.body.is_empty() {
        let body: Vec<&str> = detail.body.lines().collect();
        let trailers = trailer_start(&body);

        out.push(Line::raw(""));

        for (k, line) in body.iter().enumerate() {
            let style = if k >= trailers { muted } else { Style::new() };

            out.push(Line::styled(format!(" {}", printable(line, 0)), style));
        }
    }

    out.push(Line::raw(""));
    out.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(sha, Style::new().fg(Color::Yellow)),
        Span::styled(" · ", muted),
        Span::styled(commit.author.clone(), Style::new().fg(Color::Blue)),
    ]));
    out.push(Line::from(vec![
        Span::raw(format!(" {}", detail.date)),
        Span::styled(format!(" · {}", commit.age), muted),
        Span::styled(pr, Style::new().fg(Color::Magenta)),
        Span::styled(tags(&commit.refs), Style::new().fg(Color::Magenta)),
    ]));
    out.push(Line::raw(""));
    out.push(Line::from(vec![
        Span::raw(format!(" {} changed  ", plural(files.len(), "file"))),
        Span::styled(format!("+{added}"), Style::new().fg(Color::Green)),
        Span::raw("  "),
        Span::styled(format!("-{removed}"), Style::new().fg(Color::Red)),
    ]));

    out
}

pub fn trailer_start(body: &[&str]) -> usize {
    let start = body
        .iter()
        .rposition(|line| line.trim().is_empty())
        .map_or(0, |k| k + 1);
    let is_trailer = |line: &&str| {
        line.split_once(": ")
            .is_some_and(|(key, _)| is_trailer_key(key))
    };

    if start < body.len() && body[start..].iter().all(is_trailer) {
        start
    } else {
        body.len()
    }
}

fn is_trailer_key(key: &str) -> bool {
    let is_word = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');

    is_word && (key.contains('-') || TRAILER_WORDS.contains(&key))
}

fn tags(refs: &str) -> String {
    let tags: Vec<&str> = refs
        .split(", ")
        .filter_map(|name| name.strip_prefix("tag: "))
        .collect();

    if tags.is_empty() {
        String::new()
    } else {
        format!(" · tag: {}", tags.join(", "))
    }
}

pub fn scroll_log(history: &mut History, height: usize, down: bool) {
    let top_max = history.log.commits.len().saturating_sub(height);

    history.top = if down {
        (history.top + WHEEL_ROWS).min(top_max)
    } else {
        history.top.saturating_sub(WHEEL_ROWS)
    };

    let bottom = (history.top + height).saturating_sub(1).max(history.top);

    history.at = history.at.clamp(history.top, bottom);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_head_keeps_its_last_three_lines() {
        assert_eq!(head_picks(4, 6), [Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(
            head_picks(9, 6),
            [Some(0), Some(1), None, Some(6), Some(7), Some(8)]
        );
        assert_eq!(head_picks(9, 4), [Some(0), Some(1), Some(2), Some(3)]);
    }

    #[test]
    fn trailers_are_the_last_paragraph_of_key_value_lines() {
        assert_eq!(trailer_start(&["Signed-off-by: A <a@x>"]), 0);
        assert_eq!(trailer_start(&["why", "", "Co-authored-by: B <b@x>"]), 2);
        assert_eq!(
            trailer_start(&["why", "", "note: not a trailer list", "more"]),
            4
        );
        assert_eq!(trailer_start(&["plain body"]), 1);
        assert_eq!(trailer_start(&["ci: code owners for every path"]), 1);
        assert_eq!(trailer_start(&["why", "", "Fixes: #4"]), 2);
    }

    #[test]
    fn header_lists_only_tags_from_refs() {
        assert_eq!(
            tags("HEAD -> main, tag: v0.1.1, origin/main"),
            " · tag: v0.1.1"
        );
        assert_eq!(tags("tag: v2, tag: v1"), " · tag: v2, v1");
        assert_eq!(tags("main"), "");
    }

    #[test]
    fn graph_opens_a_lane_at_a_merge_and_closes_it_at_the_base() {
        let commit = |sha: &str, parents: &[&str]| Commit {
            sha: sha.to_owned(),
            parents: parents.iter().map(|p| p.to_string()).collect(),

            author: String::new(),
            age: String::new(),
            refs: String::new(),
            subject: String::new(),
        };
        let commits = [
            commit("m", &["a", "b"]),
            commit("b", &["a"]),
            commit("c", &["a"]),
            commit("a", &[]),
        ];
        let text = |row: &[Cell]| -> String {
            row.iter()
                .flat_map(|&(glyph, fill, _)| [glyph, fill])
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        let rows: Vec<String> = graph_rows(&commits).iter().map(|r| text(r)).collect();

        assert_eq!(rows, ["●─╮", "│ ●", "│ │ ●", "●─╯─╯"]);
    }

    fn commit_by(author: &str) -> Commit {
        Commit {
            sha: "0123456789".to_owned(),
            parents: Vec::new(),

            author: author.to_owned(),
            age: "2 days ago".to_owned(),
            refs: String::new(),
            subject: "why".to_owned(),
        }
    }

    #[test]
    fn a_commit_head_says_file_or_files() {
        let detail = Detail {
            date: "Mon Dec 28".to_owned(),
            body: String::new(),
            pr: None,
        };
        let stat = FileStat {
            line: 0,
            change: Change::Modified,
            added: 2,
            removed: 1,
        };
        let last = |files: &[FileStat]| {
            let head = commit_head(&commit_by("al"), &detail, files);

            head.last().map(Line::to_string).expect("a line")
        };

        assert_eq!(last(&[]), " 0 files changed  +0  -0");
        assert_eq!(last(&[stat]), " 1 file changed  +2  -1");
        assert_eq!(last(&[stat; 2]), " 2 files changed  +4  -2");
    }

    #[test]
    fn author_names_of_any_script_keep_the_columns() {
        let names = [
            "al",
            "Zoë Müller",
            "山田太郎",
            "a name of thirty plain letters",
        ];
        let log = |names: &[&str]| {
            let commits = names.iter().map(|name| commit_by(name)).collect();

            Log::new(LogPage {
                commits,
                is_cut: false,
            })
        };

        assert_eq!(log_cols(&log(&["Zoë"]), 0..1).author, 3);
        assert_eq!(padded("Zoë", 5), "Zoë  ");
        assert_eq!(padded("山田太郎", 7), "山田太 ");

        let log = log(&names);
        let cols = log_cols(&log, 0..names.len());
        let place = |commit: &Commit| {
            let (line, _) = commit_line(commit, &[], cols, 80, "");
            let row = line.to_string();

            text_cols(row.split("why").next().expect("a start"))
        };

        let places: Vec<usize> = log.commits.iter().map(place).collect();

        assert_eq!(places, [places[0]; 4]);
        assert_eq!(cols.author, AUTHOR_COLS_MAX);
    }

    #[test]
    fn a_cut_line_says_so_with_an_ellipsis() {
        let line = Line::from(vec![
            Span::raw("one "),
            Span::raw("two"),
            Span::raw(" three"),
        ]);
        let cut = |cols: usize| cut_line(line.clone(), cols).to_string();

        assert_eq!(cut(13), "one two three");
        assert_eq!(cut(12), "one two thr…");
        assert_eq!(cut(7), "one tw…");
        assert_eq!(cut(4), "one…");
        assert_eq!(cut(1), "…");
        assert_eq!(cut(0), "");

        for cols in 0..13 {
            assert!(cut_line(line.clone(), cols).width() <= cols);
        }
    }

    #[test]
    fn a_narrow_list_gives_the_subject_the_room() {
        assert_eq!(narrow_cols(12, 6, 60), (12, 6));
        assert_eq!(narrow_cols(12, 6, 45), (12, 0));
        assert_eq!(narrow_cols(12, 6, 41), (0, 0));
    }

    #[test]
    fn refs_stay_whole_or_get_cut_with_an_ellipsis() {
        assert_eq!(refs_label("main", 20), "(main)");
        assert_eq!(refs_label("HEAD -> main, origin/main", 12), "(HEAD -> m…)");
        assert_eq!(refs_label("main", 3), "");
        assert_eq!(refs_label("", 20), "");
        assert_eq!(clip("héllo", 2), "hé");
        assert_eq!(clip("日本語", 3), "日");
    }
}
