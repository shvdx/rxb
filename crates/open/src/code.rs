use ratatui::{
    style::{Color, Style},
    text::Span,
};
use text::{Painter, Syntax};

pub fn painted(language: &str, source: &str) -> Vec<Vec<Span<'static>>> {
    let source = source.strip_suffix('\n').unwrap_or(source);
    let mut painter = Syntax::named(language).map(Syntax::painter);

    source
        .split('\n')
        .map(|line| painted_line(line, painter.as_mut()))
        .collect()
}

fn painted_line(line: &str, painter: Option<&mut Painter>) -> Vec<Span<'static>> {
    let mut parts = painter.map_or_else(Vec::new, |painter| painter.paint(line));

    if parts.is_empty() {
        parts.push((0..line.len(), Color::Reset));
    }

    let mut used = 0;

    parts
        .into_iter()
        .map(|(range, color)| {
            let part = text::printable(&line[range], used).into_owned();
            used += text::text_cols(&part);

            Span::styled(part, Style::new().fg(color))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_keeps_its_text_and_tabs_line_up() {
        let text_of = |language, source| -> Vec<String> {
            painted(language, source)
                .iter()
                .map(|line| line.iter().map(|span| span.content.as_ref()).collect())
                .collect()
        };

        let source = "fn a() {\n\tb(\"x\");\n\n  c\t// d\x1b[0m\r\n}\n";
        let expected = ["fn a() {", "    b(\"x\");", "", "  c // d[0m", "}"];

        assert_eq!(text_of("rust", source), expected);
        assert_eq!(text_of("nope", source), expected);
        assert_eq!(text_of("", ""), [""]);
    }

    #[test]
    fn a_string_over_two_lines_has_one_color() {
        let lines = painted("rs", "let a = \"b\nc\";");
        let last = lines[1].first().expect("a span");

        assert_eq!(last.style.fg, Some(Color::Indexed(2)));
    }
}
