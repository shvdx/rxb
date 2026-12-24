use std::io;

use crate::common::{
    device::{self, Device, State},
    prompt::{ask, index_in, print},
};

const NO_DEVICES: &str = "no simulator can run yet, set one up with: \
    rxb sim setup ios, or: rxb sim setup android";
pub const BOOT_FIRST: &str = "no simulator is running, start one with: rxb sim boot";

pub fn devices_or_hint() -> io::Result<Vec<Device>> {
    let devices = device::devices()?;

    if devices.iter().any(|device| device.is_available) {
        Ok(devices)
    } else {
        Err(io::Error::other(NO_DEVICES))
    }
}

pub fn list_text(devices: &[Device]) -> String {
    let usable = || devices.iter().filter(|device| device.is_available);
    let name_width = usable().map(|device| device.name.chars().count()).max();
    let name_width = name_width.unwrap_or(0);

    grouped(usable(), |device| {
        let state = device.state.label();
        let line = format!("  {:<name_width$}   {state}", device.name);

        match device.state {
            State::Booted => format!("{line}   {}", device.udid),
            _ => line,
        }
    })
}

fn grouped<'a>(
    devices: impl Iterator<Item = &'a Device>,
    mut line: impl FnMut(&Device) -> String,
) -> String {
    let mut text = String::new();
    let mut heading = None;

    for device in devices {
        if heading != Some(&device.runtime) {
            if heading.is_some() {
                text.push('\n');
            }

            text.push_str(&format!("{}\n", device.runtime));
            heading = Some(&device.runtime);
        }

        text.push_str(&format!("{}\n", line(device)));
    }

    text
}

pub fn is_shut_down(device: &Device) -> bool {
    device.state == State::Shutdown
}

pub fn is_booted(device: &Device) -> bool {
    device.state == State::Booted
}

pub fn is_started(device: &Device) -> bool {
    matches!(device.state, State::Booting | State::Booted)
}

pub fn find_or_ask<'a>(
    devices: &'a [Device],
    name: Option<String>,
    is_offered: impl Fn(&Device) -> bool,
    none_offered: &str,
) -> io::Result<&'a Device> {
    if let Some(name) = name {
        return find(devices, &name);
    }

    let usable = devices.iter().filter(|device| device.is_available);
    let offered: Vec<&Device> = usable.filter(|device| is_offered(device)).collect();

    if offered.is_empty() {
        return Err(io::Error::other(none_offered));
    }

    print(&format!("Which simulator?\n{}", menu(&offered)))?;
    let answer = ask("number or name [1]: ")?;

    match index_in(&answer, offered.len())? {
        Some(index) => Ok(offered[index]),
        None => find(devices, &answer),
    }
}

#[cfg(any(target_os = "macos", test))]
pub fn running(devices: &[Device], name: Option<String>) -> io::Result<&Device> {
    if let Some(name) = name {
        let device = find(devices, &name)?;

        return match device.state {
            State::Booted => Ok(device),
            _ => Err(io::Error::other(format!("{} isn't running", device.name))),
        };
    }

    let booted = devices.iter().filter(|device| is_booted(device));
    let booted: Vec<&Device> = booted.collect();

    match booted.as_slice() {
        [device] => Ok(device),
        [] => Err(io::Error::other(BOOT_FIRST)),
        several => {
            let lines = several
                .iter()
                .map(|device| format!("\n  {}   {}", device.udid, device.name));
            let lines: String = lines.collect();

            Err(io::Error::other(format!(
                "several simulators are running, pick one with --device:{lines}"
            )))
        }
    }
}

fn menu(devices: &[&Device]) -> String {
    let widths = devices.iter().map(|device| device.name.chars().count());
    let name_width = widths.max().unwrap_or(0);
    let mut number = 0;

    grouped(devices.iter().copied(), |device| {
        number += 1;

        let state = match &device.state {
            State::Shutdown => "",
            state => state.label(),
        };
        let line = format!("  {number:>2}  {:<name_width$}   {state}", device.name);

        line.trim_end().to_owned()
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::device::Platform;

    fn device(udid: &str, name: &str, runtime: &str, state: State) -> Device {
        Device {
            platform: Platform::Ios,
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
  iPhone 16             booted   A-1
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
    fn the_only_running_simulator_is_used() {
        let mut devices = devices();
        let udid = |devices: &[Device], name: Option<&str>| {
            running(devices, name.map(str::to_owned))
                .map(|device| device.udid.clone())
                .map_err(|err| err.to_string())
        };

        assert_eq!(udid(&devices, None).unwrap(), "A-1");
        assert_eq!(udid(&devices, Some("a-1")).unwrap(), "A-1");
        assert_eq!(
            udid(&devices, Some("c-3")).unwrap_err(),
            "iPhone 16 isn't running"
        );

        devices[2].state = State::Booted;
        assert_eq!(
            udid(&devices, None).unwrap_err(),
            "several simulators are running, pick one with --device:\n  \
             A-1   iPhone 16\n  C-3   iPhone 16"
        );
    }

    #[test]
    fn the_menu_is_grouped_and_numbered_through() {
        let devices = devices();
        let mut pixel = device("emulator-5554", "Pixel 9", "Android 16", State::Booted);
        pixel.platform = Platform::Android;
        let menu = menu(&[&devices[0], &devices[1], &devices[2], &pixel]);
        let lines: Vec<&str> = menu.lines().collect();

        assert_eq!(
            lines,
            [
                "iOS 18.5",
                "   1  iPhone 16             booted",
                "   2  iPad mini (A17 Pro)",
                "",
                "iOS 27.2",
                "   3  iPhone 16",
                "",
                "Android 16",
                "   4  Pixel 9               booted",
            ]
        );
    }

    #[test]
    fn only_started_simulators_can_be_shut_down() {
        let mut devices = devices();
        devices[1].state = State::ShuttingDown;
        devices[2].state = State::Booting;

        let started = devices.iter().filter(|device| is_started(device));
        let started: Vec<&str> = started.map(|device| device.udid.as_str()).collect();
        assert_eq!(started, ["A-1", "C-3"]);

        let nothing = find_or_ask(&devices[3..], None, is_started, "nothing runs");
        assert_eq!(nothing.unwrap_err().to_string(), "nothing runs");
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
