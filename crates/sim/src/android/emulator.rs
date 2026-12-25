use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use crate::{
    android::{
        avd, places,
        sdk::{Sdk, property},
    },
    common::{
        device::{Device, Platform, State},
        program::{answer_within, failure, output_within},
        units::MEBIBYTE,
    },
};

pub const ANSWER_WAIT_MAX: Duration = Duration::from_secs(10);
const STATE_WAIT_MAX: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq, Eq)]
pub struct Running {
    pub pid: String,
    pub avd: String,
    pub serial: String,
}

pub fn devices() -> io::Result<Vec<Device>> {
    let Some(sdk) = Sdk::find() else {
        return Ok(Vec::new());
    };

    let running = running()?;
    let mut devices = Vec::new();

    for path in files_in(&places::phones()?, "ini")? {
        devices.push(read_device(&path, &sdk, &running)?);
    }

    devices.sort_by(|a, b| (&b.runtime, &a.name).cmp(&(&a.runtime, &b.name)));

    Ok(devices)
}

pub fn running() -> io::Result<Vec<Running>> {
    let texts = running_texts()?;
    let running = texts.iter().map(|(pid, text)| parse_running(pid, text));

    Ok(running.flatten().collect())
}

pub fn running_texts() -> io::Result<Vec<(String, String)>> {
    let Some(folder) = places::running() else {
        return Ok(Vec::new());
    };

    let mut texts = Vec::new();

    for path in files_in(&folder, "ini")? {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();

        let Some(pid) = name.strip_prefix("pid_") else {
            continue;
        };

        if is_emulator(pid)? {
            match fs::read_to_string(&path) {
                Ok(text) => texts.push((pid.to_owned(), text)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(unreadable(&path, &err)),
            }
        }
    }

    Ok(texts)
}

fn files_in(folder: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(unreadable(folder, &err)),
    };

    let paths = entries.map(|entry| entry.map(|entry| entry.path()));
    let mut paths = paths.collect::<io::Result<Vec<PathBuf>>>()?;
    paths.retain(|path| path.extension().is_some_and(|found| found == extension));

    Ok(paths)
}

pub fn is_emulator(pid: &str) -> io::Result<bool> {
    let mut command = Command::new("ps");
    let output = output_within(command.args(["-o", "comm=", "-p", pid]), ANSWER_WAIT_MAX)?;

    if output.stderr.is_empty() {
        Ok(String::from_utf8_lossy(&output.stdout).contains("qemu-system"))
    } else {
        Err(failure("ps", output.status, &output.stderr))
    }
}

pub fn parse_running(pid: &str, text: &str) -> Option<Running> {
    let port: u16 = property(text, "port.serial")?.parse().ok()?;

    Some(Running {
        pid: pid.to_owned(),
        avd: property(text, "avd.id")?.to_owned(),
        serial: format!("emulator-{port}"),
    })
}

fn read_device(pointer: &Path, sdk: &Sdk, running: &[Running]) -> io::Result<Device> {
    let avd = pointer.file_stem().unwrap_or_default().to_string_lossy();
    let folder = avd::folder_of(pointer)?;

    let config = match fs::read_to_string(folder.join(avd::CONFIG)) {
        Ok(config) => config,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(unreadable(&folder, &err)),
    };

    let image = property(&config, "image.sysdir.1").unwrap_or_default();
    let name = property(&config, "avd.ini.displayname").filter(|name| !name.is_empty());
    let started = running.iter().find(|running| running.avd == avd);

    let (udid, state) = match started {
        Some(running) if is_booted(sdk, &running.serial)? => (&*running.serial, State::Booted),
        Some(running) => (&*running.serial, State::Booting),
        None => (&*avd, State::Shutdown),
    };

    let used = fs::read_to_string(folder.join(avd::USED_CONFIG)).unwrap_or_default();
    let value = |name| {
        let value = property(&used, name).or(property(&config, name))?;

        Some(value.to_owned())
    };

    Ok(Device {
        platform: Platform::Android,
        udid: udid.to_owned(),
        alias: Some(avd.clone().into_owned()),
        name: name.unwrap_or(&avd).to_owned(),
        runtime: sdk.runtime(image),

        state,
        is_available: !image.is_empty() && sdk.has_image(image),
        size: avd::size_of(&folder).ok(),
        storage: value(avd::STORAGE).and_then(|size| avd::bytes_in(&size, 1)),
        ram: value(avd::RAM).and_then(|size| avd::bytes_in(&size, MEBIBYTE)),
    })
}

pub fn is_booted(sdk: &Sdk, serial: &str) -> io::Result<bool> {
    let mut command = adb_command(sdk, serial, &["shell", "getprop", "sys.boot_completed"]);

    match output_within(&mut command, STATE_WAIT_MAX) {
        Ok(output) => Ok(output.stdout.trim_ascii() == b"1"),
        Err(err) if err.kind() == io::ErrorKind::TimedOut => Ok(false),
        Err(err) => Err(err),
    }
}

pub fn adb(sdk: &Sdk, serial: &str, args: &[&str]) -> io::Result<String> {
    answer_within(&mut adb_command(sdk, serial, args), ANSWER_WAIT_MAX)
}

pub fn adb_command(sdk: &Sdk, serial: &str, args: &[&str]) -> Command {
    let mut command = Command::new(sdk.adb());
    command.args(["-s", serial]).args(args);

    command
}

pub fn unreadable(path: &Path, err: &io::Error) -> io::Error {
    io::Error::other(format!("could not read {}: {err}", path.display()))
}

pub fn sdk() -> io::Result<Sdk> {
    if let Some(sdk) = Sdk::find() {
        return Ok(sdk);
    }

    Sdk::find_or_new()?.check_can_install()?;

    Err(io::Error::other(
        "the Android emulator is not installed, get it with: rxb sim setup android",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_emulator_is_read_from_its_file() {
        let text = "port.serial=5556\nport.adb=5557\navd.name=Pixel 9\navd.id=pixel_9\n";

        assert_eq!(
            parse_running("42", text),
            Some(Running {
                pid: "42".to_owned(),
                avd: "pixel_9".to_owned(),
                serial: "emulator-5556".to_owned(),
            })
        );
        assert_eq!(parse_running("42", "port.serial=5556\n"), None);
        assert_eq!(parse_running("42", "port.serial=x\navd.id=pixel_9\n"), None);
    }
}
