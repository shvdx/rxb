use std::io;

use serde_json::{Value, json};

use crate::{
    android::{self, places},
    common::{
        device::{self, Device, Platform},
        machine::free_bytes,
        memory::{self, Disk, Memory, USUAL, ask_ram, ask_storage, print_warnings},
        prompt::{ask, index_in, print, print_result},
        units::GIGABYTE,
    },
    ios,
};

const SHOWN_MAX: usize = 10;
const DOWNLOAD_BYTES: u64 = 6 * GIGABYTE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct System {
    pub name: String,
    pub version: String,
    pub id: String,

    pub is_installed: bool,
    pub models: Vec<String>,
}

impl System {
    pub fn has_version(&self, version: &str) -> bool {
        match self.version.strip_prefix(version) {
            Some(rest) => rest.is_empty() || rest.starts_with('.'),
            None => false,
        }
    }

    fn model(&self, name: &str) -> Option<&String> {
        let mut models = self.models.iter();

        models.find(|model| model.eq_ignore_ascii_case(name))
    }

    fn label(&self) -> String {
        match self.is_installed {
            true => format!("{}   installed", self.name),
            false => self.name.clone(),
        }
    }

    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "version": self.version,
            "is_installed": self.is_installed,
            "models": self.models,
        })
    }
}

#[derive(Debug, Default)]
pub struct Wish {
    pub model: Option<String>,
    pub os: Option<String>,

    pub storage_gb: Option<u32>,
    pub ram_mb: Option<u32>,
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
        None => ask_model(system, &systems)?,
    };

    let devices = device::devices()?;
    let name = free_name(model, &system.name, &devices);

    let id = match platform {
        Platform::Ios => ios::create::add(system, model, &name)?,
        Platform::Android => {
            let memory = memory(wish)?;
            let disk = Disk {
                free: free_bytes(&places::phones()?)?,
                download: match system.is_installed {
                    true => 0,
                    false => DOWNLOAD_BYTES,
                },
            };

            print_warnings(memory, &disk)?;

            android::create::add(system, model, &name, memory)?
        }
    };

    print_ready(&name, &id, &devices)
}

fn systems(platform: Platform, wish: &Wish) -> io::Result<Vec<System>> {
    match platform {
        Platform::Ios => ios::create::systems(wish.os.as_deref()),
        Platform::Android => android_systems(wish),
    }
}

fn android_systems(wish: &Wish) -> io::Result<Vec<System>> {
    android::setup::ensure_tools()?;

    let installed = android::create::systems(false)?;
    let is_enough = match &wish.os {
        Some(os) => installed.iter().any(|system| system.has_version(os)),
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

fn find_system<'a>(systems: &'a [System], wish: &Wish) -> io::Result<&'a System> {
    assert!(!systems.is_empty());

    if let Some(os) = &wish.os {
        let found = systems.iter().find(|system| system.has_version(os));

        return found.ok_or_else(|| {
            let names: Vec<&str> = systems.iter().map(|system| &*system.name).collect();

            io::Error::other(format!("there is no {os}, only {}", names.join(", ")))
        });
    }

    if let Some(name) = &wish.model {
        let found = systems.iter().find(|system| system.model(name).is_some());

        return found.ok_or_else(|| {
            io::Error::other(format!(
                "no installed system runs a model called {name}, leave the name out to see them"
            ))
        });
    }

    let labels: Vec<String> = systems.iter().map(System::label).collect();

    Ok(&systems[pick("Which system?", &labels)?])
}

fn find_model<'a>(system: &'a System, name: &str) -> io::Result<&'a String> {
    system.model(name).ok_or_else(|| {
        io::Error::other(format!(
            "{} runs no model called {name}, leave the name out to see them",
            system.name
        ))
    })
}

fn ask_model<'a>(system: &'a System, systems: &[System]) -> io::Result<&'a String> {
    let question = match systems.len() {
        1 => format!(
            "Which model? It gets {}, for another version add --os",
            system.name
        ),
        _ => "Which model?".to_owned(),
    };

    Ok(&system.models[pick(&question, &system.models)?])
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

fn free_name(model: &str, runtime: &str, devices: &[Device]) -> String {
    let same = devices.iter().filter(|device| device.runtime == runtime);
    let taken: Vec<&str> = same.map(|device| &*device.name).collect();

    let mut name = model.to_owned();
    let mut number = 1;

    while taken.contains(&name.as_str()) {
        number += 1;
        name = format!("{model} ({number})");
    }

    name
}

fn memory(wish: &Wish) -> io::Result<Memory> {
    let is_asked = wish.model.is_none();

    let storage_gb = match wish.storage_gb {
        None if is_asked => ask_storage()?,
        storage_gb => storage_gb.unwrap_or(USUAL.storage_gb),
    };
    let ram_mb = match wish.ram_mb {
        None if is_asked => ask_ram()?,
        ram_mb => ram_mb.unwrap_or(USUAL.ram_mb),
    };

    Ok(Memory { storage_gb, ram_mb })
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
        systems.retain(|system| system.has_version(os));
    }

    let systems: Vec<Value> = systems.iter().map(System::json).collect();
    let (storage, ram) = match platform {
        Platform::Ios => (Value::Null, Value::Null),
        Platform::Android => {
            let free = free_bytes(&places::phones()?)?;

            (memory::storage_choices(free), memory::ram_choices()?)
        }
    };

    print_result(&format!(
        "{}\n",
        json!({"systems": systems, "storage_gb": storage, "ram_gb": ram})
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        Device::sample(Platform::Android, name, name, runtime)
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
