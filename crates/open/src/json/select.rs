use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::{
    json::{
        line::{Painter, Plain},
        rows::Row,
        tree::Kind,
    },
    link::addresses_in,
};

const ESCAPE_LENGTH_MAX: usize = "\\ud83d\\ude00".len();

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Spot {
    pub row: usize,
    pub col: usize,
}

pub struct Selection {
    pub anchor: Spot,
    pub head: Spot,
}

impl Selection {
    fn ends(&self) -> (Spot, Spot) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    pub fn cols(&self, row: usize, shown_cols: usize) -> Option<Range<usize>> {
        let (first, last) = self.ends();

        if row < first.row || row > last.row {
            return None;
        }

        let start = if row == first.row { first.col } else { 0 };
        let end = if row == last.row {
            last.col.saturating_add(1)
        } else {
            shown_cols
        };

        Some(start.min(shown_cols)..end.min(shown_cols))
    }

    pub fn text(&self, painter: &Painter, rows: &[Row]) -> String {
        let (first, last) = self.ends();
        let mut out = String::new();

        for index in first.row..=last.row {
            let Some(&row) = rows.get(index) else {
                break;
            };

            let shown_cols = painter.line(row, false).width();
            let cols = self.cols(index, shown_cols).unwrap_or_default();

            let plain = painter.plain(row);
            let start = plain.byte_at(cols.start);
            let end = if cols.end == shown_cols {
                plain.text.len()
            } else {
                plain.byte_at(cols.end)
            };

            if index > first.row {
                out.push_str(painter.listing.before(row));
            }

            out.push_str(&plain.text[start..end.max(start)]);
        }

        out
    }
}

impl Plain {
    fn byte_at(&self, col: usize) -> usize {
        let mut used = self.lead_cols;

        for (at, symbol) in self.text.grapheme_indices(true) {
            used += text::symbol_cols(symbol);

            if used > col {
                return at;
            }
        }

        self.text.len()
    }
}

pub fn address_at(painter: &Painter, row: Row, col: usize) -> Option<String> {
    let plain = painter.plain(row);
    let byte = plain.byte_at(col);

    if let Some((text, line)) = painter.listing.line(row) {
        return address_in(text, line.start + byte);
    }

    let raw = painter.tree.value(row.node());
    let is_string = painter.tree.nodes()[row.node()].kind == Kind::String;
    let value_at = plain.text.rfind(raw).filter(|&at| is_string && at < byte);

    match value_at {
        Some(at) => {
            let before = raw.get(..byte - at).unwrap_or(raw);

            address_in(&painter.tree.text(row.node()), decoded_length(before))
        }
        None => address_in(&plain.text, byte),
    }
}

fn decoded_length(raw: &str) -> usize {
    let ends = (0..=raw.len()).rev().take(ESCAPE_LENGTH_MAX);
    let starts = ends.filter_map(|end| raw.get(..end));

    let mut texts =
        starts.filter_map(|start| serde_json::from_str::<String>(&format!("{start}\"")).ok());

    texts.next().map_or(0, |text| text.len())
}

fn address_in(text: &str, at: usize) -> Option<String> {
    let mut addresses = addresses_in(text).into_iter();

    addresses
        .find(|address| address.contains(&at))
        .map(|address| text[address].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{rows::Listing, tree::Tree};

    const SOURCE: &str = r#"{"a": {"b": 1}, "c": "one two three four\nfive https://a.b/cc",
                             "d": "\t http:\/\/a.b\/c?d\u0026e\"", "e": [1]}"#;

    fn with_listing(run: impl Fn(&Painter)) {
        let tree = Tree::read(SOURCE.to_owned()).expect("valid JSON");
        let mut listing = Listing::new(&tree);

        listing.list(&tree, 20);
        listing.set_open(&tree, 0, true);
        listing.set_open(&tree, 3, true);
        listing.list(&tree, 20);

        run(&Painter {
            tree: &tree,
            listing: &listing,

            cols: 20,
            query: "",
        });
    }

    #[test]
    fn what_is_marked_is_copied_without_the_signs() {
        with_listing(|painter| {
            let rows = &painter.listing.rows;
            let text = |anchor: (usize, usize), head: (usize, usize)| {
                let spot = |(row, col)| Spot { row, col };

                Selection {
                    anchor: spot(anchor),
                    head: spot(head),
                }
                .text(painter, rows)
            };

            assert_eq!(text((1, 4), (1, 6)), "\"a\"");
            assert_eq!(text((1, 0), (1, 99)), "    \"a\": { 1 key },");
            assert_eq!(text((5, 9), (3, 6)), "one two three four\nfive");
            assert_eq!(text((0, 2), (1, 7)), "{\n    \"a\":");
        });
    }

    #[test]
    fn an_address_is_whole_even_when_it_is_cut_or_wrapped() {
        with_listing(|painter| {
            let rows = &painter.listing.rows;
            let lines: Vec<String> = rows
                .iter()
                .map(|row| painter.line(*row, false).to_string())
                .collect();

            let find = |text: &str| {
                let row = lines.iter().position(|line| line.contains(text));
                let row = row.expect("a line");
                let byte = lines[row].find(text).expect("a column");

                address_at(painter, rows[row], lines[row][..byte].chars().count())
            };

            assert_eq!(find("https").as_deref(), Some("https://a.b/cc"));
            assert_eq!(find("b/cc").as_deref(), Some("https://a.b/cc"));
            assert_eq!(find("http:").as_deref(), Some("http://a.b/c?d&e"));
            assert_eq!(find("\\t"), None);
            assert_eq!(find("five"), None);
        });
    }
}
