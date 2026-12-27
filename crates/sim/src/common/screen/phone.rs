use std::{io, time::Duration};

use crate::common::{
    button::Usage,
    finger::Touch,
    keys::{Keys, Stroke},
    shape::Point,
    turn::Turn,
    typist::Clipboard,
};

pub trait Phone {
    fn keys(&self) -> Keys;
    fn clipboard(&self) -> Clipboard;

    fn is_booted(&self) -> io::Result<bool>;
    fn has_changed(&mut self, wait: Duration) -> io::Result<bool>;
    fn size(&self) -> Option<(usize, usize)>;

    fn copy_scaled(&mut self, size: (usize, usize), turn: Turn) -> io::Result<&[u8]>;

    fn send(
        &mut self,
        touches: &[Touch],
        buttons: &[(Usage, bool)],
        strokes: &[Stroke],
    ) -> io::Result<()>;
    fn input_error(&mut self) -> Option<String>;

    fn turn(&self) -> Option<Turn> {
        None
    }

    fn has_turned(&mut self) -> io::Result<bool> {
        Ok(false)
    }

    fn will_show(&mut self, _: (usize, usize)) -> io::Result<()> {
        Ok(())
    }

    fn home_edge(&self, _: Point) -> io::Result<Option<Turn>> {
        Ok(None)
    }

    fn keep_keyboard(&self) -> io::Result<()> {
        Ok(())
    }
}
