use std::{
    cmp::Reverse,
    env, fs, io,
    path::{Path, PathBuf},
    process::{self, Command},
};

const ABI: &str = if cfg!(target_arch = "aarch64") {
    "arm64-v8a"
} else {
    "x86_64"
};
const TAGS: [&str; 4] = [
    "google_apis_playstore",
    "google_apis_playstore_ps16k",
    "google_apis",
    "google_apis_ps16k",
];

pub const CAN_DOWNLOAD: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

const TOOLS_VERSION: &str = "24.0";
const TOOLS_URL: &str = "https://dl.google.com/android/repository/\
    commandlinetools-mac_arm64-17093898_latest.zip";
const TOOLS_SHA256: &str = "ad8b5eb52d4c3138caa7cc23533d6ac2fb2768276c4c2ccf903965e89a39bb9a";

const SKINS_URL: &str = "https://android.googlesource.com/platform/tools/adt/idea/+archive/\
    refs/heads/mirror-goog-studio-main/artwork/resources/device-art-resources";
const SKIN_SECONDS_MAX: &str = "30";

pub struct Sdk {
    root: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    pub folder: String,
    pub tag: &'static str,
    level: Vec<u32>,
}

impl Image {
    fn rank(&self) -> (&[u32], Reverse<Option<usize>>) {
        let tag = TAGS.iter().position(|tag| *tag == self.tag);

        (&self.level, Reverse(tag))
    }
}

impl Sdk {
    pub fn find() -> Option<Sdk> {
        let mut sdks = roots().into_iter().map(|root| Sdk { root });

        sdks.find(|sdk| sdk.emulator().is_file())
    }

    pub fn find_or_new() -> io::Result<Sdk> {
        if let Some(sdk) = Sdk::find() {
            return Ok(sdk);
        }

        match roots().into_iter().next() {
            Some(root) => Ok(Sdk { root }),
            None => Err(io::Error::other("there is no home folder for the SDK")),
        }
    }

    pub fn emulator(&self) -> PathBuf {
        self.root.join("emulator/emulator")
    }

    pub fn adb(&self) -> PathBuf {
        self.root.join("platform-tools/adb")
    }

    pub fn skin(&self, id: &str) -> Option<PathBuf> {
        let folder = self.root.join("skins").join(id);

        folder.join("layout").is_file().then_some(folder)
    }

    pub fn fetch_skin(&self, id: &str) -> io::Result<()> {
        let folder = self.root.join("skins");
        let unpacking = folder.join(format!(".rxb-{}", process::id()));

        fs::create_dir_all(&unpacking)?;
        let unpacked = unpack_skin(id, &unpacking);
        let moved = unpacked.and_then(|()| fs::rename(&unpacking, folder.join(id)));

        if moved.is_err() {
            fs::remove_dir_all(&unpacking)?;
        }

        moved
    }

    pub fn has_image(&self, folder: &str) -> bool {
        self.root.join(folder).join("system.img").is_file()
    }

    pub fn runtime(&self, image_folder: &str) -> String {
        let properties = fs::read_to_string(self.root.join(image_folder).join("build.prop"));
        let properties = properties.unwrap_or_default();

        if let Some(version) = property(&properties, "ro.build.version.release") {
            return format!("Android {version}");
        }

        let mut folders = image_folder.split('/');

        match folders.find_map(|folder| folder.strip_prefix("android-")) {
            Some(level) => format!("Android API {level}"),
            None => "Android".to_owned(),
        }
    }

    pub fn newest_image(&self) -> io::Result<Option<Image>> {
        let entries = match fs::read_dir(self.root.join("system-images")) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };

        let mut images = Vec::new();

        for entry in entries {
            let version = entry?.file_name().to_string_lossy().into_owned();
            let folders = TAGS.iter().map(|tag| format!("{version}/{tag}/{ABI}"));

            images.extend(folders.filter_map(|folder| image_in(&folder)));
        }

        images.retain(|image| self.has_image(&image.folder));

        Ok(newest(images))
    }

    pub fn missing(&self) -> io::Result<Vec<&'static str>> {
        let mut missing = Vec::new();

        if !self.emulator().is_file() {
            missing.push("the emulator");
        }

        if !self.adb().is_file() {
            missing.push("adb");
        }

        if self.newest_image()?.is_none() {
            missing.push("Android itself");
        }

        Ok(missing)
    }

    pub fn download(&self) -> io::Result<()> {
        let installer = self.installer()?;
        let mut packages = Vec::new();

        if !self.emulator().is_file() {
            packages.push("emulator".to_owned());
        }

        if !self.adb().is_file() {
            packages.push("platform-tools".to_owned());
        }

        if self.newest_image()?.is_none() {
            packages.push(self.newest_offered(&installer)?);
        }

        run(self
            .google(&installer)
            .args(["sdk", "install", "--ignore-outdated-xmls"])
            .args(packages))?;

        match self.missing()?.as_slice() {
            [] => Ok(()),
            missing => Err(io::Error::other(format!(
                "the download ended, but this is still missing: {}",
                missing.join(", ")
            ))),
        }
    }

    fn newest_offered(&self, installer: &Path) -> io::Result<String> {
        let output = self
            .google(installer)
            .args(["sdk", "list", "--all", "system-images/*"])
            .output()?;
        let list = String::from_utf8_lossy(&output.stdout);

        match newest_in_list(&list) {
            Some(image) => Ok(image.folder),
            None => Err(io::Error::other(format!(
                "Google's list has no Android for {ABI}"
            ))),
        }
    }

    fn google(&self, installer: &Path) -> Command {
        let mut command = Command::new(installer);

        command
            .arg("--no-metrics")
            .arg(format!("--sdk={}", self.root.display()));

        command
    }

    pub fn google_tool(&self) -> Option<PathBuf> {
        let folder = self.root.join("cmdline-tools");
        let versions = ["latest", TOOLS_VERSION].into_iter();
        let mut tools = versions.map(|version| folder.join(version).join("bin/android"));

        tools.find(|tool| tool.is_file())
    }

    pub fn installer(&self) -> io::Result<PathBuf> {
        if let Some(tool) = self.google_tool() {
            return Ok(tool);
        }

        if !CAN_DOWNLOAD {
            return Err(io::Error::other(
                "rxb can download it only on a Mac with Apple silicon, install Android Studio",
            ));
        }

        let folder = self.root.join("cmdline-tools");
        let target = folder.join(TOOLS_VERSION);
        let unpacking = folder.join(format!(".rxb-{}", process::id()));

        fs::create_dir_all(&unpacking)?;
        let fetched = fetch_tools(&unpacking, &target);
        fs::remove_dir_all(&unpacking)?;

        fetched.map(|()| target.join("bin/android"))
    }
}

fn roots() -> Vec<PathBuf> {
    let named = ["ANDROID_HOME", "ANDROID_SDK_ROOT"].map(folder_in);
    let own = env::home_dir().map(|home| home.join("Library/Android/sdk"));
    let brewed = PathBuf::from("/opt/homebrew/share/android-commandlinetools");

    let roots = named.into_iter().chain([own, Some(brewed)]);
    roots.flatten().collect()
}

pub fn folder_in(variable: &str) -> Option<PathBuf> {
    let folder = env::var_os(variable)?;

    (!folder.is_empty()).then(|| PathBuf::from(folder))
}

pub fn property<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let pairs = text.lines().filter_map(|line| line.split_once('='));
    let mut values = pairs.filter(|(key, _)| key.trim() == name);

    values.next().map(|(_, value)| value.trim())
}

fn image_in(folder: &str) -> Option<Image> {
    let folder = folder.strip_prefix("system-images/").unwrap_or(folder);
    let mut parts = folder.split('/');

    let level = parts.next()?.strip_prefix("android-")?;
    let numbers: Result<Vec<u32>, _> = level.split('.').map(str::parse).collect();
    let tag = parts.next()?;

    if parts.next() != Some(ABI) || parts.next().is_some() {
        return None;
    }

    Some(Image {
        folder: format!("system-images/{folder}"),
        tag: TAGS.into_iter().find(|known| *known == tag)?,
        level: numbers.ok()?,
    })
}

fn newest(images: Vec<Image>) -> Option<Image> {
    images.into_iter().max_by(|a, b| a.rank().cmp(&b.rank()))
}

fn newest_in_list(list: &str) -> Option<Image> {
    let names = list
        .lines()
        .filter_map(|line| line.split_whitespace().next());

    newest(names.filter_map(image_in).collect())
}

fn fetch_tools(unpacking: &Path, target: &Path) -> io::Result<()> {
    let archive = unpacking.join("tools.zip");

    run(Command::new("curl")
        .args(["--fail", "--location", "--progress-bar", "--output"])
        .arg(&archive)
        .arg(TOOLS_URL))?;

    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(&archive)
        .output()?;
    let sum = String::from_utf8_lossy(&output.stdout);

    if sum.split_whitespace().next() != Some(TOOLS_SHA256) {
        return Err(io::Error::other(
            "Google's command-line tools are not the file rxb knows, stopped",
        ));
    }

    run(Command::new("unzip")
        .arg("-q")
        .arg(&archive)
        .arg("-d")
        .arg(unpacking))?;

    fs::rename(unpacking.join("cmdline-tools"), target)
}

fn unpack_skin(id: &str, folder: &Path) -> io::Result<()> {
    let archive = folder.join("skin.tar.gz");

    run(Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--max-time", SKIN_SECONDS_MAX, "--output"])
        .arg(&archive)
        .arg(format!("{SKINS_URL}/{id}.tar.gz")))?;

    run(Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(folder))?;

    fs::remove_file(archive)?;

    if folder.join("layout").is_file() {
        Ok(())
    } else {
        Err(io::Error::other("Google sent something else"))
    }
}

fn run(command: &mut Command) -> io::Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .map_err(|err| io::Error::other(format!("could not run {program}: {err}")))?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{program} failed, {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_is_the_text_after_its_name() {
        let text = "ro.build.version.release_or=x\nro.build.version.release = 16 \nname=a=b\n";

        assert_eq!(property(text, "ro.build.version.release"), Some("16"));
        assert_eq!(property(text, "name"), Some("a=b"));
        assert_eq!(property(text, "missing"), None);
    }

    #[test]
    fn the_newest_finished_android_is_offered() {
        let line =
            |version: &str, tag: &str| format!("  system-images/{version}/{tag}/{ABI}  1.0.0");
        let list = [
            "Available packages:".to_owned(),
            line("android-9", "google_apis_playstore"),
            line("android-37.0", "google_apis_playstore"),
            line("android-37.2", "google_apis_playstore_ps16k"),
            line("android-37.2", "google_apis_playstore"),
            line("android-37.2", "google_apis"),
            line("android-36-ext19", "google_apis_playstore"),
            line("android-38.0-beta2", "google_apis_playstore"),
            line("android-CANARY", "google_apis_playstore"),
            line("android-40", "android-wear"),
            "  system-images/android-39/google_apis_playstore/riscv64  1.0.0".to_owned(),
        ];

        let newest = newest_in_list(&list.join("\n")).unwrap();
        let expected = format!("system-images/android-37.2/google_apis_playstore/{ABI}");
        assert_eq!(newest.folder, expected);

        assert_eq!(newest_in_list("no list"), None);
    }

    #[test]
    fn an_empty_image_folder_is_not_an_image() {
        let root = env::temp_dir().join(format!("rxb-sdk-{}", process::id()));
        let folder = |level: &str| format!("system-images/android-{level}/google_apis/{ABI}");
        let sdk = Sdk { root: root.clone() };

        assert_eq!(sdk.newest_image().unwrap(), None);

        fs::create_dir_all(root.join(folder("36.1"))).unwrap();
        fs::create_dir_all(root.join(folder("36"))).unwrap();
        fs::write(root.join(folder("36")).join("system.img"), "").unwrap();

        let newest = sdk.newest_image().unwrap().unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(newest.folder, folder("36"));
        assert_eq!(sdk.runtime(&newest.folder), "Android API 36");
    }
}
