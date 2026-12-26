use std::io;

use merman::{MermaidConfig, OperationControl, RenderError, Renderer, svg::SvgPipeline};
use resvg::usvg::{FontdbResolver, Resolvers};
use serde_json::json;
use theme::Tints;

mod colors;
pub mod layout;

use crate::{
    diagram::colors::selection,
    img::{
        album::SENT_PIXELS_MAX,
        picture::PIXELS_PER_PX,
        svg::{drawn, parsed, png, tree, whole_size},
    },
};

const HTML_LABEL: &str = "<foreignObject";
const SOURCE_SIZE_MAX: usize = 50_000;
const REASON_LENGTH_MAX: usize = 120;

const WIDTH_MAX: f32 = 4800.0;
const HEIGHT_MAX: f32 = 8000.0;
const PIXELS_MAX: f32 = SENT_PIXELS_MAX as f32 / 4.0;

pub struct Pen {
    pub tints: Tints,
    renderer: Result<Renderer, String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Drawing {
    pub svg: String,
    pub size: (u32, u32),
}

impl Pen {
    pub fn new(tints: Tints) -> Pen {
        let renderer = selection(tints)
            .map_err(|err| err.to_string())
            .and_then(|theme| {
                Renderer::builder()
                    .with_native_theme(theme)
                    .with_site_config(spacing())
                    .build()
                    .map_err(|err| err.to_string())
            });

        Pen { tints, renderer }
    }

    pub fn draw(&self, source: &str) -> Result<Drawing, String> {
        if source.len() > SOURCE_SIZE_MAX {
            let kilobytes = SOURCE_SIZE_MAX / 1000;
            return Err(format!("its source is larger than {kilobytes} KB"));
        }

        let renderer = self.renderer.as_ref()?;
        let svg = svg(renderer, source).map_err(|err| reason(&err, source))?;

        let size = parsed(&svg)
            .and_then(|document| tree(&document, Resolvers::default()))
            .map(|tree| whole_size(&tree))
            .map_err(|err| err.to_string())?;

        Ok(Drawing { svg, size })
    }
}

fn spacing() -> MermaidConfig {
    MermaidConfig::from_value(json!({
        "sequence": {
            "wrap": true,
            "width": 170,
            "height": 36,
            "actorMargin": 30,

            "messageMargin": 22,
            "noteMargin": 8,
            "boxMargin": 8,
            "boxTextMargin": 5,

            "diagramMarginX": 10,
            "diagramMarginY": 6,
        }
    }))
}

fn svg(renderer: &Renderer, source: &str) -> Result<String, RenderError> {
    let drawn = renderer.render_svg(source)?;

    if !drawn.svg().contains(HTML_LABEL) {
        return Ok(drawn.svg().to_owned());
    }

    let mut request = renderer.default_svg_request();
    request.pipeline = Some(SvgPipeline::resvg_safe());

    let drawn = renderer.render_svg_with(source, request, OperationControl::new())?;

    Ok(drawn.svg().to_owned())
}

fn reason(err: &RenderError, source: &str) -> String {
    let RenderError::Parse(diagnostic) = err else {
        return err.to_string();
    };

    let text = diagnostic.to_string();
    let text = text.split_once("): ").map_or(&*text, |(_, reason)| reason);
    let text = match text.split_once("; expected ") {
        Some((found, _)) if text.len() > REASON_LENGTH_MAX => found,
        _ => text,
    };

    let span = diagnostic.terminal_diagnostic_details().span;
    let before = span.and_then(|span| source.get(..span.start));

    match before {
        Some(before) => format!("line {}: {text}", before.matches('\n').count() + 1),
        None => text.to_owned(),
    }
}

impl Drawing {
    pub fn png(&self, fonts: &FontdbResolver) -> io::Result<Vec<u8>> {
        let resolvers = Resolvers {
            font: fonts,
            ..Resolvers::default()
        };
        let tree = tree(&parsed(&self.svg)?, resolvers)?;

        let (width, height) = (tree.size().width(), tree.size().height());
        let zoom = (PIXELS_PER_PX as f32)
            .min(WIDTH_MAX / width)
            .min(HEIGHT_MAX / height)
            .min((PIXELS_MAX / width / height).sqrt());

        png(drawn(&tree, zoom)?)
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;

    use super::*;

    fn colored() -> Tints {
        let gray = |level| Color::Rgb(level, level, level);
        let solid = (Color::Rgb(0x9c, 0xc1, 0xff), Color::Reset);

        Tints {
            background: gray(0x10),
            text: gray(0xff),
            muted: gray(0x9f),
            rule: gray(0x6f),

            conflict_band: solid,
            tab_bands: [solid; 4],
            ..theme::tints()
        }
    }

    #[test]
    fn diagrams_have_the_colors_of_the_terminal() {
        let source = "pie title Pets\n\"Dogs\": 3\n\"Cats\": 1";

        let svg = Pen::new(colored()).draw(source).expect("a diagram").svg;
        assert!(svg.contains("#9cc1ff") || svg.contains("#9CC1FF"));
        assert!(svg.contains("#101010"));

        let plain = Pen::new(theme::tints()).draw(source);
        assert!(plain.is_ok());
    }

    #[test]
    fn broken_diagrams_say_what_is_wrong() {
        let pen = Pen::new(colored());
        let reason = |source: &str| pen.draw(source).err().unwrap_or_default();

        assert_eq!(reason("hello"), "no Mermaid diagram detected");
        assert_eq!(
            reason("sequenceDiagram\n A->>B hi"),
            "line 2: unexpected end of input; expected text"
        );
        assert_eq!(
            reason("sequenceDiagram\n A->>B: hi\n loop x"),
            "line 3: unexpected end of input"
        );
        assert_eq!(reason("pie\n x y"), "unexpected pie statement: x y");
        assert_eq!(
            reason(&"a".repeat(50_001)),
            "its source is larger than 50 KB"
        );
    }

    #[test]
    fn html_labels_become_text() {
        let source = "%%{init: {'flowchart': {'htmlLabels': true}}}%%\nflowchart LR\n A[Hello]";
        let svg = Pen::new(colored()).draw(source).expect("a diagram").svg;

        assert!(!svg.contains(HTML_LABEL));
        assert!(svg.contains("Hello"));
    }

    #[test]
    fn sequence_diagrams_are_dense_unless_they_ask_for_room() {
        let pen = Pen::new(colored());
        let message = "a message with many words that goes on and on and on";
        let steps = format!("sequenceDiagram\nA->>B: {message}");
        let size = |source: &str| pen.draw(source).expect("a diagram").size;

        let dense = size(&steps);
        let roomy = size(&format!(
            "%%{{init: {{'sequence': {{'wrap': false, 'height': 200}}}}}}%%\n{steps}"
        ));

        assert!(dense.0 < 500);
        assert!(roomy.0 > dense.0);
        assert!(roomy.1 > dense.1);
    }

    #[test]
    fn a_drawing_is_a_picture_twice_its_size() {
        let drawing = Pen::new(colored())
            .draw("flowchart LR\n A --> B")
            .expect("a diagram");
        let png = drawing.png(&FontdbResolver::system()).expect("a picture");

        let picture = image::load_from_memory(&png).expect("a picture");
        let (width, height) = drawing.size;

        assert!(picture.width().abs_diff(width * 2) <= 2);
        assert!(picture.height().abs_diff(height * 2) <= 2);
    }
}
