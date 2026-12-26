#[cfg(unix)]
pub use unix::take_keyboard;

#[cfg(unix)]
mod unix {
    use std::{
        ffi::{CStr, OsStr},
        fs::OpenOptions,
        io::{self, IsTerminal},
        os::{
            fd::AsRawFd,
            unix::{ffi::OsStrExt, fs::OpenOptionsExt},
        },
    };

    const NAME_SIZE_MAX: usize = 1024;
    const OWN_TERMINAL: &CStr = c"/dev/tty";

    pub fn take_keyboard() -> io::Result<()> {
        if io::stdin().is_terminal() {
            return Ok(());
        }

        let mut name = [0; NAME_SIZE_MAX];
        let error = unsafe { libc::ttyname_r(libc::STDOUT_FILENO, name.as_mut_ptr(), name.len()) };

        let name = if error == 0 {
            unsafe { CStr::from_ptr(name.as_ptr()) }
        } else {
            OWN_TERMINAL
        };

        let terminal = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(OsStr::from_bytes(name.to_bytes()))?;

        if unsafe { libc::dup2(terminal.as_raw_fd(), libc::STDIN_FILENO) } < 0 {
            return Err(io::Error::last_os_error());
        }

        Ok(())
    }
}

#[cfg(not(unix))]
pub fn take_keyboard() -> std::io::Result<()> {
    Ok(())
}
