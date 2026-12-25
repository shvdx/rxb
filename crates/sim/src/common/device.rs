use std::{
    io::{self, Read},
    path::Path,
    process::{Command, Output, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use clap::ValueEnum;

use crate::{
    android::{boot, emulator},
    ios::simctl,
};

const SHUTDOWN_WAIT_MAX: Duration = Duration::from_secs(60);
const SHUTDOWN_CHECK: Duration = Duration::from_millis(300);
const OUTPUT_CHECK: Duration = Duration::from_millis(10);

pub type Say<'a> = &'a dyn Fn(&str) -> io::Result<()>;

type Reading = JoinHandle<io::Result<Vec<u8>>>;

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
        match self.platform {
            Platform::Ios => self.state != State::Shutdown,
            Platform::Android => self.state == State::Booted,
        }
    }
}

#[cfg(test)]
impl Device {
    pub fn sample(platform: Platform, udid: &str, name: &str, runtime: &str) -> Device {
        Device {
            platform,
            udid: udid.to_owned(),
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

pub fn output_within(command: &mut Command, wait_max: Duration) -> io::Result<Output> {
    let started_at = Instant::now();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stdout = child.stdout.take().map(read_all);
    let stderr = child.stderr.take().map(read_all);

    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }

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
    };

    let read = |reader: Option<Reading>| reader.and_then(|reader| reader.join().ok());

    Ok(Output {
        status,
        stdout: read(stdout).unwrap_or(Ok(Vec::new()))?,
        stderr: read(stderr).unwrap_or(Ok(Vec::new()))?,
    })
}

fn read_all(mut pipe: impl Read + Send + 'static) -> Reading {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;

        Ok(bytes)
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_long_output_is_read_whole() {
        let mut command = Command::new("sh");
        command.args(["-c", "head -c 300000 /dev/zero; echo no >&2; exit 3"]);

        let output = output_within(&mut command, Duration::from_secs(20)).unwrap();
        assert_eq!(output.stdout.len(), 300_000);
        assert_eq!(output.stderr, b"no\n");
        assert_eq!(output.status.code(), Some(3));
    }

    #[test]
    fn a_silent_command_is_stopped() {
        let mut command = Command::new("sleep");
        let err = output_within(command.arg("20"), Duration::from_millis(50)).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }
}
