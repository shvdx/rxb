use std::io;

fn needs_mac() -> io::Error {
    io::Error::other("iOS simulators need a Mac")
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
}
