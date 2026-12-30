#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::{
    env,
    ffi::OsStr,
    io::{self, ErrorKind, Read, Write},
    path::Path,
    process::{Command, ExitStatus, Stdio},
    str,
};

const IDS_PER_CALL: usize = 200;

const PATCH_FLAGS: [&str; 6] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--full-index",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

pub fn up_to_top(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| cmd.args(["rev-parse", "--show-cdup"]))
}

pub fn diff<I, S>(root: &Path, args: I) -> io::Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git(root, &[0], |cmd| {
        cmd.args(["--literal-pathspecs", "diff"])
            .args(PATCH_FLAGS)
            .args(["--find-renames", "--submodule=short"])
            .args(args)
    })
}

pub fn unmerged(root: &Path) -> io::Result<Vec<String>> {
    names(root, &["diff", "--name-only", "--diff-filter=U", "-z"])
}

fn names(root: &Path, args: &[&str]) -> io::Result<Vec<String>> {
    let out = git(root, &[0], |cmd| cmd.args(args))?;

    Ok(out.split_terminator('\0').map(str::to_owned).collect())
}

pub fn changed(root: &Path) -> io::Result<Vec<String>> {
    names(root, &["diff", "--name-only", "--no-renames", "-z"])
}

pub fn untracked(root: &Path) -> io::Result<Vec<String>> {
    names(root, &["ls-files", "--others", "--exclude-standard", "-z"])
}

pub fn untracked_diff(root: &Path, path: &str) -> io::Result<String> {
    let patch = git(root, &[0, 1], |cmd| {
        cmd.arg("diff")
            .args(PATCH_FLAGS)
            .args(["--no-index", "--", "/dev/null"])
            .arg(path)
    })?;

    if patch.is_empty() {
        return Err(io::Error::other("git could not open it"));
    }

    Ok(patch)
}

pub fn log(root: &Path, rev: &str, limit: u32) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args([
            "log",
            "--no-color",
            "--no-show-signature",
            "--date-order",
            "--format=%H%x00%P%x00%an%x00%ar%x00%D%x00%s",
        ])
        .arg(format!("-n{limit}"))
        .arg(rev)
        .arg("--")
    })
}

pub fn show(root: &Path, sha: &str) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args([
            "show",
            "-s",
            "--no-color",
            "--no-show-signature",
            "--date=format:%a %d %b %Y %H:%M %z",
            "--format=%ad%x00%b",
        ])
        .arg(sha)
    })
}

pub fn branches(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args([
            "for-each-ref",
            "--format=%(HEAD)%00%(refname)",
            "refs/heads",
            "refs/remotes",
        ])
    })
}

pub fn refs(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args([
            "for-each-ref",
            "--format=%(HEAD)%(objectname)%(refname)",
            "refs/heads",
            "refs/remotes",
        ])
    })
}

pub fn stashes(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args(["stash", "list", "--format=%H%x00%P%x00%cr%x00%gs"])
    })
}

pub fn stash_ids(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| cmd.args(["stash", "list", "--format=%H"]))
}

pub fn indexed(root: &Path, paths: &[&str]) -> io::Result<Vec<String>> {
    let out = git(root, &[0], |cmd| {
        cmd.args(["--literal-pathspecs", "ls-files", "--cached", "-z", "--"])
            .args(paths)
    })?;

    Ok(out.split_terminator('\0').map(str::to_owned).collect())
}

pub fn committed(root: &Path, paths: &[&str]) -> io::Result<Vec<String>> {
    let out = git(root, &[0], |cmd| {
        cmd.args(["ls-tree", "-r", "-z", "--name-only", "HEAD", "--"])
            .args(paths)
    })?;

    Ok(out.split_terminator('\0').map(str::to_owned).collect())
}

pub fn drop_stash(root: &Path, number: usize) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args(["stash", "drop", "--quiet"])
            .arg(format!("stash@{{{number}}}"))
    })
}

pub fn remotes(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| cmd.arg("remote"))
}

pub fn remote_urls(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| cmd.args(["remote", "-v"]))
}

pub fn ahead_behind(root: &Path) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args(["rev-list", "--left-right", "--count", "@{upstream}...HEAD"])
    })
}

pub fn is_merging(root: &Path) -> bool {
    git(root, &[0], |cmd| {
        cmd.args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
    })
    .is_ok()
}

pub fn head_branch(root: &Path) -> io::Result<String> {
    git(root, &[0, 1], |cmd| {
        cmd.args(["symbolic-ref", "-q", "--short", "HEAD"])
    })
}

pub fn has_commits(root: &Path) -> io::Result<bool> {
    let sha = git(root, &[0, 1], |cmd| {
        cmd.args(["rev-parse", "-q", "--verify", "HEAD"])
    })?;

    Ok(!sha.is_empty())
}

pub fn stage(root: &Path, paths: &[&str]) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args(["--literal-pathspecs", "add", "--"]).args(paths)
    })
}

pub fn unstage(root: &Path, paths: &[&str]) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args(["--literal-pathspecs", "restore", "--staged", "--"])
            .args(paths)
    })
}

pub fn uncache(root: &Path, paths: &[&str]) -> io::Result<String> {
    git(root, &[0], |cmd| {
        cmd.args([
            "--literal-pathspecs",
            "rm",
            "--cached",
            "-r",
            "-f",
            "-q",
            "--",
        ])
        .args(paths)
    })
}

pub fn checkout_side(root: &Path, paths: &[&str], ours: bool) -> io::Result<String> {
    let side = if ours { "--ours" } else { "--theirs" };

    git(root, &[0], |cmd| {
        cmd.args(["--literal-pathspecs", "checkout", side, "--"])
            .args(paths)
    })
}

pub fn blob(root: &Path, id: &str) -> io::Result<Vec<u8>> {
    fed(root, "", |cmd| cmd.args(["cat-file", "blob", id]))
}

pub fn blob_sizes(root: &Path, ids: &[&str]) -> io::Result<Vec<Option<u64>>> {
    let mut sizes = Vec::with_capacity(ids.len());

    for part in ids.chunks(IDS_PER_CALL) {
        let mut asked = part.join("\n");
        asked.push('\n');

        let out = fed(root, &asked, |cmd| {
            cmd.args(["cat-file", "--batch-check=%(objectsize)"])
        })?;

        sizes.extend(cmd_output(&out).lines().map(|size| size.parse().ok()));
    }

    Ok(sizes)
}

pub fn apply_cached(root: &Path, patch: &str, reverse: bool) -> io::Result<()> {
    fed(root, patch, |cmd| {
        cmd.args(["apply", "--cached", "--recount", "--whitespace=nowarn"])
            .args(reverse.then_some("-R"))
            .arg("-")
    })
    .map(|_| ())
}

fn fed<F>(root: &Path, input: &str, modifier: F) -> io::Result<Vec<u8>>
where
    F: FnOnce(&mut Command) -> &mut Command,
{
    let mut child = modifier(&mut git_in(root))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(not_found)?;

    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(input.as_bytes())?;

    let out = child.wait_with_output()?;

    if out.status.success() {
        return Ok(out.stdout);
    }

    Err(io::Error::other(cmd_output(&out.stderr)))
}

pub fn sync<F>(root: &Path, args: &[&str], mut on_text: F) -> io::Result<ExitStatus>
where
    F: FnMut(&str),
{
    let (mut reader, writer) = io::pipe()?;
    let mut child = detach(&mut git_in(root))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .args(args)
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()
        .map_err(not_found)?;

    let mut chunk = [0u8; 4096];
    let mut pending: Vec<u8> = Vec::new();

    loop {
        let count = reader.read(&mut chunk)?;

        if count == 0 {
            break;
        }

        pending.extend_from_slice(&chunk[..count]);

        let cut = match str::from_utf8(&pending) {
            Ok(text) => text.len(),
            Err(err) if err.error_len().is_none() => err.valid_up_to(),
            Err(_) => pending.len(),
        };

        if cut > 0 {
            on_text(&String::from_utf8_lossy(&pending[..cut]));
            pending.drain(..cut);
        }
    }

    if !pending.is_empty() {
        on_text(&String::from_utf8_lossy(&pending));
    }

    child.wait()
}

pub fn shell(root: &Path, line: &str) -> io::Result<ExitStatus> {
    let program = env::var_os("SHELL").unwrap_or_else(|| "sh".into());
    let mut cmd = Command::new(program);

    cmd.current_dir(root).arg("-c").arg(line);

    attached(&mut cmd)
}

fn git<F>(root: &Path, ok: &[i32], modifier: F) -> io::Result<String>
where
    F: FnOnce(&mut Command) -> &mut Command,
{
    let out = modifier(&mut git_in(root))
        .stdin(Stdio::null())
        .output()
        .map_err(not_found)?;

    if out.status.code().is_some_and(|code| ok.contains(&code)) {
        return Ok(cmd_output(&out.stdout));
    }

    let stderr = cmd_output(&out.stderr);
    let stdout = cmd_output(&out.stdout);
    let message = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!("git: {}", out.status)
    };

    Err(io::Error::other(message))
}

fn git_in(root: &Path) -> Command {
    let mut cmd = Command::new("git");

    cmd.arg("-C")
        .arg(root)
        .env("GIT_PAGER", "cat")
        .env("LANGUAGE", "en");

    cmd
}

fn not_found(err: io::Error) -> io::Error {
    match err.kind() {
        ErrorKind::NotFound => io::Error::new(ErrorKind::NotFound, "git not found"),
        _ => err,
    }
}

fn cmd_output(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\n')
        .to_owned()
}

#[cfg(unix)]
fn attached(cmd: &mut Command) -> io::Result<ExitStatus> {
    let before = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
    let status = unsafe {
        cmd.pre_exec(|| {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            Ok(())
        })
    }
    .status();

    unsafe { libc::signal(libc::SIGINT, before) };

    status
}

#[cfg(not(unix))]
fn attached(cmd: &mut Command) -> io::Result<ExitStatus> {
    cmd.status()
}

#[cfg(unix)]
fn detach(cmd: &mut Command) -> &mut Command {
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    }
}

#[cfg(not(unix))]
fn detach(cmd: &mut Command) -> &mut Command {
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fs;

    #[test]
    fn a_repo_without_commits_unstages_by_uncaching() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let status = || git(root, &[0], |cmd| cmd.args(["status", "--porcelain"]));

        git(root, &[0], |cmd| cmd.args(["init", "-q", "-b", "first"])).expect("init");
        fs::write(root.join("a.txt"), "hi\n").expect("write");
        stage(root, &["a.txt"]).expect("stage");

        assert!(!has_commits(root).expect("rev-parse"));
        assert_eq!(head_branch(root).expect("symbolic-ref"), "first");
        assert_eq!(status().expect("status"), "A  a.txt");
        assert!(unstage(root, &["a.txt"]).is_err());

        uncache(root, &["a.txt"]).expect("uncache");

        assert_eq!(status().expect("status"), "?? a.txt");
        assert!(root.join("a.txt").exists());
    }

    #[test]
    fn stored_files_are_read_byte_by_byte() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let bytes = b"\x89PNG\r\n\0\xff\n\n";

        git(root, &[0], |cmd| cmd.args(["init", "-q"])).expect("init");
        fs::write(root.join("a.png"), bytes).expect("write");
        let id = git(root, &[0], |cmd| cmd.args(["hash-object", "-w", "a.png"])).expect("id");

        let unknown = "1".repeat(id.len());
        let asked: Vec<&str> = [id.as_str(), &unknown]
            .into_iter()
            .cycle()
            .take(IDS_PER_CALL * 2 + 1)
            .collect();
        let sizes = blob_sizes(root, &asked).expect("sizes");

        assert_eq!(sizes.len(), asked.len());
        assert_eq!(sizes[..2], [Some(bytes.len() as u64), None]);
        assert_eq!(sizes[IDS_PER_CALL * 2], sizes[0]);
        assert_eq!(blob_sizes(root, &[]).expect("none"), []);

        assert_eq!(blob(root, &id).expect("bytes"), bytes);
        assert!(blob(root, &unknown).is_err());
    }

    #[test]
    fn new_files_are_listed_by_their_real_names() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path();
        let sub = root.join("sub");

        git(root, &[0], |cmd| cmd.args(["init", "-q"])).expect("init");
        fs::create_dir(&sub).expect("folder");
        fs::write(root.join("é b.txt"), "hi\n").expect("write");

        assert_eq!(untracked(root).expect("ls-files"), ["é b.txt"]);
        assert_eq!(up_to_top(&sub).expect("rev-parse"), "../");
        assert_eq!(up_to_top(root).expect("rev-parse"), "");

        assert!(untracked_diff(root, "é b.txt").is_ok());
        assert!(untracked_diff(root, "gone.txt").is_err());
    }
}
