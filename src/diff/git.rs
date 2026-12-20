use std::{
    ffi::OsStr,
    io::{self, Read},
    path::Path,
    process,
};

pub fn diff<I, S>(root: &Path, args: I) -> io::Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args([
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--find-renames",
            ])
            .args(args)
    })
}

pub fn unmerged(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["diff", "--name-only", "--diff-filter=U"])
    })
}

pub fn untracked(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["ls-files", "--others", "--exclude-standard"])
    })
}

pub fn untracked_diff(root: &Path, path: &str) -> io::Result<String> {
    git(&[0, 1], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--no-index",
                "--",
                "/dev/null",
            ])
            .arg(path)
    })
}

pub fn stage(root: &Path, paths: &[&str]) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["--literal-pathspecs", "add", "--"])
            .args(paths)
    })
}

pub fn checkout_side(root: &Path, paths: &[&str], ours: bool) -> io::Result<String> {
    let side = if ours { "--ours" } else { "--theirs" };

    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["--literal-pathspecs", "checkout", side, "--"])
            .args(paths)
    })
}

pub fn unstage(root: &Path, paths: &[&str]) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["--literal-pathspecs", "restore", "--staged", "--"])
            .args(paths)
    })
}

pub fn apply_cached(root: &Path, patch: &str, reverse: bool) -> io::Result<()> {
    use io::Write;

    let mut child = process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["apply", "--cached", "--recount", "--whitespace=nowarn"])
        .args(reverse.then_some("-R"))
        .arg("-")
        .env("GIT_PAGER", "cat")
        .stdin(process::Stdio::piped())
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped())
        .spawn()?;

    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(patch.as_bytes())?;

    let out = child.wait_with_output()?;

    if out.status.success() {
        return Ok(());
    }

    Err(io::Error::other(cmd_output(&out.stderr)))
}

pub fn log(root: &Path, rev: &str, limit: u32) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args([
                "log",
                "--no-color",
                "--date-order",
                "--format=%H%x00%P%x00%an%x00%ar%x00%D%x00%s",
            ])
            .arg(format!("-n{limit}"))
            .arg(rev)
            .arg("--")
    })
}

pub fn branches(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C").arg(root).args([
            "for-each-ref",
            "--format=%(HEAD)%00%(refname)",
            "refs/heads",
            "refs/remotes",
        ])
    })
}

pub fn containing(root: &Path, sha: &str) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["branch", "--contains", sha, "--format=%(refname:short)"])
    })
}

pub fn show(root: &Path, sha: &str) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args([
                "show",
                "-s",
                "--no-color",
                "--date=format:%a %d %b %Y %H:%M %z",
                "--format=%ad%x00%b",
            ])
            .arg(sha)
    })
}

pub fn remotes(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| cmd.arg("-C").arg(root).arg("remote"))
}

pub fn sync<F>(root: &Path, args: &[&str], mut on_text: F) -> io::Result<process::ExitStatus>
where
    F: FnMut(&str),
{
    let (mut reader, writer) = io::pipe()?;
    let mut child = detach(&mut process::Command::new("git"))
        .env("GIT_PAGER", "cat")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(process::Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()?;

    let mut buf = [0u8; 4096];
    let mut pending: Vec<u8> = Vec::new();

    loop {
        let count = reader.read(&mut buf)?;

        if count == 0 {
            break;
        }

        pending.extend_from_slice(&buf[..count]);

        let cut = match std::str::from_utf8(&pending) {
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

pub fn editor(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C").arg(root).args(["var", "GIT_EDITOR"])
    })
}

pub fn edit(root: &Path, editor: &str, path: &str) -> io::Result<process::ExitStatus> {
    let mut cmd = process::Command::new("sh");

    cmd.current_dir(root)
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("rxb-edit")
        .arg(path);
    attached(&mut cmd)
}

pub fn is_merging(root: &Path) -> bool {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["rev-parse", "-q", "--verify", "MERGE_HEAD"])
    })
    .is_ok()
}

pub fn shell(root: &Path, line: &str) -> io::Result<process::ExitStatus> {
    let program = std::env::var_os("SHELL").unwrap_or_else(|| "sh".into());
    let mut cmd = process::Command::new(program);

    cmd.current_dir(root).arg("-c").arg(line);
    attached(&mut cmd)
}

pub fn refs(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C").arg(root).args([
            "for-each-ref",
            "--format=%(HEAD)%(objectname)%(refname)",
            "refs/heads",
            "refs/remotes",
        ])
    })
}

pub fn ahead_behind(root: &Path) -> io::Result<String> {
    git(&[0], |cmd| {
        cmd.arg("-C")
            .arg(root)
            .args(["rev-list", "--left-right", "--count", "@{upstream}...HEAD"])
    })
}

#[cfg(unix)]
fn attached(cmd: &mut process::Command) -> io::Result<process::ExitStatus> {
    use std::os::unix::process::CommandExt;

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
fn attached(cmd: &mut process::Command) -> io::Result<process::ExitStatus> {
    cmd.status()
}

#[cfg(unix)]
fn detach(cmd: &mut process::Command) -> &mut process::Command {
    use std::os::unix::process::CommandExt;

    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    }
}

#[cfg(not(unix))]
fn detach(cmd: &mut process::Command) -> &mut process::Command {
    cmd
}

fn git<F>(ok: &[i32], modifier: F) -> io::Result<String>
where
    F: FnOnce(&mut process::Command) -> &mut process::Command,
{
    let cmd = modifier(&mut process::Command::new("git"))
        .env("GIT_PAGER", "cat")
        .stdin(process::Stdio::null())
        .output()?;

    if !cmd.status.code().is_some_and(|code| ok.contains(&code)) {
        let err = cmd_output(&cmd.stderr);
        let out = cmd_output(&cmd.stdout);

        let msg = if !err.is_empty() {
            err
        } else if !out.is_empty() {
            out
        } else {
            format!("git: {}", cmd.status)
        };

        return Err(io::Error::other(msg));
    }

    Ok(cmd_output(&cmd.stdout))
}

fn cmd_output(buf: &[u8]) -> String {
    String::from_utf8_lossy(buf)
        .trim_end_matches('\n')
        .to_owned()
}
