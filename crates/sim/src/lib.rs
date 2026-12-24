#[cfg(target_os = "macos")]
mod accessibility;
#[cfg(target_os = "macos")]
mod act;
mod avd;
#[cfg(target_os = "macos")]
mod canvas;
mod device;
#[cfg(target_os = "macos")]
mod droid;
#[cfg(target_os = "macos")]
mod elements;
mod emulator;
#[cfg(target_os = "macos")]
mod errands;
#[cfg(target_os = "macos")]
mod finger;
#[cfg(target_os = "macos")]
mod grpc;
#[cfg(target_os = "macos")]
mod hid;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
mod keyboard;
#[cfg(target_os = "macos")]
mod keys;
#[cfg(target_os = "macos")]
mod labels;
#[cfg(target_os = "macos")]
mod open;
#[cfg(target_os = "macos")]
mod pane;
#[cfg(target_os = "macos")]
mod phone;
#[cfg(target_os = "macos")]
mod pixel;
mod prompt;
#[cfg(target_os = "macos")]
mod protobuf;
#[cfg(target_os = "macos")]
mod reduced;
#[cfg(target_os = "macos")]
mod screen;
mod sdk;
mod setup;
mod simctl;
#[cfg(target_os = "macos")]
mod skin;
#[cfg(target_os = "macos")]
mod split;
#[cfg(target_os = "macos")]
mod toolbar;
#[cfg(target_os = "macos")]
mod turn;
#[cfg(target_os = "macos")]
mod typist;
#[cfg(target_os = "macos")]
mod zlib;

use std::io::{self, IsTerminal, Write};
#[cfg(any(target_os = "macos", test))]
use std::path::Path;

use clap::{Args, Subcommand, ValueEnum};

use device::{Device, Platform, State};
use prompt::{ask, index_in, print};
#[cfg(any(target_os = "macos", test))]
use sdk::Sdk;

const NO_DEVICES: &str = "no simulator can run yet, set one up with: \
    rxb sim setup ios, or: rxb sim setup android";
const ALL_RUNNING: &str = "every simulator is running already";
const NONE_RUNNING: &str = "no simulator is running";
const BOOT_FIRST: &str = "no simulator is running, start one with: rxb sim boot";

#[derive(Debug, Subcommand)]
pub enum Cmd {
    Ls,
    Open {
        name: Option<String>,
        #[arg(long, value_name = "SIDE")]
        split: Option<Side>,
    },
    Boot {
        name: Option<String>,
        #[arg(long, value_name = "SIDE")]
        split: Option<Side>,
    },
    Shutdown {
        name: Option<String>,
    },
    Setup {
        platform: Platform,
        name: Option<String>,
    },
    #[command(flatten)]
    Act(Act),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Side {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Subcommand)]
pub enum Act {
    Ui {
        #[arg(long, value_name = "TEXT")]
        wait: Option<String>,
        #[command(flatten)]
        on: On,
    },
    Tap {
        #[arg(required = true, num_args = 1..=2)]
        target: Vec<String>,
        #[arg(long, value_name = "SECONDS")]
        hold: Option<f64>,
        #[command(flatten)]
        on: On,
    },
    Type {
        text: String,
        #[command(flatten)]
        on: On,
    },
    Swipe {
        #[arg(required = true, num_args = 1..=4)]
        path: Vec<String>,
        #[command(flatten)]
        on: On,
    },
    Press {
        name: String,
        #[command(flatten)]
        on: On,
    },
}

#[derive(Debug, Args)]
pub struct On {
    #[arg(long, short, value_name = "NAME")]
    device: Option<String>,
}

pub fn run(cmd: Cmd) -> io::Result<()> {
    match cmd {
        Cmd::Ls => io::stdout().write_all(list_text(&devices_or_hint()?).as_bytes()),
        Cmd::Open { name, split } => {
            let place = Place::new(split)?;
            let devices = devices_or_hint()?;

            open(find_or_ask(&devices, name, is_booted, BOOT_FIRST)?, &place)
        }
        Cmd::Boot { name, split } => {
            let place = Place::new(split)?;
            let devices = devices_or_hint()?;

            boot_and_show(
                find_or_ask(&devices, name, is_shut_down, ALL_RUNNING)?,
                &place,
            )
        }
        Cmd::Shutdown { name } => {
            let devices = devices_or_hint()?;

            shut_down(find_or_ask(&devices, name, is_started, NONE_RUNNING)?)
        }
        Cmd::Setup { platform, name } => setup::run(platform, name.as_deref()),
        Cmd::Act(act) => run_act(act),
    }
}

#[cfg(target_os = "macos")]
fn run_act(act: Act) -> io::Result<()> {
    let devices = devices_or_hint()?;

    match act {
        Act::Ui { wait, on } => act::show(running(&devices, on)?, wait.as_deref()),
        Act::Tap { target, hold, on } => act::tap(running(&devices, on)?, &target, hold),
        Act::Type { text, on } => act::type_text(running(&devices, on)?, &text),
        Act::Swipe { path, on } => act::swipe(running(&devices, on)?, &path),
        Act::Press { name, on } => act::press(running(&devices, on)?, &name),
    }
}

#[cfg(not(target_os = "macos"))]
fn run_act(_: Act) -> io::Result<()> {
    Err(io::Error::other("this needs a Mac with Xcode"))
}

#[cfg(any(target_os = "macos", test))]
fn running(devices: &[Device], on: On) -> io::Result<&Device> {
    if let Some(name) = on.device {
        let device = find(devices, &name)?;

        return match device.state {
            State::Booted => only_ios(device),
            _ => Err(io::Error::other(format!("{} isn't running", device.name))),
        };
    }

    let booted = devices.iter().filter(|device| is_booted(device));
    let booted: Vec<&Device> = booted.collect();

    match booted.as_slice() {
        [device] => only_ios(device),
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

#[cfg(any(target_os = "macos", test))]
fn only_ios(device: &Device) -> io::Result<&Device> {
    match device.platform {
        Platform::Ios => Ok(device),
        Platform::Android => {
            let tool = Sdk::find().and_then(|sdk| sdk.google_tool());

            Err(io::Error::other(android_hint(device, tool.as_deref())))
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn android_hint(device: &Device, tool: Option<&Path>) -> String {
    let Device { name, udid, .. } = device;

    match tool {
        Some(tool) => format!(
            "{name} runs Android, use Google's tool for it:\n  \
             {} --no-metrics layout --flat --no-idle --device={udid}",
            tool.display()
        ),
        None => format!(
            "{name} runs Android, that needs Google's android tool, \
             get it with: rxb sim setup android"
        ),
    }
}

fn devices_or_hint() -> io::Result<Vec<Device>> {
    let devices = device::devices()?;

    if devices.iter().any(|device| device.is_available) {
        Ok(devices)
    } else {
        Err(io::Error::other(NO_DEVICES))
    }
}

fn list_text(devices: &[Device]) -> String {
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

fn is_shut_down(device: &Device) -> bool {
    device.state == State::Shutdown
}

fn is_booted(device: &Device) -> bool {
    device.state == State::Booted
}

fn is_started(device: &Device) -> bool {
    matches!(device.state, State::Booting | State::Booted)
}

fn find_or_ask<'a>(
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

fn open(device: &Device, place: &Place) -> io::Result<()> {
    let is_ready = match device.platform {
        Platform::Ios => device.state != State::Shutdown,
        Platform::Android => device.state == State::Booted,
    };

    if is_ready {
        place.show(device)
    } else {
        place.show(&boot(device)?)
    }
}

fn boot_and_show(device: &Device, place: &Place) -> io::Result<()> {
    let device = boot(device)?;

    if place.is_elsewhere() || io::stdout().is_terminal() {
        place.show(&device)
    } else {
        Ok(())
    }
}

#[cfg(target_os = "macos")]
struct Place(Option<split::Split>);

#[cfg(target_os = "macos")]
impl Place {
    fn new(side: Option<Side>) -> io::Result<Place> {
        side.map(split::Split::new).transpose().map(Place)
    }

    fn is_elsewhere(&self) -> bool {
        self.0.is_some()
    }

    fn show(&self, device: &Device) -> io::Result<()> {
        match &self.0 {
            Some(split) => split.show(device),
            None => open::run(device),
        }
    }
}

#[cfg(not(target_os = "macos"))]
struct Place;

#[cfg(not(target_os = "macos"))]
impl Place {
    fn new(_: Option<Side>) -> io::Result<Place> {
        Ok(Place)
    }

    fn is_elsewhere(&self) -> bool {
        false
    }

    fn show(&self, _: &Device) -> io::Result<()> {
        Err(io::Error::other("this needs a Mac with Xcode"))
    }
}

fn boot(device: &Device) -> io::Result<Device> {
    if device.state == State::Booted {
        writeln!(
            io::stdout(),
            "{} is already booted, id {}",
            device.name,
            device.udid
        )?;

        return Ok(device.clone());
    }

    if device.platform == Platform::Android {
        print(&format!("{} is booting\n", device.name))?;
    }

    let id = device::boot(device)?;
    writeln!(io::stdout(), "{} is booted, id {id}", device.name)?;

    Ok(Device {
        udid: id,
        state: State::Booted,
        ..device.clone()
    })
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
            let device = name.map(str::to_owned);

            running(devices, On { device })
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
    fn an_android_phone_is_left_to_googles_tool() {
        let mut pixel = device("emulator-5554", "Pixel 9", "Android 16", State::Booted);
        pixel.platform = Platform::Android;

        assert_eq!(
            android_hint(&pixel, Some(Path::new("/sdk/bin/android"))),
            "Pixel 9 runs Android, use Google's tool for it:\n  /sdk/bin/android \
             --no-metrics layout --flat --no-idle --device=emulator-5554"
        );
        assert!(android_hint(&pixel, None).ends_with("rxb sim setup android"));
        assert!(only_ios(&pixel).is_err());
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

        let nothing = find_or_ask(&devices[3..], None, is_started, NONE_RUNNING);
        assert_eq!(nothing.unwrap_err().to_string(), NONE_RUNNING);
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
