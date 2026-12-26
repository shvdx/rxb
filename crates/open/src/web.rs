use std::{
    io::{self, Read},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const ADDRESS_LENGTH_MAX: usize = 4096;
const PICTURE_SIZE_MAX: usize = 20 * 1024 * 1024;
const ALL_SIZE_MAX: usize = 256 * 1024 * 1024;

const CURL_OPTIONS: &[&str] = &[
    "--disable",
    "--silent",
    "--show-error",
    "--fail",
    "--globoff",
    "--location",
    "--max-redirs",
    "5",
    "--proto",
    "=https",
    "--proto-redir",
    "=https",
    "--connect-timeout",
    "10",
    "--max-time",
    "30",
    "--url",
];

static FETCHED_SIZE: AtomicUsize = AtomicUsize::new(0);

pub fn is_address(source: &str) -> bool {
    let has_gap = source.contains(|letter: char| letter.is_whitespace() || letter.is_control());
    let host = source.strip_prefix("https://").unwrap_or_default();
    let has_host = host.starts_with(|letter: char| letter.is_alphanumeric());

    has_host && !has_gap && source.len() <= ADDRESS_LENGTH_MAX
}

pub fn fetch(address: &str) -> Result<Vec<u8>, String> {
    fetch_with("curl", address)
}

fn fetch_with(program: &str, address: &str) -> Result<Vec<u8>, String> {
    assert!(is_address(address));

    if FETCHED_SIZE.load(Ordering::Relaxed) > ALL_SIZE_MAX {
        let megabytes = ALL_SIZE_MAX / 1024 / 1024;
        return Err(format!("more than {megabytes} MB are loaded already"));
    }

    let mut curl = Command::new(program)
        .args(CURL_OPTIONS)
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => "curl is not installed".to_owned(),
            _ => err.to_string(),
        })?;

    let mut bytes = Vec::new();
    let read = match curl.stdout.take() {
        Some(out) => out
            .take(PICTURE_SIZE_MAX as u64 + 1)
            .read_to_end(&mut bytes),
        None => Ok(0),
    };

    if bytes.len() > PICTURE_SIZE_MAX {
        _ = curl.kill();
    }

    let ended = curl.wait_with_output().map_err(|err| err.to_string())?;
    read.map_err(|err| err.to_string())?;

    if bytes.len() > PICTURE_SIZE_MAX {
        let megabytes = PICTURE_SIZE_MAX / 1024 / 1024;
        return Err(format!("larger than {megabytes} MB"));
    }

    if !ended.status.success() {
        return Err(reason(&String::from_utf8_lossy(&ended.stderr)));
    }

    FETCHED_SIZE.fetch_add(bytes.len(), Ordering::Relaxed);

    Ok(bytes)
}

fn reason(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default();
    let text = line.split_once(") ").map_or(line, |(_, text)| text).trim();

    if text.is_empty() {
        "curl failed".to_owned()
    } else {
        text::printable(text, 0).into_owned()
    }
}

pub fn is_svg(bytes: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let start = start.trim_start_matches('\u{feff}').trim_start();

    start.starts_with('<') && start.contains("<svg")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_https_addresses_are_fetched() {
        assert!(is_address("https://a.b/c.png?d=[1]&e"));

        for source in [
            "http://a.b/c.png",
            "//a.b/c.png",
            "https://",
            "https://-o/x",
            "https://a.b/c d.png",
            "https://a.b/\u{1b}[31m",
            "file:///etc/hosts",
            "a.png",
        ] {
            assert!(!is_address(source), "{source}");
        }

        assert!(!is_address(&format!("https://{}", "a".repeat(5000))));
    }

    #[test]
    fn errors_say_what_curl_said() {
        let message = "curl: (22) The requested URL returned error: 404\nmore";

        assert_eq!(reason(message), "The requested URL returned error: 404");
        assert_eq!(reason("odd\u{1b}[31m"), "odd[31m");
        assert_eq!(reason(""), "curl failed");

        let gone = fetch_with("rxb-has-no-such-program", "https://a.b/c.png");
        assert_eq!(gone, Err("curl is not installed".to_owned()));
    }

    #[cfg(unix)]
    #[test]
    fn the_whole_answer_is_read_and_large_ones_are_refused() {
        use std::{fs, os::unix::fs::PermissionsExt};

        let folder = tempfile::tempdir().expect("a temporary folder");
        let fetched = |name: &str, script: &str| {
            let file = folder.path().join(name);
            fs::write(&file, format!("#!/bin/sh\n{script}\n")).expect("a written file");
            fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).expect("a program");

            fetch_with(&file.to_string_lossy(), "https://a.b/c.png")
        };

        let last = "for last; do :; done; printf %s \"$last\"";
        assert_eq!(fetched("a", last), Ok(b"https://a.b/c.png".to_vec()));

        let failed = "echo 'curl: (6) Could not resolve host: a.b' >&2; exit 6";
        assert_eq!(
            fetched("b", failed),
            Err("Could not resolve host: a.b".to_owned())
        );

        let endless = "exec cat /dev/zero";
        assert_eq!(fetched("c", endless), Err("larger than 20 MB".to_owned()));
    }

    #[test]
    fn svg_is_known_by_its_start() {
        assert!(is_svg(b"\n<?xml version='1.0'?>\n<svg xmlns='x'>"));
        assert!(!is_svg(b"<html><body>"));
        assert!(!is_svg(b"\x89PNG<svg"));
    }
}
