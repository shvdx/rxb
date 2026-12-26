use std::{
    fs::{self, File},
    io::{self, BufRead, Cursor, ErrorKind, Read, Seek},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, codecs::png::PngEncoder,
    metadata::Orientation,
};
use resvg::usvg::FontdbResolver;
use text::base64;
use theme::Tints;

use crate::{
    code,
    diagram::{Drawing, Pen},
    page::{Block, Content},
    picture::{Address, Found, Source, Width},
    shrink::shrunk,
    svg, web,
};

const FILE_SIZE_MAX: u64 = 64 * 1024 * 1024;
const DECODED_SIZE_MAX: u64 = 512 * 1024 * 1024;
const DECODED_SIZE_LARGE: u64 = 64 * 1024 * 1024;

const SENT_SIZE_MAX: usize = 8 * 1024 * 1024;
const START_SIZE: u64 = 64;
const PNG_SIDE_MAX: u32 = 2400;
const PNG_WIDTH_AT: usize = 16;
const SENT_SIDES: [u32; 4] = [1600, 800, 400, 200];

#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Color(usize),
    Measure(usize, Arc<Source>),
    Fetch(usize, Arc<Source>),
    Draw(usize, Tints),
    Decode(u32, Origin),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    File(Arc<Source>, Option<Width>),
    Diagram(Arc<Drawing>),
}

pub enum Done {
    Colored,
    Measured,
    Fetched,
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
    large_turn: Mutex<()>,
}

impl Loader {
    pub fn new(blocks: Arc<Vec<Block>>, folder: &Path) -> Loader {
        Loader {
            blocks,
            folder: folder.to_owned(),

            fonts: FontdbResolver::system(),
            pen: Mutex::new(None),
            large_turn: Mutex::new(()),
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
            Job::Fetch(_, source) => {
                source.found.get_or_init(|| fetched(source));
                Done::Fetched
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
        let Address::File(name) = &source.address else {
            return Found::Nothing;
        };

        match size_of(&self.folder.join(name)) {
            Ok(size) => Found::Picture {
                size,
                fetched: None,
            },
            Err(err) if err.kind() == ErrorKind::FileTooLarge => Found::Failed(err.to_string()),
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
            Origin::File(source, wish) => self.png_of(source, *wish)?,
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

    fn png_of(&self, source: &Source, wish: Option<Width>) -> io::Result<Vec<u8>> {
        if let Some(Found::Picture {
            fetched: Some(bytes),
            ..
        }) = source.found.get()
        {
            return self.png_from(bytes, wish);
        }

        let Address::File(name) = &source.address else {
            return Err(io::Error::other("this picture was not fetched"));
        };
        let file = self.folder.join(name);
        check_file(&file)?;

        self.png_from(&fs::read(file)?, wish)
    }

    fn png_from(&self, bytes: &[u8], wish: Option<Width>) -> io::Result<Vec<u8>> {
        if svg::is_svg(bytes) {
            return svg::png_of(bytes, wish, &self.fonts);
        }

        let opened = opened(ImageReader::new(Cursor::new(bytes)))?;
        let is_large = opened.decoder.total_bytes() > DECODED_SIZE_LARGE;

        let _turn = is_large.then(|| {
            self.large_turn
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        });

        opened.png(bytes)
    }
}

fn fetched(source: &Source) -> Found {
    let Address::Web(address) = &source.address else {
        return Found::Nothing;
    };

    let bytes = match web::fetch(address) {
        Ok(bytes) => bytes,
        Err(reason) => return Found::Failed(reason),
    };
    let size = size_in(&bytes);

    match size {
        Ok(size) => Found::Picture {
            size,
            fetched: Some(bytes),
        },
        Err(err) if err.kind() == ErrorKind::FileTooLarge => Found::Failed(err.to_string()),
        Err(_) => Found::Failed("not a picture this can show".to_owned()),
    }
}

pub fn size_of(file: &Path) -> io::Result<(u32, u32)> {
    check_file(file)?;

    let mut start = Vec::new();
    File::open(file)?.take(START_SIZE).read_to_end(&mut start)?;

    if svg::is_svg(&start) {
        return svg::size_of(&fs::read(file)?);
    }

    opened(ImageReader::open(file)?)?.size()
}

fn size_in(bytes: &[u8]) -> io::Result<(u32, u32)> {
    if svg::is_svg(bytes) {
        return svg::size_of(bytes);
    }

    opened(ImageReader::new(Cursor::new(bytes)))?.size()
}

fn check_file(file: &Path) -> io::Result<()> {
    let kind = fs::metadata(file)?;

    if !kind.is_file() {
        return Err(io::Error::other("this is not a regular file"));
    }

    if kind.len() > FILE_SIZE_MAX {
        let megabytes = FILE_SIZE_MAX / 1024 / 1024;
        return Err(io::Error::new(
            ErrorKind::FileTooLarge,
            format!("larger than {megabytes} MB"),
        ));
    }

    Ok(())
}

struct Opened<D> {
    decoder: D,
    format: Option<ImageFormat>,
    orientation: Orientation,
}

fn opened<'a, R>(reader: ImageReader<R>) -> io::Result<Opened<impl ImageDecoder + 'a>>
where
    R: BufRead + Seek + 'a,
{
    let reader = reader.with_guessed_format()?;
    let format = reader.format();

    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let orientation = decoder.orientation().map_err(io::Error::other)?;

    check_decoded_size(decoder.total_bytes())?;

    Ok(Opened {
        decoder,
        format,
        orientation,
    })
}

fn check_decoded_size(size: u64) -> io::Result<()> {
    if size <= DECODED_SIZE_MAX {
        return Ok(());
    }

    let megabytes = size / 1024 / 1024;

    Err(io::Error::new(
        ErrorKind::FileTooLarge,
        format!("too large, showing it takes {megabytes} MB of memory"),
    ))
}

impl<D: ImageDecoder> Opened<D> {
    fn size(&self) -> io::Result<(u32, u32)> {
        let (width, height) = self.decoder.dimensions();

        if width == 0 || height == 0 {
            return Err(io::Error::other("an empty picture"));
        }

        let is_turned = matches!(
            self.orientation,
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

    fn png(self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let (width, height) = self.decoder.dimensions();

        let is_png = self.format == Some(ImageFormat::Png);
        let is_small = width.max(height) <= PNG_SIDE_MAX && bytes.len() <= SENT_SIZE_MAX;
        let is_upright = self.orientation == Orientation::NoTransforms;

        let picture = DynamicImage::from_decoder(self.decoder).map_err(io::Error::other)?;

        if is_png && is_small && is_upright {
            return Ok(bytes.to_vec());
        }

        let picture = if picture.color().has_alpha() {
            DynamicImage::from(picture.into_rgba8())
        } else {
            DynamicImage::from(picture.into_rgb8())
        };

        for side in SENT_SIDES {
            let mut small = shrunk(&picture, side);
            small.apply_orientation(self.orientation);
            let png = png_of(&small)?;

            if png.len() <= SENT_SIZE_MAX {
                return Ok(png);
            }
        }

        Err(too_large())
    }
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

fn png_of(picture: &DynamicImage) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    picture
        .write_with_encoder(PngEncoder::new(&mut out))
        .map_err(io::Error::other)?;

    Ok(out)
}

#[cfg(test)]
pub fn measure(blocks: &[Block], folder: &Path) {
    for block in blocks {
        if let Content::Pictures(pictures) | Content::Strip(pictures) = &block.content {
            for source in pictures
                .iter()
                .flat_map(|picture| [&picture.dark, &picture.light])
            {
                let Address::File(name) = &source.address else {
                    continue;
                };

                let size = size_of(&folder.join(name)).expect("a picture");
                _ = source.found.set(Found::Picture {
                    size,
                    fetched: None,
                });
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
        let loader = Loader::new(Arc::default(), folder.path());

        for name in ["a.jpg", "a.gif", "a.webp", "a.png"] {
            let file = folder.path().join(name);
            DynamicImage::new_rgb8(2500, 100)
                .save(&file)
                .expect("a saved picture");

            let png = loader
                .png_from(&fs::read(&file).expect("a picture"), None)
                .expect("a png");
            let read = image::load_from_memory(&png).expect("a picture");

            assert!(png.starts_with(b"\x89PNG"));
            assert_eq!((read.width(), read.height()), (1600, 64));
        }
    }

    #[test]
    fn a_small_file_with_a_huge_picture_is_refused() {
        assert!(check_decoded_size(DECODED_SIZE_MAX).is_ok());

        let huge = check_decoded_size(20_000 * 20_000 * 3).expect_err("too large");
        assert_eq!(huge.kind(), ErrorKind::FileTooLarge);
        assert_eq!(
            huge.to_string(),
            "too large, showing it takes 1144 MB of memory"
        );
    }
}
