use std::{io, path};

mod git;

pub fn diff() -> io::Result<String> {
    git::diff(path::Path::new("."), ["HEAD"])
}
