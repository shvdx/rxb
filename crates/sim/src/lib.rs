#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod android;
mod common;
#[cfg(target_os = "macos")]
mod ios;
#[cfg(not(target_os = "macos"))]
#[path = "no_ios.rs"]
mod ios;

use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};

use clap::{Args, Subcommand, ValueEnum};

use android::{edit, sdk::Sdk};
use common::{
    choose::{
        NOTHING_DELETED, devices_or_hint, find_or_ask, find_to_delete, is_shut_down, is_started,
        json_text, list_text, running, size_text,
    },
    create::{self, Wish, ram_in, storage_in},
    device::{self, Device, Platform, State},
    prompt::{agrees, print},
    screen::open,
    setup, split,
};
use ios::{NO_DEVICES, act};

const ALL_RUNNING: &str = "every simulator is running already";
const NONE_EDITABLE: &str = "no Android phone is shut down";
const NONE_RUNNING: &str = "no simulator is running";

#[derive(Debug, Subcommand)]
pub enum Cmd {
    Setup {
        platform: Platform,
    },
    Create {
        platform: Platform,
        model: Option<String>,
        #[command(flatten)]
        with: With,
    },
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
    Edit {
        name: Option<String>,
    },
    Delete {
        name: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    #[command(visible_alias = "ls")]
    List {
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Act(Act),
}

#[derive(Debug, Args)]
pub struct With {
    #[arg(long, value_name = "VERSION")]
    os: Option<String>,
    #[arg(long, value_name = "GB", value_parser = storage_in)]
    storage: Option<u32>,
    #[arg(long, value_name = "GB", value_parser = ram_in)]
    ram: Option<u32>,

    #[arg(long, conflicts_with_all = ["model", "storage", "ram"])]
    choices: bool,
    #[arg(long, requires = "choices")]
    all: bool,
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

impl With {
    fn wish(self, model: Option<String>) -> Wish {
        Wish {
            model,
            os: self.os,

            storage_gb: self.storage,
            ram_mb: self.ram,
        }
    }
}

pub fn run(cmd: Cmd) -> io::Result<()> {
    match cmd {
        Cmd::Setup { platform } => setup::run(platform),
        Cmd::Create { platform, with, .. } if with.choices => {
            create::print_choices(platform, with.os.as_deref(), with.all)
        }
        Cmd::Create {
            platform,
            model,
            with,
        } => create::run(platform, &with.wish(model)),
        Cmd::Open { name, split } => {
            let place = Place::new(split)?;
            let devices = devices_or_hint()?;

            open(find_or_ask(&devices, name, |_| true, NO_DEVICES)?, &place)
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
        Cmd::Edit { name } => {
            let devices = devices_or_hint()?;

            edit(find_or_ask(&devices, name, is_editable, NONE_EDITABLE)?)
        }
        Cmd::Delete { name, yes } => delete(find_to_delete(&device::devices()?, name)?, yes),
        Cmd::List { json: true } => {
            writeln!(io::stdout(), "{}", json_text(&device::devices()?))
        }
        Cmd::List { json: false } => print(&list_text(&devices_or_hint()?)),
        Cmd::Act(act) => run_act(act),
    }
}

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

fn chosen(devices: &[Device], on: On) -> io::Result<&Device> {
    only_ios(running(devices, on.device)?)
}

fn only_ios(device: &Device) -> io::Result<&Device> {
    match device.platform {
        Platform::Ios => Ok(device),
        Platform::Android => {
            let tool = Sdk::find().and_then(|sdk| sdk.google_tool());

            Err(io::Error::other(android_hint(device, tool.as_deref())))
        }
    }
}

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

struct Place(Option<split::Split>);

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

    device::shut_down(device)
}

fn is_editable(device: &Device) -> bool {
    device.platform == Platform::Android && device.state == State::Shutdown
}

fn edit(device: &Device) -> io::Result<()> {
    if device.platform == Platform::Ios {
        return Err(io::Error::other(format!(
            "{} has no settings to edit, only Android phones do",
            device.name
        )));
    }

    check_shut_down(device)?;

    edit::edit(device)
}

fn check_shut_down(device: &Device) -> io::Result<()> {
    let name = &device.name;

    match device.state {
        State::Shutdown => Ok(()),
        _ => Err(io::Error::other(format!(
            "{name} is running, shut it down first with: rxb sim shutdown \"{name}\""
        ))),
    }
}

fn delete(device: &Device, is_agreed: bool) -> io::Result<()> {
    let name = &device.name;
    check_shut_down(device)?;

    let question = match size_text(device).as_str() {
        "" => format!("Delete {name} with its apps and data? [y/N] "),
        size => format!("Delete {name} with its apps and data? Frees {size} [y/N] "),
    };

    if !is_agreed && !agrees(&question)? {
        return Err(io::Error::other(NOTHING_DELETED));
    }

    device::delete(device)?;

    writeln!(io::stdout(), "{name} is deleted")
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
            size: None,
            storage: None,
            ram: None,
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
