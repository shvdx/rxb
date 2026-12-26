use std::{
    collections::HashMap,
    num::NonZeroU16,
    ops::Range,
    path::{self, Path, PathBuf},
    sync::Arc,
};

use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::{Position, Rect},
};

use crate::{
    img::picture::without_percents,
    page::{Block, Content},
};

const ADDRESS_LENGTH_MAX: usize = 2048;
const SCHEMES: &[&str] = &["https://", "http://"];
const ANCHOR_PREFIX: &str = "user-content-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Web(String),
    Heading(String),
    File {
        path: String,
        heading: Option<String>,
    },
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkCells {
    pub cols: Range<usize>,
    pub target: Arc<Target>,
}

pub fn target_of(source: &str) -> Option<Target> {
    let source = source.trim();

    if source.is_empty() {
        return None;
    }

    if let Some(name) = source.strip_prefix('#') {
        return Some(Target::Heading(without_percents(name)));
    }

    if source.starts_with("//") {
        return Some(web(&format!("https:{source}")));
    }

    let (path, heading) = match source.split_once('#') {
        Some((path, heading)) => (path, Some(without_percents(heading))),
        None => (source, None),
    };

    Some(match scheme_of(path) {
        Some("http" | "https" | "mailto") => web(source),
        Some(_) => Target::Unknown(source.to_owned()),
        None => Target::File {
            path: without_percents(path.split('?').next().unwrap_or_default()),
            heading,
        },
    })
}

fn scheme_of(source: &str) -> Option<&str> {
    let (scheme, _) = source.split_once(':')?;
    let is_letter = |byte: u8| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte);

    (scheme.len() > 1 && scheme.bytes().all(is_letter)).then_some(scheme)
}

fn web(source: &str) -> Target {
    let mut address = String::with_capacity(source.len());

    for byte in source.bytes() {
        if byte.is_ascii_graphic() {
            address.push(byte.into());
        } else {
            address.push_str(&format!("%{byte:02X}"));
        }
    }

    if address.len() <= ADDRESS_LENGTH_MAX {
        Target::Web(address)
    } else {
        Target::Unknown(source.to_owned())
    }
}

pub fn addresses_in(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;

    while let Some(start) = next_address(text, from) {
        let rest = &text[start..];
        let end = rest.find(|letter: char| letter.is_whitespace() || letter == '<');
        let address = without_punctuation(&rest[..end.unwrap_or(rest.len())]);

        from = start + address.len().max(1);

        let host = address.split_once("://").map_or("", |(_, host)| host);
        let is_inside_word = text[..start].ends_with(char::is_alphanumeric);

        if host.starts_with(char::is_alphanumeric) && !is_inside_word {
            out.push(start..start + address.len());
        }
    }

    out
}

fn next_address(text: &str, from: usize) -> Option<usize> {
    let starts = text[from..].match_indices("http").map(|(at, _)| from + at);
    let mut addresses = starts.filter(|&at| {
        let mut schemes = SCHEMES.iter();
        schemes.any(|scheme| text[at..].starts_with(scheme))
    });

    addresses.next()
}

fn without_punctuation(address: &str) -> &str {
    let opened = address.matches('(').count();
    let mut closed = address.matches(')').count();
    let mut end = address.len();

    while let Some(last) = address[..end].chars().next_back() {
        if last == ')' && closed > opened {
            closed -= 1;
        } else if !"?!.,:;*_~'\"".contains(last) {
            break;
        }

        end -= last.len_utf8();
    }

    &address[..end]
}

pub fn file_in(folder: &Path, path: &str) -> PathBuf {
    let from_root = path.strip_prefix('/').and_then(|rest| {
        let folder = path::absolute(folder).ok()?;
        let root = folder
            .ancestors()
            .find(|above| above.join(".git").exists())?;

        Some(root.join(rest))
    });

    from_root
        .filter(|file| file.exists())
        .unwrap_or_else(|| folder.join(path))
}

pub fn heading_named(blocks: &[Block], name: &str) -> Option<usize> {
    let name = name.strip_prefix(ANCHOR_PREFIX).unwrap_or(name);

    if name.is_empty() {
        return (!blocks.is_empty()).then_some(0);
    }

    let has_anchor = |block: &Block| block.anchors.iter().any(|anchor| anchor == name);

    let name = name.to_lowercase();
    let is_named = |slug: &str| slug == name;
    let ends_like = |slug: &str| slug.starts_with('-') && name.ends_with(slug);

    blocks
        .iter()
        .position(has_anchor)
        .or_else(|| heading_with_slug(blocks, is_named))
        .or_else(|| heading_with_slug(blocks, ends_like))
}

fn heading_with_slug(blocks: &[Block], is_wanted: impl Fn(&str) -> bool) -> Option<usize> {
    let mut seen = HashMap::new();

    blocks.iter().position(|block| {
        let Content::Heading { text, .. } = &block.content else {
            return false;
        };

        let slug = slug(&text.words());
        let count = seen.entry(slug.clone()).or_insert(0);
        *count += 1;

        match *count {
            1 => is_wanted(&slug),
            count => is_wanted(&format!("{slug}-{}", count - 1)),
        }
    })
}

fn slug(words: &str) -> String {
    let kept = |letter: &char| letter.is_alphanumeric() || " -_".contains(*letter);

    words
        .to_lowercase()
        .chars()
        .filter(kept)
        .collect::<String>()
        .replace(' ', "-")
}

impl LinkCells {
    pub fn moved(&self, cols: usize) -> LinkCells {
        LinkCells {
            cols: self.cols.start + cols..self.cols.end + cols,
            target: Arc::clone(&self.target),
        }
    }

    pub fn cut(&self, seen: &Range<usize>) -> Option<LinkCells> {
        let start = self.cols.start.max(seen.start);
        let end = self.cols.end.min(seen.end);

        (start < end).then(|| LinkCells {
            cols: start - seen.start..end - seen.start,
            target: Arc::clone(&self.target),
        })
    }

    pub fn area(&self, line: Rect) -> Rect {
        cols_of(line, &self.cols)
    }
}

pub fn cols_of(line: Rect, cols: &Range<usize>) -> Rect {
    let side = |col: usize| u16::try_from(col).unwrap_or(u16::MAX);

    Rect {
        x: line.x.saturating_add(side(cols.start)),
        width: side(cols.len()),
        ..line
    }
    .intersection(line)
}

pub fn draw_address(buffer: &mut Buffer, area: Rect, address: &str, covered: Rect) {
    let is_free = |x| !covered.contains(Position { x, y: area.y });
    let mut x = area.left();

    while x < area.right() {
        if !is_free(x) {
            x += 1;
            continue;
        }

        let start = x;
        let style = buffer[(x, area.y)].style();
        let mut text = String::new();

        while x < area.right() && is_free(x) && buffer[(x, area.y)].style() == style {
            let cell = &mut buffer[(x, area.y)];
            let cols = match cell.diff_option {
                CellDiffOption::ForcedWidth(cols) => cols.get(),
                _ => text::symbol_cols(cell.symbol()).max(1) as u16,
            };

            text.push_str(cell.symbol());
            cell.set_symbol("");
            x += cols;
        }

        let cols = NonZeroU16::new(x - start).expect("at least one cell");

        buffer[(start, area.y)]
            .set_symbol(&format!("\x1b]8;;{address}\x1b\\{text}\x1b]8;;\x1b\\"))
            .set_diff_option(CellDiffOption::ForcedWidth(cols));
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::{Color, Style};

    use super::*;
    use crate::{markdown::blocks, rows::text_rows};

    #[test]
    fn a_link_is_an_address_a_heading_or_a_file() {
        let web = |address: &str| Some(Target::Web(address.to_owned()));
        let file = |path: &str, heading: Option<&str>| {
            Some(Target::File {
                path: path.to_owned(),
                heading: heading.map(str::to_owned),
            })
        };

        assert_eq!(target_of("https://a.b/c?d#e"), web("https://a.b/c?d#e"));
        assert_eq!(target_of("//a.b"), web("https://a.b"));
        assert_eq!(target_of("mailto:a@b.c"), web("mailto:a@b.c"));

        assert_eq!(target_of("#a%20b"), Some(Target::Heading("a b".to_owned())));
        assert_eq!(target_of("a/b%20c.md#d"), file("a/b c.md", Some("d")));
        assert_eq!(target_of("C:\\a.md"), file("C:\\a.md", None));

        for odd in ["file:///etc/hosts", "javascript:alert(1)", "x-app:run"] {
            assert_eq!(target_of(odd), Some(Target::Unknown(odd.to_owned())));
        }

        assert_eq!(target_of(" "), None);
    }

    #[test]
    fn an_address_can_not_end_the_escape_code_early() {
        let address = |source: &str| match target_of(source) {
            Some(Target::Web(address)) => address,
            other => panic!("an address, not {other:?}"),
        };

        assert_eq!(
            address("https://a.b/\u{1b}\\x\u{7}"),
            "https://a.b/%1B\\x%07"
        );
        assert_eq!(address("https://a.b/é f"), "https://a.b/%C3%A9%20f");

        let long = format!("https://a.b/{}", "a".repeat(3000));
        assert_eq!(target_of(&long), Some(Target::Unknown(long)));
    }

    #[test]
    fn bare_addresses_end_where_a_reader_would_end_them() {
        let found = |text: &str| -> Vec<String> {
            let ranges = addresses_in(text).into_iter();
            ranges.map(|range| text[range].to_owned()).collect()
        };

        assert_eq!(
            found("see https://a.b/c_d, or (http://e.f/g(h)) and https://i.j."),
            ["https://a.b/c_d", "http://e.f/g(h)", "https://i.j"]
        );
        assert_eq!(found("https://é.b/ü<x>"), ["https://é.b/ü"]);
        assert!(found("https:// http://) xhttps://a.b http://").is_empty());
        assert!(found(&"https://".repeat(10_000)).len() <= 1);
        assert!(found(&format!("https://a{}", ")".repeat(20_000))).len() == 1);
    }

    #[test]
    fn a_path_from_the_root_starts_at_the_repository() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let root = folder.path();
        let docs = root.join("docs/deep");

        std::fs::create_dir_all(&docs).expect("folders");
        std::fs::create_dir(root.join(".git")).expect("a folder");
        std::fs::write(root.join("a.md"), "").expect("a written file");

        assert_eq!(file_in(&docs, "/a.md"), root.join("a.md"));
        assert_eq!(file_in(&docs, "/gone.md"), Path::new("/gone.md"));
        assert_eq!(file_in(&docs, "../a.md"), docs.join("../a.md"));

        let whole = root.join("a.md");
        assert_eq!(file_in(&docs, &whole.to_string_lossy()), whole);
    }

    #[test]
    fn headings_are_found_like_on_github() {
        let source = "# A & `b`\n\n## Über uns!\n\n## Same\n\n## Same\n\n<a name=\"Old\"></a>\n\n\
                      text\n\n<h2 id=\"html\">x</h2>\n\n## y <a id=\"in\"></a>\n\n## :rocket: Go";
        let blocks = blocks(source);
        let named = |name| heading_named(&blocks, name);

        assert_eq!(named("a--b"), Some(0));
        assert_eq!(named("über-uns"), Some(1));
        assert_eq!(named("Same"), Some(2));
        assert_eq!(named("same-1"), Some(3));

        assert_eq!(named("Old"), Some(4));
        assert_eq!(named("user-content-html"), Some(5));
        assert_eq!(named("in"), Some(6));
        assert_eq!(named("rocket-go"), Some(7));

        assert_eq!(named(""), Some(0));
        assert_eq!(named("none"), None);
    }

    fn links(source: &str, cols: usize) -> Vec<(usize, Range<usize>, String)> {
        let rows = text_rows(&blocks(source), cols);
        let all = rows.iter().enumerate().flat_map(|(nth, row)| {
            let links = row.links.iter();
            links.map(move |link| (nth, link.cols.clone(), format!("{:?}", link.target)))
        });

        all.map(|(nth, cols, target)| (nth, cols, target.replace(['"', '(', ')'], "")))
            .collect()
    }

    fn at(row: usize, cols: Range<usize>, target: &str) -> (usize, Range<usize>, String) {
        (row, cols, target.to_owned())
    }

    #[test]
    fn links_keep_their_place_when_the_text_wraps() {
        assert_eq!(
            links("- see [one **two** three](#x) https://a.b", 13),
            [
                at(0, 6..13, "Headingx"),
                at(1, 2..7, "Headingx"),
                at(2, 2..13, "Webhttps://a.b"),
            ]
        );
        assert_eq!(
            links("| a |\n|--:|\n| b [c](https://d) |\n| long text |", 40),
            [at(3, 10..11, "Webhttps://d")]
        );
    }

    #[test]
    fn a_link_is_one_cell_for_each_style_in_it() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 1));
        buffer.set_string(0, 0, "a漢bcdef", Style::new());
        buffer.set_style(Rect::new(4, 0, 2, 1), Style::new().fg(Color::Red));

        let covered = Rect::new(6, 0, 1, 1);
        draw_address(&mut buffer, Rect::new(1, 0, 7, 1), "https://x", covered);

        let symbols: Vec<&str> = buffer.content.iter().map(|cell| cell.symbol()).collect();
        let link = |text: &str| format!("\u{1b}]8;;https://x\u{1b}\\{text}\u{1b}]8;;\u{1b}\\");

        assert_eq!(
            symbols,
            ["a", &link("漢b"), " ", "", &link("cd"), "", "e", &link("f")]
        );
    }
}
