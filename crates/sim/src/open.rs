use std::{
    io, mem, thread,
    time::{Duration, Instant},
};

use crate::{
    device::Device,
    finger::{Finger, Touch},
    hid::Hid,
    input::{Event, Input},
    pane::Pane,
    screen::Screen,
    skin::{Skin, Usage},
};

const TICK: Duration = Duration::from_millis(8);
const SENT_TICK: Duration = Duration::from_millis(1);
const STILL: Duration = Duration::from_millis(100);
const LAST_SEND: Duration = Duration::from_millis(50);
const STATE_CHECK: Duration = Duration::from_secs(1);
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Hand {
    hid: Option<Hid>,
    finger: Finger,

    held: Option<Usage>,
    is_silent: bool,
    buttons: Vec<(Usage, bool)>,
}

impl Hand {
    fn take(&mut self, event: Event, pane: &mut Pane) {
        let now = Instant::now();
        let Some(point) = pane.point_of(event) else {
            return;
        };

        match event.input {
            Input::Quit => {}
            Input::Press => {
                pane.show_note(None);

                if let Some(usage) = pane.button_at(event) {
                    self.hold(Some(usage), pane);
                } else if pane.is_on_screen(event) {
                    self.finger.press(point, now);
                }
            }
            Input::Drag => self.finger.drag(point, now),
            Input::Release => {
                self.hold(None, pane);
                self.finger.release(point, now);
            }
            Input::Wheel { right, down } => {
                if let Some(row) = pane.row_size()
                    && pane.is_on_screen(event)
                {
                    self.finger.scroll(point, right * row.x, down * row.y, now);
                }
            }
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
    }

    fn act(&mut self, screen: &Screen, pane: &mut Pane) -> bool {
        let touches = self.finger.touches(Instant::now());
        let buttons = mem::take(&mut self.buttons);

        let has_input = !touches.is_empty() || !buttons.is_empty();

        if has_input && let Err(err) = self.send(screen, &touches, &buttons) {
            self.hid = None;
            pane.show_note(Some(format!("no touch: {err}")));
        }

        if let Some(error) = self.hid.as_ref().and_then(Hid::error) {
            self.hid = None;
            pane.show_note(Some(format!("no touch: {error}")));
        }

        has_input
    }

    fn send(
        &mut self,
        screen: &Screen,
        touches: &[Touch],
        buttons: &[(Usage, bool)],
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
    let mut hand = Hand::default();

    loop {
        for event in pane.events()? {
            if event.input == Input::Quit {
                hand.let_go(pane);

                if hand.act(screen, pane) {
                    thread::sleep(LAST_SEND);
                }

                return Ok(());
            }

            hand.take(event, pane);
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
    }
}
