use std::{
    cell::Cell,
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

const THREADS: usize = 4;
const THREAD_NAME: &str = "rxb worker";

pub struct Workers<Job, Done> {
    shared: Arc<Shared<Job, Done>>,
    threads: usize,
    has_threads: bool,

    sender: Sender<(Job, Option<Done>)>,
    receiver: Receiver<(Job, Option<Done>)>,
}

struct Shared<Job, Done> {
    work: Box<dyn Fn(&Job) -> Done + Send + Sync>,
    queue: Mutex<Queue<Job>>,
    has_news: Condvar,
}

struct Queue<Job> {
    waiting: VecDeque<Job>,
    started: Vec<Job>,
    is_over: bool,
}

thread_local! {
    static IS_WORKING: Cell<bool> = const { Cell::new(false) };
}

pub fn is_working() -> bool {
    IS_WORKING.get()
}

impl<Job, Done> Workers<Job, Done>
where
    Job: Clone + PartialEq + Send + 'static,
    Done: Send + 'static,
{
    pub fn new(work: impl Fn(&Job) -> Done + Send + Sync + 'static) -> Workers<Job, Done> {
        Workers::with_threads(THREADS, work)
    }

    pub fn with_threads(
        threads: usize,
        work: impl Fn(&Job) -> Done + Send + Sync + 'static,
    ) -> Workers<Job, Done> {
        assert!(threads > 0);

        let (sender, receiver) = channel();

        let queue = Queue {
            waiting: VecDeque::new(),
            started: Vec::new(),
            is_over: false,
        };

        Workers {
            shared: Arc::new(Shared {
                work: Box::new(work),
                queue: Mutex::new(queue),
                has_news: Condvar::new(),
            }),
            threads,
            has_threads: false,

            sender,
            receiver,
        }
    }

    pub fn run(&self, job: &Job) -> Option<Done> {
        self.shared.run(job)
    }

    pub fn want(&mut self, jobs: Vec<Job>) {
        if !jobs.is_empty() && !self.has_threads {
            self.start_threads();
        }

        let mut queue = self.shared.queue();
        let fresh = jobs.into_iter().filter(|job| !queue.started.contains(job));

        queue.waiting = fresh.collect();
        self.shared.has_news.notify_all();
    }

    fn start_threads(&mut self) {
        self.has_threads = true;

        for _ in 0..self.threads {
            let shared = Arc::clone(&self.shared);
            let sender = self.sender.clone();

            let thread = thread::Builder::new().name(THREAD_NAME.to_owned());
            let started = thread.spawn(move || shared.work_until_over(&sender));

            if started.is_err() {
                break;
            }
        }
    }

    pub fn take_done(&mut self) -> Vec<(Job, Option<Done>)> {
        let done: Vec<_> = self.receiver.try_iter().collect();

        self.shared
            .queue()
            .started
            .retain(|job| done.iter().all(|(finished, _)| finished != job));

        done
    }

    pub fn is_busy(&self) -> bool {
        let queue = self.shared.queue();

        !queue.waiting.is_empty() || !queue.started.is_empty()
    }
}

impl<Job, Done> Drop for Workers<Job, Done> {
    fn drop(&mut self) {
        let mut queue = lock(&self.shared.queue);

        queue.waiting.clear();
        queue.is_over = true;
        self.shared.has_news.notify_all();
    }
}

impl<Job: Clone, Done> Shared<Job, Done> {
    fn queue(&self) -> MutexGuard<'_, Queue<Job>> {
        lock(&self.queue)
    }

    fn run(&self, job: &Job) -> Option<Done> {
        IS_WORKING.set(true);
        let done = catch_unwind(AssertUnwindSafe(|| (self.work)(job)));
        IS_WORKING.set(false);

        done.ok()
    }

    fn work_until_over(&self, sender: &Sender<(Job, Option<Done>)>) {
        while let Some(job) = self.next_job() {
            let done = self.run(&job);

            if sender.send((job, done)).is_err() {
                break;
            }
        }
    }

    fn next_job(&self) -> Option<Job> {
        let mut queue = self.queue();

        while !queue.is_over {
            if let Some(job) = queue.waiting.pop_front() {
                queue.started.push(job.clone());

                return Some(job);
            }

            queue = self
                .has_news
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }

        None
    }
}

fn lock<Job>(queue: &Mutex<Queue<Job>>) -> MutexGuard<'_, Queue<Job>> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };

    use super::*;

    fn all_done<Done: Send + 'static>(workers: &mut Workers<usize, Done>) -> Vec<(usize, bool)> {
        let started_at = Instant::now();
        let mut out = Vec::new();

        while workers.is_busy() {
            assert!(started_at.elapsed() < Duration::from_secs(10));

            let done = workers.take_done().into_iter();
            out.extend(done.map(|(job, done)| (job, done.is_some())));
            thread::sleep(Duration::from_millis(1));
        }

        out.sort_unstable();
        out
    }

    #[test]
    fn every_job_is_done_once_and_a_crash_is_only_its_own() {
        let mut workers = Workers::new(|job: &usize| assert!(*job != 3));
        assert!(!workers.is_busy());

        workers.want((0..20).collect());
        workers.want((0..20).collect());

        let expected: Vec<(usize, bool)> = (0..20).map(|job| (job, job != 3)).collect();
        assert_eq!(all_done(&mut workers), expected);
        assert!(workers.run(&3).is_none());
    }

    #[test]
    fn a_new_list_replaces_what_has_not_started() {
        static STARTED: AtomicUsize = AtomicUsize::new(0);

        let mut workers = Workers::new(|_: &usize| {
            STARTED.fetch_add(1, Ordering::Relaxed);
            thread::sleep(Duration::from_millis(20));
        });

        workers.want((0..1000).collect());
        while STARTED.load(Ordering::Relaxed) == 0 {
            thread::yield_now();
        }

        workers.want(vec![7000]);
        let done = all_done(&mut workers);

        assert!(done.contains(&(7000, true)));
        assert!(done.len() <= 2 * THREADS + 1);
    }
}
