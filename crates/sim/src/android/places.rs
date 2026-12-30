use std::{env, io, path::PathBuf};

const STUDIO_SDK: &str = if cfg!(target_os = "macos") {
    "Library/Android/sdk"
} else {
    "Android/Sdk"
};
const BREW_SDKS: [&str; 2] = [
    "/opt/homebrew/share/android-commandlinetools",
    "/usr/local/share/android-commandlinetools",
];

const TEMPORARY: (&str, &str) = if cfg!(target_os = "macos") {
    ("HOME", "Library/Caches/TemporaryItems")
} else {
    ("XDG_RUNTIME_DIR", "")
};

pub fn sdks() -> Vec<PathBuf> {
    let named = ["ANDROID_HOME", "ANDROID_SDK_ROOT"].map(folder_in);
    let own = env::home_dir().map(|home| home.join(STUDIO_SDK));
    let brewed = BREW_SDKS.map(PathBuf::from);

    let sdks = named.into_iter().chain([own]).flatten();

    sdks.chain(brewed).collect()
}

pub fn phones() -> io::Result<PathBuf> {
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

pub fn running() -> Option<PathBuf> {
    let (variable, folder) = TEMPORARY;

    Some(folder_in(variable)?.join(folder).join("avd/running"))
}

fn folder_in(variable: &str) -> Option<PathBuf> {
    let folder = env::var_os(variable)?;

    (!folder.is_empty()).then(|| PathBuf::from(folder))
}
