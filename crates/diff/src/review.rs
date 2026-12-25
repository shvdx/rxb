use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::state_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub path: String,
    pub start: (Side, u32),
    pub end: (Side, u32),
    pub body: String,
}

pub fn review_key(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let parts: Vec<&str> = rest.split('/').collect();

    let [host, owner, repo, "pull", number] = parts[..] else {
        return None;
    };

    number.parse::<u32>().ok()?;

    Some(format!("{host}-{owner}-{repo}-{number}"))
}

pub fn load_drafts(key: &str) -> io::Result<Vec<Draft>> {
    let Some(path) = drafts_path(key) else {
        return Ok(Vec::new());
    };

    let read = match fs::read_to_string(&path) {
        Ok(json) => parse_drafts(&json),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    };

    read.map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))
}

fn drafts_path(key: &str) -> Option<PathBuf> {
    assert!(!key.contains('/'));

    Some(state_dir()?.join("reviews").join(format!("{key}.json")))
}

fn parse_drafts(json: &str) -> io::Result<Vec<Draft>> {
    let value: Value = serde_json::from_str(json).map_err(io::Error::other)?;
    let items = value
        .as_array()
        .ok_or_else(|| io::Error::other("pending comments: expected a list"))?;

    items.iter().map(parse_draft).collect()
}

fn parse_draft(item: &Value) -> io::Result<Draft> {
    let text = |key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| io::Error::other(format!("pending comment: missing {key}")))
    };
    let number = |key: &str| {
        item.get(key)
            .and_then(Value::as_u64)
            .and_then(|line| u32::try_from(line).ok())
            .filter(|&line| line > 0)
            .ok_or_else(|| io::Error::other(format!("pending comment: missing {key}")))
    };

    Ok(Draft {
        path: text("path")?.to_owned(),
        start: (side_of(text("start_side")?)?, number("start_line")?),
        end: (side_of(text("side")?)?, number("line")?),
        body: text("body")?.to_owned(),
    })
}

pub fn side_of(name: &str) -> io::Result<Side> {
    match name {
        "LEFT" => Ok(Side::Left),
        "RIGHT" => Ok(Side::Right),
        other => Err(io::Error::other(format!("unknown side {other}"))),
    }
}

pub fn save_drafts(key: &str, drafts: &[Draft]) -> io::Result<()> {
    let Some(path) = drafts_path(key) else {
        return Err(io::Error::other("no state directory for pending comments"));
    };

    if drafts.is_empty() {
        return remove_file(&path);
    }

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    let temp = path.with_extension("tmp");
    let json = Value::Array(drafts.iter().map(draft_json).collect());

    fs::write(&temp, json.to_string())?;
    fs::rename(&temp, &path)
}

pub fn keep_unsent(text: &[u8]) -> io::Result<PathBuf> {
    let dir = state_dir()
        .ok_or_else(|| io::Error::other("no state directory"))?
        .join("unsent");

    fs::create_dir_all(&dir)?;

    let mut file = tempfile::Builder::new()
        .prefix("comment-")
        .suffix(".md")
        .tempfile_in(&dir)?;

    file.write_all(text)?;

    let (_, path) = file.keep()?;

    Ok(path)
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn draft_json(draft: &Draft) -> Value {
    json!({
        "path": draft.path,
        "start_side": side_name(draft.start.0),
        "start_line": draft.start.1,
        "side": side_name(draft.end.0),
        "line": draft.end.1,
        "body": draft.body,
    })
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Left => "LEFT",
        Side::Right => "RIGHT",
    }
}

pub fn review_payload(head: &str, event: ReviewEvent, body: &str, drafts: &[Draft]) -> String {
    assert!(!head.is_empty());

    let event = match event {
        ReviewEvent::Comment => "COMMENT",
        ReviewEvent::Approve => "APPROVE",
        ReviewEvent::RequestChanges => "REQUEST_CHANGES",
    };
    let comments: Vec<Value> = drafts.iter().map(comment_json).collect();

    json!({
        "commit_id": head,
        "event": event,
        "body": body,
        "comments": comments,
    })
    .to_string()
}

fn comment_json(draft: &Draft) -> Value {
    let mut comment = json!({
        "path": draft.path,
        "body": draft.body,
        "line": draft.end.1,
        "side": side_name(draft.end.0),
    });

    if draft.start != draft.end {
        comment["start_line"] = json!(draft.start.1);
        comment["start_side"] = json!(side_name(draft.start.0));
    }

    comment
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(body: &str) -> Draft {
        Draft {
            path: "src/x.rs".to_owned(),
            start: (Side::Left, 2),
            end: (Side::Right, 4),
            body: body.to_owned(),
        }
    }

    #[test]
    fn a_review_key_comes_from_the_pull_request_url() {
        assert_eq!(
            review_key("https://github.com/shvdx/rxb/pull/12").as_deref(),
            Some("github.com-shvdx-rxb-12")
        );
        assert_eq!(review_key("https://github.com/shvdx/rxb/issues/12"), None);
        assert_eq!(review_key("https://github.com/shvdx/rxb/pull/x"), None);
        assert_eq!(review_key("http://github.com/shvdx/rxb/pull/12"), None);
    }

    #[test]
    fn a_review_carries_its_comments_and_ranges_only_when_they_span() {
        let single = Draft {
            start: (Side::Right, 4),
            ..draft("one line")
        };
        let payload = review_payload(
            "abc123",
            ReviewEvent::RequestChanges,
            "fix",
            &[draft("range"), single],
        );
        let value: Value = serde_json::from_str(&payload).unwrap();
        let comments = value["comments"].as_array().unwrap();

        assert_eq!(value["commit_id"], "abc123");
        assert_eq!(value["event"], "REQUEST_CHANGES");
        assert_eq!(value["body"], "fix");
        assert_eq!(comments[0]["start_line"], 2);
        assert_eq!(comments[0]["start_side"], "LEFT");
        assert_eq!(
            (comments[0]["line"].clone(), comments[0]["side"].clone()),
            (json!(4), json!("RIGHT"))
        );
        assert_eq!(comments[1].get("start_line"), None);
        assert_eq!(comments[1]["body"], "one line");
    }

    #[test]
    fn drafts_survive_a_round_trip_through_json() {
        let drafts = vec![draft("first\nsecond"), draft("\"quoted\"")];
        let json = Value::Array(drafts.iter().map(draft_json).collect()).to_string();

        assert_eq!(parse_drafts(&json).unwrap(), drafts);
        assert!(parse_drafts("{}").is_err());
        assert!(parse_drafts(&json.replace("LEFT", "UP")).is_err());
        assert!(parse_drafts(&json.replace("\"line\":4", "\"line\":0")).is_err());
    }
}
