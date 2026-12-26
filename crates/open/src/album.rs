use std::{
    collections::HashMap,
    env, fs,
    io::{self, Cursor, Write},
    path::{Path, PathBuf},
    process,
};

use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, codecs::png::PngEncoder,
    metadata::Orientation,
};

use resvg::usvg::FontdbResolver;

use crate::{
    diagram::{Drawing, Pen},
    kitty::{Shown, delete_command, send_command},
    picture::{Picture, Room, Width},
};

const FILE_SIZE_MAX: u64 = 64 * 1024 * 1024;
const SENT_SIZE_MAX: usize = 8 * 1024 * 1024;
const PNG_SIDE_MAX: u32 = 2400;
const PNG_WIDTH_AT: usize = 16;
const SENT_SIDES: [u32; 4] = [1600, 800, 400, 200];

const IMAGES_MAX: usize = 4095;
const SENT_MAX: usize = 16;
const SENT_PIXELS_MAX: u64 = 64_000_000;

pub struct Album {
    folder: PathBuf,
    is_on: bool,

    images: Vec<Image>,
    by_source: HashMap<(String, Option<Width>), usize>,
    sent: Vec<usize>,
    free: Vec<usize>,
    leaving: Vec<u32>,

    pen: Option<Pen>,
    fonts: FontdbResolver,
    diagrams: HashMap<String, Result<usize, String>>,
}

struct Image {
    origin: Origin,
    size: Option<(u32, u32)>,

    placed: Option<Shown>,
    pixels: u64,
}

enum Origin {
    File(PathBuf),
    Diagram(Drawing),
}

impl Origin {
    fn png(&self, fonts: &FontdbResolver) -> io::Result<Vec<u8>> {
        let png = match self {
            Origin::File(file) => png_of(file)?,
            Origin::Diagram(drawing) => drawing.png(fonts)?,
        };

        if png.len() > SENT_SIZE_MAX {
            return Err(too_large());
        }

        Ok(png)
    }
}

impl Album {
    pub fn new(folder: &Path, is_on: bool) -> Album {
        Album {
            folder: folder.to_owned(),
            is_on,

            images: Vec::new(),
            by_source: HashMap::new(),
            sent: Vec::new(),
            free: Vec::new(),
            leaving: Vec::new(),

            pen: None,
            fonts: FontdbResolver::system(),
            diagrams: HashMap::new(),
        }
    }

    pub fn show(&mut self, picture: &Picture, room: Room) -> Option<Shown> {
        if !self.is_on {
            return None;
        }

        let source = if theme::tints().is_light {
            &picture.light
        } else {
            &picture.dark
        };

        let index = self.index_of(source, picture.width)?;
        let size = self.images[index].size?;
        let (cols, rows) = room.fit(size, picture.width);

        Some(Shown {
            id: id_of(index),
            cols,
            rows,
        })
    }

    fn index_of(&mut self, source: &str, width: Option<Width>) -> Option<usize> {
        let key = (source.to_owned(), width);

        if let Some(index) = self.by_source.get(&key) {
            return Some(*index);
        }

        let file = self.folder.join(source);
        let size = size_of(&file).ok();
        let index = self.add(Origin::File(file), size)?;

        self.by_source.insert(key, index);

        Some(index)
    }

    fn add(&mut self, origin: Origin, size: Option<(u32, u32)>) -> Option<usize> {
        let image = Image {
            origin,
            size,

            placed: None,
            pixels: 0,
        };

        if let Some(index) = self.free.pop() {
            self.images[index] = image;

            return Some(index);
        }

        if self.images.len() >= IMAGES_MAX {
            return None;
        }

        self.images.push(image);

        Some(self.images.len() - 1)
    }

    pub fn show_diagram(&mut self, source: &str, room: Room) -> Option<Result<Shown, String>> {
        if !self.is_on {
            return None;
        }

        Some(self.diagram_of(source).and_then(|index| {
            let size = self.images[index].size.ok_or("it could not be drawn")?;
            let (cols, rows) = room.fit_diagram(size).ok_or("it is too large")?;

            Ok(Shown {
                id: id_of(index),
                cols,
                rows,
            })
        }))
    }

    fn diagram_of(&mut self, source: &str) -> Result<usize, String> {
        let tints = theme::tints();

        let pen = match self.pen.take() {
            Some(pen) if pen.tints == tints => pen,
            _ => {
                self.free_diagrams();
                Pen::new(tints)
            }
        };
        let pen = self.pen.insert(pen);

        if let Some(known) = self.diagrams.get(source) {
            return known.clone();
        }

        let drawn = pen.draw(source).and_then(|drawing| {
            let size = Some(drawing.size);

            self.add(Origin::Diagram(drawing), size)
                .ok_or_else(|| "this file has too many pictures".to_owned())
        });
        self.diagrams.insert(source.to_owned(), drawn.clone());

        drawn
    }

    fn free_diagrams(&mut self) {
        for index in self.diagrams.drain().filter_map(|(_, drawn)| drawn.ok()) {
            self.images[index].origin = Origin::File(PathBuf::new());
            self.free.push(index);

            if let Some(at) = self.sent.iter().position(|&sent| sent == index) {
                self.sent.remove(at);
                self.leaving.push(id_of(index));
            }
        }
    }

    pub fn send(&mut self, wanted: &[Shown], out: &mut impl Write) -> io::Result<Sent> {
        for id in self.leaving.drain(..) {
            out.write_all(delete_command(id).as_bytes())?;
        }

        for &shown in wanted {
            let index = index_from(shown.id);

            if self.images[index].placed == Some(shown) {
                continue;
            }

            if !self.sent.contains(&index) {
                let Ok(png) = self.images[index].origin.png(&self.fonts) else {
                    self.images[index].size = None;
                    return Ok(Sent::Broken);
                };

                let pixels = pixels_of(&png);

                self.make_room(pixels, wanted, out)?;
                out.write_all(send_command(shown.id, &png).as_bytes())?;
                self.sent.push(index);
                self.images[index].pixels = pixels;
            }

            out.write_all(shown.place_command().as_bytes())?;
            self.images[index].placed = Some(shown);
        }

        out.flush()?;

        Ok(Sent::All)
    }

    fn make_room(&mut self, pixels: u64, wanted: &[Shown], out: &mut impl Write) -> io::Result<()> {
        let is_wanted = |index: usize| wanted.iter().any(|shown| shown.id == id_of(index));

        while !self.has_room(pixels) {
            let Some(at) = self.sent.iter().position(|&index| !is_wanted(index)) else {
                break;
            };
            let index = self.sent.remove(at);

            self.images[index].placed = None;
            out.write_all(delete_command(id_of(index)).as_bytes())?;
        }

        Ok(())
    }

    fn has_room(&self, pixels: u64) -> bool {
        let used: u64 = self.sent.iter().map(|&i| self.images[i].pixels).sum();

        self.sent.len() < SENT_MAX && used + pixels <= SENT_PIXELS_MAX
    }

    pub fn delete_sent(&mut self, out: &mut impl Write) -> io::Result<()> {
        for index in self.sent.drain(..) {
            self.images[index].placed = None;
            out.write_all(delete_command(id_of(index)).as_bytes())?;
        }

        out.flush()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    All,
    Broken,
}

pub fn can_show_pictures() -> bool {
    let is_known = |name: &str| {
        let value = env::var(name).unwrap_or_default();

        ["rex", "ghostty", "kitty"]
            .iter()
            .any(|terminal| value.strip_prefix("xterm-").unwrap_or(&value) == *terminal)
    };

    env::var_os("TMUX").is_none() && (is_known("TERM") || is_known("TERM_PROGRAM"))
}

pub fn check_picture(file: &Path) -> io::Result<()> {
    if !can_show_pictures() {
        return Err(io::Error::other(
            "this terminal can't show pictures, Rex, Ghostty and kitty can",
        ));
    }

    size_of(file).map(|_| ())
}

fn id_of(index: usize) -> u32 {
    assert!(index < IMAGES_MAX);

    (process::id() & 0xfff) << 12 | (index as u32 + 1)
}

fn index_from(id: u32) -> usize {
    (id & 0xfff) as usize - 1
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

fn size_of(file: &Path) -> io::Result<(u32, u32)> {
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
mod tests {
    use super::*;

    const ROOM: Room = Room {
        cols: 80,
        wide_cols: 80,
        rows: 40,
        cell_ratio: 0.5,
    };

    fn picture(source: &str) -> Picture {
        Picture {
            dark: source.to_owned(),
            light: "gone.png".to_owned(),

            label: String::new(),
            width: None,
            caption: Vec::new(),
        }
    }

    fn sent(album: &mut Album, wanted: &[Shown]) -> String {
        let mut out = Vec::new();
        assert_eq!(album.send(wanted, &mut out).ok(), Some(Sent::All));

        String::from_utf8(out).expect("escape codes are text")
    }

    #[test]
    fn a_picture_is_sent_once_and_placed_again_for_a_new_size() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        DynamicImage::new_rgb8(160, 80)
            .save(folder.path().join("a.png"))
            .expect("a saved picture");

        let mut album = Album::new(folder.path(), true);
        let shown = album.show(&picture("a.png"), ROOM).expect("a picture");
        assert_eq!((shown.cols, shown.rows), (20, 5));

        let first = sent(&mut album, &[shown]);
        assert!(first.contains("a=t"));
        assert!(first.contains(",c=20,r=5,"));
        assert_eq!(sent(&mut album, &[shown]), "");

        let smaller = Shown {
            cols: 10,
            rows: 3,
            ..shown
        };
        let again = sent(&mut album, &[smaller]);
        assert!(!again.contains("a=t"));
        assert!(again.contains(",c=10,r=3,"));

        album.delete_sent(&mut Vec::new()).expect("deleted");
        assert!(sent(&mut album, &[smaller]).contains("a=t"));
    }

    #[test]
    fn only_so_many_pictures_stay_in_the_terminal() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let mut album = Album::new(folder.path(), true);

        for index in 0..SENT_MAX + 2 {
            let name = format!("{index}.png");
            DynamicImage::new_rgb8(8, 8)
                .save(folder.path().join(&name))
                .expect("a saved picture");

            let shown = album.show(&picture(&name), ROOM).expect("a picture");
            let has_deleted = sent(&mut album, &[shown]).contains("a=d");

            assert_eq!(has_deleted, index >= SENT_MAX);
            assert!(album.sent.len() <= SENT_MAX);
        }
    }

    #[test]
    fn large_pictures_leave_the_terminal_earlier() {
        let mut album = Album::new("".as_ref(), true);
        let mut out = Vec::new();

        for index in 0..3 {
            album.add(Origin::File(PathBuf::new()), None);
            album.images[index].pixels = SENT_PIXELS_MAX / 4;
            album.sent.push(index);
        }

        let kept = Shown {
            id: id_of(0),
            cols: 1,
            rows: 1,
        };
        let quarter = SENT_PIXELS_MAX / 4;

        album.make_room(quarter, &[kept], &mut out).expect("room");
        assert_eq!(album.sent, [0, 1, 2]);

        album
            .make_room(3 * quarter, &[kept], &mut out)
            .expect("room");
        assert_eq!(album.sent, [0]);
    }

    #[test]
    fn diagrams_are_drawn_once_and_sent_like_pictures() {
        let mut album = Album::new("".as_ref(), true);
        let mut show = |source| album.show_diagram(source, ROOM).expect("it is on");

        let first = show("flowchart LR\n A --> B").expect("a diagram");
        assert_eq!(show("flowchart LR\n A --> B"), Ok(first));
        assert!(show("nothing").is_err());

        assert_eq!(album.images.len(), 1);
        assert!(sent(&mut album, &[first]).contains("a=t"));

        let mut off = Album::new("".as_ref(), false);
        assert_eq!(off.show_diagram("flowchart LR\n A --> B", ROOM), None);
    }

    #[test]
    fn files_that_are_no_pictures_are_not_shown() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        fs::write(folder.path().join("a.png"), "text").expect("a written file");

        let mut album = Album::new(folder.path(), true);
        for source in ["a.png", "gone.png", "."] {
            assert_eq!(album.show(&picture(source), ROOM), None);
        }

        let whole = folder.path().join("whole.png");
        DynamicImage::new_rgb8(300, 200)
            .save(&whole)
            .expect("a saved picture");
        let bytes = fs::read(&whole).expect("a picture");
        fs::write(folder.path().join("cut.png"), &bytes[..bytes.len() / 2])
            .expect("a written file");

        let shown = album.show(&picture("cut.png"), ROOM).expect("a header");
        let result = album.send(&[shown], &mut Vec::new());

        assert_eq!(result.ok(), Some(Sent::Broken));
        assert_eq!(album.show(&picture("cut.png"), ROOM), None);
    }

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
