use std::{
    io,
    path::Path,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use clap::ValueEnum;

use crate::{emulator, simctl};

const OUTPUT_CHECK: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Platform {
    Ios,
    Android,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Shutdown,
    Booting,
    Booted,
    ShuttingDown,
    Other(String),
}

impl State {
    pub fn label(&self) -> &str {
        match self {
            State::Shutdown => "shut down",
            State::Booting => "booting",
            State::Booted => "booted",
            State::ShuttingDown => "shutting down",
            State::Other(name) => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub platform: Platform,
    pub udid: String,
    pub name: String,
    pub runtime: String,

    pub state: State,
    pub is_available: bool,
}

pub fn devices() -> io::Result<Vec<Device>> {
    let mut devices = simctl::devices()?;
    devices.extend(emulator::devices()?);

    Ok(devices)
}

pub fn boot(device: &Device) -> io::Result<String> {
    match device.platform {
        Platform::Ios => simctl::boot(device).map(|()| device.udid.clone()),
        Platform::Android => emulator::boot(device),
    }
}

pub fn shut_down(device: &Device) -> io::Result<()> {
    match device.platform {
        Platform::Ios => simctl::shut_down(device),
        Platform::Android => emulator::shut_down(device),
    }
}

pub fn output_within(command: &mut Command, wait_max: Duration) -> io::Result<Output> {
    let started_at = Instant::now();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    while child.try_wait()?.is_none() {
        if started_at.elapsed() >= wait_max {
            child.kill()?;
            child.wait()?;

            let program = Path::new(command.get_program()).file_name();
            let program = program.unwrap_or_default().to_string_lossy();
            let seconds = wait_max.as_secs();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{program} gave no answer in {seconds} s"),
            ));
        }

        thread::sleep(OUTPUT_CHECK);
    }

    child.wait_with_output()
}
