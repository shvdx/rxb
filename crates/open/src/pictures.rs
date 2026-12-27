use std::{
    io::{self, Write},
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};

use ratatui::{buffer::Buffer, layout::Rect, text::Line};

use crate::{
    img::{
        album::{Album, Wanted, can_show_pictures},
        decode::{Decoder, FILE_SIZE_MAX, Origin, Sendable, size_in},
        kitty::{Cells, Shown},
        picture::{Address, Found, Picture, Room, Source},
    },
    input::{Kind, kind_of},
    load,
    sheet::{CELL_RATIO, FRAME, cell_ratio},
    workers::Workers,
};

const CAPTION_ROWS: u16 = 1;
const GAP_COLS: u16 = 2;
const GAP_ROWS: u16 = 1;
const SIDE_COLS_MIN: u16 = 30;

pub struct Pictures<Version> {
    album: Album,
    workers: Workers<Job<Version>, Done>,

    sides: Vec<Side<Version>>,
    last_number: u64,

    area: Rect,
    cell_ratio: f64,
}

struct Side<Version> {
    name: &'static str,
    version: Version,
    picture: Picture,

    spot: Rect,
    shown: Option<Shown>,
}

#[derive(Debug, Clone, PartialEq)]
enum Job<Version> {
    Read(Arc<Source>, Version),
    Decode(u32, Origin),
}

enum Done {
    Read,
    Decoded(Option<Sendable>),
}

impl<Version: Clone + PartialEq + Send + 'static> Pictures<Version> {
    pub fn new(
        read: impl Fn(&Version) -> io::Result<Vec<u8>> + Send + Sync + 'static,
    ) -> Pictures<Version> {
        let decoder = LazyLock::new(|| Decoder::new(Path::new("")));

        let work = move |job: &Job<Version>| match job {
            Job::Read(source, version) => {
                source.found.get_or_init(|| found(read(version)));
                Done::Read
            }
            Job::Decode(_, origin) => Done::Decoded(decoder.sendable(origin).ok()),
        };

        Pictures {
            album: Album::new(can_show_pictures()),
            workers: Workers::new(work),

            sides: Vec::new(),
            last_number: 0,

            area: Rect::default(),
            cell_ratio: CELL_RATIO,
        }
    }

    pub fn can_show(&self, path: &str, size: u64) -> bool {
        let is_picture = kind_of(Path::new(path)).is_ok_and(|kind| kind == Kind::Image);

        self.album.is_on && is_picture && size <= FILE_SIZE_MAX
    }

    pub fn show(&mut self, versions: Vec<(&'static str, Version)>) {
        let shown = self.sides.iter().map(|side| (&side.name, &side.version));

        if shown.eq(versions.iter().map(|(name, version)| (name, version))) {
            return;
        }

        self.album.forget_pictures();
        self.sides.clear();

        for (name, version) in versions {
            self.last_number += 1;

            let address = Address::Memory(self.last_number);

            self.sides.push(Side {
                name,
                version,
                picture: Picture::new(address.clone(), address, String::new()),

                spot: Rect::default(),
                shown: None,
            });
        }
    }

    pub fn lay_out(&mut self, area: Rect) {
        self.take_done();

        if self.area != area {
            self.area = area;
            self.cell_ratio = cell_ratio();
        }

        let spots = spots(area, self.sides.len());

        for (side, spot) in self.sides.iter_mut().zip(spots) {
            let rows = spot.height.saturating_sub(CAPTION_ROWS);
            let has_room = spot.width > 0 && rows > 0;

            let room = Room {
                cols: spot.width.into(),
                wide_cols: spot.width.into(),
                rows: rows.into(),
                cell_ratio: self.cell_ratio,
                has_frames: false,
            };

            side.spot = spot;
            side.shown = has_room
                .then(|| self.album.show(&side.picture, room))
                .flatten();
        }
    }

    fn take_done(&mut self) {
        for (job, done) in self.workers.take_done() {
            match (job, done) {
                (Job::Read(source, _), None) => {
                    _ = source.found.set(Found::Failed("it is damaged".to_owned()));
                }
                (Job::Read(..), Some(_)) => {}
                (Job::Decode(id, origin), Some(Done::Decoded(decoded))) => {
                    self.album.keep(id, &origin, decoded);
                }
                (Job::Decode(id, origin), _) => self.album.keep(id, &origin, None),
            }
        }
    }

    pub fn load(&mut self, out: &mut impl Write) -> io::Result<()> {
        let mut wanted = Wanted::default();

        for shown in self.sides.iter().filter_map(|side| side.shown) {
            wanted.show(shown);
        }

        self.album.send(&wanted, out)?;

        let unread = self.sides.iter().filter_map(|side| {
            let source = &side.picture.dark;
            let is_unread = source.found.get().is_none();

            is_unread.then(|| Job::Read(Arc::clone(source), side.version.clone()))
        });
        let decoded = self.album.jobs(&wanted.shown).into_iter();
        let decodes = decoded.filter_map(|job| match job {
            load::Job::Decode(id, origin) => Some(Job::Decode(id, origin)),
            _ => None,
        });

        self.workers.want(unread.chain(decodes).collect());

        Ok(())
    }

    pub fn wait(&self) -> Option<Duration> {
        if self.album.is_behind() {
            Some(Duration::ZERO)
        } else if self.workers.is_busy() {
            Some(FRAME)
        } else {
            None
        }
    }

    pub fn draw_captions(&self, buffer: &mut Buffer) {
        for side in &self.sides {
            let spot = side.spot.intersection(buffer.area);

            if !spot.is_empty() {
                buffer.set_line(spot.x, spot.y, &self.caption(side), spot.width);
            }
        }
    }

    fn caption(&self, side: &Side<Version>) -> Line<'static> {
        let name = side.name;
        let has_room = side.spot.height > CAPTION_ROWS;

        let text = match side.picture.dark.found.get() {
            None => name.to_owned(),
            Some(Found::Picture { .. }) if has_room && side.shown.is_none() => {
                format!("{name} · can't show this picture")
            }
            Some(Found::Picture { size, .. }) => format!("{name} · {}×{}", size.0, size.1),
            Some(Found::Failed(reason)) => format!("{name} · can't show this picture: {reason}"),
            Some(Found::Nothing) => format!("{name} · not a picture"),
        };

        Line::styled(text, theme::muted())
    }

    pub fn draw(&self, buffer: &mut Buffer, covered: Rect) {
        for side in &self.sides {
            let Some(shown) = side.shown.filter(|shown| self.album.is_ready(*shown)) else {
                continue;
            };

            let top = side.spot.y + CAPTION_ROWS;

            for row in 0..shown.rows {
                let cells = Cells {
                    shown,
                    row: row.into(),
                    cols: 0..shown.cols.into(),
                    at: 0,
                };

                cells.draw(buffer, side.spot.x, top + row, covered);
            }
        }
    }

    pub fn leave(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.workers.want(Vec::new());

        self.album.delete_sent(out)
    }
}

fn found(bytes: io::Result<Vec<u8>>) -> Found {
    let measured = bytes.and_then(|bytes| Ok((size_in(&bytes)?, bytes)));

    match measured {
        Ok((size, bytes)) => Found::Picture {
            size,
            fetched: Some(bytes),
        },
        Err(err) => Found::Failed(err.to_string()),
    }
}

fn spots(area: Rect, count: usize) -> Vec<Rect> {
    assert!(count <= 2);

    let Rect { width, height, .. } = area;

    if count < 2 {
        return vec![area; count];
    }

    let side_cols = width.saturating_sub(GAP_COLS) / 2;

    if side_cols >= SIDE_COLS_MIN {
        let left = Rect {
            width: side_cols,
            ..area
        };
        let right = Rect {
            x: area.x + side_cols + GAP_COLS,
            ..left
        };

        return vec![left, right];
    }

    let rows = height.saturating_sub(GAP_ROWS) / 2;
    let above = Rect {
        height: rows,
        ..area
    };
    let below = Rect {
        y: area.y + rows + GAP_ROWS,
        ..above
    };

    vec![above, below]
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use super::*;

    const AREA: Rect = Rect {
        x: 2,
        y: 1,
        width: 80,
        height: 20,
    };
    const SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='160' height='80'>\
                       <rect width='160' height='80' fill='red'/></svg>";

    fn pictures() -> Pictures<&'static str> {
        let mut pictures = Pictures::new(|text: &&'static str| match *text {
            "gone" => Err(io::Error::other("no such object")),
            "crash" => panic!("a crash in the reader"),
            text => Ok(text.as_bytes().to_vec()),
        });
        pictures.album.is_on = true;

        pictures
    }

    fn settled(pictures: &mut Pictures<&'static str>, area: Rect) -> (String, Buffer) {
        let started_at = Instant::now();
        let mut sent = Vec::new();

        loop {
            assert!(started_at.elapsed() < Duration::from_secs(10));

            pictures.lay_out(area);
            pictures.load(&mut sent).expect("sent");

            if pictures.wait().is_none() {
                break;
            }

            thread::sleep(Duration::from_millis(1));
        }

        let mut buffer = Buffer::empty(Rect::new(0, 0, 90, 24));
        pictures.draw_captions(&mut buffer);
        pictures.draw(&mut buffer, Rect::default());

        (String::from_utf8(sent).expect("text"), buffer)
    }

    fn row(buffer: &Buffer, y: u16) -> String {
        let cols = buffer.area.width;

        (0..cols).map(|x| buffer[(x, y)].symbol()).collect()
    }

    #[test]
    fn old_and_new_are_drawn_beside_each_other() {
        let mut pictures = pictures();
        pictures.show(vec![("old", SVG), ("new", SVG)]);

        let (sent, buffer) = settled(&mut pictures, AREA);
        assert_eq!(sent.matches("a=t").count(), 2);

        let captions = row(&buffer, 1);
        assert!(captions.starts_with("  old · 160×80"));
        assert_eq!(buffer[(43, 1)].symbol(), "n");
        assert!(buffer[(2, 2)].symbol().starts_with('\u{10eeee}'));
        assert!(buffer[(43, 2)].symbol().starts_with('\u{10eeee}'));

        pictures.show(vec![("old", SVG), ("new", SVG)]);
        assert_eq!(settled(&mut pictures, AREA).0, "");

        pictures.show(Vec::new());
        let (left, buffer) = settled(&mut pictures, AREA);
        assert_eq!(left.matches("a=d").count(), 2);
        assert_eq!(row(&buffer, 1).trim(), "");
    }

    #[test]
    fn a_narrow_place_has_them_below_each_other() {
        let narrow = Rect { width: 50, ..AREA };
        let [above, below] = spots(narrow, 2)[..] else {
            panic!("two spots");
        };

        assert_eq!((above.y, above.height), (1, 9));
        assert_eq!((below.y, below.height), (11, 9));
        assert_eq!(above.width, 50);
        assert_eq!(spots(narrow, 1), [narrow]);
        assert!(spots(narrow, 0).is_empty());
    }

    #[test]
    fn what_can_not_be_shown_says_why() {
        for (version, reason) in [
            ("gone", "no such object"),
            ("crash", "it is damaged"),
            ("\u{89}PNG", "can't show this picture"),
        ] {
            let mut pictures = pictures();
            pictures.show(vec![("new", version)]);

            let (sent, buffer) = settled(&mut pictures, AREA);
            assert_eq!(sent, "");
            assert!(row(&buffer, 1).contains(reason), "{}", row(&buffer, 1));
        }
    }

    #[test]
    fn a_window_that_just_got_smaller_is_no_problem() {
        let mut pictures = pictures();
        pictures.show(vec![("old", SVG), ("new", SVG)]);
        settled(&mut pictures, AREA);

        for (width, height) in [(0, 0), (90, 1), (90, 4), (20, 24)] {
            let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));

            pictures.draw_captions(&mut buffer);
            pictures.draw(&mut buffer, Rect::default());
        }
    }

    #[test]
    fn a_place_without_room_draws_nothing() {
        let mut pictures = pictures();
        pictures.show(vec![("old", SVG), ("new", SVG)]);

        let one_row = Rect { height: 1, ..AREA };
        let (_, buffer) = settled(&mut pictures, one_row);
        assert!(row(&buffer, 1).starts_with("  old · 160×80 "));

        for (width, height) in [(0, 0), (1, 1), (80, 1), (3, 2)] {
            let area = Rect {
                width,
                height,
                ..AREA
            };

            settled(&mut pictures, area);
        }
    }

    #[test]
    fn only_pictures_of_a_sane_size_are_read() {
        let pictures = pictures();

        assert!(pictures.can_show("a/b.PNG", 1));
        assert!(pictures.can_show("b.webp", FILE_SIZE_MAX));
        assert!(!pictures.can_show("b.png", FILE_SIZE_MAX + 1));
        assert!(!pictures.can_show("png", 1));
        assert!(!pictures.can_show("b.zip", 1));
    }

    #[test]
    fn leaving_the_screen_deletes_and_coming_back_sends_again() {
        let mut pictures = pictures();
        pictures.show(vec![("new", SVG)]);
        settled(&mut pictures, AREA);

        let mut out = Vec::new();
        pictures.leave(&mut out).expect("deleted");
        assert!(String::from_utf8(out).is_ok_and(|out| out.contains("a=d")));

        assert!(settled(&mut pictures, AREA).0.contains("a=t"));
    }
}
