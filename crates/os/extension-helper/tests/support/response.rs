//! An in-memory response for the extension helper's test hosts.
use std::io::{self, Cursor, Read};
use tilo_extension::Response;

struct Body {
    data: Cursor<Vec<u8>>,
    status: u16,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.data.read(buf)
    }
}

impl Response for Body {
    fn status(&self) -> u16 {
        self.status
    }
}

pub fn from_bytes(data: &[u8], offset: u64) -> Box<dyn Response> {
    let mut data = Cursor::new(data.to_vec());
    data.set_position(offset);
    Box::new(Body {
        data,
        status: if offset > 0 { 206 } else { 200 },
    })
}
