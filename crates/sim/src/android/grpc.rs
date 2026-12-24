use std::{
    collections::HashMap,
    io::{self, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

const HELLO: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const SERVICE: &str = "/android.emulation.control.EmulatorController";

const CONNECT_WAIT_MAX: Duration = Duration::from_secs(2);
const WRITE_WAIT_MAX: Duration = Duration::from_secs(1);

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const RESET: u8 = 3;
const SETTINGS: u8 = 4;
const PING: u8 = 6;
const GO_AWAY: u8 = 7;
const WINDOW_UPDATE: u8 = 8;

const ACK: u8 = 1;
const END_STREAM: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;

const HEADER_TABLE_SIZE: u16 = 1;
const PUSH: u16 = 2;
const WINDOW_SIZE: u16 = 4;
const FRAME_SIZE: u16 = 5;
const CANCEL: u32 = 8;

const FIRST_WINDOW: u32 = 65_535;
const WINDOW: u32 = 64 << 20;
const FRAME_MAX: usize = 1 << 20;
const MESSAGE_MAX: usize = 64 << 20;
const READ_BUFFER: usize = 1 << 18;

const PREFIX: usize = 5;
const SHORT_TEXT_MAX: usize = 127;

pub enum Event<'a> {
    Message(&'a [u8]),
    Ended(String),
}

struct Writer {
    socket: TcpStream,
    next_id: u32,

    first_room: i64,
    room: i64,
    rooms: HashMap<u32, i64>,
}

pub struct Connection {
    writer: Arc<Mutex<Writer>>,
    port: u16,
    token: String,
}

#[derive(Default)]
struct Listener {
    payload: Vec<u8>,
    messages: HashMap<u32, Vec<u8>>,
    unanswered: u32,
}

impl Writer {
    fn write(&mut self, kind: u8, flags: u8, id: u32, payload: &[u8]) -> io::Result<()> {
        self.socket.write_all(&frame(kind, flags, id, payload))
    }
}

impl Connection {
    pub fn open(
        port: u16,
        token: &str,
        on_event: impl FnMut(u32, Event) + Send + 'static,
    ) -> io::Result<Connection> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let socket = TcpStream::connect_timeout(&address, CONNECT_WAIT_MAX)?;
        socket.set_nodelay(true)?;
        socket.set_write_timeout(Some(WRITE_WAIT_MAX))?;

        let reader = socket.try_clone()?;
        let mut writer = Writer {
            socket,
            next_id: 1,

            first_room: FIRST_WINDOW.into(),
            room: FIRST_WINDOW.into(),
            rooms: HashMap::new(),
        };
        writer.socket.write_all(&hello())?;

        let writer = Arc::new(Mutex::new(writer));
        let answers = Arc::clone(&writer);
        thread::spawn(move || listen(reader, &answers, on_event));

        Ok(Connection {
            writer,
            port,
            token: token.to_owned(),
        })
    }

    pub fn call(&self, method: &str) -> io::Result<u32> {
        let mut writer = lock(&self.writer);
        let id = writer.next_id;
        let headers = headers(&format!("{SERVICE}/{method}"), self.port, &self.token);

        writer.next_id += 2;
        writer.write(HEADERS, END_HEADERS, id, &headers)?;

        let room = writer.first_room;
        writer.rooms.insert(id, room);

        Ok(id)
    }

    pub fn send(&self, id: u32, message: &[u8], is_last: bool) -> io::Result<()> {
        let mut payload = vec![0];
        payload.extend_from_slice(&(message.len() as u32).to_be_bytes());
        payload.extend_from_slice(message);

        let mut writer = lock(&self.writer);
        let size = payload.len() as i64;
        let room = writer.rooms.get(&id).copied().unwrap_or(0);

        if size > room.min(writer.room) {
            return Err(io::Error::other("the emulator takes no more input"));
        }

        writer.room -= size;
        writer.rooms.insert(id, room - size);

        let flags = if is_last { END_STREAM } else { 0 };
        writer.write(DATA, flags, id, &payload)
    }

    pub fn cancel(&self, id: u32) -> io::Result<()> {
        let mut writer = lock(&self.writer);

        writer.rooms.remove(&id);
        writer.write(RESET, 0, id, &CANCEL.to_be_bytes())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = lock(&self.writer).socket.shutdown(Shutdown::Both);
    }
}

fn lock(writer: &Mutex<Writer>) -> MutexGuard<'_, Writer> {
    writer.lock().unwrap_or_else(PoisonError::into_inner)
}

fn frame(kind: u8, flags: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let size = payload.len() as u32;
    let mut bytes = Vec::with_capacity(9 + payload.len());

    bytes.extend_from_slice(&size.to_be_bytes()[1..]);
    bytes.extend_from_slice(&[kind, flags]);
    bytes.extend_from_slice(&id.to_be_bytes());
    bytes.extend_from_slice(payload);

    bytes
}

fn hello() -> Vec<u8> {
    let settings = [
        (HEADER_TABLE_SIZE, 0),
        (PUSH, 0),
        (WINDOW_SIZE, WINDOW),
        (FRAME_SIZE, FRAME_MAX as u32),
    ];
    let settings = settings.map(|(name, value)| {
        let (name, value) = (name.to_be_bytes(), value.to_be_bytes());

        [name[0], name[1], value[0], value[1], value[2], value[3]]
    });
    let more = (WINDOW - FIRST_WINDOW).to_be_bytes();

    let mut bytes = HELLO.to_vec();
    bytes.extend(frame(SETTINGS, 0, 0, settings.as_flattened()));
    bytes.extend(frame(WINDOW_UPDATE, 0, 0, &more));

    bytes
}

fn headers(path: &str, port: u16, token: &str) -> Vec<u8> {
    let pairs = [
        (":method", "POST"),
        (":scheme", "http"),
        (":path", path),
        (":authority", &format!("127.0.0.1:{port}")),
        ("content-type", "application/grpc"),
        ("te", "trailers"),
        ("authorization", &format!("Bearer {token}")),
    ];
    let mut bytes = Vec::new();

    for (name, value) in pairs {
        bytes.push(0);
        put_text(&mut bytes, name);
        put_text(&mut bytes, value);
    }

    bytes
}

fn put_text(bytes: &mut Vec<u8>, text: &str) {
    if text.len() < SHORT_TEXT_MAX {
        bytes.push(text.len() as u8);
    } else {
        let mut rest = text.len() - SHORT_TEXT_MAX;
        bytes.push(SHORT_TEXT_MAX as u8);

        while rest >= 0x80 {
            bytes.push(rest as u8 | 0x80);
            rest >>= 7;
        }

        bytes.push(rest as u8);
    }

    bytes.extend_from_slice(text.as_bytes());
}

fn listen(socket: TcpStream, writer: &Mutex<Writer>, mut on_event: impl FnMut(u32, Event)) {
    let mut reader = BufReader::with_capacity(READ_BUFFER, socket);
    let mut listener = Listener::default();

    let end = loop {
        if let Err(err) = listener.next(&mut reader, writer, &mut on_event) {
            break err;
        }
    };

    on_event(0, Event::Ended(end.to_string()));
}

impl Listener {
    fn next(
        &mut self,
        reader: &mut impl Read,
        writer: &Mutex<Writer>,
        on_event: &mut impl FnMut(u32, Event),
    ) -> io::Result<()> {
        let mut head = [0; 9];
        reader.read_exact(&mut head)?;

        let [a, b, c, kind, flags, id @ ..] = head;
        let size = u32::from_be_bytes([0, a, b, c]) as usize;
        let id = u32::from_be_bytes(id) & (u32::MAX >> 1);

        if size > FRAME_MAX {
            return Err(io::Error::other("the emulator sent too much at once"));
        }

        self.payload.resize(size, 0);
        reader.read_exact(&mut self.payload)?;

        match kind {
            DATA => self.data(id, flags, writer, on_event)?,
            SETTINGS if flags & ACK == 0 => settings(&self.payload, &mut lock(writer))?,
            PING if flags & ACK == 0 => lock(writer).write(PING, ACK, 0, &self.payload)?,
            WINDOW_UPDATE => add_room(id, number(&self.payload), &mut lock(writer)),
            GO_AWAY => return Err(io::Error::other("the emulator closed the connection")),
            _ => {}
        }

        let is_over = flags & END_STREAM != 0 && [DATA, HEADERS].contains(&kind);

        if is_over || kind == RESET {
            self.messages.remove(&id);
            lock(writer).rooms.remove(&id);
            on_event(id, Event::Ended("the emulator ended the call".to_owned()));
        }

        Ok(())
    }

    fn data(
        &mut self,
        id: u32,
        flags: u8,
        writer: &Mutex<Writer>,
        on_event: &mut impl FnMut(u32, Event),
    ) -> io::Result<()> {
        self.unanswered += self.payload.len() as u32;

        if self.unanswered >= WINDOW / 4 {
            let mut writer = lock(writer);
            let more = self.unanswered.to_be_bytes();

            writer.write(WINDOW_UPDATE, 0, 0, &more)?;
            writer.write(WINDOW_UPDATE, 0, id, &more)?;
            self.unanswered = 0;
        }

        let padding = match flags & PADDED {
            0 => None,
            _ => self.payload.first().copied(),
        };
        let start = usize::from(padding.is_some());
        let end = self.payload.len().checked_sub(padding.unwrap_or(0).into());

        let Some(content) = end.and_then(|end| self.payload.get(start..end)) else {
            return Err(io::Error::other("the emulator sent a broken frame"));
        };

        let message = self.messages.entry(id).or_default();
        message.extend_from_slice(content);

        while let Some(size) = whole_message(message)? {
            on_event(id, Event::Message(&message[PREFIX..size]));
            message.drain(..size);
        }

        Ok(())
    }
}

fn whole_message(bytes: &[u8]) -> io::Result<Option<usize>> {
    let Some((prefix, rest)) = bytes.split_first_chunk::<PREFIX>() else {
        return Ok(None);
    };

    let [is_compressed, size @ ..] = *prefix;
    let size = u32::from_be_bytes(size) as usize;

    if is_compressed != 0 || size > MESSAGE_MAX {
        return Err(io::Error::other("the emulator sent a broken message"));
    }

    Ok((rest.len() >= size).then_some(PREFIX + size))
}

fn settings(payload: &[u8], writer: &mut Writer) -> io::Result<()> {
    for setting in payload.as_chunks::<6>().0 {
        if setting[..2] != WINDOW_SIZE.to_be_bytes() {
            continue;
        }

        let first_room = i64::from(number(&setting[2..]));
        let more = first_room - writer.first_room;

        writer.first_room = first_room;
        writer.rooms.values_mut().for_each(|room| *room += more);
    }

    writer.write(SETTINGS, ACK, 0, &[])
}

fn add_room(id: u32, more: u32, writer: &mut Writer) {
    let more = i64::from(more & (u32::MAX >> 1));

    if id == 0 {
        writer.room += more;
    } else if let Some(room) = writer.rooms.get_mut(&id) {
        *room += more;
    }
}

fn number(bytes: &[u8]) -> u32 {
    bytes
        .first_chunk()
        .map_or(0, |bytes| u32::from_be_bytes(*bytes))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    fn read_all(chunks: &[Vec<u8>]) -> (Vec<String>, Vec<u8>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut emulator, _) = listener.accept().unwrap();

        let writer = Mutex::new(Writer {
            socket,
            next_id: 3,
            first_room: 10,
            room: 10,
            rooms: HashMap::from([(1, 10)]),
        });
        let mut events = Vec::new();
        let mut on_event = |id: u32, event: Event| {
            events.push(match event {
                Event::Message(bytes) => format!("{id} {}", String::from_utf8_lossy(bytes)),
                Event::Ended(_) => format!("{id} ended"),
            });
        };

        let bytes = chunks.concat();
        let mut reader = bytes.as_slice();
        let mut listener = Listener::default();

        while !reader.is_empty() {
            listener.next(&mut reader, &writer, &mut on_event).unwrap();
        }

        let writer = writer.into_inner().unwrap();
        events.push(format!("room {} {:?}", writer.room, writer.rooms.get(&1)));
        drop(writer);

        let mut answers = Vec::new();
        emulator.read_to_end(&mut answers).unwrap();

        (events, answers)
    }

    #[test]
    fn messages_are_joined_and_split() {
        let (events, answers) = read_all(&[
            frame(SETTINGS, 0, 0, &[0, 4, 0, 0, 0, 30]),
            frame(DATA, 0, 1, b"\0\0\0"),
            frame(DATA, PADDED, 1, b"\x02\0\x03abc\0\0\0\0\x02d.."),
            frame(PING, 0, 0, b"12345678"),
            frame(WINDOW_UPDATE, 0, 0, &5u32.to_be_bytes()),
            frame(DATA, 0, 1, b"e"),
            frame(HEADERS, END_STREAM | END_HEADERS, 7, b"?"),
        ]);

        assert_eq!(events, ["1 abc", "1 de", "7 ended", "room 15 Some(30)"]);

        let expected = [
            frame(SETTINGS, ACK, 0, b""),
            frame(PING, ACK, 0, b"12345678"),
        ];
        assert_eq!(answers, expected.concat());
    }

    #[test]
    fn a_broken_message_is_an_error() {
        assert_eq!(whole_message(b"\0\0\0\0").unwrap(), None);
        assert_eq!(whole_message(b"\0\0\0\0\x02a").unwrap(), None);
        assert_eq!(whole_message(b"\0\0\0\0\0").unwrap(), Some(5));

        assert!(whole_message(b"\x01\0\0\0\0").is_err());
        assert!(whole_message(b"\0\xff\0\0\0").is_err());
    }

    #[test]
    fn a_long_text_has_a_long_size() {
        let mut bytes = Vec::new();
        put_text(&mut bytes, &"a".repeat(127 + 300));

        assert_eq!(bytes[..3], [127, 0xac, 0x02]);
        assert_eq!(bytes.len(), 3 + 427);
    }
}
