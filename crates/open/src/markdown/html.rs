const ENTITY_SIZE_MAX: usize = "&#x10FFFF;".len();

const ENTITIES: &[(&str, char)] = &[
    ("amp", '&'),
    ("apos", '\''),
    ("bull", '•'),
    ("copy", '©'),
    ("darr", '↓'),
    ("gt", '>'),
    ("hellip", '…'),
    ("laquo", '«'),
    ("larr", '←'),
    ("lt", '<'),
    ("mdash", '—'),
    ("middot", '·'),
    ("nbsp", ' '),
    ("ndash", '–'),
    ("quot", '"'),
    ("raquo", '»'),
    ("rarr", '→'),
    ("reg", '®'),
    ("trade", '™'),
    ("uarr", '↑'),
];

#[derive(Debug, PartialEq)]
pub enum Token<'a> {
    Open(Tag<'a>),
    Close(Tag<'a>),
    Text(&'a str),
}

#[derive(Debug, PartialEq)]
pub struct Tag<'a> {
    pub name: String,
    pub attributes: &'a str,
    pub source: &'a str,
}

pub fn tokens(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut text_start = 0;
    let mut at = 0;

    while let Some(found) = html[at..].find('<') {
        let start = at + found;

        let (end, token) = match hidden_end(html, start) {
            Some(end) => (end, None),
            None => match tag_at(html, start) {
                Found::Tag(token, end) => (end, Some(token)),
                Found::Text => {
                    at = start + 1;
                    continue;
                }
                Found::Unfinished => break,
            },
        };

        if text_start < start {
            out.push(Token::Text(&html[text_start..start]));
        }

        out.extend(token);
        (text_start, at) = (end, end);
    }

    if text_start < html.len() {
        out.push(Token::Text(&html[text_start..]));
    }

    out
}

fn hidden_end(html: &str, start: usize) -> Option<usize> {
    let rest = &html[start..];

    let end = if rest.starts_with("<!--") {
        rest.find("-->").map(|end| end + 3)
    } else if rest.starts_with("<!") || rest.starts_with("<?") {
        rest.find('>').map(|end| end + 1)
    } else {
        let name = ["script", "style"]
            .into_iter()
            .find(|name| starts_tag(&rest[1..], name))?;

        closing_end(rest, name)
    };

    Some(end.map_or(html.len(), |end| start + end))
}

fn starts_tag(text: &str, name: &str) -> bool {
    let is_same = text
        .get(..name.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(name));

    is_same && text[name.len()..].starts_with(ends_name)
}

fn closing_end(html: &str, name: &str) -> Option<usize> {
    let start = html
        .match_indices("</")
        .map(|(start, _)| start + 2)
        .find(|&start| starts_tag(&html[start..], name))?;

    html[start..].find('>').map(|end| start + end + 1)
}

enum Found<'a> {
    Tag(Token<'a>, usize),
    Text,
    Unfinished,
}

fn tag_at(html: &str, start: usize) -> Found<'_> {
    let rest = &html[start + 1..];
    let is_close = rest.starts_with('/');
    let body = rest.strip_prefix('/').unwrap_or(rest);

    let name_size = body.find(ends_name).unwrap_or(body.len());
    let (name, attributes) = body.split_at(name_size);

    let is_name = name.starts_with(|letter: char| letter.is_ascii_alphabetic())
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '-');

    if !is_name {
        return Found::Text;
    }

    let Some(size) = attributes_size(attributes) else {
        return Found::Unfinished;
    };

    let end = html.len() - attributes.len() + size + 1;
    let tag = Tag {
        name: name.to_ascii_lowercase(),
        attributes: &attributes[..size],
        source: &html[start..end],
    };

    let token = if is_close {
        Token::Close(tag)
    } else {
        Token::Open(tag)
    };

    Found::Tag(token, end)
}

fn ends_name(letter: char) -> bool {
    letter.is_ascii_whitespace() || matches!(letter, '/' | '>')
}

fn attributes_size(attributes: &str) -> Option<usize> {
    let mut quote = None;

    for (at, letter) in attributes.char_indices() {
        match (quote, letter) {
            (None, '>') => return Some(at),
            (None, '"' | '\'') => quote = Some(letter),
            (Some(open), _) if open == letter => quote = None,
            _ => {}
        }
    }

    None
}

impl Tag<'_> {
    pub fn attribute(&self, name: &str) -> Option<String> {
        let mut rest = self.attributes;

        loop {
            rest = rest
                .trim_start_matches(|letter: char| letter.is_ascii_whitespace() || letter == '/');

            if rest.is_empty() {
                return None;
            }

            let size = rest
                .char_indices()
                .skip(1)
                .find(|(_, letter)| letter.is_ascii_whitespace() || matches!(letter, '=' | '/'))
                .map_or(rest.len(), |(at, _)| at);
            let (found, after) = rest.split_at(size);

            let (value, after) = match after.trim_ascii_start().strip_prefix('=') {
                Some(after) => split_value(after.trim_ascii_start()),
                None => ("", after),
            };

            if found.eq_ignore_ascii_case(name) {
                return Some(decoded(value));
            }

            rest = after;
        }
    }
}

fn split_value(text: &str) -> (&str, &str) {
    for quote in ['"', '\''] {
        if let Some(text) = text.strip_prefix(quote) {
            return text.split_once(quote).unwrap_or((text, ""));
        }
    }

    let size = text.find(|letter: char| letter.is_ascii_whitespace());

    text.split_at(size.unwrap_or(text.len()))
}

pub fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];

        let size = rest
            .bytes()
            .take(ENTITY_SIZE_MAX)
            .position(|byte| byte == b';');
        let letter = size.and_then(|size| entity(&rest[1..size]));

        if let (Some(size), Some(letter)) = (size, letter) {
            out.push(letter);
            rest = &rest[size + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }

    out.push_str(rest);

    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };

        return code.ok().and_then(char::from_u32);
    }

    ENTITIES
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, letter)| *letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(html: &str) -> Vec<String> {
        tokens(html)
            .iter()
            .map(|token| match token {
                Token::Open(tag) => format!("+{}", tag.name),
                Token::Close(tag) => format!("-{}", tag.name),
                Token::Text(text) => (*text).to_owned(),
            })
            .collect()
    }

    #[test]
    fn tags_are_split_from_text() {
        assert_eq!(
            shown("a<B class='x>y'>b</b >c"),
            ["a", "+b", "b", "-b", "c"]
        );
        assert_eq!(shown("<br/><h1>é"), ["+br", "+h1", "é"]);
        assert_eq!(shown("a<!-- <b> -->b<!doctype x>"), ["a", "b"]);
        assert_eq!(shown("a<script>if (a < b) {}</SCRIPT>b"), ["a", "b"]);
        assert_eq!(shown("a<script-x>b"), ["a", "+script-x", "b"]);
    }

    #[test]
    fn what_is_no_tag_stays_text() {
        for text in [
            "1 < 2 > 1",
            "<",
            "a <",
            "</",
            "</>",
            "<é>",
            "<https://a.b>",
            "<a b='>",
        ] {
            assert_eq!(shown(text), [text]);
        }

        assert_eq!(shown("a <!-- never closed"), ["a "]);
        assert_eq!(shown("a <style>b"), ["a "]);
        assert_eq!(shown(""), [""; 0]);
    }

    #[test]
    fn attributes_are_found_by_name() {
        let html = "<img é = hidden data-alt=no alt = \"a &amp; 'b'\" src=c/d.png width='3'/>";
        let tokens = tokens(html);
        let [Token::Open(tag)] = tokens.as_slice() else {
            panic!("one tag, not {tokens:?}");
        };

        assert_eq!(tag.source, html);
        assert_eq!(tag.attribute("alt").as_deref(), Some("a & 'b'"));
        assert_eq!(tag.attribute("SRC").as_deref(), Some("c/d.png"));
        assert_eq!(tag.attribute("width").as_deref(), Some("3"));
        assert_eq!(tag.attribute("é").as_deref(), Some("hidden"));
        assert_eq!(tag.attribute("title"), None);
    }

    #[test]
    fn entities_are_decoded_or_left_alone() {
        assert_eq!(
            decoded("a&nbsp;&lt;b&gt; &#233;&#xE9; &copy;"),
            "a <b> éé ©"
        );

        for text in ["&", "a & b;", "&nope;", "&#xffffffff;", "&#;", "&é;", "&;"] {
            assert_eq!(decoded(text), text);
        }
    }
}
