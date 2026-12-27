use std::{io, time::Duration};

use crate::{
    android::droid::Droid,
    common::{
        button::Usage,
        device::Device,
        finger::Touch,
        keys::{Keys, Stroke},
        screen::{phone::Phone, scale::Scaler},
        turn::Turn,
        typist::Clipboard,
    },
};

pub struct AndroidPhone {
    droid: Droid,
    scaler: Scaler,
}

impl AndroidPhone {
    pub fn connect(device: &Device) -> io::Result<AndroidPhone> {
        Ok(AndroidPhone {
            droid: Droid::connect(device)?,
            scaler: Scaler::default(),
        })
    }
}

impl Phone for AndroidPhone {
    fn keys(&self) -> Keys {
        Keys::repeating()
    }

    fn clipboard(&self) -> Clipboard {
        self.droid.clipboard()
    }

    fn is_booted(&self) -> io::Result<bool> {
        Ok(self.droid.is_booted())
    }

    fn has_changed(&mut self, wait: Duration) -> io::Result<bool> {
        self.droid.has_changed(wait)
    }

    fn size(&self) -> Option<(usize, usize)> {
        self.droid.size()
    }

    fn turn(&self) -> Option<Turn> {
        Some(self.droid.turn())
    }

    fn will_show(&mut self, size: (usize, usize)) -> io::Result<()> {
        self.droid.ask(size)
    }

    fn copy_scaled(&mut self, size: (usize, usize), _: Turn) -> io::Result<&[u8]> {
        let scaler = &mut self.scaler;
        let mut scaled = Ok(());

        self.droid
            .show(|colors, shown| scaled = scaler.scale(colors, shown, size))?;
        scaled?;

        Ok(self.scaler.colors())
    }

    fn send(
        &mut self,
        touches: &[Touch],
        buttons: &[(Usage, bool)],
        strokes: &[Stroke],
    ) -> io::Result<()> {
        for (usage, is_down) in buttons {
            self.droid.button(*usage, *is_down)?;
        }

        for touch in touches {
            self.droid.touch(*touch)?;
        }

        for stroke in strokes {
            self.droid.key(*stroke)?;
        }

        Ok(())
    }

    fn input_error(&mut self) -> Option<String> {
        self.droid.input_error()
    }
}
