//! The patch transport between processes: a [`Channel`] (one batch a packet) for what fits a
//! packet, and an immutable shared buffer ([`sealed_blob`]) riding along for a larger batch (a
//! window's first tree of a long list), so no batch is split or streamed. The receiver copies a
//! batch out of the buffer once, into its own memory, before it reads it: the sender cannot
//! change what the receiver validated.
//!
//! The socket never blocks, and a sender never waits on its reader: a batch the socket has no room
//! for while the other side is busy waits here, in order, and goes as soon as the next send,
//! receive or wait finds room. Its host wakes this end once the socket has room while one waits
//! ([`Transport::waits_for_room`]). A full socket is the other side being slow, never the
//! connection failing, so nothing the person did is lost to it.

use std::collections::VecDeque;
use std::io;

use serde::{Deserialize, Serialize};

use super::{MAX_BATCH_BYTES, Transport};
use crate::WireError;
use crate::channel::{Channel, ChannelError};
use crate::shm::{Mapping, sealed_blob};

/// Largest batch carried in the packet itself; a larger one comes in a sealed memfd.
pub const INLINE_BYTES: usize = 12 * 1024;

/// What one packet carries.
#[derive(Serialize, Deserialize)]
enum Carried {
    /// The batch itself.
    Inline(Vec<u8>),
    /// A batch of `len` bytes, in the sealed memfd that comes with the packet.
    Sealed { len: u32 },
}

/// One end of a patch connection between processes.
pub struct ChannelTransport {
    channel: Channel,
    /// The batches sent that the socket had no room for yet, oldest first: each goes, in order,
    /// once the other side read enough.
    unsent: VecDeque<Vec<u8>>,
}

impl ChannelTransport {
    /// Batches over `channel`, which neither sends nor receives with waiting from now on.
    pub fn new(channel: Channel) -> io::Result<Self> {
        channel.set_nonblocking(true)?;
        Ok(Self {
            channel,
            unsent: VecDeque::new(),
        })
    }

    /// Hand the socket every batch waiting for room, oldest first, until it has none.
    fn send_unsent(&mut self) -> Result<(), WireError> {
        while let Some(batch) = self.unsent.front() {
            match self.send_now(batch) {
                Ok(()) => {
                    self.unsent.pop_front();
                }
                Err(ChannelError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                    return Ok(());
                }
                Err(error) => return Err(wire(error)),
            }
        }
        Ok(())
    }

    /// `batch` as one packet: inline, or in a sealed memfd riding along when it is larger.
    fn send_now(&self, batch: &[u8]) -> Result<(), ChannelError> {
        if batch.len() <= INLINE_BYTES {
            return self.channel.send(&Carried::Inline(batch.to_vec()), &[]);
        }
        let len = u32::try_from(batch.len()).map_err(|_| WireError::Overflow)?;
        let fd = sealed_blob("tilo-patch-batch", batch)
            .map_err(|_| WireError::Malformed("a batch's memfd"))?;
        self.channel
            .send(&Carried::Sealed { len }, &[std::os::fd::AsFd::as_fd(&fd)])
    }

    /// The channel, to wait on.
    #[must_use]
    pub fn channel(&self) -> &Channel {
        &self.channel
    }
}

fn wire(error: ChannelError) -> WireError {
    match error {
        ChannelError::Wire(error) => error,
        ChannelError::Closed => WireError::Closed,
        ChannelError::Io(_) => WireError::Malformed("the connection failed"),
    }
}

impl Transport for ChannelTransport {
    fn send(&mut self, batch: Vec<u8>) -> Result<(), WireError> {
        if batch.len() > MAX_BATCH_BYTES {
            return Err(WireError::OverLimit("batch size"));
        }
        self.unsent.push_back(batch);
        self.send_unsent()
    }

    fn waits_for_room(&self) -> bool {
        !self.unsent.is_empty()
    }

    fn recv(&mut self) -> Result<Option<Vec<u8>>, WireError> {
        // What waited for room goes first: reading is a turn of this side, and the other side
        // may have read since.
        self.send_unsent()?;
        let received = match self.channel.recv::<Carried>() {
            Ok(received) => received,
            Err(ChannelError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {
                return Ok(None);
            }
            Err(error) => return Err(wire(error)),
        };
        match received.message {
            Carried::Inline(batch) => {
                if !received.fds.is_empty() {
                    return Err(WireError::Malformed("a descriptor with an inline batch"));
                }
                Ok(Some(batch))
            }
            Carried::Sealed { len } => {
                let [fd] = <[_; 1]>::try_from(received.fds)
                    .map_err(|_| WireError::Malformed("a sealed batch without its memfd"))?;
                let len = len as usize;
                if len > MAX_BATCH_BYTES {
                    return Err(WireError::OverLimit("batch size"));
                }
                let mapping = Mapping::map_sealed(&fd, true, len, len.saturating_add(1 << 16))
                    .map_err(|_| WireError::Malformed("a batch's memfd"))?;
                let bytes = mapping.get(0, len).ok_or(WireError::Truncated)?;
                Ok(Some(bytes.to_vec()))
            }
        }
    }

    /// The channel is non-blocking: a reader that must have its answer waits here until the
    /// other side sends one or its end closes, handing over what waited for room as the other
    /// side makes it, since the answer may wait on it.
    fn wait(&mut self) -> Result<bool, WireError> {
        use rustix::event::{PollFd, PollFlags, poll};
        loop {
            self.send_unsent()?;
            let flags = if self.unsent.is_empty() {
                PollFlags::IN
            } else {
                PollFlags::IN | PollFlags::OUT
            };
            let mut waiting = [PollFd::new(&self.channel, flags)];
            match poll(&mut waiting, None) {
                Ok(_)
                    if waiting[0].revents().intersects(
                        PollFlags::IN | PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL,
                    ) =>
                {
                    return Ok(true);
                }
                // Only room for what waited: hand it over and wait on.
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return Err(WireError::Closed),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::disallowed_methods,
        reason = "a test drives a real thread and waits on the real clock, as the transport does"
    )]

    use super::*;

    #[test]
    fn small_and_large_batches_arrive_whole_and_in_order() {
        let (a, b) = Channel::pair().expect("a pair");
        let mut app = ChannelTransport::new(a).expect("an end");
        let mut window = ChannelTransport::new(b).expect("an end");
        assert_eq!(window.recv(), Ok(None), "nothing sent yet");
        let small = vec![7_u8; 100];
        let large: Vec<u8> = (0..200_000_u32).map(|i| (i % 251) as u8).collect();
        app.send(small.clone()).expect("sends");
        app.send(large.clone()).expect("sends");
        assert_eq!(window.recv(), Ok(Some(small)));
        assert_eq!(window.recv(), Ok(Some(large)));
        assert_eq!(window.recv(), Ok(None));
        drop(app);
        assert_eq!(window.recv(), Err(WireError::Closed), "the app went away");
        assert_eq!(window.recv(), Err(WireError::Closed), "and stays gone");
        assert_eq!(
            window.send(vec![1]),
            Err(WireError::Closed),
            "nothing reaches it"
        );
    }

    /// A reader busy elsewhere while far more is sent than the socket holds loses none of it:
    /// every batch, small and large, arrives once it reads, in the order sent, and nothing sent
    /// was an error.
    #[test]
    fn a_reader_that_reads_late_gets_everything_sent_meanwhile_in_order() {
        let (a, b) = Channel::pair().expect("a pair");
        let mut sender = ChannelTransport::new(a).expect("an end");
        let mut reader = ChannelTransport::new(b).expect("an end");
        let sent: Vec<Vec<u8>> = (0..5_000_u32)
            .map(|i| {
                let len = if i % 100 == 0 { INLINE_BYTES * 3 } else { 600 };
                // Numbered, so one that went missing, came twice or out of turn shows.
                let mut batch = i.to_le_bytes().to_vec();
                batch.resize(len, 0x5a);
                batch
            })
            .collect();
        for batch in &sent {
            sender
                .send(batch.clone())
                .expect("a full socket is no failure");
        }
        assert!(
            !sender.unsent.is_empty(),
            "more was sent than the socket holds"
        );
        let mut received = Vec::new();
        while received.len() < sent.len() {
            match reader.recv().expect("reads") {
                Some(batch) => received.push(batch),
                // The reader read everything there was room for: the sender's next turn hands
                // over what waited.
                None => assert_eq!(sender.recv(), Ok(None), "nothing came back"),
            }
        }
        assert_eq!(received, sent);
        assert!(sender.unsent.is_empty());
        assert_eq!(reader.recv(), Ok(None));
    }

    /// What waits for room is handed over while its sender waits for an answer: an answer that
    /// waits on it comes.
    #[test]
    fn waiting_for_an_answer_hands_over_what_waited_for_room() {
        let (a, b) = Channel::pair().expect("a pair");
        let mut asking = ChannelTransport::new(a).expect("an end");
        let mut answering = ChannelTransport::new(b).expect("an end");
        let count = 3_000_usize;
        for _ in 0..count {
            asking.send(vec![7_u8; 600]).expect("sends");
        }
        assert!(
            !asking.unsent.is_empty(),
            "more was sent than the socket holds"
        );
        let answered = std::thread::spawn(move || {
            let mut read = 0;
            while read < count {
                answering.wait().expect("waits");
                while answering.recv().expect("reads").is_some() {
                    read += 1;
                }
            }
            answering.send(b"all of it".to_vec()).expect("answers");
            answering
        });
        loop {
            assert_eq!(asking.wait(), Ok(true));
            if let Some(answer) = asking.recv().expect("reads") {
                assert_eq!(answer, b"all of it");
                break;
            }
        }
        drop(answered.join().expect("the answering end"));
    }

    /// A reader that must have its answer waits for it: the other side sends a moment later,
    /// and nothing sent yet is no error.
    #[test]
    fn waiting_for_an_answer_that_comes_later_reads_it() {
        let (a, b) = Channel::pair().expect("a pair");
        let mut reader = ChannelTransport::new(a).expect("an end");
        let mut answering = ChannelTransport::new(b).expect("an end");
        let sent = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            answering.send(b"late".to_vec()).expect("sends");
        });
        assert_eq!(reader.recv(), Ok(None), "nothing sent yet");
        assert_eq!(reader.wait(), Ok(true), "the reader waits for the answer");
        assert_eq!(reader.recv(), Ok(Some(b"late".to_vec())));
        sent.join().expect("the answering end ends");
    }
}
