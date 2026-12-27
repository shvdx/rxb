use std::{
    io, thread,
    time::{Duration, Instant},
};

use serde_json::Value;

#[cfg(target_os = "macos")]
use crate::ios;
#[cfg(not(target_os = "macos"))]
use crate::no_ios as ios;
use crate::{
    android,
    common::{
        act::Act,
        create::{System, Wish},
        device::{Device, Platform, Say, State},
        screen::{
            errands::{Done, Errand},
            phone::Phone,
            skin::Skin,
            toolbar::Item,
        },
    },
};

pub use ios::NO_DEVICES;

const SHUTDOWN_WAIT_MAX: Duration = Duration::from_secs(60);
const SHUTDOWN_CHECK: Duration = Duration::from_millis(300);

pub fn devices() -> io::Result<Vec<Device>> {
    let mut devices = android::emulator::devices()?;
    devices.extend(ios::devices()?);

    Ok(devices)
}

pub fn problem() -> Option<String> {
    ios::problem()
}

pub fn set_up(platform: Platform) -> io::Result<()> {
    match platform {
        Platform::Ios => ios::set_up(),
        Platform::Android => android::setup::ensure_all(),
    }
}

pub fn systems(platform: Platform, wish: &Wish) -> io::Result<Vec<System>> {
    match platform {
        Platform::Ios => ios::systems(wish.os.as_deref()),
        Platform::Android => android::create::systems_for(wish),
    }
}

pub fn systems_to_choose(
    platform: Platform,
    os: Option<&str>,
    is_all: bool,
) -> io::Result<Vec<System>> {
    match platform {
        Platform::Ios => ios::systems(os),
        Platform::Android => android::create::systems(is_all || os.is_some()),
    }
}

pub fn memory_to_choose(platform: Platform) -> io::Result<(Value, Value)> {
    match platform {
        Platform::Ios => Ok((Value::Null, Value::Null)),
        Platform::Android => android::create::memory_choices(),
    }
}

pub fn create(
    platform: Platform,
    system: &System,
    model: &str,
    name: &str,
    wish: &Wish,
) -> io::Result<String> {
    match platform {
        Platform::Ios => ios::create(system, model, name),
        Platform::Android => android::create::add(system, model, name, wish),
    }
}

pub fn boot(device: &Device, say: Say) -> io::Result<Device> {
    let udid = match device.platform {
        Platform::Ios => ios::boot(device).map(|()| device.udid.clone())?,
        Platform::Android => android::boot::boot(device, say)?,
    };

    Ok(Device {
        udid,
        state: State::Booted,
        ..device.clone()
    })
}

pub fn shut_down(device: &Device) -> io::Result<()> {
    match device.platform {
        Platform::Ios => ios::shut_down(device),
        Platform::Android => android::boot::shut_down(device),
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
        Platform::Ios => ios::delete(device),
        Platform::Android => android::boot::delete(device),
    }
}

pub fn act(device: &Device, act: Act) -> io::Result<()> {
    match device.platform {
        Platform::Ios => ios::act(device, act),
        Platform::Android => Err(android::live::act_hint(device)),
    }
}

pub fn skin(device: &Device) -> io::Result<Skin> {
    match device.platform {
        Platform::Ios => ios::skin(device),
        Platform::Android => android::skin::skin(&android::live::look(device)?),
    }
}

pub fn tools(platform: Platform) -> io::Result<Vec<Item>> {
    match platform {
        Platform::Ios => ios::tools(),
        Platform::Android => android::icons::tools(),
    }
}

pub fn connect(device: &Device) -> io::Result<Box<dyn Phone>> {
    match device.platform {
        Platform::Ios => ios::connect(device),
        Platform::Android => Ok(Box::new(android::phone::AndroidPhone::connect(device)?)),
    }
}

pub fn run_errand(errand: Errand, device: &Device) -> io::Result<Done> {
    match device.platform {
        Platform::Ios => ios::run_errand(errand, device),
        Platform::Android => android::live::run_errand(errand, device),
    }
}
