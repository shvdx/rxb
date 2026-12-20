use std::{ops::Range, path::Path};

use ratatui::style::Color;
use syntect::{
    easy::HighlightLines,
    highlighting::{Color as SyntectColor, ScopeSelectors, StyleModifier, Theme, ThemeItem},
    parsing::{SyntaxReference, SyntaxSet},
};

pub fn colors(lines: &[super::Line]) -> Vec<Vec<(Range<usize>, Color)>> {
    let syntaxes = SyntaxSet::load_defaults_nonewlines();
    let theme = &palette_theme();

    let mut out = vec![Vec::new(); lines.len()];
    let mut syntax: Option<&SyntaxReference> = None;
    let mut state: Option<(HighlightLines, HighlightLines)> = None;

    for (i, line) in lines.iter().enumerate() {
        match line {
            super::Line::File(path) => {
                syntax = find(&syntaxes, path);
                state = None;
            }
            super::Line::Hunk(_) => state = syntax.map(|s| fresh(s, theme)),
            super::Line::Same { line, .. } => {
                if let Some((old, new)) = &mut state {
                    paint(old, line, &syntaxes);
                    out[i] = paint(new, line, &syntaxes);
                }
            }
            super::Line::Add { line, .. } => {
                if let Some((_, new)) = &mut state {
                    out[i] = paint(new, line, &syntaxes);
                }
            }
            super::Line::Del { line, .. } => {
                if let Some((old, _)) = &mut state {
                    out[i] = paint(old, line, &syntaxes);
                }
            }
            super::Line::Rename(_) | super::Line::Note(_) => {}
        }
    }

    out
}

fn find<'a>(syntaxes: &'a SyntaxSet, path: &str) -> Option<&'a SyntaxReference> {
    let path = Path::new(path);
    let ext = path.extension().and_then(|e| e.to_str());
    let name = path.file_name().and_then(|n| n.to_str());

    ext.and_then(|e| syntaxes.find_syntax_by_extension(e))
        .or_else(|| name.and_then(|n| syntaxes.find_syntax_by_extension(n)))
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

fn paint(hl: &mut HighlightLines, text: &str, syntaxes: &SyntaxSet) -> Vec<(Range<usize>, Color)> {
    let Ok(parts) = hl.highlight_line(text, syntaxes) else {
        return Vec::new();
    };

    let mut at = 0;
    parts
        .into_iter()
        .map(|(style, part)| {
            let range = at..at + part.len();
            at = range.end;

            let fg = style.foreground;
            let color = if fg.a == 0 {
                Color::Indexed(fg.r)
            } else {
                Color::Reset
            };
            (range, color)
        })
        .collect()
}

pub const COMMENT: u8 = 8;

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
