use std::{
    env, io,
    process::{Command, Stdio},
};

const REPO: &str = "https://github.com/shvdx/rxb";
const INSTALL: &str = "https://raw.githubusercontent.com/shvdx/rxb/main/install.sh";

pub fn upgrade() -> io::Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let latest = latest()?;

    if !is_newer(&latest, current) {
        println!("rxb {current} is up to date");
        return Ok(());
    }

    let exe = env::current_exe()?.canonicalize()?;
    let dir = exe.parent().expect("binary sits in a directory");

    println!("rxb {current} -> {latest}");

    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("curl -fsSL {INSTALL} | sh"))
        .env("RXB_INSTALL_DIR", dir)
        .env("RXB_VERSION", format!("v{latest}"))
        .env("RXB_NO_MODIFY_PATH", "1")
        .stdin(Stdio::null())
        .status()?;

    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("install failed: {status}")))
    }
}

fn latest() -> io::Result<String> {
    let output = Command::new("curl")
        .args(["-fsSLI", "-o", "/dev/null", "-w", "%{url_effective}"])
        .arg(format!("{REPO}/releases/latest"))
        .stdin(Stdio::null())
        .output()?;

    if !output.status.success() {
        return Err(io::Error::other("could not reach github releases"));
    }

    let url = String::from_utf8_lossy(&output.stdout);
    let tag = url.rsplit('/').next().unwrap_or_default();

    tag.strip_prefix('v')
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other(format!("no release at {url}")))
}

fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |version: &str| -> Option<[u32; 3]> {
        let mut parts = version.split('.').map(|part| part.parse().ok());

        Some([parts.next()??, parts.next()??, parts.next()??])
    };

    match (parse(latest), parse(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_counts_as_newer() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("garbage", "0.1.0"));
        assert!(!is_newer("0.2", "0.1.0"));
    }
}
