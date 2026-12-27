use std::{fs::File, io};

pub struct SharedMemory {
    pub size: usize,
}

pub fn open_terminal() -> io::Result<File> {
    missing()
}

fn missing<T>() -> io::Result<T> {
    Err(io::Error::other(
        "rxb can't show a phone in a Windows terminal yet, it only reads the keys and the mouse \
         of a Unix terminal",
    ))
}

pub fn forget_input(_: &File) {}

pub fn watch_hangup() {}

pub fn is_asked_to_end() -> bool {
    false
}

impl SharedMemory {
    pub fn store(_: u32, _: &[u8]) -> io::Result<SharedMemory> {
        missing()
    }

    pub fn name(&self) -> &[u8] {
        &[]
    }

    pub fn is_read(&self) -> bool {
        true
    }

    pub fn remove(&self) {}
}
