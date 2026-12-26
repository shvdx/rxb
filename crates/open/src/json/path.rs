use crate::json::tree::{Kind, Tree, unquoted};

const NO_END: &str = "a ] is missing";
const BAD_STEP: &str = "[ ] takes a number, a key in double quotes or nothing";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Nth(i64),
    Each,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Path {
    steps: Vec<Step>,
    pub last_at: usize,
}

impl Path {
    pub fn read(text: &str) -> Result<Path, &'static str> {
        let mut steps = Vec::new();
        let mut last_at = 0;
        let mut at = 0;

        while at < text.len() {
            let has_dot = text[at..].starts_with('.');
            let start = at + usize::from(has_dot);
            let rest = &text[start..];

            let is_whole = rest.is_empty() && steps.is_empty();

            if is_whole {
                break;
            }

            let (step, length) = if let Some(inside) = rest.strip_prefix('[') {
                let (step, length) = in_brackets(inside)?;

                (step, "[".len() + length)
            } else if rest.starts_with('"') {
                let length = quoted_length(rest)?;

                (Step::Key(unquoted(&rest[..length]).into_owned()), length)
            } else {
                let length = rest.find(['.', '[', '?']).unwrap_or(rest.len());

                (Step::Key(rest[..length].to_owned()), length)
            };

            steps.push(step);
            last_at = at;

            at = start + length;
            at += usize::from(text[at..].starts_with('?'));
        }

        Ok(Path { steps, last_at })
    }

    pub fn nodes(&self, tree: &Tree) -> Vec<u32> {
        let nodes = blocks_at(tree, &self.steps).into_iter();

        nodes
            .flat_map(|node| match node {
                Some(node) => vec![node],
                None => tree.children(None).collect(),
            })
            .map(index_of)
            .collect()
    }

    pub fn nodes_starting(&self, tree: &Tree) -> Vec<u32> {
        let Some((Step::Key(start), before)) = self.steps.split_last() else {
            return Vec::new();
        };

        let start = start.to_lowercase();
        let blocks = blocks_at(tree, before);

        keyed(tree, &blocks, |key| key.to_lowercase().starts_with(&start))
    }
}

fn blocks_at(tree: &Tree, steps: &[Step]) -> Vec<Option<usize>> {
    let mut blocks = if tree.has_one_root() {
        tree.children(None).map(Some).collect()
    } else {
        vec![None]
    };

    for step in steps {
        blocks = match step {
            Step::Key(wanted) => {
                let nodes = keyed(tree, &blocks, |key| key == wanted);

                nodes.into_iter().map(|node| Some(node as usize)).collect()
            }
            Step::Nth(nth) => blocks
                .into_iter()
                .filter_map(|block| nth_of(tree, block, *nth).map(Some))
                .collect(),
            Step::Each => blocks
                .into_iter()
                .flat_map(|block| tree.children(block))
                .map(Some)
                .collect(),
        };
    }

    blocks
}

fn keyed(tree: &Tree, blocks: &[Option<usize>], is_wanted: impl Fn(&str) -> bool) -> Vec<u32> {
    let mut out = Vec::new();

    for &block in blocks {
        let objects: Vec<usize> = match block {
            Some(block) => vec![block],
            None => tree.children(None).collect(),
        };

        for object in objects {
            let keys = tree.children(Some(object));
            let found = keys.filter(|&node| {
                let key = tree.key(node);

                !key.is_empty() && is_wanted(&unquoted(key))
            });

            out.extend(found.map(index_of));
        }
    }

    out
}

fn nth_of(tree: &Tree, block: Option<usize>, nth: i64) -> Option<usize> {
    if block.is_some_and(|block| tree.nodes()[block].kind != Kind::Array) {
        return None;
    }

    let count = tree.count(block);
    let nth = if nth < 0 { i64::from(count) + nth } else { nth };

    tree.children(block).nth(usize::try_from(nth).ok()?)
}

fn in_brackets(inside: &str) -> Result<(Step, usize), &'static str> {
    if inside.starts_with('"') {
        let length = quoted_length(inside)?;
        let key = unquoted(&inside[..length]).into_owned();

        return if inside[length..].starts_with(']') {
            Ok((Step::Key(key), length + "]".len()))
        } else {
            Err(NO_END)
        };
    }

    let length = inside.find(']').ok_or(NO_END)?;

    let step = match inside[..length].trim() {
        "" => Step::Each,
        number => Step::Nth(number.parse().map_err(|_| BAD_STEP)?),
    };

    Ok((step, length + "]".len()))
}

fn quoted_length(text: &str) -> Result<usize, &'static str> {
    let mut is_escaped = false;

    for (at, byte) in text.bytes().enumerate().skip(1) {
        match byte {
            _ if is_escaped => is_escaped = false,
            b'\\' => is_escaped = true,
            b'"' => return Ok(at + 1),
            _ => {}
        }
    }

    Err("a closing quote is missing")
}

fn index_of(at: usize) -> u32 {
    u32::try_from(at).expect("a file has a size limit")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"{"items": [{"name": "a", "id": 1}, {"name": "b"}, 3],
                             "x-y": {"é \"": null}, "Item": {}}"#;

    fn found(source: &str, path: &str) -> Vec<String> {
        let tree = Tree::read(source.to_owned()).expect("valid JSON");
        let path = Path::read(path).expect("a path");

        let nodes = path.nodes(&tree).into_iter();
        nodes.map(|node| tree.path(node as usize)).collect()
    }

    #[test]
    fn every_shown_path_leads_back_to_its_value() {
        for source in [SOURCE, "{\"a\": 1}\n[2]", "[[1, [2]], {}]", "1"] {
            let tree = Tree::read(source.to_owned()).expect("valid JSON");

            for node in 0..tree.nodes().len() {
                let path = tree.path(node);
                assert_eq!(found(source, &path), [path.as_str()]);
            }
        }
    }

    #[test]
    fn brackets_take_each_a_number_or_a_key() {
        assert_eq!(
            found(SOURCE, ".items[].name"),
            [".items[0].name", ".items[1].name"]
        );
        assert_eq!(found(SOURCE, ".items[-1]"), [".items[2]"]);
        assert_eq!(found(SOURCE, "items[0]?.id"), [".items[0].id"]);
        assert_eq!(found(SOURCE, ".\"x-y\"[]").len(), 1);
        assert_eq!(found(SOURCE, ".x-y"), [r#".["x-y"]"#]);
        assert_eq!(found(SOURCE, ".[]").len(), 3);

        for nothing in [
            ".items[3]",
            ".items[-4]",
            ".x-y[0]",
            ".items.name",
            ".a",
            "..",
        ] {
            assert!(found(SOURCE, nothing).is_empty(), "{nothing}");
        }

        let lines = "{\"id\": 1}\n{\"id\": 2}";
        assert_eq!(found(lines, ".id"), [".[0].id", ".[1].id"]);
        assert_eq!(found(lines, ".[].id"), [".[0].id", ".[1].id"]);
        assert_eq!(found(lines, "."), [".[0]", ".[1]"]);
    }

    #[test]
    fn a_started_key_finds_what_begins_like_it() {
        let tree = Tree::read(SOURCE.to_owned()).expect("valid JSON");
        let starting = |path: &str| {
            let path = Path::read(path).expect("a path");
            let nodes = path.nodes_starting(&tree).into_iter();

            nodes
                .map(|node| tree.path(node as usize))
                .collect::<Vec<_>>()
        };

        assert_eq!(starting(".it"), [".items", ".Item"]);
        assert_eq!(starting(".items[0]."), [".items[0].name", ".items[0].id"]);
        assert!(starting(".items[0]").is_empty());
        assert_eq!(Path::read(".items[].na").expect("a path").last_at, 8);
    }

    #[test]
    fn a_wrong_path_says_why() {
        assert_eq!(Path::read(".a["), Err(NO_END));
        assert_eq!(Path::read(".a[\"b\""), Err(NO_END));
        assert_eq!(Path::read(".a[\"b]"), Err("a closing quote is missing"));
        assert_eq!(Path::read(".a[b]"), Err(BAD_STEP));
        assert_eq!(Path::read(".a[1:2]"), Err(BAD_STEP));
    }
}
