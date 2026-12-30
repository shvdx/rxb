use std::ops::Range;

use ratatui::style::Color;
use text::{Painter, Syntax};

use super::Line;

pub fn colors(lines: &[Line]) -> Vec<Vec<(Range<usize>, Color)>> {
    let mut out = vec![Vec::new(); lines.len()];
    let mut syntax: Option<Syntax> = None;
    let mut state: Option<(Painter, Painter)> = None;

    for (i, line) in lines.iter().enumerate() {
        match line {
            Line::File(path, _) => {
                syntax = Syntax::of(path);
                state = None;
            }
            Line::Hunk(_) => state = syntax.map(|found| (found.painter(), found.painter())),
            Line::Same { line, .. } => {
                if let Some((old, new)) = &mut state {
                    old.paint(line);
                    out[i] = new.paint(line);
                }
            }
            Line::Add { line, .. } => {
                if let Some((_, new)) = &mut state {
                    out[i] = new.paint(line);
                }
            }
            Line::Del { line, .. } => {
                if let Some((old, _)) = &mut state {
                    out[i] = old.paint(line);
                }
            }
            Line::Rename(_) | Line::Binary(_) | Line::Note(_) => {}
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;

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
                Line::File(path.into(), Change::Modified),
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
