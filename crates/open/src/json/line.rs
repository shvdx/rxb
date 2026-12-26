use std::iter;

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

use crate::{
    find::{lit_style, matches},
    json::{
        rows::{Listing, Part, Row},
        tree::{Kind, Tree},
    },
    rows::{BAR, CLOSED, OPEN},
};

const INDENT_COLS: usize = 2;
const MARK_COLS: usize = 2;
const TEXT_COLS_MIN: usize = 10;

const BYTES_PER_COL: usize = 16;
const CUT: &str = "…";

const KEY: Style = Style::new().fg(Color::Blue);
const STRING: Style = Style::new().fg(Color::Green);
const CONSTANT: Style = Style::new().fg(Color::Yellow);
const PLAIN: Style = Style::new();

#[derive(Clone, Copy)]
pub struct Painter<'a> {
    pub tree: &'a Tree,
    pub listing: &'a Listing,

    pub cols: usize,
    pub query: &'a str,
}

pub struct Plain {
    pub lead_cols: usize,
    pub text: String,
}

struct Writer<'a> {
    spans: Vec<Span<'static>>,
    room: usize,

    query: &'a str,
    is_current: bool,
    is_plain: bool,
}

impl Painter<'_> {
    pub fn line(&self, row: Row, is_current: bool) -> Line<'static> {
        self.write(
            row,
            Writer {
                spans: Vec::new(),
                room: self.cols,

                query: self.query,
                is_current,
                is_plain: false,
            },
        )
    }

    pub fn plain(&self, row: Row) -> Plain {
        if let Some(text) = self.listing.text(row) {
            let cols = text_cols(self.tree, row.node(), self.cols);

            return Plain {
                lead_cols: self.cols.saturating_sub(cols),
                text: text.to_owned(),
            };
        }

        let line = self.write(
            row,
            Writer {
                spans: Vec::new(),
                room: usize::MAX,

                query: "",
                is_current: false,
                is_plain: true,
            },
        );

        Plain {
            lead_cols: 0,
            text: line.to_string(),
        }
    }

    fn write(&self, row: Row, mut out: Writer) -> Line<'static> {
        let Painter { tree, listing, .. } = *self;
        let node = row.node();

        out.blank(indent(tree, node, self.cols));

        match row.part {
            Part::Start => out.start(tree, listing, node, self.cols),
            Part::Text(_) => {
                out.blank(MARK_COLS);
                out.add(BAR, theme::rule());
                out.add_found(listing.text(row).unwrap_or_default(), STRING);
            }
            Part::End => {
                out.blank(MARK_COLS);
                out.add(brackets(tree, node).1, PLAIN);
                out.end(tree, node, tree.nodes()[node].end as usize);
            }
        }

        Line::from(out.spans)
    }
}

pub fn is_long(tree: &Tree, node: usize, cols: usize) -> bool {
    let value = tree.value(node);

    let key = tree.key(node);
    let key_cols = if key.is_empty() {
        0
    } else {
        text::text_cols(&cut(key, cols).0) + ": ".len()
    };

    let room = cols.saturating_sub(indent(tree, node, cols) + MARK_COLS + key_cols);

    tree.nodes()[node].kind == Kind::String && (cut(value, room).1 || value.contains("\\n"))
}

pub fn text_cols(tree: &Tree, node: usize, cols: usize) -> usize {
    let used = indent(tree, node, cols) + MARK_COLS + text::text_cols(BAR);

    cols.saturating_sub(used).max(1)
}

fn indent(tree: &Tree, node: usize, cols: usize) -> usize {
    let wish = usize::from(tree.nodes()[node].depth) * INDENT_COLS;
    let room = cols.saturating_sub(MARK_COLS + TEXT_COLS_MIN);

    wish.min(room)
}

fn brackets(tree: &Tree, node: usize) -> (&'static str, &'static str) {
    match tree.nodes()[node].kind {
        Kind::Object => ("{", "}"),
        _ => ("[", "]"),
    }
}

fn cut(text: &str, cols: usize) -> (String, bool) {
    let bytes = text.floor_char_boundary(cols.saturating_mul(BYTES_PER_COL));
    let start = text::printable(&text[..bytes], 0);
    let shown = text::clip(&start, cols);
    let is_cut = shown.len() < start.len() || bytes < text.len();

    (shown.to_owned(), is_cut)
}

impl Writer<'_> {
    fn blank(&mut self, cols: usize) {
        self.add(&" ".repeat(cols), PLAIN);
    }

    fn add(&mut self, text: &str, style: Style) {
        if self.room == 0 {
            return;
        }

        let shown = self.fitting(text);
        self.spans.push(Span::styled(shown, style));
    }

    fn fitting(&mut self, text: &str) -> String {
        let (shown, is_cut) = cut(text, self.room);

        if is_cut {
            let shown = cut(text, self.room - 1).0 + CUT;
            self.room = 0;

            return shown;
        }

        self.room -= text::text_cols(&shown);

        shown
    }

    fn add_found(&mut self, text: &str, style: Style) {
        if self.query.is_empty() || self.room == 0 {
            self.add(text, style);
            return;
        }

        let shown = self.fitting(text);
        let mut at = 0;

        for found in matches(&shown, self.query) {
            self.push(&shown[at..found.start], style);
            self.push(&shown[found.clone()], lit_style(style, self.is_current));

            at = found.end;
        }

        self.push(&shown[at..], style);
    }

    fn push(&mut self, text: &str, style: Style) {
        if !text.is_empty() {
            self.spans.push(Span::styled(text.to_owned(), style));
        }
    }

    fn start(&mut self, tree: &Tree, listing: &Listing, node: usize, cols: usize) {
        let kind = tree.nodes()[node].kind;
        let is_block = tree.has_inside(node);
        let is_open = listing.is_open(tree, node);

        if self.is_plain {
            self.blank(MARK_COLS);
        } else if is_open {
            self.add(OPEN, PLAIN);
        } else if is_block || is_long(tree, node, cols) {
            self.add(CLOSED, PLAIN);
        } else {
            self.blank(MARK_COLS);
        }

        let key = tree.key(node);

        if !key.is_empty() {
            self.add_found(key, KEY);
            self.add(": ", PLAIN);
        }

        match kind {
            Kind::String if is_open => {
                self.remarks(tree, tree.parent(node), node + 1);
            }
            _ if is_open => {
                self.add(brackets(tree, node).0, PLAIN);
                self.remarks(tree, Some(node), node + 1);
            }
            _ if is_block => self.closed_block(tree, node),
            _ => {
                self.add_found(tree.value(node), style_of(kind));
                self.end(tree, node, node + 1);
            }
        }
    }

    fn closed_block(&mut self, tree: &Tree, node: usize) {
        let (left, right) = brackets(tree, node);
        let count = tree.nodes()[node].count;

        let what = match (left, count) {
            ("{", 1) => "key",
            ("{", _) => "keys",
            (_, 1) => "item",
            _ => "items",
        };

        self.add(left, PLAIN);
        self.add(&format!(" {count} {what} "), theme::muted());
        self.add(right, PLAIN);
        self.end(tree, node, tree.nodes()[node].end as usize);

        if self.is_plain {
            return;
        }

        self.blank(MARK_COLS);
        self.add(&preview(tree.value(node), self.room), theme::muted());
    }

    fn end(&mut self, tree: &Tree, node: usize, next: usize) {
        if tree.has_next(node) {
            self.add(",", PLAIN);
        }

        self.remarks(tree, tree.parent(node), next);
    }

    fn remarks(&mut self, tree: &Tree, parent: Option<usize>, first: usize) {
        let is_beside = |node: &usize| {
            let found = tree.nodes().get(*node);

            found.is_some_and(|it| it.kind == Kind::Remark) && tree.parent(*node) == parent
        };

        for node in iter::successors(Some(first), |node| Some(node + 1)).take_while(is_beside) {
            if self.room == 0 {
                break;
            }

            self.blank(1);
            self.add_found(tree.value(node), theme::muted());
        }
    }
}

fn style_of(kind: Kind) -> Style {
    match kind {
        Kind::Object | Kind::Array => PLAIN,
        Kind::String => STRING,
        Kind::Number | Kind::Word => CONSTANT,
        Kind::Comment | Kind::Remark => theme::muted(),
    }
}

fn preview(block: &str, cols: usize) -> String {
    let inside = &block[1..block.len() - 1];
    let end = inside.floor_char_boundary(cols.saturating_mul(BYTES_PER_COL));
    let words: Vec<&str> = inside[..end].split_whitespace().collect();

    let mut out = words.join(" ");

    if end < inside.len() {
        out.push_str(&" ".repeat(cols));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(source: &str, cols: usize, open: impl Fn(&mut Listing, &Tree)) -> Vec<String> {
        let tree = Tree::read(source.to_owned()).expect("valid JSON");
        let mut listing = Listing::new(&tree);

        listing.list(&tree, cols);
        open(&mut listing, &tree);
        listing.list(&tree, cols);

        let painter = Painter {
            tree: &tree,
            listing: &listing,

            cols,
            query: "",
        };
        let lines = listing.rows.iter().map(|row| painter.line(*row, false));

        lines
            .map(|line| {
                assert!(line.width() <= cols, "{line}");
                line.to_string()
            })
            .collect()
    }

    #[test]
    fn a_file_looks_like_its_source() {
        let source = "{ // top\n\"a\": [1, null, {}], // list\n\"b\": \"x\\\"y\"\n}  // end";
        let expected = [
            "▼ { // top",
            "  ▼ \"a\": [",
            "      1,",
            "      null,",
            "      {}",
            "    ], // list",
            "    \"b\": \"x\\\"y\"",
            "  } // end",
        ];

        assert_eq!(drawn(source, 40, Listing::open_all), expected);
    }

    #[test]
    fn a_closed_block_says_what_is_in_it() {
        let source = "{\"a\": {\"b\": 1,\n   \"c\": 2}, \"d\": [1]}";
        let open = |listing: &mut Listing, tree: &Tree| listing.set_open(tree, 0, true);

        assert_eq!(
            drawn(source, 40, open),
            [
                "▼ {",
                "  ▶ \"a\": { 2 keys },  \"b\": 1, \"c\": 2",
                "  ▶ \"d\": [ 1 item ]  1",
                "  }"
            ]
        );
        assert_eq!(drawn(source, 26, open)[1], "  ▶ \"a\": { 2 keys },  \"b\"…");
        assert_eq!(drawn("[ // a\n]", 40, |_, _| {}), ["▶ [ 0 items ]  // a"]);
    }

    #[test]
    fn long_values_are_cut_and_open_below_their_key() {
        let source = r#"{"a": "one two three four", "漢字": "é"}"#;
        assert_eq!(
            drawn(source, 20, |listing, tree| {
                listing.open_all(tree);
                listing.set_open(tree, 2, true);
            })[1],
            "  ▶ \"a\": \"one two t…"
        );

        let opened = drawn(source, 20, |listing, tree| {
            listing.open_all(tree);
            listing.set_open(tree, 1, true);
        });
        assert_eq!(
            opened[1..5],
            [
                "  ▼ \"a\": ",
                "    ▎ one two three",
                "    ▎ four",
                "    \"漢字\": \"é\""
            ]
        );
    }

    #[test]
    fn nothing_is_wider_than_the_pane() {
        let deep = format!("{}\"漢字漢字\"{}", "[".repeat(60), "]".repeat(60));

        for cols in 1..60 {
            drawn(&deep, cols, Listing::open_all);
            drawn("{\"漢字漢字\": {\"a\": 1}}", cols, |_, _| {});
        }
    }
}
