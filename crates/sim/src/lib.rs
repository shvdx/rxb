#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod android;
mod common;
#[cfg(target_os = "macos")]
mod ios;
#[cfg(not(target_os = "macos"))]
#[path = "no_ios.rs"]
mod ios;

use std::{
    io::{self, IsTerminal},
    path::Path,
};

use clap::{Args, Subcommand, ValueEnum};

use android::{edit, sdk::Sdk};
use common::{
    choose::{
        NOTHING_DELETED, devices_or_hint, find_or_ask, find_to_delete, is_shut_down, is_started,
        json_text, list_text, running, size_text,
    },
    create::{self, Wish},
    device::{self, Device, Platform, State},
    memory::{ram_in, storage_in},
    prompt::{agrees, print},
    screen::open,
    setup, split,
};
use ios::{NO_DEVICES, act};

const ALL_RUNNING: &str = "every simulator is running already";
const NONE_EDITABLE: &str = "no Android phone is shut down";
const NONE_RUNNING: &str = "no simulator is running";

const NAME_OR_ASK: &str = "Name or id, asks which one if you leave it out";
const SPLIT: &str = "Open it in a new pane, in Rex and Ghostty";

#[derive(Debug, Subcommand)]
pub enum Cmd {
    #[command(about = "Check the tools for ios, or download those for android")]
    Setup { platform: Platform },
    #[command(about = "Create a simulator, asks for what you leave out")]
    Create {
        platform: Platform,
        #[arg(help = "Like \"iPhone 17\" or \"Pixel 9\", takes the usual size and newest system")]
        model: Option<String>,
        #[command(flatten)]
        with: With,
    },
    #[command(about = "Show the live screen, boots the simulator if needed")]
    Open {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
        #[arg(long, value_name = "SIDE", help = SPLIT)]
        split: Option<Side>,
    },
    #[command(about = "Like open, but in a script it only boots")]
    Boot {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
        #[arg(long, value_name = "SIDE", help = SPLIT)]
        split: Option<Side>,
    },
    #[command(about = "Shut a running simulator down")]
    Shutdown {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
    },
    #[command(about = "Open an Android phone's settings in git's editor")]
    Edit {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
    },
    #[command(about = "Delete a simulator with its apps and data, asks first")]
    Delete {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
        #[arg(long, help = "Delete without asking")]
        yes: bool,
    },
    #[command(
        visible_alias = "ls",
        about = "List the simulators with state, size, storage, RAM and id"
    )]
    List {
        #[arg(long, help = "Print JSON, sizes in bytes")]
        json: bool,
    },
    #[command(flatten)]
    Act(Act),
}

#[derive(Debug, Args)]
pub struct With {
    #[arg(
        long,
        value_name = "VERSION",
        help = "iOS or Android version, like 26.1 or 16"
    )]
    os: Option<String>,
    #[arg(long, value_name = "GB", value_parser = storage_in, help = "Storage, Android only")]
    storage: Option<u32>,
    #[arg(long, value_name = "GB", value_parser = ram_in, help = "RAM, Android only")]
    ram: Option<u32>,

    #[arg(
        long,
        conflicts_with_all = ["model", "storage", "ram"],
        help = "Print what you can choose from as JSON, creates nothing"
    )]
    choices: bool,
    #[arg(
        long,
        requires = "choices",
        help = "With --choices, also the Android versions you would have to download"
    )]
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
    #[command(about = "Print what's on the screen, with names and positions (iOS)")]
    Ui {
        #[arg(
            long,
            value_name = "TEXT",
            help = "Wait up to 15 s for an app or a text first"
        )]
        wait: Option<String>,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Tap a name, an #id or a position from ui (iOS)")]
    Tap {
        #[arg(
            required = true,
            num_args = 1..=2,
            help = "Like Settings, '#save' or 201 406"
        )]
        target: Vec<String>,
        #[arg(long, value_name = "SECONDS", help = "Press longer, 0.1 to 10")]
        hold: Option<f64>,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Type into the field that has the focus (iOS)")]
    Type {
        text: String,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Swipe in a direction or between two points (iOS)")]
    Swipe {
        #[arg(
            required = true,
            num_args = 1..=4,
            help = "up, down, left, right, or from and to like 300 400 100 400"
        )]
        path: Vec<String>,
        #[command(flatten)]
        on: On,
    },
    #[command(about = "Press a button or a key (iOS)")]
    Press {
        #[arg(help = "home, lock, volume-up, volume-down, action, or a key like enter or cmd+a")]
        name: String,
        #[command(flatten)]
        on: On,
    },
}

#[derive(Debug, Args)]
pub struct On {
    #[arg(
        long,
        short,
        value_name = "NAME",
        help = "Name or id, needed when several are running"
    )]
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
        Cmd::Create {
            platform,
            model,
            with,
        } => create(platform, model, with),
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
        Cmd::List { json: true } => print(&format!("{}\n", json_text(&device::devices()?))),
        Cmd::List { json: false } => print(&list_text(&devices_or_hint()?)),
        Cmd::Act(act) => run_act(act),
    }
}

fn create(platform: Platform, model: Option<String>, with: With) -> io::Result<()> {
    if with.choices {
        create::print_choices(platform, with.os.as_deref(), with.all)
    } else {
        create::run(platform, &with.wish(model))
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
    if device.is_ready() || io::stdout().is_terminal() {
        place.show(device)
    } else {
        place.show(&boot(device)?)
    }
}

fn boot_and_show(device: &Device, place: &Place) -> io::Result<()> {
    if io::stdout().is_terminal() {
        return place.show(device);
    }

    let device = boot(device)?;

    if place.is_elsewhere() {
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
        print(&format!(
            "{} is already booted, id {}\n",
            device.name, device.udid
        ))?;

        return Ok(device.clone());
    }

    if device.platform == Platform::Android {
        print(&format!("{} is booting\n", device.name))?;
    }

    let device = device::boot(device, &|text| print(&format!("{text}\n")))?;
    print(&format!("{} is booted, id {}\n", device.name, device.udid))?;

    Ok(device)
}

fn shut_down(device: &Device) -> io::Result<()> {
    if device.state == State::Shutdown {
        return print(&format!("{} is already shut down\n", device.name));
    }

    print(&format!("{} is shutting down\n", device.name))?;
    device::shut_down(device)?;

    print(&format!("{} is shut down\n", device.name))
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
    check_shut_down(device)?;

    let name = &device.name;
    let question = match size_text(device).as_str() {
        "" => format!("Delete {name} with its apps and data? [y/N] "),
        size => format!("Delete {name} with its apps and data? Frees {size} [y/N] "),
    };

    if !is_agreed && !agrees(&question)? {
        return Err(io::Error::other(NOTHING_DELETED));
    }

    device::delete(device)?;

    print(&format!("{name} is deleted\n"))
}

#[cfg(test)]
mod tests {
    use clap::Command;

    use super::*;

    #[test]
    fn every_command_and_option_says_what_it_does() {
        let sim = Cmd::augment_subcommands(Command::new("sim"));

        for command in sim.get_subcommands() {
            let name = command.get_name();
            assert!(command.get_about().is_some(), "{name}");

            for option in command.get_opts() {
                assert!(option.get_help().is_some(), "{name} {}", option.get_id());
            }
        }
    }

    #[test]
    fn an_android_phone_is_left_to_googles_tool() {
        let pixel = Device {
            state: State::Booted,
            ..Device::sample(Platform::Android, "emulator-5554", "Pixel 9", "Android 16")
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
