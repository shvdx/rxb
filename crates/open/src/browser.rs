use std::{
    env, io,
    process::{Command, Stdio},
    thread,
};

const SCHEMES: &[&str] = &["https://", "http://", "mailto:"];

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

    let mut child = opener()
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    thread::spawn(move || child.wait());

    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_programs_are_never_opened() {
        for address in ["/bin/sh", "file:///bin/sh", "-a Calculator", "", "https"] {
            assert!(open(address).is_err(), "{address}");
        }
    }
}
