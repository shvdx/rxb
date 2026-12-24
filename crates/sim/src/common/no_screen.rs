pub mod open {
    use std::io;

    use crate::common::device::Device;

    pub fn run(_: &Device) -> io::Result<()> {
        Err(io::Error::other("showing a phone needs a Mac"))
    }
}
