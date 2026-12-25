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

    handle(libc::SIGTERM, ask_to_end);
}

#[cfg(unix)]
pub fn without_ctrl_c<T>(run: impl FnOnce() -> T) -> T {
    extern "C" fn stay(_: libc::c_int) {}

    let signals = [libc::SIGINT, libc::SIGQUIT];
    let before = signals.map(|signal| handle(signal, stay));

    let result = run();

    for (signal, handler) in signals.into_iter().zip(before) {
        unsafe { libc::signal(signal, handler) };
    }

    result
}

#[cfg(unix)]
fn handle(signal: libc::c_int, handler: extern "C" fn(libc::c_int)) -> libc::sighandler_t {
    unsafe { libc::signal(signal, handler as libc::sighandler_t) }
}

#[cfg(not(unix))]
pub fn watch_end() {}

#[cfg(not(unix))]
pub fn without_ctrl_c<T>(run: impl FnOnce() -> T) -> T {
    run()
}
