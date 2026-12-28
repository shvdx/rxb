use std::{
    collections::BTreeMap,
    env,
    io::{self, Write},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use super::{
    DAMAGED, Pages,
    bands::{BANDS_MAX, Band, Picture},
    layout::{Layout, Part, Pixels},
    wire::Ask,
};
use crate::{
    img::{
        album::{IMAGES_MAX, SENT_PIXELS_MAX, image_id},
        kitty::delete_command,
    },
    workers::Workers,
};

const NEAR_PAGES: usize = 2;
const SLOW_TIME: Duration = Duration::from_millis(300);
const PAGE_IDS: usize = (IMAGES_MAX / BANDS_MAX) as usize;

pub struct Store {
    workers: Workers<Ask, io::Result<Vec<Band>>>,
    drawings: BTreeMap<usize, Drawing>,

    order: Vec<usize>,
    leaving: Vec<u32>,
    placed: Vec<(u32, usize)>,
}

struct Drawing {
    wish: u32,
    state: State,
}

enum State {
    Asked(Instant),
    Drawn { bands: Vec<Band>, sent: usize },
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

    pub fn drawn_by(draw: impl Fn(&Ask) -> io::Result<Picture> + Send + Sync + 'static) -> Store {
        Store {
            workers: Workers::with_threads(1, move |ask| draw(ask)?.bands(is_remote())),
            drawings: BTreeMap::new(),

            order: Vec::new(),
            leaving: Vec::new(),
            placed: Vec::new(),
        }
    }

    pub fn want(&mut self, layout: &Layout, at: u64, is_down: bool) {
        let wanted = wanted(layout, at, is_down);

        self.forget(|page, Drawing { wish, state }| {
            let is_failed = matches!(state, State::Failed(_));
            let is_kept = is_failed || wanted.contains(&page);

            *wish != layout.wish(page) || !is_kept
        });

        for &page in &wanted {
            self.drawings.entry(page).or_insert_with(|| Drawing {
                wish: layout.wish(page),
                state: State::Asked(Instant::now()),
            });
        }

        self.order = wanted;

        let asks = self.order.iter().filter_map(|page| {
            let Drawing { wish, state } = &self.drawings[page];

            matches!(state, State::Asked(_)).then_some(Ask {
                page: *page as u32,
                width: *wish,
            })
        });

        self.workers.want(asks.collect());
    }

    fn forget(&mut self, is_unwanted: impl Fn(usize, &Drawing) -> bool) {
        let drawings = &mut self.drawings;

        for (page, drawing) in drawings.extract_if(.., |page, drawing| is_unwanted(*page, drawing))
        {
            if let State::Drawn { sent, .. } = drawing.state {
                self.leaving.extend(ids_of(page, sent));
            }
        }
    }

    pub fn take_done(&mut self) -> bool {
        let done = self.workers.take_done();
        let has_news = !done.is_empty();

        for (ask, drawn) in done {
            let drawing = self.drawings.get_mut(&(ask.page as usize));

            let Some(drawing) = drawing.filter(|drawing| drawing.wish == ask.width) else {
                continue;
            };

            drawing.state = match drawn {
                Some(Ok(bands)) => State::Drawn { bands, sent: 0 },
                Some(Err(err)) => State::Failed(err.to_string()),
                None => State::Failed(DAMAGED.to_owned()),
            };
        }

        has_news
    }

    pub fn is_busy(&self) -> bool {
        let mut drawings = self.drawings.values();

        drawings.any(|drawing| matches!(drawing.state, State::Asked(_)))
    }

    pub fn has_unsent(&self) -> bool {
        let mut drawings = self.drawings.values();

        drawings.any(
            |drawing| matches!(&drawing.state, State::Drawn { bands, sent } if *sent < bands.len()),
        )
    }

    pub fn note(&self, page: usize) -> Option<String> {
        match &self.drawings.get(&page)?.state {
            State::Asked(asked_at) if asked_at.elapsed() >= SLOW_TIME => {
                Some(format!("page {} is being drawn", page + 1))
            }
            State::Failed(reason) => Some(format!("can't show page {}: {reason}", page + 1)),
            _ => None,
        }
    }

    pub fn send(&mut self, count_max: usize, out: &mut dyn Write) -> io::Result<()> {
        for id in self.leaving.drain(..) {
            self.placed.retain(|(placed, _)| *placed != id);
            out.write_all(delete_command(id).as_bytes())?;
        }

        let mut left = count_max;

        for &page in &self.order {
            let Some(drawing) = self.drawings.get_mut(&page) else {
                continue;
            };

            match next_commands(page, &mut drawing.state, &mut left) {
                Ok(commands) => out.write_all(&commands)?,
                Err(err) => {
                    if let State::Drawn { sent, .. } = drawing.state {
                        self.leaving.extend(ids_of(page, sent));
                    }

                    drawing.state = State::Failed(err.to_string());
                }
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
            let drawing = self.drawings.get(&page).map(|drawing| &drawing.state);

            let Some(State::Drawn { sent, .. }) = drawing else {
                continue;
            };

            for (band, part) in layout.band_parts(page, at) {
                if band as usize >= *sent {
                    break;
                }

                let id = id_of(page, band as usize);

                for (nth, part) in part.around(covered).into_iter().enumerate() {
                    commands += &place_command(id, nth + 1, part, layout);
                    placed.push((id, nth + 1));
                }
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

        self.send(0, out)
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

fn next_commands(page: usize, state: &mut State, left: &mut usize) -> io::Result<Vec<u8>> {
    let mut commands = Vec::new();

    if let State::Drawn { bands, sent } = state {
        for band in bands.iter_mut().skip(*sent).take(*left) {
            commands.extend(band.command(id_of(page, *sent))?);

            *sent += 1;
            *left -= 1;
        }
    }

    Ok(commands)
}

fn ids_of(page: usize, count: usize) -> impl Iterator<Item = u32> {
    (0..count).map(move |band| id_of(page, band))
}

fn id_of(page: usize, band: usize) -> u32 {
    assert!(band < BANDS_MAX as usize);

    let number = (page % PAGE_IDS) as u32 * BANDS_MAX + band as u32;

    image_id(number + 1)
}

fn is_remote() -> bool {
    env::var_os("SSH_CONNECTION").is_some()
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
    use crate::pdf::{
        bands::RGB_BYTES,
        layout::{CellSize, Fit},
    };

    const CELL: CellSize = CellSize {
        width: 10,
        height: 20,
    };
    const CELL_LARGE: CellSize = CellSize {
        width: 17,
        height: 34,
    };
    const NOWHERE: Pixels = Pixels {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    fn layout(cols: u16) -> Layout {
        Layout::new(
            &[(1.0, 1.0); 9],
            Rect::new(1, 1, cols, 20),
            CELL,
            Fit::Width,
        )
    }

    fn picture(ask: &Ask) -> io::Result<Picture> {
        let (width, height) = (ask.width, ask.width);

        Ok(Picture {
            width,
            height,
            colors: vec![0; (width * height) as usize * RGB_BYTES],
        })
    }

    fn settled(store: &mut Store, layout: &Layout, at: u64) -> String {
        let started_at = Instant::now();
        let mut out = Vec::new();

        loop {
            assert!(started_at.elapsed() < Duration::from_secs(10));

            store.want(layout, at, true);
            store.take_done();
            store.send(1, &mut out).expect("sent");
            store.place(layout, at, NOWHERE, &mut out).expect("placed");

            if !store.is_busy() && !store.has_unsent() {
                break;
            }

            thread::sleep(Duration::from_millis(1));
        }

        String::from_utf8(out).expect("text")
    }

    #[test]
    fn a_page_is_sent_once_and_then_only_moved() {
        let layout = layout(40);
        let mut store = Store::drawn_by(picture);

        let first = settled(&mut store, &layout, 0);
        assert_eq!(first.matches("a=t").count(), 3);
        assert!(first.contains(&format!("a=p,i={},p=1,x=0,y=0,", id_of(0, 0))));

        let moved = settled(&mut store, &layout, 7);
        assert!(!moved.contains("a=t"));
        assert!(moved.contains(",y=7,"));

        let far = settled(&mut store, &layout, layout.end());
        assert_eq!(far.matches("a=d,d=I").count(), 3);

        let mut out = Vec::new();
        store.leave(&mut out).expect("left");
        assert_eq!(String::from_utf8_lossy(&out).matches("a=d,d=I").count(), 3);
        assert!(store.drawings.is_empty());
    }

    #[test]
    fn a_large_page_is_sent_band_by_band() {
        let layout = Layout::new(
            &[(1.0, 1.0)],
            Rect::new(1, 1, 100, 60),
            CELL_LARGE,
            Fit::Width,
        );
        let mut store = Store::drawn_by(picture);
        store.want(&layout, 0, true);

        while !store.take_done() {
            thread::sleep(Duration::from_millis(1));
        }

        let mut counts = Vec::new();

        while store.has_unsent() {
            let mut out = Vec::new();
            store.send(1, &mut out).expect("sent");
            assert_eq!(String::from_utf8_lossy(&out).matches("a=t").count(), 1);

            store.place(&layout, 0, NOWHERE, &mut out).expect("placed");
            counts.push(store.placed.len());
        }

        assert_eq!(counts, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_part_that_is_gone_is_taken_away() {
        let layout = layout(40);
        let mut store = Store::drawn_by(picture);
        settled(&mut store, &layout, 0);

        let popup = layout.cell.pixels_of(Rect::new(9, 5, 9, 5));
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

            picture(ask)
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
                return picture(ask);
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
        let layout = Layout::new(&[(1.0, 1.0); 9], Rect::new(1, 1, 100, 60), cell, Fit::Width);

        let wanted = wanted(&layout, 0, true);
        let pixels: u64 = wanted.iter().map(|&page| layout.pixels(page)).sum();

        assert!(!wanted.is_empty());
        assert!(wanted.len() < 3);
        assert!(pixels <= SENT_PIXELS_MAX);
    }
}
