use std::{
    env, fs, io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    android::{
        avd,
        sdk::{Sdk, property},
    },
    common::{
        device::{Device, Platform, State, output_within},
        prompt::print,
    },
};

const ANSWER_WAIT_MAX: Duration = Duration::from_secs(10);
const STATE_WAIT_MAX: Duration = Duration::from_secs(3);
const WAKE_WAIT_MAX: Duration = Duration::from_secs(10);
const BOOT_WAIT_MAX: Duration = Duration::from_secs(180);
const SHUTDOWN_WAIT_MAX: Duration = Duration::from_secs(30);
const NEXT_CHECK: Duration = Duration::from_millis(300);

const PORT_MIN: u16 = 5554;
const PORT_MAX: u16 = 5584;
const GRPC_OFFSET: u16 = 3000;

const SAVED_STATE: &str = "Successfully loaded snapshot";

#[cfg(target_os = "macos")]
const PNG: &[u8] = b"\x89PNG";

#[cfg(target_os = "macos")]
pub struct Emulator {
    pub port: u16,
    pub token: String,
    pub display: (u32, u32),
    pub frame: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
struct Running {
    pid: String,
    avd: String,
    serial: String,
}

struct Started {
    child: Child,
    serial: String,
    _claim: fs::File,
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
    let texts = running_texts()?;
    let running = texts.iter().map(|(pid, text)| parse_running(pid, text));

    Ok(running.flatten().collect())
}

fn running_texts() -> io::Result<Vec<(String, String)>> {
    let Some(home) = env::home_dir() else {
        return Ok(Vec::new());
    };

    let folder = home.join("Library/Caches/TemporaryItems/avd/running");
    let mut texts = Vec::new();

    for path in files_in(&folder, "ini")? {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();

        let Some(pid) = name.strip_prefix("pid_") else {
            continue;
        };

        if is_emulator(pid)? {
            match fs::read_to_string(&path) {
                Ok(text) => texts.push((pid.to_owned(), text)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(unreadable(&path, &err)),
            }
        }
    }

    Ok(texts)
}

#[cfg(target_os = "macos")]
pub fn find(device: &Device) -> io::Result<Emulator> {
    assert!(device.platform == Platform::Android);

    for (pid, text) in running_texts()? {
        let is_it = parse_running(&pid, &text).is_some_and(|running| running.serial == device.udid);

        if is_it {
            let emulator = read_emulator(&text)
                .map_err(|err| io::Error::other(format!("{}: {err}", device.name)))?;

            if let Some(frame) = &emulator.frame {
                make_room_for_camera(&device.udid, frame)?;
            }

            return Ok(emulator);
        }
    }

    Err(io::Error::other(format!("{} isn't running", device.name)))
}

#[cfg(target_os = "macos")]
fn make_room_for_camera(serial: &str, frame: &Path) -> io::Result<()> {
    let sdk = sdk()?;
    let id = frame.file_name().unwrap_or_default().to_string_lossy();
    let overlays = adb(&sdk, serial, &["shell", "cmd", "overlay", "list"])?;

    for overlay in switched_off(&overlays, &id) {
        let enable = ["shell", "cmd", "overlay", "enable", "--user", "0", overlay];

        adb(&sdk, serial, &enable)?;
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn switched_off<'a>(overlays: &'a str, id: &str) -> Vec<&'a str> {
    let ending = format!(".emulation.{id}");
    let names = overlays
        .lines()
        .filter_map(|line| line.strip_prefix("[ ] "));

    names
        .map(str::trim)
        .filter(|name| name.starts_with("com.android.") && name.ends_with(&ending))
        .collect()
}

#[cfg(target_os = "macos")]
fn read_emulator(text: &str) -> io::Result<Emulator> {
    let port = property(text, "grpc.port").and_then(|port| port.parse().ok());
    let token = property(text, "grpc.token").filter(|token| !token.is_empty());

    let (Some(port), Some(token)) = (port, token) else {
        return Err(io::Error::other(
            "it was started by another program, shut it down and boot it with rxb",
        ));
    };

    let folder = Path::new(property(text, "avd.dir").unwrap_or_default());
    let path = folder.join("config.ini");
    let config = fs::read_to_string(&path).map_err(|err| unreadable(&path, &err))?;

    let side = |name: &str| property(&config, name).and_then(|side| side.parse::<u32>().ok());
    let (width, height) = (side("hw.lcd.width"), side("hw.lcd.height"));

    let (Some(width @ 1..), Some(height @ 1..)) = (width, height) else {
        return Err(io::Error::other("its config.ini has no screen size"));
    };

    Ok(Emulator {
        port,
        token: token.to_owned(),
        display: (width, height),
        frame: find_frame(&config, &sdk()?),
    })
}

#[cfg(target_os = "macos")]
fn find_frame(config: &str, sdk: &Sdk) -> Option<PathBuf> {
    let own = property(config, "skin.path").map(PathBuf::from);
    let own = own.filter(|frame| frame.join("layout").is_file());

    own.or_else(|| sdk.skin(property(config, "hw.device.name")?))
}

#[cfg(target_os = "macos")]
pub fn shell(serial: &str) -> io::Result<Command> {
    let mut command = Command::new(sdk()?.adb());
    command.args(["-s", serial, "shell", "-T"]);

    Ok(command)
}

#[cfg(target_os = "macos")]
pub fn save_screenshot(serial: &str, path: &Path) -> io::Result<()> {
    let sdk = sdk()?;
    let mut command = Command::new(sdk.adb());
    command.args(["-s", serial, "exec-out", "screencap", "-p"]);

    let output = command.stdin(Stdio::null()).output()?;

    if !output.stdout.starts_with(PNG) {
        let reason = String::from_utf8_lossy(&output.stderr);

        return Err(io::Error::other(match reason.trim() {
            "" => "Android sent no picture".to_owned(),
            reason => reason.to_owned(),
        }));
    }

    fs::write(path, output.stdout)
}

#[cfg(target_os = "macos")]
pub fn switch_appearance(serial: &str) -> io::Result<()> {
    let sdk = sdk()?;
    let mode = adb(&sdk, serial, &["shell", "cmd", "uimode", "night"])?;

    let next = match mode.trim() {
        "Night mode: yes" => "no",
        "Night mode: no" | "Night mode: auto" => "yes",
        other => return Err(io::Error::other(format!("Android says {other}"))),
    };

    adb(&sdk, serial, &["shell", "cmd", "uimode", "night", next]).map(drop)
}

#[cfg(target_os = "macos")]
pub fn rotate_right(serial: &str) -> io::Result<()> {
    let answer = adb(&sdk()?, serial, &["emu", "rotate"])?;

    match answer.trim() {
        "OK" => Ok(()),
        other => Err(io::Error::other(format!("the emulator says {other}"))),
    }
}

fn is_emulator(pid: &str) -> io::Result<bool> {
    let mut command = Command::new("ps");
    let output = output_within(command.args(["-o", "comm=", "-p", pid]), ANSWER_WAIT_MAX)?;

    Ok(String::from_utf8_lossy(&output.stdout).contains("qemu-system"))
}

fn parse_running(pid: &str, text: &str) -> Option<Running> {
    let port: u16 = property(text, "port.serial")?.parse().ok()?;

    Some(Running {
        pid: pid.to_owned(),
        avd: property(text, "avd.id")?.to_owned(),
        serial: format!("emulator-{port}"),
    })
}

fn is_booted(sdk: &Sdk, serial: &str) -> io::Result<bool> {
    let question = ["shell", "getprop", "sys.boot_completed"];

    match adb_within(sdk, serial, &question, STATE_WAIT_MAX) {
        Ok(answer) => Ok(answer.trim() == "1"),
        Err(err) if err.kind() == io::ErrorKind::TimedOut => Ok(false),
        Err(err) => Err(err),
    }
}

fn adb(sdk: &Sdk, serial: &str, args: &[&str]) -> io::Result<String> {
    adb_within(sdk, serial, args, ANSWER_WAIT_MAX)
}

fn adb_within(sdk: &Sdk, serial: &str, args: &[&str], wait_max: Duration) -> io::Result<String> {
    let mut command = Command::new(sdk.adb());
    command.args(["-s", serial]).args(args);

    let output = output_within(&mut command, wait_max)
        .map_err(|err| io::Error::new(err.kind(), format!("adb: {err}")))?;

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn boot(device: &Device) -> io::Result<String> {
    assert!(device.platform == Platform::Android);
    assert!(device.is_available);

    let sdk = sdk()?;

    let name = &device.name;

    let avd = if device.state == State::Shutdown {
        let avd = device.udid.clone();
        let mut started = start(&sdk, &avd, &[])?;

        if wakes_up(
            name,
            &sdk,
            (&avd, &started.serial),
            Some(&mut started.child),
        )? {
            return Ok(started.serial);
        }

        started.child.kill()?;
        started.child.wait()?;

        avd
    } else {
        let running = running_as(device)?;

        if wakes_up(name, &sdk, (&running.avd, &running.serial), None)? {
            return Ok(running.serial);
        }

        stop(&running)?;

        running.avd
    };

    print(&format!(
        "{name} doesn't wake up from its saved state, starting it fresh\n"
    ))?;

    let mut started = start(&sdk, &avd, &["-no-snapshot-load"])?;

    match wakes_up(
        name,
        &sdk,
        (&avd, &started.serial),
        Some(&mut started.child),
    )? {
        true => Ok(started.serial),
        false => Err(io::Error::other(format!("{name} doesn't start"))),
    }
}

fn running_as(device: &Device) -> io::Result<Running> {
    let mut all = running()?.into_iter();

    all.find(|running| running.serial == device.udid)
        .ok_or_else(|| io::Error::other(format!("{} shut down", device.name)))
}

fn stop(frozen: &Running) -> io::Result<()> {
    if !is_emulator(&frozen.pid)? {
        return Ok(());
    }

    let started_at = Instant::now();
    Command::new("kill").args(["-9", &frozen.pid]).status()?;

    while is_emulator(&frozen.pid)? {
        if started_at.elapsed() >= SHUTDOWN_WAIT_MAX {
            return Err(io::Error::other(format!("could not stop {}", frozen.avd)));
        }

        thread::sleep(NEXT_CHECK);
    }

    Ok(())
}

fn sdk() -> io::Result<Sdk> {
    Sdk::find().ok_or_else(|| io::Error::other("the Android emulator is not installed"))
}

fn log_path(avd: &str) -> PathBuf {
    env::temp_dir().join(format!("rxb-emulator-{avd}.log"))
}

fn start(sdk: &Sdk, avd: &str, more: &[&str]) -> io::Result<Started> {
    wait_until_gone(avd)?;

    let (port, claim) = claim_port()?;

    let log_path = log_path(avd);
    let log = fs::File::create(&log_path).map_err(|err| unreadable(&log_path, &err))?;

    let mut command = Command::new(sdk.emulator());
    command
        .args(["-avd", avd, "-no-window", "-no-audio", "-no-boot-anim"])
        .args(["-gpu", "host", "-port", &port.to_string()])
        .args(["-grpc", &(port + GRPC_OFFSET).to_string()])
        .arg("-grpc-use-token")
        .args(more)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);

    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);

    let child = command
        .spawn()
        .map_err(|err| io::Error::other(format!("could not run the emulator: {err}")))?;

    Ok(Started {
        child,
        serial: format!("emulator-{port}"),
        _claim: claim,
    })
}

fn wait_until_gone(avd: &str) -> io::Result<()> {
    let started_at = Instant::now();

    while started_at.elapsed() < SHUTDOWN_WAIT_MAX {
        let mut command = Command::new("ps");
        let output = output_within(command.args(["-Axww", "-o", "args="]), ANSWER_WAIT_MAX)?;

        if !runs(&String::from_utf8_lossy(&output.stdout), avd) {
            break;
        }

        thread::sleep(NEXT_CHECK);
    }

    Ok(())
}

fn runs(processes: &str, avd: &str) -> bool {
    let mut emulators = processes
        .lines()
        .filter(|line| line.contains("qemu-system"));

    emulators.any(|line| {
        let mut words = line.split_whitespace();

        words.any(|word| word == "-avd") && words.next() == Some(avd)
    })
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

fn wakes_up(
    name: &str,
    sdk: &Sdk,
    (avd, serial): (&str, &str),
    mut child: Option<&mut Child>,
) -> io::Result<bool> {
    let started_at = Instant::now();
    let is_it = |running: &Running| running.avd == avd && running.serial == serial;

    while started_at.elapsed() < BOOT_WAIT_MAX {
        if let Some(child) = &mut child
            && let Some(status) = child.try_wait()?
        {
            let reason = failure_in(&read_log(avd)).unwrap_or(status.to_string());

            return Err(io::Error::other(format!("{}: {reason}", name)));
        }

        if let Some(running) = running()?.into_iter().find(is_it) {
            if is_booted(sdk, serial)? {
                return Ok(true);
            }

            if started_at.elapsed() >= WAKE_WAIT_MAX && was_saved(&running) {
                return Ok(false);
            }
        } else if child.is_none() {
            return Ok(false);
        }

        thread::sleep(NEXT_CHECK);
    }

    Err(io::Error::other(format!(
        "{} is still booting after {} s",
        name,
        BOOT_WAIT_MAX.as_secs()
    )))
}

fn read_log(avd: &str) -> String {
    let log = fs::read(log_path(avd)).unwrap_or_default();

    String::from_utf8_lossy(&log).into_owned()
}

fn was_saved(running: &Running) -> bool {
    has_loaded(&read_log(&running.avd), &running.pid)
}

fn has_loaded(log: &str, pid: &str) -> bool {
    log.contains(&format!("pid_{pid}.ini")) && log.contains(SAVED_STATE)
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
            parse_running("42", text),
            Some(Running {
                pid: "42".to_owned(),
                avd: "pixel_9".to_owned(),
                serial: "emulator-5556".to_owned(),
            })
        );
        assert_eq!(parse_running("42", "port.serial=5556\n"), None);
        assert_eq!(parse_running("42", "port.serial=x\navd.id=pixel_9\n"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_overlays_of_a_phone_are_found_when_off() {
        let list = "android\n[x] com.android.internal.emulation.pixel_9\n\
                    [ ] com.android.systemui.emulation.pixel_9\n\
                    [ ] com.android.internal.emulation.pixel_9_pro\n--- a\n";

        assert_eq!(
            switched_off(list, "pixel_9"),
            ["com.android.systemui.emulation.pixel_9"]
        );
        assert_eq!(switched_off(list, "pixel_8"), [""; 0]);
    }

    #[test]
    fn a_saved_state_counts_only_for_its_own_emulator() {
        let log = "Advertising in: /running/pid_42.ini\n\
                   Successfully loaded snapshot 'default_boot' using 604 ms\n";

        assert!(has_loaded(log, "42"));
        assert!(!has_loaded(log, "4"));
        assert!(!has_loaded("Advertising in: /running/pid_42.ini\n", "42"));
        assert!(!has_loaded("", "42"));
    }

    #[test]
    fn an_emulator_is_found_by_its_whole_name() {
        let processes = "zsh -avd pixel_8\n/sdk/qemu-system-aarch64-headless -avd pixel_9_pro -x\n";

        assert!(runs(processes, "pixel_9_pro"));
        assert!(!runs(processes, "pixel_9"));
        assert!(!runs(processes, "pixel_8"));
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
