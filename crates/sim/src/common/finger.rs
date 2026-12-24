use std::{
    mem,
    time::{Duration, Instant},
};

use crate::common::turn::Turn;

const SCROLL_MARGIN: f64 = 0.08;

const SCROLL_START: Duration = Duration::from_millis(8);
const SCROLL_END: Duration = Duration::from_millis(300);

const GAP_MIN: Duration = Duration::from_millis(8);
const GAP_MAX: Duration = Duration::from_millis(32);
const SAME_ROUND: Duration = Duration::from_millis(2);

const REST: Duration = Duration::from_millis(50);
const REST_STEP: Duration = Duration::from_millis(12);
const REST_MOVES: [f64; 3] = [0.0006, -0.0006, 0.0];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub phase: Phase,
    pub at: Point,
    pub edge: Option<Turn>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hold {
    Drag,
    Scroll,
}

struct Path {
    from: Point,
    to: Point,
    start: Instant,
    duration: Duration,
}

struct Contact {
    hold: Hold,
    edge: Option<Turn>,
    start: Point,
    at: Point,

    next: Option<Point>,
    path: Option<Path>,
    is_ending: bool,

    began: Instant,
    reported: Instant,
    gap: Duration,

    moved: Instant,
    rest_moves: usize,
}

#[derive(Default)]
pub struct Finger {
    contact: Option<Contact>,
    touches: Vec<Touch>,
}

impl Finger {
    pub fn press(&mut self, at: Point, edge: Option<Turn>, now: Instant) {
        self.lift();
        self.put_down(Hold::Drag, at, edge, now);
    }

    fn put_down(&mut self, hold: Hold, at: Point, edge: Option<Turn>, now: Instant) {
        assert!(self.contact.is_none());

        let contact = Contact {
            hold,
            edge,
            start: at,
            at,

            next: None,
            path: None,
            is_ending: false,

            began: now,
            reported: now,
            gap: GAP_MIN,

            moved: now,
            rest_moves: REST_MOVES.len(),
        };

        self.touches.push(contact.touch(Phase::Down, at));
        self.contact = Some(contact);
    }

    pub fn drag(&mut self, to: Point, now: Instant) {
        if let Some(contact) = &mut self.contact
            && contact.hold == Hold::Drag
            && !contact.is_ending
        {
            contact.report(to, now);
        }
    }

    pub fn release(&mut self, at: Point, now: Instant) {
        let Some(contact) = &mut self.contact else {
            return;
        };

        if contact.hold != Hold::Drag {
            return;
        }

        if contact.target() != at {
            contact.report(at, now);
        }

        contact.is_ending = true;
    }

    fn is_dragging(&self) -> bool {
        let contact = self.contact.as_ref();

        contact.is_some_and(|contact| contact.hold == Hold::Drag)
    }

    pub fn scroll(&mut self, at: Point, right: f64, down: f64, now: Instant) {
        if self.is_dragging() {
            return;
        }

        if self.contact.is_none() {
            self.put_down(Hold::Scroll, inside(at), None, now);
        }

        if let Some(contact) = &mut self.contact {
            let from = contact.target();
            let to = Point {
                x: from.x - right,
                y: from.y - down,
            };

            contact.report(to, now);
        }
    }

    pub fn is_down(&self) -> bool {
        self.contact.is_some() || !self.touches.is_empty()
    }

    pub fn lift(&mut self) {
        if let Some(contact) = self.contact.take() {
            self.touches.push(contact.touch(Phase::Up, contact.at));
        }
    }

    pub fn touches(&mut self, now: Instant) -> Vec<Touch> {
        self.move_on(now);
        self.start_path(now);
        self.rest(now);

        mem::take(&mut self.touches)
    }

    fn start_path(&mut self, now: Instant) {
        let Some(contact) = &mut self.contact else {
            return;
        };

        if contact.hold == Hold::Scroll && now - contact.began < SCROLL_START {
            return;
        }

        let Some(to) = contact.next.take() else {
            return;
        };

        if contact.hold == Hold::Scroll && to != inside(to) {
            let start = contact.start;
            let left = Point {
                x: to.x - contact.at.x,
                y: to.y - contact.at.y,
            };

            self.lift();
            self.put_down(Hold::Scroll, start, None, now);
            self.scroll_rest(left);
            return;
        }

        contact.path = Some(Path {
            from: contact.at,
            to,
            start: now,
            duration: contact.gap,
        });
    }

    fn move_on(&mut self, now: Instant) {
        let Some(contact) = &mut self.contact else {
            return;
        };

        if let Some(path) = &contact.path {
            let to = path.at(now);

            if now - path.start >= path.duration {
                contact.path = None;
            }

            if to != contact.at {
                contact.at = to;
                contact.moved = now;
                contact.rest_moves = 0;
                self.touches.push(contact.touch(Phase::Move, to));
            }
        }

        if contact.is_ending && contact.path.is_none() && contact.next.is_none() {
            self.lift();
        }
    }

    fn scroll_rest(&mut self, left: Point) {
        if let Some(contact) = &mut self.contact {
            contact.next = Some(inside(Point {
                x: contact.at.x + left.x,
                y: contact.at.y + left.y,
            }));
        }
    }

    fn rest(&mut self, now: Instant) {
        let Some(contact) = &mut self.contact else {
            return;
        };

        let is_still = now - contact.moved >= REST;

        if is_still && let Some(offset) = REST_MOVES.get(contact.rest_moves) {
            let at = Point {
                y: contact.at.y + offset,
                ..contact.at
            };

            contact.rest_moves += 1;
            contact.moved = now - REST + REST_STEP;
            self.touches.push(contact.touch(Phase::Move, at));
        }

        if contact.hold == Hold::Scroll && now - contact.moved >= SCROLL_END {
            self.lift();
        }
    }
}

impl Path {
    fn at(&self, now: Instant) -> Point {
        let done = (now - self.start).as_secs_f64() / self.duration.as_secs_f64();
        let done = done.min(1.0);

        if done >= 1.0 {
            return self.to;
        }

        Point {
            x: self.from.x + (self.to.x - self.from.x) * done,
            y: self.from.y + (self.to.y - self.from.y) * done,
        }
    }
}

impl Contact {
    fn target(&self) -> Point {
        let path = self.path.as_ref().map(|path| path.to);

        self.next.or(path).unwrap_or(self.at)
    }

    fn report(&mut self, to: Point, now: Instant) {
        let gap = now - self.reported;

        if gap >= SAME_ROUND {
            self.gap = gap.clamp(GAP_MIN, GAP_MAX);
            self.reported = now;
        }

        self.next = Some(to);
    }

    fn touch(&self, phase: Phase, at: Point) -> Touch {
        Touch {
            phase,
            at,
            edge: self.edge,
        }
    }
}

fn inside(point: Point) -> Point {
    let range = SCROLL_MARGIN..=1.0 - SCROLL_MARGIN;

    Point {
        x: point.x.clamp(*range.start(), *range.end()),
        y: point.y.clamp(*range.start(), *range.end()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn phases(touches: &[Touch]) -> Vec<(Phase, f64)> {
        let touches = touches.iter();

        touches
            .map(|touch| (touch.phase, (touch.at.y * 1000.0).round() / 1000.0))
            .collect()
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    fn all_touches(finger: &mut Finger, start: Instant, from: u64, to: u64) -> Vec<Touch> {
        let rounds = (from..to).step_by(8);

        rounds
            .flat_map(|ms| finger.touches(after(start, ms)))
            .collect()
    }

    #[test]
    fn a_click_is_a_tap_in_place() {
        let start = Instant::now();
        let mut finger = Finger::default();

        finger.press(at(0.5, 0.4), None, start);
        finger.release(at(0.5, 0.4), start);

        assert_eq!(
            phases(&finger.touches(start)),
            [(Phase::Down, 0.4), (Phase::Up, 0.4)]
        );
        assert!(finger.touches(after(start, 900)).is_empty());
    }

    #[test]
    fn rare_reports_become_a_smooth_move() {
        let start = Instant::now();
        let mut finger = Finger::default();

        finger.press(at(0.5, 0.98), Some(Turn::Upright), start);
        finger.touches(start);
        finger.drag(at(0.5, 0.9), after(start, 32));
        finger.drag(at(0.5, 0.82), after(start, 32));
        let touches = all_touches(&mut finger, start, 32, 66);

        let expected = [0.94, 0.9, 0.86, 0.82].map(|y| (Phase::Move, y));
        assert_eq!(phases(&touches), expected);
        assert!(
            touches
                .iter()
                .all(|touch| touch.edge == Some(Turn::Upright))
        );
    }

    #[test]
    fn a_report_in_every_round_keeps_the_finger_moving() {
        for step in [1, 4, 8, 16] {
            let start = Instant::now();
            let mut finger = Finger::default();
            finger.press(at(0.5, 0.8), None, start);

            for ms in (step..=160).step_by(step as usize) {
                let now = after(start, ms);

                finger.drag(at(0.5, 0.8 - ms as f64 / 400.0), now);
                finger.touches(now);
            }

            let reached = finger.contact.as_ref().unwrap().at.y;
            assert!(reached < 0.45, "{step} ms: {reached}");
        }
    }

    #[test]
    fn a_release_finishes_the_move_first() {
        let start = Instant::now();
        let mut finger = Finger::default();

        finger.press(at(0.5, 0.8), None, start);
        finger.touches(start);
        finger.drag(at(0.5, 0.4), after(start, 32));
        finger.touches(after(start, 32));
        finger.release(at(0.5, 0.4), after(start, 40));
        finger.drag(at(0.5, 0.1), after(start, 41));

        let touches = all_touches(&mut finger, start, 40, 200);
        assert_eq!(touches.last().unwrap().phase, Phase::Up);
        assert_eq!(touches.last().unwrap().at, at(0.5, 0.4));
        assert_eq!(touches.len(), 5);
        assert!(finger.contact.is_none());
    }

    #[test]
    fn a_finger_that_stops_comes_to_rest() {
        let start = Instant::now();
        let mut finger = Finger::default();

        finger.press(at(0.5, 0.5), None, start);
        finger.drag(at(0.5, 0.4), start);
        finger.touches(start);
        assert_eq!(finger.touches(after(start, 8)).len(), 1);
        assert!(finger.touches(after(start, 57)).is_empty());

        let moves = all_touches(&mut finger, start, 58, 200);

        assert_eq!(moves.len(), 3);
        assert_eq!(moves[2].at, at(0.5, 0.4));
    }

    #[test]
    fn a_scroll_is_one_drag_that_ends_by_itself() {
        let start = Instant::now();
        let mut finger = Finger::default();

        finger.scroll(at(0.5, 0.5), 0.0, 0.1, start);
        finger.scroll(at(0.5, 0.5), 0.0, 0.1, start);
        assert_eq!(phases(&finger.touches(start)), [(Phase::Down, 0.5)]);

        let touches = all_touches(&mut finger, start, 10, 20);
        assert_eq!(phases(&touches), [(Phase::Move, 0.3)]);

        let last = all_touches(&mut finger, start, 20, 800);
        assert_eq!(last.last().unwrap().phase, Phase::Up);
        assert!(finger.contact.is_none());
    }

    #[test]
    fn a_long_scroll_starts_over_before_the_edge() {
        let start = Instant::now();
        let mut finger = Finger::default();

        finger.scroll(at(0.5, 0.2), 0.0, 0.2, start);
        let touches = finger.touches(after(start, 10));
        assert_eq!(
            phases(&touches),
            [(Phase::Down, 0.2), (Phase::Up, 0.2), (Phase::Down, 0.2)]
        );

        let touches = all_touches(&mut finger, start, 20, 38);
        assert_eq!(phases(&touches), [(Phase::Move, 0.08)]);
    }
}
