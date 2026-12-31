use std::{
    env,
    io::{self, ErrorKind, Write},
    ops::Range,
    path::Path,
    process::{Command, Output, Stdio},
    sync::{
        Mutex, OnceLock, PoisonError,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

use crate::{
    git,
    review::{self, Side},
};

static REPO: OnceLock<String> = OnceLock::new();
static HOST: Mutex<Option<String>> = Mutex::new(None);

const DOTCOM: &str = "github.com";
const UNSENT: &str = "not sent yet";
const NO_NODE: &str = "Could not resolve to a node";
const NO_LOGIN: &str = "Authenticated requests get a higher rate limit";

const STAMP_LEN: usize = "2026-01-01T00:00:00Z".len();
const SHA_COLS: usize = 7;
const API_ERRORS_MAX: usize = 8;

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub const LIST_PAGE: u32 = 200;
pub const LIST_MAX: u32 = 1000;
const LIST_REQUEST: u32 = 100;
const _: () = assert!(LIST_PAGE.is_multiple_of(LIST_REQUEST));
const _: () = assert!(LIST_MAX.is_multiple_of(LIST_PAGE));

const PRS_QUERY: &str = "query($owner: String!, $repo: String!, $states: [PullRequestState!],
    $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequests(states: $states, first: 100, after: $after,
        orderBy: {field: CREATED_AT, direction: DESC}) {
      totalCount
      pageInfo { hasNextPage endCursor }
      nodes {
        number title isDraft headRefName createdAt state author { login }
        commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
      }
    }
  }
}";

const ISSUES_QUERY: &str = "query($owner: String!, $repo: String!, $states: [IssueState!],
    $after: String) {
  repository(owner: $owner, name: $repo) {
    issues(states: $states, first: 100, after: $after,
        orderBy: {field: CREATED_AT, direction: DESC}) {
      totalCount
      pageInfo { hasNextPage endCursor }
      nodes {
        number title createdAt state author { login }
        labels(first: 20) { nodes { name } }
      }
    }
  }
}";

const ISSUE_DETAIL_FIELDS: &str =
    "number,title,author,state,createdAt,labels,body,url,assignees,comments";

const PR_DETAIL_FIELDS: &str = "number,title,author,state,isDraft,headRefName,updatedAt,\
    statusCheckRollup,body,baseRefName,headRefOid,url,additions,deletions,reviewDecision,labels,\
    commits,reviews,comments,changedFiles,mergeable";

const PR_PAGE: usize = 100;
const PR_PAGES_MAX: usize = 10;

const COMMITS_QUERY: &str = "query($owner: String!, $repo: String!, $number: Int!,
    $after: String) {
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      commits(first: 100, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        nodes {
          commit {
            oid messageHeadline messageBody committedDate
            authors(first: 1) { nodes { name user { login } } }
          }
        }
      }
    }
  }
}";

const THREADS_QUERY: &str = "query($owner: String!, $repo: String!, $number: Int!,
    $after: String) {
  viewer { login }
  repository(owner: $owner, name: $repo) {
    pullRequest(number: $number) {
      reviewThreads(first: 100, after: $after) {
        totalCount
        pageInfo { hasNextPage endCursor }
        nodes {
          path line startLine originalLine originalStartLine diffSide startDiffSide isOutdated
          id isResolved viewerCanReply viewerCanResolve viewerCanUnresolve
          comments(first: 100) {
            totalCount
            nodes {
              id author { login } body state createdAt diffHunk pullRequestReview { id }
              viewerDidAuthor includesCreatedEdit
            }
          }
        }
      }
    }
  }
}";

const REPLY_MUTATION: &str = "mutation($thread: ID!, $body: String!) {
  addPullRequestReviewThreadReply(input: {pullRequestReviewThreadId: $thread, body: $body}) {
    comment { id }
  }
}";
const RESOLVE_MUTATION: &str = "mutation($thread: ID!) {
  resolveReviewThread(input: {threadId: $thread}) { thread { id } }
}";
const UNRESOLVE_MUTATION: &str = "mutation($thread: ID!) {
  unresolveReviewThread(input: {threadId: $thread}) { thread { id } }
}";

const BODY_QUERY: &str = "query($id: ID!) {
  node(id: $id) {
    ... on IssueComment { body }
    ... on PullRequestReview { body }
    ... on PullRequestReviewComment { body }
  }
}";
const EDIT_COMMENT_MUTATION: &str = "mutation($id: ID!, $body: String!) {
  updateIssueComment(input: {id: $id, body: $body}) { issueComment { id } }
}";
const EDIT_REVIEW_MUTATION: &str = "mutation($id: ID!, $body: String!) {
  updatePullRequestReview(input: {pullRequestReviewId: $id, body: $body}) {
    pullRequestReview { id }
  }
}";
const EDIT_REPLY_MUTATION: &str = "mutation($id: ID!, $body: String!) {
  updatePullRequestReviewComment(input: {pullRequestReviewCommentId: $id, body: $body}) {
    pullRequestReviewComment { id }
  }
}";

#[derive(Debug)]
pub struct Pr {
    pub number: u32,
    pub title: String,
    pub author: String,
    pub branch: String,

    pub state: PrState,
    pub is_draft: bool,
    pub checks: Checks,
    pub age: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Checks {
    None,
    Passed,
    Pending,
    Failed,
}

#[derive(Debug)]
pub struct PrPage {
    pub state: PrState,
    pub prs: Vec<Pr>,
    pub total: u32,
    pub next: Option<String>,
    pub is_first: bool,
}

#[derive(Debug)]
pub struct Issue {
    pub number: u32,
    pub title: String,
    pub author: String,

    pub state: IssueState,
    pub labels: Vec<String>,
    pub age: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
}

#[derive(Debug)]
pub struct IssuePage {
    pub state: IssueState,
    pub issues: Vec<Issue>,
    pub total: u32,
    pub next: Option<String>,
    pub is_first: bool,
}

#[derive(Debug)]
pub struct IssueDetail {
    pub issue: Issue,
    pub body: String,
    pub url: String,

    pub assignees: Vec<String>,
    pub notes: Vec<Note>,
}

type Batch<T> = (Vec<T>, u32, Option<String>);

pub struct Loaded {
    pub detail: PrDetail,
    pub diff: io::Result<String>,
    pub commits_error: Option<io::Error>,
    pub threads_error: Option<io::Error>,
    pub asked_error: Option<io::Error>,
}

#[derive(Debug, Default)]
pub struct Threads {
    pub list: Vec<Thread>,
    pub hidden: usize,
    pub viewer: String,
}

struct Paged {
    nodes: Vec<Value>,
    hidden: usize,
    viewer: String,
}

struct NodePage {
    nodes: Vec<Value>,
    total: usize,
    next: Option<String>,
    viewer: String,
}

#[derive(Debug)]
pub struct PrDetail {
    pub pr: Pr,
    pub body: String,

    pub base: String,
    pub head: String,
    pub url: String,

    pub files: Option<u32>,
    pub additions: u32,
    pub deletions: u32,

    pub review: Option<Verdict>,
    pub asked: Vec<String>,
    pub has_conflicts: bool,
    pub labels: Vec<String>,

    pub commits: Vec<PrCommit>,
    pub hidden_commits: usize,

    pub notes: Vec<Note>,
    pub threads: Threads,
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
    Pending,
    Required,
    Waiting,
}

#[derive(Debug)]
pub struct PrCommit {
    pub oid: String,
    pub sha: String,
    pub headline: String,
    pub body: String,

    pub author: String,
    pub date: String,
    pub age: String,
}

#[derive(Debug)]
pub struct Note {
    pub id: String,
    pub author: String,
    pub age: String,
    pub at: u64,

    pub verdict: Option<Verdict>,
    pub body: String,
    pub is_own: bool,
}

#[derive(Debug)]
pub struct Run {
    pub workflow: String,
    pub name: String,
    pub url: String,
    pub job: Option<u64>,

    pub checks: Checks,
    pub seconds: Option<u64>,
}

#[derive(Debug)]
pub struct RunSteps {
    pub url: String,
    pub steps: Vec<Step>,
}

#[derive(Debug)]
pub struct Step {
    pub number: u32,
    pub name: String,
    pub checks: Checks,
    pub seconds: Option<u64>,
}

#[derive(Debug)]
pub struct Thread {
    pub id: String,
    pub path: String,
    pub start: (Side, u32),
    pub end: (Side, u32),

    pub is_outdated: bool,
    pub is_resolved: bool,
    pub can_reply: bool,
    pub can_resolve: bool,
    pub can_unresolve: bool,

    pub hunk: String,
    pub comments: Vec<ThreadComment>,
    pub hidden_comments: usize,
}

#[derive(Debug)]
pub struct ThreadComment {
    pub id: String,
    pub author: String,
    pub age: String,

    pub body: String,
    pub review: String,
    pub is_own: bool,
}

#[cfg(test)]
impl Thread {
    pub fn sample(path: &str, end: (Side, u32), body: &str) -> Thread {
        Thread {
            id: format!("PRRT_{path}_{}", end.1),
            path: path.to_owned(),
            start: end,
            end,

            is_outdated: false,
            is_resolved: false,
            can_reply: true,
            can_resolve: true,
            can_unresolve: true,

            hunk: String::new(),
            comments: vec![ThreadComment {
                id: format!("PRRC_{path}_{}", end.1),
                author: "al".to_owned(),
                age: "1 hour ago".to_owned(),

                body: body.to_owned(),
                review: "PRR_1".to_owned(),
                is_own: true,
            }],
            hidden_comments: 0,
        }
    }
}

pub type Posted<T> = io::Result<io::Result<T>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentOn {
    Pr,
    Issue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Comment,
    Review,
    Reply,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub kind: EditKind,
    pub id: String,
    pub old: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ThreadAct {
    Reply(String),
    Resolve,
    Unresolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Merge,
    Squash,
    Rebase,
    Close,
}

pub fn use_repo(repo: String) {
    assert!(!repo.is_empty());

    let set = REPO.set(repo);

    assert!(set.is_ok(), "the repo is set once, at start");
}

fn gh(root: &Path, args: &[&str]) -> io::Result<String> {
    gh_with(root, args, None)
}

fn gh_with(root: &Path, args: &[&str], input: Option<&str>) -> io::Result<String> {
    let host = if args.first() == Some(&"api") {
        api_host(root)?
    } else {
        None
    };

    run(root, args, input, host.as_deref())
}

fn api_host(root: &Path) -> io::Result<Option<String>> {
    if let Some(repo) = REPO.get() {
        return Ok(repo_host(repo).map(str::to_owned));
    }

    let is_chosen = ["GH_HOST", "GH_REPO"]
        .iter()
        .any(|name| env::var_os(name).is_some());

    if is_chosen {
        return Ok(None);
    }

    let mut known = HOST.lock().unwrap_or_else(PoisonError::into_inner);

    if known.is_none() {
        *known = Some(find_host(root)?);
    }

    Ok(known.clone())
}

fn repo_host(repo: &str) -> Option<&str> {
    let (host, rest) = repo.split_once('/')?;

    rest.contains('/').then_some(host)
}

fn find_host(root: &Path) -> io::Result<String> {
    let remotes = git::remote_urls(root)?;
    let is_dotcom = remotes
        .lines()
        .filter_map(|line| url_host(line.split_once('\t')?.1))
        .all(|host| host == DOTCOM);

    if is_dotcom {
        return Ok(DOTCOM.to_owned());
    }

    let args = ["repo", "view", "--json", "url", "--jq", ".url"];
    let url = run(root, &args, None, None)?;

    url_host(&url)
        .map(str::to_owned)
        .ok_or_else(|| missing("url"))
}

fn url_host(url: &str) -> Option<&str> {
    let authority = match url.split_once("://") {
        Some((_, rest)) => rest.split('/').next()?,
        None => url.split_once(':')?.0,
    };
    let host = authority.rsplit('@').next()?.split(':').next()?;

    (!host.is_empty() && !host.contains('/')).then_some(host)
}

fn run(root: &Path, args: &[&str], input: Option<&str>, host: Option<&str>) -> io::Result<String> {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut command = Command::new("gh");

    if let Some(repo) = REPO.get() {
        command.env("GH_REPO", repo);
    }

    if let Some(host) = host {
        command.env("GH_HOST", host);
    }

    let mut child = command
        .args(args)
        .current_dir(root)
        .env("GH_PAGER", "cat")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("GH_FORCE_TTY")
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| match err.kind() {
            ErrorKind::NotFound => io::Error::new(ErrorKind::NotFound, "gh not found"),
            _ => err,
        })?;

    if let Some(input) = input {
        let mut pipe = child.stdin.take().expect("stdin is piped");

        pipe.write_all(input.as_bytes())?;
    }

    let out = child.wait_with_output()?;

    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }

    Err(io::Error::other(failure_text(&out)))
}

fn failure_text(out: &Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();

    if stderr.contains(NO_LOGIN) {
        return "gh is not logged in, run: gh auth login".to_owned();
    }

    let mut message = if stderr.is_empty() {
        format!("gh: {}", out.status)
    } else {
        stderr
    };

    for reason in api_errors(&out.stdout) {
        message.push('\n');
        message.push_str(&reason);
    }

    message
}

fn api_errors(stdout: &[u8]) -> Vec<String> {
    let Ok(json) = serde_json::from_slice::<Value>(stdout) else {
        return Vec::new();
    };

    let Some(errors) = json["errors"].as_array() else {
        return Vec::new();
    };

    errors
        .iter()
        .filter_map(|error| error.as_str().or_else(|| error["message"].as_str()))
        .filter(|reason| !reason.is_empty())
        .take(API_ERRORS_MAX)
        .map(str::to_owned)
        .collect()
}

pub fn load(
    root: &'static Path,
    wanted: Vec<(PrState, Option<String>)>,
) -> Receiver<io::Result<Vec<PrPage>>> {
    load_pages(root, wanted, pr_page)
}

pub fn load_issues(
    root: &'static Path,
    wanted: Vec<(IssueState, Option<String>)>,
) -> Receiver<io::Result<Vec<IssuePage>>> {
    load_pages(root, wanted, issue_page)
}

fn load_pages<S: Send + 'static, P: Send + 'static>(
    root: &'static Path,
    wanted: Vec<(S, Option<String>)>,
    page_of: fn(&Path, S, Option<String>) -> io::Result<P>,
) -> Receiver<io::Result<Vec<P>>> {
    assert!(!wanted.is_empty());

    background(move || {
        thread::scope(|scope| {
            let handles: Vec<_> = wanted
                .into_iter()
                .map(|(state, after)| scope.spawn(move || page_of(root, state, after)))
                .collect();

            handles.into_iter().map(joined).collect()
        })
    })
}

fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || _ = sender.send(work()));

    receiver
}

pub fn answer<T>(receiver: &Receiver<io::Result<T>>) -> Option<io::Result<T>> {
    match receiver.try_recv() {
        Ok(answer) => Some(answer),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err(io::Error::other("gh stopped"))),
    }
}

fn pr_page(root: &Path, state: PrState, after: Option<String>) -> io::Result<PrPage> {
    let is_first = after.is_none();
    let state_arg = format!("states[]={}", state_name(state));
    let (mut prs, total, next) = read_pages(root, PRS_QUERY, &state_arg, after, parse_pr_page)?;

    prs.retain(|pr| pr.state == state);

    Ok(PrPage {
        state,
        prs,
        total,
        next,
        is_first,
    })
}

fn issue_page(root: &Path, state: IssueState, after: Option<String>) -> io::Result<IssuePage> {
    let is_first = after.is_none();
    let state_arg = match state {
        IssueState::Open => "states[]=OPEN",
        IssueState::Closed => "states[]=CLOSED",
    };
    let (mut issues, total, next) =
        read_pages(root, ISSUES_QUERY, state_arg, after, parse_issue_page)?;

    issues.retain(|issue| issue.state == state);

    Ok(IssuePage {
        state,
        issues,
        total,
        next,
        is_first,
    })
}

fn read_pages<T>(
    root: &Path,
    query: &str,
    arg: &str,
    after: Option<String>,
    parse: fn(&str, u64) -> io::Result<Batch<T>>,
) -> io::Result<Batch<T>> {
    let mut items = Vec::new();
    let mut total = 0;
    let mut next = after;

    for _ in 0..LIST_PAGE / LIST_REQUEST {
        let json = graphql(root, query, arg, next.as_deref())?;
        let (batch, count, cursor) = parse(&json, now_seconds())?;

        items.extend(batch);
        total = count;
        next = cursor;

        if next.is_none() {
            break;
        }
    }

    Ok((items, total, next))
}

fn graphql(root: &Path, query: &str, arg: &str, after: Option<&str>) -> io::Result<String> {
    let query = format!("query={query}");
    let after = after.map(|cursor| format!("after={cursor}"));

    let mut args = vec![
        "api",
        "graphql",
        "-F",
        "owner={owner}",
        "-F",
        "repo={repo}",
        "-F",
        arg,
        "-f",
        &query,
    ];

    if let Some(after) = &after {
        args.extend(["-f", after]);
    }

    gh(root, &args)
}

fn state_name(state: PrState) -> &'static str {
    match state {
        PrState::Open => "OPEN",
        PrState::Merged => "MERGED",
        PrState::Closed => "CLOSED",
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn parse_pr_page(json: &str, now: u64) -> io::Result<Batch<Pr>> {
    parse_page(json, "pullRequests", |node| {
        parse_pr(node, now, "createdAt", rollup_checks(node))
    })
}

fn parse_issue_page(json: &str, now: u64) -> io::Result<Batch<Issue>> {
    parse_page(json, "issues", |node| {
        let labels = node.get("labels").unwrap_or(&Value::Null);

        parse_issue(node, now, list(labels, "nodes"))
    })
}

fn parse_page<T>(
    json: &str,
    field: &str,
    parse: impl Fn(&Value) -> io::Result<T>,
) -> io::Result<Batch<T>> {
    let value: Value = serde_json::from_str(json).map_err(io::Error::other)?;
    let page = value
        .pointer(&format!("/data/repository/{field}"))
        .ok_or_else(|| missing(field))?;

    let total = count(page, "totalCount")?;
    let items = list(page, "nodes")
        .iter()
        .map(parse)
        .collect::<io::Result<Vec<T>>>()?;

    Ok((items, total, next_of(page)))
}

fn next_of(page: &Value) -> Option<String> {
    let has_next = page.pointer("/pageInfo/hasNextPage") == Some(&Value::Bool(true));

    page.pointer("/pageInfo/endCursor")
        .and_then(Value::as_str)
        .filter(|_| has_next)
        .map(str::to_owned)
}

fn rollup_checks(node: &Value) -> Checks {
    let state = node
        .pointer("/commits/nodes/0/commit/statusCheckRollup/state")
        .and_then(Value::as_str);

    match state {
        None => Checks::None,
        Some("SUCCESS") => Checks::Passed,
        Some("PENDING" | "EXPECTED") => Checks::Pending,
        Some(_) => Checks::Failed,
    }
}

fn parse_pr(item: &Value, now: u64, stamp_key: &str, checks: Checks) -> io::Result<Pr> {
    let state = match text(item, "state")? {
        "OPEN" => PrState::Open,
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        other => return Err(io::Error::other(format!("gh: unknown state {other}"))),
    };

    Ok(Pr {
        number: number_of(item)?,
        title: text(item, "title")?.to_owned(),
        author: login_of(item),
        branch: text(item, "headRefName")?.to_owned(),

        state,
        is_draft: item
            .get("isDraft")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        checks,
        age: age_text(now.saturating_sub(stamp_of(item, stamp_key)?)),
    })
}

fn parse_issue(item: &Value, now: u64, labels: &[Value]) -> io::Result<Issue> {
    let state = match text(item, "state")? {
        "OPEN" => IssueState::Open,
        "CLOSED" => IssueState::Closed,
        other => return Err(io::Error::other(format!("gh: unknown state {other}"))),
    };

    Ok(Issue {
        number: number_of(item)?,
        title: text(item, "title")?.to_owned(),
        author: login_of(item),

        state,
        labels: label_names(labels)?,
        age: age_text(now.saturating_sub(stamp_of(item, "createdAt")?)),
    })
}

fn number_of(item: &Value) -> io::Result<u32> {
    count(item, "number")
        .ok()
        .filter(|&number| number > 0)
        .ok_or_else(|| missing("number"))
}

fn login_of(item: &Value) -> String {
    let author = item.get("author").unwrap_or(&Value::Null);

    text(author, "login").unwrap_or("ghost").to_owned()
}

fn label_names(labels: &[Value]) -> io::Result<Vec<String>> {
    labels
        .iter()
        .map(|label| text(label, "name").map(str::to_owned))
        .collect()
}

fn text<'a>(item: &'a Value, key: &str) -> io::Result<&'a str> {
    item.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| missing(key))
}

fn id_of<'a>(item: &'a Value, key: &str) -> io::Result<&'a str> {
    match text(item, key)? {
        "" => Err(missing(key)),
        id => Ok(id),
    }
}

fn flag(item: &Value, key: &str) -> bool {
    item.get(key).and_then(Value::as_bool) == Some(true)
}

fn missing(key: &str) -> io::Error {
    io::Error::other(format!("gh: missing {key}"))
}

fn list<'a>(item: &'a Value, key: &str) -> &'a [Value] {
    item.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn epoch_seconds(stamp: &str) -> Option<u64> {
    let bytes = stamp.as_bytes();
    if bytes.len() != STAMP_LEN || bytes[10] != b'T' || bytes[19] != b'Z' {
        return None;
    }

    let number = |range: Range<usize>| stamp.get(range)?.parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);

    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let days = days_since_epoch(year, month, day);

    Some(((days * 24 + hour) * 60 + minute) * 60 + second)
}

fn days_since_epoch(year: u64, month: u64, day: u64) -> u64 {
    assert!(year >= 1970);
    assert!((1..=12).contains(&month));

    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year - era * 400;

    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

fn age_text(seconds: u64) -> String {
    if seconds < 90 {
        return ago(seconds, "second");
    }

    let minutes = (seconds + 30) / 60;
    if minutes < 90 {
        return ago(minutes, "minute");
    }

    let hours = (minutes + 30) / 60;
    if hours < 36 {
        return ago(hours, "hour");
    }

    let days = (hours + 12) / 24;
    if days < 14 {
        return ago(days, "day");
    }

    if days < 70 {
        return ago((days + 3) / 7, "week");
    }

    if days < 365 {
        return ago((days + 15) / 30, "month");
    }

    ago((days + 183) / 365, "year")
}

fn ago(count: u64, unit: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} {unit}{plural} ago")
}

pub fn load_issue(root: &'static Path, number: u32) -> Receiver<io::Result<IssueDetail>> {
    assert!(number > 0);

    background(move || {
        let name = number.to_string();
        let json = gh(
            root,
            &["issue", "view", &name, "--json", ISSUE_DETAIL_FIELDS],
        )?;

        parse_issue_detail(&json, number, now_seconds())
    })
}

fn parse_issue_detail(json: &str, number: u32, now: u64) -> io::Result<IssueDetail> {
    let item: Value = serde_json::from_str(json).map_err(io::Error::other)?;

    check_number(&item, number)?;

    let assignees = list(&item, "assignees")
        .iter()
        .map(|user| text(user, "login").map(str::to_owned))
        .collect::<io::Result<Vec<String>>>()?;

    Ok(IssueDetail {
        issue: parse_issue(&item, now, list(&item, "labels"))?,
        body: text(&item, "body")?.trim().to_owned(),
        url: text(&item, "url")?.to_owned(),

        assignees,
        notes: notes_of(&item, now)?,
    })
}

fn check_number(item: &Value, wanted: u32) -> io::Result<()> {
    let number = number_of(item)?;

    if number == wanted {
        return Ok(());
    }

    let url = text(item, "url").unwrap_or_default();

    Err(io::Error::other(format!(
        "GitHub answered with #{number} instead of #{wanted}, maybe it moved: {url}"
    )))
}

pub fn load_pr(root: &'static Path, number: u32) -> Receiver<io::Result<Loaded>> {
    background(move || pr_with_diff(root, number))
}

fn pr_with_diff(root: &Path, number: u32) -> io::Result<Loaded> {
    let name = number.to_string();
    let (json, diff, threads, asked) = thread::scope(|scope| {
        let diff = scope.spawn(|| gh(root, &["pr", "diff", &name, "--color", "never"]));
        let threads = scope.spawn(|| threads_of(root, &name));
        let asked = scope.spawn(|| gh(root, &["pr", "view", &name, "--json", "reviewRequests"]));
        let json = gh(root, &["pr", "view", &name, "--json", PR_DETAIL_FIELDS]);

        (json, joined(diff), joined(threads), joined(asked))
    });
    let mut detail = parse_pr_detail(&json?, number, now_seconds())?;

    let threads_error = threads.map(|threads| detail.threads = threads).err();
    let asked_error = asked
        .and_then(|json| parse_asked(&json))
        .map(|asked| detail.asked = asked)
        .err();
    let commits_error = add_commits(root, &name, &mut detail).err();

    Ok(Loaded {
        detail,
        diff,
        commits_error,
        threads_error,
        asked_error,
    })
}

fn parse_asked(json: &str) -> io::Result<Vec<String>> {
    let item: Value = serde_json::from_str(json).map_err(io::Error::other)?;

    list(&item, "reviewRequests")
        .iter()
        .map(|asked| {
            ["login", "slug", "name"]
                .iter()
                .filter_map(|key| text(asked, key).ok())
                .find(|name| !name.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| missing("reviewRequests"))
        })
        .collect()
}

fn add_commits(root: &Path, number: &str, detail: &mut PrDetail) -> io::Result<()> {
    if detail.commits.len() < PR_PAGE {
        return Ok(());
    }

    let Paged { nodes, hidden, .. } = pr_nodes(root, number, COMMITS_QUERY, "commits")?;

    detail.commits = paged_commits(&nodes, now_seconds())?;
    detail.hidden_commits = hidden;

    Ok(())
}

fn pr_nodes(root: &Path, number: &str, query: &str, field: &str) -> io::Result<Paged> {
    let number = format!("number={number}");
    let mut nodes = Vec::new();
    let mut total = 0;
    let mut viewer = String::new();
    let mut after: Option<String> = None;

    for _ in 0..PR_PAGES_MAX {
        let json = graphql(root, query, &number, after.as_deref())?;
        let page = parse_nodes(&json, field)?;

        nodes.extend(page.nodes);
        total = page.total;
        viewer = page.viewer;
        after = page.next;

        if after.is_none() {
            break;
        }
    }

    Ok(Paged {
        hidden: total.saturating_sub(nodes.len()),
        nodes,
        viewer,
    })
}

fn parse_nodes(json: &str, field: &str) -> io::Result<NodePage> {
    let value: Value = serde_json::from_str(json).map_err(io::Error::other)?;
    let page = value
        .pointer(&format!("/data/repository/pullRequest/{field}"))
        .ok_or_else(|| missing(field))?;

    let nodes = page
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| missing(field))?;
    let viewer = value.pointer("/data/viewer/login").and_then(Value::as_str);

    Ok(NodePage {
        nodes: nodes.clone(),
        total: total_of(page, nodes.len()),
        next: next_of(page),
        viewer: viewer.unwrap_or_default().to_owned(),
    })
}

fn total_of(page: &Value, count: usize) -> usize {
    page.get("totalCount")
        .and_then(Value::as_u64)
        .and_then(|total| usize::try_from(total).ok())
        .unwrap_or(count)
}

fn joined<T>(handle: thread::ScopedJoinHandle<'_, io::Result<T>>) -> io::Result<T> {
    handle
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("a gh reader panicked")))
}

fn parse_pr_detail(json: &str, number: u32, now: u64) -> io::Result<PrDetail> {
    let item: Value = serde_json::from_str(json).map_err(io::Error::other)?;

    check_number(&item, number)?;

    let review = match text(&item, "reviewDecision").unwrap_or_default() {
        "" => None,
        decision => Some(verdict_of(decision)?),
    };

    Ok(PrDetail {
        pr: parse_pr(
            &item,
            now,
            "updatedAt",
            checks_of(list(&item, "statusCheckRollup")),
        )?,
        body: text(&item, "body")?.trim().to_owned(),

        base: text(&item, "baseRefName")?.to_owned(),
        head: id_of(&item, "headRefOid")?.to_owned(),
        url: text(&item, "url")?.to_owned(),

        files: count(&item, "changedFiles").ok(),
        additions: count(&item, "additions")?,
        deletions: count(&item, "deletions")?,

        review,
        asked: Vec::new(),
        has_conflicts: text(&item, "mergeable").is_ok_and(|answer| answer == "CONFLICTING"),
        labels: label_names(list(&item, "labels"))?,

        commits: commits_of(list(&item, "commits"), now)?,
        hidden_commits: 0,
        notes: notes_of(&item, now)?,
        threads: Threads::default(),
        runs: list(&item, "statusCheckRollup")
            .iter()
            .map(run_of)
            .collect(),
    })
}

fn count(item: &Value, key: &str) -> io::Result<u32> {
    item.get(key)
        .and_then(Value::as_u64)
        .and_then(|count| u32::try_from(count).ok())
        .ok_or_else(|| missing(key))
}

fn verdict_of(text: &str) -> io::Result<Verdict> {
    match text {
        "APPROVED" => Ok(Verdict::Approved),
        "CHANGES_REQUESTED" => Ok(Verdict::ChangesRequested),
        "COMMENTED" => Ok(Verdict::Commented),
        "DISMISSED" => Ok(Verdict::Dismissed),
        "PENDING" => Ok(Verdict::Pending),
        "REVIEW_REQUIRED" => Ok(Verdict::Required),
        other => Err(io::Error::other(format!("gh: unknown review {other}"))),
    }
}

fn checks_of(rollup: &[Value]) -> Checks {
    rollup.iter().map(check_of).max().unwrap_or(Checks::None)
}

fn check_of(check: &Value) -> Checks {
    let field = |key: &str| check.get(key).and_then(Value::as_str).unwrap_or_default();

    if field("__typename") == "StatusContext" {
        return match field("state") {
            "SUCCESS" => Checks::Passed,
            "PENDING" | "EXPECTED" => Checks::Pending,
            _ => Checks::Failed,
        };
    }

    if field("status") != "COMPLETED" {
        return Checks::Pending;
    }

    match field("conclusion") {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Checks::Passed,
        _ => Checks::Failed,
    }
}

fn run_of(check: &Value) -> Run {
    let field = |key: &str| check.get(key).and_then(Value::as_str).unwrap_or_default();
    let is_status = field("__typename") == "StatusContext";
    let (name, url) = if is_status {
        (field("context"), field("targetUrl"))
    } else {
        (field("name"), field("detailsUrl"))
    };
    let job = url
        .rsplit_once("/job/")
        .and_then(|(_, job)| job.parse::<u64>().ok());

    let started = epoch_seconds(field("startedAt"));
    let completed = epoch_seconds(field("completedAt"));

    Run {
        workflow: field("workflowName").to_owned(),
        name: name.to_owned(),
        url: url.to_owned(),
        job,

        checks: check_of(check),
        seconds: took(started, completed),
    }
}

fn took(started: Option<u64>, completed: Option<u64>) -> Option<u64> {
    completed
        .zip(started)
        .map(|(completed, started)| completed.saturating_sub(started))
}

fn commits_of(commits: &[Value], now: u64) -> io::Result<Vec<PrCommit>> {
    commits
        .iter()
        .map(|commit| commit_of(commit, ["/authors/0/login", "/authors/0/name"], now))
        .collect()
}

fn paged_commits(nodes: &[Value], now: u64) -> io::Result<Vec<PrCommit>> {
    let author = ["/authors/nodes/0/user/login", "/authors/nodes/0/name"];

    nodes
        .iter()
        .map(|node| {
            let commit = node.get("commit").ok_or_else(|| missing("commit"))?;

            commit_of(commit, author, now)
        })
        .collect()
}

fn commit_of(commit: &Value, author: [&str; 2], now: u64) -> io::Result<PrCommit> {
    let sha = id_of(commit, "oid")?;
    let committed = stamp_of(commit, "committedDate")?;
    let author = author
        .iter()
        .filter_map(|place| commit.pointer(place)?.as_str())
        .find(|text| !text.is_empty())
        .unwrap_or_default();

    Ok(PrCommit {
        oid: sha.to_owned(),
        sha: sha.get(..SHA_COLS).unwrap_or(sha).to_owned(),
        headline: text(commit, "messageHeadline")?.to_owned(),
        body: text(commit, "messageBody")
            .unwrap_or_default()
            .trim()
            .to_owned(),

        author: author.to_owned(),
        date: date_text(committed),
        age: age_text(now.saturating_sub(committed)),
    })
}

fn date_text(seconds: u64) -> String {
    let days = seconds / 86_400;
    let (year, month, day) = civil_from_days(days);
    let (hour, minute) = (seconds / 3600 % 24, seconds / 60 % 60);
    let weekday = WEEKDAYS[(days as usize + 4) % 7];
    let month = MONTHS[month as usize - 1];

    format!("{weekday} {day:02} {month} {year} {hour:02}:{minute:02} UTC")
}

fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;

    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);

    assert!((1..=12).contains(&month));
    assert!((1..=31).contains(&day));
    assert_eq!(days_since_epoch(year, month, day), days);

    (year, month, day)
}

fn notes_of(item: &Value, now: u64) -> io::Result<Vec<Note>> {
    let reviews = list(item, "reviews").iter().map(|review| {
        let verdict = verdict_of(text(review, "state")?)?;
        let at = if verdict == Verdict::Pending {
            None
        } else {
            Some(stamp_of(review, "submittedAt")?)
        };

        let id = id_of(review, "id")?;

        note_of(review, id, at, Some(verdict), now)
    });
    let comments = list(item, "comments").iter().map(|comment| {
        let id = text(comment, "id").unwrap_or_default();
        let at = stamp_of(comment, "createdAt")?;

        note_of(comment, id, Some(at), None, now)
    });

    let mut notes = reviews.chain(comments).collect::<io::Result<Vec<Note>>>()?;

    notes.sort_by_key(|note| note.at);
    assert!(notes.windows(2).all(|pair| pair[0].at <= pair[1].at));

    Ok(notes)
}

fn stamp_of(item: &Value, key: &str) -> io::Result<u64> {
    epoch_seconds(text(item, key)?).ok_or_else(|| missing(key))
}

fn note_of(
    item: &Value,
    id: &str,
    at: Option<u64>,
    verdict: Option<Verdict>,
    now: u64,
) -> io::Result<Note> {
    Ok(Note {
        id: id.to_owned(),
        author: login_of(item),
        age: at.map_or_else(|| UNSENT.to_owned(), |at| comment_age(item, at, now)),
        at: at.unwrap_or(now),

        verdict,
        body: comment_text(text(item, "body")?),
        is_own: flag(item, "viewerDidAuthor"),
    })
}

fn comment_age(item: &Value, at: u64, now: u64) -> String {
    let age = age_text(now.saturating_sub(at));

    if flag(item, "includesCreatedEdit") {
        format!("{age} · edited")
    } else {
        age
    }
}

pub fn comment_text(body: &str) -> String {
    let body = body.replace("\r\n", "\n");

    body.trim_end().trim_start_matches('\n').to_owned()
}

fn threads_of(root: &Path, number: &str) -> io::Result<Threads> {
    let Paged {
        nodes,
        hidden,
        viewer,
    } = pr_nodes(root, number, THREADS_QUERY, "reviewThreads")?;
    let list = threads_in(&nodes, now_seconds())?;

    Ok(Threads {
        list,
        hidden,
        viewer,
    })
}

fn threads_in(nodes: &[Value], now: u64) -> io::Result<Vec<Thread>> {
    nodes.iter().map(|thread| thread_of(thread, now)).collect()
}

fn thread_of(thread: &Value, now: u64) -> io::Result<Thread> {
    let number = |key: &str| count(thread, key).ok().filter(|&line| line > 0);
    let side = review::side_of(text(thread, "diffSide")?)?;
    let start_side = match text(thread, "startDiffSide") {
        Ok(name) => review::side_of(name)?,
        Err(_) => side,
    };
    let line = number("line")
        .or_else(|| number("originalLine"))
        .ok_or_else(|| missing("line"))?;
    let start_line = number("startLine")
        .or_else(|| number("originalStartLine"))
        .unwrap_or(line);

    let page = thread.get("comments").unwrap_or(&Value::Null);
    let nodes = list(page, "nodes");
    let hunk = nodes
        .first()
        .and_then(|first| text(first, "diffHunk").ok())
        .unwrap_or_default();
    let comments = nodes
        .iter()
        .map(|comment| thread_comment_of(comment, now))
        .collect::<io::Result<Vec<ThreadComment>>>()?;

    Ok(Thread {
        id: id_of(thread, "id")?.to_owned(),
        path: text(thread, "path")?.to_owned(),
        start: (start_side, start_line),
        end: (side, line),

        is_outdated: flag(thread, "isOutdated"),
        is_resolved: flag(thread, "isResolved"),
        can_reply: flag(thread, "viewerCanReply"),
        can_resolve: flag(thread, "viewerCanResolve"),
        can_unresolve: flag(thread, "viewerCanUnresolve"),

        hunk: hunk.to_owned(),
        hidden_comments: total_of(page, comments.len()).saturating_sub(comments.len()),
        comments,
    })
}

fn thread_comment_of(comment: &Value, now: u64) -> io::Result<ThreadComment> {
    let author = comment.get("author").unwrap_or(&Value::Null);
    let review = comment.get("pullRequestReview").unwrap_or(&Value::Null);
    let at = stamp_of(comment, "createdAt")?;
    let age = if text(comment, "state").is_ok_and(|state| state == "PENDING") {
        UNSENT.to_owned()
    } else {
        comment_age(comment, at, now)
    };

    Ok(ThreadComment {
        id: text(comment, "id").unwrap_or_default().to_owned(),
        author: text(author, "login").unwrap_or("ghost").to_owned(),
        age,

        body: comment_text(text(comment, "body")?),
        review: text(review, "id").unwrap_or_default().to_owned(),
        is_own: flag(comment, "viewerDidAuthor"),
    })
}

pub fn load_commit_diff(root: &'static Path, oid: String) -> Receiver<io::Result<String>> {
    assert!(!oid.is_empty());

    background(move || {
        let path = format!("repos/{{owner}}/{{repo}}/commits/{oid}");
        let accept = "Accept: application/vnd.github.diff";

        gh(root, &["api", "-H", accept, &path])
    })
}

pub fn load_steps(root: &'static Path, job: u64) -> Receiver<io::Result<RunSteps>> {
    background(move || {
        let path = format!("repos/{{owner}}/{{repo}}/actions/jobs/{job}");

        gh(root, &["api", &path]).and_then(|json| parse_steps(&json))
    })
}

fn parse_steps(json: &str) -> io::Result<RunSteps> {
    let item: Value = serde_json::from_str(json).map_err(io::Error::other)?;
    let steps = list(&item, "steps")
        .iter()
        .map(|step| {
            let field = |key: &str| step.get(key).and_then(Value::as_str).unwrap_or_default();
            let number = count(step, "number")?;
            let checks = match (field("status"), field("conclusion")) {
                ("completed", "success" | "skipped" | "neutral") => Checks::Passed,
                ("completed", _) => Checks::Failed,
                _ => Checks::Pending,
            };

            Ok(Step {
                number,
                name: text(step, "name")?.to_owned(),
                checks,
                seconds: took(
                    epoch_seconds(field("started_at")),
                    epoch_seconds(field("completed_at")),
                ),
            })
        })
        .collect::<io::Result<Vec<Step>>>()?;

    Ok(RunSteps {
        url: text(&item, "html_url")?.to_owned(),
        steps,
    })
}

pub fn submit_review(
    root: &'static Path,
    number: u32,
    payload: String,
) -> Receiver<io::Result<()>> {
    assert!(number > 0);

    background(move || {
        let path = format!("repos/{{owner}}/{{repo}}/pulls/{number}/reviews");
        let args = ["api", "-X", "POST", &path, "--input", "-"];

        gh_with(root, &args, Some(&payload)).map(drop)
    })
}

pub fn post_comment(
    root: &'static Path,
    on: CommentOn,
    number: u32,
    body: String,
) -> Receiver<Posted<Vec<Note>>> {
    assert!(number > 0);
    assert!(!body.trim().is_empty());

    background(move || {
        let number = number.to_string();
        let args = [noun_of(on), "comment", &number, "--body-file", "-"];

        gh_with(root, &args, Some(&body)).map(|_| reload_notes(root, on, &number))
    })
}

fn noun_of(on: CommentOn) -> &'static str {
    match on {
        CommentOn::Pr => "pr",
        CommentOn::Issue => "issue",
    }
}

fn reload_notes(root: &Path, on: CommentOn, number: &str) -> io::Result<Vec<Note>> {
    let noun = noun_of(on);
    let fields = match on {
        CommentOn::Pr => "reviews,comments",
        CommentOn::Issue => "comments",
    };
    let json = gh(root, &[noun, "view", number, "--json", fields])?;
    let item: Value = serde_json::from_str(&json).map_err(io::Error::other)?;

    notes_of(&item, now_seconds())
}

pub fn edit_note(
    root: &'static Path,
    on: CommentOn,
    number: u32,
    edit: Edit,
    new: String,
) -> Receiver<Posted<Vec<Note>>> {
    assert!(number > 0);
    assert_ne!(edit.kind, EditKind::Reply);

    background(move || {
        send_edit(root, &edit, &new).map(|()| reload_notes(root, on, &number.to_string()))
    })
}

pub fn edit_reply(
    root: &'static Path,
    number: u32,
    edit: Edit,
    new: String,
) -> Receiver<Posted<Threads>> {
    assert!(number > 0);
    assert_eq!(edit.kind, EditKind::Reply);

    background(move || send_edit(root, &edit, &new).map(|()| threads_of(root, &number.to_string())))
}

fn send_edit(root: &Path, edit: &Edit, new: &str) -> io::Result<()> {
    assert!(!edit.id.is_empty());
    assert!(!new.trim().is_empty());

    let id = format!("id={}", edit.id);
    let query = format!("query={BODY_QUERY}");
    let json = gh(root, &["api", "graphql", "-f", &query, "-f", &id]).map_err(|err| {
        if err.to_string().contains(NO_NODE) {
            gone()
        } else {
            err
        }
    })?;

    if parse_body(&json)? != edit.old {
        return Err(io::Error::other(
            "it was changed on GitHub since it was loaded, r loads it again",
        ));
    }

    let mutation = match edit.kind {
        EditKind::Comment => EDIT_COMMENT_MUTATION,
        EditKind::Review => EDIT_REVIEW_MUTATION,
        EditKind::Reply => EDIT_REPLY_MUTATION,
    };
    let query = format!("query={mutation}");
    let body = format!("body={new}");

    gh(
        root,
        &["api", "graphql", "-f", &query, "-f", &id, "-f", &body],
    )
    .map(drop)
}

fn parse_body(json: &str) -> io::Result<String> {
    let value: Value = serde_json::from_str(json).map_err(io::Error::other)?;
    let node = value.pointer("/data/node").unwrap_or(&Value::Null);

    if node.is_null() {
        return Err(gone());
    }

    text(node, "body").map(comment_text)
}

fn gone() -> io::Error {
    io::Error::other("it is gone from GitHub, r loads the rest")
}

pub fn act_on_thread(
    root: &'static Path,
    number: u32,
    thread: String,
    act: ThreadAct,
) -> Receiver<Posted<Threads>> {
    assert!(number > 0);
    assert!(!thread.is_empty());

    background(move || {
        let thread = format!("thread={thread}");
        let (mutation, body) = match &act {
            ThreadAct::Reply(body) => (REPLY_MUTATION, Some(format!("body={body}"))),
            ThreadAct::Resolve => (RESOLVE_MUTATION, None),
            ThreadAct::Unresolve => (UNRESOLVE_MUTATION, None),
        };
        let query = format!("query={mutation}");

        let mut args = vec!["api", "graphql", "-f", &query, "-f", &thread];

        if let Some(body) = &body {
            args.extend(["-f", body]);
        }

        gh(root, &args).map(|_| threads_of(root, &number.to_string()))
    })
}

pub fn finish_pr(root: &'static Path, number: u32, finish: Finish) -> Receiver<io::Result<()>> {
    assert!(number > 0);

    background(move || {
        let number = number.to_string();
        let args: &[&str] = match finish {
            Finish::Merge => &["pr", "merge", &number, "--merge"],
            Finish::Squash => &["pr", "merge", &number, "--squash"],
            Finish::Rebase => &["pr", "merge", &number, "--rebase"],
            Finish::Close => &["pr", "close", &number],
        };

        gh(root, args).map(drop)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_787_381;

    const PAGE: &str = r#"{"data": {"repository": {"pullRequests": {
        "totalCount": 9, "pageInfo": {"hasNextPage": true, "endCursor": "Y3Vy"},
        "nodes": [
            {"number": 12, "title": "rxb: diff: prs", "author": {"login": "shvdx"},
             "state": "OPEN", "isDraft": true, "headRefName": "diff/prs",
             "createdAt": "2026-12-20T15:23:01Z",
             "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "PENDING"}}}]}},
            {"number": 11, "title": "rxb: diff: look", "author": {"login": "shvdx"},
             "state": "MERGED", "isDraft": false, "headRefName": "diff/look",
             "createdAt": "2026-12-20T17:23:01Z",
             "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}},
            {"number": 3, "title": "old", "author": null,
             "state": "CLOSED", "isDraft": false, "headRefName": "old",
             "createdAt": "2024-02-29T00:00:00Z",
             "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "ERROR"}}}]}},
            {"number": 1, "title": "bare", "author": {"login": "app/bot"},
             "state": "OPEN", "isDraft": false, "headRefName": "bare",
             "createdAt": "2026-12-20T17:22:00Z",
             "commits": {"nodes": [{"commit": {"statusCheckRollup": null}}]}}
        ]}}}}"#;

    #[test]
    fn a_pull_request_page_parses_from_graphql() {
        let (prs, total, next) = parse_pr_page(PAGE, NOW).unwrap();
        let numbers: Vec<u32> = prs.iter().map(|pr| pr.number).collect();
        let checks: Vec<Checks> = prs.iter().map(|pr| pr.checks).collect();

        assert_eq!(numbers, [12, 11, 3, 1]);
        assert_eq!((total, next.as_deref()), (9, Some("Y3Vy")));
        assert_eq!(prs[0].state, PrState::Open);
        assert!(prs[0].is_draft);
        assert_eq!(prs[0].branch, "diff/prs");
        assert_eq!(prs[0].age, "2 hours ago");
        assert_eq!(prs[1].state, PrState::Merged);
        assert_eq!(prs[1].age, "0 seconds ago");
        assert_eq!(prs[2].state, PrState::Closed);
        assert_eq!(prs[2].author, "ghost");
        assert_eq!(prs[3].author, "app/bot");
        assert_eq!(prs[3].age, "61 seconds ago");
        assert_eq!(
            checks,
            [
                Checks::Pending,
                Checks::Passed,
                Checks::Failed,
                Checks::None
            ]
        );
    }

    #[test]
    fn the_last_page_has_no_cursor() {
        let last = PAGE.replace(r#""hasNextPage": true"#, r#""hasNextPage": false"#);
        let (_, _, next) = parse_pr_page(&last, NOW).unwrap();

        assert_eq!(next, None);
    }

    #[test]
    fn the_worst_check_wins() {
        let rollup = |json: &str| -> Vec<Value> { serde_json::from_str(json).unwrap() };

        assert_eq!(
            checks_of(&rollup(
                r#"[{"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"},
                    {"__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": ""}]"#
            )),
            Checks::Pending
        );
        assert_eq!(
            checks_of(&rollup(
                r#"[{"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SKIPPED"},
                    {"__typename": "StatusContext", "state": "SUCCESS"}]"#
            )),
            Checks::Passed
        );
        assert_eq!(
            checks_of(&rollup(
                r#"[{"__typename": "StatusContext", "state": "ERROR"},
                    {"__typename": "CheckRun", "status": "QUEUED", "conclusion": ""}]"#
            )),
            Checks::Failed
        );
        assert_eq!(checks_of(&[]), Checks::None);
    }

    #[test]
    fn broken_gh_output_is_an_error() {
        assert!(parse_pr_page("not json", NOW).is_err());
        assert!(parse_pr_page(r#"{"data": {}}"#, NOW).is_err());
        assert!(parse_pr_page(&PAGE.replace("MERGED", "LOST"), NOW).is_err());
        assert!(parse_pr_page(&PAGE.replace(r#""number": 12"#, r#""number": 0"#), NOW).is_err());
        assert!(parse_pr_page(&PAGE.replace(r#""totalCount": 9,"#, ""), NOW).is_err());
    }

    const DETAIL: &str = r#"{
        "number": 12, "title": "rxb: diff: PRs tab", "author": {"login": "shvdx"},
        "state": "OPEN", "isDraft": false, "headRefName": "diff/prs", "baseRefName": "main",
        "headRefOid": "0660061f31b59f8de39c8108f6e0fd990167f52f",
        "updatedAt": "2026-12-20T17:23:01Z", "url": "https://github.com/o/r/pull/12",
        "body": "  The PRs tab.\n\nMore.  ", "additions": 1102, "deletions": 21,
        "reviewDecision": "REVIEW_REQUIRED",
        "labels": [{"name": "ui"}, {"name": "gh"}],
        "commits": [
            {"oid": "45187eabffe5e45b82b6cdef52713e414ff56c1e", "messageHeadline": "drop flags",
             "committedDate": "2026-12-20T16:23:01Z", "authors": [{"login": "shvdx"}]},
            {"oid": "f5b8f38", "messageHeadline": "list", "committedDate": "2026-12-20T17:22:01Z",
             "authors": [{"login": "", "name": "Someone"}]}
        ],
        "reviews": [
            {"id": "PRR_1", "author": {"login": "al"}, "state": "APPROVED", "body": "ok",
             "submittedAt": "2026-12-20T17:20:00Z"}
        ],
        "comments": [
            {"id": "IC_1", "author": {"login": "bo"}, "body": "first",
             "createdAt": "2026-12-20T17:00:00Z", "viewerDidAuthor": true,
             "includesCreatedEdit": true}
        ],
        "statusCheckRollup": [
            {"__typename": "CheckRun", "workflowName": "ci", "name": "check (ubuntu)",
             "status": "COMPLETED", "conclusion": "SUCCESS",
             "detailsUrl": "https://github.com/o/r/actions/runs/5/job/77",
             "startedAt": "2026-12-20T17:00:00Z", "completedAt": "2026-12-20T17:00:33Z"},
            {"__typename": "CheckRun", "workflowName": "ci", "name": "check (macos)",
             "status": "IN_PROGRESS", "conclusion": "",
             "startedAt": "2026-12-20T17:00:00Z", "completedAt": "0001-01-01T00:00:00Z"},
            {"__typename": "StatusContext", "context": "deploy", "state": "FAILURE",
             "targetUrl": "https://deploy.example/1"}
        ]
    }"#;

    #[test]
    fn a_pull_request_detail_parses_from_gh_json() {
        let detail = parse_pr_detail(DETAIL, 12, NOW).unwrap();

        assert_eq!(detail.pr.number, 12);
        assert_eq!(detail.pr.checks, Checks::Failed);
        assert_eq!(detail.body, "The PRs tab.\n\nMore.");
        assert_eq!(detail.base, "main");
        assert_eq!(detail.head, "0660061f31b59f8de39c8108f6e0fd990167f52f");
        assert_eq!((detail.additions, detail.deletions), (1102, 21));
        assert_eq!(detail.review, Some(Verdict::Required));
        assert_eq!(detail.labels, ["ui", "gh"]);
    }

    #[test]
    fn conflicts_are_only_told_when_github_is_sure() {
        let has_conflicts = |answer: &str| {
            let json = DETAIL.replacen('{', &format!("{{{answer}"), 1);

            parse_pr_detail(&json, 12, NOW).unwrap().has_conflicts
        };

        assert!(has_conflicts(r#""mergeable": "CONFLICTING","#));
        assert!(!has_conflicts(r#""mergeable": "MERGEABLE","#));
        assert!(!has_conflicts(r#""mergeable": "UNKNOWN","#));
        assert!(!has_conflicts(r#""mergeable": null,"#));
        assert!(!has_conflicts(""));
    }

    #[test]
    fn commits_keep_a_short_sha_and_fall_back_to_the_author_name() {
        let detail = parse_pr_detail(DETAIL, 12, NOW).unwrap();
        let commits = &detail.commits;

        assert_eq!(commits[0].sha, "45187ea");
        assert_eq!(commits[0].oid, "45187eabffe5e45b82b6cdef52713e414ff56c1e");
        assert_eq!(commits[0].age, "60 minutes ago");
        assert_eq!(commits[0].body, "");
        assert_eq!(commits[0].date, "Sun 20 Dec 2026 16:23 UTC");
        assert_eq!(commits[1].sha, "f5b8f38");
        assert_eq!(commits[1].author, "Someone");
    }

    #[test]
    fn reviews_and_comments_read_in_time_order() {
        let detail = parse_pr_detail(DETAIL, 12, NOW).unwrap();
        let notes: Vec<(&str, Option<Verdict>)> = detail
            .notes
            .iter()
            .map(|note| (note.author.as_str(), note.verdict))
            .collect();

        assert_eq!(notes, [("bo", None), ("al", Some(Verdict::Approved))]);
        assert_eq!(detail.notes[0].age, "23 minutes ago · edited");
        assert_eq!(detail.notes[1].age, "3 minutes ago");
        assert_eq!([0, 1].map(|k| detail.notes[k].is_own), [true, false]);
        assert_eq!(detail.notes[0].id, "IC_1");
        assert_eq!(detail.notes[1].id, "PRR_1");
    }

    #[test]
    fn a_comment_text_keeps_its_first_indent_and_plain_line_ends() {
        assert_eq!(
            comment_text("\r\n    code\r\n\r\ntext \r\n"),
            "    code\n\ntext"
        );
        assert_eq!(comment_text(" \n"), "");
    }

    #[test]
    fn the_text_on_github_is_read_before_it_is_changed() {
        let body = |node: &str| parse_body(&format!(r#"{{"data": {{"node": {node}}}}}"#));

        assert_eq!(body(r##"{"body": "# a\r\nb\r\n"}"##).unwrap(), "# a\nb");
        assert!(body("null").unwrap_err().to_string().contains("gone"));
        assert!(body("{}").is_err());
    }

    #[test]
    fn people_bots_and_teams_can_be_asked_to_review() {
        let json = r#"{"reviewRequests": [
            {"__typename": "User", "login": "sam"},
            {"__typename": "Team", "name": "Core", "slug": "acme/core"},
            {"__typename": "Team", "name": "Docs", "slug": ""}
        ]}"#;

        assert_eq!(parse_asked(json).unwrap(), ["sam", "acme/core", "Docs"]);
        assert!(parse_asked(r#"{"reviewRequests": []}"#).unwrap().is_empty());
        assert!(parse_asked(r#"{"reviewRequests": [{}]}"#).is_err());
    }

    #[test]
    fn a_review_that_is_not_sent_yet_comes_last() {
        let unsent = r#""reviews": [
            {"id": "PRR_2", "author": null, "state": "PENDING", "body": "", "submittedAt": null},"#;
        let json = DETAIL.replace(r#""reviews": ["#, unsent);
        let detail = parse_pr_detail(&json, 12, NOW).unwrap();
        let last = detail.notes.last().expect("a note");

        assert_eq!(last.verdict, Some(Verdict::Pending));
        assert_eq!((last.author.as_str(), last.age.as_str()), ("ghost", UNSENT));
    }

    #[test]
    fn hosts_come_from_every_kind_of_remote() {
        for (url, host) in [
            ("git@github.com:o/r.git (fetch)", Some("github.com")),
            ("https://github.com/o/r.git (push)", Some("github.com")),
            ("https://me@git.corp:8443/o/r", Some("git.corp")),
            ("ssh://git@git.corp:22/o/r.git", Some("git.corp")),
            ("work:o/r.git", Some("work")),
            ("/srv/git/r.git (fetch)", None),
            ("../a:b/r.git", None),
            ("file:///srv/r.git", None),
        ] {
            assert_eq!(url_host(url), host, "{url}");
        }

        assert_eq!(repo_host("git.corp/o/r"), Some("git.corp"));
        assert_eq!(repo_host("o/r"), None);
    }

    #[test]
    fn issues_come_with_their_labels_and_total() {
        let page = r#"{"data": {"repository": {"issues": {
            "totalCount": 31,
            "pageInfo": {"hasNextPage": true, "endCursor": "Y3Vy"},
            "nodes": [
                {"number": 48, "title": "crash", "createdAt": "2026-07-10T00:00:00Z",
                 "state": "OPEN", "author": {"login": "bo"},
                 "labels": {"nodes": [{"name": "bug"}, {"name": "ui"}]}},
                {"number": 45, "title": "theme", "createdAt": "2026-07-10T00:00:00Z",
                 "state": "CLOSED", "author": null, "labels": null}
            ]
        }}}}"#;
        let (issues, total, next) = parse_issue_page(page, NOW).unwrap();

        assert_eq!(
            (issues.len(), total, next.as_deref()),
            (2, 31, Some("Y3Vy"))
        );
        assert_eq!(issues[0].labels, ["bug", "ui"]);
        assert_eq!((issues[0].number, issues[0].state), (48, IssueState::Open));
        assert_eq!(issues[1].author, "ghost");
        assert!(issues[1].labels.is_empty());

        assert!(parse_issue_page(&page.replace("CLOSED", "LOST"), NOW).is_err());
        assert!(parse_issue_page(&page.replace("issues", "pullRequests"), NOW).is_err());
    }

    #[test]
    fn an_issue_comes_with_its_text_people_and_comments() {
        let json = r#"{"number": 48, "title": "crash", "state": "CLOSED",
            "createdAt": "2026-07-10T00:00:00Z", "author": {"login": "bo"},
            "labels": [{"name": "bug"}], "assignees": [{"login": "al"}],
            "body": "  text\n", "url": "https://github.com/o/r/issues/48",
            "comments": [
                {"author": {"login": "cy"}, "createdAt": "2026-07-12T00:00:00Z", "body": "two"},
                {"author": null, "createdAt": "2026-07-11T00:00:00Z", "body": "one"}
            ]}"#;
        let detail = parse_issue_detail(json, 48, NOW).unwrap();
        let notes = detail.notes.iter();
        let notes: Vec<_> = notes.map(|note| (&*note.author, &*note.body)).collect();

        assert_eq!(detail.issue.state, IssueState::Closed);
        assert_eq!(detail.issue.labels, ["bug"]);
        assert_eq!(
            (detail.body.as_str(), &detail.assignees[..]),
            ("text", &["al".to_owned()][..])
        );
        assert_eq!(notes, [("ghost", "one"), ("cy", "two")]);

        assert!(parse_issue_detail(&json.replace("body", "text"), 48, NOW).is_err());
    }

    #[test]
    fn an_answer_about_another_number_is_an_error() {
        let issue = r#"{"number": 900, "title": "crash", "state": "OPEN",
            "createdAt": "2026-07-10T00:00:00Z", "author": null, "labels": [],
            "body": "", "url": "https://github.com/o/other/issues/900",
            "assignees": [], "comments": []}"#;
        let why = |err: io::Error| err.to_string();

        assert_eq!(
            why(parse_issue_detail(issue, 48, NOW).unwrap_err()),
            "GitHub answered with #900 instead of #48, maybe it moved: \
             https://github.com/o/other/issues/900"
        );
        assert_eq!(
            why(parse_pr_detail(DETAIL, 7, NOW).unwrap_err()),
            "GitHub answered with #12 instead of #7, maybe it moved: \
             https://github.com/o/r/pull/12"
        );
        assert!(parse_issue_detail(issue, 900, NOW).is_ok());
    }

    #[test]
    fn odd_answers_are_errors_and_never_end_the_program() {
        let head = "0660061f31b59f8de39c8108f6e0fd990167f52f";

        for id in [head, "f5b8f38"] {
            let json = DETAIL.replace(id, "");

            assert!(parse_pr_detail(&json, 12, NOW).is_err(), "{id}");
        }

        let thread = |id: &str, line: u32| {
            serde_json::json!({
                "id": id, "path": "a.rs", "diffSide": "RIGHT",
                "line": line, "startLine": 0, "originalLine": 0,
                "comments": {"nodes": []}
            })
        };

        assert!(thread_of(&thread("T1", 0), NOW).is_err());
        assert!(thread_of(&thread("", 3), NOW).is_err());
        assert_eq!(thread_of(&thread("T1", 3), NOW).unwrap().start.1, 3);

        let node = r#"{"number": 1, "title": "t", "createdAt": "2026-07-10T00:00:00Z",
            "state": "OPEN", "author": null, "labels": null}"#;
        let nodes = vec![node; LIST_REQUEST as usize + 1].join(",");
        let page = format!(
            r#"{{"data": {{"repository": {{"issues":
                {{"totalCount": 101, "nodes": [{nodes}]}}}}}}}}"#
        );

        assert_eq!(parse_issue_page(&page, NOW).unwrap().0.len(), 101);
    }

    #[test]
    fn a_page_of_commits_says_where_the_next_one_starts() {
        let json = r#"{"data": {"repository": {"pullRequest": {"commits": {
            "totalCount": 424, "pageInfo": {"hasNextPage": true, "endCursor": "MTAw"},
            "nodes": [
                {"commit": {"oid": "08732b17357d", "messageHeadline": "Remove", "messageBody": "",
                 "committedDate": "2026-12-20T17:20:00Z",
                 "authors": {"nodes": [{"name": "Al B", "user": {"login": "al"}}]}}},
                {"commit": {"oid": "a955e6883f52", "messageHeadline": "Add", "messageBody": "b\n",
                 "committedDate": "2026-12-20T17:21:00Z",
                 "authors": {"nodes": [{"name": "Bo C", "user": null}]}}}
            ]}}}}}"#;

        let NodePage {
            nodes, total, next, ..
        } = parse_nodes(json, "commits").unwrap();
        let commits = paged_commits(&nodes, NOW).unwrap();

        assert_eq!((total, next.as_deref()), (424, Some("MTAw")));
        assert_eq!(commits[0].author, "al");
        assert_eq!(commits[1].author, "Bo C");
        assert_eq!(commits[1].body, "b");

        let last = json.replace("true", "false");

        assert_eq!(parse_nodes(&last, "commits").unwrap().next, None);
        assert!(parse_nodes(json, "reviewThreads").is_err());
    }

    #[test]
    fn review_threads_keep_their_lines_and_reviews() {
        let json = r#"{"data": {"viewer": {"login": "al"},
            "repository": {"pullRequest": {"reviewThreads": {"nodes": [
            {"path": "src/a.rs", "line": 368, "startLine": 368, "originalLine": 368,
             "originalStartLine": null, "diffSide": "LEFT", "startDiffSide": null,
             "isOutdated": false, "isResolved": true, "id": "PRRT_1", "viewerCanReply": true,
             "viewerCanResolve": false, "viewerCanUnresolve": true, "comments": {"nodes": [
                {"author": {"login": "al"}, "body": " nit \n", "createdAt": "2026-12-20T17:20:00Z",
                 "diffHunk": "@@ -1 +1 @@\n-a", "id": "PRRC_1", "viewerDidAuthor": true,
                 "pullRequestReview": {"id": "PRR_1"}},
                {"author": null, "body": "ok", "createdAt": "2026-12-20T17:21:00Z",
                 "pullRequestReview": {"id": "PRR_2"}}
             ]}},
            {"path": "src/b.rs", "line": null, "startLine": null, "originalLine": 14,
             "originalStartLine": 10, "diffSide": "RIGHT", "startDiffSide": "RIGHT",
             "isOutdated": true, "id": "PRRT_2", "comments": {"totalCount": 7, "nodes": []}}
        ]}}}}}"#;

        let page = parse_nodes(json, "reviewThreads").unwrap();
        let threads = threads_in(&page.nodes, NOW).unwrap();

        assert_eq!((page.total, page.next), (2, None));
        assert_eq!(page.viewer, "al");

        assert_eq!(threads.len(), 2);
        assert_eq!([0, 1].map(|k| threads[k].hidden_comments), [0, 7]);
        assert_eq!(threads[0].start, (Side::Left, 368));
        assert_eq!(threads[0].end, (Side::Left, 368));
        assert!(!threads[0].is_outdated);
        assert!(threads[0].is_resolved);
        assert_eq!(threads[0].id, "PRRT_1");
        assert!(threads[0].can_reply);
        assert!(!threads[0].can_resolve);
        assert!(threads[0].can_unresolve);
        assert!(!threads[1].can_reply);
        assert_eq!(threads[0].hunk, "@@ -1 +1 @@\n-a");

        let comments: Vec<(&str, &str, &str)> = threads[0]
            .comments
            .iter()
            .map(|comment| {
                let ThreadComment {
                    author,
                    body,
                    review,
                    ..
                } = comment;

                (author.as_str(), body.as_str(), review.as_str())
            })
            .collect();

        assert_eq!(
            comments,
            [("al", " nit", "PRR_1"), ("ghost", "ok", "PRR_2")]
        );
        assert_eq!(threads[0].comments[0].id, "PRRC_1");
        assert_eq!([0, 1].map(|k| threads[0].comments[k].is_own), [true, false]);
        assert_eq!(threads[0].comments[0].age, "3 minutes ago");
        assert_eq!(threads[1].start, (Side::Right, 10));
        assert_eq!(threads[1].end, (Side::Right, 14));
        assert!(threads[1].is_outdated);
        assert!(!threads[1].is_resolved);
        assert_eq!(threads[1].hunk, "");
        assert!(parse_nodes(r#"{"errors": [{"message": "no"}]}"#, "reviewThreads").is_err());
        assert!(parse_nodes("not json", "reviewThreads").is_err());
    }

    #[test]
    fn runs_carry_workflow_result_and_duration() {
        let detail = parse_pr_detail(DETAIL, 12, NOW).unwrap();
        let runs = &detail.runs;

        assert_eq!(
            (runs[0].workflow.as_str(), runs[0].name.as_str()),
            ("ci", "check (ubuntu)")
        );
        assert_eq!(
            (runs[0].checks, runs[0].seconds),
            (Checks::Passed, Some(33))
        );
        assert_eq!((runs[1].checks, runs[1].seconds), (Checks::Pending, None));
        assert_eq!(runs[0].job, Some(77));
        assert_eq!(runs[1].job, None);
        assert_eq!(
            (runs[2].url.as_str(), runs[2].job),
            ("https://deploy.example/1", None)
        );
        assert_eq!(
            (runs[2].name.as_str(), runs[2].checks),
            ("deploy", Checks::Failed)
        );
    }

    #[test]
    fn job_steps_parse_with_result_and_time() {
        let json = r#"{"html_url": "https://github.com/o/r/actions/runs/5/job/77", "steps": [
            {"number": 1, "name": "Set up job", "status": "completed", "conclusion": "success",
             "started_at": "2026-12-21T15:32:32Z", "completed_at": "2026-12-21T15:32:34Z"},
            {"number": 2, "name": "lint", "status": "completed", "conclusion": "skipped",
             "started_at": null, "completed_at": null},
            {"number": 3, "name": "test", "status": "completed", "conclusion": "failure",
             "started_at": "2026-12-21T15:32:34Z", "completed_at": "2026-12-21T15:33:00Z"},
            {"number": 4, "name": "post", "status": "queued", "conclusion": null,
             "started_at": null, "completed_at": null}
        ]}"#;
        let job = parse_steps(json).unwrap();
        let steps: Vec<(u32, Checks, Option<u64>)> = job
            .steps
            .iter()
            .map(|step| (step.number, step.checks, step.seconds))
            .collect();

        assert_eq!(job.url, "https://github.com/o/r/actions/runs/5/job/77");
        assert_eq!(
            steps,
            [
                (1, Checks::Passed, Some(2)),
                (2, Checks::Passed, None),
                (3, Checks::Failed, Some(26)),
                (4, Checks::Pending, None),
            ]
        );
        assert!(parse_steps(r#"{"steps": []}"#).is_err());
    }

    #[test]
    fn a_detail_without_a_review_rule_has_no_decision() {
        let json = DETAIL.replace("\"REVIEW_REQUIRED\"", "\"\"");
        let detail = parse_pr_detail(&json, 12, NOW).unwrap();

        assert_eq!(detail.review, None);
        assert!(parse_pr_detail(&DETAIL.replace("APPROVED", "MAYBE"), 12, NOW).is_err());
    }

    #[test]
    fn timestamps_convert_to_epoch_seconds() {
        assert_eq!(epoch_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_seconds("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(epoch_seconds("2026-12-20T17:23:01Z"), Some(NOW));
        assert_eq!(epoch_seconds("2026-12-20 17:23:01Z"), None);
        assert_eq!(epoch_seconds("2026-13-20T17:23:01Z"), None);
        assert_eq!(epoch_seconds("1969-12-31T23:59:59Z"), None);
        assert_eq!(epoch_seconds("2026-12-20T17:23:01+05:30"), None);
    }

    #[test]
    fn dates_read_with_weekday_and_month() {
        assert_eq!(date_text(0), "Thu 01 Jan 1970 00:00 UTC");
        assert_eq!(date_text(1_709_164_800), "Thu 29 Feb 2024 00:00 UTC");
        assert_eq!(date_text(NOW), "Sun 20 Dec 2026 17:23 UTC");
    }

    #[test]
    fn ages_read_like_git_relative_dates() {
        let minute = 60;
        let hour = 60 * minute;
        let day = 24 * hour;
        let cases = [
            (0, "0 seconds ago"),
            (1, "1 second ago"),
            (89, "89 seconds ago"),
            (90, "2 minutes ago"),
            (89 * minute, "89 minutes ago"),
            (90 * minute, "2 hours ago"),
            (35 * hour, "35 hours ago"),
            (36 * hour, "2 days ago"),
            (13 * day, "13 days ago"),
            (14 * day, "2 weeks ago"),
            (69 * day, "10 weeks ago"),
            (70 * day, "2 months ago"),
            (75 * day, "3 months ago"),
            (364 * day, "12 months ago"),
            (365 * day, "1 year ago"),
            (1000 * day, "3 years ago"),
        ];

        for (seconds, text) in cases {
            assert_eq!(age_text(seconds), text, "{seconds}s");
        }
    }

    #[test]
    fn a_missing_login_is_named() {
        let failed = |stderr: &str| {
            failure_text(&Output {
                status: Default::default(),
                stdout: Vec::new(),
                stderr: stderr.as_bytes().to_vec(),
            })
        };
        let limited = "gh: API rate limit exceeded for 192.0.2.1. (But here's the good news: \
            Authenticated requests get a higher rate limit. Check out the documentation for more \
            details.) (HTTP 403)";
        let logged_in = "gh: API rate limit exceeded for user ID 1. (HTTP 403)";

        assert_eq!(failed(limited), "gh is not logged in, run: gh auth login");
        assert_eq!(failed(logged_in), logged_in);
    }

    #[test]
    fn api_errors_keep_the_reasons_github_gives() {
        let body = br#"{"message": "Unprocessable Entity", "status": "422", "errors": [
            "Can not approve your own pull request",
            {"message": "Line could not be resolved"},
            {"code": "invalid"},
            ""
        ]}"#;

        assert_eq!(
            api_errors(body),
            [
                "Can not approve your own pull request",
                "Line could not be resolved"
            ]
        );
        assert!(api_errors(b"not json").is_empty());
        assert!(api_errors(br#"{"message": "Not Found"}"#).is_empty());
    }
}
