use std::{io, mem, panic, time::Instant};

use ratatui::{
    DefaultTerminal, Terminal, TerminalOptions, Viewport,
    backend::CrosstermBackend,
    crossterm::{
        cursor::MoveTo,
        event::{
            DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
            Event,
        },
        execute,
        style::Print,
        terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, size},
    },
    layout::Rect,
};
use theme::Events;

use crate::{
    Document,
    sheet::{FRAME, REFRESH},
    view::View,
    workers::is_working,
};

const FRAME_EVENTS_MAX: usize = 1000;
const BEHIND_MAX: usize = 20;
const MOUSE_EVENTS: &str = "\x1b[?1002h\x1b[?1006h";

pub enum Go {
    Nowhere,
    To(Box<View>),
    Again(Box<View>),
    Browse(String),
    Back,
    Quit,
}

pub fn run(document: Document) -> io::Result<()> {
    let mut view = View::of(document);

    theme::watch_end();
    ratatui::try_init()?;
    let_go_on_panic();

    let result = execute!(io::stdout(), Clear(ClearType::All), EnableBracketedPaste)
        .and_then(|()| take_mouse())
        .and_then(|()| event_loop(&mut view));

    let deleted = view.sheet.leave(&mut io::stdout());
    let released = let_go();
    let restored = ratatui::try_restore();

    result.and(deleted).and(released).and(restored)
}

fn take_mouse() -> io::Result<()> {
    if cfg!(windows) {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), Print(MOUSE_EVENTS))
    }
}

fn let_go() -> io::Result<()> {
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)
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

fn event_loop(view: &mut View) -> io::Result<()> {
    let mut events = Events::start()?;

    let (cols, rows) = size()?;
    view.resized(cols, rows);
    let mut terminal = empty_terminal(view.area)?;
    let mut behind: Vec<View> = Vec::new();

    while !theme::is_asked_to_end() {
        view.update(&mut io::stdout())?;
        draw_at_once(&mut terminal, view)?;

        let drawn_at = Instant::now();

        let Some(event) = next_event(&mut events, view)? else {
            continue;
        };
        let mut go = view.handle(event);

        for _ in 0..FRAME_EVENTS_MAX {
            if !matches!(go, Go::Nowhere) {
                break;
            }

            let wait = FRAME.saturating_sub(drawn_at.elapsed());
            let Some(event) = events.next(wait)? else {
                break;
            };
            go = view.handle(event);
        }

        match go {
            Go::Nowhere => {}
            Go::To(next) => {
                view.sheet.leave(&mut io::stdout())?;

                if behind.len() == BEHIND_MAX {
                    behind.remove(0);
                }

                behind.push(mem::replace(view, *next));
            }
            Go::Again(next) => {
                view.sheet.leave(&mut io::stdout())?;
                *view = *next;
            }
            Go::Browse(address) => view.browse(&address),
            Go::Back => {
                if let Some(mut previous) = behind.pop() {
                    view.sheet.leave(&mut io::stdout())?;

                    previous.resized(view.area.width, view.area.height);
                    *view = previous;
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

fn next_event(events: &mut Events, view: &mut View) -> io::Result<Option<Event>> {
    let drawn_in = theme::tints();

    while !theme::is_asked_to_end() {
        let wait = view
            .sheet
            .wait()
            .min(view.notices.time_left())
            .min(view.drag_wait());

        if let Some(event) = events.next(wait)? {
            return Ok(Some(event));
        }

        let has_news = view.sheet.take_done() || view.sheet.album.is_behind();
        let has_news = view.notices.drop_old() || has_news;
        let has_news = view.scroll_drag() || has_news;

        if has_news || theme::tints() != drawn_in {
            break;
        }

        if wait == REFRESH {
            events.ask_again()?;
        }
    }

    Ok(None)
}

fn draw_at_once(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    execute!(io::stdout(), BeginSynchronizedUpdate)?;

    let drawn = draw(terminal, view);
    let shown = execute!(io::stdout(), EndSynchronizedUpdate);

    drawn.and(shown)
}

fn draw(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    if terminal.get_frame().area() != view.area {
        *terminal = empty_terminal(view.area)?;
    }

    terminal.draw(|frame| view.draw(frame)).map(|_| ())
}
