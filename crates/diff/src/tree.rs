#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub depth: usize,
    pub name: String,
    pub file: Option<usize>,
}

#[derive(Debug, Default)]
struct Node {
    name: String,
    file: Option<usize>,
    children: Vec<Node>,
}

pub fn entries<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<Entry> {
    let mut root = Node::default();

    for (file, path) in paths.into_iter().enumerate() {
        insert(&mut root, path, file);
    }

    flatten(root)
}

fn insert(root: &mut Node, path: &str, file: usize) {
    let mut node = root;
    let mut rest = path;

    while let Some((dir, tail)) = rest.split_once('/') {
        let at = match node
            .children
            .iter()
            .position(|child| child.file.is_none() && child.name == dir)
        {
            Some(at) => at,
            None => {
                node.children.push(Node {
                    name: dir.to_owned(),
                    ..Node::default()
                });

                node.children.len() - 1
            }
        };

        node = &mut node.children[at];
        rest = tail;
    }

    node.children.push(Node {
        name: rest.to_owned(),
        file: Some(file),
        children: Vec::new(),
    });
}

fn flatten(root: Node) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack: Vec<(Node, usize)> = root
        .children
        .into_iter()
        .rev()
        .map(|node| (node, 0))
        .collect();

    while let Some((mut node, depth)) = stack.pop() {
        while node.file.is_none() && node.children.len() == 1 && node.children[0].file.is_none() {
            let child = node.children.pop().expect("one child");

            node.name = format!("{}/{}", node.name, child.name);
            node.children = child.children;
        }

        out.push(Entry {
            depth,
            name: node.name,
            file: node.file,
        });
        stack.extend(
            node.children
                .into_iter()
                .rev()
                .map(|child| (child, depth + 1)),
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(entries: &[Entry]) -> Vec<(usize, &str, Option<usize>)> {
        entries
            .iter()
            .map(|e| (e.depth, e.name.as_str(), e.file))
            .collect()
    }

    #[test]
    fn single_child_folders_merge_into_one_row() {
        let entries = entries(["x/y/a/b/c/d/test.txt", "x/y/a/dump.txt"]);

        assert_eq!(
            shape(&entries),
            [
                (0, "x/y/a", None),
                (1, "b/c/d", None),
                (2, "test.txt", Some(0)),
                (1, "dump.txt", Some(1)),
            ]
        );
    }

    #[test]
    fn folder_holding_one_file_is_not_merged_with_it() {
        let entries = entries(["README.md", "docs/guide.md", "src/a.rs", "src/b.rs"]);

        assert_eq!(
            shape(&entries),
            [
                (0, "README.md", Some(0)),
                (0, "docs", None),
                (1, "guide.md", Some(1)),
                (0, "src", None),
                (1, "a.rs", Some(2)),
                (1, "b.rs", Some(3)),
            ]
        );
    }
}
