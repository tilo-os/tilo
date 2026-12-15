//! A private connection from trusted guest setup to its supervisor. The daemon
//! already sees setup and all its descendants as the app. Only the supervisor
//! holds the callback and chooses the workspace and action. Setup can send
//! only a Terminal document command. Its descriptor closes on guest exec.

use std::io;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use super::{Command, RecordError, Records};

type Answer = Result<serde_json::Value, RecordError>;

#[derive(Clone)]
pub(crate) struct Line(Arc<Mutex<UnixStream>>);

impl PartialEq for Line {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Line {}

impl Line {
    pub(crate) fn new(stream: UnixStream) -> Self {
        Self(Arc::new(Mutex::new(stream)))
    }

    pub(super) fn ask(&self, command: &Command) -> Answer {
        let mut stream = self.0.lock().map_err(|_| RecordError::Unreachable)?;
        let exchange = send(&mut stream, command).and_then(|()| receive(&mut stream));
        let answer = exchange.unwrap_or_else(|error| {
            let _ = stream.shutdown(std::net::Shutdown::Both);
            Err(RecordError::Store(error.to_string()))
        });
        drop(stream);
        answer
    }
}

impl Records {
    pub(crate) fn serve_setup(self) -> io::Result<UnixStream> {
        let (mut stream, setup) = UnixStream::pair()?;
        std::thread::Builder::new()
            .name("ush-records".into())
            .spawn(move || {
                while let Ok(command) = receive::<Command>(&mut stream) {
                    if send(&mut stream, &self.ask(&command)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(setup)
    }
}

const FRAME: wire_frame::Framing = wire_frame::Framing::big_endian(16 * 1024 * 1024).reject_empty();

fn send(stream: &mut UnixStream, value: &impl serde::Serialize) -> io::Result<()> {
    FRAME
        .write(stream, &serde_json::to_vec(value)?)
        .map_err(io::Error::other)
}

fn receive<T: serde::de::DeserializeOwned>(stream: &mut UnixStream) -> io::Result<T> {
    let bytes = FRAME
        .read(stream)
        .map_err(io::Error::other)?
        .ok_or(io::ErrorKind::UnexpectedEof)?;
    Ok(serde_json::from_slice(&bytes)?)
}
