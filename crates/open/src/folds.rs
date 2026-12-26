use std::{iter, ops::Range};

use crate::{
    moves::Moves,
    page::{Block, Content},
};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Folds {
    all: Vec<Fold>,
}

#[derive(Debug, Clone, PartialEq)]
struct Fold {
    summary: usize,
    end: usize,

    parent: Option<usize>,
    is_open: bool,
}

impl Folds {
    pub fn new(blocks: &[Block]) -> Folds {
        let mut folds = Folds::default();

        for (summary, block) in blocks.iter().enumerate() {
            if let Content::Summary { end, is_open, .. } = block.content {
                assert!(end > summary);

                folds.all.push(Fold {
                    summary,
                    end,

                    parent: folds.around(summary),
                    is_open,
                });
            }
        }

        folds
    }

    pub fn keep(&mut self, before: &Folds, moves: &Moves) {
        for fold in &before.all {
            let moved = moves.exact(fold.summary);

            if let Some(at) = moved.and_then(|summary| self.fold_of(summary)) {
                self.all[at].is_open = fold.is_open;
            }
        }
    }

    fn around(&self, block: usize) -> Option<usize> {
        let before = self.all.partition_point(|fold| fold.summary < block);
        let mut nearest = before.checked_sub(1);

        while let Some(at) = nearest.filter(|&at| self.all[at].end <= block) {
            nearest = self.all[at].parent;
        }

        nearest
    }

    fn all_around(&self, block: usize) -> impl Iterator<Item = usize> {
        let mut nearest = self.around(block);

        iter::from_fn(move || {
            let at = nearest?;
            nearest = self.all[at].parent;

            Some(at)
        })
    }

    pub fn has_closed(&self) -> bool {
        self.all.iter().any(|fold| !fold.is_open)
    }

    pub fn is_hidden(&self, block: usize) -> bool {
        self.all_around(block).any(|at| !self.all[at].is_open)
    }

    pub fn next_shown(&self, block: usize) -> usize {
        match self.fold_of(block) {
            Some(at) if !self.all[at].is_open => self.all[at].end,
            _ => block + 1,
        }
    }

    pub fn is_open(&self, summary: usize) -> bool {
        self.fold_of(summary).is_some_and(|at| self.all[at].is_open)
    }

    fn fold_of(&self, summary: usize) -> Option<usize> {
        self.all
            .binary_search_by_key(&summary, |fold| fold.summary)
            .ok()
    }

    pub fn toggle(&mut self, summary: usize) -> Option<Range<usize>> {
        let at = self.fold_of(summary)?;
        let fold = &mut self.all[at];
        fold.is_open = !fold.is_open;

        Some(summary..fold.end)
    }

    pub fn open_around(&mut self, block: usize) {
        let around: Vec<usize> = self.all_around(block).collect();

        for at in around {
            self.all[at].is_open = true;
        }
    }

    pub fn all_open(&self) -> Folds {
        let mut folds = self.clone();
        folds.all.iter_mut().for_each(|fold| fold.is_open = true);

        folds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::blocks;

    const NESTED: &str = "a\n\n<details><summary>b</summary>\n\nc\n\n<details open>\
                          <summary>d</summary>\n\ne\n\n</details>\n\nf\n\n</details>\n\ng";

    fn shown(folds: &Folds, count: usize) -> Vec<usize> {
        let blocks = iter::successors(Some(0), |&block| Some(folds.next_shown(block)));
        let shown: Vec<usize> = blocks.take_while(|&block| block < count).collect();

        let visible = (0..count).filter(|&block| !folds.is_hidden(block));
        assert_eq!(shown, visible.collect::<Vec<_>>());

        shown
    }

    #[test]
    fn a_closed_section_hides_what_is_in_it() {
        let blocks = blocks(NESTED);
        let count = blocks.len();
        let mut folds = Folds::new(&blocks);
        assert_eq!(count, 7);

        assert_eq!(shown(&folds, count), [0, 1, 6]);
        assert!(folds.has_closed());

        assert_eq!(folds.toggle(1), Some(1..6));
        assert_eq!(shown(&folds, count), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(folds.toggle(3), Some(3..5));
        assert_eq!(shown(&folds, count), [0, 1, 2, 3, 5, 6]);

        assert_eq!(folds.toggle(2), None);
    }

    #[test]
    fn a_block_is_reached_by_opening_only_what_is_around_it() {
        let blocks = blocks(NESTED);
        let mut folds = Folds::new(&blocks);

        folds.open_around(1);
        assert_eq!(folds, Folds::new(&blocks));

        folds.toggle(3);
        folds.open_around(3);
        assert!(folds.is_open(1));
        assert!(!folds.is_open(3));

        folds.open_around(4);
        assert!(!folds.has_closed());
        assert_eq!(folds, Folds::new(&blocks).all_open());
    }
}
