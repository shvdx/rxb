use std::{fs, io, path::Path, process::Command};

use crate::{
    android::{
        avd::{self, STORAGE},
        sdk::property,
    },
    common::{
        device::{Device, Platform, State},
        prompt::{agrees, print},
    },
};

pub fn edit(device: &Device) -> io::Result<()> {
    assert!(device.platform == Platform::Android);
    assert!(device.state == State::Shutdown);

    let (name, id) = (&device.name, &device.udid);
    let before = avd::read_config(id)?;

    open_editor(&avd::config_path(id)?)?;
    let after = avd::read_config(id)?;

    let has_new_storage = property(&before, STORAGE) != property(&after, STORAGE);

    if has_new_storage && avd::has_data(id)? {
        change_storage(device, &before, &after)?;
    }

    if avd::read_config(id)? == before {
        return print(&format!("{name} stays as it was\n"));
    }

    avd::forget_used_config(id)?;

    print(&format!("{name} is changed, from its next start on\n"))
}

fn open_editor(path: &Path) -> io::Result<()> {
    let output = Command::new("git").args(["var", "GIT_EDITOR"]).output();
    let output = output.map_err(|err| io::Error::other(format!("could not run git: {err}")))?;
    let editor = String::from_utf8_lossy(&output.stdout).trim().to_owned();

    if editor.is_empty() {
        return Err(io::Error::other("git knows no editor, set one in $EDITOR"));
    }

    let status = Command::new("sh")
        .args(["-c", &format!("{editor} \"$1\""), "sh"])
        .arg(path)
        .status()?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{editor} failed, {status}")))
    }
}

fn change_storage(device: &Device, before: &str, after: &str) -> io::Result<()> {
    let name = &device.name;
    let question = format!(
        "The new storage only works if {name} is wiped, with its apps and data. Wipe it? [y/N] "
    );

    if agrees(&question).unwrap_or(false) {
        return avd::wipe(&device.udid);
    }

    let old = property(before, STORAGE);
    fs::write(avd::config_path(&device.udid)?, with_storage(after, old))
}

fn with_storage(config: &str, storage: Option<&str>) -> String {
    let mut storage = storage.map(|storage| format!("{STORAGE}={storage}\n"));
    let mut text = String::new();

    for line in config.lines() {
        match line.split_once('=') {
            Some((key, _)) if key.trim() == STORAGE => text.extend(storage.take()),
            _ => text.push_str(&format!("{line}\n")),
        }
    }

    text.extend(storage);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_storage_goes_back() {
        let config = "hw.ramSize=6144\ndisk.dataPartition.size = 12G\ntag.id=x\n";

        let without = "hw.ramSize=6144\ntag.id=x\n";

        assert_eq!(
            with_storage(config, Some("6G")),
            "hw.ramSize=6144\ndisk.dataPartition.size=6G\ntag.id=x\n"
        );
        assert_eq!(
            with_storage(without, Some("6G")),
            "hw.ramSize=6144\ntag.id=x\ndisk.dataPartition.size=6G\n"
        );
        assert_eq!(with_storage(config, None), without);
    }
}
