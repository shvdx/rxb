#[cfg(target_os = "macos")]
use std::env;
use std::{
    io,
    process::{Command, ExitStatus, Stdio},
};

use serde_json::Value;

const IOS_FAMILIES: [&str; 2] = ["iPhone", "iPad"];
const NO_VERSION_MAX: u32 = 65535;

#[cfg(target_os = "macos")]
const SAME_SECOND_MAX: u32 = 9;
#[cfg(target_os = "macos")]
const ORIENTATION: &str = "com.apple.backboardd.unambiguousOrientation";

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

pub struct Model {
    pub id: String,
    pub name: String,
    pub runs_newest_ios: bool,
}

impl Model {
    pub fn is_named(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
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
    parse_devices(&simctl(&["list", "devices", "--json"])?)
}

pub fn models() -> io::Result<Vec<Model>> {
    parse_models(&simctl(&["list", "devicetypes", "--json"])?)
}

pub fn ios_runtimes() -> io::Result<Vec<Runtime>> {
    parse_ios_runtimes(&simctl(&["list", "runtimes", "available", "--json"])?)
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

pub fn create(model: &Model, runtime: &Runtime) -> io::Result<()> {
    assert!(runtime.can_run(model));

    match simctl(&["create", &model.name, &model.id, &runtime.id]) {
        Ok(_) => Ok(()),
        Err(err) => Err(io::Error::other(format!("{}: {err}", model.name))),
    }
}

pub fn download_ios() -> io::Result<()> {
    let status = Command::new("xcrun")
        .args(["xcodebuild", "-downloadPlatform", "iOS"])
        .status()
        .map_err(start_error)?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("the download failed, {status}")))
    }
}

pub fn free_bytes() -> io::Result<u64> {
    let output = Command::new("df").args(["-k", "-P", "/Library"]).output()?;
    let text = String::from_utf8_lossy(&output.stdout);

    let row = text.lines().nth(1).unwrap_or_default();
    let free_kb = row.split_whitespace().nth(3).map(str::parse::<u64>);

    match free_kb {
        Some(Ok(free_kb)) => Ok(free_kb * 1024),
        _ => Err(io::Error::other("could not read the free disk space")),
    }
}

#[cfg(target_os = "macos")]
pub fn set_clipboard(udid: &str, text: &str) -> io::Result<()> {
    let mut child = Command::new("xcrun")
        .args(["simctl", "pbcopy", udid])
        .env("LC_CTYPE", "UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(start_error)?;

    let written = match child.stdin.take() {
        Some(mut stdin) => io::Write::write_all(&mut stdin, text.as_bytes()),
        None => Err(io::Error::other("simctl takes no text")),
    };
    let output = child.wait_with_output()?;

    if output.status.success() {
        written
    } else {
        Err(simctl_error(output.status, &output.stderr))
    }
}

#[cfg(target_os = "macos")]
pub fn save_screenshot(udid: &str, name: &str) -> io::Result<()> {
    let Some(home) = env::home_dir() else {
        return Err(io::Error::other("this Mac has no home folder"));
    };

    let output = Command::new("date").arg("+%Y-%m-%d at %H.%M.%S").output()?;
    let taken_at = String::from_utf8_lossy(&output.stdout);
    let title = screenshot_title(name, taken_at.trim());

    let folder = home.join("Desktop");

    if !folder.is_dir() {
        return Err(io::Error::other("there is no Desktop folder"));
    }

    let paths = (1..=SAME_SECOND_MAX).map(|count| match count {
        1 => folder.join(format!("{title}.png")),
        _ => folder.join(format!("{title} {count}.png")),
    });

    let Some(path) = paths.into_iter().find(|path| !path.exists()) else {
        return Err(io::Error::other(format!("{title}.png is there already")));
    };

    simctl(&["io", udid, "screenshot", &path.to_string_lossy()]).map(drop)
}

#[cfg(target_os = "macos")]
fn screenshot_title(name: &str, taken_at: &str) -> String {
    let name = name.replace(['/', ':'], "-");

    format!("Simulator Screenshot - {name} - {taken_at}")
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
pub fn orientation(udid: &str) -> io::Result<u32> {
    let output = simctl(&["spawn", udid, "notifyutil", "-g", ORIENTATION])?;

    parse_orientation(&String::from_utf8_lossy(&output))
}

#[cfg(target_os = "macos")]
fn parse_orientation(text: &str) -> io::Result<u32> {
    let value = text.trim().strip_prefix(ORIENTATION).map(str::trim);

    match value.map(str::parse) {
        Some(Ok(value)) => Ok(value),
        _ => Err(io::Error::other(format!("iOS says {}", text.trim()))),
    }
}

#[cfg(target_os = "macos")]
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

fn parse_models(json: &[u8]) -> io::Result<Vec<Model>> {
    let list = parse_list(json)?;
    let mut models = Vec::new();

    for model in array_field(&list, "devicetypes")? {
        if !IOS_FAMILIES.contains(&text_field(model, "productFamily")?) {
            continue;
        }

        let version_max = version_of(text_field(model, "maxRuntimeVersionString")?)?;

        models.push(Model {
            id: text_field(model, "identifier")?.to_owned(),
            name: text_field(model, "name")?.to_owned(),
            runs_newest_ios: version_max[0] == NO_VERSION_MAX,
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

fn version_of(text: &str) -> io::Result<Vec<u32>> {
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

    #[cfg(target_os = "macos")]
    #[test]
    fn an_orientation_is_the_number_after_its_name() {
        let parsed = parse_orientation("com.apple.backboardd.unambiguousOrientation 3\n");
        assert_eq!(parsed.unwrap(), 3);

        assert!(parse_orientation("com.apple.backboardd.unambiguousOrientation").is_err());
        assert!(parse_orientation("failed 3").is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_screenshot_is_named_like_apples() {
        assert_eq!(
            screenshot_title("iPhone 17", "2026-12-24 at 14.16.05"),
            "Simulator Screenshot - iPhone 17 - 2026-12-24 at 14.16.05"
        );
        assert_eq!(
            screenshot_title("../a:b", "now"),
            "Simulator Screenshot - ..-a-b - now"
        );
    }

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
    fn only_iphones_and_ipads_are_models() {
        let json = br#"{"devicetypes": [
            {"identifier": "18", "name": "iPhone 18", "productFamily": "iPhone",
             "maxRuntimeVersionString": "65535.255.255"},
            {"identifier": "X", "name": "iPhone X", "productFamily": "iPhone",
             "maxRuntimeVersionString": "16.9.0"},
            {"identifier": "tv", "name": "Apple TV", "productFamily": "Apple TV",
             "maxRuntimeVersionString": "65535.255.255"}
        ]}"#;

        let models = parse_models(json).unwrap();

        assert_eq!(models.len(), 2);
        assert!(models[0].runs_newest_ios);
        assert!(!models[1].runs_newest_ios);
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
