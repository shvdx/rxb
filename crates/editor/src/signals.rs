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
    unsafe { libc::signal(signal, handler as *const () as libc::sighandler_t) }
}

#[cfg(not(unix))]
pub fn without_ctrl_c<T>(run: impl FnOnce() -> T) -> T {
    run()
}
