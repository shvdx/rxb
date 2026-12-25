use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use crate::{
    android::{
        emulator::unreadable,
        sdk::{Image, Sdk, folder_in, property},
    },
    common::create::Memory,
};

pub const STORAGE: &str = "disk.dataPartition.size";
pub const RAM: &str = "hw.ramSize";
pub const USED_CONFIG: &str = "hardware-qemu.ini";
pub const MEBIBYTE: u64 = 1 << 20;

const DATA: &str = "userdata-qemu.img";
const CONFIG: &str = "config.ini";
const EXACT_RAM: &str = "rxb.exact_ram";
const RAISED_RAM: u64 = 4096 * MEBIBYTE;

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

pub fn create(
    phone: &Phone,
    image: &Image,
    (name, memory): (&str, Memory),
    sdk: &Sdk,
) -> io::Result<String> {
    let home = home()?;
    let id = free_id(phone.id, |id| {
        let paths = ["avd", "ini"].map(|end| home.join(format!("{id}.{end}")));

        paths.iter().any(|path| path.exists())
    });

    let folder = home.join(format!("{id}.avd"));
    let pointer = home.join(format!("{id}.ini"));
    let config = config(phone, image, sdk) + &own_config(&id, name, memory);

    fs::create_dir_all(&folder)?;
    fs::write(folder.join(CONFIG), config)?;
    fs::write(pointer, pointer_text(&folder, image))?;

    Ok(id)
}

fn free_id(id: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let numbered = (2..).map(|number| format!("{id}_{number}"));
    let mut ids = [id.to_owned()].into_iter().chain(numbered);

    ids.find(|id| !is_taken(id))
        .unwrap_or_else(|| id.to_owned())
}

fn own_config(id: &str, name: &str, memory: Memory) -> String {
    let Memory { storage_gb, ram_mb } = memory;

    format!(
        "\
AvdId={id}
avd.ini.displayname={name}
{STORAGE}={storage_gb}G
{RAM}={ram_mb}
{EXACT_RAM}=yes
"
    )
}

pub fn config_path(id: &str) -> io::Result<PathBuf> {
    let folder = folder_of(&home()?.join(format!("{id}.ini")))?;

    Ok(folder.join(CONFIG))
}

pub fn read_config(id: &str) -> io::Result<String> {
    let path = config_path(id)?;

    fs::read_to_string(&path).map_err(|err| unreadable(&path, &err))
}

pub fn needs_low_ram(config: &str) -> bool {
    let ram = property(config, RAM).and_then(|ram| bytes_in(ram, MEBIBYTE));
    let is_exact = property(config, EXACT_RAM) == Some("yes");

    is_exact && ram.is_some_and(|ram| ram < RAISED_RAM)
}

pub fn has_data(id: &str) -> io::Result<bool> {
    Ok(config_path(id)?.with_file_name(DATA).exists())
}

pub fn forget_used_config(id: &str) -> io::Result<()> {
    match fs::remove_file(config_path(id)?.with_file_name(USED_CONFIG)) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

pub fn wipe(id: &str) -> io::Result<()> {
    let config = config_path(id)?;
    let folder = config.parent().unwrap_or(&config);

    if !is_phone(folder) {
        return Err(not_a_phone(folder));
    }

    for entry in fs::read_dir(folder)? {
        let path = entry?.path();

        if path == config {
            continue;
        }

        if path.is_dir() && !path.is_symlink() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }

    Ok(())
}

fn not_a_phone(folder: &Path) -> io::Error {
    io::Error::other(format!(
        "{} doesn't look like a phone's folder, nothing was deleted",
        folder.display()
    ))
}

pub fn bytes_in(size: &str, plain_unit: u64) -> Option<u64> {
    let digits = size.trim_end_matches(|letter: char| !letter.is_ascii_digit());
    let number: u64 = digits.parse().ok()?;

    let unit = match size[digits.len()..].to_ascii_lowercase().as_str() {
        "" => plain_unit,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        _ => return None,
    };

    number.checked_mul(unit)
}

pub fn folder_of(pointer: &Path) -> io::Result<PathBuf> {
    let text = fs::read_to_string(pointer).map_err(|err| unreadable(pointer, &err))?;

    Ok(match property(&text, "path") {
        Some(folder) => PathBuf::from(folder),
        None => pointer.with_extension("avd"),
    })
}

pub fn size_of(folder: &Path) -> io::Result<u64> {
    let mut folders = vec![folder.to_owned()];
    let mut size = 0;

    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let found = entry.metadata()?;

            if found.is_dir() {
                folders.push(entry.path());
            } else {
                size += found.len();
            }
        }
    }

    Ok(size)
}

pub fn delete(id: &str) -> io::Result<()> {
    let pointer = home()?.join(format!("{id}.ini"));
    let folder = folder_of(&pointer)?;

    if folder.exists() {
        if !is_phone(&folder) {
            return Err(not_a_phone(&folder));
        }

        fs::remove_dir_all(&folder)?;
    }

    fs::remove_file(pointer)
}

fn is_phone(folder: &Path) -> bool {
    folder.extension().is_some_and(|end| end == "avd") && folder.join(CONFIG).is_file()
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
PlayStore.enabled={has_store}
abi.type={abi}
avd.ini.encoding=UTF-8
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
        has_store = tag.contains("playstore"),
        density = phone.density,
        image_folder = image.folder,
    )
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, process};

    use super::*;

    #[test]
    fn a_phone_has_its_own_name_and_id() {
        let names = PHONES.iter().flat_map(|phone| [phone.name, phone.id]);
        let names: HashSet<&str> = names.collect();

        assert_eq!(names.len(), 2 * PHONES.len());
    }

    #[test]
    fn a_second_phone_gets_its_own_id() {
        let taken = ["pixel_9", "pixel_9_2"];
        let free = |id| free_id(id, |id| taken.contains(&id));

        assert_eq!(free("pixel_9"), "pixel_9_3");
        assert_eq!(free("pixel_9a"), "pixel_9a");
    }

    #[test]
    fn only_phones_made_with_an_exact_ram_get_less_than_usual() {
        let config = |ram: &str| format!("hw.ramSize={ram}\nrxb.exact_ram=yes\n");

        assert!(needs_low_ram(&config("1536")));
        assert!(needs_low_ram(&config("2G")));
        assert!(!needs_low_ram(&config("4096")));
        assert!(!needs_low_ram("hw.ramSize=2048\n"));
    }

    #[test]
    fn a_size_has_a_unit_or_the_usual_one() {
        assert_eq!(bytes_in("6G", 1), Some(6 << 30));
        assert_eq!(bytes_in("800m", 1), Some(800 << 20));
        assert_eq!(bytes_in("4096", 1 << 20), Some(4 << 30));
        assert_eq!(bytes_in("6442450944", 1), Some(6 << 30));

        for wrong in ["", "G", "six", "6x"] {
            assert_eq!(bytes_in(wrong, 1), None);
        }
    }

    #[test]
    fn only_a_phones_folder_is_deleted() {
        let home = env::temp_dir().join(format!("rxb-avd-{}", process::id()));
        let phone = home.join("pixel_9.avd");
        fs::create_dir_all(phone.join("snapshots")).unwrap();

        assert!(!is_phone(&home));
        assert!(!is_phone(&phone));

        fs::write(phone.join("config.ini"), "12345").unwrap();
        fs::write(phone.join("snapshots/ram.bin"), "1234567").unwrap();

        assert!(is_phone(&phone));
        assert_eq!(size_of(&phone).unwrap(), 12);

        fs::remove_dir_all(home).unwrap();
    }
}
