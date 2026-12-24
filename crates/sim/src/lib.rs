mod android;
mod common;
#[cfg(target_os = "macos")]
mod ios;
#[cfg(not(target_os = "macos"))]
#[path = "no_ios.rs"]
mod ios;

use std::io::{self, IsTerminal, Write};
#[cfg(any(target_os = "macos", test))]
use std::path::Path;

use clap::{Args, Subcommand, ValueEnum};

#[cfg(any(target_os = "macos", test))]
use android::sdk::Sdk;
#[cfg(target_os = "macos")]
use common::{choose::running, open, split};
use common::{
    choose::{
        BOOT_FIRST, devices_or_hint, find_or_ask, is_booted, is_shut_down, is_started, list_text,
    },
    device::{self, Device, Platform, State},
    prompt::print,
    setup,
};
#[cfg(target_os = "macos")]
use ios::act;

const ALL_RUNNING: &str = "every simulator is running already";
const NONE_RUNNING: &str = "no simulator is running";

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
        Act::Ui { wait, on } => act::show(chosen(&devices, on)?, wait.as_deref()),
        Act::Tap { target, hold, on } => act::tap(chosen(&devices, on)?, &target, hold),
        Act::Type { text, on } => act::type_text(chosen(&devices, on)?, &text),
        Act::Swipe { path, on } => act::swipe(chosen(&devices, on)?, &path),
        Act::Press { name, on } => act::press(chosen(&devices, on)?, &name),
    }
}

#[cfg(not(target_os = "macos"))]
fn run_act(_: Act) -> io::Result<()> {
    Err(io::Error::other("this needs a Mac with Xcode"))
}

#[cfg(target_os = "macos")]
fn chosen(devices: &[Device], on: On) -> io::Result<&Device> {
    only_ios(running(devices, on.device)?)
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

    #[test]
    fn an_android_phone_is_left_to_googles_tool() {
        let pixel = Device {
            platform: Platform::Android,
            udid: "emulator-5554".to_owned(),
            name: "Pixel 9".to_owned(),
            runtime: "Android 16".to_owned(),
            state: State::Booted,
            is_available: true,
        };

        assert_eq!(
            android_hint(&pixel, Some(Path::new("/sdk/bin/android"))),
            "Pixel 9 runs Android, use Google's tool for it:\n  /sdk/bin/android \
             --no-metrics layout --flat --no-idle --device=emulator-5554"
        );
        assert!(android_hint(&pixel, None).ends_with("rxb sim setup android"));
        assert!(only_ios(&pixel).is_err());
    }
}
