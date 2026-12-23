use std::{
    io,
    process::{Command, ExitStatus, Stdio},
};

use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub enum State {
    Shutdown,
    Booting,
    Booted,
    ShuttingDown,
    Other(String),
}

impl State {
    fn of(name: &str) -> State {
        match name {
            "Shutdown" => State::Shutdown,
            "Booting" => State::Booting,
            "Booted" => State::Booted,
            "Shutting Down" => State::ShuttingDown,
            _ => State::Other(name.to_lowercase()),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            State::Shutdown => "shut down",
            State::Booting => "booting",
            State::Booted => "booted",
            State::ShuttingDown => "shutting down",
            State::Other(name) => name,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Device {
    pub udid: String,
    pub name: String,
    pub runtime: String,

    pub state: State,
    pub is_available: bool,
}

pub fn devices() -> io::Result<Vec<Device>> {
    parse_devices(&simctl(&["list", "devices", "--json"])?)
}

pub fn runtimes() -> io::Result<Vec<String>> {
    parse_runtimes(&simctl(&["list", "runtimes", "available", "--json"])?)
}

pub fn boot(device: &Device) -> io::Result<()> {
    act("boot", device)
}

pub fn shut_down(device: &Device) -> io::Result<()> {
    act("shutdown", device)
}

fn act(command: &str, device: &Device) -> io::Result<()> {
    assert!(!device.udid.is_empty());
    assert!(device.is_available);

    match simctl(&[command, &device.udid]) {
        Ok(_) => Ok(()),
        Err(err) => Err(io::Error::other(format!("{}: {err}", device.name))),
    }
}

fn simctl(args: &[&str]) -> io::Result<Vec<u8>> {
    let output = Command::new("xcrun")
        .arg("simctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(start_error)?;

    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(simctl_error(output.status, &output.stderr))
    }
}

fn start_error(err: io::Error) -> io::Error {
    match err.kind() {
        io::ErrorKind::NotFound => io::Error::other("xcrun not found, this needs a Mac with Xcode"),
        _ => io::Error::other(format!("could not run xcrun: {err}")),
    }
}

fn simctl_error(status: ExitStatus, stderr: &[u8]) -> io::Error {
    let stderr = String::from_utf8_lossy(stderr);

    if stderr.trim().is_empty() {
        io::Error::other(format!("simctl failed without a reason, {status}"))
    } else {
        io::Error::other(stderr.trim().to_owned())
    }
}

fn parse_devices(json: &[u8]) -> io::Result<Vec<Device>> {
    let list = parse_list(json)?;

    let Some(runtimes) = list["devices"].as_object() else {
        return Err(list_error("it has no devices"));
    };

    let mut devices = Vec::new();

    for (runtime, entries) in runtimes {
        let Some(entries) = entries.as_array() else {
            return Err(list_error(&format!("{runtime} is not a list")));
        };

        for entry in entries {
            devices.push(Device {
                udid: text_field(entry, "udid")?.to_owned(),
                name: text_field(entry, "name")?.to_owned(),
                runtime: runtime_name(runtime),

                state: State::of(text_field(entry, "state")?),
                is_available: bool_field(entry, "isAvailable")?,
            });
        }
    }

    Ok(devices)
}

fn parse_runtimes(json: &[u8]) -> io::Result<Vec<String>> {
    let list = parse_list(json)?;

    let Some(runtimes) = list["runtimes"].as_array() else {
        return Err(list_error("it has no runtimes"));
    };

    runtimes
        .iter()
        .map(|runtime| Ok(runtime_name(text_field(runtime, "identifier")?)))
        .collect()
}

fn parse_list(json: &[u8]) -> io::Result<Value> {
    serde_json::from_slice(json).map_err(|err| list_error(&err.to_string()))
}

fn list_error(reason: &str) -> io::Error {
    io::Error::other(format!("could not read simctl's list: {reason}"))
}

fn text_field<'a>(entry: &'a Value, name: &str) -> io::Result<&'a str> {
    entry[name]
        .as_str()
        .ok_or_else(|| list_error(&format!("an entry has no {name}")))
}

fn bool_field(entry: &Value, name: &str) -> io::Result<bool> {
    entry[name]
        .as_bool()
        .ok_or_else(|| list_error(&format!("an entry has no {name}")))
}

fn runtime_name(id: &str) -> String {
    let name = id.rsplit('.').next().unwrap_or(id);

    match name.split_once('-') {
        Some((system, version)) => format!("{system} {}", version.replace('-', ".")),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_read_in_simctls_order() {
        let json = br#"{"devices": {
            "com.apple.CoreSimulator.SimRuntime.watchOS-11-0": [],
            "com.apple.CoreSimulator.SimRuntime.iOS-18-5": [
                {"udid": "B", "name": "iPhone 16", "state": "Booted", "isAvailable": true}
            ],
            "com.apple.CoreSimulator.SimRuntime.iOS-9-3": [
                {"udid": "A", "name": "iPhone 6", "state": "Creating", "isAvailable": false}
            ]
        }}"#;

        let devices = parse_devices(json).unwrap();

        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].runtime, "iOS 18.5");
        assert_eq!(devices[0].state, State::Booted);
        assert!(devices[0].is_available);
        assert_eq!(devices[1].runtime, "iOS 9.3");
        assert_eq!(devices[1].state, State::Other("creating".to_owned()));
        assert!(!devices[1].is_available);
    }

    #[test]
    fn an_unreadable_list_is_an_error_and_not_an_empty_one() {
        let no_state = r#"{"devices": {"iOS-18-5": [{"udid": "A", "name": "iPhone"}]}}"#;

        for json in ["", "{}", r#"{"devices": {"iOS-18-5": {}}}"#, no_state] {
            let err = parse_devices(json.as_bytes()).unwrap_err().to_string();
            assert!(err.starts_with("could not read simctl's list: "));
        }

        assert!(parse_runtimes(b"{}").is_err());
        assert_eq!(parse_devices(br#"{"devices": {}}"#).unwrap(), []);
    }
}
