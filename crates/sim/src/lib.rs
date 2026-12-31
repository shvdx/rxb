mod android;
mod common;
#[cfg(target_os = "macos")]
mod ios;
#[cfg(not(target_os = "macos"))]
mod no_ios;
mod platforms;

use std::io::{self, ErrorKind, IsTerminal};

use clap::{Args, Subcommand};
use ratatui::crossterm::terminal::size;

use android::edit;
use common::{
    act::Act,
    choose::{
        NOTHING_DELETED, devices_or_hint, find_or_ask, find_to_delete, is_shut_down, is_started,
        json_text, list_text, running, size_text,
    },
    create::{self, Wish},
    device::{Device, Platform, State},
    memory::{ram_in, storage_in},
    pane,
    prompt::{agrees, print, print_result},
    screen::open,
    setup,
};
use platforms::NO_DEVICES;
use split::{Side, Split};

const ALL_RUNNING: &str = "every simulator is running already";
const NONE_EDITABLE: &str = "no Android phone is shut down";
const NEEDS_TERMINAL: &str = "the live screen needs a terminal, to only start the simulator use: \
    rxb sim boot";
const NONE_RUNNING: &str = "no simulator is running";

const NAME_OR_ASK: &str = "Name or id, asks which one if you leave it out";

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
        #[arg(long, value_name = "SIDE", help = split::HELP)]
        split: Option<Side>,
    },
    #[command(about = "Like open, but in a script it only boots")]
    Boot {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
        #[arg(long, value_name = "SIDE", help = split::HELP)]
        split: Option<Side>,
    },
    #[command(about = "Shut a running simulator down")]
    Shutdown {
        #[arg(help = NAME_OR_ASK)]
        name: Option<String>,
    },
    #[command(about = "Open an Android phone's settings in your editor")]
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

struct Place(Option<Split>);

impl Place {
    fn new(side: Option<Side>) -> io::Result<Place> {
        side.map(Split::new).transpose().map(Place)
    }

    fn is_elsewhere(&self) -> bool {
        self.0.is_some()
    }

    fn show(&self, device: &Device) -> io::Result<()> {
        match &self.0 {
            Some(split) => pane::show(split, device),
            None => open::run(device),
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
        Cmd::Delete { name, yes } => delete(find_to_delete(&platforms::devices()?, name)?, yes),
        Cmd::List { json: true } => {
            print_result(&format!("{}\n", json_text(&platforms::devices()?)))
        }
        Cmd::List { json: false } => print_result(&list_text(&devices_or_hint()?, columns())),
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

fn open(device: &Device, place: &Place) -> io::Result<()> {
    let is_in_terminal = io::stdout().is_terminal();

    if !is_in_terminal && !place.is_elsewhere() {
        return Err(io::Error::other(NEEDS_TERMINAL));
    }

    if device.is_ready() || is_in_terminal {
        place.show(device)
    } else {
        place.show(&boot(device)?)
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

    let device = platforms::boot(device, &|text| print(&format!("{text}\n")))?;
    print(&format!("{} is booted, id {}\n", device.name, device.udid))?;

    Ok(device)
}

fn boot_and_show(device: &Device, place: &Place) -> io::Result<()> {
    if io::stdout().is_terminal() {
        match place.show(device) {
            Err(err) if err.kind() == ErrorKind::Unsupported => eprintln!("rxb: {err}"),
            shown => return shown,
        }
    }

    let device = boot(device)?;

    if place.is_elsewhere() {
        place.show(&device)
    } else {
        Ok(())
    }
}

fn shut_down(device: &Device) -> io::Result<()> {
    if device.state == State::Shutdown {
        return print(&format!("{} is already shut down\n", device.name));
    }

    print(&format!("{} is shutting down\n", device.name))?;
    platforms::shut_down(device)?;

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

    platforms::delete(device)?;

    print(&format!("{name} is deleted\n"))
}

fn columns() -> Option<usize> {
    let (columns, _) = size().ok().filter(|_| io::stdout().is_terminal())?;

    (columns > 0).then_some(columns.into())
}

fn run_act(act: Act) -> io::Result<()> {
    let devices = devices_or_hint()?;

    platforms::act(running(&devices, act.device())?, act)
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
}
