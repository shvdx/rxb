use std::slice;

use pulldown_cmark::HeadingLevel;
use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::{
    img::{
        album::Album,
        picture::Room,
        shelf::{shelf_parts, strip_parts},
    },
    markdown::{
        code,
        frame::{Edge, Frame},
        inline::Text,
        laid::laid,
    },
    page::{CODE_INDENT, Code, Content},
    rows::{Part, cut, wrap_laid},
};

pub fn content_parts(
    content: &Content,
    strip_start: usize,
    room: Room,
    album: &mut Album,
) -> Vec<Part> {
    let cols = room.cols;

    match content {
        Content::Heading { level, text } => heading(*level, text, room, album),
        Content::Paragraph(text) | Content::Summary { text, .. } => text_parts(text, room, album),
        Content::Table(table) => table
            .parts(room, album)
            .unwrap_or_else(|| source_parts(&table.source, cols)),
        Content::Facts(facts) => facts
            .parts(room, album)
            .unwrap_or_else(|| source_parts(&facts.source, cols)),
        Content::Pictures(pictures) => shelf_parts(pictures, room, album),
        Content::Strip(pictures) => strip_parts(pictures, strip_start, room, album),
        Content::Rule => vec![rule(cols, theme::rule())],
        Content::Source(source) => source_parts(source, cols),
        Content::Code(_) | Content::Diagram(_) => unreachable!("these have a frame"),
    }
}

fn text_parts(text: &Text, room: Room, album: &mut Album) -> Vec<Part> {
    if text.pictures.is_empty() {
        return wrap_laid(&laid(text, room, album), room.cols);
    }

    let mut out = Vec::new();
    let mut start = 0;

    let add_text = |out: &mut Vec<Part>, album: &mut Album, range| {
        let text = text.part(range);

        if !text.spans.is_empty() {
            out.extend(wrap_laid(&laid(&text, room, album), room.cols));
        }
    };

    for (at, picture) in &text.pictures {
        if album.is_tall(picture, room) {
            add_text(&mut out, album, start..*at);
            out.extend(shelf_parts(slice::from_ref(picture), room, album));

            start = at + 1;
        }
    }

    add_text(&mut out, album, start..text.spans.len());

    out
}

fn heading(level: HeadingLevel, text: &Text, room: Room, album: &mut Album) -> Vec<Part> {
    let style = match level {
        HeadingLevel::H1 | HeadingLevel::H2 => Style::new().bold().magenta(),
        HeadingLevel::H3 => Style::new().bold().blue(),
        HeadingLevel::H4 => Style::new().bold(),
        HeadingLevel::H5 | HeadingLevel::H6 => theme::muted().bold(),
    };

    let spans = text.spans.iter().map(|span| {
        let own = Style {
            fg: None,
            ..span.style
        };

        Span::styled(span.content.clone(), style.patch(own))
    });

    let text = Text {
        spans: spans.collect(),
        ..text.clone()
    };
    let mut parts = text_parts(&text, room, album);

    match level {
        HeadingLevel::H1 => parts.push(rule(room.cols, theme::muted())),
        HeadingLevel::H2 => parts.push(rule(room.cols, theme::rule())),
        _ => {}
    }

    parts
}

pub fn code_parts(code: &Code, cols: usize, has_frame: bool) -> Vec<Part> {
    match code.colored.get() {
        Some(lines) => code_lines(&code.language, lines, cols, has_frame),
        None => plain_code(&code.language, &code.source, cols, has_frame),
    }
}

pub fn plain_code(language: &str, source: &str, cols: usize, has_frame: bool) -> Vec<Part> {
    code_lines(language, &code::painted("", source), cols, has_frame)
}

fn code_lines(
    language: &str,
    lines: &[Vec<Span<'static>>],
    cols: usize,
    has_frame: bool,
) -> Vec<Part> {
    let text_cols = if has_frame { cols - CODE_INDENT } else { cols };
    let label = Span::styled(text::clip(language, text_cols).to_owned(), theme::muted());

    let code = lines.iter().flat_map(|line| {
        let source: String = line.iter().map(|span| span.content.as_ref()).collect();

        cut(&line[..].into(), &source, &text::breaks(&source, text_cols))
    });

    if !has_frame {
        let label = (!language.is_empty()).then(|| Part::new_line(label.into()));

        return label.into_iter().chain(code).collect();
    }

    let framed = |edge, part| Part {
        frame: Some(Frame {
            edge,
            at: 0,
            cols: cols + CODE_INDENT,
        }),
        ..part
    };

    let top = if language.is_empty() {
        Line::default()
    } else {
        label.into()
    };
    let mut parts = vec![framed(Edge::Top, Part::new_line(top))];

    parts.extend(code.map(|part| framed(Edge::Side, part)));
    parts.push(framed(Edge::Bottom, Part::default()));

    parts
}

fn rule(cols: usize, style: Style) -> Part {
    let line = Span::styled("─".repeat(cols), style);

    Part::new_line(Line::from(line))
}

fn source_parts(source: &str, cols: usize) -> Vec<Part> {
    source
        .split('\n')
        .flat_map(|line| {
            let line = text::printable(line, 0).into_owned();
            let breaks = text::breaks(&line, cols);

            cut(&[Span::raw(line.clone())][..].into(), &line, &breaks)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        markdown::blocks,
        rows::{Joint, text_rows},
    };

    #[test]
    fn code_wraps_under_its_language() {
        let source = "- a\n\n  ```sh\n  ls -la b\n\n  c\n  ```\n\nend";
        let rows = text_rows(&blocks(source), 10);
        let lines: Vec<String> = rows.iter().map(|row| row.line.to_string()).collect();

        assert_eq!(
            lines,
            [
                "• a",
                "  ",
                "    sh",
                "    ls -la",
                "     b",
                "    ",
                "    c",
                "",
                "end"
            ]
        );
    }

    #[test]
    fn code_has_a_frame_where_there_is_room() {
        let rows = text_rows(&blocks("> ```sh\n> echo 12345678\n> ```\n\nend"), 16);
        let found: Vec<(String, Option<Edge>)> = rows
            .iter()
            .map(|row| (row.line.to_string(), row.frame.map(|frame| frame.edge)))
            .collect();

        let expected = [
            ("▎   sh", Some(Edge::Top)),
            ("▎   echo 12345", Some(Edge::Side)),
            ("▎   678", Some(Edge::Side)),
            ("▎   ", Some(Edge::Bottom)),
            ("", None),
            ("end", None),
        ];
        let expected = expected.map(|(line, edge)| (line.to_owned(), edge));

        assert_eq!(found, expected);

        let frame = rows[0].frame.expect("a frame");
        assert_eq!((frame.at, frame.cols), (2, 14));
        assert_eq!(rows[2].joint, Joint::None);

        let narrow = text_rows(&blocks("```sh\nls\n```"), 11);
        assert!(narrow.iter().all(|row| row.frame.is_none()));
    }
}
