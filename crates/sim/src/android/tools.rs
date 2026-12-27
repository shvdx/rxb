use std::{
    env::consts::{ARCH, OS},
    fs::{File, OpenOptions},
    io::{self, ErrorKind, Read},
    path::Path,
    process::{Command, Stdio},
};

use sha2::{Digest, Sha256};

use crate::common::program::run;

pub const VERSION: &str = "24.0";
const FOLDER_URL: &str = "https://dl.google.com/android/repository";

const KVM: &str = "/dev/kvm";
const CHUNK_SIZE: usize = 1 << 16;
const PROGRAMS: [&str; 2] = ["curl", "unzip"];

struct Tools {
    system: (&'static str, &'static str),
    file: &'static str,
    sha256: &'static str,
}

const TOOLS: [Tools; 3] = [
    Tools {
        system: ("linux", "x86_64"),
        file: "commandlinetools-linux-17093898_latest.zip",
        sha256: "c71a5ad028f8cd0ed744b0876beb0007f93d082a7ba3e215685bb2b6420da9d3",
    },
    Tools {
        system: ("macos", "aarch64"),
        file: "commandlinetools-mac_arm64-17093898_latest.zip",
        sha256: "ad8b5eb52d4c3138caa7cc23533d6ac2fb2768276c4c2ccf903965e89a39bb9a",
    },
    Tools {
        system: ("macos", "x86_64"),
        file: "commandlinetools-mac_x86_64-17093898_latest.zip",
        sha256: "68fff08b9029a454da85def3ecba2063853e59ec68895734ab64bee222d83bda",
    },
];

pub fn how_to_get() -> &'static str {
    match tools_for((OS, ARCH)) {
        Ok(_) => "get it with: rxb sim setup android",
        Err(_) => "it's part of Android's command-line tools",
    }
}

fn tools_for(system: (&str, &str)) -> io::Result<&'static Tools> {
    let mut tools = TOOLS.iter();

    tools
        .find(|tools| tools.system == system)
        .ok_or_else(|| io::Error::other(why_not(system)))
}

fn why_not((os, arch): (&str, &str)) -> String {
    match (os, arch) {
        ("linux", "aarch64") => "Google has no Android emulator for Linux on ARM, only for Linux \
             on x86-64, Macs and Windows. If you have one yourself, set ANDROID_HOME to its SDK"
            .to_owned(),
        ("windows", _) => {
            "rxb can't set up Android on Windows yet, install it with Android Studio".to_owned()
        }
        _ => format!("Google has no Android emulator for {os} on {arch}"),
    }
}

pub fn check_can_run() -> io::Result<()> {
    tools_for((OS, ARCH))?;

    if OS == "linux" {
        check_kvm(Path::new(KVM))?;
    }

    PROGRAMS.into_iter().try_for_each(check_program)
}

fn check_kvm(device: &Path) -> io::Result<()> {
    let opened = OpenOptions::new().read(true).write(true).open(device);
    let path = device.display();

    let reason = match opened {
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => format!(
            "{path} is missing. Turn on virtualization in the BIOS, or nested virtualization \
             if this is a virtual machine"
        ),
        Err(err) if err.kind() == ErrorKind::PermissionDenied => format!(
            "your user may not use {path}. Add it to the group kvm and log in again: \
             sudo usermod -aG kvm $USER"
        ),
        Err(err) => format!("{path}: {err}"),
    };

    Err(io::Error::other(format!(
        "the Android emulator needs KVM, but {reason}"
    )))
}

fn check_program(program: &str) -> io::Result<()> {
    let mut command = Command::new(program);
    command.stdin(Stdio::null()).stdout(Stdio::null());

    match command.arg("--help").stderr(Stdio::null()).status() {
        Ok(_) => Ok(()),
        Err(err) => Err(io::Error::other(format!(
            "the download needs {program}, install it first: {err}"
        ))),
    }
}

pub fn fetch(unpacking: &Path) -> io::Result<()> {
    fetch_for((OS, ARCH), unpacking)
}

fn fetch_for(system: (&str, &str), unpacking: &Path) -> io::Result<()> {
    let tools = tools_for(system)?;
    let archive = unpacking.join("tools.zip");

    run(Command::new("curl")
        .args(["--fail", "--location", "--progress-bar", "--output"])
        .arg(&archive)
        .arg(format!("{FOLDER_URL}/{}", tools.file)))?;

    if sha256_of(&archive)? != tools.sha256 {
        return Err(io::Error::other(
            "Google's command-line tools are not the file rxb knows, stopped",
        ));
    }

    run(Command::new("unzip")
        .arg("-q")
        .arg(&archive)
        .arg("-d")
        .arg(unpacking))
}

fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0; CHUNK_SIZE];

    loop {
        match file.read(&mut chunk)? {
            0 => break,
            count => hash.update(&chunk[..count]),
        }
    }

    let bytes = hash.finalize();

    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::{env, fs, process};

    use super::*;

    #[test]
    fn every_system_gets_its_tools_or_the_real_reason() {
        let file = |system| tools_for(system).map(|tools| tools.file);
        let reason = |system| file(system).expect_err("a reason").to_string();

        assert!(file(("linux", "x86_64")).is_ok_and(|file| file.contains("-linux-")));
        assert!(file(("macos", "aarch64")).is_ok_and(|file| file.contains("-mac_arm64-")));
        assert!(file(("macos", "x86_64")).is_ok_and(|file| file.contains("-mac_x86_64-")));

        assert!(reason(("linux", "aarch64")).contains("no Android emulator for Linux on ARM"));
        assert!(reason(("windows", "x86_64")).contains("Android Studio"));
        assert_eq!(
            reason(("freebsd", "x86_64")),
            "Google has no Android emulator for freebsd on x86_64"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_kvm_is_not_a_forbidden_one() {
        let folder = env::temp_dir().join(format!("rxb-kvm-{}", process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let device = folder.join("kvm");
        let reason = || check_kvm(&device).expect_err("a reason").to_string();

        assert!(reason().contains("is missing. Turn on virtualization"));

        fs::write(&device, "").expect("a file");
        assert!(check_kvm(&device).is_ok());

        fs::set_permissions(&device, fs::Permissions::from_mode(0o000)).expect("no rights");
        assert!(reason().contains("group kvm"));

        fs::remove_dir_all(folder).expect("a removed folder");
    }

    #[test]
    fn the_checksum_is_the_usual_one() {
        let path = env::temp_dir().join(format!("rxb-sum-{}", process::id()));
        fs::write(&path, "abc").expect("a file");
        let sum = sha256_of(&path).expect("a checksum");
        fs::remove_file(path).expect("a removed file");

        assert_eq!(
            sum,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
