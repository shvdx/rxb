use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};

use crate::{Line, git};

const EMPTY_SHA1: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
const EMPTY_SHA256: &str = "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813";
const ID_LEN_MIN: usize = 7;

const UNIT: u64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binary {
    pub old: Option<Version>,
    pub new: Option<Version>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    id: String,
    file: Option<String>,
    size: Option<u64>,
}

impl Binary {
    pub fn of_ids(old: &str, new: &str) -> Binary {
        let version = |id: &str| {
            (!is_missing(id)).then(|| Version {
                id: id.to_owned(),
                file: None,
                size: None,
            })
        };

        Binary {
            old: version(old),
            new: version(new),
        }
    }

    pub fn label(&self) -> String {
        let what = match (&self.old, &self.new) {
            (None, _) => "new binary file",
            (_, None) => "binary file deleted",
            _ => "binary file changed",
        };
        let sizes: Option<Vec<String>> = [&self.old, &self.new]
            .into_iter()
            .flatten()
            .map(|version| version.size.map(size_label))
            .collect();

        match sizes {
            Some(sizes) => format!("{what} · {}", sizes.join(" → ")),
            None => what.to_owned(),
        }
    }
}

impl Version {
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    pub fn bytes(&self, root: &Path) -> io::Result<Vec<u8>> {
        match &self.file {
            Some(file) => read_file(Path::new(file), self.size.unwrap_or(0)),
            None => git::blob(root, &self.id),
        }
    }
}

fn read_file(file: &Path, size: u64) -> io::Result<Vec<u8>> {
    if !fs::metadata(file)?.is_file() {
        return Err(io::Error::other("it is not a regular file"));
    }

    let mut bytes = Vec::new();
    fs::File::open(file)?
        .take(size + 1)
        .read_to_end(&mut bytes)?;

    if bytes.len() as u64 != size {
        return Err(io::Error::other("it has just changed"));
    }

    Ok(bytes)
}

pub fn empty_note(old: &str, new: &str) -> Option<&'static str> {
    if is_missing(old) && is_empty(new) {
        Some("new empty file")
    } else if is_empty(old) && is_missing(new) {
        Some("empty file deleted")
    } else {
        None
    }
}

fn is_missing(id: &str) -> bool {
    id.bytes().all(|digit| digit == b'0')
}

fn is_empty(id: &str) -> bool {
    id.len() >= ID_LEN_MIN && (EMPTY_SHA1.starts_with(id) || EMPTY_SHA256.starts_with(id))
}

pub fn size_label(bytes: u64) -> String {
    if bytes == 1 {
        return "1 byte".to_owned();
    }

    if bytes < UNIT {
        return format!("{bytes} bytes");
    }

    let (unit, name) = if bytes < UNIT * UNIT {
        (UNIT, "KB")
    } else {
        (UNIT * UNIT, "MB")
    };
    let count = bytes as f64 / unit as f64;

    if count < 10.0 {
        format!("{count:.1} {name}")
    } else {
        format!("{count:.0} {name}")
    }
}

pub fn with_files(lines: &mut [Line]) {
    let mut path: Option<Arc<str>> = None;

    for line in lines {
        match line {
            Line::File(name, _) => path = Some(Arc::clone(name)),
            Line::Binary(binary) => {
                let new = Arc::make_mut(binary).new.as_mut();

                if let (Some(new), Some(path)) = (new, &path) {
                    new.file = Some(path.to_string());
                }
            }
            _ => {}
        }
    }
}

pub fn read_sizes(root: &Path, lines: &mut [Line]) {
    let mut stored = Vec::new();

    for version in versions(lines) {
        match &version.file {
            Some(file) => version.size = fs::metadata(file).ok().map(|meta| meta.len()),
            None => stored.push(version),
        }
    }

    let ids: Vec<&str> = stored.iter().map(|version| version.id.as_str()).collect();
    let sizes = git::blob_sizes(root, &ids).unwrap_or_default();

    for (version, size) in stored.into_iter().zip(sizes) {
        version.size = size;
    }
}

fn versions(lines: &mut [Line]) -> impl Iterator<Item = &mut Version> {
    lines
        .iter_mut()
        .filter_map(|line| match line {
            Line::Binary(binary) => Some(Arc::make_mut(binary)),
            _ => None,
        })
        .flat_map(|binary| [&mut binary.old, &mut binary.new])
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_names_what_happened_and_the_sizes() {
        let version = |size| {
            Some(Version {
                id: "abc1234".to_owned(),
                file: None,
                size,
            })
        };
        let label = |old, new| Binary { old, new }.label();

        assert_eq!(label(None, version(Some(1))), "new binary file · 1 byte");
        assert_eq!(
            label(version(Some(615_070)), version(Some(1_468_006))),
            "binary file changed · 601 KB → 1.4 MB"
        );
        assert_eq!(
            label(version(Some(1023)), None),
            "binary file deleted · 1023 bytes"
        );
        assert_eq!(
            label(version(Some(5)), version(None)),
            "binary file changed"
        );
    }

    #[test]
    fn a_file_is_read_only_while_it_is_the_one_from_the_diff() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("a.png");
        let reason = |size| {
            read_file(&file, size)
                .expect_err("not this file")
                .to_string()
        };

        fs::write(&file, b"four").expect("write");
        assert_eq!(read_file(&file, 4).expect("bytes"), b"four");
        assert_eq!(reason(3), "it has just changed");
        assert_eq!(reason(5), "it has just changed");

        fs::remove_file(&file).expect("remove");
        assert!(read_file(&file, 4).is_err());

        fs::create_dir(&file).expect("folder");
        assert_eq!(reason(4), "it is not a regular file");
    }

    #[test]
    fn empty_files_are_known_by_their_id() {
        let zeros = "0000000";

        assert_eq!(empty_note(zeros, "e69de29"), Some("new empty file"));
        assert_eq!(empty_note(EMPTY_SHA256, zeros), Some("empty file deleted"));
        assert_eq!(empty_note(zeros, "e69de28"), None);
        assert_eq!(empty_note(zeros, "e6"), None);
        assert_eq!(empty_note("abc1234", "e69de29"), None);
    }
}
