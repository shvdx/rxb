use std::{
    io, mem, thread,
    time::{Duration, Instant},
};

use crate::{
    device::Device,
    errands::{Done, Errand, Errands},
    finger::{Finger, Touch},
    hid::Hid,
    input::{Action, Event, Input},
    keys::{Keys, Stroke},
    pane::Pane,
    screen::Screen,
    skin::{Skin, Usage},
    toolbar::Tool,
    typist::Typist,
};

const TICK: Duration = Duration::from_millis(8);
const SENT_TICK: Duration = Duration::from_millis(1);
const STILL: Duration = Duration::from_millis(100);
const LAST_SEND: Duration = Duration::from_millis(50);
const STATE_CHECK: Duration = Duration::from_secs(1);
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(60);

struct Hand {
    hid: Option<Hid>,
    finger: Finger,

    held: Option<Usage>,
    is_silent: bool,
    buttons: Vec<(Usage, bool)>,

    keys: Keys,
    typist: Typist,
    errands: Errands,
}

impl Hand {
    fn new(device: &Device) -> Hand {
        Hand {
            hid: None,
            finger: Finger::default(),

            held: None,
            is_silent: false,
            buttons: Vec::new(),

            keys: Keys::default(),
            typist: Typist::new(&device.udid),
            errands: Errands::new(device),
        }
    }

    fn take(&mut self, input: Input, screen: &Screen, pane: &mut Pane) -> io::Result<()> {
        match input {
            Input::Quit => {}
            Input::FocusLost => self.typist.strokes(self.keys.lift()),
            Input::Key(key) => self.typist.strokes(self.keys.take(key)),
            Input::Text(text) => self.typist.paste(text),
            Input::Mouse(event) => self.point(event, screen, pane)?,
        }

        Ok(())
    }

    fn point(&mut self, event: Event, screen: &Screen, pane: &mut Pane) -> io::Result<()> {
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
                    self.finger.press(point, screen.home_edge(point)?, now);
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

    fn act(&mut self, screen: &Screen, pane: &mut Pane) -> bool {
        let now = Instant::now();
        let touches = self.finger.touches(now);
        let buttons = mem::take(&mut self.buttons);

        let strokes = self.typist.ready(now).unwrap_or_else(|err| {
            pane.show_error(format!("no paste: {err}"));
            Vec::new()
        });

        let has_input = !touches.is_empty() || !buttons.is_empty() || !strokes.is_empty();

        if has_input && let Err(err) = self.send(screen, &touches, &buttons, &strokes) {
            self.hid = None;
            pane.show_error(format!("no input: {err}"));
        }

        if let Some(error) = self.hid.as_ref().and_then(Hid::error) {
            self.hid = None;
            pane.show_error(format!("no input: {error}"));
        }

        self.show_errands(now, pane);

        has_input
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

    fn send(
        &mut self,
        screen: &Screen,
        touches: &[Touch],
        buttons: &[(Usage, bool)],
        strokes: &[Stroke],
    ) -> io::Result<()> {
        let hid = match self.hid.take() {
            Some(hid) => hid,
            None => screen.input()?,
        };
        let hid = self.hid.insert(hid);

        for (usage, is_down) in buttons {
            hid.button(*usage, *is_down)?;
        }

        for touch in touches {
            hid.touch(*touch)?;
        }

        for stroke in strokes {
            hid.key(*stroke)?;
        }

        Ok(())
    }
}

pub fn run(device: &Device) -> io::Result<()> {
    let mut screen = Screen::connect(&device.udid)?;
    let skin = Skin::load(&screen.model()?)?;
    let mut pane = Pane::open(&device.name, &device.runtime, skin)?;

    let result = show(device, &mut screen, &mut pane);
    let closed = pane.close();

    result.and(closed)
}

fn show(device: &Device, screen: &mut Screen, pane: &mut Pane) -> io::Result<()> {
    let opened_at = Instant::now();
    let mut checked_at = Instant::now();
    let mut changed_at = Instant::now();
    let mut is_drawn = false;
    let mut is_prepared = false;
    let mut hand = Hand::new(device);

    loop {
        for input in pane.inputs()? {
            if input == Input::Quit {
                hand.let_go(pane);

                if hand.act(screen, pane) {
                    thread::sleep(LAST_SEND);
                }

                return hand.errands.finish();
            }

            hand.take(input, screen, pane)?;
        }

        hand.act(screen, pane);

        if checked_at.elapsed() >= STATE_CHECK {
            checked_at = Instant::now();

            if !screen.is_booted()? {
                return Err(io::Error::other(format!("{} shut down", device.name)));
            }
        }

        let wait = if pane.is_ready() { TICK } else { SENT_TICK };

        if screen.has_changed(wait)? {
            changed_at = Instant::now();
            is_drawn = false;
        }

        let is_still = changed_at.elapsed() >= STILL;

        if pane.refresh()? || pane.is_body_old() || (is_still && pane.is_soft()) {
            is_drawn = false;
        }

        if screen.size().is_none() && opened_at.elapsed() >= SCREEN_WAIT_MAX {
            return Err(io::Error::other(format!("{} shows no screen", device.name)));
        }

        if !is_drawn && pane.is_ready() {
            is_drawn = pane.draw(screen, is_still)?;
        }

        if is_drawn && screen.has_turned()? {
            hand.errands.add(Errand::Direction);
        }

        if is_drawn && !is_prepared {
            is_prepared = true;

            if let Err(err) = screen.keep_keyboard() {
                pane.show_error(format!("the on-screen keyboard hides: {err}"));
            }
        }
    }
}
