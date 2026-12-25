use std::io;

use crate::{
    common::{
        create::{System, has_version},
        setup::agrees_to_download,
    },
    ios::simctl::{self, Model, Runtime},
};

pub fn systems(os: Option<&str>) -> io::Result<Vec<System>> {
    let models = simctl::models()?;
    let runtimes = simctl::ios_runtimes()?;

    systems_from(&models, &runtimes, os)
}

fn systems_from(
    models: &[Model],
    runtimes: &[Runtime],
    os: Option<&str>,
) -> io::Result<Vec<System>> {
    let mut systems: Vec<System> = runtimes
        .iter()
        .map(|runtime| System {
            name: format!("iOS {}", dotted(&runtime.version)),
            version: dotted(&runtime.version),
            id: runtime.id.clone(),

            is_installed: true,
            models: names(models, |model| runtime.can_run(model)),
        })
        .collect();
    systems.retain(|system| !system.models.is_empty());

    match os {
        Some(os) if !systems.iter().any(|system| has_version(system, os)) => {
            let version = simctl::version_of(os)
                .map_err(|_| io::Error::other(format!("{os} is not an iOS version, like 26.1")))?;

            let able = names(models, |model| model.runs(&version));

            if able.is_empty() {
                return Err(io::Error::other(format!("Xcode has no model for iOS {os}")));
            }

            systems.push(missing(&format!("iOS {os}"), os, able));
        }
        None if systems.is_empty() => systems.push(missing(
            "The newest iOS",
            "",
            names(models, |model| model.runs_newest_ios()),
        )),
        _ => {}
    }

    Ok(systems)
}

fn dotted(version: &[u32]) -> String {
    let numbers: Vec<String> = version.iter().map(u32::to_string).collect();

    numbers.join(".")
}

fn names(models: &[Model], is_able: impl Fn(&Model) -> bool) -> Vec<String> {
    let able = models.iter().filter(|model| is_able(model));

    able.map(|model| model.name.clone()).collect()
}

fn missing(name: &str, version: &str, models: Vec<String>) -> System {
    System {
        name: name.to_owned(),
        version: version.to_owned(),
        id: String::new(),

        is_installed: false,
        models,
    }
}

pub fn add(system: &System, model: &str, name: &str) -> io::Result<String> {
    let runtime_id = match system.is_installed {
        true => system.id.clone(),
        false => download(system)?,
    };

    let models = simctl::models()?;
    let model = models.iter().find(|known| known.name == model);
    let model = model.ok_or_else(|| io::Error::other("Xcode doesn't know the model any more"))?;

    simctl::create(name, &model.id, &runtime_id)
}

fn download(system: &System) -> io::Result<String> {
    agrees_to_download(&format!("{} is not installed. Download it?", system.name))?;

    let version = Some(system.version.as_str()).filter(|version| !version.is_empty());
    simctl::download_ios(version)?;

    let systems = systems(None)?;
    let mut installed = systems.iter().filter(|system| system.is_installed);

    match installed.find(|found| version.is_none_or(|version| has_version(found, version))) {
        Some(found) => Ok(found.id.clone()),
        None => Err(io::Error::other(format!(
            "{} is still missing after the download",
            system.name
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, name: &str, least: &[u32], most: &[u32]) -> Model {
        Model {
            id: id.to_owned(),
            name: name.to_owned(),
            version_min: least.to_vec(),
            version_max: most.to_vec(),
        }
    }

    fn runtime(id: &str, version: &[u32], model_ids: &[&str]) -> Runtime {
        Runtime {
            id: id.to_owned(),
            version: version.to_vec(),
            model_ids: model_ids.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn models() -> [Model; 3] {
        [
            model("18", "iPhone 18 Pro", &[27, 0, 0], &[65535, 255, 255]),
            model("16", "iPhone 16", &[18, 0, 0], &[65535, 255, 255]),
            model("X", "iPhone X", &[11, 0, 1], &[16, 9, 0]),
        ]
    }

    #[test]
    fn every_installed_ios_has_the_models_it_runs() {
        let runtimes = [
            runtime("new", &[27, 2], &["18", "16"]),
            runtime("tv", &[27, 1], &["tv"]),
            runtime("old", &[16, 4], &["X"]),
        ];
        let systems = systems_from(&models(), &runtimes, Some("16")).unwrap();

        assert_eq!(systems.len(), 2);
        assert_eq!(systems[0].name, "iOS 27.2");
        assert_eq!(systems[0].models, ["iPhone 18 Pro", "iPhone 16"]);
        assert_eq!(systems[1].models, ["iPhone X"]);
    }

    #[test]
    fn a_missing_ios_offers_only_the_models_it_can_run() {
        let runtimes = [runtime("new", &[27, 2], &["18", "16"])];
        let last = |runtimes: &[Runtime], os| {
            let systems = systems_from(&models(), runtimes, os).unwrap();

            systems.last().unwrap().clone()
        };

        let old = last(&runtimes, Some("16.4"));
        assert_eq!((old.name.as_str(), old.is_installed), ("iOS 16.4", false));
        assert_eq!(old.models, ["iPhone X"]);

        assert_eq!(last(&runtimes, Some("26.1")).models, ["iPhone 16"]);
        assert_eq!(last(&[], None).models, ["iPhone 18 Pro", "iPhone 16"]);

        for wrong in ["new", "", "2"] {
            assert!(systems_from(&models(), &runtimes, Some(wrong)).is_err());
        }
    }
}
