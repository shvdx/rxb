use std::{io, path::Path};

use crate::{
    android,
    common::{
        device::Platform,
        machine::free_bytes,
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

pub fn agrees_to_download(question: &str, folder: &Path) -> io::Result<()> {
    let free_gb = free_bytes(folder)? / GIGABYTE;

    if agrees(&format!("{question} Several GB, {free_gb} GB free [y/N] "))? {
        Ok(())
    } else {
        Err(io::Error::other("nothing was downloaded"))
    }
}
