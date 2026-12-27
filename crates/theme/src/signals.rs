use std::sync::atomic::{AtomicBool, Ordering};

static IS_ASKED_TO_END: AtomicBool = AtomicBool::new(false);

pub fn is_asked_to_end() -> bool {
    IS_ASKED_TO_END.load(Ordering::Relaxed)
}

#[cfg(unix)]
pub fn watch_end() {
    extern "C" fn ask_to_end(_: libc::c_int) {
        IS_ASKED_TO_END.store(true, Ordering::Relaxed);
    }

    let handler = ask_to_end as extern "C" fn(libc::c_int);

    unsafe {
        libc::signal(libc::SIGTERM, handler as libc::sighandler_t);
        libc::signal(libc::SIGHUP, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
pub fn watch_end() {}
