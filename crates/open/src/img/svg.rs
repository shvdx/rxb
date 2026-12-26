use std::{
    collections::HashMap,
    io::{self, ErrorKind},
    sync::atomic::{AtomicU64, Ordering},
};

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{
        FontdbResolver, ImageHrefResolver, Options, Resolvers, Tree,
        roxmltree::{Document, Node, NodeId, ParsingOptions},
    },
};

use crate::img::picture::{PIXELS_PER_PX, Width};

const SOURCE_SIZE_MAX: usize = 8 * 1024 * 1024;
const NESTING_MAX: usize = 100;

const WORK_MAX: u64 = 200_000;
const FILTER_WORK: u64 = 1000;
const BYTES_PER_WORK: usize = 64;
const RULES_PER_WORK: u64 = 100;

const SIDE_MAX: f32 = 2400.0;

pub fn is_svg(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);

    bytes.trim_ascii_start().starts_with(b"<")
}

pub fn size_of(bytes: &[u8]) -> io::Result<(u32, u32)> {
    opened(bytes, Resolvers::default()).map(|tree| whole_size(&tree))
}

pub fn whole_size(tree: &Tree) -> (u32, u32) {
    let size = tree.size();

    (size.width().ceil() as u32, size.height().ceil() as u32)
}

pub fn png_of(bytes: &[u8], wish: Option<Width>, fonts: &FontdbResolver) -> io::Result<Vec<u8>> {
    let resolvers = Resolvers {
        font: fonts,
        ..Resolvers::default()
    };
    let tree = opened(bytes, resolvers)?;

    let wished = wish.map_or(1.0, |wish| wish.zoom(whole_size(&tree)));
    let longer_side = tree.size().width().max(tree.size().height());
    let zoom = (PIXELS_PER_PX as f32 * wished.max(1.0)).min(SIDE_MAX / longer_side);

    let pixels = drawn(&tree, zoom)?;

    if pixels.data().iter().all(|&byte| byte == 0) {
        return Err(io::Error::other("this picture is empty"));
    }

    png(pixels)
}

fn opened(bytes: &[u8], resolvers: Resolvers) -> io::Result<Tree> {
    if bytes.len() > SOURCE_SIZE_MAX {
        let megabytes = SOURCE_SIZE_MAX / 1024 / 1024;
        return Err(refused(format!("larger than {megabytes} MB")));
    }

    let text = str::from_utf8(bytes).map_err(io::Error::other)?;
    let document = parsed(text)?;

    if work_of(&document).is_none_or(|work| work > WORK_MAX) {
        return Err(refused("too complex to draw".to_owned()));
    }

    tree(&document, resolvers)
}

fn refused(reason: String) -> io::Error {
    io::Error::new(ErrorKind::FileTooLarge, reason)
}

pub fn parsed(text: &str) -> io::Result<Document<'_>> {
    let options = ParsingOptions {
        allow_dtd: true,
        nodes_limit: WORK_MAX as u32,
        ..ParsingOptions::default()
    };

    Document::parse_with_options(text, options).map_err(io::Error::other)
}

pub fn tree(document: &Document, resolvers: Resolvers) -> io::Result<Tree> {
    let inner = ImageHrefResolver::default_data_resolver();
    let inner_work = AtomicU64::new(0);

    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            resolve_data: Box::new(move |kind, data, options, resolvers| {
                let work = work_of(&parsed(str::from_utf8(&data).ok()?).ok()?)?;
                let before = inner_work.fetch_add(work.min(WORK_MAX), Ordering::Relaxed);

                if before.saturating_add(work) > WORK_MAX {
                    return None;
                }

                inner(kind, data, options, resolvers)
            }),
        },
        ..resolvers
    };

    Tree::from_xmltree(document, &Options::default(), &resolvers).map_err(io::Error::other)
}

pub fn drawn(tree: &Tree, zoom: f32) -> io::Result<Pixmap> {
    let side = |length: f32| ((length * zoom) as u32).max(1);
    let (width, height) = (side(tree.size().width()), side(tree.size().height()));

    let mut pixels =
        Pixmap::new(width, height).ok_or_else(|| io::Error::other("this picture has no size"))?;
    let zoomed = Transform::from_scale(zoom, zoom);
    resvg::render(tree, zoomed, &mut pixels.as_mut());

    Ok(pixels)
}

pub fn png(pixels: Pixmap) -> io::Result<Vec<u8>> {
    let (width, height) = (pixels.width(), pixels.height());
    let mut out = Vec::new();

    PngEncoder::new(&mut out)
        .write_image(
            &pixels.take_demultiplied(),
            width,
            height,
            ExtendedColorType::Rgba8,
        )
        .map_err(io::Error::other)?;

    Ok(out)
}

struct Weights<'a, 'input> {
    by_id: HashMap<&'a str, Node<'a, 'input>>,
    known: HashMap<NodeId, Weight>,
}

#[derive(Clone, Copy)]
struct Weight {
    work: u64,
    nesting: usize,
}

fn work_of(document: &Document) -> Option<u64> {
    let elements = || document.descendants().filter(Node::is_element);
    let named = |name| elements().filter(move |node| node.tag_name().name() == name);

    let mut weights = Weights {
        by_id: elements()
            .filter_map(|node| Some((node.attribute("id")?, node)))
            .collect(),
        known: HashMap::new(),
    };
    let mut work = weights.of(document.root_element(), NESTING_MAX)?.work;

    let count = elements().count() as u64;
    let points: usize = elements().map(|node| points_in(&node)).sum();

    for marker in named("marker") {
        let marker = weights.of(marker, NESTING_MAX)?.work;
        work = work.saturating_add(marker.saturating_mul(points as u64));
    }

    let styles = named("style").flat_map(|node| node.children());

    for style in styles.filter_map(|node| node.text()) {
        let rules = style.matches('{').count() as u64;
        work = work.saturating_add(rules * count / RULES_PER_WORK);

        for target in links_in(style) {
            let target = weights.of_id(target, NESTING_MAX)?.work;
            work = work.saturating_add(target.saturating_mul(count));
        }
    }

    Some(work)
}

fn points_in(node: &Node) -> usize {
    let shape = node.attribute("d").or_else(|| node.attribute("points"));
    let numbers = shape.unwrap_or_default().split([' ', ',']);

    numbers.count() / 2
}

impl<'a> Weights<'a, '_> {
    fn of(&mut self, node: Node<'a, '_>, room: usize) -> Option<Weight> {
        if let Some(&weight) = self.known.get(&node.id()) {
            return (weight.nesting <= room).then_some(weight);
        }

        let room = room.checked_sub(1)?;
        let mut inner = Weight {
            work: own_work(&node),
            nesting: 0,
        };

        for child in node.children().filter(Node::is_element) {
            inner.add(self.of(child, room)?);
        }

        for attribute in node.attributes() {
            let value = attribute.value();
            let is_target = attribute.name() == "href" && node.tag_name().name() != "a";
            let target = value.strip_prefix('#').filter(|_| is_target);

            for target in target.into_iter().chain(links_in(value)) {
                inner.add(self.of_id(target, room)?);
            }
        }

        let weight = Weight {
            nesting: inner.nesting + 1,
            ..inner
        };
        self.known.insert(node.id(), weight);

        Some(weight)
    }

    fn of_id(&mut self, id: &str, room: usize) -> Option<Weight> {
        match self.by_id.get(id) {
            Some(&node) => self.of(node, room),
            None => Some(Weight {
                work: 0,
                nesting: 0,
            }),
        }
    }
}

impl Weight {
    fn add(&mut self, inner: Weight) {
        self.work = self.work.saturating_add(inner.work);
        self.nesting = self.nesting.max(inner.nesting);
    }
}

fn own_work(node: &Node) -> u64 {
    let name = node.tag_name().name();
    let texts = node.children().filter(|child| child.is_text());

    let letters: usize = match name {
        "style" => 0,
        _ => texts.filter_map(|text| text.text()).map(str::len).sum(),
    };
    let written: usize = node.attributes().map(|written| written.value().len()).sum();
    let filter = if name == "filter" { FILTER_WORK } else { 0 };

    1 + filter + (letters + written / BYTES_PER_WORK) as u64
}

fn links_in(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|link| {
        let link = link
            .trim_start_matches([' ', '\'', '"'])
            .strip_prefix('#')?;

        link.split([' ', '\'', '"', ')']).next()
    })
}

#[cfg(test)]
mod tests {
    use text::base64;

    use super::*;

    const SQUARE: &str = "<rect width='9' height='9' fill='red'/>";

    fn svg(inner: &str) -> Vec<u8> {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
             width='90' height='20'>{inner}</svg>"
        )
        .into_bytes()
    }

    fn as_data(source: &str) -> String {
        format!("data:image/svg+xml;base64,{}", base64(source.as_bytes()))
    }

    fn colors(inner: &str) -> Vec<[u8; 4]> {
        let png = png_of(&svg(inner), None, &FontdbResolver::system()).expect("a picture");
        let picture = image::load_from_memory(&png).expect("a picture");
        let mut colors: Vec<[u8; 4]> = picture.to_rgba8().pixels().map(|pixel| pixel.0).collect();

        colors.sort_unstable();
        colors.dedup();
        colors
    }

    #[test]
    fn svg_is_known_by_its_start() {
        assert!(is_svg(b"\n<?xml version='1.0'?>\n<svg>"));
        assert!(is_svg(b"\xef\xbb\xbf<svg>"));
        assert!(!is_svg(b"\x89PNG<svg"));
    }

    #[test]
    fn it_is_drawn_twice_its_size_or_larger_if_that_is_asked_for() {
        let fonts = FontdbResolver::system();
        let bytes = svg(SQUARE);
        let drawn = |wish| {
            let png = png_of(&bytes, wish, &fonts).expect("a picture");
            let picture = image::load_from_memory(&png).expect("a picture");

            (picture.width(), picture.height())
        };

        assert_eq!(size_of(&bytes).expect("a size"), (90, 20));
        assert_eq!(drawn(None), (180, 40));
        assert_eq!(drawn(Some(Width::Pixels(8))), (180, 40));
        assert_eq!(drawn(Some(Width::Pixels(360))), (720, 160));
        assert_eq!(drawn(Some(Width::Pixels(99_999))), (2400, 533));
    }

    #[test]
    fn colors_that_let_the_background_through_keep_their_strength() {
        let half = colors("<rect width='90' height='20' fill='red' fill-opacity='.5'/>");

        assert_eq!(half, [[255, 0, 0, 128]]);
    }

    #[test]
    fn a_picture_inside_is_drawn_but_nothing_else_is_opened() {
        let link = |target: &str| format!("<image width='90' height='20' xlink:href='{target}'/>");
        let inner = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\
                     <rect width=\"9\" height=\"9\" fill=\"red\"/></svg>";

        let data = colors(&link(&as_data(inner)));
        assert!(data.contains(&[255, 0, 0, 255]));

        let folder = tempfile::tempdir().expect("a temporary folder");
        let file = folder.path().join("a.svg");
        std::fs::write(&file, inner).expect("a written file");

        let file = file.to_string_lossy();
        let refused = png_of(&svg(&link(&file)), None, &FontdbResolver::system());
        assert_eq!(
            refused.expect_err("nothing").to_string(),
            "this picture is empty"
        );
    }

    #[test]
    fn files_made_to_overload_the_reader_are_refused() {
        let chain = |name: &str, link: &str| -> String {
            let steps = (1..12).map(|nth| {
                let before = link.replace('?', &(nth - 1).to_string()).repeat(10);
                format!("<{name} id='a{nth}'>{before}</{name}>")
            });

            format!("<g id='a0'>{SQUARE}</g>{}", steps.collect::<String>())
        };
        let nested = |tag: &str| {
            let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
            format!("{}{}", open.repeat(5000), close.repeat(5000))
        };
        let rules = "a b{fill:red}".repeat(3000);

        let hostile = [
            nested("g"),
            format!("<text>{}</text>", nested("tspan")),
            chain("g", "<use xlink:href='#a?'/>"),
            chain("mask", "<rect width='9' height='9' mask='url(#a?)'/>"),
            chain(
                "clipPath",
                "<rect width='9' height='9' clip-path='url(\"#a?\")'/>",
            ),
            "<g id='a'><use xlink:href='#a'/></g>".to_owned(),
            format!("<text>{}</text>", "abc ".repeat(100_000)),
            format!("<style>{rules}</style>{}", SQUARE.repeat(20_000)),
            format!(
                "<style>rect{{mask:url(#a)}}</style><mask id='a'>{0}</mask>{0}",
                SQUARE.repeat(1000)
            ),
            format!(
                "<marker id='a'>{SQUARE}</marker><path marker-mid='url(#a)' d='{}'/>",
                "L1 1 L2 5 ".repeat(100_000)
            ),
            format!(
                "<filter id='a'><feFlood/></filter>{}",
                "<g filter='url(#a)'/>".repeat(300)
            ),
        ];

        for inner in hostile {
            let refused = size_of(&svg(&inner)).expect_err("refused");

            assert_eq!(refused.kind(), ErrorKind::FileTooLarge, "{}", &inner[..60]);
        }
    }

    #[test]
    fn pictures_inside_share_one_limit() {
        let text = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\"><text>{}</text>\
             <rect width=\"9\" height=\"9\"/></svg>",
            "a".repeat(90_000)
        );
        let image = format!("<image id='a' xlink:href='{}'/>", as_data(&text));
        let all = format!("{image}{}", "<use xlink:href='#a'/>".repeat(20));

        let tree = opened(&svg(&all), Resolvers::default()).expect("a tree");
        let drawn = tree.root().children().iter();
        let drawn = drawn
            .filter(|node| matches!(node, resvg::usvg::Node::Group(group) if group.has_children()));

        assert_eq!(drawn.count(), 2);
    }
}
