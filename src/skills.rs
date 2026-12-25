use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const SKILLS: [(&str, &str); 2] = [
    ("rxb-sim", include_str!("../skills/rxb-sim/SKILL.md")),
    ("rxb-task", include_str!("../skills/rxb-task/SKILL.md")),
];

const MARK: &str = "<!-- Installed by `rxb skills install`";
const IS_LINK: &str = "it's a link, remove it first";

pub fn install() -> io::Result<()> {
    let mut failed = 0;

    for folder in folders()? {
        for (name, text) in SKILLS {
            let path = folder.join(name);

            match install_one(&path, text) {
                Ok(what) => println!("{name} {what} => {}", path.display()),
                Err(err) => {
                    eprintln!("{name} not installed => {}: {err}", path.display());
                    failed += 1;
                }
            }
        }
    }

    if failed > 0 {
        return Err(io::Error::other(format!("{failed} not installed")));
    }

    Ok(())
}

fn folders() -> io::Result<[PathBuf; 2]> {
    let home = env::home_dir().ok_or_else(|| io::Error::other("no home folder"))?;
    let claude = env::var_os("CLAUDE_CONFIG_DIR").filter(|folder| !folder.is_empty());
    let claude = claude.map_or_else(|| home.join(".claude"), PathBuf::from);

    Ok([home.join(".agents"), claude].map(|folder| folder.join("skills")))
}

fn install_one(folder: &Path, text: &str) -> io::Result<&'static str> {
    let file = folder.join("SKILL.md");

    if folder.is_symlink() {
        return Err(io::Error::other(IS_LINK));
    }

    fs::create_dir_all(folder)?;

    write_own(&file, text, MARK)
}

pub fn write_own(file: &Path, text: &str, mark: &str) -> io::Result<&'static str> {
    if file.is_symlink() {
        return Err(io::Error::other(IS_LINK));
    }

    let before = match fs::read_to_string(file) {
        Ok(before) => Some(before),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };

    let what = match before {
        Some(before) if before == text => return Ok("is up to date"),
        Some(before) if !before.contains(mark) => {
            return Err(io::Error::other(
                "rxb didn't install this file, move it away first",
            ));
        }
        Some(_) => "updated",
        None => "installed",
    };

    fs::write(file, text)?;

    Ok(what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_skill_has_its_name_and_the_mark() {
        for (name, text) in SKILLS {
            assert!(text.starts_with(&format!("---\nname: {name}\ndescription: ")));
            assert!(text.contains(MARK));
        }
    }

    #[test]
    fn only_our_own_file_is_replaced() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("skills").join("one");
        let file = folder.join("SKILL.md");
        let (old, new) = (format!("{MARK} old"), format!("{MARK} new"));

        assert_eq!(install_one(&folder, &old).unwrap(), "installed");
        assert_eq!(install_one(&folder, &old).unwrap(), "is up to date");
        assert_eq!(install_one(&folder, &new).unwrap(), "updated");
        assert_eq!(fs::read_to_string(&file).unwrap(), new);

        fs::write(&file, "written by hand").unwrap();
        assert!(install_one(&folder, &new).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "written by hand");
    }
}
