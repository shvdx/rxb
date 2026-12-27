use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use clap::ValueEnum;

use crate::{Contents, img::decode, json, json::tree::Tree};

pub const KIND_HELP: &str = "What it is, when the name or the content doesn't tell";
pub const PIPE_NAME: &str = "stdin";

const TEXT_SIZE_MAX: u64 = 16 * 1024 * 1024;
const PDF_START: &[u8] = b"%PDF-";

const DIAGRAMS: &[&str] = &[
    "architecture-beta",
    "block-beta",
    "C4Component",
    "C4Container",
    "C4Context",
    "C4Deployment",
    "C4Dynamic",
    "classDiagram",
    "erDiagram",
    "gantt",
    "gitGraph",
    "gitGraph:",
    "journey",
    "kanban",
    "mindmap",
    "packet-beta",
    "pie",
    "quadrantChart",
    "radar-beta",
    "requirementDiagram",
    "sankey-beta",
    "sequenceDiagram",
    "stateDiagram",
    "stateDiagram-v2",
    "timeline",
    "treemap-beta",
    "xychart-beta",
];
const CHARTS: &[&str] = &["flowchart", "graph"];
const DIRECTIONS: &[&str] = &["BT", "LR", "RL", "TB", "TD"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Kind {
    #[value(alias = "md")]
    Markdown,
    Json,
    #[value(alias = "mmd")]
    Mermaid,
    #[value(alias = "picture")]
    Image,
    Pdf,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Input {
    pub file: Option<PathBuf>,
    pub kind: Option<Kind>,
}

impl Input {
    pub fn of_file(file: &Path) -> Input {
        Input {
            file: Some(file.to_owned()),
            kind: None,
        }
    }

    pub fn name(&self) -> String {
        let name = match &self.file {
            Some(file) => file.file_name().unwrap_or(file.as_os_str()),
            None => PIPE_NAME.as_ref(),
        };

        text::printable(&name.to_string_lossy(), 0).into_owned()
    }

    pub fn editable(&self) -> Result<&Path, String> {
        let Some(file) = &self.file else {
            return Err("piped input can't be edited".to_owned());
        };

        let is_svg = file
            .extension()
            .is_some_and(|it| it.eq_ignore_ascii_case("svg"));
        let kind = self.kind.or_else(|| kind_of(file).ok());

        if kind == Some(Kind::Image) && !is_svg {
            return Err("a picture can't be edited".to_owned());
        }

        if kind == Some(Kind::Pdf) {
            return Err("a PDF can't be edited".to_owned());
        }

        match File::options().write(true).open(file) {
            Ok(_) => Ok(file),
            Err(err) => Err(format!("this file can't be edited: {err}")),
        }
    }

    pub fn folder(&self) -> &Path {
        let folder = self.file.as_ref().and_then(|file| file.parent());

        folder.unwrap_or(Path::new(""))
    }
}

pub fn check_file(file: &Path) -> io::Result<()> {
    let found = fs::metadata(file)?;

    if found.is_dir() {
        return Err(io::Error::other("this is a folder"));
    }

    if !found.is_file() {
        return Err(io::Error::other("this is not a regular file"));
    }

    Ok(())
}

pub fn kind_of(file: &Path) -> io::Result<Kind> {
    let Some(ending) = file.extension() else {
        return Err(io::Error::other(
            "can't tell what this is without an ending, name it with --as",
        ));
    };

    let ending = ending.to_string_lossy().to_lowercase();

    match ending.as_str() {
        "json" | "jsonc" | "jsonl" | "ndjson" => Ok(Kind::Json),
        "md" | "markdown" => Ok(Kind::Markdown),
        "mermaid" | "mmd" => Ok(Kind::Mermaid),
        "pdf" => Ok(Kind::Pdf),
        "gif" | "jpeg" | "jpg" | "png" | "svg" | "webp" => Ok(Kind::Image),
        _ => Err(io::Error::other(format!(
            "can't show .{} files yet",
            text::printable(&ending, 0)
        ))),
    }
}

pub fn read(file: &Path) -> io::Result<String> {
    text_of(&up_to(File::open(file)?, TEXT_SIZE_MAX)?)
}

pub fn read_pdf(file: &Path) -> io::Result<Vec<u8>> {
    let bytes = up_to(File::open(file)?, decode::FILE_SIZE_MAX)?;

    if bytes.len() as u64 > decode::FILE_SIZE_MAX {
        return Err(too_large(decode::FILE_SIZE_MAX));
    }

    Ok(bytes)
}

fn up_to(source: impl Read, size_max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(size_max + 1).read_to_end(&mut bytes)?;

    Ok(bytes)
}

pub fn text_of(bytes: &[u8]) -> io::Result<String> {
    if is_pdf(bytes) {
        return Err(io::Error::other("this is a PDF, open it with --as pdf"));
    }

    if bytes.len() as u64 > TEXT_SIZE_MAX {
        return Err(too_large(TEXT_SIZE_MAX));
    }

    if bytes.contains(&0) {
        return Err(io::Error::other("this is not a text file"));
    }

    let source = String::from_utf8_lossy(bytes);

    Ok(source.trim_start_matches('\u{feff}').to_owned())
}

fn too_large(size_max: u64) -> io::Error {
    let megabytes = size_max / 1024 / 1024;

    io::Error::other(format!("larger than {megabytes} MB"))
}

pub fn piped() -> io::Result<Vec<u8>> {
    let mut stdin = io::stdin();
    let mut bytes = up_to(&mut stdin, TEXT_SIZE_MAX)?;

    if is_pdf(&bytes) || is_picture(&bytes) {
        let room = decode::FILE_SIZE_MAX - bytes.len() as u64;
        bytes.extend(up_to(&mut stdin, room)?);
    }

    if bytes.len() as u64 > decode::FILE_SIZE_MAX {
        return Err(too_large(decode::FILE_SIZE_MAX));
    }

    if bytes.is_empty() {
        return Err(io::Error::other("nothing was piped in"));
    }

    Ok(bytes)
}

pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(PDF_START)
}

pub fn is_picture(bytes: &[u8]) -> bool {
    let is_markup = bytes.trim_ascii_start().starts_with(b"<");

    if is_markup {
        decode::size_in(bytes).is_ok()
    } else {
        decode::has_picture_start(bytes)
    }
}

pub fn guessed(source: String) -> Contents {
    if is_diagram(&source) {
        return Contents::diagram(source);
    }

    let start = source.trim_start();
    let rest = start.strip_prefix(['{', '[']).unwrap_or_default();

    let is_block = start.starts_with('{') || rest.trim_start().starts_with(['{', '"']);
    let may_be_json = !start.starts_with(['#', '<', '*', '>']);

    if may_be_json {
        match Tree::read(source.clone()) {
            Ok(tree) if tree.has_values() => return Contents::Json(tree),
            Err(mistake) if is_block => {
                return Contents::page(json::mistake::page_of(&source, mistake));
            }
            _ => {}
        }
    }

    Contents::markdown(&source)
}

fn is_diagram(source: &str) -> bool {
    let mut lines = without_settings(source)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("%%"));

    let Some(first) = lines.next() else {
        return false;
    };

    let mut words = first.trim_end_matches(';').split_whitespace();
    let name = words.next().unwrap_or_default();
    let next = words.next();

    if CHARTS.contains(&name) {
        let next = next.map(|word| word.trim_end_matches(';'));

        return next.is_some_and(|word| DIRECTIONS.contains(&word));
    }

    DIAGRAMS.contains(&name) && next.is_none_or(|word| matches!(word, "title" | "showData"))
}

fn without_settings(source: &str) -> &str {
    let inside = source.strip_prefix("---\n");

    inside
        .and_then(|inside| inside.split_once("\n---\n"))
        .map_or(source, |(_, rest)| rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guess(source: &str) -> &'static str {
        match guessed(source.to_owned()) {
            Contents::Json(_) => "json",
            Contents::Pdf(_) => "pdf",
            Contents::Page { is_alone: true, .. } => "diagram",
            Contents::Page { blocks, .. } => {
                let start = format!("{:?}", blocks.first());

                if start.contains("not valid JSON") {
                    "broken json"
                } else {
                    "markdown"
                }
            }
        }
    }

    #[test]
    fn the_content_tells_what_it_is() {
        for source in [
            "{\"a\": 1}",
            " \n[1, 2]",
            "// a\n{}",
            "{}\n{}",
            "true",
            "\"a\"",
        ] {
            assert_eq!(guess(source), "json", "{source}");
        }

        for source in ["{\"a\": 1", "[{\"a\": 1},", "[\"a\" \"b\"]"] {
            assert_eq!(guess(source), "broken json", "{source}");
        }

        for source in [
            "# a",
            "[![a](b)](c)",
            "[1] a note",
            "- one\n- two",
            "1. one",
            "pie is good",
            "graph paper",
            "timeline of events",
            "<p>a</p>",
            "// a",
            "",
            "---\na: 1\n---\n# b",
        ] {
            assert_eq!(guess(source), "markdown", "{source}");
        }

        for source in [
            "graph TD\n  A-->B",
            "flowchart LR; A-->B",
            "%% note\n\nsequenceDiagram\n  A->>B: c",
            "---\ntitle: a\n---\npie title b\n  \"c\": 1",
        ] {
            assert_eq!(guess(source), "diagram", "{source}");
        }
    }

    #[test]
    fn only_readable_text_is_opened() {
        let read_as = |bytes: &[u8]| text_of(bytes).map_err(|err| err.to_string());

        assert_eq!(read_as(b"\xef\xbb\xbf# a"), Ok("# a".to_owned()));
        assert_eq!(read_as(b"\xff"), Ok("\u{fffd}".to_owned()));
        assert_eq!(read_as(b""), Ok(String::new()));
        assert_eq!(read_as(b"a\0b"), Err("this is not a text file".to_owned()));
    }

    #[test]
    fn the_ending_decides_how_a_file_is_shown() {
        let kind = |name: &str| kind_of(name.as_ref()).map_err(|err| err.to_string());

        assert_eq!(kind("a.MD"), Ok(Kind::Markdown));
        assert_eq!(kind("a.PNG"), Ok(Kind::Image));
        assert_eq!(kind("a.mmd"), Ok(Kind::Mermaid));
        assert_eq!(kind("a.svg"), Ok(Kind::Image));
        assert_eq!(kind("a.jsonl"), Ok(Kind::Json));
        assert_eq!(kind("a.PDF"), Ok(Kind::Pdf));
        assert_eq!(kind("a.mp4"), Err("can't show .mp4 files yet".to_owned()));
        assert!(kind("a").is_err_and(|err| err.contains("--as")));

        let folder = tempfile::tempdir().expect("a temporary folder");
        let error = check_file(folder.path()).expect_err("a folder");
        assert_eq!(error.to_string(), "this is a folder");

        let error = check_file(&folder.path().join("gone.png")).expect_err("no file");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn only_text_files_that_can_be_written_are_editable() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let editable = |name: &str, is_read_only: bool| {
            let file = folder.path().join(name);
            fs::write(&file, "a").expect("a written file");

            let mut permissions = fs::metadata(&file).expect("a file").permissions();
            permissions.set_readonly(is_read_only);
            fs::set_permissions(&file, permissions).expect("new permissions");

            Input::of_file(&file).editable().is_ok()
        };

        assert!(editable("a.md", false));
        assert!(editable("a.SVG", false));
        assert!(!editable("a.png", false));
        assert!(!editable("a.pdf", false));
        assert!(!editable("b.json", true));

        assert!(Input::default().editable().is_err());
        assert!(
            Input::of_file(&folder.path().join("gone.md"))
                .editable()
                .is_err()
        );
        assert_eq!(fs::read(folder.path().join("a.md")).expect("a file"), b"a");
    }

    #[test]
    fn pictures_are_known_by_their_first_bytes() {
        let mut png = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(4, 4)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("a picture");

        assert!(is_picture(png.get_ref()));
        assert!(is_picture(
            b" <svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>"
        ));

        assert!(!is_picture(b"<!DOCTYPE html><html></html>"));
        assert!(!is_picture(b"BM is not a picture"));
        assert!(!is_picture(b""));
    }

    #[test]
    fn only_so_much_is_read() {
        let bytes = up_to(io::repeat(b'a'), 9).expect("bytes");
        assert_eq!(bytes.len(), 10);

        let large = vec![b'a'; TEXT_SIZE_MAX as usize + 1];
        let error = text_of(&large).expect_err("too large");
        assert_eq!(error.to_string(), "larger than 16 MB");
        assert!(text_of(&large[1..]).is_ok());

        let error = text_of(b"%PDF-1.7 ").expect_err("a PDF");
        assert_eq!(error.to_string(), "this is a PDF, open it with --as pdf");
    }
}
