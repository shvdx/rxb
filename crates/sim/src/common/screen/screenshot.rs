use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
};

const SAME_SECOND_MAX: u32 = 9;

pub fn free_path(program: &str, name: &str) -> io::Result<PathBuf> {
    let output = Command::new("date").arg("+%Y-%m-%d at %H.%M.%S").output()?;
    let taken_at = String::from_utf8_lossy(&output.stdout);
    let title = title(program, name, taken_at.trim());

    let folder = folder()?;
    let mut paths = (1..=SAME_SECOND_MAX).map(|count| match count {
        1 => folder.join(format!("{title}.png")),
        _ => folder.join(format!("{title} {count}.png")),
    });

    paths
        .find(|path| !path.exists())
        .ok_or_else(|| io::Error::other(format!("{title}.png is there already")))
}

fn title(program: &str, name: &str, taken_at: &str) -> String {
    let name = name.replace(['/', ':'], "-");

    format!("{program} Screenshot - {name} - {taken_at}")
}

fn folder() -> io::Result<PathBuf> {
    let home = env::home_dir().ok_or_else(|| io::Error::other("there is no home folder"))?;
    let desktop = home.join("Desktop");

    if desktop.is_dir() {
        return Ok(desktop);
    }

    let named = Command::new("xdg-user-dir").arg("DESKTOP").output();
    let named = named.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());

    match named {
        Ok(named) if Path::new(&named).is_dir() => Ok(PathBuf::from(named)),
        _ => Ok(home),
    }
}

pub fn saved_note(path: &Path) -> String {
    let folder = path.parent();

    match folder.filter(|folder| env::home_dir().as_deref() != Some(folder)) {
        Some(folder) => {
            let name = folder.file_name().unwrap_or(folder.as_os_str());

            format!("Screenshot saved to {}", name.to_string_lossy())
        }
        None => "Screenshot saved to your home folder".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screenshot_is_named_like_apples() {
        assert_eq!(
            title("Simulator", "iPhone 17", "2026-12-24 at 14.16.05"),
            "Simulator Screenshot - iPhone 17 - 2026-12-24 at 14.16.05"
        );
        assert_eq!(
            title("Emulator", "../a:b", "now"),
            "Emulator Screenshot - ..-a-b - now"
        );
    }

    #[test]
    fn the_note_names_the_folder() {
        let home = env::home_dir().expect("a home folder");

        assert_eq!(
            saved_note(Path::new("/somewhere/Schreibtisch/a.png")),
            "Screenshot saved to Schreibtisch"
        );
        assert_eq!(
            saved_note(&home.join("a.png")),
            "Screenshot saved to your home folder"
        );
    }
}
