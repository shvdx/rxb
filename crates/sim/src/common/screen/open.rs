use std::{
    io, mem, thread,
    time::{Duration, Instant},
};

use crate::common::{
    button::Usage,
    device::{self, Device},
    finger::Finger,
    keys::Keys,
    prompt::print,
    screen::{
        errands::{Done, Errand, Errands},
        input::{Action, Event, Input},
        pane::Pane,
        phone::Phone,
        toolbar::Tool,
    },
    typist::Typist,
};

const TICK: Duration = Duration::from_millis(8);
const SENT_TICK: Duration = Duration::from_millis(1);
const STILL: Duration = Duration::from_millis(100);
const LAST_SEND: Duration = Duration::from_millis(50);
const STATE_CHECK: Duration = Duration::from_secs(1);
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(60);

enum End {
    Left,
    ShutDown,
}

struct Hand {
    finger: Finger,

    held: Option<Usage>,
    is_silent: bool,
    buttons: Vec<(Usage, bool)>,

    keys: Keys,
    typist: Typist,
    errands: Errands,
}

impl Hand {
    fn new(device: &Device, phone: &Phone) -> Hand {
        Hand {
            finger: Finger::default(),

            held: None,
            is_silent: false,
            buttons: Vec::new(),

            keys: phone.keys(),
            typist: Typist::new(phone.clipboard(device)),
            errands: Errands::new(device),
        }
    }

    fn point(&mut self, event: Event, phone: &mut Phone, pane: &mut Pane) -> io::Result<()> {
        let now = Instant::now();
        let Some(point) = pane.point_of(event) else {
            return Ok(());
        };

        match event.action {
            Action::Press => {
                let tool = pane.tool_at(event);
                pane.clear_note();

                if let Some(tool) = tool {
                    self.use_tool(tool, pane);
                } else if let Some(usage) = pane.button_at(event) {
                    self.hold(Some(usage), pane);
                } else if pane.is_on_screen(event) {
                    self.finger.press(point, phone.home_edge(point)?, now);
                }
            }
            Action::Drag => self.finger.drag(point, now),
            Action::Release => {
                self.hold(None, pane);
                self.finger.release(point, now);
            }
            Action::Wheel { right, down } => {
                if let Some((right, down)) = pane.rows_on_phone(right, down)
                    && pane.is_on_screen(event)
                {
                    self.finger.scroll(point, right, down, now);
                }
            }
        }

        Ok(())
    }

    fn use_tool(&mut self, tool: Tool, pane: &mut Pane) {
        match tool {
            Tool::Button(usage) => self.hold(Some(usage), pane),
            Tool::Errand(errand) => self.errands.add(errand),
        }
    }

    fn hold(&mut self, button: Option<Usage>, pane: &mut Pane) {
        if let Some(held) = self.held.take()
            && !held.is_switch
        {
            self.buttons.push((held, false));
        }

        if let Some(usage) = button {
            if usage.is_switch {
                self.is_silent = !self.is_silent;
            }

            let is_down = !usage.is_switch || !self.is_silent;
            self.buttons.push((usage, is_down));
        }

        self.held = button;
        pane.show_pressed(button);
    }

    fn let_go(&mut self, pane: &mut Pane) {
        self.hold(None, pane);
        self.finger.lift();

        self.typist.forget();
        self.typist.strokes(self.keys.lift());
    }

    fn act(&mut self, phone: &mut Phone, pane: &mut Pane) -> bool {
        let now = Instant::now();
        let touches = self.finger.touches(now);
        let buttons = mem::take(&mut self.buttons);

        let strokes = self.typist.ready(now).unwrap_or_else(|err| {
            pane.show_error(format!("no paste: {err}"));
            Vec::new()
        });

        let has_input = !touches.is_empty() || !buttons.is_empty() || !strokes.is_empty();

        if has_input && let Err(err) = phone.send(&touches, &buttons, &strokes) {
            pane.show_error(format!("no input: {err}"));
        }

        if let Some(error) = phone.input_error() {
            pane.show_error(format!("no input: {error}"));
        }

        self.show_errands(now, pane);

        has_input
    }

    fn finish(&mut self, phone: &mut Phone, pane: &mut Pane) -> io::Result<()> {
        self.let_go(pane);

        if self.act(phone, pane) {
            thread::sleep(LAST_SEND);
        }

        self.errands.finish()
    }

    fn show_errands(&mut self, now: Instant, pane: &mut Pane) {
        match self.errands.finished(now) {
            Some(Ok(Done::Saved)) => pane.show_done("Screenshot saved to Desktop"),
            Some(Ok(Done::Turned(turn))) => pane.show_turn(turn),
            Some(Ok(Done::Switched)) | None => {}
            Some(Err(err)) => pane.show_error(err.to_string()),
        }

        pane.show_errand(self.errands.current());
    }
}

pub fn run(device: &Device) -> io::Result<()> {
    let mut phone = Phone::connect(device)?;
    let mut pane = Pane::open(device, phone.skin()?)?;

    let result = show(device, &mut phone, &mut pane);
    let closed = pane.close();

    let end = result?;
    closed?;

    match end {
        End::Left => Ok(()),
        End::ShutDown => shut_down(device),
    }
}

fn shut_down(device: &Device) -> io::Result<()> {
    print(&format!("{} is shutting down\n", device.name))?;
    device::shut_down(device)?;

    print(&format!("{} is shut down\n", device.name))
}

fn show(device: &Device, phone: &mut Phone, pane: &mut Pane) -> io::Result<End> {
    let opened_at = Instant::now();
    let mut checked_at = Instant::now();
    let mut changed_at = Instant::now();

    let mut is_drawn = false;
    let mut is_prepared = false;

    let mut hand = Hand::new(device, phone);

    loop {
        if let Some(end) = take_inputs(&mut hand, phone, pane)? {
            hand.finish(phone, pane)?;

            return Ok(end);
        }

        hand.act(phone, pane);

        if checked_at.elapsed() >= STATE_CHECK {
            checked_at = Instant::now();

            if !phone.is_booted()? {
                return Err(io::Error::other(format!("{} shut down", device.name)));
            }
        }

        let wait = if pane.is_ready() { TICK } else { SENT_TICK };

        if phone.has_changed(wait)? {
            changed_at = Instant::now();
            is_drawn = false;
        }

        if let Some(turn) = phone.turn() {
            pane.show_turn(turn);
        }

        let is_still = changed_at.elapsed() >= STILL;

        if pane.refresh()? || pane.is_body_old() || (is_still && pane.is_soft()) {
            is_drawn = false;
        }

        if phone.size().is_none() && opened_at.elapsed() >= SCREEN_WAIT_MAX {
            return Err(io::Error::other(format!("{} shows no screen", device.name)));
        }

        if !is_drawn && pane.is_ready() {
            is_drawn = pane.draw(phone, is_still)?;
        }

        if is_drawn && phone.has_turned()? {
            hand.errands.add(Errand::Direction);
        }

        if is_drawn && !is_prepared {
            is_prepared = true;

            if let Err(err) = phone.keep_keyboard() {
                pane.show_error(format!("the on-screen keyboard hides: {err}"));
            }
        }
    }
}

fn take_inputs(hand: &mut Hand, phone: &mut Phone, pane: &mut Pane) -> io::Result<Option<End>> {
    for input in pane.inputs()? {
        match input {
            Input::Leave => return Ok(Some(End::Left)),
            Input::ShutDown if pane.is_asking() => return Ok(Some(End::ShutDown)),
            Input::ShutDown => pane.ask_to_shut_down(),
            Input::FocusLost => hand.typist.strokes(hand.keys.lift()),
            Input::Key(key) => hand.typist.strokes(hand.keys.take(key)),
            Input::Text(text) => hand.typist.paste(text),
            Input::Mouse(event) => hand.point(event, phone, pane)?,
        }
    }

    Ok(None)
}
