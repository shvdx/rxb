use std::{io, path, sync::Arc};

use crate::diff::Line::Note;

mod git;
mod myers;
mod palette;
mod syntax;
mod tree;
mod view;

#[derive(Debug)]
pub enum Line {
    File(Arc<str>),
    Hunk(Arc<str>),
    Same { old: u32, new: u32, line: Arc<str> },
    Add { new: u32, line: Arc<str> },
    Del { old: u32, line: Arc<str> },
    Note(Arc<str>),
}

#[derive(Debug)]
pub struct Commit {
    sha: String,
    parent: Option<String>,
    author: String,
    age: String,
    subject: String,
}

pub fn diff() -> io::Result<()> {
    let root = path::Path::new(".");
    let patch = git::diff(root, ["HEAD"])?;
    let lines = parse(&patch);
    let commits = parse_log(&git::log(root, 500)?);

    view::run(lines, commits)
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

fn commit_lines(commit: &Commit) -> io::Result<Vec<Line>> {
    let parent = commit.parent.as_deref().unwrap_or(EMPTY_TREE);
    let patch = git::diff(path::Path::new("."), [parent, commit.sha.as_str()])?;

    Ok(parse(&patch))
}

fn parse_log(log: &str) -> Vec<Commit> {
    log.lines()
        .filter_map(|row| {
            let mut fields = row.splitn(5, '\0');

            Some(Commit {
                sha: fields.next()?.to_owned(),
                parent: fields
                    .next()?
                    .split(' ')
                    .next()
                    .filter(|p| !p.is_empty())
                    .map(Into::into),
                author: fields.next()?.to_owned(),
                age: fields.next()?.to_owned(),
                subject: fields.next()?.to_owned(),
            })
        })
        .collect()
}

fn parse(patch: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut in_hunk = false;
    let (mut old, mut new) = (0u32, 0u32);

    for text in patch.lines() {
        if let Some(names) = text.strip_prefix("diff --git ") {
            in_hunk = false;

            let path = names.rsplit_once(" b/").map_or(names, |(_, b)| b);
            out.push(Line::File(path.into()));

            continue;
        }

        if let Some((o, n)) = hunk_start(text) {
            in_hunk = true;
            (old, new) = (o, n);

            out.push(Line::Hunk(text.into()));
            continue;
        }

        if !in_hunk {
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
            Some(b'\\') => out.push(Note(text.into())),
            _ => {}
        }
    }

    out
}

/// parses: `@@ -9,7 +9,7 @@ description.workspace = true`
fn hunk_start(text: &str) -> Option<(u32, u32)> {
    let ranges = text.strip_prefix("@@ -")?.split(" @@").next()?;
    let (old, new) = ranges.split_once(" +")?;

    let start = |r: &str| -> Option<u32> { r.split(',').next()?.parse().ok() };
    Some((start(old)?, start(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_keeps_first_parent_and_whole_subject() {
        let log = "a1\0p1 p2\0Ann\02 days ago\0merge: x \0 y\nb2\0\0Bo\01 year ago\0init\nbroken";
        let commits = parse_log(log);

        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].parent.as_deref(), Some("p1"));
        assert_eq!(commits[0].subject, "merge: x \0 y");
        assert_eq!(commits[1].parent, None);
        assert_eq!(commits[1].author, "Bo");
    }
}
