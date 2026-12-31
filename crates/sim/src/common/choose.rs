use std::io;

use serde_json::{Value, json};

use crate::{
    common::{
        device::{Device, Platform, State},
        prompt::{ask, index_in, print},
        units::{GIBIBYTE, GIGABYTE, MEGABYTE},
    },
    platforms::{self, NO_DEVICES},
};

const BOOT_FIRST: &str = "no simulator is running, start one with: rxb sim boot";
pub const NOTHING_DELETED: &str = "nothing was deleted";

const SIZE_WIDTH: usize = 8;

pub fn devices_or_hint() -> io::Result<Vec<Device>> {
    let devices = platforms::devices()?;
    let has_ios = devices
        .iter()
        .any(|device| device.platform == Platform::Ios);

    if !has_ios && let Some(problem) = platforms::problem() {
        eprintln!("{problem}");
    }

    if devices.iter().any(|device| device.is_available) {
        Ok(devices)
    } else {
        Err(io::Error::other(NO_DEVICES))
    }
}

pub fn list_text(devices: &[Device], columns: Option<usize>) -> String {
    let usable = only(devices, |device| device.is_available);

    let name_width = name_width(&usable);
    let state_width = width(&usable, |device| device.state.label().to_owned());

    grouped(&usable, |device| {
        let id = match device.state {
            State::Booted => &device.udid,
            _ => "",
        };

        let line = format!(
            "  {:<name_width$}   {:<state_width$}   {:>SIZE_WIDTH$}",
            device.name,
            device.state.label(),
            size_text(device),
        );
        let more = format!("{}{id}", memory_column(device, &usable));

        in_columns(&line, more.trim_end(), columns)
    })
}

fn in_columns(line: &str, more: &str, columns: Option<usize>) -> String {
    let whole = format!("{line}   {more}");
    let whole = whole.trim_end();

    match columns {
        Some(columns) if whole.chars().count() > columns && !more.is_empty() => {
            format!("{}\n      {}", line.trim_end(), more.trim_start())
        }
        _ => whole.to_owned(),
    }
}

fn only(devices: &[Device], is_wanted: impl Fn(&Device) -> bool) -> Vec<&Device> {
    devices.iter().filter(|device| is_wanted(device)).collect()
}

fn name_width(devices: &[&Device]) -> usize {
    width(devices, |device| device.name.clone())
}

fn width(devices: &[&Device], text: impl Fn(&Device) -> String) -> usize {
    let widths = devices.iter().map(|device| text(device).chars().count());

    widths.max().unwrap_or(0)
}

fn grouped(devices: &[&Device], mut line: impl FnMut(&Device) -> String) -> String {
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

pub fn size_text(device: &Device) -> String {
    match device.size {
        None => String::new(),
        Some(size) if size >= GIGABYTE => format!("{:.1} GB", size as f64 / GIGABYTE as f64),
        Some(size) => format!("{} MB", size.div_ceil(MEGABYTE)),
    }
}

fn memory_column(device: &Device, devices: &[&Device]) -> String {
    let same = devices
        .iter()
        .filter(|other| other.runtime == device.runtime);
    let same: Vec<&Device> = same.copied().collect();

    match width(&same, memory_text) {
        0 => String::new(),
        width => format!("{:<width$}   ", memory_text(device)),
    }
}

fn memory_text(device: &Device) -> String {
    let gigabytes = |bytes: u64| bytes as f64 / GIBIBYTE as f64;

    let storage = device.storage.map(gigabytes);
    let storage = storage.map(|storage| format!("{storage} GB storage"));

    let ram = device.ram.map(gigabytes);
    let ram = ram.map(|ram| format!("{ram} GB RAM"));

    let texts: Vec<String> = [storage, ram].into_iter().flatten().collect();

    texts.join(", ")
}

pub fn json_text(devices: &[Device]) -> String {
    let phones = only(devices, |device| device.is_available)
        .into_iter()
        .map(|device| {
            json!({
                "platform": device.platform.label(),
                "id": device.udid,
                "name": device.name,
                "runtime": device.runtime,
                "state": device.state.label(),
                "size": device.size,
                "storage": device.storage,
                "ram": device.ram,
            })
        });

    Value::Array(phones.collect()).to_string()
}

pub fn is_shut_down(device: &Device) -> bool {
    device.state == State::Shutdown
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

    let offered = only(devices, |device| device.is_available && is_offered(device));

    if offered.is_empty() {
        return Err(io::Error::other(none_offered));
    }

    print(&format!("Which simulator?\n{}", menu(&offered, state_text)))?;
    let answer = ask("number or name [1]: ")?;

    match index_in(&answer, offered.len())? {
        Some(index) => Ok(offered[index]),
        None => find(devices, &answer),
    }
}

fn menu(devices: &[&Device], detail: impl Fn(&Device) -> String) -> String {
    let name_width = name_width(devices);
    let mut number = 0;

    grouped(devices, |device| {
        number += 1;

        let detail = detail(device);
        let line = format!("  {number:>2}  {:<name_width$}   {detail}", device.name);

        line.trim_end().to_owned()
    })
}

fn state_text(device: &Device) -> String {
    match &device.state {
        State::Shutdown => String::new(),
        state => state.label().to_owned(),
    }
}

fn find<'a>(devices: &'a [Device], name: &str) -> io::Result<&'a Device> {
    let called = only(devices, |device| is_called(device, name));
    let (usable, unusable): (Vec<&Device>, Vec<&Device>) =
        called.into_iter().partition(|device| device.is_available);

    match (usable.as_slice(), unusable.first()) {
        ([device], _) => Ok(device),
        ([], Some(device)) => Err(io::Error::other(format!(
            "{} can't run, its {} is not installed",
            device.name, device.runtime
        ))),
        ([], None) => Err(unknown_error(name)),
        (several, _) => Err(several_error(several)),
    }
}

fn is_called(device: &Device, name: &str) -> bool {
    let names = [
        Some(&device.name),
        Some(&device.udid),
        device.alias.as_ref(),
    ];

    names
        .into_iter()
        .flatten()
        .any(|known| known.eq_ignore_ascii_case(name))
}

fn unknown_error(name: &str) -> io::Error {
    io::Error::other(format!(
        "no simulator is called {name}, `rxb sim list` shows them"
    ))
}

fn several_error(devices: &[&Device]) -> io::Error {
    assert!(devices.len() > 1);

    let mut text = String::from("several simulators have that name, use an id:");

    for device in devices {
        text.push_str(&format!("\n  {}   {}", device.udid, device.runtime));
    }

    io::Error::other(text)
}

pub fn find_to_delete(devices: &[Device], name: Option<String>) -> io::Result<&Device> {
    if let Some(name) = name {
        return find_any(devices, &name);
    }

    let offered = only(devices, is_shut_down);

    if offered.is_empty() {
        return Err(io::Error::other("no simulator is shut down"));
    }

    print(&format!(
        "Delete which simulator?\n{}",
        menu(&offered, loss_text)
    ))?;
    let answer = ask("number or name: ")?;

    if answer.is_empty() {
        return Err(io::Error::other(NOTHING_DELETED));
    }

    match index_in(&answer, offered.len())? {
        Some(index) => Ok(offered[index]),
        None => find_any(devices, &answer),
    }
}

fn loss_text(device: &Device) -> String {
    let size = size_text(device);

    match device.is_available {
        true => format!("{size:>SIZE_WIDTH$}"),
        false => format!("{size:>SIZE_WIDTH$}   can't run any more"),
    }
}

fn find_any<'a>(devices: &'a [Device], name: &str) -> io::Result<&'a Device> {
    match only(devices, |device| is_called(device, name)).as_slice() {
        [device] => Ok(device),
        [] => Err(unknown_error(name)),
        several => Err(several_error(several)),
    }
}

pub fn running(devices: &[Device], name: Option<String>) -> io::Result<&Device> {
    if let Some(name) = name {
        let device = find(devices, &name)?;

        return match device.state {
            State::Booted => Ok(device),
            _ => Err(io::Error::other(format!("{} isn't running", device.name))),
        };
    }

    match only(devices, Device::is_ready).as_slice() {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn device(udid: &str, name: &str, runtime: &str, state: State) -> Device {
        Device {
            state,
            size: Some(18_337_792),
            ..Device::sample(Platform::Ios, udid, name, runtime)
        }
    }

    fn devices() -> Vec<Device> {
        let mut devices = vec![
            device("A-1", "iPhone 16", "iOS 18.5", State::Booted),
            device("B-2", "iPad mini (A17 Pro)", "iOS 18.5", State::Shutdown),
            device("C-3", "iPhone 16", "iOS 27.2", State::Shutdown),
            device("D-4", "iPhone 8", "iOS 16.4", State::Shutdown),
        ];
        devices[1].size = Some(2_768_928_768);
        devices[3].is_available = false;

        devices
    }

    #[test]
    fn usable_devices_are_listed_by_runtime() {
        let mut devices = devices();
        devices[2].storage = Some(6 << 30);
        devices[2].ram = Some(4 << 30);
        let expected = "\
iOS 18.5
  iPhone 16             booted         19 MB   A-1
  iPad mini (A17 Pro)   shut down     2.8 GB

iOS 27.2
  iPhone 16             shut down      19 MB   6 GB storage, 4 GB RAM
";

        assert_eq!(list_text(&devices, None), expected);
        assert_eq!(list_text(&devices, Some(70)), expected);
    }

    #[test]
    fn a_narrow_list_puts_the_rest_on_a_second_line() {
        let mut devices = devices();
        devices[2].storage = Some(6 << 30);
        devices[2].ram = Some(4 << 30);
        let expected = "\
iOS 18.5
  iPhone 16             booted         19 MB
      A-1
  iPad mini (A17 Pro)   shut down     2.8 GB

iOS 27.2
  iPhone 16             shut down      19 MB
      6 GB storage, 4 GB RAM
";

        assert_eq!(list_text(&devices, Some(46)), expected);
    }

    #[test]
    fn scripts_get_every_usable_device_with_its_id() {
        let mut devices = devices();
        devices.remove(2);
        devices[1].size = None;
        devices[1].storage = Some(6 << 30);
        devices[1].ram = Some(4 << 30);

        assert_eq!(
            json_text(&devices),
            r#"[{"platform":"ios","id":"A-1","name":"iPhone 16","runtime":"iOS 18.5","#.to_owned()
                + r#""state":"booted","size":18337792,"storage":null,"ram":null},"#
                + r#"{"platform":"ios","id":"B-2","name":"iPad mini (A17 Pro)","#
                + r#""runtime":"iOS 18.5","state":"shut down","size":null,"#
                + r#""storage":6442450944,"ram":4294967296}]"#
        );
        assert_eq!(json_text(&[]), "[]");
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
        let menu = menu(&[&devices[0], &devices[1], &devices[2], &pixel], state_text);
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
        devices[1].state = State::Other("shutting down".to_owned());
        devices[2].state = State::Booting;

        let started = devices.iter().filter(|device| is_started(device));
        let started: Vec<&str> = started.map(|device| device.udid.as_str()).collect();
        assert_eq!(started, ["A-1", "C-3"]);

        let nothing = find_or_ask(&devices[3..], None, is_started, "nothing runs");
        assert_eq!(nothing.unwrap_err().to_string(), "nothing runs");
    }

    #[test]
    fn a_simulator_that_cannot_run_can_be_deleted() {
        let devices = devices();
        let menu = menu(&[&devices[1], &devices[3]], loss_text);
        let found = |name| find_any(&devices, name).map(|device| device.udid.as_str());

        assert_eq!(
            menu,
            "iOS 18.5\n   1  iPad mini (A17 Pro)     2.8 GB\n\n\
             iOS 16.4\n   2  iPhone 8                 19 MB   can't run any more\n"
        );
        assert_eq!(found("iphone 8").unwrap(), "D-4");
        assert!(found("iPhone 16").is_err());
        assert!(found("iPhone").is_err());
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
