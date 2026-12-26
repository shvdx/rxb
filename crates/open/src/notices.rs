use std::{
    io,
    time::{Duration, Instant},
};

use ratatui::{style::Stylize, text::Span};

const NOTICE_TIME: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Notices {
    current: Option<Notice>,
}

struct Notice {
    message: Span<'static>,
    copied: Option<usize>,
    shown_at: Instant,
}

impl Notices {
    pub fn say_copied(&mut self, copied: io::Result<String>) {
        self.say(match copied {
            Ok(message) => message.green(),
            Err(err) => format!("can't copy, {err}").red(),
        });
    }

    pub fn say(&mut self, message: Span<'static>) {
        let text = text::printable(&message.content, 0).into_owned();

        self.current = Some(Notice {
            message: Span::styled(text, message.style),
            copied: None,
            shown_at: Instant::now(),
        });
    }

    pub fn mark_copied(&mut self, block: usize) {
        if let Some(notice) = &mut self.current {
            notice.copied = Some(block);
        }
    }

    pub fn copied(&self) -> Option<usize> {
        self.current.as_ref()?.copied
    }

    pub fn message(&self) -> Option<&Span<'static>> {
        self.current.as_ref().map(|notice| &notice.message)
    }

    pub fn time_left(&self) -> Duration {
        self.current.as_ref().map_or(Duration::MAX, |notice| {
            NOTICE_TIME.saturating_sub(notice.shown_at.elapsed())
        })
    }

    pub fn drop_old(&mut self) -> bool {
        let is_old = self.time_left().is_zero();

        if is_old {
            self.current = None;
        }

        is_old
    }
}
