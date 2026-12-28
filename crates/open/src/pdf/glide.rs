use std::time::{Duration, Instant};

pub const GLIDE_FRAME: Duration = Duration::from_micros(8_333);
const GLIDE_TIME: Duration = Duration::from_millis(45);
const REST_PIXELS: f64 = 0.5;

#[derive(Debug, Default)]
pub struct Glide {
    at: f64,
    target: f64,
    moved_at: Option<Instant>,
}

impl Glide {
    pub fn at(&self) -> u64 {
        self.at.round() as u64
    }

    pub fn target(&self) -> u64 {
        self.target.round() as u64
    }

    pub fn is_moving(&self) -> bool {
        self.moved_at.is_some()
    }

    pub fn jump(&mut self, to: u64) {
        self.at = to as f64;
        self.target = self.at;
        self.moved_at = None;
    }

    pub fn go_by(&mut self, pixels: i64, end: u64, now: Instant) {
        self.go(self.target + pixels as f64, end, now);
    }

    pub fn go_to(&mut self, target: u64, end: u64, now: Instant) {
        self.go(target as f64, end, now);
    }

    fn go(&mut self, target: f64, end: u64, now: Instant) {
        self.target = target.clamp(0.0, end as f64);

        if self.target != self.at {
            self.moved_at.get_or_insert(now);
        }
    }

    pub fn advance(&mut self, now: Instant, reach: u64) {
        let Some(moved_at) = self.moved_at else {
            return;
        };

        let reach = reach as f64;
        let gap = (self.target - self.at).clamp(-reach, reach);

        let spent = now.saturating_duration_since(moved_at);
        let left = gap * (-spent.as_secs_f64() / GLIDE_TIME.as_secs_f64()).exp();

        if left.abs() < REST_PIXELS {
            self.at = self.target;
            self.moved_at = None;
        } else {
            self.at = self.target - left;
            self.moved_at = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const END: u64 = 10_000;
    const REACH: u64 = 2_000;

    fn stops(glide: &mut Glide, mut now: Instant) -> Vec<u64> {
        let mut stops = Vec::new();

        while glide.is_moving() {
            assert!(stops.len() < 200);

            now += GLIDE_FRAME;
            glide.advance(now, REACH);
            stops.push(glide.at());
        }

        stops
    }

    #[test]
    fn it_glides_in_small_steps_and_stops_exactly() {
        let now = Instant::now();
        let mut glide = Glide::default();
        glide.go_by(34, END, now);

        let down = stops(&mut glide, now);
        assert!(down.is_sorted());
        assert!(down.len() > 10 && down.len() < 40, "{}", down.len());
        assert!(down[0] < 10);
        assert_eq!(glide.at(), 34);

        glide.go_by(-900, END, now);
        assert_eq!(stops(&mut glide, now).last(), Some(&0));
    }

    #[test]
    fn a_long_rest_is_not_a_long_step() {
        let mut now = Instant::now();
        let mut glide = Glide::default();
        glide.go_by(100, END, now);
        stops(&mut glide, now);

        now += Duration::from_secs(60);
        glide.go_by(100, END, now);
        glide.advance(now + GLIDE_FRAME, REACH);

        assert!(glide.at() < 130, "{}", glide.at());
    }

    #[test]
    fn a_far_way_is_cut_short() {
        let now = Instant::now();
        let mut glide = Glide::default();
        glide.go_to(u64::MAX, END, now);

        let stops = stops(&mut glide, now);
        assert!(stops[0] >= END - REACH);
        assert_eq!(glide.at(), END);
    }
}
