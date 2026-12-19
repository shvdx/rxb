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

pub fn diff() -> io::Result<()> {
    let patch = git::diff(path::Path::new("."), ["HEAD"])?;
    let lines = parse(&patch);

    view::run(lines)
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
