use std::{ops::Range, path::Path, sync::OnceLock};

use ratatui::style::Color;
use syntect::{
    easy::HighlightLines,
    highlighting::{Color as SyntectColor, ScopeSelectors, StyleModifier, Theme, ThemeItem},
    parsing::{SyntaxReference, SyntaxSet},
};

use super::Line;

pub const COMMENT: u8 = 8;

static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();

const PALETTE_RULES: [(&str, u8); 6] = [
    ("comment", COMMENT),
    ("string", 2),
    ("constant", 3),
    ("keyword, storage", 5),
    (
        "entity.name.function, support.function, meta.function-call",
        4,
    ),
    (
        "entity.name.type, entity.name.struct, entity.name.enum, support.type",
        6,
    ),
];

pub fn colors(lines: &[Line]) -> Vec<Vec<(Range<usize>, Color)>> {
    let syntaxes = SYNTAXES.get_or_init(two_face::syntax::extra_no_newlines);
    let theme = &palette_theme();

    let mut out = vec![Vec::new(); lines.len()];
    let mut syntax: Option<&SyntaxReference> = None;
    let mut state: Option<(HighlightLines, HighlightLines)> = None;

    for (i, line) in lines.iter().enumerate() {
        match line {
            Line::File(path) => {
                syntax = find(syntaxes, path);
                state = None;
            }
            Line::Hunk(_) => state = syntax.map(|found| fresh(found, theme)),
            Line::Same { line, .. } => {
                if let Some((old, new)) = &mut state {
                    paint(old, line, syntaxes);
                    out[i] = paint(new, line, syntaxes);
                }
            }
            Line::Add { line, .. } => {
                if let Some((_, new)) = &mut state {
                    out[i] = paint(new, line, syntaxes);
                }
            }
            Line::Del { line, .. } => {
                if let Some((old, _)) = &mut state {
                    out[i] = paint(old, line, syntaxes);
                }
            }
            Line::Rename(_) | Line::Note(_) => {}
        }
    }

    out
}

fn find<'a>(syntaxes: &'a SyntaxSet, path: &str) -> Option<&'a SyntaxReference> {
    let path = Path::new(path);
    let ext = path.extension().and_then(|ext| ext.to_str());
    let name = path.file_name().and_then(|name| name.to_str());

    ext.and_then(|ext| syntaxes.find_syntax_by_extension(ext))
        .or_else(|| name.and_then(|name| syntaxes.find_syntax_by_extension(name)))
}

fn fresh<'a>(
    syntax: &SyntaxReference,
    theme: &'a Theme,
) -> (HighlightLines<'a>, HighlightLines<'a>) {
    (
        HighlightLines::new(syntax, theme),
        HighlightLines::new(syntax, theme),
    )
}

fn paint(
    highlighter: &mut HighlightLines,
    text: &str,
    syntaxes: &SyntaxSet,
) -> Vec<(Range<usize>, Color)> {
    let text = text.trim_end_matches('\r');
    let Ok(parts) = highlighter.highlight_line(text, syntaxes) else {
        return Vec::new();
    };

    let mut at = 0;

    parts
        .into_iter()
        .map(|(style, part)| {
            let range = at..at + part.len();
            let fg = style.foreground;
            let color = if fg.a == 0 {
                Color::Indexed(fg.r)
            } else {
                Color::Reset
            };

            at = range.end;

            (range, color)
        })
        .collect()
}

fn palette_theme() -> Theme {
    let scopes = PALETTE_RULES
        .iter()
        .map(|&(scope, slot)| ThemeItem {
            scope: scope
                .parse::<ScopeSelectors>()
                .expect("valid scope selector"),
            style: StyleModifier {
                foreground: Some(SyntectColor {
                    r: slot,
                    g: 0,
                    b: 0,
                    a: 0,
                }),
                background: None,
                font_style: None,
            },
        })
        .collect();

    Theme {
        scopes,
        ..Theme::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_beyond_the_builtin_set_get_colors() {
        let samples = [
            ("a.kt", "fun main() { val x = 1 }"),
            ("a.zig", "pub fn main() void {}"),
            ("a.ts", "const x: number = 1;"),
            ("a.swift", "let x = \"hi\""),
            ("Dockerfile", "FROM rust:1 AS build"),
            ("Cargo.toml", "name = \"rxb\""),
        ];

        for (path, code) in samples {
            let lines = vec![
                Line::File(path.into()),
                Line::Hunk("@@ -0,0 +1 @@".into()),
                Line::Add {
                    new: 1,
                    line: code.into(),
                },
            ];
            let painted = colors(&lines);

            assert!(
                painted[2].iter().any(|(_, color)| *color != Color::Reset),
                "{path} has no colors"
            );
        }
    }
}
