use std::mem;

use ratatui::{
    style::{Color, Style},
    text::Span,
};

use crate::{
    html::{Tag, Token, decoded},
    picture::{Picture, Width, local_source},
};

pub const MUTED: Color = Color::Indexed(text::COMMENT);

const HTML_STYLES_MAX: usize = 64;

const PLAIN_TAGS: &str = "abbr address article aside audio bdi bdo blockquote body caption \
    center col colgroup dd details div dl dt fieldset figcaption figure font footer form h1 h2 \
    h3 h4 h5 h6 head header hr html ins label li link main mark meta nav ol p picture pre q \
    section small source span sub sup table tbody td tfoot th thead time tr u ul video wbr";

#[derive(Default)]
pub struct Inline {
    items: Vec<Item>,
    styles: Vec<Open>,
}

struct Item {
    span: Span<'static>,
    kind: Kind,
}

enum Kind {
    Text,
    Picture(Picture),
    OtherImage,
}

#[derive(Debug)]
pub enum Part {
    Text(Vec<Span<'static>>),
    Pictures(Vec<Picture>),
}

struct Open {
    tag: Option<String>,
    style: Style,
}

impl Inline {
    pub fn style(&self) -> Style {
        self.styles
            .last()
            .map_or_else(Style::new, |open| open.style)
    }

    pub fn open(&mut self, style: Style) {
        self.styles.push(Open { tag: None, style });
    }

    pub fn close(&mut self) {
        while let Some(open) = self.styles.pop() {
            if open.tag.is_none() {
                break;
            }
        }
    }

    pub fn text(&mut self, text: &str) {
        self.add(Span::styled(clean(text), self.style()));
    }

    fn add(&mut self, span: Span<'static>) {
        self.items.push(Item {
            span,
            kind: Kind::Text,
        });
    }

    pub fn html_text(&mut self, text: &str) {
        let is_after_space = self
            .items
            .last()
            .is_none_or(|item| item.span.content.ends_with([' ', '\n']));

        let words: Vec<&str> = text.split_ascii_whitespace().collect();
        let mut line = words.join(" ");

        if text.starts_with(|letter: char| letter.is_ascii_whitespace()) && !is_after_space {
            line.insert(0, ' ');
        }

        if text.ends_with(|letter: char| letter.is_ascii_whitespace()) && !words.is_empty() {
            line.push(' ');
        }

        if !line.is_empty() {
            self.text(&decoded(&line));
        }
    }

    pub fn code(&mut self, text: &str) {
        let style = self.style().yellow();
        self.add(Span::styled(clean(text), style));
    }

    pub fn break_line(&mut self) {
        self.add(Span::raw("\n"));
    }

    pub fn image(&mut self, alt: &str, source: &str, width: Option<Width>) {
        let label = clean(&image_label(alt, source));
        let kind = match local_source(source) {
            Some(source) => Kind::Picture(Picture {
                source,
                label: label.clone(),
                width,
            }),
            None => Kind::OtherImage,
        };

        self.items.push(Item {
            span: Span::styled(label, Style::new().fg(MUTED)),
            kind,
        });
    }

    pub fn token(&mut self, token: &Token) {
        match token {
            Token::Open(tag) => self.open_html(tag),
            Token::Close(tag) => self.close_html(tag),
            Token::Text(text) => self.text(text),
        }
    }

    fn open_html(&mut self, tag: &Tag) {
        match tag.name.as_str() {
            "br" => self.break_line(),
            "img" => {
                let alt = tag.attribute("alt").unwrap_or_default();
                let source = tag.attribute("src").unwrap_or_default();
                let width = tag.attribute("width").as_deref().and_then(Width::read);

                self.image(&alt, &source, width);
            }
            name => match html_style(name, self.style()) {
                Some(style) if self.styles.len() < HTML_STYLES_MAX => self.styles.push(Open {
                    tag: Some(name.to_owned()),
                    style,
                }),
                Some(_) => {}
                None => self.unless_known(tag),
            },
        }
    }

    fn close_html(&mut self, tag: &Tag) {
        let mut html_styles = self
            .styles
            .iter()
            .rev()
            .take_while(|open| open.tag.is_some());
        let above = html_styles.position(|open| open.tag.as_deref() == Some(&tag.name));

        if let Some(above) = above {
            self.styles.truncate(self.styles.len() - above - 1);
        } else {
            self.unless_known(tag);
        }
    }

    fn unless_known(&mut self, tag: &Tag) {
        if !is_known(&tag.name) {
            self.text(tag.source);
        }
    }

    pub fn take(&mut self) -> Vec<Span<'static>> {
        let items = mem::take(&mut self.items);

        trimmed(items.into_iter().map(|item| item.span).collect())
    }

    pub fn take_parts(&mut self) -> Vec<Part> {
        let items = mem::take(&mut self.items);
        let mut parts = Vec::new();
        let mut text = Vec::new();

        for line in items.split_inclusive(|item| item.span.content == "\n") {
            match pictures_in(line) {
                Some(pictures) => {
                    add_text(&mut parts, mem::take(&mut text));
                    parts.push(Part::Pictures(pictures));
                }
                None => text.extend(line.iter().map(|item| item.span.clone())),
            }
        }

        add_text(&mut parts, text);

        parts
    }
}

fn pictures_in(line: &[Item]) -> Option<Vec<Picture>> {
    let mut pictures = Vec::new();

    for item in line {
        match &item.kind {
            Kind::Picture(picture) => pictures.push(picture.clone()),
            Kind::Text if item.span.content.trim().is_empty() => {}
            Kind::Text | Kind::OtherImage => return None,
        }
    }

    (!pictures.is_empty()).then_some(pictures)
}

fn add_text(parts: &mut Vec<Part>, spans: Vec<Span<'static>>) {
    let spans = trimmed(spans);

    if !spans.is_empty() {
        parts.push(Part::Text(spans));
    }
}

fn trimmed(mut spans: Vec<Span<'static>>) -> Vec<Span<'static>> {
    let is_blank = |span: &Span| span.content.trim().is_empty();
    let shown = spans.iter().position(|span| !is_blank(span));

    spans.drain(..shown.unwrap_or(spans.len()));

    while spans.last().is_some_and(is_blank) {
        spans.pop();
    }

    if let Some(last) = spans.last_mut() {
        let size = last.content.trim_end().len();
        last.content.to_mut().truncate(size);
    }

    spans
}

pub fn is_known(name: &str) -> bool {
    let is_plain = PLAIN_TAGS.split(' ').any(|plain| plain == name);

    is_plain || matches!(name, "br" | "img") || html_style(name, Style::new()).is_some()
}

fn html_style(name: &str, style: Style) -> Option<Style> {
    match name {
        "b" | "strong" | "summary" => Some(style.bold()),
        "i" | "em" | "cite" | "dfn" | "var" => Some(style.italic()),
        "s" | "del" | "strike" => Some(style.crossed_out()),
        "code" | "kbd" | "samp" | "tt" => Some(style.yellow()),
        "a" => Some(style.blue()),
        _ => None,
    }
}

fn image_label(alt: &str, source: &str) -> String {
    let file = source.split(['?', '#']).next().unwrap_or_default();
    let file = file.rsplit('/').next().unwrap_or_default();

    match alt.trim() {
        "" if file.is_empty() || source.starts_with("data:") => "[image]".to_owned(),
        "" => format!("[image: {file}]"),
        alt => format!("[image: {alt}]"),
    }
}

pub fn clean(text: &str) -> String {
    text::printable(&text.replace('\n', " "), 0).into_owned()
}

#[cfg(test)]
mod tests {
    use ratatui::style::Stylize;

    use super::*;
    use crate::{
        markdown::blocks,
        page::{Block, Content},
    };

    fn spans(source: &str) -> Vec<Span<'static>> {
        let blocks = blocks(source);
        let [
            Block {
                content: Content::Paragraph(spans),
                ..
            },
        ] = blocks.as_slice()
        else {
            panic!("one paragraph, not {blocks:?}");
        };

        spans.clone()
    }

    #[test]
    fn html_and_markdown_styles_mix() {
        assert_eq!(
            spans("<kbd>x</kbd> a<br>**b <i>c** d</i> <B>e"),
            [
                "x".yellow(),
                " a".into(),
                "\n".into(),
                "b ".bold(),
                "c".bold().italic(),
                " d".into(),
                " ".into(),
                "e".bold(),
            ]
        );
    }

    #[test]
    fn unknown_tags_are_text_and_known_ones_are_not() {
        let text = |source| -> String {
            spans(source)
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        };

        assert_eq!(text("run <your-name> now"), "run <your-name> now");
        assert_eq!(text("Vec<T> a</T>"), "Vec<T> a</T>");
        assert_eq!(text("H<sub>2</sub>O<!-- x --> </p>"), "H2O");
    }

    #[test]
    fn images_show_their_text_or_their_file() {
        let label = |source| {
            let spans = spans(source);
            let [span] = spans.as_slice() else {
                panic!("one span, not {spans:?}");
            };

            assert_eq!(span.style.fg, Some(MUTED));
            span.content.to_string()
        };

        assert_eq!(label("![a `b`\nc](//d.png)"), "[image: a b c]");
        assert_eq!(label("![](//x/d.png?raw=true)"), "[image: d.png]");
        assert_eq!(label("[![CI](a.svg)](b)"), "[image: CI]");
        assert_eq!(label("*<img src='//x/y.png'>*"), "[image: y.png]");
        assert_eq!(label("*<img src='data:image/png;base64,a/b'>*"), "[image]");
    }

    #[test]
    fn lines_of_only_local_images_are_pictures() {
        let parts = |source: &str| -> Vec<String> {
            blocks(source)
                .iter()
                .map(|block| match &block.content {
                    Content::Pictures(pictures) => {
                        let sources: Vec<&str> =
                            pictures.iter().map(|picture| &*picture.source).collect();
                        format!("+{}", sources.join("+"))
                    }
                    Content::Heading { text, .. } | Content::Paragraph(text) => {
                        text.iter().map(|span| span.content.as_ref()).collect()
                    }
                    _ => panic!("text or pictures, not {block:?}"),
                })
                .collect()
        };

        assert_eq!(
            parts("a  \n![](b.png)\n[![](c.png)](x)<br>\nd  \ne"),
            ["a", "+b.png+c.png", "d\ne"]
        );
        assert_eq!(parts("# ![](b.png)"), ["+b.png"]);
        assert_eq!(parts("- ![](b.png)"), ["+b.png"]);
        assert_eq!(parts("see ![](b.png)"), ["see [image: b.png]"]);
        assert_eq!(
            parts("![](b.png) ![](https://a.b/c.svg)"),
            ["[image: b.png] [image: c.svg]"]
        );
        assert_eq!(
            parts("<p align=center>\n<img src=b.png width=9><br>\n<b>c</b>\n</p>"),
            ["+b.png", "c"]
        );
    }
}
