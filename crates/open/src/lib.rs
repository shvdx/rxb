use std::{
    fs::{self, File},
    io::{self, IsTerminal, Read},
    path::Path,
};

mod album;
mod code;
mod find;
mod help;
mod html;
mod html_blocks;
mod inline;
mod kitty;
mod markdown;
mod page;
mod picture;
mod rows;
mod table;
mod view;

use album::{Album, can_show_pictures};

const FILE_SIZE_MAX: u64 = 16 * 1024 * 1024;

pub fn run(file: &Path) -> io::Result<()> {
    let source = read(file).map_err(|err| {
        let name = file.to_string_lossy();
        io::Error::other(format!("{}: {err}", text::printable(&name, 0)))
    })?;

    if !io::stdout().is_terminal() {
        return Err(io::Error::other("this screen needs a terminal"));
    }

    let name = file.file_name().unwrap_or(file.as_os_str());
    let name = name.to_string_lossy();

    let folder = file.parent().unwrap_or(Path::new(""));
    let album = Album::new(folder, can_show_pictures());

    view::run(
        &text::printable(&name, 0),
        &markdown::blocks(&source),
        album,
    )
}

fn read(file: &Path) -> io::Result<String> {
    let kind = fs::metadata(file)?;

    if kind.is_dir() {
        return Err(io::Error::other("this is a folder"));
    }

    if !kind.is_file() {
        return Err(io::Error::other("this is not a regular file"));
    }

    check_ending(file)?;

    let mut bytes = Vec::new();
    File::open(file)?
        .take(FILE_SIZE_MAX + 1)
        .read_to_end(&mut bytes)?;

    if bytes.len() as u64 > FILE_SIZE_MAX {
        let megabytes = FILE_SIZE_MAX / 1024 / 1024;
        return Err(io::Error::other(format!("larger than {megabytes} MB")));
    }

    if bytes.contains(&0) {
        return Err(io::Error::other("this is not a text file"));
    }

    let source = String::from_utf8_lossy(&bytes);

    Ok(source.trim_start_matches('\u{feff}').to_owned())
}

fn check_ending(file: &Path) -> io::Result<()> {
    let Some(ending) = file.extension() else {
        return Err(io::Error::other("can't show files without an ending yet"));
    };

    let ending = ending.to_string_lossy().to_lowercase();

    if matches!(ending.as_str(), "md" | "markdown") {
        return Ok(());
    }

    Err(io::Error::other(format!(
        "can't show .{} files yet",
        text::printable(&ending, 0)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_readable_markdown_is_opened() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let read_as = |name: &str, bytes: &[u8]| {
            let file = folder.path().join(name);
            fs::write(&file, bytes).expect("a written file");
            read(&file).map_err(|err| err.to_string())
        };

        assert_eq!(read_as("a.md", b"\xef\xbb\xbf# a"), Ok("# a".to_owned()));
        assert_eq!(read_as("b.MD", b"\xff"), Ok("\u{fffd}".to_owned()));
        assert_eq!(read_as("c.markdown", b""), Ok(String::new()));

        let refused = |name, bytes: &[u8]| read_as(name, bytes).expect_err("refused");
        let large = vec![b'a'; FILE_SIZE_MAX as usize + 1];

        assert_eq!(refused("d.md", b"a\0b"), "this is not a text file");
        assert_eq!(refused("e.png", b"a"), "can't show .png files yet");
        assert_eq!(refused("f", b"a"), "can't show files without an ending yet");
        assert_eq!(refused("g.md", &large), "larger than 16 MB");
        assert!(read_as("h.md", &large[1..]).is_ok());

        let error = read(folder.path()).expect_err("a folder");
        assert_eq!(error.to_string(), "this is a folder");

        let error = read(&folder.path().join("gone.png")).expect_err("no file");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
