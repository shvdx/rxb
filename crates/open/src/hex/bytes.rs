use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use crate::{img::decode::FILE_SIZE_MAX, input::up_to};

pub struct Bytes {
    source: Source,
    pub count: u64,
}

enum Source {
    File(File),
    Memory(Vec<u8>),
}

impl Bytes {
    pub fn of_file(file: &Path) -> io::Result<Bytes> {
        let file = File::open(file)?;
        let count = file.metadata()?.len();

        if count == 0 {
            return Ok(Bytes::in_memory(up_to(file, FILE_SIZE_MAX)?));
        }

        Ok(Bytes {
            source: Source::File(file),
            count,
        })
    }

    pub fn in_memory(bytes: Vec<u8>) -> Bytes {
        Bytes {
            count: bytes.len() as u64,
            source: Source::Memory(bytes),
        }
    }

    pub fn read_at(&self, start: u64, count: usize) -> io::Result<Vec<u8>> {
        assert!(start <= self.count);

        let left = usize::try_from(self.count - start).unwrap_or(usize::MAX);
        let count = count.min(left);

        match &self.source {
            Source::Memory(bytes) => {
                let start = usize::try_from(start).expect("memory holds all of it");

                Ok(bytes[start..start + count].to_vec())
            }
            Source::File(file) => {
                let mut file = file;
                file.seek(SeekFrom::Start(start))?;

                let mut bytes = Vec::with_capacity(count);
                file.take(count as u64).read_to_end(&mut bytes)?;

                Ok(bytes)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn only_what_is_there_is_read() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let path = folder.path().join("a");
        fs::write(&path, b"0123456789").expect("a written file");

        let file = Bytes::of_file(&path).expect("a file");
        let memory = Bytes::in_memory(b"0123456789".to_vec());

        for bytes in [&file, &memory] {
            let read = |start, count| bytes.read_at(start, count).expect("bytes");

            assert_eq!(bytes.count, 10);
            assert_eq!(read(0, 4), b"0123");
            assert_eq!(read(8, 4), b"89");
            assert_eq!(read(10, 4), b"");
        }

        fs::write(&path, b"012").expect("a shorter file");
        assert_eq!(file.read_at(0, 9).expect("bytes"), b"012");
        assert_eq!(file.read_at(8, 9).expect("bytes"), b"");
    }

    #[test]
    fn a_file_larger_than_any_memory_opens() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let path = folder.path().join("a");
        let size = 1 << 40;

        let file = File::create(&path).expect("a new file");
        file.set_len(size).expect("a file with a hole");

        let bytes = Bytes::of_file(&path).expect("a file");
        assert_eq!(bytes.count, size);
        assert_eq!(bytes.read_at(size - 2, 16).expect("bytes"), [0, 0]);
    }
}
