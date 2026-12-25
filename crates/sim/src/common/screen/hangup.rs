use std::sync::atomic::{AtomicBool, Ordering};

static IS_ASKED_TO_END: AtomicBool = AtomicBool::new(false);

extern "C" fn ask_to_end(_: libc::c_int) {
    IS_ASKED_TO_END.store(true, Ordering::Relaxed);
}

pub fn watch() {
    let handler = ask_to_end as extern "C" fn(libc::c_int);

    for signal in [libc::SIGHUP, libc::SIGTERM] {
        unsafe { libc::signal(signal, handler as libc::sighandler_t) };
    }
}

pub fn is_asked_to_end() -> bool {
    IS_ASKED_TO_END.load(Ordering::Relaxed)
}
