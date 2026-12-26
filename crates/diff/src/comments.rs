use std::{env, fs, io, path::PathBuf, sync::Arc};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Line, state_dir};

const FENCE_MIN: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub path: String,
    pub lines: Vec<Line>,
    pub body: String,
}

impl Comment {
    pub fn label(&self) -> String {
        let new = |line: &Line| match line {
            Line::Same { new, .. } | Line::Add { new, .. } => Some(*new),
            _ => None,
        };
        let old = |line: &Line| match line {
            Line::Del { old, .. } => Some(*old),
            _ => None,
        };

        let mut numbers: Vec<u32> = self.lines.iter().filter_map(new).collect();

        if numbers.is_empty() {
            numbers = self.lines.iter().filter_map(old).collect();
        }

        match (numbers.first(), numbers.last()) {
            (Some(first), Some(last)) if first == last => format!("{}:{first}", self.path),
            (Some(first), Some(last)) => format!("{}:{first}-{last}", self.path),
            _ => unreachable!("a comment has code lines"),
        }
    }
}

pub fn load() -> io::Result<Vec<Comment>> {
    let Some(path) = comments_path()? else {
        return Ok(Vec::new());
    };

    let read = match fs::read_to_string(&path) {
        Ok(json) => parse(&json),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err),
    };

    read.map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))
}

pub fn change(apply: impl FnOnce(&mut Vec<Comment>)) -> io::Result<Vec<Comment>> {
    let mut comments = load()?;

    apply(&mut comments);

    let path =
        comments_path()?.ok_or_else(|| io::Error::other("no state directory for comments"))?;

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }

    let temp = path.with_extension("tmp");
    let json = Value::Array(comments.iter().map(comment_json).collect());

    fs::write(&temp, json.to_string())?;
    fs::rename(&temp, &path)?;

    Ok(comments)
}

fn comments_path() -> io::Result<Option<PathBuf>> {
    let top = env::current_dir()?;
    let digest = Sha256::digest(top.as_os_str().as_encoded_bytes());
    let name: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();

    Ok(state_dir().map(|dir| dir.join("comments").join(format!("{name}.json"))))
}

fn comment_json(comment: &Comment) -> Value {
    let lines: Vec<Value> = comment.lines.iter().map(line_json).collect();

    json!({ "path": comment.path, "lines": lines, "body": comment.body })
}

fn line_json(line: &Line) -> Value {
    match line {
        Line::Same { old, new, line } => json!({ "old": old, "new": new, "text": **line }),
        Line::Add { new, line } => json!({ "new": new, "text": **line }),
        Line::Del { old, line } => json!({ "old": old, "text": **line }),
        _ => unreachable!("a comment has only code lines"),
    }
}

fn parse(json: &str) -> io::Result<Vec<Comment>> {
    let value: Value = serde_json::from_str(json).map_err(io::Error::other)?;

    value
        .as_array()
        .and_then(|items| items.iter().map(parse_comment).collect())
        .ok_or_else(|| io::Error::other("not a list of comments"))
}

fn parse_comment(item: &Value) -> Option<Comment> {
    let lines: Vec<Line> = item
        .get("lines")?
        .as_array()?
        .iter()
        .map(parse_line)
        .collect::<Option<_>>()?;

    (!lines.is_empty()).then_some(Comment {
        path: item.get("path")?.as_str()?.to_owned(),
        lines,
        body: item.get("body")?.as_str()?.to_owned(),
    })
}

fn parse_line(item: &Value) -> Option<Line> {
    let number = |key: &str| u32::try_from(item.get(key)?.as_u64()?).ok();
    let line: Arc<str> = item.get("text")?.as_str()?.into();

    match (number("old"), number("new")) {
        (Some(old), Some(new)) => Some(Line::Same { old, new, line }),
        (None, Some(new)) => Some(Line::Add { new, line }),
        (Some(old), None) => Some(Line::Del { old, line }),
        (None, None) => None,
    }
}

pub fn copied(comments: &[Comment]) -> String {
    let parts: Vec<String> = comments.iter().map(copied_one).collect();

    parts.join("\n")
}

fn copied_one(comment: &Comment) -> String {
    let code: Vec<String> = comment.lines.iter().filter_map(marked).collect();
    let code = code.join("\n");
    let fence = "`".repeat(FENCE_MIN.max(longest_ticks(&code) + 1));

    format!(
        "{}\n{fence}diff\n{code}\n{fence}\n{}\n",
        comment.label(),
        comment.body
    )
}

pub fn marked(line: &Line) -> Option<String> {
    let (mark, text) = match line {
        Line::Same { line, .. } => (' ', line),
        Line::Add { line, .. } => ('+', line),
        Line::Del { line, .. } => ('-', line),
        _ => return None,
    };

    Some(format!("{mark}{}", text.trim_end_matches('\r')))
}

fn longest_ticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(lines: Vec<Line>, body: &str) -> Comment {
        Comment {
            path: "src/x.rs".to_owned(),
            lines,
            body: body.to_owned(),
        }
    }

    fn same(old: u32, new: u32, line: &str) -> Line {
        Line::Same {
            old,
            new,
            line: line.into(),
        }
    }

    fn add(new: u32, line: &str) -> Line {
        Line::Add {
            new,
            line: line.into(),
        }
    }

    fn del(old: u32, line: &str) -> Line {
        Line::Del {
            old,
            line: line.into(),
        }
    }

    #[test]
    fn comments_are_copied_with_their_code() {
        let list = [
            comment(
                vec![same(1, 1, "keep"), del(2, "old\r"), add(2, "new\r")],
                "Why?",
            ),
            comment(vec![add(9, "\"````\"")], "Two\n\nparts"),
        ];

        assert_eq!(
            copied(&list),
            "src/x.rs:1-2\n```diff\n keep\n-old\n+new\n```\nWhy?\n\n\
             src/x.rs:9\n`````diff\n+\"````\"\n`````\nTwo\n\nparts\n"
        );
    }

    #[test]
    fn a_label_counts_new_lines_unless_all_are_removed() {
        assert_eq!(
            comment(vec![del(7, "a"), add(3, "b")], "x").label(),
            "src/x.rs:3"
        );
        assert_eq!(
            comment(vec![del(7, "a"), del(8, "b")], "x").label(),
            "src/x.rs:7-8"
        );
    }

    #[test]
    fn comments_come_back_as_they_were_saved() {
        let list = vec![comment(
            vec![same(1, 2, "é\t"), del(2, ""), add(3, "x\r")],
            "a\n\"b\"",
        )];
        let json = Value::Array(list.iter().map(comment_json).collect()).to_string();

        assert_eq!(parse(&json).unwrap(), list);

        for broken in [
            "",
            "{}",
            "[1]",
            r#"[{"path": "a", "lines": [], "body": "b"}]"#,
            r#"[{"path": "a", "lines": [{"text": "x"}], "body": "b"}]"#,
        ] {
            assert!(parse(broken).is_err(), "{broken}");
        }
    }
}
