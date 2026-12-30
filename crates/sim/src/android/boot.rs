#[cfg(unix)]
use std::os::unix::process::CommandExt;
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
        emulator::{ANSWER_WAIT_MAX, Running, adb, is_booted, is_emulator, running, sdk},
        places,
        sdk::Sdk,
    },
    common::{
        device::{Device, Platform, Say, State},
        program::answer_within,
    },
};

const WAKE_WAIT_MAX: Duration = Duration::from_secs(10);
const BOOT_WAIT_MAX: Duration = Duration::from_secs(180);
const SHUTDOWN_WAIT_MAX: Duration = Duration::from_secs(30);
const NEXT_CHECK: Duration = Duration::from_millis(300);

const PORT_MIN: u16 = 5554;
const PORT_MAX: u16 = 5584;
const GRPC_OFFSET: u16 = 3000;

const LINUX_GPUS: &str = "/dev/dri";
const SAVED_STATE: &str = "Successfully loaded snapshot";

struct Started {
    child: Child,
    serial: String,
    _claim: fs::File,
}

pub fn boot(device: &Device, say: Say) -> io::Result<String> {
    assert!(device.platform == Platform::Android);
    assert!(device.is_available);

    let sdk = sdk()?;
    let name = &device.name;

    let running = match device.state {
        State::Shutdown => started_by_others(&device.udid)?,
        _ => Some(running_as(device)?),
    };

    let avd = match running {
        None => {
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
        }
        Some(running) => {
            if wakes_up(name, &sdk, (&running.avd, &running.serial), None)? {
                return Ok(running.serial);
            }

            stop(&running)?;

            running.avd
        }
    };

    say(&format!(
        "{name} doesn't wake up from its saved state, starting it fresh"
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

fn started_by_others(avd: &str) -> io::Result<Option<Running>> {
    let started_at = Instant::now();

    while started_at.elapsed() < SHUTDOWN_WAIT_MAX && !is_gone(avd)? {
        let mut all = running()?.into_iter();

        if let Some(running) = all.find(|running| running.avd == avd) {
            return Ok(Some(running));
        }

        thread::sleep(NEXT_CHECK);
    }

    Ok(None)
}

fn is_gone(avd: &str) -> io::Result<bool> {
    let mut command = Command::new("ps");
    let processes = answer_within(command.args(["-A", "-ww", "-o", "args="]), ANSWER_WAIT_MAX)?;

    Ok(!runs(&processes, avd))
}

fn runs(processes: &str, avd: &str) -> bool {
    let short_name = format!("@{avd}");
    let mut emulators = processes
        .lines()
        .filter(|line| line.contains("qemu-system"));

    emulators.any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();

        words.contains(&short_name.as_str()) || words.windows(2).any(|pair| pair == ["-avd", avd])
    })
}

pub fn running_as(device: &Device) -> io::Result<Running> {
    let mut all = running()?.into_iter();

    all.find(|running| running.serial == device.udid)
        .ok_or_else(|| io::Error::other(format!("{} shut down", device.name)))
}

fn start(sdk: &Sdk, avd: &str, more: &[&str]) -> io::Result<Started> {
    let (port, claim) = claim_port()?;

    let log_path = log_path(avd);
    let log = create_file(&log_path)?;

    let low_ram = avd::needs_low_ram(&avd::read_config(avd)?).then_some("-lowram");

    let mut command = Command::new(sdk.emulator());
    command
        .args(["-avd", avd, "-no-window", "-no-audio", "-no-boot-anim"])
        .args(["-gpu", gpu(), "-port", &port.to_string()])
        .args(["-grpc", &(port + GRPC_OFFSET).to_string()])
        .arg("-grpc-use-token")
        .args(low_ram)
        .args(more)
        .env("ANDROID_AVD_HOME", places::phones()?)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);

    #[cfg(unix)]
    command.process_group(0);

    let child = command
        .spawn()
        .map_err(|err| io::Error::other(format!("could not run the emulator: {err}")))?;

    Ok(Started {
        child,
        serial: format!("emulator-{port}"),
        _claim: claim,
    })
}

fn claim_port() -> io::Result<(u16, fs::File)> {
    let is_free = |port: u16| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok();

    for port in (PORT_MIN..=PORT_MAX).step_by(2) {
        let path = env::temp_dir().join(format!("rxb-emulator-{port}.lock"));
        let claim = create_file(&path)?;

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

fn create_file(path: &Path) -> io::Result<fs::File> {
    fs::File::create(path)
        .map_err(|err| io::Error::other(format!("could not write {}: {err}", path.display())))
}

fn log_path(avd: &str) -> PathBuf {
    env::temp_dir().join(format!("rxb-emulator-{avd}.log"))
}

fn gpu() -> &'static str {
    let has_none = cfg!(target_os = "linux") && !Path::new(LINUX_GPUS).exists();

    if has_none { "auto" } else { "host" }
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

            return Err(io::Error::other(format!("{name}: {reason}")));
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
        "{name} is still booting after {} s",
        BOOT_WAIT_MAX.as_secs()
    )))
}

fn read_log(avd: &str) -> String {
    let log = fs::read(log_path(avd)).unwrap_or_default();

    String::from_utf8_lossy(&log).into_owned()
}

fn failure_in(log: &str) -> Option<String> {
    let messages = |level: &str| {
        let lines = log.lines().filter_map(|line| line.split_once('|'));
        let mut lines = lines.filter(|(found, _)| found.trim() == level);

        lines.next().map(|(_, message)| message.trim().to_owned())
    };

    messages("FATAL").or_else(|| messages("ERROR"))
}

fn was_saved(running: &Running) -> bool {
    has_loaded(&read_log(&running.avd), &running.pid)
}

fn has_loaded(log: &str, pid: &str) -> bool {
    log.contains(&format!("pid_{pid}.ini")) && log.contains(SAVED_STATE)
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

pub fn shut_down(device: &Device) -> io::Result<()> {
    assert!(device.platform == Platform::Android);
    assert!(device.state != State::Shutdown);

    let running = running_as(device)?;
    let answer = adb(&sdk()?, &running.serial, &["emu", "kill"]);
    let started_at = Instant::now();

    while started_at.elapsed() < SHUTDOWN_WAIT_MAX {
        if !is_emulator(&running.pid)? {
            return Ok(());
        }

        thread::sleep(NEXT_CHECK);
    }

    let reason = answer.unwrap_or_else(|err| err.to_string());

    Err(io::Error::other(format!(
        "{} doesn't shut down: {}",
        device.name,
        reason.trim()
    )))
}

pub fn delete(device: &Device) -> io::Result<()> {
    assert!(device.platform == Platform::Android);

    let avd = &device.udid;
    wait_until_gone(avd)?;

    if !is_gone(avd)? {
        return Err(io::Error::other(format!(
            "{} is still running",
            device.name
        )));
    }

    avd::delete(avd)
}

fn wait_until_gone(avd: &str) -> io::Result<()> {
    let started_at = Instant::now();

    while started_at.elapsed() < SHUTDOWN_WAIT_MAX && !is_gone(avd)? {
        thread::sleep(NEXT_CHECK);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let by_hand = "/sdk/qemu-system-aarch64 @pixel_8 -no-audio\n";
        assert!(runs(by_hand, "pixel_8"));
        assert!(!runs(by_hand, "pixel"));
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
