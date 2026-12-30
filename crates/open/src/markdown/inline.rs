use std::{mem, ops::Range, sync::Arc};

use ratatui::{
    style::{Color, Style},
    text::Span,
};

use crate::{
    img::picture::{Picture, Width, address_of},
    link::{Target, addresses_in, target_of},
    markdown::{
        html::{Tag, Token, decoded},
        letters::{Script, with_emoji},
        notes::NOTE_ANCHOR,
    },
};

pub const MUTED: Color = Color::Indexed(text::COMMENT);

const HTML_STYLES_MAX: usize = 64;
const VIDEO_ENDINGS: &[&str] = &["mp4", "mov", "webm"];

const KEY_START: &str = "▏";
const KEY_END: &str = "▕";
const NOTE_GAP: &str = "\u{a0}";

const PLAIN_TAGS: &str = "abbr address article aside audio bdi bdo blockquote body caption \
    center col colgroup dd details div dl dt fieldset figcaption figure font footer form h1 h2 \
    h3 h4 h5 h6 head header hr html ins label li link main mark meta nav ol p picture pre q \
    section small source span sub sup table tbody td tfoot th thead time tr u ul video wbr";

#[derive(Default)]
pub struct Inline {
    items: Vec<Item>,
    by_scheme: ByScheme,
    is_in_video: bool,

    styles: Vec<Open>,
    anchors: Vec<String>,
}

#[derive(Default)]
struct ByScheme {
    dark: Option<String>,
    light: Option<String>,
}

struct Item {
    span: Span<'static>,
    kind: Kind,
    link: Option<Arc<Target>>,
}

enum Kind {
    Text,
    Picture(Picture),
}

#[derive(Debug)]
pub enum Part {
    Text(Text),
    Pictures(Vec<Picture>),
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Text {
    pub spans: Vec<Span<'static>>,
    pub pictures: Vec<(usize, Picture)>,
    pub links: Vec<(usize, Arc<Target>)>,
}

struct Open {
    tag: Option<String>,
    style: Style,
    link: Option<Arc<Target>>,
}

impl Inline {
    pub fn style(&self) -> Style {
        self.styles
            .last()
            .map_or_else(Style::new, |open| open.style)
    }

    fn link(&self) -> Option<Arc<Target>> {
        self.styles.last().and_then(|open| open.link.clone())
    }

    pub fn open(&mut self, style: Style, link: Option<Target>) {
        let link = link.map(Arc::new).or_else(|| self.link());

        self.styles.push(Open {
            tag: None,
            style,
            link,
        });
    }

    pub fn close(&mut self) {
        while let Some(open) = self.styles.pop() {
            if open.tag.is_none() {
                break;
            }
        }
    }

    pub fn add_text(&mut self, text: &str) {
        let text = clean(&with_emoji(text));
        let link = self.link();

        if let Some(small) = self.script().and_then(|script| script.write(&text)) {
            self.add(&small, self.style(), link);
            return;
        }

        let addresses = if link.is_none() {
            addresses_in(&text)
        } else {
            Vec::new()
        };
        let mut start = 0;

        for address in addresses {
            if start < address.start {
                self.add(&text[start..address.start], self.style(), None);
            }

            let target = target_of(&text[address.clone()]).map(Arc::new);
            self.add(&text[address.clone()], link_style(self.style()), target);

            start = address.end;
        }

        if start < text.len() || text.is_empty() {
            self.add(&text[start..], self.style(), link);
        }
    }

    fn script(&self) -> Option<Script> {
        let mut tags = self
            .styles
            .iter()
            .rev()
            .filter_map(|open| open.tag.as_ref());

        tags.find_map(|tag| Script::of(tag))
    }

    fn add(&mut self, text: &str, style: Style, link: Option<Arc<Target>>) {
        self.items.push(Item {
            span: Span::styled(text.to_owned(), style),
            kind: Kind::Text,
            link,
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
            self.add_text(&decoded(&line));
        }
    }

    pub fn code(&mut self, text: &str) {
        self.add(&clean(text), self.style().yellow(), self.link());
    }

    pub fn note(&mut self, number: usize, anchor: String) {
        let number = number.to_string();
        let small = Script::Raised.write(&number).unwrap_or(number);

        let before = self.items.last().and_then(|item| item.link.as_deref());
        let is_after_note =
            matches!(before, Some(Target::Heading(name)) if name.starts_with(NOTE_ANCHOR));

        if is_after_note {
            self.add(NOTE_GAP, Style::new(), None);
        }

        let target = Arc::new(Target::Heading(anchor));
        self.add(&small, self.style().blue(), Some(target));
    }

    pub fn break_line(&mut self) {
        self.add("\n", Style::new(), None);
    }

    pub fn image(&mut self, alt: &str, source: &str, width: Option<Width>) {
        if is_video(source) {
            self.video(source);
            return;
        }

        let label = clean(&image_label(alt, source));
        let ByScheme { dark, light } = mem::take(&mut self.by_scheme);
        let address =
            |by_scheme: Option<String>| address_of(by_scheme.as_deref().unwrap_or(source));

        let link = self.link();
        let picture = Picture {
            width,
            link: link.clone(),
            ..Picture::new(address(dark), address(light), label.clone())
        };

        self.items.push(Item {
            span: Span::styled(label, Style::new().fg(MUTED)),
            kind: Kind::Picture(picture),
            link,
        });
    }

    fn video(&mut self, source: &str) {
        let label = clean(&format!("[video: {}]", file_name(source)));
        let target = target_of(source).map(Arc::new);

        self.add(&label, link_style(self.style()), target);
    }

    pub fn token(&mut self, token: &Token) {
        match token {
            Token::Open(tag) => self.open_html(tag),
            Token::Close(tag) => self.close_html(tag),
            Token::Text(text) => self.add_text(text),
        }
    }

    fn open_html(&mut self, tag: &Tag) {
        match tag.name.as_str() {
            "br" => self.break_line(),
            "picture" => self.by_scheme = ByScheme::default(),
            "video" => {
                let source = tag.attribute("src");
                self.is_in_video = source.is_none();

                if let Some(source) = source {
                    self.video(&source);
                }
            }
            "source" if self.is_in_video => {
                if let Some(source) = tag.attribute("src") {
                    self.is_in_video = false;
                    self.video(&source);
                }
            }
            "source" => self.add_scheme(tag),
            "img" => {
                let alt = tag.attribute("alt").unwrap_or_default();
                let source = tag.attribute("src").unwrap_or_default();

                let width = tag.attribute("width").as_deref().and_then(Width::read);
                let height = tag
                    .attribute("height")
                    .as_deref()
                    .and_then(Width::at_height);

                self.image(&alt, &source, width.or(height));
            }
            "a" => {
                let link = tag.attribute("href").as_deref().and_then(target_of);
                let style = self.style();

                self.anchors
                    .extend(tag.attribute("id").or_else(|| tag.attribute("name")));
                self.open_style(
                    "a",
                    if link.is_some() {
                        link_style(style)
                    } else {
                        style
                    },
                    link.map(Arc::new),
                );
            }
            name => match html_style(name, self.style()) {
                Some(style) => {
                    self.open_style(name, style, self.link());

                    if name == "kbd" {
                        self.add(KEY_START, Style::new().fg(MUTED), None);
                    }
                }
                None => self.unless_known(tag),
            },
        }
    }

    fn open_style(&mut self, name: &str, style: Style, link: Option<Arc<Target>>) {
        if self.styles.len() < HTML_STYLES_MAX {
            self.styles.push(Open {
                tag: Some(name.to_owned()),
                style,
                link,
            });
        }
    }

    fn add_scheme(&mut self, tag: &Tag) {
        let media = tag.attribute("media").unwrap_or_default();

        if !media.contains("prefers-color-scheme") {
            return;
        }

        let sources = tag.attribute("srcset").unwrap_or_default();
        let first = sources.split([' ', ',']).find(|source| !source.is_empty());

        if media.contains("dark") {
            self.by_scheme.dark = first.map(str::to_owned);
        } else if media.contains("light") {
            self.by_scheme.light = first.map(str::to_owned);
        }
    }

    fn close_html(&mut self, tag: &Tag) {
        if tag.name == "video" {
            self.is_in_video = false;
        }

        let mut html_styles = self
            .styles
            .iter()
            .rev()
            .take_while(|open| open.tag.is_some());
        let above = html_styles.position(|open| open.tag.as_deref() == Some(&tag.name));

        if let Some(above) = above {
            if tag.name == "kbd" {
                self.add(KEY_END, Style::new().fg(MUTED), None);
            }

            self.styles.truncate(self.styles.len() - above - 1);
        } else {
            self.unless_known(tag);
        }
    }

    fn unless_known(&mut self, tag: &Tag) {
        if !is_known(&tag.name) {
            self.add_text(tag.source);
        }
    }

    pub fn has_picture(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(&item.kind, Kind::Picture(picture) if picture.is_known()))
    }

    pub fn text(&self) -> Text {
        text_of(&self.items)
    }

    pub fn take_anchors(&mut self) -> Vec<String> {
        mem::take(&mut self.anchors)
    }

    pub fn take_text(&mut self) -> Text {
        let text = self.text();
        self.items.clear();

        text
    }

    pub fn take_parts(&mut self) -> Vec<Part> {
        let parts = self.parts();
        self.items.clear();

        parts
    }

    pub fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        let mut text = 0..0;

        for line in self.items.split_inclusive(|item| item.span.content == "\n") {
            let line_end = text.end + line.len();

            if let Some(pictures) = pictures_in(line) {
                push_text(&mut parts, &self.items[text]);
                parts.push(Part::Pictures(pictures));

                text = line_end..line_end;
            } else {
                text.end = line_end;
            }
        }

        push_text(&mut parts, &self.items[text]);

        parts
    }
}

fn pictures_in(line: &[Item]) -> Option<Vec<Picture>> {
    let mut pictures = Vec::new();

    for item in line {
        match &item.kind {
            Kind::Picture(picture) => pictures.push(picture.clone()),
            Kind::Text if item.span.content.trim().is_empty() => {}
            Kind::Text => return None,
        }
    }

    pictures.iter().any(Picture::is_known).then_some(pictures)
}

fn push_text(parts: &mut Vec<Part>, items: &[Item]) {
    let text = text_of(items);

    if !text.spans.is_empty() {
        parts.push(Part::Text(text));
    }
}

fn text_of(items: &[Item]) -> Text {
    let pictures = items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match &item.kind {
            Kind::Picture(picture) if picture.is_known() => Some((at, picture.clone())),
            _ => None,
        });

    let links = items.iter().enumerate();

    let mut text = Text {
        spans: items.iter().map(|item| item.span.clone()).collect(),
        pictures: pictures.collect(),
        links: links
            .filter_map(|(at, item)| Some((at, item.link.clone()?)))
            .collect(),
    };
    text.trim();

    text
}

impl Text {
    fn trim(&mut self) {
        let is_blank = |span: &Span| span.content.trim().is_empty();

        let shown = self.spans.iter().position(|span| !is_blank(span));
        let start = shown.unwrap_or(self.spans.len());
        self.spans.drain(..start);

        for (at, _) in &mut self.pictures {
            *at -= start;
        }

        while self.spans.last().is_some_and(is_blank) {
            self.spans.pop();
        }

        if let Some(last) = self.spans.last_mut() {
            let size = last.content.trim_end().len();
            last.content.to_mut().truncate(size);
        }

        let kept = start..start + self.spans.len();
        self.links.retain(|(at, _)| kept.contains(at));

        for (at, _) in &mut self.links {
            *at -= start;
        }
    }

    pub fn part(&self, range: Range<usize>) -> Text {
        let pictures = self.pictures.iter().filter(|(at, _)| range.contains(at));

        let links = self.links.iter().filter(|(at, _)| range.contains(at));

        let mut part = Text {
            pictures: pictures
                .map(|(at, picture)| (at - range.start, picture.clone()))
                .collect(),
            links: links
                .map(|(at, link)| (at - range.start, Arc::clone(link)))
                .collect(),
            spans: self.spans[range].to_vec(),
        };
        part.trim();

        if let Some(first) = part.spans.first_mut() {
            first.content = first.content.trim_start().to_owned().into();
        }

        part
    }

    pub fn words(&self) -> String {
        let is_picture = |at| {
            self.pictures
                .iter()
                .any(|(picture_at, _)| *picture_at == at)
        };
        let spans = self.spans.iter().enumerate();

        let letters: String = spans
            .filter(|(at, _)| !is_picture(*at))
            .map(|(_, span)| span.content.as_ref())
            .collect();
        let words: Vec<&str> = letters.split_whitespace().collect();

        words.join(" ")
    }
}

impl From<Vec<Span<'static>>> for Text {
    fn from(spans: Vec<Span<'static>>) -> Text {
        Text {
            spans,
            ..Text::default()
        }
    }
}

pub fn is_known(name: &str) -> bool {
    let is_plain = PLAIN_TAGS.split(' ').any(|plain| plain == name);

    is_plain || matches!(name, "a" | "br" | "img") || html_style(name, Style::new()).is_some()
}

pub fn link_style(style: Style) -> Style {
    style.blue().underlined()
}

fn html_style(name: &str, style: Style) -> Option<Style> {
    match name {
        "b" | "strong" | "summary" => Some(style.bold()),
        "i" | "em" | "cite" | "dfn" | "var" => Some(style.italic()),
        "s" | "del" | "strike" => Some(style.crossed_out()),
        "ins" | "u" => Some(style.underlined()),
        "code" | "samp" | "tt" => Some(style.yellow()),
        "kbd" | "sub" | "sup" => Some(style),
        _ => None,
    }
}

fn file_name(source: &str) -> &str {
    let file = source.split(['?', '#']).next().unwrap_or_default();

    file.rsplit('/').next().unwrap_or_default()
}

fn is_video(source: &str) -> bool {
    let ending = file_name(source).rsplit('.').next().unwrap_or_default();

    VIDEO_ENDINGS
        .iter()
        .any(|video| ending.eq_ignore_ascii_case(video))
}

fn image_label(alt: &str, source: &str) -> String {
    let file = file_name(source);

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
        img::picture::Address,
        markdown::blocks,
        page::{Block, Content},
    };

    fn spans(source: &str) -> Vec<Span<'static>> {
        let blocks = blocks(source);
        let [
            Block {
                content: Content::Paragraph(text),
                ..
            },
        ] = blocks.as_slice()
        else {
            panic!("one paragraph, not {blocks:?}");
        };

        text.spans.clone()
    }

    #[test]
    fn html_and_markdown_styles_mix() {
        assert_eq!(
            spans("<samp>x</samp> a<br>**b <i>c** d</i> <B>e"),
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
        assert_eq!(text("H<sub>2</sub>O<!-- x --> </p>"), "H₂O");
    }

    #[test]
    fn keys_small_letters_and_videos_have_their_own_look() {
        let edge = |text: &'static str| Span::styled(text, Style::new().fg(MUTED));

        assert_eq!(
            spans("<kbd>^C</kbd> x<sup>**2**</sup> <ins>y</ins> `:tada:`"),
            [
                edge("▏"),
                "^C".into(),
                edge("▕"),
                " x".into(),
                "²".bold(),
                " ".into(),
                "y".underlined(),
                " ".into(),
                ":tada:".yellow(),
            ]
        );

        let video = "[video: a.mp4]".blue().underlined();
        assert_eq!(spans("![demo](https://x.y/a.mp4?b)")[0], video);
        assert_eq!(
            spans("z <video controls><source src='c/a.mp4'><source src=b.webm></video>"),
            ["z ".into(), video]
        );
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

        assert_eq!(label("*![a `b`\nc](data:d.png)*"), "[image: a b c]");
        assert_eq!(label("![](ftp://x/d.png?raw=true)"), "[image: d.png]");
        assert_eq!(label("[![CI](ftp://a.svg)](b)"), "[image: CI]");
        assert_eq!(label("*<img src='ftp://x/y.png'>*"), "[image: y.png]");
        assert_eq!(label("*<img src='data:image/png;base64,a/b'>*"), "[image]");
    }

    fn file_names(picture: &Picture) -> [String; 2] {
        [&picture.dark, &picture.light].map(|source| match &source.address {
            Address::File(name) | Address::Web(name) => name.clone(),
            Address::Memory(_) | Address::Unknown => "?".to_owned(),
        })
    }

    #[test]
    fn a_picture_has_a_file_for_light_and_dark() {
        let picture = |source: &str| -> Picture {
            let blocks = blocks(source);
            let [block] = blocks.as_slice() else {
                panic!("one block, not {blocks:?}");
            };
            let Content::Pictures(pictures) = &block.content else {
                panic!("pictures, not {block:?}");
            };

            pictures[0].clone()
        };

        let both = picture(
            "<p><picture>\n<source media='(prefers-color-scheme: light)' srcset='l.png 2x, x'>\n\
             <img src=d.png width=49%></picture></p>",
        );
        assert_eq!(file_names(&both), ["d.png", "l.png"]);
        assert_eq!(both.width, Some(Width::Percent(49)));

        let plain = picture("<p><picture><source srcset=x.webp><img src=d.png></picture></p>");
        assert_eq!(file_names(&plain), ["d.png", "d.png"]);
    }

    #[test]
    fn lines_of_only_images_are_pictures() {
        let parts = |source: &str| -> Vec<String> {
            blocks(source)
                .iter()
                .map(|block| match &block.content {
                    Content::Pictures(pictures) => {
                        let sources: Vec<String> = pictures
                            .iter()
                            .map(|picture| file_names(picture)[0].clone())
                            .collect();
                        format!("+{}", sources.join("+"))
                    }
                    Content::Heading { text, .. } | Content::Paragraph(text) => {
                        let spans = text.spans.iter();
                        spans.map(|span| span.content.as_ref()).collect()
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
            parts("![](b.png) ![](//a.b/c.svg) ![](data:c)"),
            ["+b.png+https://a.b/c.svg+?"]
        );
        assert_eq!(
            parts("<p align=center>\n<img src=b.png width=9><br>\n<b>c</b>\n</p>"),
            ["+b.png", "c"]
        );
    }
}
