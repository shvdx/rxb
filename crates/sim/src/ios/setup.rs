use std::io;

use crate::ios::simctl;

pub fn check_tools() -> io::Result<()> {
    simctl::check_installed().map_err(|err| {
        io::Error::other(format!(
            "iOS simulators need Xcode: {err}\n\
             Get it from the App Store and open it once. If it's there already, select it with: \
             sudo xcode-select -s /Applications/Xcode.app"
        ))
    })?;

    simctl::models().map(drop)
}
