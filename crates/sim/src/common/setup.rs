use std::io::{self, IsTerminal};

use crate::{
    android::{
        avd::{self, PHONES, Phone},
        sdk::{self, Sdk},
    },
    common::{
        device::{self, Device, Platform},
        prompt::{ask, index_in, print},
    },
    ios::simctl::{self, Model, Runtime},
};

const SHOWN_MAX: usize = 10;

struct Choice<'a> {
    model: &'a Model,
    runtime: &'a Runtime,
}

pub fn run(platform: Platform, name: Option<&str>) -> io::Result<()> {
    match platform {
        Platform::Ios => set_up_ios(name),
        Platform::Android => set_up_android(name),
    }
}

fn set_up_ios(name: Option<&str>) -> io::Result<()> {
    let models = simctl::models()?;
    let mut runtimes = simctl::ios_runtimes()?;

    let wanted = match name {
        Some(name) => Some(find_model(&models, name)?),
        None => None,
    };

    if runtimes.is_empty() {
        if let Some(model) = wanted
            && !model.runs_newest_ios
        {
            return Err(io::Error::other(format!(
                "{} can't run the newest iOS, the one this would download",
                model.name
            )));
        }

        download_ios()?;
        runtimes = simctl::ios_runtimes()?;
    }

    if runtimes.is_empty() {
        return Err(io::Error::other("iOS is still missing after the download"));
    }

    let choices = choices(&models, &runtimes);
    let choice = match name {
        Some(name) => find(&choices, name)?,
        None => ask_model(&choices)?,
    };

    add_device(choice, &device::devices()?)
}

fn find_model<'a>(models: &'a [Model], name: &str) -> io::Result<&'a Model> {
    models
        .iter()
        .find(|model| model.is_named(name))
        .ok_or_else(|| io::Error::other(format!("Xcode has no iPhone or iPad called {name}")))
}

fn download_ios() -> io::Result<()> {
    let free_gb = simctl::free_bytes()? / 1_000_000_000;
    let question =
        format!("iOS is not installed. Download it? Several GB, {free_gb} GB free [y/N] ");

    match ask(&question)?.to_lowercase().as_str() {
        "y" | "yes" => simctl::download_ios(),
        _ => Err(io::Error::other("nothing was downloaded")),
    }
}

fn choices<'a>(models: &'a [Model], runtimes: &'a [Runtime]) -> Vec<Choice<'a>> {
    let choice = |model: &'a Model| {
        let newest = runtimes.iter().find(|runtime| runtime.can_run(model))?;

        Some(Choice {
            model,
            runtime: newest,
        })
    };

    models.iter().filter_map(choice).collect()
}

fn find<'a, 'b>(choices: &'a [Choice<'b>], name: &str) -> io::Result<&'a Choice<'b>> {
    choices
        .iter()
        .find(|choice| choice.model.is_named(name))
        .ok_or_else(|| io::Error::other(format!("no installed iOS can run a model called {name}")))
}

fn ask_model<'a, 'b>(choices: &'a [Choice<'b>]) -> io::Result<&'a Choice<'b>> {
    if choices.is_empty() {
        return Err(io::Error::other("the installed iOS can't run any model"));
    }

    let shown = choices.len().min(SHOWN_MAX);
    print(&format!("Which simulator?\n{}", menu(&choices[..shown], 1)))?;

    if shown == choices.len() {
        return pick(choices, &ask("number or name [1]: ")?);
    }

    let more = choices.len() - shown;
    let answer = ask(&format!("number, name, or all for {more} more [1]: "))?;

    if !answer.eq_ignore_ascii_case("all") {
        return pick(choices, &answer);
    }

    print(&menu(&choices[shown..], shown + 1))?;
    pick(choices, &ask("number or name [1]: ")?)
}

fn menu(choices: &[Choice], first: usize) -> String {
    let lines = choices.iter().enumerate().map(|(index, choice)| {
        let number = first + index;

        format!("  {number:>2}  {}\n", choice.model.name)
    });

    lines.collect()
}

fn pick<'a, 'b>(choices: &'a [Choice<'b>], answer: &str) -> io::Result<&'a Choice<'b>> {
    assert!(!choices.is_empty());

    match index_in(answer, choices.len())? {
        Some(index) => Ok(&choices[index]),
        None => find(choices, answer),
    }
}

fn add_device(choice: &Choice, devices: &[Device]) -> io::Result<()> {
    let name = &choice.model.name;
    let is_there = |device: &Device| device.is_available && device.name == *name;

    if !devices.iter().any(is_there) {
        simctl::create(choice.model, choice.runtime)?;
    }

    print_ready(name)
}

fn print_ready(name: &str) -> io::Result<()> {
    print(&format!("{name} is ready: rxb sim boot \"{name}\"\n"))
}

fn set_up_android(name: Option<&str>) -> io::Result<()> {
    let wanted = name.map(find_phone).transpose()?;
    let sdk = Sdk::find_or_new()?;
    let missing = sdk.missing()?;

    if !missing.is_empty() {
        download_android(&sdk, &missing)?;
    }

    let phone = match wanted {
        Some(phone) => phone,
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
    let free_gb = simctl::free_bytes()? / 1_000_000_000;
    let question = format!(
        "Missing for Android: {missing}. Downloading it from Google accepts its terms,\n\
         https://developer.android.com/studio/terms\n\
         Download it? Several GB, {free_gb} GB free [y/N] "
    );

    match ask(&question)?.to_lowercase().as_str() {
        "y" | "yes" => sdk.download(),
        _ => Err(io::Error::other("nothing was downloaded")),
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

    match ask(question)?.to_lowercase().as_str() {
        "y" | "yes" => sdk.installer().map(drop),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, name: &str) -> Model {
        Model {
            id: id.to_owned(),
            name: name.to_owned(),
            runs_newest_ios: true,
        }
    }

    fn runtime(name: &str, model_ids: &[&str]) -> Runtime {
        Runtime {
            id: name.to_owned(),
            version: Vec::new(),
            model_ids: model_ids.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn a_model_gets_the_newest_ios_that_runs_it() {
        let models = [
            model("18", "iPhone 18 Pro"),
            model("fold", "iPhone Duo"),
            model("16", "iPhone 16"),
            model("X", "iPhone X"),
            model("tv", "Apple TV"),
        ];
        let runtimes = [
            runtime("iOS 27.2 for one model", &["fold"]),
            runtime("iOS 27.2", &["18", "16"]),
            runtime("iOS 16.4", &["16", "X"]),
        ];

        let choices = choices(&models, &runtimes);
        let pairs = choices.iter().map(|c| (&*c.model.id, &*c.runtime.id));

        assert_eq!(
            pairs.collect::<Vec<_>>(),
            [
                ("18", "iOS 27.2"),
                ("fold", "iOS 27.2 for one model"),
                ("16", "iOS 27.2"),
                ("X", "iOS 16.4"),
            ]
        );
    }

    #[test]
    fn an_answer_is_a_number_a_name_or_empty() {
        let models = [model("18", "iPhone 18 Pro"), model("16", "iPhone 16")];
        let runtimes = [runtime("iOS 27.2", &["18", "16"])];
        let choices = choices(&models, &runtimes);
        let picked = |answer| pick(&choices, answer).map(|choice| choice.model.id.as_str());

        assert_eq!(picked("").unwrap(), "18");
        assert_eq!(picked("2").unwrap(), "16");
        assert_eq!(picked("iphone 16").unwrap(), "16");

        for wrong in ["0", "3", "-1", "iPhone 15"] {
            assert!(picked(wrong).is_err());
        }
    }
}
