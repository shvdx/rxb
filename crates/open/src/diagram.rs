use std::io;

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use merman::{
    MermaidConfig, OperationControl, RenderError, Renderer,
    svg::SvgPipeline,
    theme::{Appearance, ThemeCompiler, ThemeError, ThemeSelection},
};
use ratatui::style::Color;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree},
};
use serde_json::json;
use theme::Tints;

const PLAIN_THEME: &str = r#"{
    "schema_version": 2,
    "extends": "studio",
    "form": { "density": "compact", "elevation": "flat" }
}"#;

const HTML_LABEL: &str = "<foreignObject";
const SOURCE_SIZE_MAX: usize = 50_000;
const REASON_LENGTH_MAX: usize = 120;

const ZOOM: f32 = 2.0;
const WIDTH_MAX: f32 = 4800.0;
const HEIGHT_MAX: f32 = 8000.0;
const PIXELS_MAX: f32 = 16_000_000.0;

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

        let size = tree(&svg, Resolvers::default())?.size();

        Ok(Drawing {
            size: (size.width().ceil() as u32, size.height().ceil() as u32),
            svg,
        })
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

fn selection(tints: Tints) -> Result<ThemeSelection, ThemeError> {
    let appearance = if tints.is_light {
        Appearance::Light
    } else {
        Appearance::Dark
    };

    let document = document(tints).unwrap_or_else(|| PLAIN_THEME.to_owned());

    ThemeCompiler::new()
        .compile_json(document.as_bytes(), Some(appearance))
        .map(ThemeSelection::compiled)
}

fn document(tints: Tints) -> Option<String> {
    let canvas = hex(tints.background)?;
    let ink = hex(tints.text)?;
    let border = hex(tints.rule)?;
    let line = hex(tints.muted)?;

    let [green, yellow, blue, magenta] = tints.tab_bands.map(|(color, _)| color);
    let red = tints.conflict_band.0;
    let solid = hexes(&[blue, green, magenta, red, yellow])?;

    let soft = hexes(&[
        tints.select,
        tints.staged_select,
        tints.branch_select,
        tints.conflict_select,
        tints.found,
    ])?;

    let name = if tints.is_light { "light" } else { "dark" };
    let [blue, green, _, red, yellow] = &solid;
    let [.., note] = &soft;

    let solids = solid.join("\",\"");
    let softs = soft.join("\",\"");

    Some(format!(
        r#"{{
            "schema_version": 2,
            "extends": "studio",
            "form": {{ "density": "compact", "elevation": "flat" }},
            "appearances": {{ "{name}": {{
                "seed": {{
                    "canvas": "{canvas}", "surface": "{canvas}", "ink": "{ink}",
                    "accent": "{blue}", "callout": "{note}", "info": "{blue}",
                    "success": "{green}", "warn": "{yellow}", "danger": "{red}"
                }},
                "roles": {{
                    "surface.container": "{canvas}", "stroke.border": "{border}",
                    "stroke.connector": "{line}", "text.muted": "{line}", "text.callout": "{ink}"
                }},
                "data": {{
                    "ink": ["{solids}"],
                    "fill": ["{softs}", "{solids}"],
                    "fill_ink": "auto"
                }}
            }} }}
        }}"#
    ))
}

fn hexes<const COUNT: usize>(colors: &[Color; COUNT]) -> Option<[String; COUNT]> {
    let hexes: Option<Vec<String>> = colors.iter().copied().map(hex).collect();

    hexes?.try_into().ok()
}

fn hex(color: Color) -> Option<String> {
    match color {
        Color::Rgb(red, green, blue) => Some(format!("#{red:02x}{green:02x}{blue:02x}")),
        _ => None,
    }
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

fn tree(svg: &str, resolvers: Resolvers) -> Result<Tree, String> {
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..ImageHrefResolver::default()
        },
        ..resolvers
    };

    Tree::from_str(svg, &Options::default(), &resolvers).map_err(|err| err.to_string())
}

impl Drawing {
    pub fn png(&self, fonts: &FontdbResolver) -> io::Result<Vec<u8>> {
        let resolvers = Resolvers {
            font: fonts,
            ..Resolvers::default()
        };
        let tree = tree(&self.svg, resolvers).map_err(io::Error::other)?;

        let (width, height) = (tree.size().width(), tree.size().height());
        let zoom = ZOOM
            .min(WIDTH_MAX / width)
            .min(HEIGHT_MAX / height)
            .min((PIXELS_MAX / width / height).sqrt());

        let side = |length: f32| ((length * zoom) as u32).max(1);
        let mut pixels = Pixmap::new(side(width), side(height))
            .ok_or_else(|| io::Error::other("this diagram has no size"))?;

        resvg::render(
            &tree,
            Transform::from_scale(zoom, zoom),
            &mut pixels.as_mut(),
        );

        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(
                pixels.data(),
                pixels.width(),
                pixels.height(),
                ExtendedColorType::Rgba8,
            )
            .map_err(io::Error::other)?;

        Ok(out)
    }
}

#[cfg(test)]
mod tests {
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
