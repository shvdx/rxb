use std::io;

pub const NO_DEVICES: &str = "there is no simulator here, rxb can only show them on a Mac";
pub const NO_DOWNLOAD: &str = "simulators need a Mac, here rxb can't show a phone \
    or download Android's tools";

fn needs_mac() -> io::Error {
    io::Error::other("iOS simulators need a Mac")
}

pub mod act {
    use std::io;

    use crate::common::device::Device;

    pub fn show(_: &Device, _: Option<&str>) -> io::Result<()> {
        Err(super::needs_mac())
    }

    pub fn tap(_: &Device, _: &[String], _: Option<f64>) -> io::Result<()> {
        Err(super::needs_mac())
    }

    pub fn type_text(_: &Device, _: &str) -> io::Result<()> {
        Err(super::needs_mac())
    }

    pub fn swipe(_: &Device, _: &[String]) -> io::Result<()> {
        Err(super::needs_mac())
    }

    pub fn press(_: &Device, _: &str) -> io::Result<()> {
        Err(super::needs_mac())
    }
}

pub mod create {
    use std::io;

    use crate::common::create::System;

    pub fn systems(_: Option<&str>) -> io::Result<Vec<System>> {
        Err(super::needs_mac())
    }

    pub fn add(_: &System, _: &str, _: &str) -> io::Result<String> {
        Err(super::needs_mac())
    }
}

pub mod setup {
    use std::io;

    pub fn check_tools() -> io::Result<()> {
        Err(super::needs_mac())
    }
}

pub mod simctl {
    use std::io;

    use crate::common::device::Device;

    pub fn devices() -> io::Result<Vec<Device>> {
        Ok(Vec::new())
    }

    pub fn problem() -> Option<String> {
        None
    }

    pub fn boot(_: &Device) -> io::Result<()> {
        Err(super::needs_mac())
    }

    pub fn shut_down(_: &Device) -> io::Result<()> {
        Err(super::needs_mac())
    }

    pub fn delete(_: &Device) -> io::Result<()> {
        Err(super::needs_mac())
    }
}
