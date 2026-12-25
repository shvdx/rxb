use std::{io, process::Command};

use crate::{
    android,
    common::{
        device::{self, Platform},
        prompt::print,
    },
    ios,
};

pub fn run(platform: Platform, name: Option<&str>) -> io::Result<()> {
    match platform {
        Platform::Ios => ios::setup::run(name),
        Platform::Android => android::setup::run(name),
    }
}

pub fn has_device(platform: Platform) -> io::Result<bool> {
    let devices = device::devices()?;
    let mut own = devices.iter().filter(|device| device.platform == platform);

    Ok(own.any(|device| device.is_available))
}

pub fn print_set_up(platform: Platform, example: &str) -> io::Result<()> {
    let system = match platform {
        Platform::Ios => "iOS",
        Platform::Android => "Android",
    };

    print(&format!(
        "{system} is set up, start a simulator with: rxb sim boot\n\
         To add another one, name it: rxb sim setup {} \"{example}\"\n",
        platform.label()
    ))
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

pub fn print_ready(name: &str) -> io::Result<()> {
    print(&format!("{name} is ready: rxb sim boot \"{name}\"\n"))
}
