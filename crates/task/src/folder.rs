use std::{env, fs, io, path::PathBuf};

pub fn db_path() -> io::Result<PathBuf> {
    let data = data_dir().ok_or_else(|| io::Error::other("no data directory for tasks.db"))?;

    let dir = data.join("rxb");
    fs::create_dir_all(&dir)
        .map_err(|err| io::Error::other(format!("could not create {}: {err}", dir.display())))?;

    access::make_private(&dir).map_err(|err| {
        io::Error::other(format!("could not make {} private: {err}", dir.display()))
    })?;

    Ok(dir.join("tasks.db"))
}

fn data_dir() -> Option<PathBuf> {
    if let Some(data) = env_dir("XDG_DATA_HOME") {
        return Some(data);
    }

    if cfg!(windows) {
        return env_dir("LOCALAPPDATA");
    }

    Some(env_dir("HOME")?.join(".local/share"))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(unix)]
mod access {
    use std::{
        fs::{self, Permissions},
        io::{self, ErrorKind},
        os::unix::fs::PermissionsExt,
        path::Path,
    };

    const OTHERS: u32 = 0o077;
    const NOT_OURS: [ErrorKind; 2] = [ErrorKind::PermissionDenied, ErrorKind::ReadOnlyFilesystem];

    pub fn make_private(dir: &Path) -> io::Result<()> {
        let mode = fs::metadata(dir)?.permissions().mode();

        if mode & OTHERS == 0 {
            return Ok(());
        }

        match fs::set_permissions(dir, Permissions::from_mode(mode & !OTHERS)) {
            Err(err) if NOT_OURS.contains(&err.kind()) => Ok(()),
            result => result,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_folder_is_closed_to_other_users() {
            let folder = tempfile::tempdir().unwrap();
            let mode = || folder.path().metadata().unwrap().permissions().mode() & 0o777;

            for (before, after) in [(0o755, 0o700), (0o500, 0o500)] {
                fs::set_permissions(folder.path(), Permissions::from_mode(before)).unwrap();
                make_private(folder.path()).unwrap();

                assert_eq!(mode(), after);
            }
        }
    }
}

#[cfg(not(unix))]
mod access {
    use std::{io, path::Path};

    pub fn make_private(_: &Path) -> io::Result<()> {
        Ok(())
    }
}
