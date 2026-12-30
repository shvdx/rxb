use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{
    android::{
        avd::{self, CONFIG},
        boot::running_as,
        emulator::{
            ANSWER_WAIT_MAX, adb, adb_command, parse_running, running_texts, sdk, unreadable,
        },
        sdk::{Sdk, property},
        tools,
    },
    common::{
        device::{Device, Platform, State},
        program::bytes_within,
        screen::{
            errands::{Done, Errand},
            screenshot,
        },
    },
};

const PNG: &[u8] = b"\x89PNG";

pub struct Emulator {
    pub port: u16,
    pub token: String,
    pub look: Look,
}

pub struct Look {
    pub display: (u32, u32),
    pub frame: Option<PathBuf>,
}

pub fn look(device: &Device) -> io::Result<Look> {
    assert!(device.platform == Platform::Android);

    let config = match device.state {
        State::Shutdown => avd::read_config(&device.udid)?,
        _ => avd::read_config(&running_as(device)?.avd)?,
    };

    look_in(&config).map_err(|err| io::Error::other(format!("{}: {err}", device.name)))
}

fn look_in(config: &str) -> io::Result<Look> {
    let side = |name: &str| property(config, name).and_then(|side| side.parse::<u32>().ok());
    let (width, height) = (side("hw.lcd.width"), side("hw.lcd.height"));

    let (Some(width @ 1..), Some(height @ 1..)) = (width, height) else {
        return Err(io::Error::other("its config.ini has no screen size"));
    };

    Ok(Look {
        display: (width, height),
        frame: find_frame(config, &sdk()?),
    })
}

fn find_frame(config: &str, sdk: &Sdk) -> Option<PathBuf> {
    let own = property(config, "skin.path").map(PathBuf::from);
    let own = own.filter(|frame| frame.join("layout").is_file());

    own.or_else(|| sdk.skin(property(config, "hw.device.name")?))
}

pub fn find(device: &Device) -> io::Result<Emulator> {
    assert!(device.platform == Platform::Android);

    for (pid, text) in running_texts()? {
        let is_it = parse_running(&pid, &text).is_some_and(|running| running.serial == device.udid);

        if is_it {
            let emulator = read_emulator(&text)
                .map_err(|err| io::Error::other(format!("{}: {err}", device.name)))?;

            if let Some(frame) = &emulator.look.frame {
                make_room_for_camera(&device.udid, frame)?;
            }

            return Ok(emulator);
        }
    }

    Err(io::Error::other(format!("{} isn't running", device.name)))
}

fn read_emulator(text: &str) -> io::Result<Emulator> {
    let port = property(text, "grpc.port").and_then(|port| port.parse().ok());
    let token = property(text, "grpc.token").filter(|token| !token.is_empty());

    let (Some(port), Some(token)) = (port, token) else {
        return Err(io::Error::other(
            "it was started by another program, shut it down and boot it with rxb",
        ));
    };

    let folder = Path::new(property(text, "avd.dir").unwrap_or_default());
    let path = folder.join(CONFIG);
    let config = fs::read_to_string(&path).map_err(|err| unreadable(&path, &err))?;

    Ok(Emulator {
        port,
        token: token.to_owned(),
        look: look_in(&config)?,
    })
}

fn make_room_for_camera(serial: &str, frame: &Path) -> io::Result<()> {
    let sdk = sdk()?;
    let id = frame.file_name().unwrap_or_default().to_string_lossy();
    let overlays = adb(&sdk, serial, &["shell", "cmd", "overlay", "list"])?;

    for overlay in switched_off(&overlays, &id) {
        let enable = ["shell", "cmd", "overlay", "enable", "--user", "0", overlay];

        adb(&sdk, serial, &enable)?;
    }

    Ok(())
}

fn switched_off<'a>(overlays: &'a str, id: &str) -> Vec<&'a str> {
    let ending = format!(".emulation.{id}");
    let names = overlays
        .lines()
        .filter_map(|line| line.strip_prefix("[ ] "));

    names
        .map(str::trim)
        .filter(|name| name.starts_with("com.android.") && name.ends_with(&ending))
        .collect()
}

pub fn shell(serial: &str) -> io::Result<Command> {
    Ok(adb_command(&sdk()?, serial, &["shell", "-T"]))
}

pub fn run_errand(errand: Errand, device: &Device) -> io::Result<Done> {
    let serial = &device.udid;

    match errand {
        Errand::Screenshot => {
            let path = screenshot::free_path("Emulator", &device.name)?;
            save_screenshot(serial, &path)?;

            return Ok(Done::Saved(path));
        }
        Errand::Rotation => rotate_right(serial)?,
        Errand::Appearance => switch_appearance(serial)?,
        Errand::Direction => {}
    }

    Ok(Done::Switched)
}

fn save_screenshot(serial: &str, path: &Path) -> io::Result<()> {
    let mut command = adb_command(&sdk()?, serial, &["exec-out", "screencap", "-p"]);
    let picture = bytes_within(&mut command, ANSWER_WAIT_MAX)?;

    if picture.starts_with(PNG) {
        fs::write(path, picture)
    } else {
        Err(io::Error::other("Android sent no picture"))
    }
}

fn rotate_right(serial: &str) -> io::Result<()> {
    let answer = adb(&sdk()?, serial, &["emu", "rotate"])?;

    match answer.trim() {
        "OK" => Ok(()),
        other => Err(io::Error::other(format!("the emulator says {other}"))),
    }
}

fn switch_appearance(serial: &str) -> io::Result<()> {
    let sdk = sdk()?;
    let mode = adb(&sdk, serial, &["shell", "cmd", "uimode", "night"])?;

    let next = match mode.trim() {
        "Night mode: yes" => "no",
        other if other.starts_with("Night mode: ") => "yes",
        other => return Err(io::Error::other(format!("Android says {other}"))),
    };

    adb(&sdk, serial, &["shell", "cmd", "uimode", "night", next]).map(drop)
}

pub fn act_hint(device: &Device) -> io::Error {
    let tool = Sdk::find().and_then(|sdk| sdk.google_tool());

    io::Error::other(hint(device, tool.as_deref()))
}

fn hint(device: &Device, tool: Option<&Path>) -> String {
    let Device { name, udid, .. } = device;

    match tool {
        Some(tool) => format!(
            "{name} runs Android, use Google's tool for it:\n  \
             {} --no-metrics layout --flat --no-idle --device={udid}",
            tool.display()
        ),
        None => format!(
            "{name} runs Android, that needs Google's android tool, {}",
            tools::how_to_get()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overlays_of_a_phone_are_found_when_off() {
        let list = "android\n[x] com.android.internal.emulation.pixel_9\n\
                    [ ] com.android.systemui.emulation.pixel_9\n\
                    [ ] com.android.internal.emulation.pixel_9_pro\n--- a\n";

        assert_eq!(
            switched_off(list, "pixel_9"),
            ["com.android.systemui.emulation.pixel_9"]
        );
        assert_eq!(switched_off(list, "pixel_8"), [""; 0]);
    }

    #[test]
    fn an_android_phone_is_left_to_googles_tool() {
        let pixel = Device {
            state: State::Booted,
            ..Device::sample(Platform::Android, "emulator-5554", "Pixel 9", "Android 16")
        };

        assert_eq!(
            hint(&pixel, Some(Path::new("/sdk/bin/android"))),
            "Pixel 9 runs Android, use Google's tool for it:\n  /sdk/bin/android \
             --no-metrics layout --flat --no-idle --device=emulator-5554"
        );
        assert!(hint(&pixel, None).ends_with(tools::how_to_get()));
    }
}
