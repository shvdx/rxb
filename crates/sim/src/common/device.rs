use std::{
    io, thread,
    time::{Duration, Instant},
};

use clap::ValueEnum;

use crate::{
    android::{boot, emulator},
    ios::simctl,
};

const SHUTDOWN_WAIT_MAX: Duration = Duration::from_secs(60);
const SHUTDOWN_CHECK: Duration = Duration::from_millis(300);

pub type Say<'a> = &'a dyn Fn(&str) -> io::Result<()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Platform {
    Ios,
    Android,
}

impl Platform {
    pub fn label(self) -> &'static str {
        match self {
            Platform::Ios => "ios",
            Platform::Android => "android",
        }
    }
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
    pub alias: Option<String>,
    pub name: String,
    pub runtime: String,

    pub state: State,
    pub is_available: bool,

    pub size: Option<u64>,
    pub storage: Option<u64>,
    pub ram: Option<u64>,
}

impl Device {
    pub fn is_ready(&self) -> bool {
        self.state == State::Booted
    }
}

#[cfg(test)]
impl Device {
    pub fn sample(platform: Platform, udid: &str, name: &str, runtime: &str) -> Device {
        Device {
            platform,
            udid: udid.to_owned(),
            alias: None,
            name: name.to_owned(),
            runtime: runtime.to_owned(),

            state: State::Shutdown,
            is_available: true,

            size: None,
            storage: None,
            ram: None,
        }
    }
}

pub fn devices() -> io::Result<Vec<Device>> {
    let mut devices = emulator::devices()?;
    devices.extend(simctl::devices()?);

    Ok(devices)
}

pub fn boot(device: &Device, say: Say) -> io::Result<Device> {
    let udid = match device.platform {
        Platform::Ios => simctl::boot(device).map(|()| device.udid.clone())?,
        Platform::Android => boot::boot(device, say)?,
    };

    Ok(Device {
        udid,
        state: State::Booted,
        ..device.clone()
    })
}

pub fn shut_down(device: &Device) -> io::Result<()> {
    match device.platform {
        Platform::Ios => simctl::shut_down(device),
        Platform::Android => boot::shut_down(device),
    }
}

pub fn wait_until_shut_down(device: &Device) -> io::Result<()> {
    let started_at = Instant::now();

    while is_up(device)? {
        if started_at.elapsed() >= SHUTDOWN_WAIT_MAX {
            return Err(io::Error::other(format!(
                "{} doesn't shut down",
                device.name
            )));
        }

        thread::sleep(SHUTDOWN_CHECK);
    }

    Ok(())
}

fn is_up(device: &Device) -> io::Result<bool> {
    let devices = devices()?;
    let mut same = devices.iter().filter(|now| now.udid == device.udid);

    Ok(same.any(|now| now.state != State::Shutdown))
}

pub fn delete(device: &Device) -> io::Result<()> {
    assert!(device.state == State::Shutdown);

    match device.platform {
        Platform::Ios => simctl::delete(device),
        Platform::Android => boot::delete(device),
    }
}
