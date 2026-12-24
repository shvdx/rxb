use std::{
    ffi::CString,
    io, process, ptr, slice,
    time::{Duration, Instant},
};

use crate::common::zlib;

const READ_WAIT_MAX: Duration = Duration::from_secs(5);

pub const CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

pub struct SharedImage {
    pub name: CString,
    pub size: usize,
    pub sent_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Rgb = 24,
    Rgba = 32,
}

impl SharedImage {
    pub fn new(count: u32, pixels: &[u8]) -> io::Result<SharedImage> {
        assert!(!pixels.is_empty());

        let name = CString::new(format!("/rxb-{}-{count}", process::id()))?;
        let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
        let file = unsafe { libc::shm_open(name.as_ptr(), flags, 0o600 as libc::c_uint) };

        if file < 0 {
            return Err(io::Error::last_os_error());
        }

        let image = SharedImage {
            name,
            size: zlib::stored_size(pixels.len()),
            sent_at: Instant::now(),
        };
        let filled = fill(file, pixels);
        unsafe { libc::close(file) };

        if let Err(err) = filled {
            image.remove();
            return Err(err);
        }

        Ok(image)
    }

    pub fn is_read(&self) -> bool {
        let file = unsafe { libc::shm_open(self.name.as_ptr(), libc::O_RDONLY) };

        if file < 0 {
            return io::Error::last_os_error().kind() == io::ErrorKind::NotFound;
        }

        unsafe { libc::close(file) };

        false
    }

    pub fn is_late(&self) -> bool {
        self.sent_at.elapsed() >= READ_WAIT_MAX
    }

    pub fn remove(&self) {
        unsafe { libc::shm_unlink(self.name.as_ptr()) };
    }
}

fn fill(file: i32, pixels: &[u8]) -> io::Result<()> {
    let size = zlib::stored_size(pixels.len());
    let file_size = libc::off_t::try_from(size).map_err(io::Error::other)?;

    if unsafe { libc::ftruncate(file, file_size) } != 0 {
        return Err(io::Error::last_os_error());
    }

    let access = libc::PROT_READ | libc::PROT_WRITE;
    let memory = unsafe { libc::mmap(ptr::null_mut(), size, access, libc::MAP_SHARED, file, 0) };

    if memory == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }

    unsafe {
        zlib::store(pixels, slice::from_raw_parts_mut(memory.cast(), size));
        libc::munmap(memory, size);
    }

    Ok(())
}

pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let group = |chunk: &[u8]| {
        let byte = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);

        (0..4)
            .map(move |index| {
                let letter = LETTERS[(bits >> (18 - 6 * index) & 63) as usize];

                if index <= chunk.len() {
                    char::from(letter)
                } else {
                    '='
                }
            })
            .collect::<String>()
    };

    bytes.chunks(3).map(group).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded() {
        assert_eq!(base64(b"/rxb-1-23"), "L3J4Yi0xLTIz");
        assert_eq!(base64(b"/rxb-1-2"), "L3J4Yi0xLTI=");
        assert_eq!(base64(b"/rxb-1-"), "L3J4Yi0xLQ==");
    }
}
