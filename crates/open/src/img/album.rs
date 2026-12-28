use std::{
    collections::{BTreeMap, HashMap},
    env,
    io::{self, Write},
    mem, process,
    sync::Arc,
};

use crate::{
    diagram::Drawing,
    img::{
        decode::{Origin, Sendable},
        kitty::{ID_BITS, REX_MEMORY, Shown, Upload, delete_command},
        picture::{Address, Found, Picture, Room, Width},
    },
    load::Job,
};

const NUMBER_BITS: u32 = ID_BITS / 2;
pub const IMAGES_MAX: u32 = (1 << NUMBER_BITS) - 1;

const SENT_MAX: usize = 16;
const BYTES_PER_PIXEL: u64 = 4;
pub const SENT_PIXELS_MAX: u64 = REX_MEMORY / BYTES_PER_PIXEL;

const FRAME_SIZE_MAX: usize = 512 * 1024;
const LINE_ROWS_MAX: u16 = 3;

pub struct Album {
    pub is_on: bool,

    images: BTreeMap<u32, Image>,
    last_id: u32,
    by_source: HashMap<Key, u32>,
    diagrams: HashMap<usize, Result<u32, String>>,

    sent: Vec<u32>,
    leaving: Vec<u32>,
    upload: Option<Upload>,
    is_behind: bool,
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    address: Address,
    width: Option<Width>,
    is_in_line: bool,
}

struct Image {
    origin: Origin,
    size: (u32, u32),

    state: State,
    placed: Option<Shown>,
}

enum State {
    Known,
    Loaded(Sendable),
    Sent { pixels: u64 },
    Broken,
}

#[derive(Debug, Default)]
pub struct Wanted {
    pub shown: Vec<Shown>,
    pub near: Vec<Shown>,
}

impl Wanted {
    pub fn show(&mut self, shown: Shown) {
        if !self.shown.contains(&shown) {
            self.shown.push(shown);
        }
    }

    pub fn expect(&mut self, near: Shown) {
        let has_room = self.shown.len() + self.near.len() < SENT_MAX;

        if has_room && !self.shown.contains(&near) && !self.near.contains(&near) {
            self.near.push(near);
        }
    }

    fn has(&self, id: u32) -> bool {
        self.is_shown(id) || self.near.iter().any(|near| near.id == id)
    }

    fn is_shown(&self, id: u32) -> bool {
        self.shown.iter().any(|shown| shown.id == id)
    }
}

impl Album {
    pub fn new(is_on: bool) -> Album {
        Album {
            is_on,

            images: BTreeMap::new(),
            last_id: 0,
            by_source: HashMap::new(),
            diagrams: HashMap::new(),

            sent: Vec::new(),
            leaving: Vec::new(),
            upload: None,
            is_behind: false,
        }
    }

    pub fn show(&mut self, picture: &Picture, room: Room) -> Option<Shown> {
        self.show_as(picture, room, false)
    }

    pub fn show_in_line(&mut self, picture: &Picture, room: Room) -> Option<Shown> {
        if self.is_tall(picture, room) {
            return None;
        }

        self.show_as(picture, Room { rows: 1, ..room }, true)
    }

    pub fn is_tall(&self, picture: &Picture, room: Room) -> bool {
        let source = picture.source(theme::tints().is_light);

        match source.found.get() {
            Some(Found::Picture { size, .. }) => {
                self.is_on && room.fit(*size, picture.width).1 > LINE_ROWS_MAX
            }
            _ => false,
        }
    }

    fn show_as(&mut self, picture: &Picture, room: Room, is_in_line: bool) -> Option<Shown> {
        if !self.is_on {
            return None;
        }

        let source = picture.source(theme::tints().is_light);
        let Some(Found::Picture { size, .. }) = source.found.get() else {
            return None;
        };

        let key = Key {
            address: source.address.clone(),
            width: picture.width,
            is_in_line,
        };

        let id = match self.by_source.get(&key) {
            Some(id) => *id,
            None => {
                let id = self.add(Origin::File(Arc::clone(source), picture.width), *size)?;
                self.by_source.insert(key, id);

                id
            }
        };

        if matches!(self.images[&id].state, State::Broken) {
            return None;
        }

        let (cols, rows) = room.fit(*size, picture.width);

        Some(Shown { id, cols, rows })
    }

    fn add(&mut self, origin: Origin, size: (u32, u32)) -> Option<u32> {
        let id = self.free_id()?;

        self.images.insert(
            id,
            Image {
                origin,
                size,

                state: State::Known,
                placed: None,
            },
        );

        Some(id)
    }

    fn free_id(&mut self) -> Option<u32> {
        for _ in 0..IMAGES_MAX {
            self.last_id = self.last_id % IMAGES_MAX + 1;

            let id = image_id(self.last_id);

            if !self.images.contains_key(&id) {
                return Some(id);
            }
        }

        None
    }

    pub fn has_diagram(&self, block: usize) -> bool {
        self.diagrams.contains_key(&block)
    }

    pub fn keep_diagram(&mut self, block: usize, drawn: Result<Drawing, String>) {
        let kept = drawn.and_then(|drawing| {
            let size = drawing.size;

            self.add(Origin::Diagram(Arc::new(drawing)), size)
                .ok_or_else(|| "this file has too many pictures".to_owned())
        });

        self.diagrams.insert(block, kept);
    }

    pub fn show_diagram(&self, block: usize, room: Room) -> Option<Result<Shown, &str>> {
        let id = match self.diagrams.get(&block)? {
            Ok(id) => *id,
            Err(reason) => return Some(Err(reason)),
        };

        let image = &self.images[&id];

        if matches!(image.state, State::Broken) {
            return Some(Err("it could not be drawn"));
        }

        let Some((cols, rows)) = room.fit_diagram(image.size) else {
            return Some(Err("it is too large"));
        };

        Some(Ok(Shown { id, cols, rows }))
    }

    pub fn forget_diagrams(&mut self) {
        for (_, kept) in mem::take(&mut self.diagrams) {
            if let Ok(id) = kept {
                self.forget(id);
            }
        }
    }

    pub fn forget_pictures(&mut self) {
        for (_, id) in mem::take(&mut self.by_source) {
            self.forget(id);
        }
    }

    fn forget(&mut self, id: u32) {
        self.images.remove(&id);

        if let Some(at) = self.sent.iter().position(|&sent| sent == id) {
            self.sent.remove(at);
            self.leaving.push(id);
        }
    }

    pub fn jobs(&self, wanted: &[Shown]) -> Vec<Job> {
        let images = wanted
            .iter()
            .map(|shown| (shown.id, &self.images[&shown.id]));

        images
            .filter(|(_, image)| matches!(image.state, State::Known))
            .map(|(id, image)| Job::Decode(id, image.origin.clone()))
            .collect()
    }

    pub fn keep(&mut self, id: u32, origin: &Origin, decoded: Option<Sendable>) {
        if let Some(image) = self.images.get_mut(&id)
            && image.origin == *origin
        {
            image.state = decoded.map_or(State::Broken, State::Loaded);
        }
    }

    pub fn is_broken(&self, id: u32) -> bool {
        self.images
            .get(&id)
            .is_none_or(|image| matches!(image.state, State::Broken))
    }

    pub fn is_ready(&self, shown: Shown) -> bool {
        self.images
            .get(&shown.id)
            .is_some_and(|image| image.placed == Some(shown))
    }

    pub fn is_behind(&self) -> bool {
        self.is_behind
    }

    pub fn send(&mut self, wanted: &Wanted, out: &mut impl Write) -> io::Result<()> {
        self.drop_unwanted(wanted);

        let mut size_left = FRAME_SIZE_MAX;
        self.is_behind = !self.continue_upload(&mut size_left, out)?;

        if self.is_behind {
            return out.flush();
        }

        self.delete_leaving(out)?;

        for &shown in wanted.shown.iter().chain(&wanted.near) {
            if let State::Loaded(Sendable { pixels, .. }) = self.images[&shown.id].state {
                if !self.make_room(pixels, shown.id, wanted, out)? {
                    continue;
                }

                self.start_upload(shown.id);
                self.is_behind = !self.continue_upload(&mut size_left, out)?;

                if self.is_behind {
                    break;
                }
            }

            self.place(shown, out)?;
        }

        out.flush()
    }

    fn delete_leaving(&mut self, out: &mut impl Write) -> io::Result<()> {
        for id in self.leaving.drain(..) {
            out.write_all(delete_command(id).as_bytes())?;
        }

        Ok(())
    }

    fn start_upload(&mut self, id: u32) {
        let image = self.images.get_mut(&id).expect("a known image");

        if let State::Loaded(Sendable { data, pixels }) =
            mem::replace(&mut image.state, State::Known)
        {
            image.state = State::Sent { pixels };

            self.sent.push(id);
            self.upload = Some(Upload::new(id, data));
        }
    }

    fn continue_upload(&mut self, size_left: &mut usize, out: &mut impl Write) -> io::Result<bool> {
        let Some(upload) = &mut self.upload else {
            return Ok(true);
        };

        let size = upload.write_some(*size_left, out)?;
        *size_left = size_left.saturating_sub(size);

        if upload.is_done() {
            self.upload = None;
        }

        Ok(self.upload.is_none())
    }

    fn drop_unwanted(&mut self, wanted: &Wanted) {
        for (id, image) in &mut self.images {
            if matches!(image.state, State::Loaded(_)) && !wanted.has(*id) {
                image.state = State::Known;
            }
        }
    }

    fn place(&mut self, shown: Shown, out: &mut impl Write) -> io::Result<()> {
        let image = self.images.get_mut(&shown.id).expect("a known image");
        let is_sent = matches!(image.state, State::Sent { .. });

        if is_sent && image.placed != Some(shown) {
            out.write_all(shown.place_command().as_bytes())?;
            image.placed = Some(shown);
        }

        Ok(())
    }

    fn make_room(
        &mut self,
        pixels: u64,
        id: u32,
        wanted: &Wanted,
        out: &mut impl Write,
    ) -> io::Result<bool> {
        self.delete_until_room(pixels, |sent| !wanted.has(sent), out)?;

        if !wanted.is_shown(id) {
            return Ok(self.has_room(pixels));
        }

        self.delete_until_room(pixels, |sent| !wanted.is_shown(sent), out)?;

        Ok(true)
    }

    fn delete_until_room(
        &mut self,
        pixels: u64,
        may_leave: impl Fn(u32) -> bool,
        out: &mut impl Write,
    ) -> io::Result<()> {
        while !self.has_room(pixels) {
            let Some(at) = self.sent.iter().position(|&id| may_leave(id)) else {
                break;
            };

            self.delete(at, out)?;
        }

        Ok(())
    }

    fn has_room(&self, pixels: u64) -> bool {
        let used: u64 = self.sent.iter().map(|id| self.pixels_of(*id)).sum();

        self.sent.len() < SENT_MAX && used + pixels <= SENT_PIXELS_MAX
    }

    fn pixels_of(&self, id: u32) -> u64 {
        match self.images[&id].state {
            State::Sent { pixels } => pixels,
            _ => 0,
        }
    }

    fn delete(&mut self, at: usize, out: &mut impl Write) -> io::Result<()> {
        let id = self.sent.remove(at);
        let image = self.images.get_mut(&id).expect("a known image");

        image.state = State::Known;
        image.placed = None;

        out.write_all(delete_command(id).as_bytes())
    }

    pub fn delete_sent(&mut self, out: &mut impl Write) -> io::Result<()> {
        if let Some(upload) = self.upload.take() {
            upload.give_up(out)?;
        }

        self.delete_leaving(out)?;

        while !self.sent.is_empty() {
            self.delete(0, out)?;
        }

        out.flush()
    }
}

pub fn image_id(number: u32) -> u32 {
    assert!(number > 0);
    assert!(number <= IMAGES_MAX);

    (process::id() & IMAGES_MAX) << NUMBER_BITS | number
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

pub fn check_terminal() -> io::Result<()> {
    if can_show_pictures() {
        return Ok(());
    }

    Err(io::Error::other(
        "this terminal can't show pictures, Rex, Ghostty and kitty can",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        cols: 80,
        wide_cols: 80,
        rows: 40,
        cell_ratio: 0.5,
        wraps_code: false,
    };

    fn picture(name: &str) -> Picture {
        let file = Address::File(name.to_owned());
        let picture = Picture::new(file.clone(), file, String::new());

        _ = picture.dark.found.set(Found::Picture {
            size: (160, 80),
            fetched: None,
        });

        picture
    }

    fn album(count: usize) -> (Album, Vec<Shown>) {
        let mut album = Album::new(true);

        let shown = (0..count).map(|nth| {
            album
                .show(&picture(&format!("{nth}.png")), ROOM)
                .expect("a picture")
        });
        let shown = shown.collect();

        (album, shown)
    }

    fn load(album: &mut Album, shown: Shown, pixels: u64) {
        for job in album.jobs(&[shown]) {
            let Job::Decode(id, origin) = job else {
                panic!("a picture, not {job:?}");
            };
            let data = "AAAA".to_owned();

            album.keep(id, &origin, Some(Sendable { data, pixels }));
        }
    }

    fn sent(album: &mut Album, shown: &[Shown], near: &[Shown]) -> String {
        let wanted = Wanted {
            shown: shown.to_vec(),
            near: near.to_vec(),
        };

        let mut out = Vec::new();
        album.send(&wanted, &mut out).expect("sent");

        String::from_utf8(out).expect("escape codes are text")
    }

    #[test]
    fn a_picture_is_sent_once_and_placed_again_for_a_new_size() {
        let (mut album, all) = album(1);
        let shown = all[0];
        assert_eq!((shown.cols, shown.rows), (20, 5));
        assert_eq!(sent(&mut album, &[shown], &[]), "");

        load(&mut album, shown, 1);
        let first = sent(&mut album, &[shown], &[]);
        assert!(first.contains("a=t"));
        assert!(first.contains(",c=20,r=5,"));
        assert!(album.is_ready(shown));
        assert_eq!(sent(&mut album, &[shown], &[]), "");

        let smaller = Shown {
            cols: 10,
            rows: 3,
            ..shown
        };
        assert!(!album.is_ready(smaller));

        let again = sent(&mut album, &[smaller], &[]);
        assert!(!again.contains("a=t"));
        assert!(again.contains(",c=10,r=3,"));
        assert!(album.jobs(&all).is_empty());
    }

    #[test]
    fn only_so_many_pictures_stay_in_the_terminal() {
        let (mut album, all) = album(SENT_MAX + 2);

        for (nth, &shown) in all.iter().enumerate() {
            load(&mut album, shown, 1);
            let has_deleted = sent(&mut album, &[shown], &[]).contains("a=d");

            assert_eq!(has_deleted, nth >= SENT_MAX);
            assert!(album.sent.len() <= SENT_MAX);
        }

        assert!(!album.is_ready(all[0]));
        assert_eq!(album.jobs(&all[..3]).len(), 2);
    }

    #[test]
    fn a_picture_near_the_screen_never_replaces_a_shown_one() {
        let (mut album, all) = album(3);
        let half = SENT_PIXELS_MAX / 2;
        all.iter().for_each(|&shown| load(&mut album, shown, half));

        sent(&mut album, &all[..1], &all[1..]);
        assert_eq!(album.sent, [all[0].id, all[1].id]);
        assert_eq!(sent(&mut album, &all[..1], &all[1..]), "");
        assert!(album.jobs(&all).is_empty());

        sent(&mut album, &[all[0], all[2]], &all[1..2]);
        assert_eq!(album.sent, [all[0].id, all[2].id]);

        sent(&mut album, &all, &[]);
        assert_eq!(album.jobs(&all).len(), 1);
    }

    #[test]
    fn a_large_picture_is_sent_over_several_frames() {
        let (mut album, all) = album(3);

        for job in album.jobs(&all[..2]) {
            if let Job::Decode(id, origin) = job {
                let data = "A".repeat(FRAME_SIZE_MAX * 5 / 4);
                album.keep(id, &origin, Some(Sendable { data, pixels: 1 }));
            }
        }

        let first = sent(&mut album, &all, &[]);
        assert!(album.is_behind());
        assert!(!album.is_ready(all[0]));
        assert!(first.contains(&format!("a=t,f=100,t=d,i={}", all[0].id)));

        album.leaving.push(1234);
        let second = sent(&mut album, &all[1..], &[]);
        assert!(!album.is_ready(all[0]));
        assert!(second.contains("m=0;"));
        assert!(second.find("m=0;") < second.find("a=d,d=I,i=1234"));

        let mut out = Vec::new();
        album.delete_sent(&mut out).expect("deleted");
        let out = String::from_utf8(out).expect("escape codes are text");

        assert!(out.starts_with("\x1b_Gq=2,m=0;\x1b\\"));
        assert_eq!(out.matches("a=d").count(), 2);
        assert!(album.sent.is_empty());

        album.leaving.push(1234);
        let mut out = Vec::new();
        album.delete_sent(&mut out).expect("deleted");
        assert!(String::from_utf8(out).is_ok_and(|out| out.contains("i=1234")));
    }

    #[test]
    fn what_is_no_longer_wanted_is_not_kept() {
        let (mut album, all) = album(2);
        load(&mut album, all[0], 1);

        sent(&mut album, &all[1..], &[]);
        assert_eq!(album.jobs(&all).len(), 2);

        let gone = Origin::File(picture("x.png").dark, None);
        album.keep(all[0].id, &gone, None);
        assert!(!album.is_broken(all[0].id));
    }

    #[test]
    fn forgotten_pictures_are_freed_and_their_ids_not_used_again() {
        let (mut album, all) = album(2);
        load(&mut album, all[0], 1);
        sent(&mut album, &all, &[]);

        album.forget_pictures();
        assert!(album.images.is_empty());
        assert!(album.sent.is_empty());

        let next = album.show(&picture("0.png"), ROOM).expect("a picture");
        assert!(all.iter().all(|shown| shown.id != next.id));

        let left = sent(&mut album, &[next], &[]);
        assert!(left.contains(&format!("a=d,d=I,i={}", all[0].id)));
        assert_eq!(left.matches("a=d").count(), 1);
    }

    #[test]
    fn diagrams_in_old_colors_are_freed() {
        let drawing = |svg: &str| Drawing {
            svg: svg.to_owned(),
            size: (160, 80),
        };

        let mut album = Album::new(true);
        album.keep_diagram(7, Ok(drawing("old")));
        assert!(album.show_diagram(1, ROOM).is_none());

        let shown = album.show_diagram(7, ROOM).expect("known").expect("drawn");
        load(&mut album, shown, 1);
        sent(&mut album, &[shown], &[]);

        album.forget_diagrams();
        album.keep_diagram(7, Ok(drawing("new")));
        assert_eq!(album.images.len(), 1);

        let fresh = album.show_diagram(7, ROOM).expect("known").expect("drawn");
        assert_ne!(fresh.id, shown.id);
        assert!(sent(&mut album, &[fresh], &[]).contains(&format!("a=d,d=I,i={}", shown.id)));

        album.keep(fresh.id, &Origin::Diagram(Arc::new(drawing("old"))), None);
        assert!(!album.is_broken(fresh.id));
    }

    #[test]
    fn a_broken_picture_has_no_cells() {
        let (mut album, all) = album(1);
        let jobs = album.jobs(&all);
        let [Job::Decode(id, origin)] = jobs.as_slice() else {
            panic!("one picture, not {jobs:?}");
        };

        album.keep(*id, origin, None);
        assert!(album.is_broken(*id));

        assert_eq!(album.show(&picture("0.png"), ROOM), None);
    }
}
