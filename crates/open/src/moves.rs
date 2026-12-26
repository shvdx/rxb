use crate::page::{Block, Content};

pub struct Moves {
    start: usize,
    end: usize,

    old_count: usize,
    new_count: usize,
}

impl Moves {
    pub fn between(old: &[Block], new: &[Block]) -> Moves {
        let pairs = old.iter().zip(new);
        let start = pairs.take_while(|(old, new)| is_same(old, new)).count();

        let pairs = old[start..].iter().rev().zip(new[start..].iter().rev());
        let end = pairs.take_while(|(old, new)| is_same(old, new)).count();

        Moves {
            start,
            end,

            old_count: old.len(),
            new_count: new.len(),
        }
    }

    pub fn exact(&self, block: usize) -> Option<usize> {
        if block >= self.old_count {
            None
        } else if block < self.start {
            Some(block)
        } else if block >= self.old_count - self.end {
            Some(block + self.new_count - self.old_count)
        } else {
            None
        }
    }

    pub fn nearest(&self, block: usize) -> usize {
        let last = self.new_count.saturating_sub(1);

        self.exact(block)
            .unwrap_or(block.min(self.new_count - self.end))
            .min(last)
    }
}

fn is_same(old: &Block, new: &Block) -> bool {
    match (&old.content, &new.content) {
        (Content::Summary { text: old, .. }, Content::Summary { text: new, .. }) => old == new,
        (old, new) => old == new,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::blocks;

    #[test]
    fn blocks_are_found_again_after_an_edit() {
        let old = blocks("a\n\nb\n\nc\n\nd");
        let moves = |source: &str| Moves::between(&old, &blocks(source));
        let exact = |source: &str| {
            let moves = moves(source);
            [0, 1, 2, 3].map(|block| moves.exact(block))
        };

        assert_eq!(exact("a\n\nb\n\nc\n\nd"), [0, 1, 2, 3].map(Some));
        assert_eq!(exact("x\n\na\n\nb\n\nc\n\nd"), [1, 2, 3, 4].map(Some));
        assert_eq!(exact("a\n\nd"), [Some(0), None, None, Some(1)]);
        assert_eq!(exact("a\n\nx\n\ny\n\nd"), [Some(0), None, None, Some(3)]);
        assert_eq!(exact(""), [None; 4]);

        assert_eq!(moves("a\n\nx\n\ny\n\nd").nearest(2), 2);
        assert_eq!(moves("a\n\nd").nearest(2), 1);
        assert_eq!(moves("").nearest(3), 0);
        assert_eq!(Moves::between(&[], &old).nearest(0), 0);
    }

    #[test]
    fn a_section_is_the_same_when_its_text_grows() {
        let old = blocks("<details><summary>a</summary>\n\nb\n\n</details>\n\nc");
        let new = blocks("<details><summary>a</summary>\n\nb\n\nx\n\n</details>\n\nc");
        let moves = Moves::between(&old, &new);

        assert_eq!(
            [0, 1, 2].map(|block| moves.exact(block)),
            [0, 1, 3].map(Some)
        );
    }
}
