use std::io;

use clap::ValueEnum;

pub type Say<'a> = &'a dyn Fn(&str) -> io::Result<()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Platform {
    Ios,
    Android,
}

impl Platform {
    pub fn name(self) -> &'static str {
        match self {
            Platform::Ios => "iOS",
            Platform::Android => "Android",
        }
    }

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
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "only Apple has more states")
    )]
    Other(String),
}

impl State {
    pub fn label(&self) -> &str {
        match self {
            State::Shutdown => "shut down",
            State::Booting => "booting",
            State::Booted => "booted",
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
