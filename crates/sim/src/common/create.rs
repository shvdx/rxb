use std::{io, process::Command};

use serde_json::{Value, json};

use crate::{
    android,
    common::{
        device::{self, Device, Platform},
        prompt::{ask, index_in, print},
        setup::free_bytes,
    },
    ios,
};

const SHOWN_MAX: usize = 10;

const STORAGE_MIN_GB: u32 = 6;
const STORAGE_MAX_GB: u32 = 1024;
const STORAGE_OFFERED_GB: u32 = 64;
const STORAGE_USUAL_GB: u32 = 6;

const RAM_MIN_MB: u32 = 1024;
const RAM_MAX_GB: u32 = 128;
const RAM_USUAL_MB: u32 = 4096;
const MAC_RAM_USUAL: u64 = 16 * GIBIBYTE;

const GIBIBYTE: u64 = 1 << 30;
const GIGABYTE: u64 = 1_000_000_000;
const DOWNLOAD_BYTES: u64 = 6 * GIGABYTE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct System {
    pub name: String,
    pub version: String,
    pub id: String,

    pub is_installed: bool,
    pub models: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Wish {
    pub model: Option<String>,
    pub os: Option<String>,

    pub storage_gb: Option<u32>,
    pub ram_mb: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub storage_gb: u32,
    pub ram_mb: u32,
}

pub fn run(platform: Platform, wish: &Wish) -> io::Result<()> {
    if platform == Platform::Ios && (wish.storage_gb.is_some() || wish.ram_mb.is_some()) {
        return Err(io::Error::other(
            "iOS simulators share the Mac's disk and memory, --storage and --ram are for Android",
        ));
    }

    let systems = systems(platform, wish)?;
    let system = find_system(&systems, wish)?;
    let model = match &wish.model {
        Some(name) => find_model(system, name)?,
        None => &system.models[pick(&model_question(system, &systems), &system.models)?],
    };

    let devices = device::devices()?;
    let name = free_name(model, &system.name, &devices);

    let id = match platform {
        Platform::Ios => ios::create::add(system, model, &name)?,
        Platform::Android => {
            let memory = memory(wish)?;
            print_warnings(memory, system, free_bytes()?)?;

            android::create::add(system, model, &name, memory)?
        }
    };

    print_ready(&name, &id, &devices)
}

fn systems(platform: Platform, wish: &Wish) -> io::Result<Vec<System>> {
    if platform == Platform::Ios {
        return ios::create::systems(wish.os.as_deref());
    }

    android::setup::ensure_tools()?;
    let installed = android::create::systems(false)?;

    let is_enough = match &wish.os {
        Some(os) => installed.iter().any(|system| has_version(system, os)),
        None => wish.model.is_some(),
    };

    if is_enough {
        return Ok(installed);
    }

    match android::create::systems(true) {
        Err(err) if wish.os.is_none() => {
            print(&format!(
                "only installed versions, no list from Google: {err}\n"
            ))?;

            Ok(installed)
        }
        all => all,
    }
}

pub fn has_version(system: &System, version: &str) -> bool {
    match system.version.strip_prefix(version) {
        Some(rest) => rest.is_empty() || rest.starts_with('.'),
        None => false,
    }
}

fn find_system<'a>(systems: &'a [System], wish: &Wish) -> io::Result<&'a System> {
    assert!(!systems.is_empty());

    if let Some(os) = &wish.os {
        let found = systems.iter().find(|system| has_version(system, os));

        return found.ok_or_else(|| {
            let names: Vec<&str> = systems.iter().map(|system| &*system.name).collect();

            io::Error::other(format!("there is no {os}, only {}", names.join(", ")))
        });
    }

    if let Some(model) = &wish.model {
        let mut able = systems
            .iter()
            .filter(|system| model_in(system, model).is_some());

        return able.next().ok_or_else(|| unknown_model(model));
    }

    let labels: Vec<String> = systems.iter().map(label).collect();

    Ok(&systems[pick("Which system?", &labels)?])
}

fn label(system: &System) -> String {
    match system.is_installed {
        true => format!("{}   installed", system.name),
        false => system.name.clone(),
    }
}

fn model_question(system: &System, systems: &[System]) -> String {
    match systems.len() {
        1 => format!(
            "Which model? It gets {}, for another version add --os",
            system.name
        ),
        _ => "Which model?".to_owned(),
    }
}

fn find_model<'a>(system: &'a System, name: &str) -> io::Result<&'a String> {
    model_in(system, name).ok_or_else(|| {
        io::Error::other(format!(
            "{} runs no model called {name}, leave the name out to see them",
            system.name
        ))
    })
}

fn model_in<'a>(system: &'a System, name: &str) -> Option<&'a String> {
    let mut models = system.models.iter();

    models.find(|model| model.eq_ignore_ascii_case(name))
}

fn unknown_model(name: &str) -> io::Error {
    io::Error::other(format!(
        "no installed system runs a model called {name}, leave the name out to see them"
    ))
}

fn pick(question: &str, options: &[String]) -> io::Result<usize> {
    if options.len() == 1 {
        return Ok(0);
    }

    let shown = options.len().min(SHOWN_MAX);
    print(&format!("{question}\n{}", menu(&options[..shown], 1)))?;

    if shown == options.len() {
        return index_of(options, &ask("number or name [1]: ")?);
    }

    let more = options.len() - shown;
    let answer = ask(&format!("number, name, or all for {more} more [1]: "))?;

    if !answer.eq_ignore_ascii_case("all") {
        return index_of(options, &answer);
    }

    print(&menu(&options[shown..], shown + 1))?;

    index_of(options, &ask("number or name [1]: ")?)
}

fn menu(options: &[String], first: usize) -> String {
    let lines = options.iter().enumerate().map(|(index, option)| {
        let number = first + index;

        format!("  {number:>2}  {option}\n")
    });

    lines.collect()
}

fn index_of(options: &[String], answer: &str) -> io::Result<usize> {
    assert!(!options.is_empty());

    if let Some(index) = index_in(answer, options.len())? {
        return Ok(index);
    }

    let mut options = options.iter();

    options
        .position(|option| option.eq_ignore_ascii_case(answer))
        .ok_or_else(|| io::Error::other(format!("{answer} is not in the list")))
}

fn memory(wish: &Wish) -> io::Result<Memory> {
    let is_asked = wish.model.is_none();

    let storage_gb = match wish.storage_gb {
        Some(storage_gb) => storage_gb,
        None if is_asked => {
            let question = format!("Storage in GB, from {STORAGE_MIN_GB} [{STORAGE_USUAL_GB}]: ");

            ask_size(&question, STORAGE_USUAL_GB, storage_in)?
        }
        None => STORAGE_USUAL_GB,
    };

    let ram_mb = match wish.ram_mb {
        Some(ram_mb) => ram_mb,
        None if is_asked => {
            let (least, usual) = (gigabytes(RAM_MIN_MB), gigabytes(RAM_USUAL_MB));
            let question = format!("RAM in GB, from {least} [{usual}]: ");

            ask_size(&question, RAM_USUAL_MB, ram_in)?
        }
        None => RAM_USUAL_MB,
    };

    Ok(Memory { storage_gb, ram_mb })
}

fn ask_size(
    question: &str,
    usual: u32,
    parse: impl Fn(&str) -> Result<u32, String>,
) -> io::Result<u32> {
    match ask(question)?.as_str() {
        "" => Ok(usual),
        answer => parse(answer).map_err(io::Error::other),
    }
}

pub fn storage_in(text: &str) -> Result<u32, String> {
    let range = STORAGE_MIN_GB..=STORAGE_MAX_GB;
    let megabytes = megabytes_in(text).filter(|megabytes| megabytes % 1024 == 0);

    megabytes
        .map(|megabytes| megabytes / 1024)
        .filter(|gigabytes| range.contains(gigabytes))
        .ok_or_else(|| {
            format!("{text} is not a whole number from {STORAGE_MIN_GB} to {STORAGE_MAX_GB} GB")
        })
}

pub fn ram_in(text: &str) -> Result<u32, String> {
    let range = RAM_MIN_MB..=RAM_MAX_GB * 1024;
    let megabytes = megabytes_in(text).filter(|megabytes| range.contains(megabytes));

    megabytes.ok_or_else(|| {
        let least = gigabytes(RAM_MIN_MB);

        format!("{text} is not a number from {least} to {RAM_MAX_GB} GB")
    })
}

fn megabytes_in(text: &str) -> Option<u32> {
    let text = text.trim().to_ascii_lowercase();

    let (number, unit) = match text.strip_suffix("mb") {
        Some(number) => (number, 1.0),
        None => (text.strip_suffix("gb").unwrap_or(&text), 1024.0),
    };
    let megabytes = number.trim().parse::<f64>().ok()? * unit;

    let is_possible = (1.0..=f64::from(u32::MAX)).contains(&megabytes);
    is_possible.then_some(megabytes as u32)
}

fn gigabytes(megabytes: u32) -> f64 {
    f64::from(megabytes) / 1024.0
}

fn ram_offered_gb() -> u32 {
    let half = mac_ram() / 2 / GIBIBYTE;

    u32::try_from(half)
        .unwrap_or(u32::MAX / 1024)
        .max(RAM_USUAL_MB / 1024)
}

fn mac_ram() -> u64 {
    let output = Command::new("sysctl").args(["-n", "hw.memsize"]).output();
    let text = output.map(|output| output.stdout).unwrap_or_default();

    String::from_utf8_lossy(&text)
        .trim()
        .parse()
        .unwrap_or(MAC_RAM_USUAL)
}

fn print_warnings(memory: Memory, system: &System, free: u64) -> io::Result<()> {
    let download = match system.is_installed {
        true => 0,
        false => DOWNLOAD_BYTES,
    };

    if first_start_bytes(memory.storage_gb) + download > free {
        print(&format!("Warning: {}\n", storage_warning(free)))?;
    }

    if memory.ram_mb > ram_offered_gb() * 1024 {
        print(&format!("Warning: {}\n", ram_warning()))?;
    }

    Ok(())
}

fn storage_warning(free: u64) -> String {
    format!("it may not start, your Mac has {} GB free", free / GIGABYTE)
}

fn ram_warning() -> String {
    format!(
        "it may be slow or not start, your Mac has {} GB",
        mac_ram() / GIBIBYTE
    )
}

fn first_start_bytes(storage_gb: u32) -> u64 {
    u64::from(storage_gb) * GIBIBYTE * 12 / 10
}

fn free_name(model: &str, runtime: &str, devices: &[Device]) -> String {
    let same = devices.iter().filter(|device| device.runtime == runtime);
    let taken: Vec<&str> = same.map(|device| &*device.name).collect();

    let numbered = (2..).map(|number| format!("{model} ({number})"));
    let mut names = [model.to_owned()].into_iter().chain(numbered);

    names
        .find(|name| !taken.contains(&name.as_str()))
        .unwrap_or_else(|| model.to_owned())
}

fn print_ready(name: &str, id: &str, devices: &[Device]) -> io::Result<()> {
    let is_shared = devices.iter().any(|device| device.name == name);
    let handle = if is_shared { id } else { name };

    print(&format!("{name} is ready: rxb sim open \"{handle}\"\n"))
}

pub fn print_choices(platform: Platform, os: Option<&str>, is_all: bool) -> io::Result<()> {
    let mut systems = match platform {
        Platform::Ios => ios::create::systems(os)?,
        Platform::Android => android::create::systems(is_all || os.is_some())?,
    };

    if let Some(os) = os {
        systems.retain(|system| has_version(system, os));
    }

    let list = systems.iter().map(|system| {
        json!({
            "name": system.name,
            "version": system.version,
            "is_installed": system.is_installed,
            "models": system.models,
        })
    });
    let list: Vec<_> = list.collect();

    let (storage, ram) = match platform {
        Platform::Ios => (Value::Null, Value::Null),
        Platform::Android => {
            let free = free_bytes()?;

            (
                json!({
                    "least": STORAGE_MIN_GB,
                    "most": storage_that_fits(free),
                    "usual": STORAGE_USUAL_GB,
                    "warning": storage_warning(free),
                }),
                json!({
                    "least": gigabytes(RAM_MIN_MB),
                    "most": ram_offered_gb(),
                    "usual": gigabytes(RAM_USUAL_MB),
                    "warning": ram_warning(),
                }),
            )
        }
    };

    print(&format!(
        "{}\n",
        json!({"systems": list, "storage_gb": storage, "ram_gb": ram})
    ))
}

fn storage_that_fits(free: u64) -> u32 {
    let fits = |storage: &u32| first_start_bytes(*storage) <= free;

    (0..=STORAGE_OFFERED_GB).rev().find(fits).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::device::State;

    fn system(name: &str, version: &str, is_installed: bool, models: &[&str]) -> System {
        System {
            name: name.to_owned(),
            version: version.to_owned(),
            id: String::new(),
            is_installed,
            models: models.iter().map(|model| model.to_string()).collect(),
        }
    }

    fn device(name: &str, runtime: &str) -> Device {
        Device {
            platform: Platform::Android,
            udid: name.to_owned(),
            name: name.to_owned(),
            runtime: runtime.to_owned(),
            state: State::Shutdown,
            is_available: true,
            size: None,
            storage: None,
            ram: None,
        }
    }

    #[test]
    fn a_model_gets_the_first_system_that_runs_it() {
        let systems = [
            system("iOS 27.0", "27.0", true, &["iPhone 18", "iPhone 16"]),
            system("iOS 16.4", "16.4", true, &["iPhone 16", "iPhone X"]),
        ];
        let found = |model: Option<&str>, os: Option<&str>| {
            let wish = Wish {
                model: model.map(str::to_owned),
                os: os.map(str::to_owned),
                ..Wish::default()
            };

            find_system(&systems, &wish)
                .map(|system| system.version.clone())
                .map_err(|err| err.to_string())
        };

        assert_eq!(found(Some("iphone 16"), None).unwrap(), "27.0");
        assert_eq!(found(Some("iPhone X"), None).unwrap(), "16.4");
        assert_eq!(found(Some("iPhone 16"), Some("16")).unwrap(), "16.4");

        assert!(found(Some("iPhone 5"), None).is_err());
        assert_eq!(
            found(None, Some("1")).unwrap_err(),
            "there is no 1, only iOS 27.0, iOS 16.4"
        );
    }

    #[test]
    fn an_answer_is_a_number_a_name_or_empty() {
        let options = ["iPhone 18 Pro", "iPhone 16"].map(str::to_owned);
        let picked = |answer| index_of(&options, answer);

        assert_eq!(picked("").unwrap(), 0);
        assert_eq!(picked("2").unwrap(), 1);
        assert_eq!(picked("iphone 16").unwrap(), 1);

        for wrong in ["0", "3", "-1", "iPhone 15"] {
            assert!(picked(wrong).is_err());
        }
    }

    #[test]
    fn a_storage_is_a_whole_number_of_gigabytes() {
        for (text, storage) in [("6", 6), ("16 GB", 16), (" 128gb ", 128)] {
            assert_eq!(storage_in(text).unwrap(), storage);
        }

        for wrong in ["", "5", "1025", "6.5", "-6", "NaN", "inf", "six"] {
            assert!(storage_in(wrong).is_err());
        }
    }

    #[test]
    fn a_ram_can_be_a_part_of_a_gigabyte() {
        for (text, ram) in [
            ("1", 1024),
            ("1.5", 1536),
            ("9 GB", 9216),
            ("2048 MB", 2048),
        ] {
            assert_eq!(ram_in(text).unwrap(), ram);
        }

        assert_eq!(
            ram_in("0.5").unwrap_err(),
            "0.5 is not a number from 1 to 128 GB"
        );
        assert!(ram_in("129").is_err());
    }

    #[test]
    fn only_storage_that_can_start_is_offered() {
        assert_eq!(storage_that_fits(38 * GIGABYTE), 29);
        assert_eq!(storage_that_fits(900 * GIGABYTE), STORAGE_OFFERED_GB);
        assert_eq!(storage_that_fits(0), 0);
    }

    #[test]
    fn a_second_phone_of_a_model_gets_a_number() {
        let devices = [
            device("Pixel 9", "Android 17"),
            device("Pixel 9 (2)", "Android 17"),
        ];

        assert_eq!(free_name("Pixel 9", "Android 17", &devices), "Pixel 9 (3)");
        assert_eq!(free_name("Pixel 9", "Android 16", &devices), "Pixel 9");
        assert_eq!(free_name("Pixel 8", "Android 17", &devices), "Pixel 8");
    }
}
