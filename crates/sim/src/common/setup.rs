use std::{io, process::Command};

use crate::{
    android,
    common::{device::Platform, prompt::print},
    ios,
};

pub fn run(platform: Platform, name: Option<&str>) -> io::Result<()> {
    match platform {
        Platform::Ios => ios::setup::run(name),
        Platform::Android => android::setup::run(name),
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

pub fn print_ready(name: &str) -> io::Result<()> {
    print(&format!("{name} is ready: rxb sim boot \"{name}\"\n"))
}
