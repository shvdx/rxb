use std::{
    fs,
    io::{self, Cursor},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, codecs::png::PngEncoder,
    metadata::Orientation,
};
use resvg::usvg::FontdbResolver;
use theme::Tints;

use crate::{
    code,
    diagram::{Drawing, Pen},
    kitty::base64,
    page::{Block, Content},
    picture::{Found, Source},
};

const FILE_SIZE_MAX: u64 = 64 * 1024 * 1024;
const SENT_SIZE_MAX: usize = 8 * 1024 * 1024;
const PNG_SIDE_MAX: u32 = 2400;
const PNG_WIDTH_AT: usize = 16;
const SENT_SIDES: [u32; 4] = [1600, 800, 400, 200];

#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Color(usize),
    Measure(usize, Arc<Source>),
    Draw(usize, Tints),
    Decode(u32, Origin),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    File(Arc<Source>),
    Diagram(Arc<Drawing>),
}

pub enum Done {
    Colored,
    Measured,
    Drawn(Result<Drawing, String>),
    Decoded(Option<Sendable>),
}

pub struct Sendable {
    pub data: String,
    pub pixels: u64,
}

pub struct Loader {
    blocks: Arc<Vec<Block>>,
    folder: PathBuf,

    fonts: FontdbResolver,
    pen: Mutex<Option<Arc<Pen>>>,
}

impl Loader {
    pub fn new(blocks: Arc<Vec<Block>>, folder: &Path) -> Loader {
        Loader {
            blocks,
            folder: folder.to_owned(),

            fonts: FontdbResolver::system(),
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
                source.found.get_or_init(|| self.measured(source));
                Done::Measured
            }
            Job::Draw(block, tints) => Done::Drawn(self.drawn(*block, *tints)),
            Job::Decode(_, origin) => Done::Decoded(self.sendable(origin).ok()),
        }
    }

    fn color(&self, block: usize) {
        if let Content::Code(code) = &self.blocks[block].content {
            code.colored
                .get_or_init(|| code::painted(&code.language, &code.source));
        }
    }

    fn measured(&self, source: &Source) -> Found {
        match size_of(&self.folder.join(&source.path)) {
            Ok(size) => Found::Picture(size),
            Err(_) => Found::Nothing,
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

    fn sendable(&self, origin: &Origin) -> io::Result<Sendable> {
        let png = match origin {
            Origin::File(source) => png_of(&self.folder.join(&source.path))?,
            Origin::Diagram(drawing) => drawing.png(&self.fonts)?,
        };

        if png.len() > SENT_SIZE_MAX {
            return Err(too_large());
        }

        Ok(Sendable {
            data: base64(&png),
            pixels: pixels_of(&png),
        })
    }
}

struct Opened<D> {
    decoder: D,
    format: Option<ImageFormat>,
    orientation: Orientation,
}

fn open(file: &Path) -> io::Result<Opened<impl ImageDecoder + use<>>> {
    let kind = fs::metadata(file)?;

    if !kind.is_file() {
        return Err(io::Error::other("this is not a regular file"));
    }

    if kind.len() > FILE_SIZE_MAX {
        let megabytes = FILE_SIZE_MAX / 1024 / 1024;
        return Err(io::Error::other(format!("larger than {megabytes} MB")));
    }

    let reader = ImageReader::open(file)?.with_guessed_format()?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let orientation = decoder.orientation().map_err(io::Error::other)?;

    Ok(Opened {
        decoder,
        format,
        orientation,
    })
}

pub fn size_of(file: &Path) -> io::Result<(u32, u32)> {
    let opened = open(file)?;
    let (width, height) = opened.decoder.dimensions();

    if width == 0 || height == 0 {
        return Err(io::Error::other("an empty picture"));
    }

    let is_turned = matches!(
        opened.orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );

    Ok(if is_turned {
        (height, width)
    } else {
        (width, height)
    })
}

fn png_of(file: &Path) -> io::Result<Vec<u8>> {
    let opened = open(file)?;
    let (width, height) = opened.decoder.dimensions();

    let is_png = opened.format == Some(ImageFormat::Png);
    let is_small = width.max(height) <= PNG_SIDE_MAX;
    let is_upright = opened.orientation == Orientation::NoTransforms;

    let mut picture = DynamicImage::from_decoder(opened.decoder).map_err(io::Error::other)?;

    if is_png && is_small && is_upright {
        let bytes = fs::read(file)?;

        if bytes.len() <= SENT_SIZE_MAX {
            return Ok(bytes);
        }
    }

    picture.apply_orientation(opened.orientation);

    for side in SENT_SIDES {
        let png = small_png(&picture, side)?;

        if png.len() <= SENT_SIZE_MAX {
            return Ok(png);
        }
    }

    Err(too_large())
}

fn too_large() -> io::Error {
    io::Error::other("this picture is too large to send")
}

fn pixels_of(png: &[u8]) -> u64 {
    let side = |at: usize| {
        let bytes = png[at..at + 4].try_into().expect("four bytes");

        u64::from(u32::from_be_bytes(bytes))
    };

    side(PNG_WIDTH_AT) * side(PNG_WIDTH_AT + 4)
}

fn small_png(picture: &DynamicImage, side: u32) -> io::Result<Vec<u8>> {
    let small = if picture.width().max(picture.height()) > side {
        picture.thumbnail(side, side).into_rgba8()
    } else {
        picture.to_rgba8()
    };

    let mut out = Cursor::new(Vec::new());
    DynamicImage::from(small)
        .write_with_encoder(PngEncoder::new(&mut out))
        .map_err(io::Error::other)?;

    Ok(out.into_inner())
}

#[cfg(test)]
pub fn measure(blocks: &[Block], folder: &Path) {
    for block in blocks {
        if let Content::Pictures(pictures) | Content::Strip(pictures) = &block.content {
            for source in pictures
                .iter()
                .flat_map(|picture| [&picture.dark, &picture.light])
            {
                let size = size_of(&folder.join(&source.path));
                _ = source
                    .found
                    .set(size.map_or(Found::Nothing, Found::Picture));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_formats_and_large_pictures_become_a_small_png() {
        let folder = tempfile::tempdir().expect("a temporary folder");

        for name in ["a.jpg", "a.gif", "a.webp", "a.png"] {
            let file = folder.path().join(name);
            DynamicImage::new_rgb8(2500, 100)
                .save(&file)
                .expect("a saved picture");

            let png = png_of(&file).expect("a png");
            let read = image::load_from_memory(&png).expect("a picture");

            assert!(png.starts_with(b"\x89PNG"));
            assert_eq!((read.width(), read.height()), (1600, 64));
        }
    }
}
