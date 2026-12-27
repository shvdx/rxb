use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use text::base64;

use super::{
    Pages,
    layout::{Layout, Part, Pixels},
    wire::Ask,
};
use crate::{
    img::{
        album::{IMAGES_MAX, SENT_PIXELS_MAX, image_id},
        kitty::{Upload, delete_command},
    },
    workers::Workers,
};

const NEAR_PAGES: usize = 2;
const SLOW_TIME: Duration = Duration::from_millis(300);
const FILE_START: &str = "tty-graphics-protocol-";

pub struct Store {
    workers: Workers<Ask, io::Result<Vec<u8>>>,
    width: u32,
    states: BTreeMap<usize, State>,

    leaving: Vec<usize>,
    placed: Vec<(u32, usize)>,
    files: Vec<PathBuf>,
}

enum State {
    Asked(Instant),
    Drawn(Vec<u8>),
    Sent,
    Failed(String),
}

impl Store {
    pub fn new(pages: Pages) -> Store {
        let pages = Mutex::new(pages);

        Store::drawn_by(move |ask| {
            let mut pages = pages.lock().unwrap_or_else(PoisonError::into_inner);

            pages.draw(*ask)
        })
    }

    pub fn drawn_by(draw: impl Fn(&Ask) -> io::Result<Vec<u8>> + Send + Sync + 'static) -> Store {
        Store {
            workers: Workers::with_threads(1, draw),
            width: 0,
            states: BTreeMap::new(),

            leaving: Vec::new(),
            placed: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn want(&mut self, layout: &Layout, at: u64, is_down: bool) {
        if self.width != layout.width() {
            self.width = layout.width();
            self.forget(|_, _| true);
        }

        let wanted = wanted(layout, at, is_down);
        self.forget(|page, state| !matches!(state, State::Failed(_)) && !wanted.contains(&page));

        for &page in &wanted {
            self.states
                .entry(page)
                .or_insert_with(|| State::Asked(Instant::now()));
        }

        let is_asked = |page: &usize| matches!(self.states[page], State::Asked(_));
        let asks = wanted.into_iter().filter(is_asked).map(|page| Ask {
            page: page as u32,
            width: self.width,
        });

        self.workers.want(asks.collect());
    }

    fn forget(&mut self, is_unwanted: impl Fn(usize, &State) -> bool) {
        let states = &mut self.states;

        for (page, state) in states.extract_if(.., |page, state| is_unwanted(*page, state)) {
            if matches!(state, State::Sent) {
                self.leaving.push(page);
            }
        }
    }

    pub fn take_done(&mut self) -> bool {
        let done = self.workers.take_done();
        let has_news = !done.is_empty();

        for (ask, drawn) in done {
            let state = self.states.get_mut(&(ask.page as usize));

            let Some(state) = state.filter(|_| ask.width == self.width) else {
                continue;
            };

            *state = match drawn {
                Some(Ok(png)) => State::Drawn(png),
                Some(Err(err)) => State::Failed(err.to_string()),
                None => State::Failed("it is damaged".to_owned()),
            };
        }

        has_news
    }

    pub fn is_busy(&self) -> bool {
        let mut states = self.states.values();

        states.any(|state| matches!(state, State::Asked(_)))
    }

    pub fn note(&self, page: usize) -> Option<String> {
        match self.states.get(&page)? {
            State::Asked(asked_at) if asked_at.elapsed() >= SLOW_TIME => {
                Some(format!("page {} is being drawn", page + 1))
            }
            State::Failed(reason) => Some(format!("can't show page {}: {reason}", page + 1)),
            _ => None,
        }
    }

    pub fn send(&mut self, out: &mut dyn Write) -> io::Result<()> {
        for page in self.leaving.drain(..) {
            let id = id_of(page);

            self.placed.retain(|(placed, _)| *placed != id);
            out.write_all(delete_command(id).as_bytes())?;
        }

        for (page, state) in &mut self.states {
            if let State::Drawn(png) = state {
                let file = if is_remote() { None } else { file_of(png) };

                match file {
                    Some(file) => {
                        out.write_all(send_file(id_of(*page), &file).as_bytes())?;
                        self.files.push(file);
                    }
                    None => send_whole(id_of(*page), png, out)?,
                }

                *state = State::Sent;
            }
        }

        out.flush()
    }

    pub fn place(
        &mut self,
        layout: &Layout,
        at: u64,
        covered: Pixels,
        out: &mut dyn Write,
    ) -> io::Result<()> {
        let mut commands = String::new();
        let mut placed = Vec::new();

        for page in layout.seen(at) {
            if !matches!(self.states.get(&page), Some(State::Sent)) {
                continue;
            }

            let parts = layout.part(page, at).into_iter();
            let parts = parts.flat_map(|part| part.around(covered));

            for (nth, part) in parts.enumerate() {
                commands += &place_command(id_of(page), nth + 1, part, layout);
                placed.push((id_of(page), nth + 1));
            }
        }

        for (id, nth) in self.placed.iter().filter(|old| !placed.contains(old)) {
            commands += &format!("\x1b_Ga=d,d=i,i={id},p={nth},q=2\x1b\\");
        }

        self.placed = placed;
        out.write_all(commands.as_bytes())?;
        out.flush()
    }

    pub fn leave(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.workers.want(Vec::new());
        self.forget(|_, _| true);

        let sent = self.send(out);

        for file in self.files.drain(..) {
            _ = fs::remove_file(file);
        }

        sent
    }
}

fn wanted(layout: &Layout, at: u64, is_down: bool) -> Vec<usize> {
    let seen = layout.seen(at);

    let after = |step: usize| Some(seen.end + step - 1).filter(|page| *page < layout.count());
    let before = |step: usize| seen.start.checked_sub(step);

    let near = (1..=NEAR_PAGES).flat_map(|step| {
        if is_down {
            [after(step), before(step)]
        } else {
            [before(step), after(step)]
        }
    });

    let mut left = SENT_PIXELS_MAX;
    let has_room = |page: &usize| {
        let room = left.checked_sub(layout.pixels(*page));
        left = room.unwrap_or(0);

        room.is_some()
    };

    seen.clone()
        .chain(near.flatten())
        .take_while(has_room)
        .collect()
}

fn id_of(page: usize) -> u32 {
    image_id((page % IMAGES_MAX as usize) as u32 + 1)
}

fn is_remote() -> bool {
    env::var_os("SSH_CONNECTION").is_some()
}

fn file_of(png: &[u8]) -> Option<PathBuf> {
    let mut file = tempfile::Builder::new()
        .prefix(FILE_START)
        .suffix(".png")
        .tempfile()
        .ok()?;
    file.write_all(png).ok()?;

    file.into_temp_path().keep().ok()
}

fn send_file(id: u32, file: &Path) -> String {
    let name = base64(file.as_os_str().as_encoded_bytes());

    format!("\x1b_Ga=t,f=100,t=t,i={id},q=2;{name}\x1b\\")
}

fn send_whole(id: u32, png: &[u8], mut out: &mut dyn Write) -> io::Result<()> {
    let mut upload = Upload::new(id, base64(png));
    upload.write_some(usize::MAX, &mut out)?;

    Ok(())
}

fn place_command(id: u32, nth: usize, part: Part, layout: &Layout) -> String {
    let Part {
        from: (from_x, from_y),
        to,
    } = part;
    let cell = layout.cell;

    let row = to.y / cell.height + 1;
    let col = to.x / cell.width + 1;

    format!(
        "\x1b[{row};{col}H\x1b_Ga=p,i={id},p={nth},x={from_x},y={from_y},w={},h={},X={},Y={},\
         z=-1,C=1,q=2\x1b\\",
        to.width,
        to.height,
        to.x % cell.width,
        to.y % cell.height,
    )
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, mpsc::channel},
        thread,
    };

    use ratatui::layout::Rect;

    use super::*;
    use crate::pdf::layout::CellSize;

    const CELL: CellSize = CellSize {
        width: 10,
        height: 20,
    };
    const NOWHERE: Pixels = Pixels {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    fn layout(cols: u16) -> Layout {
        Layout::new(&[(1.0, 1.0); 9], Rect::new(1, 1, cols, 20), CELL)
    }

    fn settled(store: &mut Store, layout: &Layout, at: u64) -> String {
        let started_at = Instant::now();
        let mut out = Vec::new();

        loop {
            assert!(started_at.elapsed() < Duration::from_secs(10));

            store.want(layout, at, true);
            store.take_done();
            store.send(&mut out).expect("sent");
            store.place(layout, at, NOWHERE, &mut out).expect("placed");

            if !store.is_busy() {
                break;
            }

            thread::sleep(Duration::from_millis(1));
        }

        String::from_utf8(out).expect("text")
    }

    #[test]
    fn a_page_is_sent_once_and_then_only_moved() {
        let layout = layout(40);
        let mut store = Store::drawn_by(|_| Ok(b"png".to_vec()));

        let first = settled(&mut store, &layout, 0);
        assert_eq!(first.matches("a=t").count(), 3);
        assert!(first.contains(&format!("a=p,i={},p=1,x=0,y=0,", id_of(0))));

        let mut files = store.files.clone();
        assert_eq!(files.len(), 3);
        assert!(files.iter().all(|file| file.exists()));

        let moved = settled(&mut store, &layout, 7);
        assert!(!moved.contains("a=t"));
        assert!(moved.contains(",y=7,"));

        let far = settled(&mut store, &layout, layout.end());
        assert_eq!(far.matches("a=d,d=I").count(), 3);
        files.clone_from(&store.files);

        let mut out = Vec::new();
        store.leave(&mut out).expect("left");
        assert_eq!(String::from_utf8_lossy(&out).matches("a=d,d=I").count(), 3);
        assert!(files.iter().all(|file| !file.exists()));
    }

    #[test]
    fn a_part_that_is_gone_is_taken_away() {
        let layout = layout(40);
        let mut store = Store::drawn_by(|_| Ok(b"png".to_vec()));
        settled(&mut store, &layout, 0);

        let popup = layout.pixels_of(Rect::new(9, 5, 9, 5));
        let mut out = Vec::new();
        store.place(&layout, 0, popup, &mut out).expect("placed");
        assert_eq!(store.placed.len(), 4);

        out.clear();
        store.place(&layout, 0, NOWHERE, &mut out).expect("placed");

        let out = String::from_utf8(out).expect("text");
        assert_eq!(out.matches("a=p").count(), 1);
        assert_eq!(out.matches("a=d,d=i").count(), 3);
    }

    #[test]
    fn another_width_draws_again_and_an_old_answer_is_dropped() {
        let (go, gate) = channel();
        let gate = Mutex::new(gate);
        let widths = Arc::new(Mutex::new(Vec::new()));
        let asked = Arc::clone(&widths);

        let mut store = Store::drawn_by(move |ask| {
            gate.lock().expect("a gate").recv().expect("a go");
            asked.lock().expect("a list").push(ask.width);

            Ok(b"png".to_vec())
        });

        store.want(&layout(40), 0, true);
        thread::sleep(Duration::from_millis(20));
        store.want(&layout(30), 0, true);
        (0..9).for_each(|_| go.send(()).expect("sent"));

        let sent = settled(&mut store, &layout(30), 0);
        assert_eq!(sent.matches("a=t").count(), 4);
        assert_eq!(*widths.lock().expect("a list"), [400, 300, 300, 300, 300]);
    }

    #[test]
    fn a_page_that_failed_says_why_and_is_not_drawn_again() {
        let layout = layout(40);
        let count = Arc::new(Mutex::new(0));
        let counted = Arc::clone(&count);

        let mut store = Store::drawn_by(move |ask| {
            if ask.page > 0 {
                return Ok(b"png".to_vec());
            }

            *counted.lock().expect("a count") += 1;
            Err(io::Error::other("it is damaged"))
        });

        for at in [0, layout.end(), 0] {
            settled(&mut store, &layout, at);
        }

        let note = store.note(0);
        assert_eq!(note.as_deref(), Some("can't show page 1: it is damaged"));
        assert_eq!(store.note(1), None);
        assert_eq!(*count.lock().expect("a count"), 1);
    }

    #[test]
    fn what_is_near_is_wanted_in_the_order_of_reading() {
        let layout = layout(40);
        let at = 420 * 4;

        assert_eq!(layout.seen(at), 4..5);
        assert_eq!(wanted(&layout, at, true), [4, 5, 3, 6, 2]);
        assert_eq!(wanted(&layout, at, false), [4, 3, 5, 2, 6]);
        assert_eq!(wanted(&layout, 0, false), [0, 1, 2]);
        assert_eq!(wanted(&layout, layout.end(), true), [8, 7, 6]);
    }

    #[test]
    fn no_more_is_wanted_than_the_terminal_keeps() {
        let cell = CellSize {
            width: 40,
            height: 80,
        };
        let layout = Layout::new(&[(1.0, 1.0); 9], Rect::new(1, 1, 100, 60), cell);

        let wanted = wanted(&layout, 0, true);
        let pixels: u64 = wanted.iter().map(|&page| layout.pixels(page)).sum();

        assert!(!wanted.is_empty());
        assert!(wanted.len() < 3);
        assert!(pixels <= SENT_PIXELS_MAX);
    }
}
