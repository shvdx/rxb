use std::{env, io, path::PathBuf, process::Command};

use crate::{
    android,
    common::{
        device::Platform,
        prompt::{agrees, print},
        units::GIGABYTE,
    },
    ios,
};

pub fn run(platform: Platform) -> io::Result<()> {
    let system = match platform {
        Platform::Ios => {
            ios::setup::check_tools()?;
            "iOS"
        }
        Platform::Android => {
            android::setup::ensure_all()?;
            "Android"
        }
    };

    print(&format!(
        "{system} is set up, create a simulator with: rxb sim create {}\n",
        platform.label()
    ))
}

pub fn agrees_to_download(question: &str) -> io::Result<()> {
    let free_gb = free_bytes()? / GIGABYTE;

    if agrees(&format!("{question} Several GB, {free_gb} GB free [y/N] "))? {
        Ok(())
    } else {
        Err(io::Error::other("nothing was downloaded"))
    }
}

pub fn free_bytes() -> io::Result<u64> {
    let home = env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let output = Command::new("df").args(["-k", "-P"]).arg(home).output()?;
    let text = String::from_utf8_lossy(&output.stdout);

    let row = text.lines().nth(1).unwrap_or_default();
    let free_kb = row.split_whitespace().nth(3).map(str::parse::<u64>);

    match free_kb {
        Some(Ok(free_kb)) => Ok(free_kb * 1024),
        _ => Err(io::Error::other("could not read the free disk space")),
    }
}
