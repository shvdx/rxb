use std::{
    io, mem,
    time::{Duration, Instant},
};

use ratatui::style::Color as ThemeColor;

use crate::common::{
    prompt::print,
    screen::{
        canvas::{Canvas, Color},
        kitty::{Format, SentImage},
        labels::{self, FOOTER_ROWS, Status},
        pane::{NoteKind, Pane, layout::Layout},
        phone::Phone,
        reduced::Reduced,
        toolbar::{Tool, Toolbar},
    },
    shape::Rect,
    turn::Turn,
};

const HEADER_ROWS: usize = 3;
const NO_THEME: Color = (128, 128, 128);

const MOVING_ROWS: f64 = 0.25;
const MOVING: Duration = Duration::from_millis(150);

const BODY_ID: u32 = 1;
const BODY_LEVEL: u32 = i32::MAX as u32;
const SCREEN_IDS: [u32; 2] = [2, 3];

impl Pane {
    pub fn draw(&mut self, phone: Option<&mut dyn Phone>, is_still: bool) -> io::Result<bool> {
        assert!(self.sent.is_empty());

        let phone = phone.filter(|phone| phone.size().is_some());
        let is_live = phone.is_some();
        let mut output = String::new();
        let drawn_live = self.layout.as_ref().map(|layout| layout.is_live);

        if self.is_body_old || drawn_live != Some(is_live) {
            output = self.body_command(is_live)?;
            self.is_body_old = false;
        }

        if let Some(phone) = phone {
            output += &self.screen_command(phone, is_still)?;
        }

        if !output.is_empty() {
            print(&format!("\x1b[?2026h{output}\x1b[?2026l"))?;
        }

        Ok(is_live)
    }

    fn body_command(&mut self, is_live: bool) -> io::Result<String> {
        if self.grid.width == 0 || self.grid.height == 0 {
            return Err(io::Error::other(
                "this terminal doesn't say how large it is in pixels",
            ));
        }

        let layout = self.new_layout(is_live);
        let (turn, position, screen) = (layout.turn, layout.position, layout.screen);
        let has_room = screen.width >= 1.0 && screen.height >= 1.0;
        let mut canvas = Canvas::new(layout.window.0, layout.window.1)?;

        if has_room {
            canvas.turned(turn, |canvas| {
                self.skin
                    .draw(canvas, position, layout.cell.1, self.pressed);
            });
        }

        if has_room && is_live {
            let size = (screen.width as usize, screen.height as usize);
            let hole = self.skin.corners(size, turn)?;
            let area = layout.reduced.map_or(screen, |reduced| reduced.area());

            canvas.fill_behind(area, rgb(theme::tints().background));
            canvas.cut_hole(screen, hole.as_deref());
        }

        if let Some(toolbar) = &layout.toolbar
            && self.note.is_none()
            && is_live
        {
            let color = rgb(theme::tints().text);

            toolbar.draw(&mut canvas, &self.tools, color, |tool| self.is_lit(tool));
        }

        let image = self.send(BODY_ID, &canvas.into_pixels())?;
        let texts = self.texts_command(&layout);
        let body = layout.command(&image, layout.whole(), Format::Rgba, BODY_LEVEL);

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(texts + &body)
    }

    fn new_layout(&self, is_live: bool) -> Layout {
        let cell = self.grid.cell(self.reader.cell());
        let window = self.grid.size(cell);
        let (width, height) = (window.0 as f64, window.1 as f64);

        let (header, footer) = (HEADER_ROWS as f64 * cell.1, FOOTER_ROWS as f64 * cell.1);
        let room = Rect {
            x: cell.0,
            y: header,
            width: (width - 2.0 * cell.0).max(0.0),
            height: (height - header - footer).max(0.0),
        };

        let turn = self.turn;
        let position = self.skin.fit(turn.rect_on_phone(room, (width, height)));
        let screen = turn.rect_in_window(self.skin.screen_at(position), (width, height));

        Layout {
            window,
            cell,

            turn,
            position,
            screen,

            toolbar: self.new_toolbar(cell, (width, height)),
            reduced: Reduced::new(screen, cell, self.grid.cells()),
            is_live,
        }
    }

    fn new_toolbar(&self, cell: (f64, f64), (width, height): (f64, f64)) -> Option<Toolbar> {
        let footer = FOOTER_ROWS as f64 * cell.1;
        let place = Rect {
            x: 0.0,
            y: height - footer,
            width,
            height: footer,
        };

        let toolbar = Toolbar::fit(self.tools.len(), place, cell.1)?;
        let left = left_column(toolbar, cell);

        Some(match labels::hints(self.grid.cells().0, Some(left)) {
            Some([_, _]) => toolbar.lowered(cell.1 / 2.0),
            _ => toolbar,
        })
    }

    fn texts_command(&self, layout: &Layout) -> String {
        let (columns, rows) = self.grid.cells();
        let status = if layout.is_live {
            Status::Live
        } else {
            self.status
        };
        let labels = labels::header(columns, &self.title, &self.system, status);
        let header = labels::command(HEADER_ROWS / 2, labels);

        if rows < HEADER_ROWS + FOOTER_ROWS {
            return header;
        }

        let note = self.note.as_ref().map(|note| labels::Note {
            text: &note.text,
            is_error: note.kind == NoteKind::Error,
        });
        let toolbar = layout.toolbar;
        let left = toolbar.map(|toolbar| left_column(toolbar, layout.cell));

        let footer = labels::footer(columns, note, left).into_iter();
        let lines = footer
            .enumerate()
            .map(|(row, label)| labels::command(rows - FOOTER_ROWS + row, label));

        header + &lines.collect::<String>()
    }

    fn is_lit(&self, tool: Tool) -> bool {
        match tool {
            Tool::Button(usage) => self.pressed == Some(usage),
            Tool::Errand(errand) => self.errand == Some(errand),
        }
    }

    fn screen_command(&mut self, phone: &mut dyn Phone, is_still: bool) -> io::Result<String> {
        let Some(layout) = self.layout.take() else {
            return Ok(String::new());
        };

        let place = layout.screen;
        let size = (place.width as usize, place.height as usize);

        if place.width < 1.0 || place.height < 1.0 {
            self.layout = Some(layout);
            return Ok(String::new());
        }

        phone.will_show(size)?;

        let moving = layout.reduced.filter(|_| !is_still);
        let soft = match moving {
            Some(reduced) if self.is_moving(phone, &reduced, layout.turn)? => Some(reduced),
            _ => None,
        };
        self.is_soft = soft.is_some();

        let colors = match soft {
            Some(_) => &self.last_reduced,
            None => phone.copy_scaled(size, layout.turn)?,
        };

        self.sent_count += 1;

        let [id, old_id] = match self.sent_count % 2 {
            0 => SCREEN_IDS,
            _ => [SCREEN_IDS[1], SCREEN_IDS[0]],
        };

        self.reader.forget_answer(id);
        let image = SentImage::new(self.way, id, self.sent_count, colors)?;

        let show = match soft {
            Some(reduced) => reduced_command(&reduced, &image, self.sent_count),
            None => layout.command(&image, place, Format::Rgb, self.sent_count),
        };

        self.sent.push(image);
        self.layout = Some(layout);

        Ok(format!("{show}\x1b_Ga=d,d=I,i={old_id},q=2\x1b\\"))
    }

    fn is_moving(
        &mut self,
        phone: &mut dyn Phone,
        reduced: &Reduced,
        turn: Turn,
    ) -> io::Result<bool> {
        let colors = phone.copy_scaled(reduced.screen_size(), turn)?;
        let row_bytes = reduced.size().0 * 3;

        reduced.pad(colors, &mut self.next_reduced);

        if moved_rows(&self.last_reduced, &self.next_reduced, row_bytes) > MOVING_ROWS {
            self.moved_at = Some(Instant::now());
        }

        mem::swap(&mut self.last_reduced, &mut self.next_reduced);

        Ok(self.moved_at.is_some_and(|at| at.elapsed() < MOVING))
    }
}

fn left_column(toolbar: Toolbar, cell: (f64, f64)) -> usize {
    (toolbar.left() / cell.0) as usize
}

fn moved_rows(before: &[u8], after: &[u8], row_bytes: usize) -> f64 {
    assert!(row_bytes > 0);

    if before.len() != after.len() {
        return 0.0;
    }

    let rows = after.chunks_exact(row_bytes);
    let count = rows.len().max(1);
    let moved = rows
        .zip(before.chunks_exact(row_bytes))
        .filter(|(after, before)| after != before);

    moved.count() as f64 / count as f64
}

fn reduced_command(reduced: &Reduced, image: &SentImage, level: u32) -> String {
    let (columns, rows) = reduced.cells();
    let place = format!("c={columns},r={rows},z={level},C=1");

    image.command(reduced.first_cell(), Format::Rgb, reduced.size(), &place)
}

fn rgb(color: ThemeColor) -> Color {
    match color {
        ThemeColor::Rgb(red, green, blue) => (red, green, blue),
        _ => NO_THEME,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blinking_cursor_is_not_movement() {
        let before = vec![0; 100 * 9];
        let mut after = before.clone();
        after[9 * 40..9 * 45].fill(1);

        assert_eq!(moved_rows(&before, &after, 9), 0.05);
        assert_eq!(moved_rows(&before, &before, 9), 0.0);
        assert_eq!(moved_rows(&[], &after, 9), 0.0);
        assert_eq!(moved_rows(&before, &[1; 900], 9), 1.0);
    }
}
