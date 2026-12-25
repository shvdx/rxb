use std::{ops::Range, path::Path, sync::OnceLock};

use ratatui::style::Color;
use syntect::{
    easy::HighlightLines,
    highlighting::{Color as SyntectColor, ScopeSelectors, StyleModifier, Theme, ThemeItem},
    parsing::{SyntaxReference, SyntaxSet},
};

pub const COMMENT: u8 = 8;

static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
static THEME: OnceLock<Theme> = OnceLock::new();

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

#[derive(Clone, Copy)]
pub struct Syntax(&'static SyntaxReference);

pub struct Painter(HighlightLines<'static>);

impl Syntax {
    pub fn of(path: &str) -> Option<Syntax> {
        let path = Path::new(path);
        let ext = path.extension().and_then(|ext| ext.to_str());
        let name = path.file_name().and_then(|name| name.to_str());

        ext.and_then(|ext| syntaxes().find_syntax_by_extension(ext))
            .or_else(|| name.and_then(|name| syntaxes().find_syntax_by_extension(name)))
            .map(Syntax)
    }

    pub fn named(language: &str) -> Option<Syntax> {
        syntaxes().find_syntax_by_token(language).map(Syntax)
    }

    pub fn painter(self) -> Painter {
        let theme = THEME.get_or_init(palette_theme);

        Painter(HighlightLines::new(self.0, theme))
    }
}

impl Painter {
    pub fn paint(&mut self, line: &str) -> Vec<(Range<usize>, Color)> {
        let line = line.trim_end_matches('\r');
        let Ok(parts) = self.0.highlight_line(line, syntaxes()) else {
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
}

fn syntaxes() -> &'static SyntaxSet {
    SYNTAXES.get_or_init(two_face::syntax::extra_no_newlines)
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
    fn languages_are_found_by_name_or_ending() {
        for language in [
            "rust", "rs", "Rust", "sh", "bash", "python", "json", "kotlin",
        ] {
            assert!(Syntax::named(language).is_some(), "{language} is not known");
        }

        assert!(Syntax::named("mermaid").is_none());
        assert!(Syntax::named("").is_none());
    }
}
