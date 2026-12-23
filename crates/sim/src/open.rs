use std::{
    io,
    time::{Duration, Instant},
};

use crate::{
    device::Device,
    pane::{Pane, Request},
    screen::Screen,
    skin::Skin,
};

const TICK: Duration = Duration::from_millis(8);
const STATE_CHECK: Duration = Duration::from_secs(1);
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(60);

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
    let mut is_drawn = false;

    loop {
        match pane.request()? {
            Request::Nothing => {}
            Request::Redraw => is_drawn = false,
            Request::Quit => return Ok(()),
        }

        if checked_at.elapsed() >= STATE_CHECK {
            checked_at = Instant::now();

            if !screen.is_booted()? {
                return Err(io::Error::other(format!("{} shut down", device.name)));
            }
        }

        if screen.has_changed(TICK)? {
            is_drawn = false;
        }

        if screen.size().is_none() && opened_at.elapsed() >= SCREEN_WAIT_MAX {
            return Err(io::Error::other(format!("{} shows no screen", device.name)));
        }

        if !is_drawn && pane.is_ready() {
            is_drawn = pane.draw(screen)?;
        }
    }
}
