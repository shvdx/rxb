use std::{
    env,
    io::{self, Write},
    process::{Command, Stdio},
};

const BASE64_DIGITS: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn copy(text: &str, what: &str) -> io::Result<String> {
    let mut out = io::stdout();

    write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    out.flush()?;

    let is_kept = clipboard_tool().is_some_and(|tool| feed(tool, text).is_ok());

    Ok(if is_kept {
        format!("copied {what}")
    } else {
        format!("copied {what}, if your terminal allows it")
    })
}

fn clipboard_tool() -> Option<Command> {
    let is_set = |name: &str| env::var_os(name).is_some_and(|value| !value.is_empty());

    if is_set("SSH_CONNECTION") {
        return None;
    }

    if cfg!(target_os = "macos") {
        let mut tool = Command::new("pbcopy");

        tool.env("LC_CTYPE", "UTF-8");

        return Some(tool);
    }

    if is_set("WAYLAND_DISPLAY") {
        return Some(Command::new("wl-copy"));
    }

    is_set("DISPLAY").then(|| {
        let mut tool = Command::new("xclip");

        tool.args(["-selection", "clipboard"]);

        tool
    })
}

fn feed(mut tool: Command, text: &str) -> io::Result<()> {
    let mut child = tool
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(text.as_bytes());
    let status = child.wait()?;

    if !status.success() {
        return Err(io::Error::other(status.to_string()));
    }

    written
}

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);

    for chunk in bytes.chunks(3) {
        let byte = |k: usize| chunk.get(k).copied().unwrap_or(0) as u32;
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);

        for k in 0..4 {
            if k <= chunk.len() {
                out.push(BASE64_DIGITS[(bits >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }

    assert_eq!(out.len(), bytes.len().div_ceil(3) * 4);

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads_to_whole_quads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }
}
