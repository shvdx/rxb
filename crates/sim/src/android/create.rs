use std::io;

use crate::{
    android::{
        avd::{self, PHONES, Phone},
        emulator::sdk,
        sdk::{Image, Sdk, image_in},
        setup::TERMS_URL,
    },
    common::{create::System, memory::Memory, prompt::print, setup::agrees_to_download},
};

pub fn systems(is_all: bool) -> io::Result<Vec<System>> {
    let sdk = sdk()?;
    let installed = sdk.images()?;

    let offered = match is_all || installed.is_empty() {
        true => sdk.offered()?,
        false => Vec::new(),
    };

    let own = installed.iter().map(|image| {
        let name = sdk.runtime(&image.folder);

        system(name, image, true)
    });
    let others = offered.iter().map(|image| {
        let name = format!("Android {}", image.version());

        system(name, image, false)
    });

    let mut systems: Vec<System> = Vec::new();

    for system in own.chain(others) {
        if systems.iter().all(|known| known.name != system.name) {
            systems.push(system);
        }
    }

    if systems.is_empty() {
        Err(io::Error::other(
            "Google's list has no Android for this computer",
        ))
    } else {
        Ok(systems)
    }
}

fn system(name: String, image: &Image, is_installed: bool) -> System {
    let version = name.trim_start_matches("Android ").to_owned();

    System {
        name,
        version,
        id: image.folder.clone(),

        is_installed,
        models: PHONES.iter().map(|phone| phone.name.to_owned()).collect(),
    }
}

pub fn add(system: &System, model: &str, name: &str, memory: Memory) -> io::Result<String> {
    let sdk = sdk()?;
    let phone = find_phone(model)?;

    if !system.is_installed {
        let question = format!(
            "{} is not installed. Downloading it from Google accepts its terms,\n\
             {TERMS_URL}\n\
             Download it?",
            system.name
        );

        agrees_to_download(&question, sdk.root())?;

        sdk.download_image(&system.id)?;
    }

    if sdk.skin(phone.id).is_none() {
        fetch_skin(&sdk, phone)?;
    }

    let image = image_in(&system.id)
        .ok_or_else(|| io::Error::other(format!("{} is no Android rxb knows", system.id)))?;

    avd::create(phone, &image, &sdk, name, memory)
}

fn find_phone(name: &str) -> io::Result<&'static Phone> {
    let mut phones = PHONES.iter();

    phones
        .find(|phone| phone.name == name)
        .ok_or_else(|| io::Error::other(format!("rxb knows no Android phone called {name}")))
}

fn fetch_skin(sdk: &Sdk, phone: &Phone) -> io::Result<()> {
    match sdk.fetch_skin(phone.id) {
        Ok(()) => Ok(()),
        Err(err) => print(&format!(
            "{} gets a plain frame, its own could not be downloaded: {err}\n",
            phone.name
        )),
    }
}
