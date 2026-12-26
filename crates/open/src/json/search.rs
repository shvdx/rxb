use ratatui::text::Line;

use crate::{
    find::{add_to, query_title},
    json::{path::Path, rows::Row, tree::Tree},
};

const COMMENTS_MAX: usize = 16;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum What {
    #[default]
    Text,
    Path,
}

#[derive(Default)]
pub struct Search {
    pub what: What,
    pub query: String,

    pub is_typing: bool,
    is_started: bool,

    hits: Vec<u32>,
    shown: Option<(u32, Row)>,
}

impl Search {
    pub fn of_path(path: String) -> Search {
        Search {
            what: What::Path,
            query: path,
            ..Search::default()
        }
    }

    pub fn add(&mut self, text: &str) {
        add_to(&mut self.query, text);
    }

    pub fn run(&mut self, tree: &Tree) {
        self.hits = match self.what {
            What::Text => text_hits(tree, &self.query),
            What::Path => self.path_hits(tree),
        };
        self.shown = None;
    }

    fn path_hits(&mut self, tree: &Tree) -> Vec<u32> {
        self.is_started = false;

        let Ok(path) = Path::read(&self.query) else {
            return Vec::new();
        };

        let nodes = path.nodes(tree);

        if self.is_typing && nodes.is_empty() {
            self.is_started = true;

            return path.nodes_starting(tree);
        }

        nodes
    }

    pub fn complete(&mut self, tree: &Tree) {
        let node = self.shown.map(|(node, _)| node as usize);
        let path = Path::read(&self.query);

        if let (true, Some(node), Ok(path)) = (self.is_started, node, path) {
            self.query.truncate(path.last_at);
            tree.add_step(&mut self.query, node);
            self.is_started = false;
        }
    }

    pub fn marked(&self) -> &str {
        match self.what {
            What::Text => &self.query,
            What::Path => "",
        }
    }

    pub fn show(&mut self, tree: &Tree, node: usize) {
        self.shown = Some((index_of(node), Row::showing(tree, node)));
    }

    fn place(&self, tree: &Tree, row: Row) -> u32 {
        match self.shown {
            Some((node, shown)) if shown.node == row.node => node,
            _ => index_of(row.last_node(tree)),
        }
    }

    pub fn at_or_after(&self, node: usize) -> Option<usize> {
        let at = self.hits.partition_point(|&hit| (hit as usize) < node);

        self.hit(if at < self.hits.len() { at } else { 0 })
    }

    pub fn next(&self, tree: &Tree, row: Row) -> Option<usize> {
        let place = self.place(tree, row);
        let at = self.hits.partition_point(|&hit| hit <= place);

        self.hit(if at < self.hits.len() { at } else { 0 })
    }

    pub fn previous(&self, tree: &Tree, row: Row) -> Option<usize> {
        let place = self.place(tree, row);
        let at = self.hits.partition_point(|&hit| hit < place);

        self.hit(
            at.checked_sub(1)
                .unwrap_or(self.hits.len().saturating_sub(1)),
        )
    }

    fn hit(&self, at: usize) -> Option<usize> {
        self.hits.get(at).map(|&node| node as usize)
    }

    pub fn title(&self, tree: &Tree, row: Option<Row>, cols: usize) -> Option<Line<'static>> {
        let place = row.map_or(0, |row| self.place(tree, row));
        let nth = self.hits.partition_point(|&hit| hit <= place).max(1);

        let sign = match self.what {
            What::Text => "/",
            What::Path => "",
        };

        query_title(
            sign,
            &self.query,
            self.is_typing,
            (nth, self.hits.len()),
            cols,
        )
    }
}

fn text_hits(tree: &Tree, query: &str) -> Vec<u32> {
    let nodes = tree.nodes();
    let mut hits: Vec<u32> = Vec::new();
    let mut count = 0;

    for found in text::matches_in(tree.source(), query) {
        let (start, end) = (index_of(found.start), index_of(found.end));
        count += nodes[count..].partition_point(|node| node.value.start <= start);

        let in_value = count.checked_sub(1).filter(|&node| {
            let node = &nodes[node];

            !node.kind.is_block() && end <= node.value.end
        });

        let in_key = || {
            let later = nodes[count..].iter().take(COMMENTS_MAX);
            let comments = later.take_while(|node| node.kind.is_comment()).count();
            let node = nodes.get(count + comments)?;

            (node.key.start <= start && end <= node.key.end).then_some(count + comments)
        };

        if let Some(node) = in_value.or_else(in_key).map(index_of)
            && hits.last() != Some(&node)
        {
            hits.push(node);
        }
    }

    hits.sort_unstable();
    hits.dedup();

    hits
}

fn index_of(at: usize) -> u32 {
    u32::try_from(at).expect("a file has a size limit")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str, query: &str) -> Vec<String> {
        let tree = Tree::read(source.to_owned()).expect("valid JSON");
        let hits = text_hits(&tree, query);

        hits.iter()
            .map(|&node| {
                let node = node as usize;

                format!("{} {}", tree.path(node), tree.value(node))
            })
            .collect()
    }

    #[test]
    fn keys_values_and_comments_are_found_once() {
        let source = r#"{"ab": /* ab */ "ab ab", "c": [12, 2], // 2
                         "d": {"ab": {}}}"#;

        assert_eq!(
            found(source, "ab"),
            [". /* ab */", ".ab \"ab ab\"", ".d.ab {}"]
        );
        assert_eq!(found(source, "2"), [".c[0] 12", ".c[1] 2", ". // 2"]);

        assert!(found(source, "{").is_empty());
        assert!(found(source, "AB").is_empty());
        assert!(found(source, "").is_empty());
        assert!(found("", "a").is_empty());
    }

    #[test]
    fn next_and_previous_go_around() {
        let tree = Tree::read("[1, 2, 1, [1]] // 1".to_owned()).expect("valid JSON");
        let mut search = Search {
            query: "1".to_owned(),
            ..Search::default()
        };
        search.run(&tree);

        let mut row = Row::start(0);
        let mut go = |is_next: bool| {
            let found = if is_next {
                search.next(&tree, row)
            } else {
                search.previous(&tree, row)
            };
            let node = found.expect("a match");

            search.show(&tree, node);
            row = Row::showing(&tree, node);

            node
        };

        assert_eq!([(); 6].map(|()| go(true)), [1, 3, 5, 6, 1, 3]);
        assert_eq!([(); 4].map(|()| go(false)), [1, 6, 5, 3]);
    }
}
