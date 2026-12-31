use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io, mem,
    ops::Range,
    path::{Path, PathBuf},
    process,
    str::FromStr,
    sync::{Arc, OnceLock, mpsc},
    thread,
    time::Duration,
};

use theme as palette;

mod binary;
mod comments;
mod emphasis;
mod gh;
mod git;
mod names;
mod review;
mod stash;
mod syntax;
mod tree;
mod view;

pub use view::Tab;

use binary::Binary;

const NEW_FILES_PAGE: usize = 200;
const PATHS_PER_CALL: usize = 200;
const READERS: usize = 8;

const COMMANDS_MAX: usize = 200;
const LOG_FIRST: u32 = 500;
const LOG_MAX: u32 = 50_000;

const CONFLICT_CONTEXT: usize = 3;

const OPENER_WAIT_MAX: Duration = Duration::from_millis(500);

const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const EMPTY_TREE_SHA256: &str = "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

static START: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    File(Arc<str>, Change),
    Rename(Arc<str>),
    Hunk(Arc<str>),
    Same { old: u32, new: u32, line: Arc<str> },
    Add { new: u32, line: Arc<str> },
    Del { old: u32, line: Arc<str> },
    Binary(Arc<Binary>),
    Note(Arc<str>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Modified,
    Added,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Unmerged,
    Staged,
    Unstaged,
    Untracked,
}

#[derive(Debug, Default)]
struct Work {
    sections: Vec<(Stage, Vec<Line>)>,
    hidden: Vec<String>,
}

#[derive(Debug)]
struct Commit {
    sha: String,
    parents: Vec<String>,

    author: String,
    age: String,
    refs: String,
    subject: String,
}

#[derive(Debug, Default)]
struct LogPage {
    commits: Vec<Commit>,
    is_cut: bool,
}

#[derive(Debug)]
struct Branch {
    name: String,
    refname: String,
    is_head: bool,
}

#[derive(Debug)]
struct Detail {
    date: String,
    body: String,
    pr: Option<u32>,
}

enum Feed {
    Text(String),
    Done(io::Result<process::ExitStatus>),
}

struct Job {
    doing: &'static str,
    done: &'static str,
    title: Option<String>,

    is_live: bool,
    text: String,
    receiver: mpsc::Receiver<Feed>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrTarget {
    number: u32,
    repo: Option<String>,
}

#[derive(Default)]
struct Head<'a> {
    ids: Option<(&'a str, &'a str)>,
    modes: (Option<&'a str>, Option<&'a str>),
}

impl PrTarget {
    pub fn with_repo(self, repo: Option<String>) -> io::Result<PrTarget> {
        if self.repo.is_some() && repo.is_some() {
            return Err(io::Error::other("the link already names the repository"));
        }

        Ok(PrTarget {
            repo: self.repo.or(repo),
            ..self
        })
    }
}

impl FromStr for PrTarget {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<PrTarget, Self::Err> {
        if let Ok(number) = text.parse() {
            return Ok(PrTarget { number, repo: None });
        }

        linked_pr(text).ok_or("expected a number or a link to a pull request")
    }
}

impl Job {
    fn busy(&self) -> String {
        format!("busy: {}…", self.doing)
    }
}

impl Head<'_> {
    fn mode_note(self) -> Option<Line> {
        let (Some(old), Some(new), None) = (self.modes.0, self.modes.1, self.ids) else {
            return None;
        };

        Some(Line::Note(format!("file mode {old} → {new}").into()))
    }
}

fn linked_pr(link: &str) -> Option<PrTarget> {
    let address = link
        .strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))?;
    let path = address.split(['?', '#']).next()?;
    let parts: Vec<&str> = path.split('/').collect();

    let [host, owner, repo, "pull", number, ..] = parts[..] else {
        return None;
    };

    let repo = format!("{host}/{owner}/{repo}");
    let number = number.parse().ok()?;

    is_repo_name(&repo).then_some(PrTarget {
        number,
        repo: Some(repo),
    })
}

pub fn diff(tab: Tab, pr: Option<PrTarget>) -> io::Result<()> {
    if pr.as_ref().is_some_and(|pr| pr.number == 0) {
        return Err(io::Error::other("pull request numbers start at 1"));
    }

    if let Some(PrTarget {
        number,
        repo: Some(repo),
    }) = pr
    {
        return pr_only(number, repo);
    }

    go_to_top()?;

    let pull = pr.map(|pr| pr.number);
    let tab = if pull.is_some() { Tab::Prs } else { tab };
    let opening = view::Opening {
        pull,
        prs_only: false,
    };

    let branches = branches()?;
    let fetched = fetch_missing(&branches)?;

    view::run(
        tab,
        work(NEW_FILES_PAGE)?,
        log("HEAD", LOG_FIRST)?,
        branches,
        fetched,
        opening,
    )
}

fn pr_only(number: u32, repo: String) -> io::Result<()> {
    assert!(number > 0);

    if !is_repo_name(&repo) {
        return Err(io::Error::other(format!(
            "{repo}: expected owner/repo or host/owner/repo"
        )));
    }

    gh::use_repo(repo);

    let opening = view::Opening {
        pull: Some(number),
        prs_only: true,
    };

    view::run(
        Tab::Prs,
        Work::default(),
        LogPage::default(),
        Vec::new(),
        None,
        opening,
    )
}

fn is_repo_name(repo: &str) -> bool {
    let parts: Vec<&str> = repo.split('/').collect();
    let is_part = |part: &&str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };

    (2..=3).contains(&parts.len()) && parts.iter().all(is_part)
}

fn root() -> &'static Path {
    Path::new(".")
}

fn go_to_top() -> io::Result<()> {
    let up = git::up_to_top(root())?;
    let set = START.set(env::current_dir()?);

    assert!(set.is_ok(), "the start folder is set once");

    if up.is_empty() {
        return Ok(());
    }

    env::set_current_dir(up)
}

fn fetch_missing(branches: &[Branch]) -> io::Result<Option<Job>> {
    let missing = missing_remotes(&git::remotes(root())?, branches);

    if missing.is_empty() {
        return Ok(None);
    }

    let mut args = ["fetch", "--quiet", "--no-write-fetch-head", "--multiple"]
        .map(String::from)
        .to_vec();

    args.extend(missing);

    Ok(Some(Job {
        title: None,
        ..job("fetching", "fetched", args, false)
    }))
}

fn missing_remotes(remotes: &str, branches: &[Branch]) -> Vec<String> {
    remotes
        .lines()
        .filter(|remote| {
            let prefix = format!("refs/remotes/{remote}/");

            !branches
                .iter()
                .any(|branch| branch.refname.starts_with(&prefix))
        })
        .map(Into::into)
        .collect()
}

fn branches() -> io::Result<Vec<Branch>> {
    Ok(parse_branches(&git::branches(root())?))
}

fn parse_branches(out: &str) -> Vec<Branch> {
    out.lines()
        .filter_map(|row| {
            let (head, refname) = row.split_once('\0')?;

            if refname.ends_with("/HEAD") {
                return None;
            }

            let name = refname
                .strip_prefix("refs/heads/")
                .or_else(|| refname.strip_prefix("refs/remotes/"))?;

            Some(Branch {
                name: name.to_owned(),
                refname: refname.to_owned(),
                is_head: head == "*",
            })
        })
        .collect()
}

fn log(rev: &str, max: u32) -> io::Result<LogPage> {
    assert!(max > 0);

    if rev == "HEAD" && !git::has_commits(root())? {
        return Ok(LogPage::default());
    }

    let mut commits = parse_log(&git::log(root(), rev, max + 1)?);
    let is_cut = commits.len() > max as usize;

    commits.truncate(max as usize);

    Ok(LogPage { commits, is_cut })
}

fn parse_log(log: &str) -> Vec<Commit> {
    log.lines()
        .filter_map(|row| {
            let mut fields = row.splitn(6, '\0');

            Some(Commit {
                sha: fields.next()?.to_owned(),
                parents: fields
                    .next()?
                    .split(' ')
                    .filter(|parent| !parent.is_empty())
                    .map(Into::into)
                    .collect(),

                author: fields.next()?.to_owned(),
                age: fields.next()?.to_owned(),
                refs: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect()
}

fn work(new_files_max: usize) -> io::Result<Work> {
    assert!(new_files_max > 0);

    let root = root();
    let conflicts = git::unmerged(root)?
        .iter()
        .flat_map(|path| match conflict_text(path) {
            Ok(text) => conflict_lines(path, &text),
            Err(err) => unreadable(path, &err),
        })
        .collect();

    let mut new_files = git::untracked(root)?;
    let hidden = new_files.split_off(new_files.len().min(new_files_max));
    let untracked = read_new_files(&new_files);

    let staged = with_sizes(parse(&git::diff(root, ["--cached"])?));

    let (patch, blocked) = unstaged()?;
    let mut changed = on_disk(parse(&patch));

    for (path, err) in &blocked {
        changed.extend(unreadable(path, err));
    }

    let sections = vec![
        (Stage::Unmerged, conflicts),
        (Stage::Staged, staged),
        (Stage::Unstaged, changed),
        (Stage::Untracked, untracked),
    ];

    Ok(Work { sections, hidden })
}

fn unstaged() -> io::Result<(String, Vec<(String, io::Error)>)> {
    let root = root();
    let failed = match git::diff(root, None::<&str>) {
        Ok(patch) => return Ok((patch, Vec::new())),
        Err(err) => err,
    };

    let mut readable = vec!["--".to_owned()];
    let mut blocked = Vec::new();

    for path in git::changed(root)? {
        match read_error(&path) {
            Some(err) => blocked.push((path, err)),
            None => readable.push(path),
        }
    }

    if blocked.is_empty() {
        return Err(failed);
    }

    let patch = if readable.len() > 1 {
        git::diff(root, &readable)?
    } else {
        String::new()
    };

    Ok((patch, blocked))
}

fn read_error(path: &str) -> Option<io::Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => fs::File::open(path).err(),
        Ok(meta) if meta.is_dir() || meta.is_symlink() => None,
        Ok(_) => Some(io::Error::other("it is not a regular file")),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => Some(err),
    }
}

fn with_sizes(mut lines: Vec<Line>) -> Vec<Line> {
    binary::read_sizes(root(), &mut lines);

    lines
}

fn on_disk(mut lines: Vec<Line>) -> Vec<Line> {
    binary::with_files(&mut lines);

    with_sizes(lines)
}

fn read_new_files(paths: &[String]) -> Vec<Line> {
    let read = |part: &[String]| -> Vec<Line> {
        part.iter().flat_map(|path| untracked_lines(path)).collect()
    };
    let count = paths.len().div_ceil(READERS).max(1);

    thread::scope(|scope| {
        let readers: Vec<_> = paths
            .chunks(count)
            .map(|part| scope.spawn(move || read(part)))
            .collect();

        readers
            .into_iter()
            .flat_map(|reader| reader.join().expect("a reader of new files"))
            .collect()
    })
}

fn untracked_lines(path: &str) -> Vec<Line> {
    if let Some(folder) = path.strip_suffix('/') {
        return noted(
            folder,
            "its own git repository; staging adds only a link to it",
        );
    }

    if let Ok(target) = fs::read_link(path) {
        return link_lines(path, &target.to_string_lossy());
    }

    match git::untracked_diff(root(), path) {
        Ok(patch) => on_disk(parse(&patch)),
        Err(_) if path.contains(char::REPLACEMENT_CHARACTER) => {
            noted(path, "cannot read this file: its name is not UTF-8")
        }
        Err(_) if fs::symlink_metadata(path).is_err() => Vec::new(),
        Err(err) => unreadable(path, &read_error(path).unwrap_or(err)),
    }
}

fn link_lines(path: &str, target: &str) -> Vec<Line> {
    vec![
        Line::File(path.into(), Change::Added),
        Line::Hunk("@@ -0,0 +1 @@".into()),
        Line::Add {
            new: 1,
            line: target.into(),
        },
        Line::Note("\\ No newline at end of file".into()),
    ]
}

fn unreadable(path: &str, err: &io::Error) -> Vec<Line> {
    noted(path, &format!("cannot read this file: {err}"))
}

fn noted(path: &str, note: &str) -> Vec<Line> {
    vec![
        Line::File(path.into(), Change::Modified),
        Line::Note(note.into()),
    ]
}

fn conflict_text(path: &str) -> io::Result<String> {
    if Path::new(path).is_dir() {
        return Ok(String::new());
    }

    match fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err),
    }
}

fn conflict_lines(path: &str, text: &str) -> Vec<Line> {
    let rows: Vec<&str> = text.split_terminator('\n').collect();
    let number = |k: usize| k as u32 + 1;
    let same = |k: usize| Line::Same {
        old: number(k),
        new: number(k),
        line: rows[k].into(),
    };

    let mut out = vec![Line::File(path.into(), Change::Modified)];
    let mut shown = 0;
    let mut k = 0;

    while k < rows.len() {
        if !rows[k].starts_with("<<<<<<<") {
            k += 1;
            continue;
        }

        let start = k;
        let Some(mid) = (start..rows.len()).find(|&i| rows[i].starts_with("=======")) else {
            break;
        };

        let Some(end) = (mid..rows.len()).find(|&i| rows[i].starts_with(">>>>>>>")) else {
            break;
        };

        let ours_end = (start..mid)
            .find(|&i| rows[i].starts_with("|||||||"))
            .unwrap_or(mid);
        let next = (end + 1..rows.len())
            .find(|&i| rows[i].starts_with("<<<<<<<"))
            .unwrap_or(rows.len());

        out.push(Line::Hunk(
            format!("@@ {} ⇄ {} @@", rows[start], rows[end]).into(),
        ));
        out.extend((start.saturating_sub(CONFLICT_CONTEXT).max(shown)..start).map(same));

        out.extend((start + 1..ours_end).map(|i| Line::Del {
            old: number(i),
            line: rows[i].into(),
        }));
        out.extend((mid + 1..end).map(|i| Line::Add {
            new: number(i),
            line: rows[i].into(),
        }));

        shown = (end + 1 + CONFLICT_CONTEXT).min(next);
        out.extend((end + 1..shown).map(same));
        k = end + 1;
    }

    if out.len() == 1 {
        out.push(Line::Note(
            "no conflict markers: binary, or deleted on one side".into(),
        ));
    }

    out
}

fn parse(patch: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut head = Head::default();
    let mut in_hunk = false;
    let (mut old, mut new) = (0u32, 0u32);

    for text in patch.split_terminator('\n') {
        if let Some(names) = text.strip_prefix("diff --git ") {
            out.extend(mem::take(&mut head).mode_note());
            in_hunk = false;

            out.push(Line::File(
                names::header_path(names).into(),
                Change::Modified,
            ));
            continue;
        }

        if text.starts_with("diff ") {
            in_hunk = false;
            continue;
        }

        if let Some(start) = hunk_start(text) {
            in_hunk = true;
            (old, new) = start;

            out.push(Line::Hunk(text.into()));
            continue;
        }

        if !in_hunk {
            parse_head(text, &mut head, &mut out);
            continue;
        }

        let body = text.get(1..).unwrap_or("");

        match text.as_bytes().first() {
            Some(b' ') | None => {
                out.push(Line::Same {
                    old,
                    new,
                    line: body.into(),
                });
                (old, new) = (old + 1, new + 1);
            }
            Some(b'-') => {
                out.push(Line::Del {
                    old,
                    line: body.into(),
                });
                old += 1;
            }
            Some(b'+') => {
                out.push(Line::Add {
                    new,
                    line: body.into(),
                });
                new += 1;
            }
            Some(b'\\') => out.push(Line::Note(text.into())),
            _ => {}
        }
    }

    out.extend(head.mode_note());

    out
}

fn parse_head<'a>(text: &'a str, head: &mut Head<'a>, out: &mut Vec<Line>) {
    if let Some(mode) = text.strip_prefix("old mode ") {
        head.modes.0 = Some(mode);
    } else if let Some(mode) = text.strip_prefix("new mode ") {
        head.modes.1 = Some(mode);
    } else if text.starts_with("new file mode ") {
        mark_change(out, Change::Added);
    } else if text.starts_with("deleted file mode ") {
        mark_change(out, Change::Deleted);
    } else if let Some(ids) = text.strip_prefix("index ") {
        head.ids = ids.split(' ').next().and_then(|ids| ids.split_once(".."));

        let empty = head.ids.and_then(|(old, new)| binary::empty_note(old, new));
        out.extend(empty.map(|note| Line::Note(note.into())));
    } else if text.starts_with("Binary files ") {
        let (old, new) = head.ids.unwrap_or(("?", "?"));

        out.push(Line::Binary(Arc::new(Binary::of_ids(old, new))));
    } else {
        parse_rename(text, out);
    }
}

fn parse_rename(text: &str, out: &mut Vec<Line>) {
    if let Some(from) = text.strip_prefix("rename from ") {
        out.push(Line::Rename(names::unquote(from).into()));
        return;
    }

    let Some(to) = text.strip_prefix("rename to ") else {
        return;
    };

    if let Some((path, change)) = last_file(out) {
        *path = names::unquote(to).into();
        *change = Change::Renamed;
    }
}

fn mark_change(out: &mut [Line], is: Change) {
    if let Some((_, change)) = last_file(out) {
        *change = is;
    }
}

fn last_file(out: &mut [Line]) -> Option<(&mut Arc<str>, &mut Change)> {
    out.iter_mut().rev().find_map(|line| match line {
        Line::File(path, change) => Some((path, change)),
        _ => None,
    })
}

/// parses: `@@ -9,7 +9,7 @@ description.workspace = true`
fn hunk_start(text: &str) -> Option<(u32, u32)> {
    let ranges = text.strip_prefix("@@ -")?.split(" @@").next()?;
    let (old, new) = ranges.split_once(" +")?;

    let start = |range: &str| -> Option<u32> { range.split(',').next()?.parse().ok() };

    Some((start(old)?, start(new)?))
}

fn job(doing: &'static str, done: &'static str, args: Vec<String>, is_live: bool) -> Job {
    let shown: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|&arg| arg != "--progress")
        .collect();
    let title = format!("git {}", shown.join(" "));

    let mut job = running(doing, done, title, move |on_text| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();

        git::sync(root(), &args, on_text)
    });

    job.is_live = is_live;

    job
}

fn running<F>(doing: &'static str, done: &'static str, title: String, work: F) -> Job
where
    F: FnOnce(&mut dyn FnMut(&str)) -> io::Result<process::ExitStatus> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || {
        let mut on_text = |chunk: &str| _ = sender.send(Feed::Text(chunk.to_owned()));
        let status = work(&mut on_text);

        _ = sender.send(Feed::Done(status));
    });

    Job {
        doing,
        done,
        title: Some(title),

        is_live: false,
        text: String::new(),
        receiver,
    }
}

fn stamp(new_files_max: usize) -> io::Result<u64> {
    let root = root();
    let mut hasher = DefaultHasher::new();

    git::diff(root, ["--cached"])?.hash(&mut hasher);
    git::refs(root)?.hash(&mut hasher);
    git::stash_ids(root)?.hash(&mut hasher);

    let (patch, blocked) = unstaged()?;

    patch.hash(&mut hasher);

    for (path, _) in &blocked {
        path.hash(&mut hasher);
    }

    let new_files = git::untracked(root)?;

    new_files.hash(&mut hasher);

    for path in new_files.iter().take(new_files_max) {
        let meta = fs::symlink_metadata(path).ok();

        meta.as_ref().map(fs::Metadata::len).hash(&mut hasher);
        meta.and_then(|meta| meta.modified().ok()).hash(&mut hasher);
    }

    Ok(hasher.finish())
}

fn commit_lines(commit: &Commit) -> io::Result<Vec<Line>> {
    let parent = commit
        .parents
        .first()
        .map_or_else(|| empty_tree(&commit.sha), String::as_str);
    let patch = git::diff(root(), [parent, commit.sha.as_str()])?;

    Ok(with_sizes(parse(&patch)))
}

fn empty_tree(sha: &str) -> &'static str {
    if sha.len() == EMPTY_TREE_SHA256.len() {
        EMPTY_TREE_SHA256
    } else {
        EMPTY_TREE_SHA1
    }
}

fn commit_detail(commit: &Commit) -> io::Result<Detail> {
    let out = git::show(root(), &commit.sha)?;
    let (date, body) = out.split_once('\0').unwrap_or((&out, ""));

    Ok(Detail {
        date: date.to_owned(),
        body: body.trim().to_owned(),
        pr: pr_number(&commit.subject),
    })
}

fn pr_number(subject: &str) -> Option<u32> {
    let digits = if let Some(rest) = subject.strip_prefix("Merge pull request #") {
        rest.split(' ').next()?
    } else {
        subject.trim_end().strip_suffix(')')?.rsplit_once("(#")?.1
    };

    digits.parse().ok()
}

fn switch(branch: &Branch, branches: &[Branch]) -> Job {
    job(
        "switching",
        "switched",
        switch_args(branch, branches),
        false,
    )
}

fn switch_args(branch: &Branch, branches: &[Branch]) -> Vec<String> {
    let mut args = vec!["switch".to_owned(), "--quiet".to_owned()];
    let remote = branch
        .refname
        .strip_prefix("refs/remotes/")
        .and_then(|rest| rest.split_once('/'));

    match remote {
        None => args.push(branch.name.clone()),
        Some((_, local)) => {
            let refname = format!("refs/heads/{local}");

            if branches.iter().any(|other| other.refname == refname) {
                args.push(local.to_owned());
            } else {
                args.push("--track".to_owned());
                args.push(branch.name.clone());
            }
        }
    }

    args
}

fn fetch_all() -> Job {
    live_job(
        "fetching",
        "fetched",
        &["fetch", "--all", "--prune", "--progress"],
    )
}

fn live_job(doing: &'static str, done: &'static str, args: &[&str]) -> Job {
    let args = args.iter().map(|&arg| arg.to_owned()).collect();

    job(doing, done, args, true)
}

fn pull() -> Job {
    live_job("pulling", "pulled", &["pull", "--progress"])
}

fn push() -> Job {
    live_job("pushing", "pushed", &["push", "--progress"])
}

fn shell(line: &str) -> io::Result<process::ExitStatus> {
    let start = START.get().filter(|dir| dir.is_dir());

    git::shell(start.map_or(root(), PathBuf::as_path), line)
}

fn open_url(url: &str) -> io::Result<()> {
    assert!(url.starts_with("https://") || url.starts_with("http://"));

    let mut cmd = opener();

    cmd.arg(url);

    start(cmd)
}

fn start(mut cmd: process::Command) -> io::Result<()> {
    let mut child = cmd
        .stdin(process::Stdio::null())
        .stdout(process::Stdio::null())
        .stderr(process::Stdio::null())
        .spawn()?;
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || sender.send(child.wait()));

    let Ok(ended) = receiver.recv_timeout(OPENER_WAIT_MAX) else {
        return Ok(());
    };

    let status = ended?;

    if status.success() || cfg!(windows) {
        return Ok(());
    }

    let program = cmd.get_program().to_string_lossy();

    Err(io::Error::other(format!("{program} failed, {status}")))
}

#[cfg(target_os = "macos")]
fn opener() -> process::Command {
    process::Command::new("open")
}

#[cfg(target_os = "windows")]
fn opener() -> process::Command {
    let mut cmd = process::Command::new("rundll32");

    cmd.arg("url.dll,FileProtocolHandler");

    cmd
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn opener() -> process::Command {
    process::Command::new("xdg-open")
}

fn edit(path: &str, line: Option<u32>) -> io::Result<process::ExitStatus> {
    editor::edit(Path::new(path), line).map(|()| process::ExitStatus::default())
}

fn load_commands() -> io::Result<Vec<String>> {
    let Some(path) = commands_path() else {
        return Ok(Vec::new());
    };

    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };

    Ok(text
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn commands_path() -> Option<PathBuf> {
    Some(state_dir()?.join("history"))
}

fn state_dir() -> Option<PathBuf> {
    let dir = |name: &str| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
    };
    let state = dir("XDG_STATE_HOME")
        .or_else(|| dir("HOME").map(|home| home.join(".local/state")))
        .or_else(|| dir("LOCALAPPDATA"))?;

    Some(state.join("rxb"))
}

fn save_command(line: &str) -> io::Result<Vec<String>> {
    let mut list = load_commands()?;

    remember(&mut list, line);

    let Some(path) = commands_path() else {
        return Ok(list);
    };

    replace_file(&path, &(list.join("\n") + "\n"))?;

    Ok(list)
}

fn replace_file(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    let temp = path.with_extension("tmp");

    fs::write(&temp, text)?;
    fs::rename(&temp, path)
}

fn remember(list: &mut Vec<String>, line: &str) {
    list.retain(|kept| kept != line);
    list.push(line.to_owned());

    let extra = list.len().saturating_sub(COMMANDS_MAX);

    list.drain(..extra);
    assert!(list.len() <= COMMANDS_MAX);
}

fn is_merging() -> bool {
    git::is_merging(root())
}

fn head_branch() -> Option<String> {
    git::head_branch(root())
        .ok()
        .filter(|name| !name.is_empty())
}

fn ahead_behind() -> Option<(u32, u32)> {
    let out = git::ahead_behind(root()).ok()?;
    let (behind, ahead) = out.split_once('\t')?;

    Some((ahead.parse().ok()?, behind.parse().ok()?))
}

fn take_side(paths: &[&str], ours: bool) -> io::Result<()> {
    let root = root();

    git::checkout_side(root, paths, ours)?;
    git::stage(root, paths).map(drop)
}

fn has_markers(text: &str) -> bool {
    text.lines()
        .any(|line| line.starts_with("<<<<<<<") || line.starts_with(">>>>>>>"))
}

fn stage(paths: &[&str]) -> io::Result<()> {
    for part in paths.chunks(PATHS_PER_CALL) {
        git::stage(root(), part)?;
    }

    Ok(())
}

fn unstage(paths: &[&str]) -> io::Result<()> {
    let has_commits = git::has_commits(root())?;

    for part in paths.chunks(PATHS_PER_CALL) {
        if has_commits {
            git::unstage(root(), part)?;
        } else {
            git::uncache(root(), part)?;
        }
    }

    Ok(())
}

fn apply_cached(patch: &str, reverse: bool) -> io::Result<()> {
    if patch.contains(char::REPLACEMENT_CHARACTER) {
        return Err(io::Error::other(
            "these lines are not UTF-8; stage the whole file instead",
        ));
    }

    git::apply_cached(root(), patch, reverse)
}

fn partial_patch(
    path: &str,
    lines: &[Line],
    file: Range<usize>,
    picked: &[usize],
    reverse: bool,
) -> Option<String> {
    let heads: Vec<usize> = file
        .clone()
        .filter(|&i| matches!(lines[i], Line::Hunk(_)))
        .collect();
    let is_picked_change =
        |i: usize| picked.contains(&i) && matches!(lines[i], Line::Add { .. } | Line::Del { .. });

    let a = names::quoted(&format!("a/{path}"));
    let b = names::quoted(&format!("b/{path}"));

    let mut out = format!("diff --git {a} {b}\n--- {a}\n+++ {b}\n");
    let mut delta: i64 = 0;
    let mut kept_any = false;

    for (k, &head) in heads.iter().enumerate() {
        let end = heads.get(k + 1).copied().unwrap_or(file.end);
        let body = head + 1..end;

        if !body.clone().any(is_picked_change) {
            continue;
        }

        let Line::Hunk(text) = &lines[head] else {
            unreachable!("heads hold hunk lines");
        };
        let (old, new) = hunk_start(text)?;
        let (hunk, old_count, new_count) = hunk_body(lines, body, picked, reverse);
        let (old, new) = if reverse {
            (i64::from(new) - delta, i64::from(new))
        } else {
            (i64::from(old), i64::from(old) + delta)
        };

        out.push_str(&format!(
            "@@ -{old},{old_count} +{new},{new_count} @@\n{hunk}"
        ));
        delta += i64::from(new_count) - i64::from(old_count);
        kept_any = true;
    }

    kept_any.then_some(out)
}

fn hunk_body(
    lines: &[Line],
    body: Range<usize>,
    picked: &[usize],
    reverse: bool,
) -> (String, u32, u32) {
    let mut hunk = String::new();
    let (mut old_count, mut new_count) = (0u32, 0u32);
    let mut kept = false;

    for i in body {
        let is_picked = picked.contains(&i);
        let (mark, text) = match &lines[i] {
            Line::Same { line, .. } => (Some(' '), line),
            Line::Add { line, .. } if is_picked => (Some('+'), line),
            Line::Del { line, .. } if is_picked => (Some('-'), line),
            Line::Add { line, .. } => (reverse.then_some(' '), line),
            Line::Del { line, .. } => ((!reverse).then_some(' '), line),
            Line::Note(note) => {
                if kept {
                    hunk.push_str(note);
                    hunk.push('\n');
                }

                continue;
            }
            Line::File(..) | Line::Rename(_) | Line::Hunk(_) | Line::Binary(_) => continue,
        };

        kept = mark.is_some();

        let Some(mark) = mark else {
            continue;
        };

        match mark {
            '+' => new_count += 1,
            '-' => old_count += 1,
            _ => {
                old_count += 1;
                new_count += 1;
            }
        }

        hunk.push(mark);
        hunk.push_str(text);
        hunk.push('\n');
    }

    (hunk, old_count, new_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_knows_how_it_changed() {
        let patch = "diff --git a/a b/a\nindex 1..2 100644\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n\
            diff --git a/b b/b\ndeleted file mode 100644\nindex 1..0\n--- a/b\n+++ /dev/null\n\
            @@ -1 +0,0 @@\n-new file mode 1\n\
            diff --git a/n b/n\nnew file mode 100644\nindex 0..1\n\
            diff --git a/r b/r2\nsimilarity index 100%\nrename from r\nrename to r2\n\
            diff --git a/x b/x\nold mode 100644\nnew mode 100755\n";
        let changes: Vec<(String, Change)> = parse(patch)
            .iter()
            .filter_map(|line| match line {
                Line::File(path, change) => Some((path.to_string(), *change)),
                _ => None,
            })
            .collect();
        let wanted = [
            ("a", Change::Modified),
            ("b", Change::Deleted),
            ("n", Change::Added),
            ("r2", Change::Renamed),
            ("x", Change::Modified),
        ];

        assert_eq!(
            changes,
            wanted.map(|(path, change)| (path.to_owned(), change))
        );
    }

    #[test]
    fn a_pull_request_opens_by_number_or_link() {
        let target = |number, repo: Option<&str>| {
            Ok(PrTarget {
                number,
                repo: repo.map(str::to_owned),
            })
        };

        assert_eq!("12".parse(), target(12, None));

        let linked = target(12, Some("github.com/o/r.js"));

        for link in [
            "https://github.com/o/r.js/pull/12",
            "http://github.com/o/r.js/pull/12/",
            "https://github.com/o/r.js/pull/12/files?w=1#diff-a/b",
            "https://github.com/o/r.js/pull/12#discussion_r5",
        ] {
            assert_eq!(link.parse(), linked, "{link}");
        }

        for text in [
            "",
            "-1",
            "x",
            "o/r/pull/12",
            "https://github.com/o/r",
            "https://github.com/o/r/pull/",
            "https://github.com/o/r/pull/x",
            "https://github.com/o/r/issues/12",
            "https://github.com//r/pull/12",
            "https://me@github.com/o/r/pull/12",
        ] {
            assert!(text.parse::<PrTarget>().is_err(), "{text}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_only_opened_when_the_opener_works() {
        let sh = |line: &str| {
            let mut cmd = process::Command::new("sh");

            cmd.args(["-c", line]);

            start(cmd)
        };

        assert!(sh("exit 0").is_ok());
        assert!(sh("sleep 2; exit 3").is_ok());
        assert_eq!(
            sh("exit 3").unwrap_err().to_string(),
            "sh failed, exit status: 3"
        );
        assert!(start(process::Command::new("rxb-no-such-opener")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_changed_file_that_is_no_file_is_reported() {
        assert!(read_error("/dev/null").is_some());
        assert!(read_error("/").is_none());
        assert!(read_error("/rxb-no-such-file").is_none());
    }

    #[test]
    fn a_link_takes_no_second_repository() {
        let number: PrTarget = "12".parse().unwrap();
        let link: PrTarget = "https://github.com/o/r/pull/12".parse().unwrap();
        let other = || Some("a/b".to_owned());

        assert_eq!(number.with_repo(other()).unwrap().repo, other());
        assert_eq!(link.clone().with_repo(None).unwrap(), link);
        assert!(link.with_repo(other()).is_err());
    }

    #[test]
    fn remote_branch_switches_to_existing_local_or_tracks() {
        let all = parse_branches(
            "*\0refs/heads/main\n \0refs/heads/feat\n \
             \0refs/remotes/origin/feat\n \0refs/remotes/origin/new",
        );

        assert_eq!(switch_args(&all[0], &all), ["switch", "--quiet", "main"]);
        assert_eq!(switch_args(&all[2], &all), ["switch", "--quiet", "feat"]);
        assert_eq!(
            switch_args(&all[3], &all),
            ["switch", "--quiet", "--track", "origin/new"]
        );
    }

    #[test]
    fn branches_skip_remote_head_and_mark_current() {
        let out = "*\0refs/heads/main\n \0refs/heads/feat/x\n\
                   \x20\0refs/remotes/origin/HEAD\n \0refs/remotes/origin/main";
        let branches = parse_branches(out);
        let names: Vec<&str> = branches.iter().map(|b| b.name.as_str()).collect();

        assert_eq!(names, ["main", "feat/x", "origin/main"]);
        assert!(branches[0].is_head);
        assert!(!branches[2].is_head);
        assert_eq!(branches[2].refname, "refs/remotes/origin/main");
    }

    fn sample() -> Vec<Line> {
        let t = |s: &str| -> Arc<str> { s.into() };

        vec![
            Line::File(t("f"), Change::Modified),
            Line::Hunk(t("@@ -1,3 +1,3 @@")),
            Line::Same {
                old: 1,
                new: 1,
                line: t("a"),
            },
            Line::Del {
                old: 2,
                line: t("b"),
            },
            Line::Add {
                new: 2,
                line: t("B"),
            },
            Line::Same {
                old: 3,
                new: 3,
                line: t("c"),
            },
            Line::Hunk(t("@@ -10,2 +10,3 @@")),
            Line::Same {
                old: 10,
                new: 10,
                line: t("x"),
            },
            Line::Add {
                new: 11,
                line: t("y"),
            },
            Line::Same {
                old: 11,
                new: 12,
                line: t("z"),
            },
        ]
    }

    #[test]
    fn partial_patch_keeps_only_picked_changes() {
        let lines = sample();
        let head = "diff --git a/f b/f\n--- a/f\n+++ b/f\n";
        let patch = |picked: &[usize], reverse| partial_patch("f", &lines, 0..10, picked, reverse);

        assert_eq!(
            patch(&[4], false).unwrap(),
            format!("{head}@@ -1,3 +1,4 @@\n a\n b\n+B\n c\n")
        );
        assert_eq!(
            patch(&[3, 8], false).unwrap(),
            format!("{head}@@ -1,3 +1,2 @@\n a\n-b\n c\n@@ -10,2 +9,3 @@\n x\n+y\n z\n")
        );
        assert_eq!(
            patch(&[4], true).unwrap(),
            format!("{head}@@ -1,2 +1,3 @@\n a\n+B\n c\n")
        );
        assert_eq!(patch(&[2], false), None);
    }

    #[test]
    fn partial_patch_keeps_no_newline_notes_after_kept_lines() {
        let t = |s: &str| -> Arc<str> { s.into() };
        let note = "\\ No newline at end of file";
        let lines = vec![
            Line::File(t("f"), Change::Modified),
            Line::Hunk(t("@@ -1 +1 @@")),
            Line::Del {
                old: 1,
                line: t("a"),
            },
            Line::Note(t(note)),
            Line::Add {
                new: 1,
                line: t("b"),
            },
            Line::Note(t(note)),
        ];

        assert_eq!(
            partial_patch("f", &lines, 0..6, &[2, 4], false).unwrap(),
            format!(
                "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,1 +1,1 @@\n-a\n{note}\n+b\n{note}\n"
            )
        );
    }

    #[test]
    fn remote_without_local_branches_is_missing() {
        let branches = parse_branches(" \0refs/heads/main\n \0refs/remotes/origin/main");

        assert_eq!(missing_remotes("origin\nupstream", &branches), ["upstream"]);
        assert!(missing_remotes("", &branches).is_empty());
    }

    #[test]
    fn pr_number_reads_squash_and_merge_subjects() {
        assert_eq!(pr_number("rxb: fix tabs (#12)"), Some(12));
        assert_eq!(pr_number("Merge pull request #7 from x/y"), Some(7));
        assert_eq!(pr_number("fix #12 crash"), None);
        assert_eq!(pr_number("note (#abc)"), None);
    }

    #[test]
    fn repo_names_are_owner_repo_with_an_optional_host() {
        for good in ["shvdx/rxb", "github.com/shvdx/rxb", "a-b/c_d.e"] {
            assert!(is_repo_name(good), "{good}");
        }

        for bad in ["rxb", "a/b/c/d", "/rxb", "shvdx/", "sh vdx/rxb", "a/$(x)"] {
            assert!(!is_repo_name(bad), "{bad}");
        }
    }

    #[test]
    fn remember_moves_repeats_to_the_end_and_caps() {
        let mut list: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();

        remember(&mut list, "a");
        assert_eq!(list, ["b", "c", "a"]);

        let mut long: Vec<String> = (0..COMMANDS_MAX).map(|k| k.to_string()).collect();

        remember(&mut long, "new");
        assert_eq!(long.len(), COMMANDS_MAX);
        assert_eq!(long[0], "1");
        assert_eq!(long[COMMANDS_MAX - 1], "new");
    }

    #[test]
    fn a_conflict_that_is_not_utf8_keeps_its_markers() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("l.txt");
        let name = path.to_str().expect("utf-8 path");

        fs::write(&path, b"<<<<<<< a\ncaf\xe9\n=======\nt\n>>>>>>> b\n").expect("write");

        assert!(has_markers(&conflict_text(name).expect("read")));

        fs::remove_file(&path).expect("remove");

        assert_eq!(conflict_text(name).expect("gone"), "");
        assert_eq!(
            conflict_text(dir.path().to_str().expect("dir")).expect("dir"),
            ""
        );
    }

    #[test]
    fn a_partial_patch_that_is_not_utf8_is_refused() {
        let patch = String::from_utf8_lossy(b"+caf\xe9\n").into_owned();
        let refused = apply_cached(&patch, false).unwrap_err().to_string();

        assert_eq!(
            refused,
            "these lines are not UTF-8; stage the whole file instead"
        );
    }

    #[test]
    fn markers_need_the_angle_lines() {
        assert!(has_markers("a\n<<<<<<< HEAD\nb"));
        assert!(has_markers(">>>>>>> feat"));
        assert!(!has_markers("Title\n=======\ntext"));
    }

    #[test]
    fn conflict_lines_split_ours_and_theirs() {
        let text = "a\nb\n<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n\
                    >>>>>>> feat\nc\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> feat\nd";
        let lines = conflict_lines("f.txt", text);
        let kinds: Vec<String> = lines
            .iter()
            .map(|l| match l {
                Line::File(p, _) => format!("F {p}"),
                Line::Rename(p) => format!("R {p}"),
                Line::Hunk(h) => format!("H {h}"),
                Line::Same { old, line, .. } => format!("= {old} {line}"),
                Line::Del { old, line } => format!("- {old} {line}"),
                Line::Add { new, line } => format!("+ {new} {line}"),
                Line::Binary(b) => format!("B {}", b.label()),
                Line::Note(n) => format!("N {n}"),
            })
            .collect();

        assert_eq!(
            kinds,
            [
                "F f.txt",
                "H @@ <<<<<<< HEAD ⇄ >>>>>>> feat @@",
                "= 1 a",
                "= 2 b",
                "- 4 ours",
                "+ 8 theirs",
                "= 10 c",
                "H @@ <<<<<<< HEAD ⇄ >>>>>>> feat @@",
                "- 12 x",
                "+ 14 y",
                "= 16 d",
            ]
        );
        assert!(matches!(conflict_lines("bin", "")[1], Line::Note(_)));
    }

    #[test]
    fn combined_diff_does_not_leak_into_the_previous_file() {
        let patch = "diff --git a/a.txt b/a.txt\n@@ -1 +1 @@\n-x\n+y\n\
                     diff --cc f.txt\n@@@ -1,1 -1,1 +1,5 @@@\n++<<<<<<< HEAD\n";
        let lines = parse(patch);

        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn files_without_lines_say_what_changed() {
        let ids = "1234567..89abcde 100644";
        let patch = format!(
            "diff --git a/a.png b/a.png\nindex {ids}\nBinary files a/a.png and b/a.png differ\n\
             diff --git a/new b/new\nnew file mode 100644\nindex 0000000..e69de29\n\
             diff --git a/run b/run\nold mode 100644\nnew mode 100755\n\
             diff --git a/x b/x\nold mode 100644\nnew mode 100755\nindex 1234567..89abcde\n\
             --- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n\
             diff --git a/last b/last\nold mode 100755\nnew mode 100644\n"
        );
        let lines = parse(&patch);

        let shown: Vec<String> = lines
            .iter()
            .filter_map(|line| match line {
                Line::File(path, _) => Some(path.to_string()),
                Line::Binary(binary) => Some(binary.label()),
                Line::Note(note) => Some(note.to_string()),
                _ => None,
            })
            .collect();

        assert_eq!(
            shown,
            [
                "a.png",
                "binary file changed",
                "new",
                "new empty file",
                "run",
                "file mode 100644 → 100755",
                "x",
                "last",
                "file mode 100755 → 100644",
            ]
        );
    }

    #[test]
    fn rename_keeps_the_path_it_came_from() {
        let patch = "diff --git a/x/old.rs b/y/new.rs\nsimilarity index 100%\n\
                     rename from x/old.rs\nrename to y/new.rs\n";
        let lines = parse(patch);

        assert_eq!(lines.len(), 2);
        assert!(matches!(&lines[0], Line::File(p, _) if p.as_ref() == "y/new.rs"));
        assert!(matches!(&lines[1], Line::Rename(p) if p.as_ref() == "x/old.rs"));
    }

    #[test]
    fn a_line_patch_keeps_carriage_returns_and_quotes_the_name() {
        let patch = "diff --git \"a/t\\tab\" \"b/t\\tab\"\n@@ -1 +1,2 @@\n one\r\n+two\r\n";
        let lines = parse(patch);

        assert!(matches!(&lines[0], Line::File(p, _) if p.as_ref() == "t\tab"));
        assert_eq!(
            partial_patch("t\tab", &lines, 0..4, &[3], false).unwrap(),
            "diff --git \"a/t\\011ab\" \"b/t\\011ab\"\n--- \"a/t\\011ab\"\n+++ \"b/t\\011ab\"\n\
             @@ -1,1 +1,2 @@\n one\r\n+two\r\n"
        );
    }

    #[test]
    fn a_quoted_rename_shows_both_real_names() {
        let patch = "diff --git \"a/\\303\\251 b/x\" b/y b/z\nsimilarity index 100%\n\
                     rename from \"\\303\\251 b/x\"\nrename to y b/z\n";
        let lines = parse(patch);

        assert!(matches!(&lines[0], Line::File(p, _) if p.as_ref() == "y b/z"));
        assert!(matches!(&lines[1], Line::Rename(p) if p.as_ref() == "é b/x"));
    }

    #[test]
    fn log_keeps_every_parent_and_whole_subject() {
        let log = "a1\0p1 p2\0Ann\x002 days ago\0HEAD -> main\0merge: x \0 y\n\
                   b2\0\0Bo\x001 year ago\0\0init\nbroken";
        let commits = parse_log(log);

        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].parents, ["p1", "p2"]);
        assert_eq!(commits[0].subject, "merge: x \0 y");
        assert!(commits[1].parents.is_empty());
        assert_eq!(commits[1].author, "Bo");
        assert_eq!(commits[0].refs, "HEAD -> main");
        assert_eq!(commits[1].refs, "");
    }
}
