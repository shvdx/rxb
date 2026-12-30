use std::{
    fmt::Display,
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
const UTF16_LITTLE: &[u8] = b"\xff\xfe";
const UTF16_BIG: &[u8] = b"\xfe\xff";

const START_SIZE: u64 = 8000;
const CONTROLS_PER_TEXT: usize = 50;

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
    #[value(alias = "txt")]
    Text,
    Hex,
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

        match kind_for(file, self.kind) {
            Ok(Kind::Image) if !is_svg => return Err("a picture can't be edited".to_owned()),
            Ok(Kind::Pdf) => return Err("a PDF can't be edited".to_owned()),
            Ok(Kind::Hex) => return Err("bytes can't be edited here".to_owned()),
            _ => {}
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

pub fn kind_for(file: &Path, kind: Option<Kind>) -> io::Result<Kind> {
    if let Some(kind) = kind.or_else(|| kind_of(file)) {
        return Ok(kind);
    }

    let mut start = Vec::new();
    File::open(file)?.take(START_SIZE).read_to_end(&mut start)?;

    Ok(kind_in(&start))
}

pub fn kind_of(file: &Path) -> Option<Kind> {
    let ending = file.extension()?.to_string_lossy().to_lowercase();

    match ending.as_str() {
        "json" | "jsonc" | "jsonl" | "ndjson" => Some(Kind::Json),
        "md" | "markdown" => Some(Kind::Markdown),
        "mermaid" | "mmd" => Some(Kind::Mermaid),
        "pdf" => Some(Kind::Pdf),
        "gif" | "jpeg" | "jpg" | "png" | "svg" | "webp" => Some(Kind::Image),
        _ => None,
    }
}

fn kind_in(bytes: &[u8]) -> Kind {
    let start = &bytes[..bytes.len().min(START_SIZE as usize)];

    if is_pdf(start) {
        Kind::Pdf
    } else if decode::has_picture_start(start) {
        Kind::Image
    } else if is_text(start) {
        Kind::Text
    } else {
        Kind::Hex
    }
}

pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(PDF_START)
}

fn is_text(start: &[u8]) -> bool {
    if let Some(mut units) = utf16_units(start) {
        return units.all(|unit| unit != 0);
    }

    if start.contains(&0) {
        return false;
    }

    let is_utf8 = match str::from_utf8(start) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none(),
    };
    let controls = start.iter().filter(|byte| is_control(**byte)).count();

    is_utf8 || controls * CONTROLS_PER_TEXT <= start.len()
}

fn is_control(byte: u8) -> bool {
    byte.is_ascii_control() && !matches!(byte, b'\x08'..=b'\r' | b'\x1b')
}

fn utf16_units(bytes: &[u8]) -> Option<impl Iterator<Item = u16>> {
    let is_little = bytes.starts_with(UTF16_LITTLE);

    if !is_little && !bytes.starts_with(UTF16_BIG) {
        return None;
    }

    let (pairs, _) = bytes[UTF16_LITTLE.len()..].as_chunks::<2>();

    Some(pairs.iter().map(move |&pair| {
        if is_little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    }))
}

pub fn language_of(name: &str) -> &str {
    let ending = Path::new(name).extension().and_then(|it| it.to_str());

    ending.unwrap_or(name)
}

pub fn read(file: &Path, kind: Kind) -> io::Result<String> {
    text_as(kind, &up_to(File::open(file)?, TEXT_SIZE_MAX)?)
}

pub fn read_pdf(file: &Path) -> io::Result<Vec<u8>> {
    let bytes = up_to(File::open(file)?, decode::FILE_SIZE_MAX)?;

    if bytes.len() as u64 > decode::FILE_SIZE_MAX {
        return Err(too_large(decode::FILE_SIZE_MAX));
    }

    Ok(bytes)
}

pub fn up_to(source: impl Read, size_max: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(size_max + 1).read_to_end(&mut bytes)?;

    Ok(bytes)
}

pub fn text_as(kind: Kind, bytes: &[u8]) -> io::Result<String> {
    if kind == Kind::Text {
        return decoded(bytes);
    }

    if is_pdf(bytes) {
        return Err(io::Error::other("this is a PDF, open it with --as pdf"));
    }

    if bytes.contains(&0) && !is_text(bytes) {
        return Err(with_hex("this is not a text file"));
    }

    decoded(bytes)
}

fn decoded(bytes: &[u8]) -> io::Result<String> {
    if bytes.len() as u64 > TEXT_SIZE_MAX {
        return Err(with_hex(too_large(TEXT_SIZE_MAX)));
    }

    if let Some(units) = utf16_units(bytes) {
        let letters = char::decode_utf16(units);

        return Ok(letters
            .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect());
    }

    let source = String::from_utf8_lossy(bytes);

    Ok(source.trim_start_matches('\u{feff}').to_owned())
}

pub fn with_hex(reason: impl Display) -> io::Error {
    io::Error::other(format!("{reason}, --as hex shows its bytes"))
}

fn too_large(size_max: u64) -> io::Error {
    let megabytes = size_max / 1024 / 1024;

    io::Error::other(format!("larger than {megabytes} MB"))
}

pub fn piped(kind: Option<Kind>) -> io::Result<(Vec<u8>, Option<Kind>)> {
    let mut stdin = io::stdin();
    let mut bytes = up_to(&mut stdin, TEXT_SIZE_MAX)?;

    let kind = kind.or_else(|| guessed_kind(&bytes));

    if matches!(kind, Some(Kind::Hex | Kind::Image | Kind::Pdf)) {
        let room = decode::FILE_SIZE_MAX - bytes.len() as u64;
        bytes.extend(up_to(&mut stdin, room)?);
    }

    if bytes.len() as u64 > decode::FILE_SIZE_MAX {
        return Err(too_large(decode::FILE_SIZE_MAX));
    }

    if bytes.is_empty() {
        return Err(io::Error::other("nothing was piped in"));
    }

    Ok((bytes, kind))
}

fn guessed_kind(bytes: &[u8]) -> Option<Kind> {
    if is_picture(bytes) {
        return Some(Kind::Image);
    }

    Some(kind_in(bytes)).filter(|kind| *kind != Kind::Text)
}

fn is_picture(bytes: &[u8]) -> bool {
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
    use crate::page::Shape;

    fn guess(source: &str) -> &'static str {
        match guessed(source.to_owned()) {
            Contents::Json(_) => "json",
            Contents::Pdf(_) => "pdf",
            Contents::Hex(_) => "hex",
            Contents::Page {
                shape: Shape::Picture,
                ..
            } => "diagram",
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
        let read_as = |bytes: &[u8]| text_as(Kind::Markdown, bytes).map_err(|err| err.to_string());

        assert_eq!(read_as(b"\xef\xbb\xbf# a"), Ok("# a".to_owned()));
        assert_eq!(read_as(b"\xff"), Ok("\u{fffd}".to_owned()));
        assert_eq!(read_as(b""), Ok(String::new()));
        assert_eq!(
            read_as(b"a\0b"),
            Err("this is not a text file, --as hex shows its bytes".to_owned())
        );

        assert_eq!(read_as(b"\xff\xfea\0\xe4\0\n\0"), Ok("aä\n".to_owned()));
        assert_eq!(read_as(b"\xfe\xff\0a\0\xe4\0"), Ok("aä".to_owned()));

        let forced = text_as(Kind::Text, b"a\0b").expect("text");
        assert_eq!(forced, "a\0b");
    }

    #[test]
    fn the_ending_decides_how_a_file_is_shown() {
        let kind = |name: &str| kind_of(name.as_ref());

        assert_eq!(kind("a.MD"), Some(Kind::Markdown));
        assert_eq!(kind("a.PNG"), Some(Kind::Image));
        assert_eq!(kind("a.mmd"), Some(Kind::Mermaid));
        assert_eq!(kind("a.svg"), Some(Kind::Image));
        assert_eq!(kind("a.jsonl"), Some(Kind::Json));
        assert_eq!(kind("a.PDF"), Some(Kind::Pdf));
        assert_eq!(["a.mp4", "a.toml", "Makefile"].map(kind), [None; 3]);

        let folder = tempfile::tempdir().expect("a temporary folder");
        let error = check_file(folder.path()).expect_err("a folder");
        assert_eq!(error.to_string(), "this is a folder");

        let error = check_file(&folder.path().join("gone.png")).expect_err("no file");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn the_first_bytes_tell_text_from_other_bytes() {
        let cut_letter = [vec![b'a'; START_SIZE as usize - 1], "ä".into()].concat();
        let late_zero = [vec![b'a'; START_SIZE as usize], vec![0]].concat();
        let latin = b"gr\xfc\xdfe aus M\xfcnchen\n";
        let noise: Vec<u8> = (1..=255).cycle().step_by(7).take(600).collect();

        for text in [
            &b""[..],
            b"a = 1\n",
            b"\x1b[31mred\x1b[0m\r\n",
            latin,
            b"\xff\xfea\0\n\0",
            b"\xfe\xff\0a\0\n",
            &cut_letter,
            &late_zero,
        ] {
            assert_eq!(kind_in(text), Kind::Text, "{text:?}");
        }

        for bytes in [
            &b"SQLite format 3\0"[..],
            b"\x7fELF\x02\x01\x01\0",
            b"\0",
            b"\xff\xfea\0\0\0b\0",
            &noise,
        ] {
            assert_eq!(kind_in(bytes), Kind::Hex, "{bytes:?}");
        }

        assert_eq!(kind_in(b"%PDF-1.7\0"), Kind::Pdf);
        assert_eq!(kind_in(b"\x89PNG\r\n\x1a\n\0\0"), Kind::Image);
    }

    #[test]
    fn piped_text_is_still_guessed_and_other_bytes_are_not() {
        assert_eq!(guessed_kind(b"# a"), None);
        assert_eq!(guessed_kind(b"{\"a\": 1}"), None);
        assert_eq!(guessed_kind(b"\0\x01"), Some(Kind::Hex));
        assert_eq!(guessed_kind(b"%PDF-1.7"), Some(Kind::Pdf));
    }

    #[test]
    fn the_name_tells_the_language() {
        assert_eq!(language_of("main.rs"), "rs");
        assert_eq!(language_of("Makefile"), "Makefile");
        assert_eq!(language_of(".gitignore"), ".gitignore");
    }

    #[test]
    fn only_text_files_that_can_be_written_are_editable() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let editable = |name: &str, is_read_only: bool| {
            let file = folder.path().join(name);
            let bytes = if name == "bytes" { "\0" } else { "a" };
            fs::write(&file, bytes).expect("a written file");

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
        assert!(editable("a.toml", false));
        assert!(!editable("bytes", false));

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
        let error = text_as(Kind::Text, &large).expect_err("too large");
        assert_eq!(
            error.to_string(),
            "larger than 16 MB, --as hex shows its bytes"
        );
        assert!(text_as(Kind::Text, &large[1..]).is_ok());

        let error = text_as(Kind::Markdown, b"%PDF-1.7 ").expect_err("a PDF");
        assert_eq!(error.to_string(), "this is a PDF, open it with --as pdf");
    }
}
