use std::io;

use crate::common::{
    act::Act,
    create::System,
    device::Device,
    screen::{
        errands::{Done, Errand},
        phone::Phone,
        skin::Skin,
        toolbar::Item,
    },
};

pub const NO_DEVICES: &str = "there is no simulator yet, create one with: \
    rxb sim create android";

pub fn devices() -> io::Result<Vec<Device>> {
    Ok(Vec::new())
}

pub fn problem() -> Option<String> {
    None
}

pub fn set_up() -> io::Result<()> {
    needs_mac()
}

fn needs_mac<T>() -> io::Result<T> {
    Err(io::Error::other(
        "iOS simulators only run on a Mac, they are part of Apple's Xcode",
    ))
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

pub fn skin(_: &Device) -> io::Result<Skin> {
    needs_mac()
}

pub fn tools() -> io::Result<Vec<Item>> {
    needs_mac()
}

pub fn connect(_: &Device) -> io::Result<Box<dyn Phone>> {
    needs_mac()
}

pub fn run_errand(_: Errand, _: &Device) -> io::Result<Done> {
    needs_mac()
}
