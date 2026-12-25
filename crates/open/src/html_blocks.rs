use pulldown_cmark::{Alignment, HeadingLevel};

use crate::{
    html::{Tag, Token, decoded, tokens},
    inline::{Inline, is_known},
    page::{Content, Element, Origin, Page},
    table::{Cell, Table},
};

const BLOCK_TAGS: &str = "address article aside body caption center dd details div dl dt \
    fieldset figcaption figure footer form header html main nav p section table tbody td tfoot \
    th thead tr";
const NESTED_TAGS: &str = "blockquote h1 h2 h3 h4 h5 h6 hr li ol pre summary table ul";

struct Reader<'a> {
    page: &'a mut Page,
    inline: Inline,

    heading: Option<HeadingLevel>,
    code: Option<String>,
}

pub fn add_html(page: &mut Page, html: &str) {
    let tokens = tokens(html);
    let mut rest = tokens.as_slice();

    let mut reader = Reader {
        page,
        inline: Inline::default(),

        heading: None,
        code: None,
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

                if let Some((table, after)) = table_in(rest) {
                    reader.page.add(Content::Table(table));
                    rest = after;
                }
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

        if has(BLOCK_TAGS, name) || has(NESTED_TAGS, name) {
            self.end_text();
        }

        match name {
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

        self.end_text();

        match name {
            "ul" | "ol" => self.page.end(Element::List, Origin::Html),
            "li" => self.page.end(Element::Item, Origin::Html),
            "blockquote" => self.page.end(Element::Quote, Origin::Html),
            _ if heading_level(name).is_some() => self.heading = None,
            _ => {}
        }
    }

    fn end_text(&mut self) {
        let text = self.inline.take();

        if text.is_empty() {
            return;
        }

        match self.heading {
            Some(level) => self.page.add(Content::Heading { level, text }),
            None if self.page.is_in_html_item() => self.page.add_tight(text),
            None => self.page.add(Content::Paragraph(text)),
        }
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

fn has(names: &str, name: &str) -> bool {
    names.split(' ').any(|known| known == name)
}

fn heading_level(name: &str) -> Option<HeadingLevel> {
    let level = name.strip_prefix('h')?.parse::<usize>().ok()?;

    HeadingLevel::try_from(level).ok()
}

#[derive(Default)]
struct Rows {
    rows: Vec<Vec<Cell>>,
    cell: Option<Inline>,
    has_head: bool,
}

fn table_in<'a, 'b>(tokens: &'a [Token<'b>]) -> Option<(Table, &'a [Token<'b>])> {
    let mut rows = Rows::default();

    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Close(tag) if tag.name == "table" => {
                return Some((rows.into_table()?, &tokens[at + 1..]));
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
            "img" => return None,
            name if has(BLOCK_TAGS, name) || has(NESTED_TAGS, name) => return None,
            _ => self.cell.as_mut()?.token(token),
        }

        Some(())
    }

    fn end_cell(&mut self) {
        let Some(mut cell) = self.cell.take() else {
            return;
        };

        if self.rows.is_empty() {
            self.rows.push(Vec::new());
        }

        self.rows.last_mut().expect("a row").push(cell.take());
    }

    fn into_table(mut self) -> Option<Table> {
        self.end_cell();
        self.rows.retain(|row| !row.is_empty());

        let columns = self.rows.iter().map(Vec::len).max()?;
        let lines: Vec<String> = self.rows.iter().map(|row| line_of(row)).collect();

        Some(Table {
            aligns: vec![Alignment::None; columns],
            rows: self.rows,
            has_head: self.has_head,
            source: lines.join("\n"),
        })
    }
}

fn line_of(row: &[Cell]) -> String {
    let cells: Vec<String> = row
        .iter()
        .map(|cell| cell.iter().map(|span| span.content.as_ref()).collect())
        .collect();

    cells.join(" | ").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use crate::{markdown::blocks, rows::rows};

    fn shown(source: &str, cols: usize) -> Vec<String> {
        rows(&blocks(source), cols)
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
        let source = "<details>\n<summary>More\n</summary>\n\n- a\n\n<blockquote>\n\n**b**\n\n\
                      </blockquote>\n</details>\n\nend";

        assert_eq!(shown(source, 9), ["More", "", "• a", "", "▎ b", "", "end"]);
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
        let expected = ["a    b", "───  ─", "one  x", "two", "c", "", "end"];

        let shown_lines: Vec<String> = shown(source, 20)
            .iter()
            .map(|line| line.trim_end().to_owned())
            .collect();
        assert_eq!(shown_lines, expected);

        assert_eq!(shown("<table><tr><td>a<td>b</table>", 9), ["a  b"]);
    }

    #[test]
    fn cells_with_images_are_under_each_other() {
        let source = "<table><tr>\n<td><picture><source srcset=x><img src=a.png alt=One>\
                      </picture><br><sub>one&nbsp;&nbsp;</sub></td>\n<td><img src=b.png></td>\n\
                      </tr></table>";

        assert_eq!(
            shown(source, 30),
            ["[image: One]", "one", "", "[image: b.png]"]
        );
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
