use std::{
    process,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use system::{memory_peak, parent_id};

const TIME_MAX: Duration = Duration::from_secs(10);
const MEMORY_MAX: u64 = 1024 * 1024 * 1024;
const LOOK_WAIT: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Slow,
    Large,
    Replaced,
}

#[derive(Default)]
pub struct Watch {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    started_at: Mutex<Option<Instant>>,
    has_work: Condvar,
}

impl Stop {
    const ALL: [Stop; 3] = [Stop::Slow, Stop::Large, Stop::Replaced];
    const USAGE_CODE: i32 = 2;

    pub fn code(self) -> i32 {
        match self {
            Stop::Slow => 41,
            Stop::Large => 42,
            Stop::Replaced => 43,
        }
    }

    pub fn of(code: i32) -> Option<Stop> {
        if code == Stop::USAGE_CODE {
            return Some(Stop::Replaced);
        }

        Stop::ALL.into_iter().find(|stop| stop.code() == code)
    }

    pub fn reason(self) -> &'static str {
        match self {
            Stop::Slow => "it takes too long to draw",
            Stop::Large => "it needs too much memory",
            Stop::Replaced => "rxb was replaced while it was open, quit and open the file again",
        }
    }
}

impl Watch {
    pub fn start() -> Watch {
        let watch = Watch::default();
        let shared = Arc::clone(&watch.shared);
        let parent = parent_id();

        thread::spawn(move || {
            loop {
                let spent = shared.wait_for_work().elapsed();

                if let Some(stop) = stop_for(spent, memory_peak()) {
                    process::exit(stop.code());
                }

                if parent_id() != parent {
                    process::exit(0);
                }

                thread::sleep(LOOK_WAIT);
            }
        });

        watch
    }

    pub fn during<T>(&self, work: impl FnOnce() -> T) -> T {
        *self.shared.started_at() = Some(Instant::now());
        self.shared.has_work.notify_one();

        let done = work();
        *self.shared.started_at() = None;

        done
    }
}

impl Shared {
    fn started_at(&self) -> MutexGuard<'_, Option<Instant>> {
        self.started_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn wait_for_work(&self) -> Instant {
        let mut started_at = self.started_at();

        loop {
            if let Some(started_at) = *started_at {
                return started_at;
            }

            started_at = self
                .has_work
                .wait(started_at)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn stop_for(spent: Duration, memory: u64) -> Option<Stop> {
    if spent > TIME_MAX {
        Some(Stop::Slow)
    } else if memory > MEMORY_MAX {
        Some(Stop::Large)
    } else {
        None
    }
}

#[cfg(unix)]
mod system {
    use std::mem::MaybeUninit;

    pub use std::os::unix::process::parent_id;

    const PEAK_UNIT: u64 = if cfg!(target_vendor = "apple") {
        1
    } else {
        1024
    };

    pub fn memory_peak() -> u64 {
        let mut usage = MaybeUninit::<libc::rusage>::zeroed();
        let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
        assert_eq!(status, 0);

        let usage = unsafe { usage.assume_init() };

        u64::try_from(usage.ru_maxrss).unwrap_or(0) * PEAK_UNIT
    }
}

#[cfg(not(unix))]
mod system {
    pub fn parent_id() -> u32 {
        0
    }

    pub fn memory_peak() -> u64 {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stops_only_past_a_limit() {
        assert_eq!(stop_for(TIME_MAX, MEMORY_MAX), None);
        assert_eq!(stop_for(TIME_MAX + LOOK_WAIT, 0), Some(Stop::Slow));
        assert_eq!(stop_for(LOOK_WAIT, MEMORY_MAX + 1), Some(Stop::Large));
    }

    #[test]
    fn every_stop_is_known_by_its_code() {
        for stop in Stop::ALL {
            assert_eq!(Stop::of(stop.code()), Some(stop));
        }

        assert_eq!(Stop::of(0), None);
        assert_eq!(Stop::of(101), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_memory_is_in_bytes() {
        const SIZE: usize = 64 * 1024 * 1024;

        let filled = std::hint::black_box(vec![1_u8; SIZE]);
        let peak = memory_peak();
        assert_eq!(filled.len(), SIZE);

        assert!(peak >= SIZE as u64, "{peak}");
        assert!(peak < 64 * SIZE as u64, "{peak}");
    }
}
