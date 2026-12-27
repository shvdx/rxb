use std::{borrow::Cow, ops::Range, sync::Arc};

use ratatui::text::Span;

use crate::{
    img::{
        album::Album,
        kitty::{Cells, Shown},
        picture::Room,
        shelf::label,
    },
    link::Target,
    markdown::{inline::Text, table::spans_cols},
};

const BLANK: &str = "\u{a0}";

#[derive(Debug)]
pub struct Laid<'a> {
    pub spans: Cow<'a, [Span<'static>]>,
    pub shown: Vec<(usize, Shown)>,
    pub links: Cow<'a, [(usize, Arc<Target>)]>,
}

pub fn laid<'a>(text: &'a Text, room: Room, album: &mut Album) -> Laid<'a> {
    if text.pictures.is_empty() {
        return Laid {
            links: Cow::Borrowed(&text.links),
            ..Laid::from(text.spans.as_slice())
        };
    }

    let mut spans = Vec::with_capacity(text.spans.len());
    let mut shown = Vec::new();
    let mut links = Vec::new();

    let mut pictures = text.pictures.iter().peekable();
    let mut targets = text.links.iter().peekable();

    for (at, span) in text.spans.iter().enumerate() {
        let picture = pictures.next_if(|(picture_at, _)| *picture_at == at);
        let start = spans.len();

        if let Some((_, picture)) = picture {
            if let Some(cells) = album.show_in_line(picture, room) {
                shown.push((start, cells));
                spans.push(Span::raw(BLANK.repeat(cells.cols.into())));
            } else {
                spans.extend(label(picture));
            }
        } else {
            spans.push(span.clone());
        }

        if let Some((_, target)) = targets.next_if(|(link_at, _)| *link_at == at) {
            links.extend((start..spans.len()).map(|at| (at, Arc::clone(target))));
        }
    }

    Laid {
        spans: spans.into(),
        shown,
        links: links.into(),
    }
}

impl<'a> From<&'a [Span<'static>]> for Laid<'a> {
    fn from(spans: &'a [Span<'static>]) -> Laid<'a> {
        Laid {
            spans: spans.into(),
            shown: Vec::new(),
            links: Cow::Borrowed(&[]),
        }
    }
}

impl Laid<'_> {
    pub fn cells(&self, span: usize, bytes: &Range<usize>, before: &[Span]) -> Option<Cells> {
        let at = self.shown.binary_search_by_key(&span, |(at, _)| *at).ok()?;

        Some(Cells {
            shown: self.shown[at].1,
            row: 0,
            cols: bytes.start / BLANK.len()..bytes.end / BLANK.len(),
            at: spans_cols(before),
        })
    }

    pub fn link(&self, span: usize) -> Option<&Arc<Target>> {
        let at = self.links.binary_search_by_key(&span, |(at, _)| *at).ok()?;

        Some(&self.links[at].1)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        img::decode::measure,
        img::{album::Album, picture::Room},
        markdown::blocks,
        rows::{Row, all_rows},
    };

    fn shown(source: &str, cols: usize) -> Vec<Row> {
        let folder = tempfile::tempdir().expect("a temporary folder");

        for (name, width, height) in [("b.png", 72, 20), ("tall.png", 80, 160)] {
            image::DynamicImage::new_rgb8(width, height)
                .save(folder.path().join(name))
                .expect("a saved picture");
        }

        let blocks = blocks(source);
        measure(&blocks, folder.path());

        let room = Room {
            cols,
            wide_cols: cols,
            rows: 40,
            cell_ratio: 0.5,
            wraps_code: false,
        };

        all_rows(&blocks, room, &mut Album::new(true))
    }

    fn lines(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| row.line.to_string().replace('\u{a0}', "_"))
            .collect()
    }

    fn places(rows: &[Row]) -> Vec<Vec<usize>> {
        let places = |row: &Row| row.pictures.iter().map(|cells| cells.at).collect();

        rows.iter().map(places).collect()
    }

    #[test]
    fn a_badge_stands_between_the_words_and_wraps_like_one() {
        let wide = shown("- one ![](b.png) two ![](b.png)", 40);
        assert_eq!(lines(&wide), ["• one _______ two _______"]);
        assert_eq!(places(&wide), [vec![6, 18]]);

        let narrow = shown("one ![](b.png) two ![](b.png)", 10);
        assert_eq!(lines(&narrow), ["one", "_______", "two", "_______"]);
        assert_eq!(places(&narrow), [vec![], vec![0], vec![], vec![0]]);
    }

    #[test]
    fn a_badge_wider_than_its_place_is_cut_not_repeated() {
        let rows = shown("one![](b.png)", 5);
        let cells: Vec<_> = rows
            .iter()
            .flat_map(|row| &row.pictures)
            .map(|cells| (cells.at, cells.cols.clone()))
            .collect();

        assert_eq!(lines(&rows), ["one__", "___"]);
        assert_eq!(cells, [(3, 0..2), (0, 2..5)]);
    }

    #[test]
    fn headings_and_cells_have_badges_too() {
        let heading = shown("# rxb ![](b.png)", 20);
        assert_eq!(lines(&heading), ["rxb _______", &"─".repeat(20)]);
        assert_eq!(places(&heading)[0], [4]);

        let table = shown("| os | ci |\n|---|--:|\n| mac | ok ![](b.png) |", 40);
        assert_eq!(lines(&table)[3], "│ mac │ ok _______ │");
        assert_eq!(places(&table)[3], [11]);
    }

    #[test]
    fn a_tall_picture_has_its_own_line() {
        let rows = shown("see ![](tall.png) here", 40);
        let lines = lines(&rows);

        assert_eq!(rows.len(), 12);
        assert_eq!((lines[0].as_str(), lines[11].as_str()), ("see", "here"));
        assert!(rows[1..11].iter().all(|row| row.pictures.len() == 1));
    }

    #[test]
    fn what_can_not_be_shown_stays_its_text() {
        let rows = shown("see ![logo](data:x) and ![ci](https://a.b/c.svg)", 60);

        assert_eq!(lines(&rows), ["see [image: logo] and [image: ci]"]);
    }
}
