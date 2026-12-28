use std::{
    env,
    io::{self, BufReader},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

mod bands;
mod draw;
mod fonts;
mod glide;
mod layout;
mod limits;
mod size;
mod store;
pub mod view;
mod wire;

pub use draw::draw_pdf;

use crate::img::decode::FILE_SIZE_MAX;
use bands::{PICTURE_SIZE_MAX, Picture, picture_in};
use limits::Stop;
use size::{PAGES_MAX, SIZE_BYTES, sizes_in};
use wire::{Ask, WIRE_VERSION, read_answer, write_bytes};

pub const DRAW_COMMAND: &str = "draw-pdf";
const DAMAGED: &str = "it is damaged";

pub struct Pages {
    start: fn() -> io::Result<Command>,
    bytes: Vec<u8>,

    artist: Option<Artist>,
    sizes: Vec<(f32, f32)>,
}

struct Artist {
    child: Child,
    asks: Option<ChildStdin>,
    answers: BufReader<ChildStdout>,
    has_drawn: bool,
}

impl Pages {
    pub fn open(bytes: Vec<u8>) -> io::Result<Pages> {
        Pages::open_with(own_program, bytes)
    }

    fn open_with(start: fn() -> io::Result<Command>, bytes: Vec<u8>) -> io::Result<Pages> {
        if bytes.len() as u64 > FILE_SIZE_MAX {
            return Err(io::Error::other("this PDF is too large"));
        }

        let (artist, sizes) = Artist::start(start, &bytes)?;

        Ok(Pages {
            start,
            bytes,

            artist: Some(artist),
            sizes,
        })
    }

    pub fn sizes(&self) -> &[(f32, f32)] {
        &self.sizes
    }

    pub fn draw(&mut self, ask: Ask) -> io::Result<Picture> {
        assert!((ask.page as usize) < self.sizes.len());
        assert!(ask.width > 0);

        if let Some(artist) = self.artist.take() {
            let may_be_worn = artist.has_drawn;
            let drawn = self.drawn_by(artist, ask);

            if drawn.is_ok() || !may_be_worn {
                return drawn?;
            }
        }

        let (artist, _) = Artist::start(self.start, &self.bytes)?;

        self.drawn_by(artist, ask)?
    }

    fn drawn_by(&mut self, mut artist: Artist, ask: Ask) -> io::Result<io::Result<Picture>> {
        match artist.answer(ask) {
            Ok(drawn) => {
                artist.has_drawn = true;
                self.artist = Some(artist);

                Ok(drawn.map_err(io::Error::other))
            }
            Err(_) => Err(artist.end()),
        }
    }
}

impl Artist {
    fn start(
        start: fn() -> io::Result<Command>,
        bytes: &[u8],
    ) -> io::Result<(Artist, Vec<(f32, f32)>)> {
        let mut child = start()?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => io::Error::other(Stop::Replaced.reason()),
                _ => err,
            })?;

        let asks = child.stdin.take();
        let answers = child.stdout.take().expect("a piped stdout");

        let mut artist = Artist {
            child,
            asks,
            answers: BufReader::new(answers),
            has_drawn: false,
        };

        match artist.read_sizes(bytes) {
            Ok(sizes) => Ok((artist, sizes.map_err(io::Error::other)?)),
            Err(_) => Err(artist.end()),
        }
    }

    fn read_sizes(&mut self, bytes: &[u8]) -> io::Result<Result<Vec<(f32, f32)>, String>> {
        write_bytes(self.asks()?, bytes)?;

        let sizes = match read_answer(&mut self.answers, (PAGES_MAX * SIZE_BYTES) as u64)? {
            Ok(sizes) => sizes,
            Err(reason) => return Ok(Err(reason)),
        };

        let sizes = sizes_in(&sizes).ok_or(io::ErrorKind::InvalidData)?;

        Ok(Ok(sizes))
    }

    fn answer(&mut self, ask: Ask) -> io::Result<Result<Picture, String>> {
        ask.write(self.asks()?)?;

        let answer = match read_answer(&mut self.answers, PICTURE_SIZE_MAX)? {
            Ok(answer) => answer,
            Err(reason) => return Ok(Err(reason)),
        };

        let picture = picture_in(answer).ok_or(io::ErrorKind::InvalidData)?;

        Ok(Ok(picture))
    }

    fn asks(&mut self) -> io::Result<&mut ChildStdin> {
        self.asks
            .as_mut()
            .ok_or_else(|| io::ErrorKind::BrokenPipe.into())
    }

    fn end(&mut self) -> io::Error {
        self.asks = None;
        _ = self.child.kill();

        let status = match self.child.wait() {
            Ok(status) => status,
            Err(err) => return err,
        };

        let reason = match status.code().and_then(Stop::of) {
            Some(stop) => stop.reason(),
            None => DAMAGED,
        };

        io::Error::other(reason)
    }
}

impl Drop for Artist {
    fn drop(&mut self) {
        self.end();
    }
}

fn own_program() -> io::Result<Command> {
    let program = if cfg!(target_os = "linux") {
        PathBuf::from("/proc/self/exe")
    } else {
        env::current_exe()?
    };

    let mut command = Command::new(program);
    command.args([DRAW_COMMAND, WIRE_VERSION]);

    Ok(command)
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };

    use super::*;

    const ASK: Ask = Ask { page: 0, width: 9 };

    fn shell(script: &str) -> io::Result<Command> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);

        Ok(command)
    }

    fn reason(start: fn() -> io::Result<Command>) -> String {
        let opened = Pages::open_with(start, b"%PDF-".to_vec());

        opened.err().expect("no pages").to_string()
    }

    #[test]
    fn what_ended_the_drawing_is_the_reason() {
        assert_eq!(reason(|| shell("exit 101")), "it is damaged");
        assert_eq!(reason(|| shell("kill -9 $$")), "it is damaged");
        assert_eq!(reason(|| shell("exit 41")), Stop::Slow.reason());
        assert_eq!(reason(|| shell("exit 42")), Stop::Large.reason());
        assert_eq!(reason(|| shell("exit 43")), Stop::Replaced.reason());
        assert_eq!(reason(|| shell("exit 2")), Stop::Replaced.reason());
        assert_eq!(
            reason(|| Ok(Command::new("/gone/rxb"))),
            Stop::Replaced.reason()
        );
    }

    #[test]
    fn an_answer_that_makes_no_sense_ends_it_at_once() {
        let started_at = Instant::now();

        for start in [
            || shell("printf 'hello, this is no answer'; sleep 60"),
            || shell(r"printf '\000\377\377\377\377\377\377\377\377'; sleep 60"),
            || shell(r"printf '\000\003\000\000\000\000\000\000\000abc'; sleep 60"),
        ] {
            assert_eq!(reason(start), "it is damaged");
        }

        assert!(started_at.elapsed() < Duration::from_secs(20));
    }

    const ONE_PAGE: &str = r"head -c 13 > /dev/null
        printf '\000\010\000\000\000\000\000\000\000\000\000\200\077\000\000\200\077'";

    #[test]
    fn a_page_that_ends_a_new_artist_is_not_tried_again() {
        let mut pages = Pages::open_with(|| shell(ONE_PAGE), b"%PDF-".to_vec()).expect("a page");
        assert_eq!(pages.sizes(), [(1.0, 1.0)]);

        pages.start = || panic!("a second start");
        let failed = pages.draw(ASK).expect_err("nothing is drawn");
        assert_eq!(failed.to_string(), DAMAGED);

        pages.start = || shell("head -c 13 > /dev/null; exit 41");
        let slow = pages.draw(ASK).expect_err("nothing is drawn");
        assert_eq!(slow.to_string(), Stop::Slow.reason());
    }

    #[test]
    fn a_page_that_ends_an_artist_after_others_is_tried_again() {
        const DRAWN: &str = r"head -c 8 > /dev/null
            printf '\000\013\000\000\000\000\000\000\000'
            printf '\001\000\000\000\001\000\000\000abc'";
        static STARTS: AtomicUsize = AtomicUsize::new(0);

        let start = || {
            STARTS.fetch_add(1, Ordering::Relaxed);
            shell(&format!("{ONE_PAGE}; {DRAWN}"))
        };
        let mut pages = Pages::open_with(start, b"%PDF-".to_vec()).expect("a page");

        for starts in 1..=3 {
            assert_eq!(pages.draw(ASK).expect("a page").colors, b"abc");
            assert_eq!(STARTS.load(Ordering::Relaxed), starts);
        }
    }
}
