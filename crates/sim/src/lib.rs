mod device;

use std::io::{self, Write};

use clap::Subcommand;

use device::{Device, State};

const NO_IOS: &str = "no iOS version is installed for simulators, get one (several GB) with:
  xcodebuild -downloadPlatform iOS";

const NO_DEVICES: &str = "there are no simulators yet, add one with:
  xcrun simctl create \"iPhone 16\" \"iPhone 16\"";

#[derive(Debug, Subcommand)]
pub enum Cmd {
    Ls,
    Boot { name: String },
    Shutdown { name: String },
}

pub fn run(cmd: Cmd) -> io::Result<()> {
    let devices = device::devices()?;

    if !devices.iter().any(|device| device.is_available) {
        return Err(io::Error::other(setup_hint()?));
    }

    match cmd {
        Cmd::Ls => io::stdout().write_all(list_text(&devices).as_bytes()),
        Cmd::Boot { name } => boot(find(&devices, &name)?),
        Cmd::Shutdown { name } => shut_down(find(&devices, &name)?),
    }
}

fn setup_hint() -> io::Result<&'static str> {
    let runtimes = device::runtimes()?;

    if runtimes.iter().any(|runtime| runtime.starts_with("iOS ")) {
        Ok(NO_DEVICES)
    } else {
        Ok(NO_IOS)
    }
}

fn list_text(devices: &[Device]) -> String {
    let usable = || devices.iter().filter(|device| device.is_available);
    let name_width = usable().map(|device| device.name.chars().count()).max();
    let name_width = name_width.unwrap_or(0);

    let mut text = String::new();
    let mut heading = None;

    for device in usable() {
        if heading != Some(&device.runtime) {
            if heading.is_some() {
                text.push('\n');
            }

            text.push_str(&format!("{}\n", device.runtime));
            heading = Some(&device.runtime);
        }

        let state = device.state.label();
        text.push_str(&format!("  {:<name_width$}   {state}\n", device.name));
    }

    text
}

fn find<'a>(devices: &'a [Device], name: &str) -> io::Result<&'a Device> {
    let is_match = |device: &&Device| {
        device.name.eq_ignore_ascii_case(name) || device.udid.eq_ignore_ascii_case(name)
    };
    let (usable, unusable): (Vec<&Device>, Vec<&Device>) = devices
        .iter()
        .filter(is_match)
        .partition(|device| device.is_available);

    match (usable.as_slice(), unusable.first()) {
        ([device], _) => Ok(device),
        ([], Some(device)) => Err(io::Error::other(format!(
            "{} can't run, its {} is not installed",
            device.name, device.runtime
        ))),
        ([], None) => Err(io::Error::other(format!(
            "no simulator is called {name}, `rxb sim ls` shows them"
        ))),
        (several, _) => Err(several_error(several)),
    }
}

fn several_error(devices: &[&Device]) -> io::Error {
    assert!(devices.len() > 1);

    let mut text = String::from("several simulators have that name, use an id:");

    for device in devices {
        text.push_str(&format!("\n  {}   {}", device.udid, device.runtime));
    }

    io::Error::other(text)
}

fn boot(device: &Device) -> io::Result<()> {
    if device.state == State::Booted {
        return writeln!(io::stdout(), "{} is already booted", device.name);
    }

    device::boot(device)?;

    writeln!(io::stdout(), "{} is booted", device.name)
}

fn shut_down(device: &Device) -> io::Result<()> {
    if device.state == State::Shutdown {
        return writeln!(io::stdout(), "{} is already shut down", device.name);
    }

    device::shut_down(device)?;

    writeln!(io::stdout(), "{} is shut down", device.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(udid: &str, name: &str, runtime: &str, state: State) -> Device {
        Device {
            udid: udid.to_owned(),
            name: name.to_owned(),
            runtime: runtime.to_owned(),
            state,
            is_available: true,
        }
    }

    fn devices() -> Vec<Device> {
        let mut devices = vec![
            device("A-1", "iPhone 16", "iOS 18.5", State::Booted),
            device("B-2", "iPad mini (A17 Pro)", "iOS 18.5", State::Shutdown),
            device("C-3", "iPhone 16", "iOS 27.2", State::Shutdown),
            device("D-4", "iPhone 8", "iOS 16.4", State::Shutdown),
        ];
        devices[3].is_available = false;

        devices
    }

    #[test]
    fn usable_devices_are_listed_by_runtime() {
        let expected = "\
iOS 18.5
  iPhone 16             booted
  iPad mini (A17 Pro)   shut down

iOS 27.2
  iPhone 16             shut down
";

        assert_eq!(list_text(&devices()), expected);
    }

    #[test]
    fn a_device_is_found_by_name_or_id() {
        let devices = devices();
        let udid = |name| find(&devices, name).unwrap().udid.as_str();

        assert_eq!(udid("ipad mini (a17 pro)"), "B-2");
        assert_eq!(udid("c-3"), "C-3");
    }

    #[test]
    fn a_device_that_is_not_found_says_why() {
        let devices = devices();
        let error = |name| find(&devices, name).unwrap_err().to_string();

        assert_eq!(
            error("iPhone 16"),
            "several simulators have that name, use an id:\n  A-1   iOS 18.5\n  C-3   iOS 27.2"
        );
        assert_eq!(
            error("iPhone 8"),
            "iPhone 8 can't run, its iOS 16.4 is not installed"
        );
        assert!(error("iPhone").starts_with("no simulator is called iPhone,"));
    }
}
