mod drawing;
mod layout;

use std::{
    io::{self, IsTerminal},
    panic, thread,
    time::{Duration, Instant},
};

use ratatui::crossterm::{
    cursor::{Hide, Show},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

use crate::common::{
    button::Usage,
    device::Device,
    prompt::print,
    screen::{
        errands::Errand,
        grid::Grid,
        input::{ASK_CELL, Event, Input, KEYS_OFF, KEYS_ON, MOUSE_OFF, MOUSE_ON, Reader},
        kitty::{CLEAR_IMAGES, SentImage, Way},
        labels::Status,
        pane::layout::Layout,
        skin::Skin,
        system,
        toolbar::{Item, Tool},
    },
    shape::Point,
    turn::Turn,
};

const CHECK_ID: u32 = 4;
const CHECK_WAIT_MAX: Duration = Duration::from_secs(1);
const READ_CHECK: Duration = Duration::from_millis(5);

const CELL_WAIT_MAX: Duration = Duration::from_millis(200);
const THEME_CHECK: Duration = Duration::from_secs(1);
const LAST_KEYS: Duration = Duration::from_millis(40);
const CLEAR_TEXT: &str = "\x1b[2J";

const DONE_NOTE: Duration = Duration::from_secs(2);
const QUESTION_NOTE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoteKind {
    Error,
    Done,
    Question,
}

#[derive(PartialEq, Eq)]
struct Note {
    kind: NoteKind,
    text: String,
    ends_at: Option<Instant>,
}

pub struct Pane {
    title: String,
    system: String,
    skin: Skin,
    tools: Vec<Item>,
    reader: Reader,

    grid: Grid,
    asked_at: Instant,
    colors_asked_at: Instant,
    turn: Turn,
    status: Status,

    pressed: Option<Usage>,
    errand: Option<Errand>,
    note: Option<Note>,

    layout: Option<Layout>,
    is_body_old: bool,

    is_soft: bool,
    moved_at: Option<Instant>,
    last_reduced: Vec<u8>,
    next_reduced: Vec<u8>,

    way: Way,
    sent: Vec<SentImage>,
    sent_count: u32,
}

impl Pane {
    pub fn open(device: &Device, skin: Skin, tools: Vec<Item>) -> io::Result<Pane> {
        if !io::stdout().is_terminal() {
            return Err(io::Error::other("the screen needs a terminal"));
        }

        let reader = Reader::open()?;
        let grid = reader.grid()?;

        enter()?;
        theme::load();

        let mut pane = Pane {
            title: device.name.clone(),
            system: device.runtime.clone(),
            skin,
            tools,
            reader,

            grid,
            asked_at: Instant::now(),
            colors_asked_at: Instant::now(),
            turn: Turn::Upright,
            status: Status::Starting,

            pressed: None,
            errand: None,
            note: None,

            layout: None,
            is_body_old: false,

            is_soft: false,
            moved_at: None,
            last_reduced: Vec::new(),
            next_reduced: Vec::new(),

            way: Way::Memory,
            sent: Vec::new(),
            sent_count: 0,
        };

        let checked = pane.check_images();
        let started = checked.and_then(|()| print(&format!("{MOUSE_ON}{KEYS_ON}")));

        match started.and_then(|()| pane.ask_cell()) {
            Ok(()) => Ok(pane),
            Err(err) => {
                pane.close()?;
                Err(err)
            }
        }
    }

    fn check_images(&mut self) -> io::Result<()> {
        for way in [Way::Memory, Way::Terminal] {
            self.way = way;

            if self.shows_images()? {
                return Ok(());
            }
        }

        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "this terminal can't show images, Rex, Ghostty and kitty can",
        ))
    }

    fn shows_images(&mut self) -> io::Result<bool> {
        let image = self.send(CHECK_ID, &[0; 4])?;
        print(&image.check_command())?;

        while !image.is_read(self.reader.answered()) {
            if image.is_older_than(CHECK_WAIT_MAX) {
                image.remove();

                return Ok(false);
            }

            thread::sleep(READ_CHECK);
            self.reader.read_answers()?;
        }

        Ok(true)
    }

    fn send(&mut self, id: u32, pixels: &[u8]) -> io::Result<SentImage> {
        self.sent_count += 1;
        self.reader.forget_answer(id);

        SentImage::new(self.way, id, self.sent_count, pixels)
    }

    fn ask_cell(&mut self) -> io::Result<()> {
        self.reader.forget_cell();
        self.asked_at = Instant::now();

        print(ASK_CELL)
    }

    pub fn inputs(&mut self) -> io::Result<Vec<Input>> {
        if system::is_asked_to_end() {
            return Ok(vec![Input::Leave]);
        }

        let cell = self.layout.as_ref().map(|layout| layout.cell);

        self.reader.inputs(cell.unwrap_or((1.0, 1.0)))
    }

    pub fn refresh(&mut self) -> io::Result<bool> {
        self.forget_read();
        self.end_note(Instant::now());
        self.follow_theme()?;

        let grid = self.reader.grid()?;

        if grid != self.grid {
            self.grid = grid;
            self.ask_cell()?;
        }

        let cell = grid.cell(self.reader.cell());
        let is_resized = self
            .layout
            .as_ref()
            .is_some_and(|layout| layout.cell != cell || layout.window != grid.size(cell));
        let is_late = self.sent.iter().any(SentImage::is_late);

        if is_resized || is_late {
            self.remove_sent();
            self.layout = None;
            print(&format!("{CLEAR_IMAGES}{CLEAR_TEXT}"))?;
        }

        Ok(is_resized || is_late)
    }

    fn forget_read(&mut self) {
        let answered = self.reader.answered();

        self.sent.retain(|image| !image.is_read(answered));
    }

    fn end_note(&mut self, now: Instant) {
        let ends_at = self.note.as_ref().and_then(|note| note.ends_at);

        if ends_at.is_some_and(|at| now >= at) {
            self.clear_note();
        }
    }

    fn follow_theme(&mut self) -> io::Result<()> {
        if let Some(reply) = self.reader.colors()
            && theme::update(&reply)
        {
            self.is_body_old = true;
        }

        if self.colors_asked_at.elapsed() < THEME_CHECK {
            return Ok(());
        }

        self.colors_asked_at = Instant::now();
        self.reader.forget_colors();

        print(theme::ASK_COLORS)
    }

    fn remove_sent(&mut self) {
        for image in self.sent.drain(..) {
            image.remove();
        }
    }

    pub fn tool_at(&self, event: Event) -> Option<Tool> {
        let layout = self.layout.as_ref()?;

        if self.note.is_some() || !layout.is_live {
            return None;
        }

        let index = layout.toolbar?.index_at(event.x, event.y)?;

        Some(self.tools[index].tool)
    }

    pub fn button_at(&self, event: Event) -> Option<Usage> {
        let layout = self.layout.as_ref()?;

        if layout.screen.has(event.x, event.y) {
            return None;
        }

        let at = layout.on_phone(event);

        self.skin.button_at(layout.position, at.x, at.y)
    }

    pub fn is_on_screen(&self, event: Event) -> bool {
        let layout = self.layout.as_ref();

        layout.is_some_and(|layout| layout.screen.has(event.x, event.y))
    }

    pub fn point_of(&self, event: Event) -> Option<Point> {
        let layout = self.layout.as_ref()?;
        let screen = self.skin.screen_at(layout.position);

        if screen.width < 1.0 || screen.height < 1.0 {
            return None;
        }

        let at = layout.on_phone(event);

        Some(Point {
            x: ((at.x - screen.x) / screen.width).clamp(0.0, 1.0),
            y: ((at.y - screen.y) / screen.height).clamp(0.0, 1.0),
        })
    }

    pub fn rows_on_phone(&self, right: f64, down: f64) -> Option<(f64, f64)> {
        let layout = self.layout.as_ref()?;
        let screen = self.skin.screen_at(layout.position);
        let (right, down) = layout.turn.move_on_phone(right, down);

        Some((
            right * layout.cell.1 / screen.width.max(1.0),
            down * layout.cell.1 / screen.height.max(1.0),
        ))
    }

    pub fn is_body_old(&self) -> bool {
        self.is_body_old
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn show_status(&mut self, status: Status) {
        if self.status != status {
            self.status = status;
            self.is_body_old = true;
        }
    }

    pub fn show_turn(&mut self, turn: Turn) {
        if self.turn != turn {
            self.turn = turn;
            self.is_body_old = true;
        }
    }

    pub fn show_pressed(&mut self, pressed: Option<Usage>) {
        if self.pressed != pressed {
            self.pressed = pressed;
            self.is_body_old = true;
        }
    }

    pub fn show_errand(&mut self, errand: Option<Errand>) {
        if self.errand != errand {
            self.errand = errand;
            self.is_body_old = true;
        }
    }

    pub fn show_error(&mut self, text: String) {
        self.set_note(Some(Note {
            kind: NoteKind::Error,
            text,
            ends_at: None,
        }));
    }

    pub fn show_done(&mut self, text: &str) {
        self.set_note(Some(Note {
            kind: NoteKind::Done,
            text: text.to_owned(),
            ends_at: Some(Instant::now() + DONE_NOTE),
        }));
    }

    pub fn ask_to_shut_down(&mut self) {
        self.set_note(Some(Note {
            kind: NoteKind::Question,
            text: format!("ctrl+q again shuts down {}", self.title),
            ends_at: Some(Instant::now() + QUESTION_NOTE),
        }));
    }

    pub fn is_asking(&self) -> bool {
        let note = self.note.as_ref();

        note.is_some_and(|note| note.kind == NoteKind::Question)
    }

    pub fn clear_note(&mut self) {
        self.set_note(None);
    }

    fn set_note(&mut self, note: Option<Note>) {
        if self.note != note {
            self.note = note;
            self.is_body_old = true;
        }
    }

    pub fn is_ready(&self) -> bool {
        let is_cell_known =
            self.reader.cell().is_some() || self.asked_at.elapsed() >= CELL_WAIT_MAX;

        self.sent.is_empty() && is_cell_known
    }

    pub fn is_soft(&self) -> bool {
        self.is_soft
    }

    pub fn close(&mut self) -> io::Result<()> {
        self.remove_sent();

        let quieted = print(KEYS_OFF);
        thread::sleep(LAST_KEYS);
        self.reader.discard();

        quieted.and(leave())
    }
}

fn enter() -> io::Result<()> {
    let previous = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        let _ = leave();
        previous(info);
    }));

    system::watch_hangup();
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, Hide)
}

fn leave() -> io::Result<()> {
    let cleared = print(&format!("{KEYS_OFF}{MOUSE_OFF}{CLEAR_IMAGES}"));
    let left = execute!(io::stdout(), Show, LeaveAlternateScreen);

    cleared.and(left).and(disable_raw_mode())
}
