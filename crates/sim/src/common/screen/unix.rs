use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    process, ptr, slice,
    sync::atomic::{AtomicBool, Ordering},
};

use ratatui::crossterm::terminal::WindowSize;

use crate::common::screen::zlib::{UNCOMPRESSED, pack, size_max};

static IS_ASKED_TO_END: AtomicBool = AtomicBool::new(false);

pub struct SharedMemory {
    name: CString,
    pub size: usize,
}

pub fn open_terminal() -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open("/dev/tty")
}

pub fn window_size(terminal: &File) -> io::Result<WindowSize> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };

    if unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCGWINSZ, &mut size) } != 0 {
        return Err(io::Error::last_os_error());
    }

    Ok(WindowSize {
        rows: size.ws_row,
        columns: size.ws_col,
        width: size.ws_xpixel,
        height: size.ws_ypixel,
    })
}

pub fn forget_input(terminal: &File) {
    unsafe { libc::tcflush(terminal.as_raw_fd(), libc::TCIFLUSH) };
}

pub fn watch_hangup() {
    let handler = ask_to_end as extern "C" fn(libc::c_int);

    for signal in [libc::SIGHUP, libc::SIGTERM] {
        unsafe { libc::signal(signal, handler as libc::sighandler_t) };
    }
}

extern "C" fn ask_to_end(_: libc::c_int) {
    IS_ASKED_TO_END.store(true, Ordering::Relaxed);
}

pub fn is_asked_to_end() -> bool {
    IS_ASKED_TO_END.load(Ordering::Relaxed)
}

impl SharedMemory {
    pub fn store(count: u32, pixels: &[u8]) -> io::Result<SharedMemory> {
        assert!(!pixels.is_empty());

        let name = CString::new(format!("/rxb-{}-{count}", process::id()))?;
        unsafe { libc::shm_unlink(name.as_ptr()) };

        let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
        let file = unsafe { libc::shm_open(name.as_ptr(), flags, 0o600 as libc::c_uint) };

        if file < 0 {
            return Err(io::Error::last_os_error());
        }

        let filled = fill(file, pixels);
        unsafe { libc::close(file) };

        match filled {
            Ok(size) => Ok(SharedMemory { name, size }),
            Err(err) => {
                unsafe { libc::shm_unlink(name.as_ptr()) };
                Err(err)
            }
        }
    }

    pub fn name(&self) -> &[u8] {
        self.name.as_bytes()
    }

    pub fn is_read(&self) -> bool {
        let name = self.name.as_ptr();
        let file = unsafe { libc::shm_open(name, libc::O_RDONLY, 0 as libc::c_uint) };

        if file < 0 {
            return io::Error::last_os_error().kind() == io::ErrorKind::NotFound;
        }

        unsafe { libc::close(file) };

        false
    }

    pub fn remove(&self) {
        unsafe { libc::shm_unlink(self.name.as_ptr()) };
    }
}

fn fill(file: i32, pixels: &[u8]) -> io::Result<usize> {
    let size = size_max(pixels.len());
    let file_size = libc::off_t::try_from(size).map_err(io::Error::other)?;

    if unsafe { libc::ftruncate(file, file_size) } != 0 {
        return Err(io::Error::last_os_error());
    }

    let access = libc::PROT_READ | libc::PROT_WRITE;
    let memory = unsafe { libc::mmap(ptr::null_mut(), size, access, libc::MAP_SHARED, file, 0) };

    if memory == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }

    let target = unsafe { slice::from_raw_parts_mut(memory.cast(), size) };
    let packed = pack(pixels, target, UNCOMPRESSED);
    unsafe { libc::munmap(memory, size) };

    packed
}
