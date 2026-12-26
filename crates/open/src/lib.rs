use std::{
    env,
    fs::{self, File},
    io::{self, IsTerminal, Read},
    path::{self, Path, PathBuf},
    process::Stdio,
};

use split::{Split, kept_open};

mod album;
mod code;
mod diagram;
mod facts;
mod find;
mod folds;
mod frame;
mod help;
mod html;
mod html_blocks;
mod inline;
mod kitty;
mod laid;
mod letters;
mod link;
mod load;
mod markdown;
mod notes;
mod outline;
mod page;
mod picture;
mod rows;
mod sheet;
mod shelf;
mod shrink;
mod svg;
mod table;
mod view;
mod web;
mod workers;

use album::check_picture;
use page::{Block, Content};
use picture::{Address, Picture};

pub use split::{HELP as SPLIT_HELP, Side};

const FILE_SIZE_MAX: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Diagram,
    Markdown,
    Picture,
}

struct Document {
    file: PathBuf,
    blocks: Vec<Block>,
    is_alone: bool,
}

pub fn run(file: &Path, side: Option<Side>) -> io::Result<()> {
    let split = side.map(Split::new).transpose()?;

    let document = Document::open(file).map_err(|err| {
        let name = file.to_string_lossy();
        io::Error::other(format!("{}: {err}", text::printable(&name, 0)))
    })?;

    if let Some(split) = split {
        return show_in(&split, file);
    }

    if !io::stdout().is_terminal() {
        return Err(io::Error::other("this screen needs a terminal"));
    }

    view::run(document)
}

fn show_in(split: &Split, file: &Path) -> io::Result<()> {
    let program = env::current_exe()?;
    let file = path::absolute(file)?;
    let file = file
        .to_str()
        .ok_or_else(|| io::Error::other("--split can't pass on a name that is not UTF-8"))?;

    let shown = kept_open(&program, &["open", "--", file], &[]);
    let output = split.command(&shown).stdin(Stdio::null()).output()?;

    if output.status.success() {
        return Ok(());
    }

    let reason = String::from_utf8_lossy(&output.stderr);
    let reason = text::printable(reason.trim(), 0);

    Err(io::Error::other(format!(
        "could not split the pane: {reason}"
    )))
}

impl Document {
    fn open(file: &Path) -> io::Result<Document> {
        let kind = kind_of(file)?;

        let blocks = match kind {
            Kind::Diagram => vec![diagram_block(read(file)?)],
            Kind::Markdown => markdown::blocks(&read(file)?),
            Kind::Picture => {
                check_picture(file)?;

                vec![picture_block(file)]
            }
        };

        Ok(Document {
            file: file.to_owned(),
            blocks,
            is_alone: kind != Kind::Markdown,
        })
    }
}

fn diagram_block(source: String) -> Block {
    Block {
        anchors: Vec::new(),
        lead: Vec::new(),
        content: Content::Diagram(source),
        gap: None,
        is_centered: false,
    }
}

fn picture_block(file: &Path) -> Block {
    let name = file.file_name().unwrap_or(file.as_os_str());
    let name = name.to_string_lossy().into_owned();

    let label = format!("[image: {}]", text::printable(&name, 0));
    let file = Address::File(name);
    let picture = Picture::new(file.clone(), file, label);

    Block {
        anchors: Vec::new(),
        lead: Vec::new(),
        content: Content::Pictures(vec![picture]),
        gap: None,
        is_centered: false,
    }
}

fn read(file: &Path) -> io::Result<String> {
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

fn kind_of(file: &Path) -> io::Result<Kind> {
    let found = fs::metadata(file)?;

    if found.is_dir() {
        return Err(io::Error::other("this is a folder"));
    }

    if !found.is_file() {
        return Err(io::Error::other("this is not a regular file"));
    }

    let Some(ending) = file.extension() else {
        return Err(io::Error::other("can't show files without an ending yet"));
    };

    let ending = ending.to_string_lossy().to_lowercase();

    match ending.as_str() {
        "md" | "markdown" => Ok(Kind::Markdown),
        "mermaid" | "mmd" => Ok(Kind::Diagram),
        "gif" | "jpeg" | "jpg" | "png" | "svg" | "webp" => Ok(Kind::Picture),
        _ => Err(io::Error::other(format!(
            "can't show .{} files yet",
            text::printable(&ending, 0)
        ))),
    }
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
        assert_eq!(refused("g.md", &large), "larger than 16 MB");
        assert!(read_as("h.md", &large[1..]).is_ok());
    }

    #[test]
    fn the_ending_decides_how_a_file_is_shown() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let kind = |name: &str| {
            let file = folder.path().join(name);
            fs::write(&file, "text").expect("a written file");
            kind_of(&file).map_err(|err| err.to_string())
        };

        assert_eq!(kind("a.MD"), Ok(Kind::Markdown));
        assert_eq!(kind("a.PNG"), Ok(Kind::Picture));
        assert_eq!(kind("a.mmd"), Ok(Kind::Diagram));
        assert_eq!(kind("a.svg"), Ok(Kind::Picture));
        assert_eq!(kind("a.pdf"), Err("can't show .pdf files yet".to_owned()));
        assert_eq!(
            kind("a"),
            Err("can't show files without an ending yet".to_owned())
        );

        let error = kind_of(folder.path()).expect_err("a folder");
        assert_eq!(error.to_string(), "this is a folder");

        let error = kind_of(&folder.path().join("gone.png")).expect_err("no file");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
