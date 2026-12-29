use std::{
    fs,
    io::{self, Write},
    mem, panic,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal, Frame, Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    crossterm::{
        cursor::{MoveTo, Show},
        event::{
            DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
            Event,
        },
        execute,
        style::Print,
        terminal::{
            BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, EnterAlternateScreen,
            LeaveAlternateScreen, disable_raw_mode, enable_raw_mode, size,
        },
    },
    layout::Rect,
    style::Stylize,
};
use theme::Events;

use crate::{
    Contents, Document, browser,
    hex::view::View as HexView,
    json::view::View as JsonView,
    notices::Notices,
    pdf::view::View as PdfView,
    sheet::{FRAME, REFRESH},
    view::View,
    workers::is_working,
};

const FRAME_EVENTS_MAX: usize = 1000;
const BEHIND_MAX: usize = 20;
const MOUSE_EVENTS: &str = "\x1b[?1002h\x1b[?1006h";

pub enum Go {
    Nowhere,
    To(Opened),
    Again(Opened),
    Browse(String),
    Edit(PathBuf, u32),
    Back,
    Quit,
}

pub enum Opened {
    Page(Box<View>),
    Json(Box<JsonView>),
    Pdf(Box<PdfView>),
    Hex(Box<HexView>),
}

pub trait Screen {
    fn area(&self) -> Rect;
    fn resized(&mut self, cols: u16, rows: u16);

    fn update(&mut self, out: &mut dyn Write) -> io::Result<()>;
    fn draw(&mut self, frame: &mut Frame);

    fn place_pictures(&mut self, _: &mut dyn Write) -> io::Result<()> {
        Ok(())
    }

    fn handle(&mut self, event: Event) -> Go;
    fn reload(&mut self) -> Go;

    fn frame_left(&self, drawn_at: Instant) -> Duration {
        FRAME.saturating_sub(drawn_at.elapsed())
    }

    fn wait(&self) -> Duration;
    fn take_news(&mut self) -> bool;
    fn notices(&mut self) -> &mut Notices;

    fn leave(&mut self, out: &mut dyn Write) -> io::Result<()>;
}

impl Opened {
    pub fn new(document: Document) -> Opened {
        let Document {
            input,
            contents,
            at,
        } = document;

        match contents {
            Contents::Page { blocks, shape } => {
                Opened::Page(Box::new(View::of(input, blocks, shape)))
            }
            Contents::Json(tree) => Opened::Json(Box::new(JsonView::new(input, tree, at))),
            Contents::Pdf(pages) => Opened::Pdf(Box::new(PdfView::new(input, pages))),
            Contents::Hex(bytes) => Opened::Hex(Box::new(HexView::new(input, bytes))),
        }
    }

    pub fn arrive(&mut self, is_first: bool, area: Rect) {
        match self {
            Opened::Page(view) => view.is_first = is_first,
            Opened::Json(view) => view.is_first = is_first,
            Opened::Pdf(view) => view.is_first = is_first,
            Opened::Hex(view) => view.is_first = is_first,
        }

        self.screen().resized(area.width, area.height);
    }

    pub fn again(mut self, is_first: bool, area: Rect) -> Go {
        self.arrive(is_first, area);
        self.screen().notices().say("reloaded".green());

        Go::Again(self)
    }

    pub fn screen(&mut self) -> &mut dyn Screen {
        match self {
            Opened::Page(view) => view.as_mut(),
            Opened::Json(view) => view.as_mut(),
            Opened::Pdf(view) => view.as_mut(),
            Opened::Hex(view) => view.as_mut(),
        }
    }
}

pub fn run(document: Document) -> io::Result<()> {
    let mut opened = Opened::new(document);

    theme::watch_end();
    theme::take_keyboard()?;
    ratatui::try_init()?;
    let_go_on_panic();

    let result = execute!(io::stdout(), Clear(ClearType::All), EnableBracketedPaste)
        .and_then(|()| take_mouse())
        .and_then(|()| event_loop(&mut opened));

    let deleted = opened.screen().leave(&mut io::stdout());
    let released = let_go();
    let restored = ratatui::try_restore();

    result.and(deleted).and(released).and(restored)
}

fn let_go_on_panic() {
    let hook = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        if is_working() {
            return;
        }

        _ = let_go();
        hook(info);
    }));
}

fn let_go() -> io::Result<()> {
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)
}

fn take_mouse() -> io::Result<()> {
    if cfg!(windows) {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), Print(MOUSE_EVENTS))
    }
}

fn event_loop(opened: &mut Opened) -> io::Result<()> {
    let mut events = Events::start()?;

    let (cols, rows) = size()?;
    opened.screen().resized(cols, rows);

    let mut terminal = empty_terminal(opened.screen().area())?;
    let mut behind: Vec<Opened> = Vec::new();

    while !theme::is_asked_to_end() {
        let view = opened.screen();
        view.update(&mut io::stdout())?;
        draw_at_once(&mut terminal, view)?;

        match next_go(&mut events, view)? {
            Go::Nowhere => {}
            Go::To(next) => {
                view.leave(&mut io::stdout())?;

                if behind.len() == BEHIND_MAX {
                    behind.remove(0);
                }

                behind.push(mem::replace(opened, next));
            }
            Go::Again(next) => {
                view.leave(&mut io::stdout())?;
                *opened = next;
            }
            Go::Browse(address) => browse(&address, view.notices()),
            Go::Edit(file, line) => {
                events.settle()?;
                edit(opened, &file, line)?;

                terminal = empty_terminal(opened.screen().area())?;
            }
            Go::Back => {
                if let Some(mut previous) = behind.pop() {
                    view.leave(&mut io::stdout())?;

                    let area = view.area();
                    previous.screen().resized(area.width, area.height);
                    *opened = previous;
                }
            }
            Go::Quit => break,
        }
    }

    events.settle()
}

fn empty_terminal(area: Rect) -> io::Result<DefaultTerminal> {
    execute!(io::stdout(), MoveTo(0, 0), Clear(ClearType::FromCursorDown))?;

    Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Fixed(area),
        },
    )
}

fn draw_at_once(terminal: &mut DefaultTerminal, view: &mut dyn Screen) -> io::Result<()> {
    execute!(io::stdout(), BeginSynchronizedUpdate)?;

    let drawn = draw(terminal, view).and_then(|()| view.place_pictures(&mut io::stdout()));
    let shown = execute!(io::stdout(), EndSynchronizedUpdate);

    drawn.and(shown)
}

fn draw(terminal: &mut DefaultTerminal, view: &mut dyn Screen) -> io::Result<()> {
    if terminal.get_frame().area() != view.area() {
        *terminal = empty_terminal(view.area())?;
    }

    terminal.draw(|frame| view.draw(frame)).map(|_| ())
}

fn next_go(events: &mut Events, view: &mut dyn Screen) -> io::Result<Go> {
    let drawn_at = Instant::now();

    let Some(event) = next_event(events, view)? else {
        return Ok(Go::Nowhere);
    };

    let mut go = view.handle(event);

    for _ in 0..FRAME_EVENTS_MAX {
        if !matches!(go, Go::Nowhere) {
            break;
        }

        let wait = view.frame_left(drawn_at);
        let Some(event) = events.next(wait)? else {
            break;
        };

        go = view.handle(event);
    }

    Ok(go)
}

fn next_event(events: &mut Events, view: &mut dyn Screen) -> io::Result<Option<Event>> {
    let drawn_in = theme::tints();

    while !theme::is_asked_to_end() {
        let wait = view.wait();

        if let Some(event) = events.next(wait)? {
            return Ok(Some(event));
        }

        if view.take_news() || theme::tints() != drawn_in {
            break;
        }

        if wait == REFRESH {
            events.ask_again()?;
        }
    }

    Ok(None)
}

fn browse(address: &str, notices: &mut Notices) {
    notices.say(match browser::open(address) {
        Ok(()) => format!("opened {address}").green(),
        Err(err) => format!("can't open the link: {err}").red(),
    });
}

fn edit(opened: &mut Opened, file: &Path, line: u32) -> io::Result<()> {
    let changed_at = || fs::metadata(file).and_then(|found| found.modified()).ok();
    let before = changed_at();

    let view = opened.screen();
    view.leave(&mut io::stdout())?;
    let_go()?;
    execute!(io::stdout(), LeaveAlternateScreen, Show)?;
    disable_raw_mode()?;

    let edited = editor::edit(file, Some(line));

    enable_raw_mode()?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        Clear(ClearType::All),
        EnableBracketedPaste
    )?;
    take_mouse()?;

    let (cols, rows) = size()?;
    view.resized(cols, rows);

    if changed_at() != before
        && let Go::Again(next) = view.reload()
    {
        *opened = next;
    }

    if let Err(err) = edited {
        opened.screen().notices().say(err.to_string().red());
    }

    Ok(())
}
