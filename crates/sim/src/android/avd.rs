use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use crate::android::sdk::{Image, Sdk, folder_in};

#[derive(Debug, PartialEq, Eq)]
pub struct Phone {
    pub id: &'static str,
    pub name: &'static str,

    size: (u32, u32),
    density: u32,
}

pub const PHONES: [Phone; 12] = [
    phone("pixel_10_pro", "Pixel 10 Pro", (1280, 2856), 480),
    phone("pixel_10_pro_xl", "Pixel 10 Pro XL", (1344, 2992), 480),
    phone("pixel_10", "Pixel 10", (1080, 2424), 420),
    phone("pixel_10a", "Pixel 10a", (1080, 2424), 420),
    phone("pixel_9_pro", "Pixel 9 Pro", (1280, 2856), 480),
    phone("pixel_9_pro_xl", "Pixel 9 Pro XL", (1344, 2992), 480),
    phone("pixel_9", "Pixel 9", (1080, 2424), 420),
    phone("pixel_9a", "Pixel 9a", (1080, 2424), 420),
    phone("pixel_8_pro", "Pixel 8 Pro", (1344, 2992), 480),
    phone("pixel_8", "Pixel 8", (1080, 2400), 420),
    phone("pixel_8a", "Pixel 8a", (1080, 2400), 420),
    phone("pixel_tablet", "Pixel Tablet", (2560, 1600), 320),
];

const fn phone(id: &'static str, name: &'static str, size: (u32, u32), density: u32) -> Phone {
    Phone {
        id,
        name,
        size,
        density,
    }
}

pub fn home() -> io::Result<PathBuf> {
    if let Some(folder) = folder_in("ANDROID_AVD_HOME") {
        return Ok(folder);
    }

    let named = ["ANDROID_EMULATOR_HOME", "ANDROID_USER_HOME"].map(folder_in);
    let own = env::home_dir().map(|home| home.join(".android"));

    match named.into_iter().chain([own]).flatten().next() {
        Some(folder) => Ok(folder.join("avd")),
        None => Err(io::Error::other("there is no home folder")),
    }
}

pub fn create(phone: &Phone, image: &Image, sdk: &Sdk) -> io::Result<()> {
    let home = home()?;
    let folder = home.join(format!("{}.avd", phone.id));
    let pointer = home.join(format!("{}.ini", phone.id));

    if pointer.exists() || folder.exists() {
        return Err(io::Error::other(format!(
            "{} is set up already but can't be used, see {}",
            phone.name,
            pointer.display()
        )));
    }

    fs::create_dir_all(&folder)?;
    fs::write(folder.join("config.ini"), config(phone, image, sdk))?;

    fs::write(pointer, pointer_text(&folder, image))
}

fn pointer_text(folder: &Path, image: &Image) -> String {
    let folder = folder.display();
    let target = target(image);

    format!("avd.ini.encoding=UTF-8\npath={folder}\ntarget={target}\n")
}

fn target(image: &Image) -> &str {
    image.folder.split('/').nth(1).unwrap_or_default()
}

fn config(phone: &Phone, image: &Image, sdk: &Sdk) -> String {
    let (width, height) = phone.size;
    let (tag, target) = (image.tag, target(image));

    let abi = image.folder.rsplit('/').next().unwrap_or_default();
    let cpu = match abi {
        "arm64-v8a" => "arm64",
        other => other,
    };
    let direction = if width > height {
        "landscape"
    } else {
        "portrait"
    };

    let skin = match sdk.skin(phone.id) {
        Some(folder) => format!("skin.name={}\nskin.path={}", phone.id, folder.display()),
        None => format!("skin.name={width}x{height}\nskin.path=_no_skin"),
    };

    format!(
        "\
AvdId={id}
PlayStore.enabled={has_store}
abi.type={abi}
avd.ini.displayname={name}
avd.ini.encoding=UTF-8
disk.dataPartition.size=6G
hw.accelerometer=yes
hw.audioInput=yes
hw.battery=yes
hw.camera.back=virtualscene
hw.camera.front=emulated
hw.cpu.arch={cpu}
hw.cpu.ncore=4
hw.dPad=no
hw.device.manufacturer=Google
hw.device.name={id}
hw.gps=yes
hw.gpu.enabled=yes
hw.gpu.mode=host
hw.initialOrientation={direction}
hw.keyboard=yes
hw.lcd.density={density}
hw.lcd.height={height}
hw.lcd.width={width}
hw.mainKeys=no
hw.ramSize=2048
hw.sdCard=no
hw.sensors.orientation=yes
hw.sensors.proximity=yes
hw.trackBall=no
image.sysdir.1={image_folder}/
{skin}
tag.id={tag}
target={target}
",
        id = phone.id,
        name = phone.name,
        has_store = tag.contains("playstore"),
        density = phone.density,
        image_folder = image.folder,
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn a_phone_has_its_own_name_and_id() {
        let names = PHONES.iter().flat_map(|phone| [phone.name, phone.id]);
        let names: HashSet<&str> = names.collect();

        assert_eq!(names.len(), 2 * PHONES.len());
    }
}
