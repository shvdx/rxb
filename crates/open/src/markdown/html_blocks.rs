use std::mem;

use pulldown_cmark::{Alignment, HeadingLevel};

use crate::{
    markdown::{
        html::{Tag, Token, decoded, tokens},
        inline::{Inline, Text, is_known},
        table::{Table, pictures_in, text_of},
    },
    page::{Content, Element, Origin, Page},
};

const BLOCK_TAGS: &str = "address article aside body caption center dd details div dl dt \
    fieldset figcaption figure footer form header html main nav p section table tbody td tfoot \
    th thead tr";
const NESTED_TAGS: &str = "blockquote h1 h2 h3 h4 h5 h6 hr li ol pre summary table ul";

struct Reader<'a> {
    page: &'a mut Page,
    inline: Inline,

    heading: Option<HeadingLevel>,
    is_centered: Option<bool>,
    code: Option<String>,
    is_in_summary: bool,
}

pub fn add_html(page: &mut Page, html: &str) {
    let tokens = tokens(html);
    let mut rest = tokens.as_slice();

    let mut reader = Reader {
        page,
        inline: Inline::default(),

        heading: None,
        is_centered: None,
        code: None,
        is_in_summary: false,
    };

    while let Some((token, after)) = rest.split_first() {
        rest = after;

        if reader.code.is_some() {
            reader.add_to_code(token);
            continue;
        }

        match token {
            Token::Text(text) => reader.inline.html_text(text),
            Token::Open(tag) if tag.name == "table" => {
                reader.end_text();

                reader.page.center_next = is_centered(tag);

                if let Some((rows, after)) = table_in(rest)
                    && reader.add_table(&rows)
                {
                    rest = after;
                }

                reader.page.center_next = None;
            }
            Token::Open(tag) => reader.open(tag, token),
            Token::Close(tag) => reader.close(tag, token),
        }
    }

    reader.end_code();
    reader.end_text();
}

impl Reader<'_> {
    fn open(&mut self, tag: &Tag, token: &Token) {
        let name = tag.name.as_str();
        let level = heading_level(name);
        let is_block = has(BLOCK_TAGS, name) || has(NESTED_TAGS, name);

        if is_block && self.is_in_summary && name != "details" {
            self.inline.html_text(" ");
            return;
        }

        if is_block {
            self.end_text();
            self.is_centered = is_centered(tag).filter(|_| level.is_some() || name == "p");

            if let Some(name) = tag.attribute("id") {
                self.page.add_anchor(name);
            }
        }

        match name {
            "div" => self.page.start_div(is_centered(tag)),
            "center" => self.page.start_div(Some(true)),
            "details" => self.page.start_details(tag.attribute("open").is_some()),
            "summary" => {
                self.is_in_summary = true;
                self.inline.token(token);
            }
            _ if level.is_some() => self.heading = level,
            "hr" => self.page.add(Content::Rule),
            "ul" => self.page.start_list(None, Origin::Html),
            "ol" => {
                let start = tag.attribute("start").and_then(|start| start.parse().ok());
                self.page.start_list(start.or(Some(1)), Origin::Html);
            }
            "li" => {
                self.page.end_open_item();
                self.page.start_item(Origin::Html);
            }
            "blockquote" => self.page.start_quote(None, Origin::Html),
            "pre" => self.code = Some(String::new()),
            _ if has(BLOCK_TAGS, name) => {}
            _ => self.inline.token(token),
        }
    }

    fn close(&mut self, tag: &Tag, token: &Token) {
        let name = tag.name.as_str();

        if name == "summary" {
            self.inline.token(token);
            self.end_text();
            return;
        }

        if !has(BLOCK_TAGS, name) && !has(NESTED_TAGS, name) {
            self.inline.token(token);
            return;
        }

        if self.is_in_summary && name != "details" {
            self.inline.html_text(" ");
            return;
        }

        self.end_text();
        self.is_centered = None;

        match name {
            "div" | "center" => self.page.end(Element::Div, Origin::Html),
            "details" => self.page.end(Element::Details, Origin::Html),
            "ul" | "ol" => self.page.end(Element::List, Origin::Html),
            "li" => self.page.end(Element::Item, Origin::Html),
            "blockquote" => self.page.end(Element::Quote, Origin::Html),
            _ if heading_level(name).is_some() => self.heading = None,
            _ => {}
        }
    }

    fn add_table(&mut self, table: &Rows) -> bool {
        if let Some(pictures) = pictures_in(&table.rows, table.has_head) {
            self.page.add_strips(pictures);
            return true;
        }

        if table.rows.iter().flatten().any(Inline::has_picture) {
            return false;
        }

        let rows = text_of(&table.rows);
        let lines: Vec<String> = rows.iter().map(|row| line_of(row)).collect();

        if let Some(columns) = rows.iter().map(Vec::len).max() {
            self.page.add(Content::Table(Table {
                aligns: vec![Alignment::None; columns],
                rows,
                has_head: table.has_head,
                source: lines.join("\n"),
            }));
        }

        true
    }

    fn end_text(&mut self) {
        if mem::take(&mut self.is_in_summary) {
            self.page.add_summary(self.inline.take_text());
            return;
        }

        let is_tight = self.heading.is_none() && self.page.is_in_html_item();

        self.page.center_next = self.is_centered;
        self.page
            .add_inline(&mut self.inline, self.heading, is_tight);
        self.page.center_next = None;
    }

    fn add_to_code(&mut self, token: &Token) {
        let Some(code) = &mut self.code else {
            return;
        };

        match token {
            Token::Text(text) => code.push_str(&decoded(text)),
            Token::Close(tag) if tag.name == "pre" => self.end_code(),
            Token::Open(tag) if tag.name == "br" => code.push('\n'),
            Token::Open(tag) | Token::Close(tag) if !is_known(&tag.name) => {
                code.push_str(tag.source);
            }
            Token::Open(_) | Token::Close(_) => {}
        }
    }

    fn end_code(&mut self) {
        if let Some(code) = self.code.take() {
            let code = code.strip_prefix('\n').unwrap_or(&code);
            self.page.add_code("", code);
        }
    }
}

fn is_centered(tag: &Tag) -> Option<bool> {
    let align = tag.attribute("align")?;

    Some(align.eq_ignore_ascii_case("center"))
}

fn has(names: &str, name: &str) -> bool {
    names.split(' ').any(|known| known == name)
}

fn heading_level(name: &str) -> Option<HeadingLevel> {
    let level = name.strip_prefix('h')?.parse::<usize>().ok()?;

    HeadingLevel::try_from(level).ok()
}

#[derive(Default)]
struct Rows {
    rows: Vec<Vec<Inline>>,
    cell: Option<Inline>,
    has_head: bool,
}

fn table_in<'a, 'b>(tokens: &'a [Token<'b>]) -> Option<(Rows, &'a [Token<'b>])> {
    let mut rows = Rows::default();

    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Close(tag) if tag.name == "table" => {
                rows.end_cell();
                rows.rows.retain(|row| !row.is_empty());

                return Some((rows, &tokens[at + 1..]));
            }
            Token::Open(tag) => rows.open(tag, token)?,
            Token::Close(tag) if matches!(tag.name.as_str(), "td" | "th" | "tr") => {
                rows.end_cell();
            }
            Token::Close(_) => {
                if let Some(cell) = &mut rows.cell {
                    cell.token(token);
                }
            }
            Token::Text(text) => match &mut rows.cell {
                Some(cell) => cell.html_text(text),
                None if text.trim().is_empty() => {}
                None => return None,
            },
        }
    }

    None
}

impl Rows {
    fn open(&mut self, tag: &Tag, token: &Token) -> Option<()> {
        match tag.name.as_str() {
            "thead" | "tbody" | "tfoot" | "colgroup" | "col" => self.end_cell(),
            "tr" => {
                self.end_cell();
                self.rows.push(Vec::new());
            }
            name @ ("td" | "th") => {
                let is_wide = ["colspan", "rowspan"]
                    .iter()
                    .any(|span| tag.attribute(span).is_some());

                if is_wide {
                    return None;
                }

                self.end_cell();
                self.cell = Some(Inline::default());
                self.has_head |= name == "th" && self.rows.len() <= 1;
            }
            name if has(BLOCK_TAGS, name) || has(NESTED_TAGS, name) => return None,
            _ => self.cell.as_mut()?.token(token),
        }

        Some(())
    }

    fn end_cell(&mut self) {
        let Some(cell) = self.cell.take() else {
            return;
        };

        if self.rows.is_empty() {
            self.rows.push(Vec::new());
        }

        self.rows.last_mut().expect("a row").push(cell);
    }
}

fn line_of(row: &[Text]) -> String {
    let cells: Vec<String> = row
        .iter()
        .map(|cell| {
            cell.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();

    cells.join(" | ").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use crate::{markdown::blocks, rows::text_rows};

    fn shown(source: &str, cols: usize) -> Vec<String> {
        text_rows(&blocks(source), cols)
            .iter()
            .map(|row| row.line.to_string())
            .collect()
    }

    #[test]
    fn blocks_look_like_their_markdown() {
        let html = "<h1>a &amp; b</h1>\n<ol start=3><li>one\n  two<li>three<ul><li>x</ul></ol>\n\
                    <blockquote><p>q</p></blockquote><hr/>\n<pre>\na\n  &lt;b> <T></pre>";
        let markdown =
            "# a & b\n\n3. one two\n4. three\n   - x\n\n> q\n\n***\n\n    a\n      <b> <T>";

        assert_eq!(shown(html, 20), shown(markdown, 20));
    }

    #[test]
    fn markdown_goes_on_inside_of_html() {
        let source = "<div>\n\n- a\n\n<blockquote>\n\n**b**\n\n</blockquote>\n</div>\n\nend";

        assert_eq!(shown(source, 9), ["• a", "", "▎ b", "", "end"]);
    }

    #[test]
    fn centered_text_and_what_a_div_goes_around() {
        let source = "<h2 align=center>ab</h2>\n\n<div align='center'>\n\none two three\n\n\
                      | a |\n|---|\n\n<div>c</div>\n<p align=left>d</p>\n\n</div>\n\ne\n\n\
                      <p align=center>f<p>g</p>";
        let expected = [
            "    ab",
            "──────────",
            "",
            " one two",
            "  three",
            "",
            "  ╭───╮",
            "  │ a │",
            "  ╰───╯",
            "",
            "    c",
            "",
            "d",
            "",
            "e",
            "",
            "    f",
            "",
            "g",
        ];

        assert_eq!(shown(source, 10), expected);
    }

    #[test]
    fn lists_and_code_are_never_centered() {
        let source = "<center>\n\n- a\n\n```\nb\n```\n\n> c\n\n</center>";
        let expected = ["• a", "", "  ", "  b", "  ", "", "▎      c"];

        assert_eq!(shown(source, 14), expected);
    }

    #[test]
    fn a_section_is_closed_unless_its_author_opened_it() {
        let section =
            |tag: &str| format!("{tag}<summary>More\n</summary>\n\n- a\n\n</details>\n\nb");

        assert_eq!(shown(&section("<details>"), 9), ["▶ More", "", "b"]);
        assert_eq!(
            shown(&section("<details open>"), 9),
            ["▼ More", "", "• a", "", "b"]
        );

        let quoted = "> <details><summary>a</summary>\n>\n> b\n> </details>\n\nc";
        assert_eq!(shown(quoted, 9), ["▎ ▶ a", "", "c"]);

        let last = "- <details><summary>one two three</summary>x</details>";
        assert_eq!(shown(last, 11), ["• ▶ one two", "    three"]);
    }

    #[test]
    fn odd_sections_lose_nothing() {
        let expected = ["▼ Details", "", "a", "", "b"];
        assert_eq!(shown("<details open>a</details>\n\nb", 20), expected);
        assert_eq!(shown("- <details open>a\n\nb", 20)[4], "b");

        let heading = "<details><summary>\n<h3>a</h3><p>b</p>\n</summary>c</details>";
        assert_eq!(shown(heading, 20), ["▶ a b"]);

        let inner = "<details open><summary>a<details open><summary>b</summary>c";
        assert_eq!(shown(inner, 20), ["▼ a", "", "▼ b", "", "c"]);

        assert_eq!(shown("<summary>a</summary>b</details>", 20), ["a", "", "b"]);
    }

    #[test]
    fn unclosed_tags_end_with_their_block() {
        let source = "- <blockquote>a\n- b\n\n</li></ul></blockquote></div>\n\n<ul><li>\n\nc";
        let expected = ["• ▎ a", "", "• b", "", "• c"];

        assert_eq!(shown(source, 20), expected);
        assert!(shown("<!-- a -->", 9).is_empty());
        assert!(shown("<div><p></p></div>", 9).is_empty());
    }

    #[test]
    fn a_table_of_text_is_a_table() {
        let source = "<table>\n<thead><tr><th>a<th>b</thead>\n<tr><td>one<br>two</td>\
                      <td><b>x</b></td></tr>\n<tr><td>c</table>end";
        let expected = [
            "╭─────┬───╮",
            "│ a   │ b │",
            "├─────┼───┤",
            "│ one │ x │",
            "│ two │   │",
            "├─────┼───┤",
            "│ c   │   │",
            "╰─────┴───╯",
            "",
            "end",
        ];

        assert_eq!(shown(source, 20), expected);
    }

    #[test]
    fn cells_with_one_image_are_side_by_side_if_they_fit() {
        let source = "<table><tr>\n<td><picture><source srcset=x><img src=a.png alt=One>\
                      </picture><br><sub>one&nbsp;&nbsp;</sub></td>\n<td><img src=b.png></td>\n\
                      </tr></table>";
        let trimmed = |cols| -> Vec<String> {
            shown(source, cols)
                .iter()
                .map(|line| line.trim_end().to_owned())
                .collect()
        };

        assert_eq!(trimmed(28), ["[image: One]  [image: b.png]", "one"]);
        assert_eq!(trimmed(27), ["[image: One]", "one", "", "[image: b.png]"]);
    }

    #[test]
    fn cells_with_images_and_more_are_under_each_other() {
        let source = "<table><tr><td>a<br><img src=b.png></td><td>c</td></tr></table>";

        assert_eq!(shown(source, 30), ["a", "[image: b.png]", "", "c"]);
    }

    #[test]
    fn a_markdown_table_of_images_uses_its_head_as_captions() {
        let source = "| iOS | Android |\n|---|---|\n| ![a](a.png) | ![b](b.png) |";
        let expected = [
            "╭────────────┬────────────╮",
            "│ [image: a] │ [image: b] │",
            "│ iOS        │ Android    │",
            "╰────────────┴────────────╯",
        ];
        assert_eq!(shown(source, 30), expected);

        let mixed = "| a | b |\n|---|---|\n| ![a](a.png) x | c |";
        assert_eq!(shown(mixed, 30)[3], "│ [image: a] x │ c │");
    }

    #[test]
    fn deep_and_broken_html_is_read_in_time() {
        let deep = "<blockquote>a<ul><li>".repeat(20_000);
        assert!(shown(&deep, 40).len() > 20_000);

        for piece in [
            "<a ",
            "<a b='",
            "<b>",
            "</i>",
            "<table>",
            "<table><tr><td>",
            "<!--",
            "&",
        ] {
            shown(&format!("<div>{}", piece.repeat(50_000)), 40);
        }
    }
}
