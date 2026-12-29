use std::rc::Rc;

use open::Markdown;
use ratatui::text::Line;
use theme::Tints;

pub struct Drawn {
    pub source: String,
    pub cols: usize,
    tints: Tints,

    pub markdown: Markdown,
    pub lines: Vec<Line<'static>>,
}

impl Drawn {
    pub fn of(source: &str, cols: usize, kept: Option<Rc<Drawn>>) -> Rc<Drawn> {
        let cols = cols.max(1);
        let tints = theme::tints();

        let is_same = |drawn: &Rc<Drawn>| {
            drawn.source == source && drawn.cols == cols && drawn.tints == tints
        };

        if let Some(drawn) = kept.filter(is_same) {
            return drawn;
        }

        let markdown = Markdown::new(source, cols);

        Rc::new(Drawn {
            source: source.to_owned(),
            cols,
            tints,

            lines: markdown.lines(),
            markdown,
        })
    }
}
