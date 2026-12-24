use std::{
    env, fs, io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    avd,
    device::{Device, Platform, State, output_within},
    sdk::{Sdk, property},
};

const ANSWER_WAIT_MAX: Duration = Duration::from_secs(10);
const BOOT_WAIT_MAX: Duration = Duration::from_secs(180);
const SHUTDOWN_WAIT_MAX: Duration = Duration::from_secs(30);
const NEXT_CHECK: Duration = Duration::from_millis(300);

const PORT_MIN: u16 = 5554;
const PORT_MAX: u16 = 5584;
const GRPC_OFFSET: u16 = 3000;

#[derive(Debug, PartialEq, Eq)]
struct Running {
    avd: String,
    serial: String,
}

pub fn devices() -> io::Result<Vec<Device>> {
    let Some(sdk) = Sdk::find() else {
        return Ok(Vec::new());
    };

    let running = running()?;
    let mut devices = Vec::new();

    for path in files_in(&avd::home()?, "ini")? {
        devices.push(read_device(&path, &sdk, &running)?);
    }

    devices.sort_by(|a, b| (&b.runtime, &a.name).cmp(&(&a.runtime, &b.name)));

    Ok(devices)
}

fn files_in(folder: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(unreadable(folder, &err)),
    };

    let paths = entries.map(|entry| entry.map(|entry| entry.path()));
    let mut paths = paths.collect::<io::Result<Vec<PathBuf>>>()?;
    paths.retain(|path| path.extension().is_some_and(|found| found == extension));

    Ok(paths)
}

fn read_device(pointer: &Path, sdk: &Sdk, running: &[Running]) -> io::Result<Device> {
    let avd = pointer.file_stem().unwrap_or_default().to_string_lossy();
    let text = fs::read_to_string(pointer).map_err(|err| unreadable(pointer, &err))?;
    let folder = match property(&text, "path") {
        Some(folder) => PathBuf::from(folder),
        None => pointer.with_extension("avd"),
    };

    let config = match fs::read_to_string(folder.join("config.ini")) {
        Ok(config) => config,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(unreadable(&folder, &err)),
    };

    let image = property(&config, "image.sysdir.1").unwrap_or_default();
    let name = property(&config, "avd.ini.displayname").filter(|name| !name.is_empty());
    let started = running.iter().find(|running| running.avd == avd);

    let (udid, state) = match started {
        Some(running) if is_booted(sdk, &running.serial)? => (&*running.serial, State::Booted),
        Some(running) => (&*running.serial, State::Booting),
        None => (&*avd, State::Shutdown),
    };

    Ok(Device {
        platform: Platform::Android,
        udid: udid.to_owned(),
        name: name.unwrap_or(&avd).to_owned(),
        runtime: sdk.runtime(image),

        state,
        is_available: !image.is_empty() && sdk.has_image(image),
    })
}

fn unreadable(path: &Path, err: &io::Error) -> io::Error {
    io::Error::other(format!("could not read {}: {err}", path.display()))
}

fn running() -> io::Result<Vec<Running>> {
    let Some(home) = env::home_dir() else {
        return Ok(Vec::new());
    };

    let folder = home.join("Library/Caches/TemporaryItems/avd/running");
    let mut running = Vec::new();

    for path in files_in(&folder, "ini")? {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();

        let Some(pid) = name.strip_prefix("pid_") else {
            continue;
        };

        if is_emulator(pid)? {
            let text = fs::read_to_string(&path).map_err(|err| unreadable(&path, &err))?;
            running.extend(parse_running(&text));
        }
    }

    Ok(running)
}

fn is_emulator(pid: &str) -> io::Result<bool> {
    let mut command = Command::new("ps");
    let output = output_within(command.args(["-o", "comm=", "-p", pid]), ANSWER_WAIT_MAX)?;

    Ok(String::from_utf8_lossy(&output.stdout).contains("qemu-system"))
}

fn parse_running(text: &str) -> Option<Running> {
    let port: u16 = property(text, "port.serial")?.parse().ok()?;

    Some(Running {
        avd: property(text, "avd.id")?.to_owned(),
        serial: format!("emulator-{port}"),
    })
}

fn is_booted(sdk: &Sdk, serial: &str) -> io::Result<bool> {
    let output = adb(sdk, serial, &["shell", "getprop", "sys.boot_completed"])?;

    Ok(output.trim() == "1")
}

fn adb(sdk: &Sdk, serial: &str, args: &[&str]) -> io::Result<String> {
    let mut command = Command::new(sdk.adb());
    command.args(["-s", serial]).args(args);

    let output = output_within(&mut command, ANSWER_WAIT_MAX)
        .map_err(|err| io::Error::other(format!("adb: {err}")))?;

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn boot(device: &Device) -> io::Result<String> {
    assert!(device.platform == Platform::Android);
    assert!(device.is_available);

    match device.state {
        State::Shutdown => start(device),
        _ => wait_until_booted(device, &sdk()?, &device.udid, None),
    }
}

fn sdk() -> io::Result<Sdk> {
    Sdk::find().ok_or_else(|| io::Error::other("the Android emulator is not installed"))
}

fn start(device: &Device) -> io::Result<String> {
    let sdk = sdk()?;
    let avd = &device.udid;
    let (port, _claim) = claim_port()?;

    let log_path = env::temp_dir().join(format!("rxb-emulator-{avd}.log"));
    let log = fs::File::create(&log_path).map_err(|err| unreadable(&log_path, &err))?;

    let mut command = Command::new(sdk.emulator());
    command
        .args(["-avd", avd, "-no-window", "-no-audio", "-no-boot-anim"])
        .args(["-gpu", "host", "-port", &port.to_string()])
        .args(["-grpc", &(port + GRPC_OFFSET).to_string()])
        .arg("-grpc-use-token")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);

    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);

    let child = command
        .spawn()
        .map_err(|err| io::Error::other(format!("could not run the emulator: {err}")))?;

    let serial = format!("emulator-{port}");
    wait_until_booted(device, &sdk, &serial, Some((child, log_path)))
}

fn claim_port() -> io::Result<(u16, fs::File)> {
    let is_free = |port: u16| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();

    for port in (PORT_MIN..=PORT_MAX).step_by(2) {
        let path = env::temp_dir().join(format!("rxb-emulator-{port}.lock"));
        let claim = fs::File::create(&path).map_err(|err| unreadable(&path, &err))?;

        if claim.try_lock().is_ok()
            && is_free(port)
            && is_free(port + 1)
            && is_free(port + GRPC_OFFSET)
        {
            return Ok((port, claim));
        }
    }

    Err(io::Error::other("too many emulators are running"))
}

fn wait_until_booted(
    device: &Device,
    sdk: &Sdk,
    serial: &str,
    mut started: Option<(Child, PathBuf)>,
) -> io::Result<String> {
    let started_at = Instant::now();

    while started_at.elapsed() < BOOT_WAIT_MAX {
        if let Some((child, log_path)) = &mut started
            && let Some(status) = child.try_wait()?
        {
            let log = String::from_utf8_lossy(&fs::read(log_path)?).into_owned();
            let reason = failure_in(&log).unwrap_or_else(|| status.to_string());

            return Err(io::Error::other(format!("{}: {reason}", device.name)));
        }

        let is_there = |running: &Running| {
            running.serial == serial && (running.avd == device.udid || started.is_none())
        };

        if running()?.iter().any(is_there) && is_booted(sdk, serial)? {
            return Ok(serial.to_owned());
        }

        thread::sleep(NEXT_CHECK);
    }

    Err(io::Error::other(format!(
        "{} is still booting after {} s",
        device.name,
        BOOT_WAIT_MAX.as_secs()
    )))
}

fn failure_in(log: &str) -> Option<String> {
    let messages = |level: &str| {
        let lines = log.lines().filter_map(|line| line.split_once('|'));
        let mut lines = lines.filter(|(found, _)| found.trim() == level);

        lines.next().map(|(_, message)| message.trim().to_owned())
    };

    messages("FATAL").or_else(|| messages("ERROR"))
}

pub fn shut_down(device: &Device) -> io::Result<()> {
    assert!(device.platform == Platform::Android);
    assert!(device.state != State::Shutdown);

    let answer = adb(&sdk()?, &device.udid, &["emu", "kill"])?;
    let started_at = Instant::now();

    while started_at.elapsed() < SHUTDOWN_WAIT_MAX {
        let is_there = |running: &Running| running.serial == device.udid;

        if !running()?.iter().any(is_there) {
            return Ok(());
        }

        thread::sleep(NEXT_CHECK);
    }

    Err(io::Error::other(format!(
        "{} doesn't shut down: {}",
        device.name,
        answer.trim()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_emulator_is_read_from_its_file() {
        let text = "port.serial=5556\nport.adb=5557\navd.name=Pixel 9\navd.id=pixel_9\n";

        assert_eq!(
            parse_running(text),
            Some(Running {
                avd: "pixel_9".to_owned(),
                serial: "emulator-5556".to_owned(),
            })
        );
        assert_eq!(parse_running("port.serial=5556\n"), None);
        assert_eq!(parse_running("port.serial=x\navd.id=pixel_9\n"), None);
    }

    #[test]
    fn a_failed_start_says_the_worst_reason() {
        let log = "INFO | a\nERROR        | no space\nFATAL | Running multiple emulators | x\n";

        assert_eq!(
            failure_in(log).as_deref(),
            Some("Running multiple emulators | x")
        );
        assert_eq!(
            failure_in("ERROR | no space\n").as_deref(),
            Some("no space")
        );
        assert_eq!(failure_in("INFO | fine\n"), None);
    }
}
