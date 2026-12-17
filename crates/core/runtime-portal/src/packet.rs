//! Typed packets on a connected `SOCK_SEQPACKET` socket: one postcard value per
//! packet, with the descriptors the value names carried beside it as
//! `SCM_RIGHTS`. macOS has no local packet sockets, so there a packet is framed
//! on a stream socket (`packet::stream`). On Windows a packet is a message on a message-mode pipe, and
//! the handles it carries are moved by the side that holds the process at the other end
//! (`packet::windows`).
//!
//! A message type states its descriptors in its own fields: a field marked
//! `#[serde(with = "packet::fd")]` (or [`optional_fd`]) is a descriptor. Writing
//! the value collects those fields' descriptors in the order the encoding visits
//! them, and reading it hands the received descriptors back to the same fields in
//! the same order. So the count each message carries is checked in one place,
//! here: a packet with fewer descriptors than its value names, or more, is
//! refused, and no caller counts them by hand.
//!
//! The packet boundary is the message boundary, so neither side buffers a stream
//! or frames a length.
//!
//! Every packet starts with the link's [`VERSION`], so a side built before a message changed
//! reads it as another version and says so, rather than reading the changed bytes as its own
//! message. A packet without a version is one written before the link was versioned.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
mod stream;
#[cfg(windows)]
mod windows;

/// A descriptor a packet carries: the file descriptor itself on Unix. On Windows a packet wraps
/// the platform's descriptor ([`tilo_socket::Descriptor`]) with the direction handles move on the
/// link ([`windows::Descriptor`]).
#[cfg(unix)]
pub type Descriptor = std::os::fd::OwnedFd;
#[cfg(windows)]
pub use windows::Descriptor;
/// There are no packet sockets where there are no descriptors. Nothing can own a
/// value of this type, so copying one owns nothing either.
#[cfg(not(any(unix, windows)))]
#[derive(Clone, Copy, Debug)]
pub enum Descriptor {}

/// The descriptor a connected local socket is, to hand on: the socket itself on Unix, the pipe on
/// Windows.
#[cfg(any(unix, windows))]
#[must_use]
pub fn descriptor_of(stream: tilo_socket::Stream) -> Descriptor {
    #[cfg(unix)]
    {
        stream.into()
    }
    #[cfg(windows)]
    {
        Descriptor::new(stream)
    }
}

/// The descriptor of a memory buffer the system made (`tilo-render-protocol`'s sealed blob), to
/// hand on in a packet: its own file descriptor on Unix, and on Windows the section's handle,
/// which a packet carries as it is.
///
/// # Errors
/// Windows could not say what kind of handle the buffer holds.
#[cfg(any(unix, windows))]
pub fn descriptor_of_buffer(buffer: Buffer) -> io::Result<Descriptor> {
    #[cfg(unix)]
    {
        Ok(buffer)
    }
    #[cfg(windows)]
    {
        Descriptor::try_from(buffer)
    }
}

/// A buffer the system made and sealed, as [`descriptor_of_buffer`] takes it.
#[cfg(unix)]
pub type Buffer = std::os::fd::OwnedFd;
#[cfg(windows)]
pub type Buffer = std::os::windows::io::OwnedHandle;

/// The raw form of a descriptor a value being written names.
#[cfg(unix)]
type Raw = std::os::fd::RawFd;
#[cfg(windows)]
type Raw = std::os::windows::io::RawHandle;
/// The most descriptors (on Windows, handles) one packet carries.
#[cfg(any(unix, windows))]
use crate::process_link::MAX_FDS;

/// The largest packet: a workspace's policy as one app sees it, which the session
/// bounds at 64 KiB, and the rest of its message.
pub const MAX_PACKET: usize = 96 * 1024;

/// The version of every packet on this link, written first: a message whose shape changed is a
/// higher version, and a side of another build answers the mismatch by name instead of reading
/// the bytes as its own message. The messages' layout is pinned under this number
/// (`tools/policy/stored_layouts.toml`, "process link"): a change to one fails until it is raised.
pub const VERSION: u8 = 13;

/// The link version [`SPOKEN_SINCE_RUNTIME_INTERFACE`] is for: always [`VERSION`], which this
/// build fails to compile without, so raising the link's version names the runtime interface
/// version its apps start at in the same change.
pub const SPOKEN_SINCE_VERSION: u8 = 13;

/// The first runtime interface version whose apps all speak link [`VERSION`]. An app runs on the
/// tilolang runtime it was built with, and that runtime's process is the other side of this
/// link, so an app built before the link's version changed cannot talk to this daemon. The
/// runtime interface's oldest version served
/// (`runtime_interface::OLDEST_RUNTIME_INTERFACE_VERSION`) is kept at or above this number
/// (`tools/policy/check_interfaces.py` fails a tree where it is not), so such an app is refused at
/// install with the interfaces it needs, which sends the device for a newer build, instead of
/// starting and never answering.
///
/// Raising the link's version raises the runtime interface's version past the one it landed at
/// and sets this to that new version: version 13 hands a clipboard connection to
/// the bound window. Every app built from runtime interface 76 speaks it.
pub const SPOKEN_SINCE_RUNTIME_INTERFACE: u32 = 76;

const _: () = assert!(
    SPOKEN_SINCE_VERSION == VERSION,
    "the process link's version changed: raise the runtime interface's version, set \
     SPOKEN_SINCE_RUNTIME_INTERFACE and OLDEST_RUNTIME_INTERFACE_VERSION to it, and \
     SPOKEN_SINCE_VERSION to VERSION"
);

/// The byte a versioned packet starts with. No message variant has this index, so a packet that
/// does not start with it was written before the link carried a version. A page has no
/// descriptors and so no process link: only a Unix or Windows side reads and writes it.
#[cfg(any(unix, windows))]
const VERSIONED: u8 = 0xFF;

thread_local! {
    /// The descriptors of the value being written, in the order its encoding met them.
    #[cfg(any(unix, windows))]
    static OUTGOING: RefCell<Option<Vec<Raw>>> = const { RefCell::new(None) };
    /// The descriptors of the packet being read, until its value takes them.
    static INCOMING: RefCell<Option<VecDeque<Descriptor>>> = const { RefCell::new(None) };
}

/// A message that travels as one packet.
pub trait Packet: Serialize + DeserializeOwned {
    /// What a message must hold beyond its shape to be read (a length under its
    /// limit): the reason it is refused otherwise.
    ///
    /// # Errors
    /// Why the message is refused.
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }

    /// Write `self` on `socket` with the descriptors it names.
    ///
    /// # Errors
    /// The socket's error, a value that does not encode or is over [`MAX_PACKET`],
    /// or [`io::ErrorKind::Unsupported`] where there are no packet sockets.
    fn send(&self, socket: &Descriptor) -> io::Result<()> {
        send(socket, self)
    }

    /// The next message on `socket`; `None` once the peer is gone.
    ///
    /// # Errors
    /// The socket's error, or a packet that is not one message with exactly the
    /// descriptors it names.
    fn receive(socket: &Descriptor) -> io::Result<Option<Self>> {
        receive(socket, true)
    }

    /// The next message on `socket` if one is waiting; `None` when none is, or
    /// the peer is gone.
    ///
    /// # Errors
    /// As [`Packet::receive`].
    fn try_receive(socket: &Descriptor) -> io::Result<Option<Self>> {
        match receive(socket, false) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            other => other,
        }
    }
}

#[cfg(any(unix, windows))]
fn invalid(what: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

#[cfg(not(any(unix, windows)))]
fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "packet sockets carry descriptors only on Unix",
    )
}

#[cfg_attr(
    not(any(unix, windows)),
    allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "here a descriptor has no values, and its callers hold a reference to one"
    )
)]
fn send<T: Packet>(socket: &Descriptor, message: &T) -> io::Result<()> {
    #[cfg(any(unix, windows))]
    {
        OUTGOING.with(|outgoing| *outgoing.borrow_mut() = Some(Vec::new()));
        let encoded = postcard::to_stdvec(message);
        let raw = OUTGOING
            .with(|outgoing| outgoing.borrow_mut().take())
            .unwrap_or_default();
        let encoded =
            encoded.map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        // What does not fit is refused by name: a sender reading "invalid input parameter" of no
        // message cannot tell a packet over its size from one over its descriptors.
        let too_large = encoded.len().saturating_add(2) > MAX_PACKET;
        // An empty packet with no descriptors is how the socket reads its end.
        if encoded.is_empty() && raw.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an empty packet with no descriptors reads as the socket's end",
            ));
        }
        if too_large {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a packet of {} bytes is over the {MAX_PACKET} bytes a message may carry",
                    encoded.len().saturating_add(2)
                ),
            ));
        }
        if raw.len() > MAX_FDS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a packet carrying {} descriptors is over the {MAX_FDS} a message may carry",
                    raw.len()
                ),
            ));
        }
        let mut packet = Vec::with_capacity(encoded.len().saturating_add(2));
        packet.extend_from_slice(&[VERSIONED, VERSION]);
        packet.extend_from_slice(&encoded);
        #[cfg(windows)]
        {
            windows::send(socket, &packet, &raw)
        }
        #[cfg(unix)]
        {
            use std::os::fd::{AsFd as _, BorrowedFd};
            // SAFETY: every descriptor was read from a field of `message`, which stays
            // borrowed until the packet is sent.
            let fds: Vec<BorrowedFd<'_>> = raw
                .iter()
                .map(|fd| unsafe { BorrowedFd::borrow_raw(*fd) })
                .collect();
            send_raw(socket.as_fd(), &packet, &fds)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (socket, message);
        Err(unsupported())
    }
}

#[cfg_attr(
    not(any(unix, windows)),
    allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "here a descriptor has no values, and its callers hold a reference to one"
    )
)]
fn receive<T: Packet>(socket: &Descriptor, wait: bool) -> io::Result<Option<T>> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::fd::AsFd as _;
        let mut buffer = vec![0_u8; MAX_PACKET];
        let Some((length, fds)) =
            crate::message::receive_waiting(socket.as_fd(), &mut buffer, wait)?
        else {
            return Ok(None);
        };
        decode(buffer.get(..length).unwrap_or_default(), fds).map(Some)
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    {
        use std::os::fd::AsFd as _;
        let Some((bytes, fds)) = stream::receive(socket.as_fd(), wait)? else {
            return Ok(None);
        };
        decode(&bytes, fds).map(Some)
    }
    #[cfg(windows)]
    {
        let Some((bytes, handles)) = windows::receive(socket, wait)? else {
            return Ok(None);
        };
        decode(&bytes, handles).map(Some)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (socket, wait);
        Err(unsupported())
    }
}

/// `packet` on `socket` as one packet, as it is, with `fds` beside it.
#[cfg(unix)]
pub(crate) fn send_raw(
    socket: std::os::fd::BorrowedFd<'_>,
    packet: &[u8],
    fds: &[std::os::fd::BorrowedFd<'_>],
) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    return crate::message::send_bytes(socket, packet, fds);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    stream::send(socket, packet, fds)
}

/// Whether the peer behind `socket` closed its end. Never waits.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
pub(crate) fn hung_up(socket: &Descriptor) -> bool {
    use std::os::fd::AsFd as _;
    stream::hung_up(socket.as_fd())
}

/// The message `bytes` hold, with the descriptors `fds` in the fields that name them. A packet
/// of another [`VERSION`], or one written before the link carried a version, is refused naming
/// both, never read by this build's shapes.
#[cfg(any(unix, windows))]
fn decode<T: Packet>(bytes: &[u8], fds: Vec<Descriptor>) -> io::Result<T> {
    match bytes {
        [] => Err(invalid("a packet with no version")),
        [VERSIONED, version, message @ ..] if *version != VERSION => Err(invalid(format!(
            "the other side speaks process link version {version}; this build speaks \
             {VERSION}: update Tilo"
        ))),
        [VERSIONED, _, message @ ..] => decoded(message, fds),
        [VERSIONED] => Err(invalid("a packet that names no version")),
        _ => Err(invalid(
            "a packet with no version: the other side runs a build from before the process link \
             was versioned; update Tilo",
        )),
    }
}

/// The message `bytes` hold at this build's [`VERSION`].
#[cfg(any(unix, windows))]
fn decoded<T: Packet>(bytes: &[u8], fds: Vec<Descriptor>) -> io::Result<T> {
    INCOMING.with(|incoming| *incoming.borrow_mut() = Some(fds.into()));
    let decoded = postcard::take_from_bytes::<T>(bytes);
    let left = INCOMING
        .with(|incoming| incoming.borrow_mut().take())
        .unwrap_or_default();
    let (message, rest) = decoded.map_err(invalid)?;
    if !rest.is_empty() {
        return Err(invalid("a packet holds more than its message"));
    }
    if !left.is_empty() {
        return Err(invalid(
            "a packet carries more descriptors than its message names",
        ));
    }
    message.check().map_err(invalid)?;
    Ok(message)
}

/// A field that is a descriptor the packet carries: `#[serde(with = "packet::fd")]`.
/// It is written as nothing; the descriptor goes beside the packet.
pub mod fd {
    use std::collections::VecDeque;

    use super::{Descriptor, Deserialize as _, Deserializer, INCOMING, Serializer};

    /// # Errors
    /// Outside a packet: a descriptor travels only beside one.
    pub fn serialize<S: Serializer>(fd: &Descriptor, serializer: S) -> Result<S::Ok, S::Error> {
        #[cfg(unix)]
        {
            use serde::ser::Error as _;
            use std::os::fd::AsRawFd as _;
            let carried = super::OUTGOING.with(|outgoing| {
                outgoing
                    .borrow_mut()
                    .as_mut()
                    .map(|fds| fds.push(fd.as_raw_fd()))
                    .is_some()
            });
            if !carried {
                return Err(S::Error::custom(
                    "a descriptor travels only beside a packet",
                ));
            }
            serializer.serialize_unit()
        }
        #[cfg(windows)]
        {
            use serde::ser::Error as _;
            use std::os::windows::io::AsRawHandle as _;
            let carried = super::OUTGOING.with(|outgoing| {
                outgoing
                    .borrow_mut()
                    .as_mut()
                    .map(|handles| handles.push(fd.as_raw_handle()))
                    .is_some()
            });
            if !carried {
                return Err(S::Error::custom(
                    "a descriptor travels only beside a packet",
                ));
            }
            serializer.serialize_unit()
        }
        #[cfg(not(any(unix, windows)))]
        {
            use serde::ser::Error as _;
            let _ = (fd, serializer);
            Err(S::Error::custom("there are no descriptors here"))
        }
    }

    /// # Errors
    /// A packet that carries none for this field.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Descriptor, D::Error> {
        use serde::de::Error as _;
        <()>::deserialize(deserializer)?;
        INCOMING
            .with(|incoming| incoming.borrow_mut().as_mut().and_then(VecDeque::pop_front))
            .ok_or_else(|| D::Error::custom("a packet without a descriptor its message names"))
    }
}

/// A field that is a descriptor the packet may carry:
/// `#[serde(with = "packet::optional_fd")]`.
pub mod optional_fd {
    use super::{Descriptor, Deserialize, Deserializer, Serialize, Serializer};

    struct Carried<'a>(&'a Descriptor);

    impl Serialize for Carried<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            super::fd::serialize(self.0, serializer)
        }
    }

    struct Taken(Descriptor);

    impl<'de> Deserialize<'de> for Taken {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            super::fd::deserialize(deserializer).map(Self)
        }
    }

    /// # Errors
    /// As [`super::fd::serialize`].
    #[allow(
        clippy::ref_option,
        reason = "serde's `with` hands the field by reference"
    )]
    pub fn serialize<S: Serializer>(
        fd: &Option<Descriptor>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        fd.as_ref().map(Carried).serialize(serializer)
    }

    /// # Errors
    /// As [`super::fd::deserialize`].
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Descriptor>, D::Error> {
        Ok(Option::<Taken>::deserialize(deserializer)?.map(|taken| taken.0))
    }
}

/// A field that is a list of descriptors the packet carries, in order:
/// `#[serde(with = "packet::fds")]`, where a message's trailing descriptors are a list whose
/// length its value does not otherwise name.
pub mod fds {
    use super::{Descriptor, Deserialize, Deserializer, Serialize, Serializer};

    struct Carried<'a>(&'a Descriptor);

    impl Serialize for Carried<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            super::fd::serialize(self.0, serializer)
        }
    }

    struct Taken(Descriptor);

    impl<'de> Deserialize<'de> for Taken {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            super::fd::deserialize(deserializer).map(Self)
        }
    }

    /// # Errors
    /// As [`super::fd::serialize`].
    pub fn serialize<S: Serializer>(fds: &[Descriptor], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(fds.iter().map(Carried))
    }

    /// # Errors
    /// As [`super::fd::deserialize`].
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Descriptor>, D::Error> {
        Ok(Vec::<Taken>::deserialize(deserializer)?
            .into_iter()
            .map(|taken| taken.0)
            .collect())
    }
}

/// A connected pair of packet sockets (on macOS, of stream sockets that carry packets).
///
/// # Errors
/// The system's error, or [`io::ErrorKind::Unsupported`] off Unix and Windows.
pub fn pair() -> io::Result<(Descriptor, Descriptor)> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
        Ok(socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC,
            None,
        )?)
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    return stream::pair();
    #[cfg(windows)]
    return windows::pair();
    #[cfg(not(any(unix, windows)))]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "packet socket pairs are made on Unix and Windows only",
    ))
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    #[derive(Debug, Serialize, Deserialize)]
    enum Message {
        Plain(String),
        One {
            name: String,
            #[serde(with = "fd")]
            connection: Descriptor,
        },
        Maybe {
            #[serde(with = "optional_fd")]
            first: Option<Descriptor>,
            #[serde(with = "fd")]
            second: Descriptor,
        },
        Long(u64),
        Many {
            #[serde(with = "fds")]
            connections: Vec<Descriptor>,
        },
    }

    /// Raising the link's version names the runtime interface version its apps start at, and
    /// stops serving the apps before it.
    #[test]
    fn apps_that_speak_an_older_link_are_not_served() {
        let since = SPOKEN_SINCE_RUNTIME_INTERFACE;
        assert!(
            runtime_interface::OLDEST_RUNTIME_INTERFACE_VERSION >= since,
            "apps built against runtime interface versions before {since} speak an older \
             process link: raise OLDEST_RUNTIME_INTERFACE_VERSION to {since}"
        );
    }

    impl Packet for Message {
        fn check(&self) -> Result<(), &'static str> {
            match self {
                Self::Long(length) if *length > 10 => Err("over its limit"),
                _ => Ok(()),
            }
        }
    }

    fn connection() -> (std::os::unix::net::UnixStream, Descriptor) {
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        (ours, theirs.into())
    }

    tilo_test_env::scenario! {
        fn typed_packets_with_their_descriptors;

        phase a_message_arrives_with_the_descriptors_it_names_in_their_fields;
        {
            let (a, b) = pair().unwrap();
            Message::Plain("hello".into()).send(&a).unwrap();
            assert!(matches!(Message::receive(&b).unwrap(), Some(Message::Plain(text)) if text == "hello"));

            let (mut first_end, first) = connection();
            let (mut second_end, second) = connection();
            Message::Maybe { first: Some(first), second }.send(&a).unwrap();
            let Some(Message::Maybe { first: Some(first), second }) = Message::receive(&b).unwrap() else {
                panic!("both descriptors arrive in their fields");
            };
            first_end.write_all(b"1").unwrap();
            second_end.write_all(b"2").unwrap();
            let mut byte = [0_u8; 1];
            std::os::unix::net::UnixStream::from(first).read_exact(&mut byte).unwrap();
            assert_eq!(&byte, b"1", "the first field holds the first descriptor");
            std::os::unix::net::UnixStream::from(second).read_exact(&mut byte).unwrap();
            assert_eq!(&byte, b"2");

            let (_end, second) = connection();
            Message::Maybe { first: None, second }.send(&a).unwrap();
            assert!(matches!(Message::receive(&b).unwrap(), Some(Message::Maybe { first: None, .. })));
            drop(a);
            assert!(Message::receive(&b).unwrap().is_none(), "a closed socket ends");
        }

        phase a_list_of_descriptors_arrives_in_order;
        // A message whose trailing descriptors are a list carries as many as it has, in order:
        // the release of a launch states no count, so the packet does.
        {
            let (a, b) = pair().unwrap();
            let mut carried = Vec::new();
            for byte in [b"1", b"2", b"3"] {
                let (mut end, fd) = connection();
                // The byte stays queued for its reader after this end closes.
                end.write_all(byte).unwrap();
                drop(end);
                carried.push(fd);
            }
            Message::Many { connections: carried }.send(&a).unwrap();
            let Some(Message::Many { connections }) = Message::receive(&b).unwrap() else {
                panic!("the list arrives as a list");
            };
            assert_eq!(connections.len(), 3, "every descriptor the packet carried");
            for (fd, expected) in connections.into_iter().zip([b"1", b"2", b"3"]) {
                let mut byte = [0_u8; 1];
                std::os::unix::net::UnixStream::from(fd)
                    .read_exact(&mut byte)
                    .unwrap();
                assert_eq!(&byte, expected, "in the order the list names them");
            }
            Message::Many {
                connections: Vec::new(),
            }
            .send(&a)
            .unwrap();
            assert!(matches!(
                Message::receive(&b).unwrap(),
                Some(Message::Many { connections }) if connections.is_empty()
            ));
        }

        phase a_packet_without_its_descriptors_or_with_more_is_refused;
        {
            use std::os::fd::AsFd as _;
            let (a, b) = pair().unwrap();
            let bytes = postcard::to_stdvec(&(1_u32, "name")).unwrap();
            send_raw(a.as_fd(), &bytes, &[]).unwrap();
            assert_eq!(Message::receive(&b).unwrap_err().kind(), io::ErrorKind::InvalidData);
            let (_end, extra) = connection();
            let plain = postcard::to_stdvec(&(0_u32, "hello")).unwrap();
            send_raw(a.as_fd(), &plain, &[extra.as_fd()]).unwrap();
            assert_eq!(Message::receive(&b).unwrap_err().kind(), io::ErrorKind::InvalidData);
            send_raw(a.as_fd(), b"\xff", &[]).unwrap();
            assert!(Message::receive(&b).is_err(), "no message");
        }

        phase a_packet_of_another_build_is_refused_by_name;
        {
            use std::os::fd::AsFd as _;
            let (a, b) = pair().unwrap();
            // A build from before the link carried a version: the message's own bytes, no
            // version first.
            let old = postcard::to_stdvec(&Message::Plain("hello".into())).unwrap();
            send_raw(a.as_fd(), &old, &[]).unwrap();
            let error = Message::receive(&b).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(error.to_string().contains("no version"), "{error}");
            // A build after this one speaks a version this one does not: both are named, so
            // whoever reads it knows which side updates.
            let mut newer = vec![0xFF, VERSION.saturating_add(1)];
            newer.extend(postcard::to_stdvec(&Message::Plain("hello".into())).unwrap());
            send_raw(a.as_fd(), &newer, &[]).unwrap();
            let error = Message::receive(&b).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(
                error.to_string().contains(&format!("version {}", VERSION + 1)),
                "it names the other side's version: {error}"
            );
            assert!(
                error.to_string().contains(&format!("speaks {VERSION}")),
                "it names this build's version: {error}"
            );
        }

        phase a_message_its_check_refuses_is_refused;
        {
            let (a, b) = pair().unwrap();
            Message::Long(11).send(&a).unwrap();
            assert_eq!(Message::receive(&b).unwrap_err().kind(), io::ErrorKind::InvalidData);
            Message::Long(3).send(&a).unwrap();
            assert!(matches!(Message::receive(&b).unwrap(), Some(Message::Long(3))));
        }

        phase nothing_waiting_is_none_without_blocking;
        {
            let (a, b) = pair().unwrap();
            assert!(Message::try_receive(&b).unwrap().is_none());
            Message::Long(1).send(&a).unwrap();
            assert!(matches!(Message::try_receive(&b).unwrap(), Some(Message::Long(1))));
        }

        phase a_descriptor_outside_a_packet_does_not_encode;
        {
            let (_end, connection) = connection();
            assert!(postcard::to_stdvec(&Message::One { name: "x".into(), connection }).is_err());
        }
    }
}
