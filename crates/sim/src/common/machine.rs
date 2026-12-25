use std::{fs, io, path::Path, process::Command, time::Duration};

use crate::common::program::answer_within;

const ANSWER_WAIT_MAX: Duration = Duration::from_secs(10);
const LINUX_MEMORY: &str = "/proc/meminfo";

pub fn free_bytes(folder: &Path) -> io::Result<u64> {
    let mut folders = folder.ancestors();
    let existing = folders.find(|folder| folder.exists()).unwrap_or(folder);

    let mut command = Command::new("df");
    command.args(["-k", "-P"]).arg(existing);

    let text = answer_within(&mut command, ANSWER_WAIT_MAX)
        .map_err(|err| io::Error::other(format!("could not read the free disk space: {err}")))?;

    free_in(&text)
        .ok_or_else(|| io::Error::other(format!("could not read the free disk space in: {text}")))
}

fn free_in(text: &str) -> Option<u64> {
    let words: Vec<&str> = text.lines().nth(1)?.split_whitespace().collect();
    let used_part = words.iter().position(|word| is_percentage(word))?;
    let free_kb: u64 = words.get(used_part.checked_sub(1)?)?.parse().ok()?;

    free_kb.checked_mul(1024)
}

fn is_percentage(word: &str) -> bool {
    word.strip_suffix('%')
        .is_some_and(|number| number.parse::<u32>().is_ok())
}

pub fn ram_bytes() -> io::Result<u64> {
    let ram = if cfg!(target_os = "macos") {
        let mut command = Command::new("sysctl");
        let text = answer_within(command.args(["-n", "hw.memsize"]), ANSWER_WAIT_MAX)?;

        text.trim().parse().ok()
    } else {
        linux_ram_in(&fs::read_to_string(LINUX_MEMORY)?)
    };

    ram.ok_or_else(|| io::Error::other("could not read how much RAM there is"))
}

fn linux_ram_in(text: &str) -> Option<u64> {
    let total = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?;
    let ram_kb: u64 = total.trim().strip_suffix("kB")?.trim().parse().ok()?;

    ram_kb.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_free_space_is_read_with_any_disk_name() {
        let table =
            |row: &str| format!("Filesystem 1024-blocks Used Available Capacity Mounted\n{row}\n");

        for row in [
            "/dev/disk3s1 482797652 409148704 43625676 91% /System/Volumes/Data",
            "map my home  482797652 409148704 43625676 91% /Volumes/100% mine",
        ] {
            assert_eq!(free_in(&table(row)), Some(43_625_676 * 1024));
        }

        for wrong in ["", "one line", "a\nb c", "a\n91% /"] {
            assert_eq!(free_in(wrong), None);
        }
    }

    #[test]
    fn linux_says_its_ram_in_kilobytes() {
        let text = "MemTotal:       16303428 kB\nMemFree:          203428 kB\n";

        assert_eq!(linux_ram_in(text), Some(16_303_428 * 1024));
        assert_eq!(linux_ram_in("MemFree: 1 kB\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_is_not_there_yet_has_the_space_of_its_parent() {
        let folder = std::env::temp_dir().join("rxb-no/such/folder");

        assert!(free_bytes(&folder).unwrap() > 0);
        assert!(ram_bytes().unwrap() > 0);
    }
}
