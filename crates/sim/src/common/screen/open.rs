use std::{
    io, mem,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use crate::{
    common::{
        button::Usage,
        device::{Device, Say},
        finger::Finger,
        keys::Keys,
        screen::{
            errands::{Done, Errand, Errands},
            input::{Action, Event, Input},
            labels::Status,
            pane::Pane,
            phone::Phone,
            screenshot::saved_note,
            toolbar::Tool,
        },
        typist::Typist,
    },
    platforms,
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
    ShutDownElsewhere,
}

enum News<T> {
    Text(String),
    End(io::Result<T>),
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
    fn new(device: &Device, phone: &dyn Phone) -> Hand {
        Hand {
            finger: Finger::default(),

            held: None,
            is_silent: false,
            buttons: Vec::new(),

            keys: phone.keys(),
            typist: Typist::new(phone.clipboard()),
            errands: Errands::new(device, platforms::run_errand),
        }
    }

    fn point(&mut self, event: Event, phone: &mut dyn Phone, pane: &mut Pane) -> io::Result<()> {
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

    fn act(&mut self, phone: &mut dyn Phone, pane: &mut Pane) -> bool {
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

    fn finish(&mut self, phone: &mut dyn Phone, pane: &mut Pane) -> io::Result<()> {
        self.let_go(pane);

        if self.act(phone, pane) {
            thread::sleep(LAST_SEND);
        }

        self.errands.finish()
    }

    fn show_errands(&mut self, now: Instant, pane: &mut Pane) {
        match self.errands.finished(now) {
            Some(Ok(Done::Saved(path))) => pane.show_done(&saved_note(&path)),
            Some(Ok(Done::Turned(turn))) => pane.show_turn(turn),
            Some(Ok(Done::Switched)) | None => {}
            Some(Err(err)) => pane.show_error(err.to_string()),
        }

        pane.show_errand(self.errands.current());
    }
}

pub fn run(device: &Device) -> io::Result<()> {
    let tools = platforms::tools(device.platform)?;
    let mut pane = Pane::open(device, platforms::skin(device)?, tools)?;

    let shown = show(device, &mut pane);
    let closed = pane.close();

    shown.and(closed)
}

fn show(device: &Device, pane: &mut Pane) -> io::Result<()> {
    let Some(device) = boot(device, pane)? else {
        return Ok(());
    };

    let (end, finished) = match pane.status() {
        Status::ShuttingDown => (End::ShutDown, Ok(())),
        _ => show_live(&device, &mut *platforms::connect(&device)?, pane)?,
    };

    let shut_down = match end {
        End::Left => return finished,
        End::ShutDown => platforms::shut_down,
        End::ShutDownElsewhere => platforms::wait_until_shut_down,
    };

    let shut = wait_for(pane, Status::ShuttingDown, move |_| shut_down(&device));

    finished.and(shut.map(drop))
}

fn boot(device: &Device, pane: &mut Pane) -> io::Result<Option<Device>> {
    let device = device.clone();

    if device.is_ready() {
        Ok(Some(device))
    } else {
        wait_for(pane, Status::Booting, move |say| {
            platforms::boot(&device, say)
        })
    }
}

fn wait_for<T: Send + 'static>(
    pane: &mut Pane,
    status: Status,
    work: impl FnOnce(Say) -> io::Result<T> + Send + 'static,
) -> io::Result<Option<T>> {
    let (sender, news) = mpsc::channel();

    thread::spawn(move || {
        let end = work(&|text| {
            let _ = sender.send(News::Text(text.to_owned()));

            Ok(())
        });
        let _ = sender.send(News::End(end));
    });

    pane.clear_note();
    pane.show_status(status);

    loop {
        match news.recv_timeout(TICK) {
            Ok(News::Text(text)) => pane.show_done(&text),
            Ok(News::End(end)) => return end.map(Some),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("the simulator gave no answer"));
            }
        }

        if has_left(pane)? {
            return Ok(None);
        }

        pane.refresh()?;

        if pane.is_ready() {
            pane.draw(None, true)?;
        }
    }
}

fn has_left(pane: &mut Pane) -> io::Result<bool> {
    for input in pane.inputs()? {
        match input {
            Input::Leave => return Ok(true),
            Input::ShutDown if pane.is_asking() => {
                pane.clear_note();
                pane.show_status(Status::ShuttingDown);
            }
            Input::ShutDown if pane.status() == Status::Booting => pane.ask_to_shut_down(),
            _ => {}
        }
    }

    Ok(false)
}

fn show_live(
    device: &Device,
    phone: &mut dyn Phone,
    pane: &mut Pane,
) -> io::Result<(End, io::Result<()>)> {
    let opened_at = Instant::now();
    let mut checked_at = Instant::now();
    let mut changed_at = Instant::now();

    let mut is_drawn = false;
    let mut is_prepared = false;

    let mut hand = Hand::new(device, phone);

    loop {
        if let Some(end) = take_inputs(&mut hand, phone, pane)? {
            return Ok((end, hand.finish(phone, pane)));
        }

        hand.act(phone, pane);

        if checked_at.elapsed() >= STATE_CHECK {
            checked_at = Instant::now();

            if !phone.is_booted()? {
                return Ok((End::ShutDownElsewhere, Ok(())));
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
            is_drawn = pane.draw(Some(phone), is_still)?;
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

fn take_inputs(hand: &mut Hand, phone: &mut dyn Phone, pane: &mut Pane) -> io::Result<Option<End>> {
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
