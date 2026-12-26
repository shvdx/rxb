use std::{borrow::Cow, iter, ops::Range};

use crate::json::read::{Mistake, read};

const NAME_LETTERS: &[u8] = b"_";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Word,
    Comment,
    Remark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: Kind,
    pub depth: u16,

    pub key: Range<u32>,
    pub value: Range<u32>,

    pub parent: Option<u32>,
    pub end: u32,

    pub nth: u32,
    pub count: u32,
}

#[derive(Debug)]
pub struct Tree {
    source: String,
    nodes: Vec<Node>,
    roots: u32,
}

impl Kind {
    pub fn is_block(self) -> bool {
        matches!(self, Kind::Object | Kind::Array)
    }

    pub fn is_comment(self) -> bool {
        matches!(self, Kind::Comment | Kind::Remark)
    }
}

impl Tree {
    pub fn read(source: String) -> Result<Tree, Mistake> {
        let nodes = read(&source)?;
        let mut tree = Tree {
            source,
            nodes,
            roots: 0,
        };

        let roots = tree.children(None).count();
        tree.roots = index_of(roots);

        Ok(tree)
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn key(&self, node: usize) -> &str {
        &self.source[bytes(&self.nodes[node].key)]
    }

    pub fn value(&self, node: usize) -> &str {
        &self.source[bytes(&self.nodes[node].value)]
    }

    pub fn text(&self, node: usize) -> Cow<'_, str> {
        let raw = self.value(node);

        if self.nodes[node].kind != Kind::String {
            return Cow::Borrowed(raw);
        }

        unquoted(raw)
    }

    pub fn parent(&self, node: usize) -> Option<usize> {
        self.nodes[node].parent.map(|parent| parent as usize)
    }

    pub fn has_inside(&self, node: usize) -> bool {
        self.nodes[node].end as usize > node + 1
    }

    pub fn has_values(&self) -> bool {
        self.roots > 0
    }

    pub fn has_one_root(&self) -> bool {
        self.roots == 1
    }

    pub fn children(&self, block: Option<usize>) -> impl Iterator<Item = usize> {
        let (mut next, end) = match block {
            Some(block) => (block + 1, self.nodes[block].end as usize),
            None => (0, self.nodes.len()),
        };

        iter::from_fn(move || {
            while next < end {
                let node = next;
                next = self.nodes[node].end as usize;

                if !self.nodes[node].kind.is_comment() {
                    return Some(node);
                }
            }

            None
        })
    }

    pub fn count(&self, block: Option<usize>) -> u32 {
        block.map_or(self.roots, |block| self.nodes[block].count)
    }

    pub fn step(&self, node: usize) -> (&str, u32) {
        let key = self.key(node);
        let nth = if key.is_empty() {
            self.nodes[node].nth
        } else {
            0
        };

        (key, nth)
    }

    pub fn has_next(&self, node: usize) -> bool {
        let Node { nth, .. } = self.nodes[node];

        self.parent(node)
            .is_some_and(|parent| nth + 1 < self.nodes[parent].count)
    }

    pub fn path(&self, node: usize) -> String {
        let mut steps = Vec::new();
        let mut next = Some(node);

        while let Some(at) = next {
            if !self.nodes[at].kind.is_comment() {
                steps.push(at);
            }

            next = self.parent(at);
        }

        let mut out = String::new();

        for at in steps.into_iter().rev() {
            self.add_step(&mut out, at);
        }

        if !out.starts_with('.') {
            out.insert(0, '.');
        }

        out
    }

    pub fn add_step(&self, out: &mut String, node: usize) {
        let key = self.key(node);
        let name = key.trim_matches('"');

        if !key.is_empty() && is_name(name) {
            out.push('.');
            out.push_str(name);
        } else if !key.is_empty() {
            out.push_str(&format!("[{key}]"));
        } else if self.nodes[node].parent.is_some() || self.roots > 1 {
            out.push_str(&format!("[{}]", self.nodes[node].nth));
        }
    }
}

pub fn unquoted(raw: &str) -> Cow<'_, str> {
    let inside = &raw[1..raw.len() - 1];

    if !inside.contains('\\') {
        return Cow::Borrowed(inside);
    }

    serde_json::from_str(raw).map_or(Cow::Borrowed(inside), Cow::Owned)
}

pub fn is_name(text: &str) -> bool {
    let is_letter = |byte: u8| byte.is_ascii_alphanumeric() || NAME_LETTERS.contains(&byte);

    !text.is_empty()
        && !text.starts_with(|letter: char| letter.is_ascii_digit())
        && text.bytes().all(is_letter)
}

pub fn index_of(at: usize) -> u32 {
    u32::try_from(at).expect("a file has a size limit")
}

fn bytes(range: &Range<u32>) -> Range<usize> {
    range.start as usize..range.end as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(source: &str) -> Vec<String> {
        let tree = Tree::read(source.to_owned()).expect("valid JSON");

        (0..tree.nodes().len())
            .map(|node| tree.path(node))
            .collect()
    }

    #[test]
    fn paths_are_the_ones_jq_reads() {
        assert_eq!(
            paths(r#"{"a": [1, {"b_1": 2}], "x-y": {"1": 3, "": 4, "a\"b": 5}}"#),
            [
                ".",
                ".a",
                ".a[0]",
                ".a[1]",
                ".a[1].b_1",
                r#".["x-y"]"#,
                r#".["x-y"]["1"]"#,
                r#".["x-y"][""]"#,
                r#".["x-y"]["a\"b"]"#,
            ]
        );

        assert_eq!(paths("[[1]]"), [".", ".[0]", ".[0][0]"]);
        assert_eq!(paths("{\"a\": 1}\n2"), [".[0]", ".[0].a", ".[1]"]);
    }

    #[test]
    fn a_comment_has_the_path_of_its_block_and_is_not_counted() {
        assert_eq!(
            paths("// one\n{\"a\": [ // two\n /* three */\n 1]}"),
            [".", ".", ".a", ".a", ".a", ".a[0]"]
        );
    }
}
