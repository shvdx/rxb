use std::io::{self, ErrorKind, Read, Write};

pub const WIRE_VERSION: &str = "1";
pub const ANSWER_SIZE_MAX: u64 = 8 * 1024 * 1024;
const REASON_SIZE_MAX: u64 = 1024;

const DONE: u8 = 0;
const FAILED: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask {
    pub page: u32,
    pub width: u32,
}

impl Ask {
    pub fn write(self, out: &mut impl Write) -> io::Result<()> {
        let [page, width] = [self.page, self.width].map(u32::to_le_bytes);

        out.write_all(&[page, width].concat())?;
        out.flush()
    }

    pub fn read(source: &mut impl Read) -> io::Result<Option<Ask>> {
        let mut page = [0; 4];
        let mut width = [0; 4];

        match source.read_exact(&mut page) {
            Err(err) if err.kind() == ErrorKind::UnexpectedEof => return Ok(None),
            read => read?,
        }

        source.read_exact(&mut width)?;

        Ok(Some(Ask {
            page: u32::from_le_bytes(page),
            width: u32::from_le_bytes(width),
        }))
    }
}

pub fn write_bytes(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    out.write_all(&(bytes.len() as u64).to_le_bytes())?;
    out.write_all(bytes)?;
    out.flush()
}

pub fn read_bytes(source: &mut impl Read, size_max: u64) -> io::Result<Vec<u8>> {
    let mut size = [0; 8];
    source.read_exact(&mut size)?;

    let size = u64::from_le_bytes(size);

    if size > size_max {
        return Err(ErrorKind::InvalidData.into());
    }

    let mut bytes = Vec::new();
    source.take(size).read_to_end(&mut bytes)?;

    if bytes.len() as u64 == size {
        Ok(bytes)
    } else {
        Err(ErrorKind::UnexpectedEof.into())
    }
}

pub fn write_answer(out: &mut impl Write, answer: Result<&[u8], &str>) -> io::Result<()> {
    let (kind, bytes) = match answer {
        Ok(bytes) => (DONE, bytes),
        Err(reason) => (FAILED, reason.as_bytes()),
    };

    out.write_all(&[kind])?;
    write_bytes(out, bytes)
}

pub fn read_answer(source: &mut impl Read, size_max: u64) -> io::Result<Result<Vec<u8>, String>> {
    let mut kind = [0];
    source.read_exact(&mut kind)?;

    match kind {
        [DONE] => read_bytes(source, size_max).map(Ok),
        [FAILED] => {
            let reason = read_bytes(source, REASON_SIZE_MAX)?;
            let reason = String::from_utf8_lossy(&reason);

            Ok(Err(text::printable(&reason, 0).into_owned()))
        }
        _ => Err(ErrorKind::InvalidData.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read() {
        let mut sent = Vec::new();
        let ask = Ask {
            page: 7,
            width: 1600,
        };

        ask.write(&mut sent).expect("written");
        write_answer(&mut sent, Ok(b"page")).expect("written");
        write_answer(&mut sent, Err("it is \x1b[1mdamaged")).expect("written");

        let mut source = &sent[..];
        assert_eq!(Ask::read(&mut source).expect("an ask"), Some(ask));

        let page = read_answer(&mut source, 4).expect("an answer");
        assert_eq!(page, Ok(b"page".to_vec()));

        let reason = read_answer(&mut source, 4).expect("an answer");
        assert_eq!(reason, Err("it is [1mdamaged".to_owned()));

        assert_eq!(Ask::read(&mut source).expect("the end"), None);
    }

    #[test]
    fn a_wrong_size_is_an_error() {
        let sent = |size: u64| [&size.to_le_bytes()[..], b"abc"].concat();

        assert!(read_bytes(&mut &sent(3)[..], 3).is_ok());
        assert!(read_bytes(&mut &sent(3)[..], 2).is_err());
        assert!(read_bytes(&mut &sent(4)[..], 9).is_err());
        assert!(read_bytes(&mut &sent(u64::MAX)[..], 9).is_err());
        assert!(read_bytes(&mut &b"abc"[..], 9).is_err());
        assert!(read_answer(&mut &b"x"[..], 9).is_err());
        assert!(Ask::read(&mut &b"\0\0\0\0\0"[..]).is_err());
    }
}
