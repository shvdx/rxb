use std::{
    env, io,
    os::unix::process::CommandExt,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::common::{
    device::{Device, Platform, State},
    program::{answer_within, failure},
};

const IOS_FAMILIES: [&str; 2] = ["iPhone", "iPad"];
const NO_VERSION_MAX: u32 = 65535;
const VERSION_NUMBERS: usize = 3;

const OWN_DEVICES: &str = "Library/Developer/CoreSimulator/Devices";
const LONG_ERROR: &str = "An error was encountered processing the command";

const FIND_WAIT_MAX: Duration = Duration::from_secs(20);
const BOOT_WAIT_MAX: Duration = Duration::from_secs(60);
const BOOT_CHECK: Duration = Duration::from_millis(300);

pub struct Model {
    pub id: String,
    pub name: String,

    pub version_min: Vec<u32>,
    pub version_max: Vec<u32>,
}

impl Model {
    pub fn runs(&self, version: &[u32]) -> bool {
        let mut version = version.to_vec();
        version.resize(version.len().max(VERSION_NUMBERS), 0);

        self.version_min <= version && version <= self.version_max
    }

    pub fn runs_newest_ios(&self) -> bool {
        self.version_max[0] == NO_VERSION_MAX
    }
}

pub struct Runtime {
    pub id: String,
    pub version: Vec<u32>,
    pub model_ids: Vec<String>,
}

impl Runtime {
    pub fn can_run(&self, model: &Model) -> bool {
        self.model_ids.contains(&model.id)
    }
}

pub fn devices() -> io::Result<Vec<Device>> {
    match simctl(&["list", "devices", "--json"]) {
        Ok(json) => parse_devices(&json),
        Err(_) if check_installed().is_err() => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

pub fn check_installed() -> io::Result<()> {
    let mut command = Command::new("xcrun");

    answer_within(command.args(["--find", "simctl"]), FIND_WAIT_MAX).map(drop)
}

pub fn problem() -> Option<String> {
    let folder = env::home_dir()?.join(OWN_DEVICES);

    if !folder.is_dir() {
        return None;
    }

    let err = check_installed().err()?;

    Some(format!("iOS simulators are left out: {err}"))
}

pub fn models() -> io::Result<Vec<Model>> {
    parse_models(&simctl(&["list", "devicetypes", "--json"])?)
}

pub fn ios_runtimes() -> io::Result<Vec<Runtime>> {
    parse_ios_runtimes(&simctl(&["list", "runtimes", "available", "--json"])?)
}

pub fn boot(device: &Device) -> io::Result<()> {
    assert!(device.is_available);

    let started_at = Instant::now();

    while started_at.elapsed() < BOOT_WAIT_MAX {
        match state(device)? {
            State::Booted => return Ok(()),
            State::Shutdown => return act("boot", device),
            _ => thread::sleep(BOOT_CHECK),
        }
    }

    Err(io::Error::other(format!("{} doesn't boot", device.name)))
}

fn state(device: &Device) -> io::Result<State> {
    let mut same = devices()?.into_iter().filter(|now| now.udid == device.udid);

    same.next()
        .map(|now| now.state)
        .ok_or_else(|| io::Error::other(format!("{} is gone", device.name)))
}

pub fn shut_down(device: &Device) -> io::Result<()> {
    assert!(device.is_available);

    act("shutdown", device)
}

pub fn delete(device: &Device) -> io::Result<()> {
    act("delete", device)
}

fn act(command: &str, device: &Device) -> io::Result<()> {
    assert!(!device.udid.is_empty());

    let mut simctl = simctl_command(&[command, &device.udid]);

    match output_of("simctl", simctl.process_group(0)) {
        Ok(_) => Ok(()),
        Err(err) => Err(io::Error::other(format!("{}: {err}", device.name))),
    }
}

pub fn create(name: &str, model_id: &str, runtime_id: &str) -> io::Result<String> {
    assert!(!runtime_id.is_empty());

    match simctl(&["create", name, model_id, runtime_id]) {
        Ok(udid) => Ok(String::from_utf8_lossy(&udid).trim().to_owned()),
        Err(err) => Err(io::Error::other(format!("{name}: {err}"))),
    }
}

pub fn download_ios(version: Option<&str>) -> io::Result<()> {
    let mut command = Command::new("xcrun");
    command.args(["xcodebuild", "-downloadPlatform", "iOS"]);

    if let Some(version) = version {
        command.args(["-buildVersion", version]);
    }

    let status = command.status().map_err(start_error)?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("the download failed, {status}")))
    }
}

pub fn simctl(args: &[&str]) -> io::Result<Vec<u8>> {
    output_of("simctl", &mut simctl_command(args))
}

pub fn simctl_command(args: &[&str]) -> Command {
    let mut command = Command::new("xcrun");
    command.arg("simctl").args(args).stdin(Stdio::null());

    command
}

pub fn output_of(program: &str, command: &mut Command) -> io::Result<Vec<u8>> {
    let output = command.output().map_err(start_error)?;

    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(xcrun_error(program, &output))
    }
}

pub fn start_error(err: io::Error) -> io::Error {
    match err.kind() {
        io::ErrorKind::NotFound => io::Error::other("xcrun not found, this needs a Mac with Xcode"),
        _ => io::Error::other(format!("could not run xcrun: {err}")),
    }
}

pub fn xcrun_error(program: &str, output: &Output) -> io::Error {
    let err = failure(program, output.status, &output.stderr);

    io::Error::other(reason(&err.to_string()).to_owned())
}

fn reason(text: &str) -> &str {
    let mut lines = text.lines();

    let line = match lines.find(|line| line.starts_with(LONG_ERROR)) {
        Some(_) => lines.next(),
        None => text.lines().next(),
    };
    let line = line.unwrap_or(text).trim();

    line.strip_prefix("ERROR: ").unwrap_or(line)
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
                platform: Platform::Ios,
                udid: text_field(entry, "udid")?.to_owned(),
                alias: None,
                name: text_field(entry, "name")?.to_owned(),
                runtime: runtime_name(runtime),

                state: state_of(text_field(entry, "state")?),
                is_available: bool_field(entry, "isAvailable")?,

                size: entry["dataPathSize"].as_u64(),
                storage: None,
                ram: None,
            });
        }
    }

    Ok(devices)
}

fn state_of(name: &str) -> State {
    match name {
        "Shutdown" => State::Shutdown,
        "Booting" => State::Booting,
        "Booted" => State::Booted,
        "Shutting Down" => State::ShuttingDown,
        _ => State::Other(name.to_lowercase()),
    }
}

fn parse_models(json: &[u8]) -> io::Result<Vec<Model>> {
    let list = parse_list(json)?;
    let mut models = Vec::new();

    for model in array_field(&list, "devicetypes")? {
        if !IOS_FAMILIES.contains(&text_field(model, "productFamily")?) {
            continue;
        }

        models.push(Model {
            id: text_field(model, "identifier")?.to_owned(),
            name: text_field(model, "name")?.to_owned(),

            version_min: version_of(text_field(model, "minRuntimeVersionString")?)?,
            version_max: version_of(text_field(model, "maxRuntimeVersionString")?)?,
        });
    }

    Ok(models)
}

fn parse_ios_runtimes(json: &[u8]) -> io::Result<Vec<Runtime>> {
    let list = parse_list(json)?;
    let mut runtimes = Vec::new();

    for runtime in array_field(&list, "runtimes")? {
        let id = text_field(runtime, "identifier")?;

        if !runtime_name(id).starts_with("iOS ") {
            continue;
        }

        let models = array_field(runtime, "supportedDeviceTypes")?.iter();
        let model_ids = models.map(|model| Ok(text_field(model, "identifier")?.to_owned()));

        runtimes.push(Runtime {
            id: id.to_owned(),
            version: version_of(text_field(runtime, "version")?)?,
            model_ids: model_ids.collect::<io::Result<_>>()?,
        });
    }

    runtimes.sort_by(|a, b| b.version.cmp(&a.version));

    Ok(runtimes)
}

pub fn version_of(text: &str) -> io::Result<Vec<u32>> {
    let numbers: Result<Vec<u32>, _> = text.split('.').map(str::parse).collect();

    numbers.map_err(|_| list_error(&format!("{text} is not a version")))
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

fn array_field<'a>(entry: &'a Value, name: &str) -> io::Result<&'a Vec<Value>> {
    entry[name]
        .as_array()
        .ok_or_else(|| list_error(&format!("it has no {name}")))
}

fn bool_field(entry: &Value, name: &str) -> io::Result<bool> {
    entry[name]
        .as_bool()
        .ok_or_else(|| list_error(&format!("an entry has no {name}")))
}

pub fn runtime_name(id: &str) -> String {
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
                {"udid": "B", "name": "iPhone 16", "state": "Booted", "isAvailable": true,
                 "dataPathSize": 18337792}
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
        assert_eq!(devices[0].size, Some(18_337_792));
        assert_eq!(devices[1].runtime, "iOS 9.3");
        assert_eq!(devices[1].state, State::Other("creating".to_owned()));
        assert!(!devices[1].is_available);
        assert_eq!(devices[1].size, None);
    }

    #[test]
    fn only_iphones_and_ipads_are_models() {
        let json = br#"{"devicetypes": [
            {"identifier": "18", "name": "iPhone 18", "productFamily": "iPhone",
             "minRuntimeVersionString": "11.0.0", "maxRuntimeVersionString": "65535.255.255"},
            {"identifier": "X", "name": "iPhone X", "productFamily": "iPhone",
             "minRuntimeVersionString": "11.0.0", "maxRuntimeVersionString": "16.9.0"},
            {"identifier": "tv", "name": "Apple TV", "productFamily": "Apple TV",
             "minRuntimeVersionString": "11.0.0", "maxRuntimeVersionString": "65535.255.255"}
        ]}"#;

        let models = parse_models(json).unwrap();

        assert_eq!(models.len(), 2);
        assert!(models[0].runs_newest_ios());
        assert!(!models[1].runs_newest_ios());
    }

    #[test]
    fn ios_runtimes_are_sorted_newest_first() {
        let json = br#"{"runtimes": [
            {"identifier": "com.apple.CoreSimulator.SimRuntime.iOS-9-3", "version": "9.3",
             "supportedDeviceTypes": []},
            {"identifier": "com.apple.CoreSimulator.SimRuntime.watchOS-27-0", "version": "27.0",
             "supportedDeviceTypes": []},
            {"identifier": "com.apple.CoreSimulator.SimRuntime.iOS-27-0", "version": "27.0.1",
             "supportedDeviceTypes": [{"identifier": "iPhone-18", "name": "iPhone 18"}]}
        ]}"#;

        let runtimes = parse_ios_runtimes(json).unwrap();

        assert_eq!(runtimes.len(), 2);
        assert_eq!(runtimes[0].version, [27, 0, 1]);
        assert_eq!(runtimes[0].model_ids, ["iPhone-18"]);
        assert_eq!(runtimes[1].version, [9, 3]);
    }

    #[test]
    fn a_reason_is_one_line() {
        let text = "Detected file type from extension: PNG\n\
                    An error was encountered processing the command (domain=X, code=4):\n\
                    The disk is full.\nUnderlying error (domain=Y, code=2):";

        assert_eq!(reason(text), "The disk is full.");
        assert_eq!(reason("Invalid device: x\nmore"), "Invalid device: x");
        assert_eq!(reason("ERROR: Not found.\n  Name = x"), "Not found.");
        assert_eq!(reason(""), "");
    }

    #[test]
    fn a_short_version_is_its_first_release() {
        let model = Model {
            id: String::new(),
            name: "iPhone 17".to_owned(),

            version_min: vec![26, 0, 0],
            version_max: vec![NO_VERSION_MAX, 255, 255],
        };

        for version in [&[26][..], &[26, 0], &[26, 0, 0], &[26, 1], &[27]] {
            assert!(model.runs(version), "{version:?}");
        }

        assert!(!model.runs(&[25, 9]));
    }

    #[test]
    fn an_unreadable_list_is_an_error_and_not_an_empty_one() {
        let no_state = r#"{"devices": {"iOS-18-5": [{"udid": "A", "name": "iPhone"}]}}"#;

        for json in ["", "{}", r#"{"devices": {"iOS-18-5": {}}}"#, no_state] {
            let err = parse_devices(json.as_bytes()).unwrap_err().to_string();
            assert!(err.starts_with("could not read simctl's list: "));
        }

        assert!(parse_models(b"{}").is_err());
        assert!(parse_ios_runtimes(b"{}").is_err());
        assert_eq!(parse_devices(br#"{"devices": {}}"#).unwrap(), []);
    }
}
