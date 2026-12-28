use std::{
    io::{self, Write},
    mem,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    crossterm::{
        event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEventKind},
        terminal::window_size,
    },
    layout::Rect,
    style::Stylize,
    text::Line,
};

use super::{
    Pages,
    glide::{GLIDE_FRAME, Glide},
    layout::{CellSize, Fit, Layout, Place},
    store::Store,
};
use crate::{
    Contents, Document,
    border::{Labels, border},
    help::{PDF_KEYS, draw_help, help_key},
    input::Input,
    notices::Notices,
    screen::{Go, Opened, Screen},
    sheet::{FRAME, REFRESH},
    view::PANE_MARGIN,
};

const HINTS: &[&str] = &["j/k", "]/[ page", "z whole page", "? help", "q quit"];
const PAGE_HINTS: &[&str] = &["j/k", "]/[ page", "z full width", "? help", "q quit"];
const HELP_HINTS: &[&str] = &["j/k", "esc close"];

const MOVING_BANDS: usize = 1;
const RESTING_BANDS: usize = 4;

const CELL: CellSize = CellSize {
    width: 8,
    height: 16,
};

pub struct View {
    input: Input,
    name: String,

    sizes: Vec<(f32, f32)>,
    store: Store,

    layout: Layout,
    fit: Fit,
    start: Option<Place>,

    area: Rect,
    glide: Glide,
    is_down: bool,
    updated_at: Instant,

    pub is_first: bool,
    pending_g: bool,

    help: Option<usize>,
    covered: Rect,
    notices: Notices,
}

impl View {
    pub fn new(input: Input, pages: Pages) -> View {
        let sizes = pages.sizes().to_vec();

        View::of(input, sizes, Store::new(pages))
    }

    fn of(input: Input, sizes: Vec<(f32, f32)>, store: Store) -> View {
        let layout = Layout::new(&sizes, Rect::default(), CELL, Fit::Width);

        View {
            name: input.name(),
            input,

            sizes,
            store,

            layout,
            fit: Fit::Width,
            start: None,

            area: Rect::default(),
            glide: Glide::default(),
            is_down: true,
            updated_at: Instant::now(),

            is_first: true,
            pending_g: false,

            help: None,
            covered: Rect::default(),
            notices: Notices::default(),
        }
    }

    fn lay_out(&mut self, cell: CellSize) {
        let place = match self.start.take() {
            Some(start) => start,
            None => self.layout.place(self.glide.target()),
        };

        let pane = self.area.inner(PANE_MARGIN);
        self.layout = Layout::new(&self.sizes, pane, cell, self.fit);

        self.glide.jump(self.layout.at(place));
    }

    fn labels(&self) -> Labels<'_> {
        let page = self.layout.page_at(self.glide.at()) + 1;

        let (back, hints): (&[&str], _) = match self.help {
            Some(_) => (&[], HELP_HINTS),
            None if self.is_first => (&[], self.hints()),
            None => (&["backspace back"], self.hints()),
        };

        Labels {
            name: &self.name,
            place: format!(" {page}/{} ", self.layout.count()),

            find: None,
            message: self.notices.message(),
            hints: [back, hints].concat(),
        }
    }

    fn hints(&self) -> &'static [&'static str] {
        match self.fit {
            Fit::Width => HINTS,
            Fit::Page => PAGE_HINTS,
        }
    }

    fn draw_notes(&self, frame: &mut Frame) {
        let at = self.glide.at();
        let column = self.layout.column;

        for page in self.layout.seen(at) {
            let note = self.store.note(page);

            let (Some(note), Some(part)) = (note, self.layout.part(page, at)) else {
                continue;
            };

            let row = part.to.y.div_ceil(self.layout.cell.height);
            let line = Rect {
                y: u16::try_from(row).unwrap_or(u16::MAX),
                height: 1,
                ..column
            };
            let note = text::clip(&note, column.width.into()).to_owned();
            let note = Line::styled(note, theme::muted()).centered();

            frame.render_widget(note, line.intersection(column));
        }
    }

    fn on_key(&mut self, key: KeyEvent) -> Go {
        let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

        if is_ctrl && key.code == KeyCode::Char('c') {
            return Go::Quit;
        }

        if let Some(top) = self.help {
            self.help = help_key(key, top);
            return Go::Nowhere;
        }

        let after_g = mem::take(&mut self.pending_g);

        match key.code {
            KeyCode::Char('d') if is_ctrl => self.scroll_half(1),
            KeyCode::Char('u') if is_ctrl => self.scroll_half(-1),
            _ if is_ctrl => {}

            KeyCode::Char('q') => return Go::Quit,
            KeyCode::Char('r') => return self.reload(),
            KeyCode::Backspace => return Go::Back,
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('e') => self.notices.say("a PDF can't be edited".red()),

            KeyCode::Char('j') | KeyCode::Down => self.scroll_rows(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_rows(-1),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.go_to(0),
            KeyCode::Char('G') | KeyCode::End => self.go_to(u64::MAX),
            KeyCode::Char(']') => self.go_to(self.layout.page_after(self.glide.target())),
            KeyCode::Char('[') => self.go_to(self.layout.page_before(self.glide.target())),
            KeyCode::Char('z') => self.change_fit(),
            _ => {}
        }

        Go::Nowhere
    }

    fn change_fit(&mut self) {
        let page = self.layout.page_at(self.glide.target());

        self.start = Some(self.layout.start_of(page));
        self.fit = match self.fit {
            Fit::Width => Fit::Page,
            Fit::Page => Fit::Width,
        };

        self.lay_out(self.layout.cell);
    }

    fn scroll_half(&mut self, half_count: i64) {
        self.scroll(half_count * i64::from(self.layout.view_height() / 2));
    }

    fn scroll_rows(&mut self, row_count: i64) {
        self.scroll(row_count * i64::from(self.layout.cell.height));
    }

    fn scroll(&mut self, pixels: i64) {
        self.is_down = pixels > 0;
        self.glide.go_by(pixels, self.layout.end(), Instant::now());
    }

    fn go_to(&mut self, target: u64) {
        self.is_down = target > self.glide.target();
        self.glide.go_to(target, self.layout.end(), Instant::now());
    }

    fn needs_frame(&self) -> bool {
        self.glide.is_moving() || self.store.has_unsent()
    }

    fn next_frame_in(&self) -> Duration {
        GLIDE_FRAME.saturating_sub(self.updated_at.elapsed())
    }
}

impl Screen for View {
    fn area(&self) -> Rect {
        self.area
    }

    fn resized(&mut self, cols: u16, rows: u16) {
        self.area = Rect::new(0, 0, cols, rows);
        self.lay_out(cell_size().unwrap_or(CELL));
    }

    fn update(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.updated_at = Instant::now();

        let reach = u64::from(self.layout.view_height()) * 2;
        self.glide.advance(self.updated_at, reach);

        self.store.want(&self.layout, self.glide.at(), self.is_down);

        let count_max = if self.glide.is_moving() {
            MOVING_BANDS
        } else {
            RESTING_BANDS
        };

        self.store.send(count_max, out)
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();

        frame.render_widget(border(self.labels(), area.width.into()), area);
        self.draw_notes(frame);

        self.covered = match &mut self.help {
            Some(top) => draw_help(frame, PDF_KEYS, top),
            None => Rect::default(),
        };
    }

    fn place_pictures(&mut self, out: &mut dyn Write) -> io::Result<()> {
        let covered = self.layout.cell.pixels_of(self.covered);

        self.store
            .place(&self.layout, self.glide.at(), covered, out)
    }

    fn handle(&mut self, event: Event) -> Go {
        match event {
            Event::Resize(cols, rows) => self.resized(cols, rows),
            Event::Key(key) if key.kind != KeyEventKind::Release => return self.on_key(key),
            Event::Mouse(mouse) if self.help.is_none() => match mouse.kind {
                MouseEventKind::ScrollDown => self.scroll_rows(1),
                MouseEventKind::ScrollUp => self.scroll_rows(-1),
                _ => {}
            },
            _ => {}
        }

        Go::Nowhere
    }

    fn reload(&mut self) -> Go {
        let document = match Document::again(&self.input) {
            Ok(document) => document,
            Err(err) => {
                self.notices.say(format!("can't reload: {err}").red());
                return Go::Nowhere;
            }
        };

        let mut opened = match document.contents {
            Contents::Pdf(pages) => {
                let mut view = View::new(document.input, pages);
                view.start = Some(self.layout.place(self.glide.target()));
                view.fit = self.fit;

                Opened::Pdf(Box::new(view))
            }
            _ => Opened::new(document),
        };

        opened.arrive(self.is_first, self.area);
        opened.screen().notices().say("reloaded".green());

        Go::Again(opened)
    }

    fn frame_left(&self, _: Instant) -> Duration {
        self.next_frame_in()
    }

    fn wait(&self) -> Duration {
        let wait = if self.needs_frame() {
            self.next_frame_in()
        } else if self.store.is_busy() {
            FRAME
        } else {
            REFRESH
        };

        wait.min(self.notices.time_left())
    }

    fn take_news(&mut self) -> bool {
        let has_news = self.store.take_done() || self.store.is_busy();

        self.notices.drop_old() || has_news || self.needs_frame()
    }

    fn notices(&mut self) -> &mut Notices {
        &mut self.notices
    }

    fn leave(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.store.leave(out)
    }
}

fn cell_size() -> Option<CellSize> {
    let size = window_size().ok()?;

    let width = u32::from(size.width.checked_div(size.columns)?);
    let height = u32::from(size.height.checked_div(size.rows)?);

    (width > 0 && height > 0).then_some(CellSize { width, height })
}

#[cfg(test)]
mod tests {
    use std::thread;

    use ratatui::{
        Terminal,
        backend::TestBackend,
        crossterm::event::{MouseEvent, MouseEventKind},
    };

    use super::*;
    use crate::pdf::bands::{Picture, RGB_BYTES};

    const COLS: u16 = 60;
    const ROWS: u16 = 22;

    fn view(page_count: usize) -> View {
        let store = Store::drawn_by(|ask| match ask.page {
            1 => Err(io::Error::other(format!(
                "it is damaged{}",
                " a lot".repeat(20)
            ))),
            _ => Ok(Picture {
                width: ask.width,
                height: ask.width,
                colors: vec![0; (ask.width * ask.width) as usize * RGB_BYTES],
            }),
        });
        let input = Input::of_file("folder/a.pdf".as_ref());

        let mut view = View::of(input, vec![(1.0, 1.0); page_count], store);
        view.area = Rect::new(0, 0, COLS, ROWS);
        view.lay_out(CELL);

        view
    }

    fn settle(view: &mut View) -> String {
        let started_at = Instant::now();
        let mut out = Vec::new();

        loop {
            assert!(started_at.elapsed() < Duration::from_secs(10));

            view.update(&mut out).expect("updated");
            view.place_pictures(&mut out).expect("placed");

            if !view.take_news() {
                break;
            }

            thread::sleep(Duration::from_millis(1));
        }

        String::from_utf8(out).expect("text")
    }

    fn draw(view: &mut View) -> String {
        let backend = TestBackend::new(view.area.width, view.area.height);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| view.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn press(view: &mut View, keys: &str) {
        for key in keys.chars() {
            let key = KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE);

            assert!(matches!(view.handle(Event::Key(key)), Go::Nowhere));
        }

        settle(view);
    }

    #[test]
    fn keys_and_the_wheel_scroll_and_stop_at_the_ends() {
        let mut view = view(5);
        assert_eq!(view.glide.at(), 0);

        press(&mut view, "k");
        assert_eq!(view.glide.at(), 0);

        press(&mut view, "jjk");
        assert_eq!(view.glide.at(), 16);

        press(&mut view, "G");
        assert_eq!(view.glide.at(), view.layout.end());
        press(&mut view, "gg");
        assert_eq!(view.glide.at(), 0);

        view.handle(Event::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 9,
            row: 9,
            modifiers: KeyModifiers::NONE,
        }));
        settle(&mut view);
        assert_eq!(view.glide.at(), 16);
    }

    #[test]
    fn brackets_go_from_page_to_page() {
        let mut view = view(5);
        let tops: Vec<u64> = (1..5).map(|page| page * 464).collect();

        press(&mut view, "]");
        assert_eq!(view.glide.at(), tops[0]);
        press(&mut view, "]]");
        assert_eq!(view.glide.at(), tops[2]);
        press(&mut view, "j[");
        assert_eq!(view.glide.at(), tops[2]);
        press(&mut view, "[[[[[");
        assert_eq!(view.glide.at(), 0);
        press(&mut view, "]]]]]]]");
        assert_eq!(view.glide.at(), view.layout.end());
    }

    #[test]
    fn z_shows_a_whole_page_and_back() {
        let mut view = view(5);
        press(&mut view, "]]jj");
        assert!(draw(&mut view).contains("z whole page"));

        press(&mut view, "z");
        assert_eq!(view.glide.at(), view.layout.at(view.layout.start_of(2)));
        assert_eq!(view.layout.seen(view.glide.at()), 2..3);
        assert!(draw(&mut view).contains("z full width"));

        press(&mut view, "]z");
        assert_eq!(view.layout.page_at(view.glide.at()), 3);
    }

    #[test]
    fn the_border_has_the_page_and_a_failed_page_its_reason() {
        let mut view = view(3);
        settle(&mut view);

        let screen = draw(&mut view);
        assert!(screen.contains("╭ a.pdf ─"), "{screen}");
        assert!(screen.contains("╰ 1/3 ─"), "{screen}");
        assert!(!screen.contains("can't show"), "{screen}");

        press(&mut view, "jjjjjjjjjjjjjjjjjjjj");
        let screen = draw(&mut view);
        assert!(screen.contains("╰ 2/3 ─"), "{screen}");
        assert!(screen.contains("│ can't show page 2: it is damaged a lot a lot"));
    }

    #[test]
    fn the_help_has_no_page_behind_it() {
        let mut view = view(3);
        let whole = settle(&mut view);
        assert!(!whole.contains("p=2"));

        press(&mut view, "?");
        assert!(draw(&mut view).contains("half a screen down / up"));
        assert!(settle(&mut view).contains("p=2"));

        press(&mut view, "j?");
        draw(&mut view);
        assert_eq!(view.glide.at(), 0);
        assert!(settle(&mut view).contains("a=d,d=i"));
    }

    #[test]
    fn a_new_size_keeps_the_page() {
        let mut view = view(9);
        let start = view.layout.at(view.layout.place(3000));
        view.glide.jump(start);
        let page = view.layout.page_at(start);

        for (cols, rows) in [(30, 10), (3, 2), (0, 0), (90, 40), (COLS, ROWS)] {
            view.area = Rect::new(0, 0, cols, rows);
            view.lay_out(CELL);
            settle(&mut view);

            if !view.area.is_empty() {
                draw(&mut view);
            }
        }

        assert_eq!(view.layout.page_at(view.glide.at()), page);
    }
}
