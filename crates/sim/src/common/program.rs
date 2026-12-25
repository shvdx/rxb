use std::{
    io::{self, Read},
    path::Path,
    process::{Command, ExitStatus, Output, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const OUTPUT_CHECK: Duration = Duration::from_millis(10);

type Reading = JoinHandle<io::Result<Vec<u8>>>;

pub fn answer_within(command: &mut Command, wait_max: Duration) -> io::Result<String> {
    let bytes = bytes_within(command, wait_max)?;

    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn bytes_within(command: &mut Command, wait_max: Duration) -> io::Result<Vec<u8>> {
    let output = output_within(command, wait_max)?;

    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(failure(&name(command), output.status, &output.stderr))
    }
}

fn name(command: &Command) -> String {
    let program = Path::new(command.get_program()).file_name();

    program.unwrap_or_default().to_string_lossy().into_owned()
}

pub fn failure(program: &str, status: ExitStatus, stderr: &[u8]) -> io::Error {
    let reason = String::from_utf8_lossy(stderr);

    io::Error::other(match reason.trim() {
        "" => format!("{program} failed, {status}"),
        reason => reason.to_owned(),
    })
}

pub fn output_within(command: &mut Command, wait_max: Duration) -> io::Result<Output> {
    let started_at = Instant::now();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| start_error(&name(command), &err))?;

    let stdout = child.stdout.take().map(read_all);
    let stderr = child.stderr.take().map(read_all);

    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }

        if started_at.elapsed() >= wait_max {
            child.kill()?;
            child.wait()?;

            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "{} gave no answer in {} s",
                    name(command),
                    wait_max.as_secs()
                ),
            ));
        }

        thread::sleep(OUTPUT_CHECK);
    };

    let read = |reader: Option<Reading>| reader.and_then(|reader| reader.join().ok());

    Ok(Output {
        status,
        stdout: read(stdout).unwrap_or(Ok(Vec::new()))?,
        stderr: read(stderr).unwrap_or(Ok(Vec::new()))?,
    })
}

fn start_error(program: &str, err: &io::Error) -> io::Error {
    io::Error::new(err.kind(), format!("could not run {program}: {err}"))
}

fn read_all(mut pipe: impl Read + Send + 'static) -> Reading {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes)?;

        Ok(bytes)
    })
}

pub fn run(command: &mut Command) -> io::Result<()> {
    let status = command.status();
    let status = status.map_err(|err| start_error(&name(command), &err))?;

    if status.success() {
        Ok(())
    } else {
        Err(failure(&name(command), status, b""))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const WAIT_MAX: Duration = Duration::from_secs(20);

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);

        command
    }

    #[test]
    fn a_long_output_is_read_whole() {
        let mut command = shell("head -c 300000 /dev/zero; echo no >&2; exit 3");
        let output = output_within(&mut command, WAIT_MAX).unwrap();

        assert_eq!(output.stdout.len(), 300_000);
        assert_eq!(output.stderr, b"no\n");
        assert_eq!(output.status.code(), Some(3));
    }

    #[test]
    fn a_silent_command_is_stopped() {
        let mut command = Command::new("sleep");
        let err = output_within(command.arg("20"), Duration::from_millis(50)).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn a_failure_is_never_an_answer() {
        let error = |script| {
            answer_within(&mut shell(script), WAIT_MAX)
                .unwrap_err()
                .to_string()
        };

        assert_eq!(error("echo half; echo no disk >&2; exit 1"), "no disk");
        assert_eq!(error("echo half; exit 3"), "sh failed, exit status: 3");

        let mut missing = Command::new("/no/such/program");
        let err = answer_within(&mut missing, WAIT_MAX).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().starts_with("could not run program: "));
    }
}
