use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use theme::Tints;

use crate::{
    diagram::{Drawing, Pen},
    img::{
        decode::{Decoder, Origin, Sendable, fetched},
        picture::Source,
    },
    markdown::code,
    page::{Block, Content},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Color(usize),
    Measure(usize, Arc<Source>),
    Fetch(usize, Arc<Source>),
    Draw(usize, Tints),
    Decode(u32, Origin),
}

pub enum Done {
    Colored,
    Measured,
    Fetched,
    Drawn(Result<Drawing, String>),
    Decoded(Option<Sendable>),
}

pub struct Loader {
    blocks: Arc<Vec<Block>>,
    decoder: Decoder,
    pen: Mutex<Option<Arc<Pen>>>,
}

impl Loader {
    pub fn new(blocks: Arc<Vec<Block>>, folder: &Path) -> Loader {
        Loader {
            blocks,
            decoder: Decoder::new(folder),
            pen: Mutex::new(None),
        }
    }

    pub fn run(&self, job: &Job) -> Done {
        match job {
            Job::Color(block) => {
                self.color(*block);
                Done::Colored
            }
            Job::Measure(_, source) => {
                source.found.get_or_init(|| self.decoder.measured(source));
                Done::Measured
            }
            Job::Fetch(_, source) => {
                source.found.get_or_init(|| fetched(source));
                Done::Fetched
            }
            Job::Draw(block, tints) => Done::Drawn(self.drawn(*block, *tints)),
            Job::Decode(_, origin) => Done::Decoded(self.decoder.sendable(origin).ok()),
        }
    }

    fn color(&self, block: usize) {
        if let Content::Code(code) = &self.blocks[block].content {
            code.colored
                .get_or_init(|| code::painted(&code.language, &code.source));
        }
    }

    fn drawn(&self, block: usize, tints: Tints) -> Result<Drawing, String> {
        let Content::Diagram(source) = &self.blocks[block].content else {
            unreachable!("only diagrams are drawn");
        };

        self.pen(tints).draw(source)
    }

    fn pen(&self, tints: Tints) -> Arc<Pen> {
        let mut pen = self.pen.lock().unwrap_or_else(PoisonError::into_inner);

        match &*pen {
            Some(pen) if pen.tints == tints => Arc::clone(pen),
            _ => Arc::clone(pen.insert(Arc::new(Pen::new(tints)))),
        }
    }
}
