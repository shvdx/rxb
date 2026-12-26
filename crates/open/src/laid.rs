use std::{borrow::Cow, ops::Range};

use ratatui::text::Span;

use crate::{
    album::Album,
    inline::Text,
    kitty::{Cells, Shown},
    picture::Room,
    shelf::label,
    table::spans_cols,
};

const BLANK: &str = "\u{a0}";

#[derive(Debug)]
pub struct Laid<'a> {
    pub spans: Cow<'a, [Span<'static>]>,
    pub shown: Vec<(usize, Shown)>,
}

pub fn laid<'a>(text: &'a Text, room: Room, album: &mut Album) -> Laid<'a> {
    if text.pictures.is_empty() {
        return Laid::from(text.spans.as_slice());
    }

    let mut spans = Vec::with_capacity(text.spans.len());
    let mut shown = Vec::new();
    let mut pictures = text.pictures.iter().peekable();

    for (at, span) in text.spans.iter().enumerate() {
        let Some((_, picture)) = pictures.next_if(|(picture_at, _)| *picture_at == at) else {
            spans.push(span.clone());
            continue;
        };

        if let Some(cells) = album.show_in_line(picture, room) {
            shown.push((spans.len(), cells));
            spans.push(Span::raw(BLANK.repeat(cells.cols.into())));
        } else {
            spans.extend(label(picture));
        }
    }

    Laid {
        spans: spans.into(),
        shown,
    }
}

impl<'a> From<&'a [Span<'static>]> for Laid<'a> {
    fn from(spans: &'a [Span<'static>]) -> Laid<'a> {
        Laid {
            spans: spans.into(),
            shown: Vec::new(),
        }
    }
}

impl Laid<'_> {
    pub fn cells(&self, span: usize, bytes: &Range<usize>, before: &[Span]) -> Option<Cells> {
        let (_, shown) = self.shown.iter().find(|(place, _)| *place == span)?;

        Some(Cells {
            shown: *shown,
            row: 0,
            cols: bytes.start / BLANK.len()..bytes.end / BLANK.len(),
            at: spans_cols(before),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::{
        album::Album,
        load::measure,
        markdown::blocks,
        picture::Room,
        rows::{Row, rows},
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
        };

        rows(&blocks, room, &mut Album::new(true), &HashMap::new())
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
