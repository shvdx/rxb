use std::{io, path::Path};

use crate::{
    common::{
        device::Platform,
        machine::free_bytes,
        prompt::{agrees, print},
        units::GIGABYTE,
    },
    platforms,
};

pub fn run(platform: Platform) -> io::Result<()> {
    platforms::set_up(platform)?;

    print(&format!(
        "{} is set up, create a simulator with: rxb sim create {}\n",
        platform.name(),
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
