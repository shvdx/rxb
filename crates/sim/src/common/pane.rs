use std::{env, io, time::Duration};

use split::{Split, kept_open};

use crate::common::{device::Device, program::answer_within};

const ANSWER_WAIT_MAX: Duration = Duration::from_secs(20);

const PASSED_ON: [&str; 7] = [
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "ANDROID_USER_HOME",
    "ANDROID_EMULATOR_HOME",
    "ANDROID_AVD_HOME",
    "DEVELOPER_DIR",
    "XDG_RUNTIME_DIR",
];

pub fn show(split: &Split, device: &Device) -> io::Result<()> {
    let program = env::current_exe()?;
    let shown = kept_open(&program, &["sim", "open", &device.udid], &PASSED_ON);

    answer_within(&mut split.command(&shown), ANSWER_WAIT_MAX)
        .map(drop)
        .map_err(|err| io::Error::other(format!("could not split the pane: {err}")))
}
