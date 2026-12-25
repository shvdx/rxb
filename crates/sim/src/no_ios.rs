use std::io;

pub const NO_DEVICES: &str = "no simulator can run yet, set one up with: rxb sim setup android";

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

pub mod setup {
    use std::io;

    pub fn run(_: Option<&str>) -> io::Result<()> {
        Err(super::needs_mac())
    }
}

pub mod simctl {
    use std::io;

    use crate::common::device::Device;

    pub fn devices() -> io::Result<Vec<Device>> {
        Ok(Vec::new())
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
