use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use crate::{
    json::{
        line::{is_long, text_cols},
        tree::{Kind, Tree, index_of},
    },
    rows::word_rows,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub node: u32,
    pub part: Part,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Start,
    Text(u32),
    End,
}

pub struct Listing {
    pub rows: Vec<Row>,
    pub opened: Opened,
    cols: usize,
}

#[derive(Clone)]
pub struct Opened {
    blocks: Vec<bool>,
    texts: BTreeMap<u32, Wrapped>,
}

#[derive(Clone, Default)]
struct Wrapped {
    text: String,
    lines: Vec<Range<usize>>,
}

impl Row {
    pub fn start(node: usize) -> Row {
        Row {
            node: index_of(node),
            part: Part::Start,
        }
    }

    pub fn showing(tree: &Tree, node: usize) -> Row {
        let nodes = tree.nodes();
        let mut before = node;

        while nodes[before].kind == Kind::Remark {
            before -= 1;
        }

        let block = tree.parent(node);

        if before == node || Some(before) == block || tree.parent(before) == block {
            return Row::start(before);
        }

        while tree.parent(before) != block {
            before = tree.parent(before).expect("a remark is beside a row");
        }

        Row {
            node: index_of(before),
            part: Part::End,
        }
    }

    pub fn node(self) -> usize {
        self.node as usize
    }

    pub fn line_in(self, tree: &Tree) -> u32 {
        let node = &tree.nodes()[self.node()];

        let byte = match self.part {
            Part::End => node.value.end - 1,
            _ if node.key.is_empty() => node.value.start,
            _ => node.key.start,
        };
        let before = &tree.source().as_bytes()[..byte as usize];

        index_of(before.iter().filter(|&&byte| byte == b'\n').count() + 1)
    }

    pub fn last_node(self, tree: &Tree) -> usize {
        match self.part {
            Part::End => tree.nodes()[self.node()].end as usize - 1,
            _ => self.node(),
        }
    }

    fn order(self, tree: &Tree) -> (u32, u64) {
        match self.part {
            Part::Start => (self.node, 0),
            Part::Text(nth) => (self.node, 1 + u64::from(nth)),
            Part::End => {
                let last = tree.nodes()[self.node()].end - 1;

                (last, u64::MAX - u64::from(self.node))
            }
        }
    }
}

impl Listing {
    pub fn new(tree: &Tree) -> Listing {
        Listing {
            rows: Vec::new(),
            opened: Opened {
                blocks: vec![false; tree.nodes().len()],
                texts: BTreeMap::new(),
            },
            cols: 0,
        }
    }

    pub fn open_levels(&mut self, tree: &Tree, height: usize) {
        let level = levels_in(tree, height);

        for (is_open, node) in self.opened.blocks.iter_mut().zip(tree.nodes()) {
            *is_open = node.kind.is_block() && usize::from(node.depth) < level;
        }
    }

    pub fn open_all(&mut self, tree: &Tree) {
        self.open_levels(tree, usize::MAX);
    }

    pub fn close_all(&mut self, tree: &Tree) {
        self.opened.texts.clear();
        self.open_levels(tree, 0);
    }

    pub fn is_open(&self, tree: &Tree, node: usize) -> bool {
        if tree.nodes()[node].kind == Kind::String {
            self.opened.texts.contains_key(&index_of(node))
        } else {
            self.opened.blocks[node] && tree.has_inside(node)
        }
    }

    pub fn text(&self, row: Row) -> Option<&str> {
        let (text, line) = self.line(row)?;

        Some(&text[line])
    }

    pub fn line(&self, row: Row) -> Option<(&str, Range<usize>)> {
        let Part::Text(nth) = row.part else {
            return None;
        };

        let wrapped = self.opened.texts.get(&row.node)?;
        let line = wrapped.lines.get(nth as usize)?.clone();

        Some((&wrapped.text, line))
    }

    pub fn before(&self, row: Row) -> &str {
        let previous = match row.part {
            Part::Text(nth) if nth > 0 => Row {
                part: Part::Text(nth - 1),
                ..row
            },
            _ => return "\n",
        };

        match (self.line(previous), self.line(row)) {
            (Some((text, above)), Some((_, line))) => &text[above.end..line.start],
            _ => "\n",
        }
    }

    pub fn can_open(&self, tree: &Tree, node: usize) -> bool {
        tree.has_inside(node) || is_long(tree, node, self.cols)
    }

    pub fn set_open(&mut self, tree: &Tree, node: usize, is_open: bool) {
        let is_string = tree.nodes()[node].kind == Kind::String;

        if is_string && is_open {
            let wrapped = Wrapped::of(tree, node, self.cols);
            self.opened.texts.insert(index_of(node), wrapped);
        } else if is_string {
            self.opened.texts.remove(&index_of(node));
        } else {
            self.opened.blocks[node] = is_open;
        }
    }

    pub fn open_around(&mut self, tree: &Tree, node: usize) -> bool {
        let mut is_changed = false;
        let mut next = tree.parent(node);

        while let Some(block) = next {
            is_changed |= !self.opened.blocks[block];
            self.opened.blocks[block] = true;

            next = tree.parent(block);
        }

        is_changed
    }

    pub fn list(&mut self, tree: &Tree, cols: usize) {
        self.wrap_to(tree, cols);
        self.rows.clear();

        let nodes = tree.nodes();
        let mut blocks: Vec<u32> = Vec::new();
        let mut at = 0;

        loop {
            while let Some(block) = blocks.pop_if(|block| nodes[*block as usize].end == at) {
                self.rows.push(Row {
                    node: block,
                    part: Part::End,
                });
            }

            let Some(node) = nodes.get(at as usize) else {
                break;
            };

            if node.kind == Kind::Remark {
                at += 1;
                continue;
            }

            self.rows.push(Row {
                node: at,
                part: Part::Start,
            });

            if self.opened.blocks[at as usize] && node.end > at + 1 {
                blocks.push(at);
                at += 1;
                continue;
            }

            let wrapped = self.opened.texts.get(&at);
            let lines = wrapped.map_or(0, |wrapped| wrapped.lines.len());
            self.rows.extend((0..index_of(lines)).map(|nth| Row {
                node: at,
                part: Part::Text(nth),
            }));
            at = node.end;
        }

        assert!(blocks.is_empty());
    }

    fn wrap_to(&mut self, tree: &Tree, cols: usize) {
        if self.cols == cols {
            return;
        }

        self.cols = cols;

        for (&node, wrapped) in &mut self.opened.texts {
            *wrapped = Wrapped::of(tree, node as usize, cols);
        }
    }

    pub fn index_of(&self, tree: &Tree, wanted: Row) -> usize {
        let mut wanted = Some(wanted);

        while let Some(row) = wanted {
            let order = row.order(tree);

            if let Ok(index) = self
                .rows
                .binary_search_by_key(&order, |row| row.order(tree))
            {
                return index;
            }

            wanted = match row.part {
                Part::Start => tree.parent(row.node()).map(Row::start),
                Part::Text(_) | Part::End => Some(Row::start(row.node())),
            };
        }

        0
    }

    pub fn follow(&mut self, tree: &Tree, old_tree: &Tree, old: &Listing) -> Vec<Option<u32>> {
        let moved = moved(old_tree, tree);
        self.cols = old.cols;

        for (node, new) in moved.iter().enumerate() {
            let Some(new) = new.map(|new| new as usize) else {
                continue;
            };

            if !old.is_open(old_tree, node) {
                continue;
            }

            if tree.nodes()[new].kind.is_block() || self.can_open(tree, new) {
                self.set_open(tree, new, true);
            }
        }

        moved
    }
}

fn levels_in(tree: &Tree, height: usize) -> usize {
    let mut shown: Vec<usize> = Vec::new();
    let mut closing: Vec<usize> = Vec::new();

    for (at, node) in tree.nodes().iter().enumerate() {
        let depth = usize::from(node.depth);

        if shown.len() <= depth {
            shown.resize(depth + 1, 0);
            closing.resize(depth + 1, 0);
        }

        shown[depth] += usize::from(node.kind != Kind::Remark);
        closing[depth] += usize::from(tree.has_inside(at));
    }

    let least = usize::from(tree.has_one_root());
    let mut rows = shown.first().copied().unwrap_or(0);
    let mut level = 0;

    while level + 1 < shown.len() {
        rows += shown[level + 1] + closing[level];

        if rows > height {
            break;
        }

        level += 1;
    }

    level.max(least)
}

impl Wrapped {
    fn of(tree: &Tree, node: usize, cols: usize) -> Wrapped {
        let text = tree.text(node);
        let lines: Vec<_> = text
            .split('\n')
            .map(|line| text::printable(line, 0))
            .collect();

        let text = lines.join("\n");
        let lines = word_rows(&text, text_cols(tree, node, cols));

        Wrapped { text, lines }
    }
}

fn moved(old: &Tree, new: &Tree) -> Vec<Option<u32>> {
    let mut out = vec![None; old.nodes().len()];
    let mut pairs = vec![(None, None)];

    while let Some((old_block, new_block)) = pairs.pop() {
        let steps: HashMap<(&str, u32), usize> = new
            .children(new_block)
            .map(|child| (new.step(child), child))
            .collect();

        for child in old.children(old_block) {
            let Some(&found) = steps.get(&old.step(child)) else {
                continue;
            };

            out[child] = Some(index_of(found));

            if old.has_inside(child) && new.has_inside(found) {
                pairs.push((Some(child), Some(found)));
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = r#"{"a": [1, [2]], "b": {}, "c": {"d": 3}}"#;

    fn tree(source: &str) -> Tree {
        Tree::read(source.to_owned()).expect("valid JSON")
    }

    fn shown(listing: &Listing, tree: &Tree) -> Vec<String> {
        let rows = listing.rows.iter();

        rows.map(|row| match row.part {
            Part::Start => tree.path(row.node()),
            Part::Text(nth) => format!("{nth}: {}", listing.text(*row).expect("a line")),
            Part::End => "end".to_owned(),
        })
        .collect()
    }

    #[test]
    fn as_many_levels_open_as_there_is_room_for() {
        let lines = tree("{\"a\": 1}\n{\"a\": 2}");
        let mut listing = Listing::new(&lines);
        listing.open_levels(&lines, 5);
        listing.list(&lines, 80);
        assert_eq!(shown(&listing, &lines), [".[0]", ".[1]"]);

        let tree = tree(SMALL);
        let rows_at = |height| {
            let mut listing = Listing::new(&tree);
            listing.open_levels(&tree, height);
            listing.list(&tree, 80);

            listing.rows.len()
        };

        assert_eq!([0, 9, 10, 11, 12, 99].map(rows_at), [5, 5, 10, 10, 12, 12]);
    }

    #[test]
    fn a_closed_block_is_one_row_and_the_place_moves_out_of_it() {
        let tree = tree(SMALL);
        let mut listing = Listing::new(&tree);
        listing.open_all(&tree);
        listing.list(&tree, 80);

        for index in 0..listing.rows.len() {
            assert_eq!(listing.index_of(&tree, listing.rows[index]), index);
        }

        let inner = listing.rows[4];
        assert_eq!(tree.path(inner.node()), ".a[1][0]");

        listing.set_open(&tree, 1, false);
        listing.list(&tree, 80);
        assert_eq!(
            shown(&listing, &tree),
            [".", ".a", ".b", ".c", ".c.d", "end", "end"]
        );
        assert_eq!(listing.index_of(&tree, inner), 1);
    }

    #[test]
    fn a_long_string_opens_as_wrapped_text() {
        let tree = tree(r#"["one two three\nfour\u001b", "b"]"#);
        let mut listing = Listing::new(&tree);
        listing.open_all(&tree);
        listing.list(&tree, 12);

        assert!(listing.can_open(&tree, 1));
        assert!(!listing.can_open(&tree, 2));

        listing.set_open(&tree, 1, true);
        listing.list(&tree, 12);
        let expected = [
            ".",
            ".[0]",
            "0: one two",
            "1: three",
            "2: four",
            ".[1]",
            "end",
        ];
        assert_eq!(shown(&listing, &tree), expected);

        listing.list(&tree, 40);
        assert_eq!(listing.rows.len(), 6);

        listing.open_all(&tree);
        assert!(listing.is_open(&tree, 1));

        listing.close_all(&tree);
        listing.list(&tree, 40);
        assert!(!listing.is_open(&tree, 1));
        assert_eq!(listing.rows.len(), 4);
    }

    #[test]
    fn a_reload_keeps_what_was_open() {
        let old = tree(r#"{"a": [1, [2]], "b": {"x": 1}, "c": {"d": 3}}"#);
        let new = tree(r#"{"z": 0, "c": {"d": 4}, "a": [1, [2, 3]]}"#);

        let mut before = Listing::new(&old);
        before.open_all(&old);
        before.set_open(&old, 1, false);
        before.list(&old, 80);

        let mut after = Listing::new(&new);
        let moved = after.follow(&new, &old, &before);
        after.list(&new, 80);

        assert_eq!(
            shown(&after, &new),
            [".", ".z", ".c", ".c.d", "end", ".a", "end"]
        );
        assert_eq!(moved[5], None);
        assert_eq!(
            moved[8].map(|node| new.path(node as usize)).as_deref(),
            Some(".c.d")
        );
        assert!(after.is_open(&new, 6));
    }
}
