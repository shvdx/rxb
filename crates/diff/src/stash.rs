use std::{io, path::Path, process::ExitStatus};

use crate::{Job, Line, empty_tree, git, parse, running};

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

fn number_of(root: &Path, sha: &str) -> io::Result<usize> {
    git::stash_ids(root)?
        .lines()
        .position(|id| id == sha)
        .ok_or_else(|| io::Error::other("this stash is gone, r reloads"))
}

pub fn take_back(root: &'static Path, stash: &Stash, keeps_it: bool) -> Job {
    let sha = stash.sha.clone();
    let verb = if keeps_it { "apply" } else { "pop" };
    let done = if keeps_it {
        "changes are back, the stash stays"
    } else {
        "changes are back"
    };

    running(
        "taking the stash back",
        done,
        format!("git stash {verb}"),
        move |on_text| taken(root, &sha, verb, on_text),
    )
}

fn taken(
    root: &Path,
    sha: &str,
    verb: &str,
    on_text: &mut dyn FnMut(&str),
) -> io::Result<ExitStatus> {
    let number = format!("stash@{{{}}}", number_of(root, sha)?);
    let mut text = String::new();
    let mut status = git::sync(
        root,
        &["stash", verb, "--quiet", "--index", &number],
        |chunk| text.push_str(chunk),
    )?;

    if !status.success() && text.contains("without --index") {
        text.clear();
        status = git::sync(root, &["stash", verb, "--quiet", &number], |chunk| {
            text.push_str(chunk)
        })?;
    }

    if !status.success() {
        let conflicts = git::unmerged(root)?;

        if !conflicts.is_empty() {
            on_text(&format!(
                "conflicts, the stash is kept:\n  {}\n\n",
                conflicts.join("\n  ")
            ));
        }
    }

    on_text(&text);

    Ok(status)
}

pub fn delete(root: &Path, stash: &Stash) -> io::Result<()> {
    git::drop_stash(root, number_of(root, &stash.sha)?).map(|_| ())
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
    fn status(root: &Path) -> Vec<String> {
        let out = run(root, &["status", "--porcelain"]);

        out.lines().map(str::to_owned).collect()
    }

    fn take(root: &Path, stash: &Stash, verb: &str) -> (bool, String) {
        let mut text = String::new();
        let mut on_text = |chunk: &str| text.push_str(chunk);
        let status = taken(root, &stash.sha, verb, &mut on_text).expect("git ran");

        (status.success(), text)
    }

    #[test]
    fn taking_back_keeps_what_was_staged() {
        let dir = repo();
        let root = dir.path();

        fs::write(root.join("a.txt"), "one\n2\n").expect("write");
        run(root, &["add", "a.txt"]);
        fs::write(root.join("b.txt"), "x\ny\n").expect("write");
        fs::write(root.join("new.txt"), "hi\n").expect("write");

        let before = status(root);
        run(root, &["stash", "push", "-q", "-u"]);
        let list = stashes(root).expect("stashes");

        assert_eq!(take(root, &list[0], "apply"), (true, String::new()));
        assert_eq!(status(root), before);
        assert_eq!(stashes(root).expect("stashes").len(), 1);

        run(root, &["reset", "-q", "--hard"]);
        run(root, &["clean", "-qf"]);

        assert_eq!(take(root, &list[0], "pop"), (true, String::new()));
        assert_eq!(status(root), before);
        assert_eq!(stashes(root).expect("stashes"), []);
    }

    #[test]
    fn a_conflict_keeps_the_stash_and_names_the_files() {
        let dir = repo();
        let root = dir.path();

        for is_staged in [true, false] {
            fs::write(root.join("a.txt"), "stashed\n").expect("write");

            if is_staged {
                run(root, &["add", "a.txt"]);
            }

            run(root, &["stash", "push", "-q"]);
            fs::write(root.join("a.txt"), format!("other {is_staged}\n")).expect("write");
            run(root, &["commit", "-qam", "other"]);

            let list = stashes(root).expect("stashes");
            let (is_ok, text) = take(root, &list[0], "pop");

            assert!(!is_ok);
            assert!(
                text.starts_with("conflicts, the stash is kept:\n  a.txt\n"),
                "{text}"
            );
            assert_eq!(status(root), ["UU a.txt"]);
            assert_eq!(stashes(root).expect("stashes"), list);

            run(root, &["reset", "-q", "--hard"]);
        }
    }

    #[test]
    fn a_stash_is_found_by_its_id_when_the_numbers_moved() {
        let dir = repo();
        let root = dir.path();
        let push = |name: &str| {
            fs::write(root.join("a.txt"), name).expect("write");
            run(root, &["stash", "push", "-q", "-m", name]);
        };

        push("first");
        push("second");

        let list = stashes(root).expect("stashes");

        push("third");
        delete(root, &list[1]).expect("deleted");

        let left = stashes(root).expect("stashes");
        let names: Vec<&str> = left.iter().map(|stash| stash.name.as_str()).collect();

        assert_eq!(names, ["third", "second"]);

        let gone = delete(root, &list[1]).expect_err("gone");

        assert!(gone.to_string().starts_with("this stash is gone"));
        assert!(taken(root, &list[1].sha, "pop", &mut |_| ()).is_err());
    }
}
