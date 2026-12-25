use std::io::{self, IsTerminal};

use crate::{
    android::{
        avd::{self, PHONES, Phone},
        sdk::{self, Sdk},
    },
    common::{
        device::{self, Device, Platform},
        prompt::{agrees, ask, index_in, print},
        setup::{free_bytes, has_device, print_ready, print_set_up},
    },
};

pub fn run(name: Option<&str>) -> io::Result<()> {
    let wanted = name.map(find_phone).transpose()?;
    let sdk = Sdk::find_or_new()?;
    let missing = sdk.missing()?;

    if !missing.is_empty() {
        download_android(&sdk, &missing)?;
    }

    let phone = match wanted {
        Some(phone) => phone,
        None if has_device(Platform::Android)? => {
            print_set_up(Platform::Android, "Pixel 9")?;

            return offer_google_tool(&sdk);
        }
        None => ask_phone(&sdk)?,
    };

    if sdk.skin(phone.id).is_none()
        && let Err(err) = sdk.fetch_skin(phone.id)
    {
        print(&format!(
            "{} gets a plain frame, its own could not be downloaded: {err}\n",
            phone.name
        ))?;
    }

    add_phone(phone, &sdk)?;
    offer_google_tool(&sdk)
}

fn find_phone(name: &str) -> io::Result<&'static Phone> {
    let is_named = |phone: &&Phone| phone.name.eq_ignore_ascii_case(name) || phone.id == name;

    PHONES
        .iter()
        .find(is_named)
        .ok_or_else(|| io::Error::other(format!("rxb knows no Android phone called {name}")))
}

fn download_android(sdk: &Sdk, missing: &[&str]) -> io::Result<()> {
    let missing = missing.join(", ");
    let free_gb = free_bytes()? / 1_000_000_000;
    let question = format!(
        "Missing for Android: {missing}. Downloading it from Google accepts its terms,\n\
         https://developer.android.com/studio/terms\n\
         Download it? Several GB, {free_gb} GB free [y/N] "
    );

    if agrees(&question)? {
        sdk.download()
    } else {
        Err(io::Error::other("nothing was downloaded"))
    }
}

fn ask_phone(sdk: &Sdk) -> io::Result<&'static Phone> {
    let mut phones: Vec<&Phone> = PHONES.iter().collect();
    phones.sort_by_key(|phone| sdk.skin(phone.id).is_none());

    let lines = phones.iter().enumerate().map(|(index, phone)| {
        let number = index + 1;

        format!("  {number:>2}  {}\n", phone.name)
    });
    let menu: String = lines.collect();

    print(&format!("Which phone?\n{menu}"))?;
    let answer = ask("number or name [1]: ")?;

    match index_in(&answer, phones.len())? {
        Some(index) => Ok(phones[index]),
        None => find_phone(&answer),
    }
}

fn add_phone(phone: &Phone, sdk: &Sdk) -> io::Result<()> {
    let is_there = |device: &Device| device.is_available && device.name == phone.name;

    if !device::devices()?.iter().any(is_there) {
        let Some(image) = sdk.newest_image()? else {
            return Err(io::Error::other("no Android is installed"));
        };

        avd::create(phone, &image, sdk)?;
    }

    print_ready(phone.name)
}

fn offer_google_tool(sdk: &Sdk) -> io::Result<()> {
    let is_needed = sdk.google_tool().is_none() && sdk::CAN_DOWNLOAD;

    if !is_needed || !io::stdin().is_terminal() {
        return Ok(());
    }

    let question = "\nAgents read and tap its screen with Google's android tool, it's missing.\n\
                    Downloading it accepts Google's terms, \
                    https://developer.android.com/studio/terms\n\
                    Download it? 150 MB [y/N] ";

    if agrees(question)? {
        sdk.installer().map(drop)
    } else {
        Ok(())
    }
}
