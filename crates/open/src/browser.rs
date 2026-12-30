use std::{
    env,
    io::{self, ErrorKind},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const SCHEMES: &[&str] = &["https://", "http://", "mailto:"];
const OPENER_WAIT_MAX: Duration = Duration::from_millis(500);

pub fn open(address: &str) -> io::Result<()> {
    let has_scheme = |scheme: &&str| {
        address
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };

    if !SCHEMES.iter().any(has_scheme) {
        return Err(io::Error::other("only web and mail addresses are opened"));
    }

    if env::var_os("SSH_CONNECTION").is_some_and(|value| !value.is_empty()) {
        return Err(io::Error::other(
            "the browser would open on the other computer",
        ));
    }

    let mut opener = opener();
    opener.arg(address);

    start(opener)
}

fn opener() -> Command {
    if cfg!(target_os = "macos") {
        return Command::new("open");
    }

    if cfg!(windows) {
        let mut opener = Command::new("rundll32");
        opener.arg("url.dll,FileProtocolHandler");

        return opener;
    }

    Command::new("xdg-open")
}

fn start(mut opener: Command) -> io::Result<()> {
    let program = opener.get_program().to_string_lossy().into_owned();
    let started = opener
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();

    let mut child = started.map_err(|err| match err.kind() {
        ErrorKind::NotFound => io::Error::other(format!("{program} was not found")),
        _ => err,
    })?;

    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(child.wait()));

    let Ok(ended) = receiver.recv_timeout(OPENER_WAIT_MAX) else {
        return Ok(());
    };

    let status = ended?;

    if status.success() || cfg!(windows) {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} failed, {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_programs_are_never_opened() {
        for address in ["/bin/sh", "file:///bin/sh", "-a Calculator", "", "https"] {
            assert!(open(address).is_err(), "{address}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_opener_that_fails_is_reported() {
        let sh = |script: &str| {
            let mut opener = Command::new("sh");
            opener.args(["-c", script]);

            start(opener).map_err(|err| err.to_string())
        };

        assert_eq!(sh("exit 0"), Ok(()));
        assert_eq!(sh("sleep 2; exit 3"), Ok(()));
        assert_eq!(sh("exit 3"), Err("sh failed, exit status: 3".to_owned()));

        let missing = start(Command::new("rxb-no-such-opener")).expect_err("no opener");
        assert_eq!(missing.to_string(), "rxb-no-such-opener was not found");
    }
}
