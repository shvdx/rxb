use std::io;

use crate::common::{act::Act, create::System, device::Device};

pub const NO_DEVICES: &str = "there is no simulator yet, create one with: \
    rxb sim create android";

fn needs_mac<T>() -> io::Result<T> {
    Err(io::Error::other(
        "iOS simulators only run on a Mac, they are part of Apple's Xcode",
    ))
}

pub fn devices() -> io::Result<Vec<Device>> {
    Ok(Vec::new())
}

pub fn problem() -> Option<String> {
    None
}

pub fn set_up() -> io::Result<()> {
    needs_mac()
}

pub fn systems(_: Option<&str>) -> io::Result<Vec<System>> {
    needs_mac()
}

pub fn create(_: &System, _: &str, _: &str) -> io::Result<String> {
    needs_mac()
}

pub fn boot(_: &Device) -> io::Result<()> {
    needs_mac()
}

pub fn shut_down(_: &Device) -> io::Result<()> {
    needs_mac()
}

pub fn delete(_: &Device) -> io::Result<()> {
    needs_mac()
}

pub fn act(_: &Device, _: Act) -> io::Result<()> {
    needs_mac()
}
