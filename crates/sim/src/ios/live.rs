use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

use crate::{
    common::{
        device::Device,
        screen::{
            errands::{Done, Errand},
            screenshot,
        },
        turn::Turn,
        typist::Clipboard,
    },
    ios::simctl::{output_of, simctl, simctl_command, start_error, xcrun_error},
};

const US_LANGUAGES: [&str; 6] = ["en", "en_US", "en_AU", "en_CA", "en_IN", "en_NZ"];
const EMOJI: &str = "emoji";

const ORIENTATION: &str = "com.apple.backboardd.unambiguousOrientation";

pub fn clipboard(udid: &str) -> Clipboard {
    assert!(!udid.is_empty());

    let udid = udid.to_owned();

    Arc::new(move |text| set_clipboard(&udid, text))
}

fn set_clipboard(udid: &str, text: &str) -> io::Result<()> {
    let mut child = simctl_command(&["pbcopy", udid])
        .env_remove("LC_ALL")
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
        Err(xcrun_error("simctl", &output))
    }
}

pub fn has_us_keys(udid: &str) -> bool {
    let read = |name| simctl(&["spawn", udid, "defaults", "read", "-g", name]);
    let keyboards = read("AppleKeyboards").or_else(|_| read("AppleLanguages"));

    keyboards.is_ok_and(|keyboards| are_us_keys(&String::from_utf8_lossy(&keyboards)))
}

fn are_us_keys(keyboards: &str) -> bool {
    let entries = keyboards.split('"').skip(1).step_by(2);
    let mut entries = entries.filter(|entry| !entry.starts_with(EMOJI)).peekable();

    entries.peek().is_some() && entries.all(is_us_keyboard)
}

fn is_us_keyboard(entry: &str) -> bool {
    let (language, layouts) = entry.split_once('@').unwrap_or((entry, ""));
    let mut layouts = layouts.split(';');

    match layouts.find_map(|layout| layout.strip_prefix("hw=")) {
        None | Some("Automatic") => US_LANGUAGES.contains(&&*language.replace('-', "_")),
        Some(layout) => layout == "US",
    }
}

pub fn run_errand(errand: Errand, device: &Device) -> io::Result<Done> {
    let udid = &device.udid;

    match errand {
        Errand::Screenshot => {
            let path = screenshot::free_path("Simulator", &device.name)?;
            save_screenshot(udid, &path)?;

            return Ok(Done::Saved(path));
        }
        Errand::Appearance => {
            switch_appearance(udid)?;

            return Ok(Done::Switched);
        }
        Errand::Rotation => rotate_right(udid)?,
        Errand::Direction => {}
    }

    turn(udid).map(Done::Turned)
}

fn save_screenshot(udid: &str, path: &Path) -> io::Result<()> {
    simctl(&["io", udid, "screenshot", &path.to_string_lossy()]).map(drop)
}

fn switch_appearance(udid: &str) -> io::Result<()> {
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

fn rotate_right(udid: &str) -> io::Result<()> {
    let mut command = Command::new("xcrun");
    command
        .args(["devicectl", "device", "orientation", "rotate", "right"])
        .args(["--quiet", "--timeout", "5", "--device", udid])
        .stdin(Stdio::null());

    output_of("devicectl", &mut command).map(drop)
}

fn turn(udid: &str) -> io::Result<Turn> {
    let output = simctl(&["spawn", udid, "notifyutil", "-g", ORIENTATION])?;

    parse_turn(&String::from_utf8_lossy(&output))
}

fn parse_turn(text: &str) -> io::Result<Turn> {
    let value = text.trim().strip_prefix(ORIENTATION).map(str::trim);

    match value.map(str::parse::<u32>) {
        Some(Ok(2)) => Ok(Turn::Down),
        Some(Ok(3)) => Ok(Turn::Left),
        Some(Ok(4)) => Ok(Turn::Right),
        Some(Ok(_)) => Ok(Turn::Upright),
        _ => Err(io::Error::other(format!("iOS says {}", text.trim()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_keyboards_have_us_keys() {
        for keyboards in [
            "(\n    \"en-IN\"\n)\n",
            "(\n \"en_US@sw=QWERTY;hw=Automatic\",\n \"emoji@sw=Emoji\"\n)\n",
            "(\n \"de_DE@sw=QWERTZ-German;hw=US\"\n)\n",
        ] {
            assert!(are_us_keys(keyboards), "{keyboards}");
        }

        for keyboards in [
            "",
            "(\n)\n",
            "(\n    \"en-GB\"\n)\n",
            "(\n \"de_DE@sw=QWERTZ-German;hw=German\",\n \"emoji@sw=Emoji\"\n)\n",
            "(\n \"en_US@sw=QWERTY;hw=Automatic\",\n \"fr_FR@hw=Automatic\"\n)\n",
        ] {
            assert!(!are_us_keys(keyboards), "{keyboards}");
        }
    }

    #[test]
    fn an_orientation_is_the_number_after_its_name() {
        let parsed = parse_turn("com.apple.backboardd.unambiguousOrientation 3\n");
        assert_eq!(parsed.unwrap(), Turn::Left);

        assert!(parse_turn("com.apple.backboardd.unambiguousOrientation").is_err());
        assert!(parse_turn("failed 3").is_err());
    }
}
