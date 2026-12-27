use std::{io, time::Duration};

use crate::{
    common::{
        button::Usage,
        device::Device,
        finger::Touch,
        keys::{Keys, Stroke},
        screen::phone::Phone,
        shape::Point,
        turn::Turn,
        typist::Clipboard,
    },
    ios::{hid::Hid, live, screen::Screen},
};

struct Iphone {
    udid: String,
    screen: Screen,
    hid: Option<Hid>,
}

pub fn connect(device: &Device) -> io::Result<Box<dyn Phone>> {
    Ok(Box::new(Iphone {
        udid: device.udid.clone(),
        screen: Screen::connect(&device.udid)?,
        hid: None,
    }))
}

impl Phone for Iphone {
    fn keys(&self) -> Keys {
        Keys::default()
    }

    fn clipboard(&self) -> Clipboard {
        live::clipboard(&self.udid)
    }

    fn is_booted(&self) -> io::Result<bool> {
        self.screen.is_booted()
    }

    fn has_changed(&mut self, wait: Duration) -> io::Result<bool> {
        self.screen.has_changed(wait)
    }

    fn size(&self) -> Option<(usize, usize)> {
        self.screen.size()
    }

    fn has_turned(&mut self) -> io::Result<bool> {
        self.screen.has_turned()
    }

    fn home_edge(&self, at: Point) -> io::Result<Option<Turn>> {
        self.screen.home_edge(at)
    }

    fn keep_keyboard(&self) -> io::Result<()> {
        self.screen.keep_keyboard()
    }

    fn copy_scaled(&mut self, size: (usize, usize), turn: Turn) -> io::Result<&[u8]> {
        self.screen.copy_scaled(size, turn)
    }

    fn send(
        &mut self,
        touches: &[Touch],
        buttons: &[(Usage, bool)],
        strokes: &[Stroke],
    ) -> io::Result<()> {
        let hid = match self.hid.take() {
            Some(hid) => hid,
            None => self.screen.input()?,
        };

        for (usage, is_down) in buttons {
            hid.button(*usage, *is_down)?;
        }

        for touch in touches {
            hid.touch(*touch)?;
        }

        for stroke in strokes {
            hid.key(*stroke)?;
        }

        self.hid = Some(hid);

        Ok(())
    }

    fn input_error(&mut self) -> Option<String> {
        let error = self.hid.as_ref().and_then(Hid::error)?;
        self.hid = None;

        Some(error)
    }
}
