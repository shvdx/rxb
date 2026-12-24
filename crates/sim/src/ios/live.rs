use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

use crate::{
    common::typist::Clipboard,
    ios::simctl::{simctl, simctl_error, start_error},
};

const ORIENTATION: &str = "com.apple.backboardd.unambiguousOrientation";

pub fn clipboard(udid: &str) -> Clipboard {
    assert!(!udid.is_empty());

    let udid = udid.to_owned();

    Arc::new(move |text| set_clipboard(&udid, text))
}

fn set_clipboard(udid: &str, text: &str) -> io::Result<()> {
    let mut child = Command::new("xcrun")
        .args(["simctl", "pbcopy", udid])
        .env("LC_CTYPE", "UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(start_error)?;

    let written = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(text.as_bytes()),
        None => Err(io::Error::other("simctl takes no text")),
    };
    let output = child.wait_with_output()?;

    if output.status.success() {
        written
    } else {
        Err(simctl_error(output.status, &output.stderr))
    }
}

pub fn save_screenshot(udid: &str, path: &Path) -> io::Result<()> {
    simctl(&["io", udid, "screenshot", &path.to_string_lossy()]).map(drop)
}

pub fn switch_appearance(udid: &str) -> io::Result<()> {
    let appearance = simctl(&["ui", udid, "appearance"])?;

    let next = match appearance.trim_ascii() {
        b"light" => "dark",
        b"dark" => "light",
        other => {
            let other = String::from_utf8_lossy(other);
            return Err(io::Error::other(format!("its appearance is {other}")));
        }
    };

    simctl(&["ui", udid, "appearance", next]).map(drop)
}

pub fn orientation(udid: &str) -> io::Result<u32> {
    let output = simctl(&["spawn", udid, "notifyutil", "-g", ORIENTATION])?;

    parse_orientation(&String::from_utf8_lossy(&output))
}

fn parse_orientation(text: &str) -> io::Result<u32> {
    let value = text.trim().strip_prefix(ORIENTATION).map(str::trim);

    match value.map(str::parse) {
        Some(Ok(value)) => Ok(value),
        _ => Err(io::Error::other(format!("iOS says {}", text.trim()))),
    }
}

pub fn rotate_right(udid: &str) -> io::Result<()> {
    let output = Command::new("xcrun")
        .args(["devicectl", "device", "orientation", "rotate", "right"])
        .args(["--quiet", "--timeout", "5", "--device", udid])
        .stdin(Stdio::null())
        .output()
        .map_err(start_error)?;

    if output.status.success() {
        Ok(())
    } else {
        Err(simctl_error(output.status, &output.stderr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_orientation_is_the_number_after_its_name() {
        let parsed = parse_orientation("com.apple.backboardd.unambiguousOrientation 3\n");
        assert_eq!(parsed.unwrap(), 3);

        assert!(parse_orientation("com.apple.backboardd.unambiguousOrientation").is_err());
        assert!(parse_orientation("failed 3").is_err());
    }
}
