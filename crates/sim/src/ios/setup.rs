use std::io;

use crate::ios::simctl;

pub fn check_tools() -> io::Result<()> {
    if !simctl::is_installed() {
        return Err(io::Error::other(
            "iOS simulators need Xcode, get it from the App Store and open it once",
        ));
    }

    simctl::models().map(drop)
}
