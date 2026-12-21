use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::diff::state_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Draft {
    pub(super) path: String,
    pub(super) start: (Side, u32),
    pub(super) end: (Side, u32),
    pub(super) body: String,
}

pub(super) fn review_key(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let parts: Vec<&str> = rest.split('/').collect();

    let [host, owner, repo, "pull", number] = parts[..] else {
        return None;
    };

    number.parse::<u32>().ok()?;

    Some(format!("{host}-{owner}-{repo}-{number}"))
}

pub(super) fn load_drafts(key: &str) -> io::Result<Vec<Draft>> {
    let Some(path) = drafts_path(key) else {
        return Ok(Vec::new());
    };

    match fs::read_to_string(&path) {
        Ok(json) => parse_drafts(&json),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

pub(super) fn save_drafts(key: &str, drafts: &[Draft]) -> io::Result<()> {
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

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn drafts_path(key: &str) -> Option<PathBuf> {
    assert!(!key.contains('/'));

    Some(state_dir()?.join("reviews").join(format!("{key}.json")))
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

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Left => "LEFT",
        Side::Right => "RIGHT",
    }
}

fn side_of(name: &str) -> io::Result<Side> {
    match name {
        "LEFT" => Ok(Side::Left),
        "RIGHT" => Ok(Side::Right),
        other => Err(io::Error::other(format!(
            "pending comment: unknown side {other}"
        ))),
    }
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
    fn drafts_survive_a_round_trip_through_json() {
        let drafts = vec![draft("first\nsecond"), draft("\"quoted\"")];
        let json = Value::Array(drafts.iter().map(draft_json).collect()).to_string();

        assert_eq!(parse_drafts(&json).unwrap(), drafts);
        assert!(parse_drafts("{}").is_err());
        assert!(parse_drafts(&json.replace("LEFT", "UP")).is_err());
        assert!(parse_drafts(&json.replace("\"line\":4", "\"line\":0")).is_err());
    }
}
