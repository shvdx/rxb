use std::{
    env,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use crate::{
    Side,
    common::device::{Device, output_within},
};

const ANSWER_WAIT_MAX: Duration = Duration::from_secs(20);

const PASSED_ON: [&str; 6] = [
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_USER_HOME",
    "ANDROID_EMULATOR_HOME",
    "ANDROID_AVD_HOME",
    "DEVELOPER_DIR",
];

const OPEN: &str = "\"$0\" sim open \"$1\" || \
    { printf 'enter closes this pane '; read -r _; }";

const GHOSTTY: &str = r#"
on run {place, side, shown}
    tell application "Ghostty"
        set options to new surface configuration
        set command of options to shown
        set pane to first terminal whose tty is place

        if side is "up" then
            split pane direction up with configuration options
        else if side is "down" then
            split pane direction down with configuration options
        else if side is "left" then
            split pane direction left with configuration options
        else
            split pane direction right with configuration options
        end if
    end tell
end run
"#;

enum Terminal {
    Rex { block: String },
    Ghostty { tty: String },
}

pub struct Split {
    side: Side,
    terminal: Terminal,
}

impl Split {
    pub fn new(side: Side) -> io::Result<Split> {
        let terminal = match text_in("REX_BLOCK") {
            Some(block) => Terminal::Rex { block },
            None if text_in("TERM_PROGRAM").as_deref() == Some("ghostty") => {
                Terminal::Ghostty { tty: own_tty()? }
            }
            None => {
                return Err(io::Error::other(
                    "--split works only in Rex and Ghostty, leave it out to use this pane",
                ));
            }
        };

        Ok(Split { side, terminal })
    }

    pub fn show(&self, device: &Device) -> io::Result<()> {
        let shown = open_command(&env::current_exe()?, &device.udid);

        let mut command = match &self.terminal {
            Terminal::Rex { block } => rex(block, self.side, &shown),
            Terminal::Ghostty { tty } => ghostty(tty, self.side, &shown),
        };

        let output = output_within(&mut command, ANSWER_WAIT_MAX)
            .map_err(|err| io::Error::other(format!("could not split the pane: {err}")))?;

        if output.status.success() {
            return Ok(());
        }

        let reason = String::from_utf8_lossy(&output.stderr);

        Err(io::Error::other(format!(
            "could not split the pane: {}",
            reason.trim()
        )))
    }
}

fn text_in(variable: &str) -> Option<String> {
    env::var(variable).ok().filter(|text| !text.is_empty())
}

fn own_tty() -> io::Result<String> {
    let output = Command::new("tty").stdin(Stdio::inherit()).output()?;
    let tty = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    if output.status.success() {
        Ok(tty)
    } else {
        Err(io::Error::other("--split needs a terminal"))
    }
}

fn open_command(program: &Path, id: &str) -> Vec<String> {
    let set = PASSED_ON
        .iter()
        .filter_map(|name| Some(format!("{name}={}", text_in(name)?)));

    let mut command = vec!["/usr/bin/env".to_owned()];
    command.extend(set);
    command.extend(["/bin/sh", "-c", OPEN].map(str::to_owned));
    command.extend([program.display().to_string(), id.to_owned()]);

    command
}

fn rex(block: &str, side: Side, shown: &[String]) -> Command {
    let program = text_in("REX_BIN_DIR").map(|folder| PathBuf::from(folder).join("rex"));
    let program = program.filter(|program| program.is_file());

    let place = match side {
        Side::Up => "above",
        Side::Down => "below",
        Side::Left => "left",
        Side::Right => "right",
    };
    let is_typed = io::stdout().is_terminal();

    let mut command = Command::new(program.unwrap_or_else(|| PathBuf::from("rex")));
    command
        .args(["split", "--block", block, "--split", place])
        .arg(format!("--focus={is_typed}"))
        .arg("--")
        .args(shown);

    command
}

fn ghostty(tty: &str, side: Side, shown: &[String]) -> Command {
    let side = match side {
        Side::Up => "up",
        Side::Down => "down",
        Side::Left => "left",
        Side::Right => "right",
    };
    let words: Vec<String> = shown.iter().map(|word| quoted(word)).collect();

    let mut command = Command::new("osascript");
    command
        .args(["-e", GHOSTTY, tty, side])
        .arg(words.join(" "));

    command
}

fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(command: &Command) -> Vec<String> {
        let words = command.get_args();

        words
            .map(|word| word.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_new_pane_opens_the_same_phone() {
        let shown = open_command(Path::new("/my tools/rxb"), "emulator-5554");

        assert_eq!(shown[0], "/usr/bin/env");
        assert_eq!(shown[shown.len() - 2..], ["/my tools/rxb", "emulator-5554"]);

        let rex = words(&rex("block:1", Side::Up, &shown));
        assert_eq!(
            rex[..5],
            ["split", "--block", "block:1", "--split", "above"]
        );
        assert!(rex.ends_with(&shown));
    }

    #[test]
    fn a_word_with_quotes_stays_one_word() {
        let shown = ["/it's here/rxb".to_owned(), "A-1".to_owned()];
        let words = words(&ghostty("/dev/ttys001", Side::Down, &shown));

        assert_eq!(
            words[2..],
            ["/dev/ttys001", "down", r"'/it'\''s here/rxb' 'A-1'"]
        );
    }

    #[test]
    fn the_pane_stays_after_an_error_only() {
        let run = |program: &str| {
            let output = Command::new("/bin/sh")
                .args(["-c", OPEN, program, "A-1"])
                .stdin(Stdio::null())
                .output()
                .unwrap();

            String::from_utf8(output.stdout).unwrap()
        };

        assert_eq!(run("true"), "");
        assert_eq!(run("false"), "enter closes this pane ");
    }
}
