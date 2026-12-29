use std::{io, path::Path};

use crate::{Line, empty_tree, git, parse};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stash {
    pub sha: String,
    parents: Vec<String>,

    pub name: String,
    pub age: String,
}

impl Stash {
    pub fn short_age(&self) -> String {
        let mut words = self.age.split([' ', ',']);
        let count = words.next().unwrap_or_default();
        let unit = words.next().unwrap_or_default();

        let short = match unit {
            _ if unit.starts_with("month") => "mo",
            _ => unit.get(..1).unwrap_or_default(),
        };

        format!("{count}{short}")
    }
}

pub fn stashes(root: &Path) -> io::Result<Vec<Stash>> {
    Ok(git::stashes(root)?.lines().filter_map(parsed).collect())
}

fn parsed(line: &str) -> Option<Stash> {
    let mut fields = line.splitn(4, '\0').map(str::to_owned);
    let mut next = || fields.next();

    Some(Stash {
        sha: next()?,
        parents: next()?.split(' ').map(str::to_owned).collect(),

        age: next()?,
        name: shown_name(&next()?),
    })
}

/// parses: `On main: a name` and `WIP on main: 1234567 the last commit`
fn shown_name(subject: &str) -> String {
    if let Some((branch, rest)) = subject
        .strip_prefix("WIP on ")
        .and_then(|rest| rest.split_once(": "))
    {
        let commit = rest.split_once(' ').map_or(rest, |(_, title)| title);

        return format!("on {branch}: {commit}");
    }

    let named = subject
        .strip_prefix("On ")
        .and_then(|rest| rest.split_once(": "));

    named.map_or(subject, |(_, name)| name).to_owned()
}

pub fn stash_lines(root: &Path, stash: &Stash) -> io::Result<Vec<Line>> {
    let sha = stash.sha.as_str();
    let [base, _, new_files @ ..] = stash.parents.as_slice() else {
        return Err(io::Error::other("this is no stash"));
    };

    let mut lines = parse(&git::diff(root, [base.as_str(), sha])?);

    if let Some(new_files) = new_files.first() {
        let patch = git::diff(root, [empty_tree(sha), new_files.as_str()])?;

        lines.extend(parse(&patch));
    }

    Ok(lines)
}

#[cfg(test)]
pub mod tests {
    use std::{fs, process::Command};

    use tempfile::TempDir;

    use super::*;

    pub fn run(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=al", "-c", "user.email=al@b.c"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("git");

        assert!(out.status.success(), "{args:?}: {out:?}");

        String::from_utf8(out.stdout).expect("text")
    }

    pub fn repo() -> TempDir {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();

        run(root, &["init", "-q", "-b", "main"]);
        fs::write(root.join("a.txt"), "one\ntwo\n").expect("write");
        fs::write(root.join("b.txt"), "x\n").expect("write");
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "first: commit"]);

        dir
    }

    pub fn named(name: &str, age: &str) -> Stash {
        Stash {
            sha: format!("{name:0>40}"),
            parents: Vec::new(),
            name: name.to_owned(),
            age: age.to_owned(),
        }
    }

    #[test]
    fn stashes_have_a_name_and_a_short_age() {
        for (subject, name) in [
            ("On main: wip: text", "wip: text"),
            ("WIP on feat/x: 1234567 fix: cart", "on feat/x: fix: cart"),
            ("WIP on (no branch): 1234567 first", "on (no branch): first"),
            ("a stored one", "a stored one"),
        ] {
            assert_eq!(shown_name(subject), name);
        }

        for (age, short) in [
            ("2 hours ago", "2h"),
            ("26 seconds ago", "26s"),
            ("5 months ago", "5mo"),
            ("1 year, 2 months ago", "1y"),
            ("", ""),
        ] {
            assert_eq!(named("", age).short_age(), short);
        }
    }

    #[test]
    fn a_stash_shows_staged_changed_and_new_files() {
        let dir = repo();
        let root = dir.path();

        assert_eq!(stashes(root).expect("no stashes"), []);

        fs::write(root.join("a.txt"), "one\n2\n").expect("write");
        run(root, &["add", "a.txt"]);
        fs::write(root.join("b.txt"), "x\ny\n").expect("write");
        run(root, &["stash", "push", "-q", "-m", "tracked"]);

        fs::write(root.join("new.txt"), "hi\n").expect("write");
        run(root, &["stash", "push", "-q", "-u"]);

        let list = stashes(root).expect("stashes");
        let names: Vec<&str> = list.iter().map(|stash| stash.name.as_str()).collect();
        let files = |stash: &Stash| -> Vec<String> {
            stash_lines(root, stash)
                .expect("lines")
                .iter()
                .filter_map(|line| match line {
                    Line::File(path) => Some(path.to_string()),
                    _ => None,
                })
                .collect()
        };

        assert_eq!(names, ["on main: first: commit", "tracked"]);
        assert_eq!(files(&list[0]), ["new.txt"]);
        assert_eq!(files(&list[1]), ["a.txt", "b.txt"]);
    }
}
