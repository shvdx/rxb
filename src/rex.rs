use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

use crate::skills::write_own;

const ACTION: &str = include_str!("../rex/rxb_sim.lua");
const MARK: &str = "-- Installed by `rxb rex install`";
const MODULE: &str = "rxb_sim";

pub fn install() -> io::Result<()> {
    let folder = folder()?;
    fs::create_dir_all(&folder)?;

    let action = folder.join(format!("{MODULE}.lua"));
    let what = write_own(&action, ACTION, MARK).map_err(|err| error_at(&action, &err))?;

    println!("{MODULE}.lua {what} => {}", action.display());

    let init = folder.join("init.lua");
    let is_new = add_line(&init).map_err(|err| error_at(&init, &err))?;

    if is_new {
        println!("init.lua loads it now => {}", init.display());
        println!("for a key, add this to it: rex.bind('alt+s', '{MODULE}')");
    }

    reload()
}

fn folder() -> io::Result<PathBuf> {
    let variable = if cfg!(windows) {
        "APPDATA"
    } else {
        "XDG_CONFIG_HOME"
    };

    if let Some(folder) = env::var_os(variable).filter(|folder| !folder.is_empty()) {
        return Ok(PathBuf::from(folder).join("rex"));
    }

    let home = env::home_dir().ok_or_else(|| io::Error::other("no home folder"))?;

    Ok(home.join(".config").join("rex"))
}

fn error_at(path: &Path, err: &io::Error) -> io::Error {
    io::Error::other(format!("{}: {err}", path.display()))
}

fn add_line(init: &Path) -> io::Result<bool> {
    let mut text = match fs::read_to_string(init) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err),
    };

    if text.lines().any(loads_action) {
        return Ok(false);
    }

    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }

    text.push_str(&format!("require '{MODULE}'\n"));
    fs::write(init, text)?;

    Ok(true)
}

fn loads_action(line: &str) -> bool {
    let code = line.split("--").next().unwrap_or_default();
    let names = [format!("'{MODULE}'"), format!("\"{MODULE}\"")];

    code.contains("require") && names.iter().any(|name| code.contains(name))
}

fn reload() -> io::Result<()> {
    let output = Command::new(program())
        .args(["--autostart=false", "config", "reload"])
        .output();

    match output {
        Ok(output) if output.status.success() => {
            println!("Rex reloaded its config, search for Simulators in its command palette");

            Ok(())
        }
        Ok(output) => {
            let reason = String::from_utf8_lossy(&output.stderr);

            Err(io::Error::other(format!(
                "installed, but Rex didn't reload its config: {}",
                reason.trim()
            )))
        }
        Err(err) => Err(io::Error::other(format!(
            "installed, but could not run rex: {err}, run: rex config reload"
        ))),
    }
}

fn program() -> PathBuf {
    let folder = env::var_os("REX_BIN_DIR").map(PathBuf::from);
    let program = folder.map(|folder| folder.join("rex"));

    program
        .filter(|program| program.is_file())
        .unwrap_or_else(|| PathBuf::from("rex"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_action_has_the_mark() {
        assert!(ACTION.starts_with(MARK));
    }

    #[test]
    fn the_line_is_added_once_and_the_rest_stays() {
        let home = tempfile::tempdir().unwrap();
        let init = home.path().join("init.lua");
        let text = || fs::read_to_string(&init).unwrap();

        assert!(add_line(&init).unwrap());
        assert_eq!(text(), "require 'rxb_sim'\n");

        fs::write(&init, "require 'keys'\n-- require 'rxb_sim'").unwrap();
        assert!(add_line(&init).unwrap());
        assert!(!add_line(&init).unwrap());
        assert_eq!(
            text(),
            "require 'keys'\n-- require 'rxb_sim'\nrequire 'rxb_sim'\n"
        );

        for line in [
            "require(\"rxb_sim\")",
            "  local sim = require 'rxb_sim' -- mine",
        ] {
            fs::write(&init, line).unwrap();
            assert!(!add_line(&init).unwrap());
            assert_eq!(text(), line);
        }
    }
}
