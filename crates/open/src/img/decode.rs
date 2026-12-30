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

#[cfg(test)]
use crate::page::Block;
use crate::{
    diagram::Drawing,
    img::{
        picture::{Address, Found, PIXELS_PER_PX, PX_PER_COL, Source, Width},
        shrink::shrunk,
        svg, web,
    },
    link::file_in,
    view::TEXT_COLS_MAX,
};

pub const FILE_SIZE_MAX: u64 = 64 * 1024 * 1024;
const DECODED_SIZE_MAX: u64 = 512 * 1024 * 1024;
const DECODED_SIZE_LARGE: u64 = 64 * 1024 * 1024;

const SENT_SIZE_MAX: usize = 8 * 1024 * 1024;
const START_SIZE: u64 = 64;
const PNG_SIDE_MAX: u32 = 2400;

const SENT_SIDE_MAX: u32 = TEXT_COLS_MAX as u32 * PX_PER_COL * PIXELS_PER_PX;
const SENT_SIDES: [u32; 4] = [
    SENT_SIDE_MAX,
    SENT_SIDE_MAX / 2,
    SENT_SIDE_MAX / 4,
    SENT_SIDE_MAX / 8,
];

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const PNG_NUMBER_SIZE: usize = 4;
const PNG_WIDTH_AT: usize = PNG_SIGNATURE.len() + PNG_NUMBER_SIZE + b"IHDR".len();
const PNG_HEIGHT_AT: usize = PNG_WIDTH_AT + PNG_NUMBER_SIZE;

#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    File(Arc<Source>, Option<Width>),
    Diagram(Arc<Drawing>),
}

pub struct Sendable {
    pub data: String,
    pub pixels: u64,
}

pub struct Decoder {
    folder: PathBuf,
    fonts: FontdbResolver,
    large_turn: Mutex<()>,
}

struct Opened<D> {
    decoder: D,
    format: Option<ImageFormat>,
    orientation: Orientation,
}

impl Decoder {
    pub fn new(folder: &Path) -> Decoder {
        Decoder {
            folder: folder.to_owned(),
            fonts: FontdbResolver::system(),
            large_turn: Mutex::new(()),
        }
    }

    pub fn measured(&self, source: &Source) -> Found {
        let Address::File(name) = &source.address else {
            return Found::Nothing;
        };

        match size_of(&file_in(&self.folder, name)) {
            Ok(size) => Found::Picture {
                size,
                fetched: None,
            },
            Err(err) if err.kind() == ErrorKind::FileTooLarge => Found::Failed(err.to_string()),
            Err(_) => Found::Nothing,
        }
    }

    pub fn sendable(&self, origin: &Origin) -> io::Result<Sendable> {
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

        let file = file_in(&self.folder, name);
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

fn too_large() -> io::Error {
    io::Error::other("this picture is too large to send")
}

fn pixels_of(png: &[u8]) -> u64 {
    let side = |at: usize| {
        let bytes = png[at..at + PNG_NUMBER_SIZE]
            .try_into()
            .expect("four bytes");

        u64::from(u32::from_be_bytes(bytes))
    };

    side(PNG_WIDTH_AT) * side(PNG_HEIGHT_AT)
}

pub fn fetched(source: &Source) -> Found {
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

pub fn has_picture_start(bytes: &[u8]) -> bool {
    let format = image::guess_format(bytes);

    matches!(
        format,
        Ok(ImageFormat::Gif | ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    )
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

pub fn size_in(bytes: &[u8]) -> io::Result<(u32, u32)> {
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
        let pictures = block.content.pictures().into_iter();

        for source in pictures.flat_map(|picture| [&picture.dark, &picture.light]) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_formats_and_large_pictures_become_a_small_png() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let decoder = Decoder::new(folder.path());

        for name in ["a.jpg", "a.gif", "a.webp", "a.png"] {
            let file = folder.path().join(name);
            DynamicImage::new_rgb8(2500, 100)
                .save(&file)
                .expect("a saved picture");

            let png = decoder
                .png_from(&fs::read(&file).expect("a picture"), None)
                .expect("a png");
            let read = image::load_from_memory(&png).expect("a picture");

            assert!(png.starts_with(PNG_SIGNATURE));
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
