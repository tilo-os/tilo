//! Direct sync of one workspace between two of its devices, with no
//! workspace host in between, over whatever carries the link between them: a
//! native device's iroh connection ([`iroh::endpoint::Connection`]) or a
//! page's WebTransport session ([`tilo_server_client::link::Link`], both
//! [`Transport`]).
//!
//! The transport proves the remote device key, so a device that is not a
//! certified, unrevoked device of the workspace's members is refused before a
//! frame is read, and everything it sends is admitted as its own live
//! traffic through [`StatePeer::receive_from`], the same admission a workspace
//! host's relayed delta takes.
//!
//! A link is three streams. Each side opens one unidirectional stream of
//! length-prefixed postcard [`NeighbourMsg`] frames: what the other may lack
//! first, then every message it publishes while the link lasts. A
//! bidirectional control stream carries the dialling device's ask for the
//! other device's retained history ([`DirectSync::with_store`]) and the frames
//! its store holds, so a device that carries a workspace's history serves a
//! member the same way a host does.
//!
//! What a link carries, a device that links again already holds most of: the
//! dialling device says what it has of the workspace's own history as the link
//! opens ([`DirectSync::holds_tell`], its document's heads in the ask's
//! `since`), and the device that accepted answers the changes after those
//! heads. Heads it cannot place — another epoch's, or a history compacted past
//! them — are answered every change, so a device is never left behind. A
//! device built before the tell says nothing and is answered the whole state,
//! as it always was.
//!
//! A frame can come ahead of what it builds on, or what it builds on can be
//! lost: a workspace's changes reach a member both as the host forwards
//! another member's frame and as the host publishes its own governance. A
//! device that then has a change it cannot apply asks the device
//! that sent it, over the same link, for the state that device holds
//! ([`NeighbourMsg::SyncReq`]), and that device answers on that link alone
//! with what a link starts with ([`DirectSync::catch_up`]): its certificate
//! and, from a device keeping the workspace for its person, its governance and
//! a checkpoint of every record. What the waiting change builds on comes with
//! it, wherever the change came from.
//!
//! A device that takes the workspace's records only as it opens them — a page,
//! a browser environment — says so when it names the workspace
//! ([`DirectSync::when_opened`]): it is replayed the records every device is
//! sent and each chain's newest part, and the history of any other record once
//! it opens it ([`DirectSync::open_record`]). A link from such a device carries
//! only the frames such a device sends.
//!
//! A host of several workspaces answers them all on [`DIRECT_ALPN`] through
//! one [`Serving`], which dispatches each connection to the workspace its
//! first frame names and admits the device at its other end before the link
//! listens ([`Serving::admitting`]).
//!
//! Each end of a link answers the other's own writes it took in, or refused
//! for good, on a unidirectional stream of its own opened after its frames'
//! ([`Answered`]); a device that takes the workspace's records only as it opens
//! them answers none, as it keeps no copy of the workspace. A store device
//! keeps which of its own writes no other device keeping the workspace has
//! answered yet ([`crate::reach`]), and sends them again on each link that comes
//! up, so a write made while every other device was away is answered once one
//! links.

#[cfg(not(target_arch = "wasm32"))]
use crate::frames::Budget;
use crate::frames::{
    Cursor, ENDINGS, MAX_FRAME_BYTES, OUTGOING, REFUSED, advance, author_of, bump,
    cursors as cursors_of, from_device,
};
use crate::join::WorkspaceId;
use crate::peer_handle;
pub use crate::replica::Replica;
use crate::retained::Frame;
#[cfg(not(target_arch = "wasm32"))]
use crate::store::{Store, StoreError};
use crate::transport::{StreamRecv, StreamSend, Transport};
use crate::{NeighbourMsg, StatePeer, TransportOrigin};
use collab_types::signer::DeviceSigner;
#[cfg(not(target_arch = "wasm32"))]
use iroh::endpoint::Connection;
#[cfg(not(target_arch = "wasm32"))]
use iroh::protocol::{AcceptError, ProtocolHandler};
#[cfg(not(target_arch = "wasm32"))]
use iroh::{Endpoint, EndpointAddr};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};
use tilo_server_protocol::ended::WorkspaceDeletion;
use tilo_server_protocol::refusal::Refusal;
use tokio::sync::{broadcast, watch};
use tracing::Instrument as _;
use web_time::SystemTime;

/// ALPN of a direct link between two devices of one workspace, on which each
/// answers the other's writes ([`Answered`]).
pub use tilo_server_protocol::transport::DIRECT_ALPN;

/// The frame bytes a device's links carried, each way, as
/// [`DirectSync::traffic`] answers them: what a test reads to measure what a
/// link sends on a reconnect, control frames and content included.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
    /// The bytes its links wrote.
    pub sent: u64,
    /// The bytes its links read.
    pub received: u64,
}

/// Where a device's links count the bytes they write and read ([`Traffic`]).
#[derive(Clone, Default)]
struct Counters {
    sent: Arc<std::sync::atomic::AtomicU64>,
    received: Arc<std::sync::atomic::AtomicU64>,
}

impl Counters {
    fn adding(&self, sent: bool, bytes: usize) {
        let counter = if sent { &self.sent } else { &self.received };
        counter.fetch_add(
            u64::try_from(bytes).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    fn traffic(&self) -> Traffic {
        let read = |counter: &std::sync::atomic::AtomicU64| {
            counter.load(std::sync::atomic::Ordering::Relaxed)
        };
        Traffic {
            sent: read(&self.sent),
            received: read(&self.received),
        }
    }
}

/// A stream that counts the bytes written through it into [`Counters`].
struct CountedWrite<W> {
    inner: W,
    counters: Counters,
}

impl<W: tokio::io::AsyncWrite + Unpin> tokio::io::AsyncWrite for CountedWrite<W> {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let poll = std::pin::Pin::new(&mut self.inner).poll_write(cx, buf);
        if let std::task::Poll::Ready(Ok(written)) = &poll {
            self.counters.adding(true, *written);
        }
        poll
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// A stream that counts the bytes read through it into [`Counters`].
struct CountedRead<R> {
    inner: R,
    counters: Counters,
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for CountedRead<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let poll = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(&poll, std::task::Poll::Ready(Ok(()))) {
            self.counters
                .adding(false, buf.filled().len().saturating_sub(before));
        }
        poll
    }
}

/// What the device at a link's other end made of one of this device's own
/// writes, named by the hash of the write's frame as the writer sent it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Answered {
    /// The hash of the write's frame.
    pub write: [u8; 32],
    /// The write's own sequence number, as its writer signed it.
    pub seq: u64,
    /// Whether the workspace keeps it.
    pub kept: Kept,
}

/// Whether the workspace keeps a write ([`Answered`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kept {
    /// The other device took it in.
    Durable,
    /// The other device refused it for good: no later attempt of it is
    /// admitted. Its verdict reaches the writer in the workspace as before,
    /// and `reason` is why, in the refusing workspace's own words: what the
    /// writer answers a wait for that write with.
    Refused { reason: String },
}

/// One frame of a direct link's control stream.
///
/// A dialling device names its workspace first, and whether it takes the
/// workspace's records only as it opens them; the other device answers that
/// it is listening, then the dialling one asks for the retained history to
/// continue from its own cursors, which the other device answers with the
/// frames its store holds. A device that opens a record asks for it by its
/// channel. The workspace's live messages travel on their own streams, one
/// per direction.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum LinkFrame {
    /// The workspace the dialling device wants, named before anything else,
    /// and whether it takes the workspace's records only once it opens them.
    Workspace {
        /// The workspace the dialling device wants.
        id: WorkspaceId,
        /// Whether the dialling device takes the records every device is not
        /// replayed only once it opens them, as a page does.
        opens: bool,
        /// The dialling device's certificate: what the dialled host admits it
        /// by when the workspace there does not list it yet, so it may sign
        /// its own row on the link ([`LinkScope::lists_itself`]).
        certificate: Option<Box<tilo_user_identity::DeviceCert>>,
    },
    /// The retained history the dialling device asks for, from its cursors.
    Cursors(Vec<Cursor>),
    /// Retained history after the asker's cursors, and whether more is left.
    Frames {
        /// The frames the other device holds after the asker's cursors, each
        /// with the device that authored it: a round opens with the other
        /// device's own state, which is history too, and a frame is judged
        /// under the device that wrote it, as the live stream's are.
        frames: Vec<([u8; 32], NeighbourMsg)>,
        /// Whether a further ask carries more.
        more: bool,
    },
    /// The dialled device listens now: whatever the dialling one publishes
    /// from this point reaches it, live.
    Ready,
    /// The workspace whose store the dialling device takes, named instead of
    /// [`Self::Workspace`]: the dialled device answers what its store keeps
    /// and sends nothing live ([`DirectSync::take_store`]).
    Take(WorkspaceId),
    /// One record the dialling device opens, by its channel, from its
    /// cursors: its history follows, and every write of it from then on.
    Open {
        /// The channel of the record, as [`neighbour_wire::app_document_group`]
        /// names it; a chain's head (`neighbour_wire::chain_head`) names
        /// whichever part is the chain's newest.
        channel: [u8; 32],
        /// Where the dialling device stands in what it was sent of the record.
        cursors: Vec<Cursor>,
    },
}

/// Ask the other device's store for the frames after `cursors`, round by round
/// while it says more are left, and answer them, each with its author, once
/// it says no more are.
async fn fetch_store(
    control: &mut Control,
    mut cursors: Vec<Cursor>,
) -> Result<Vec<([u8; 32], NeighbourMsg)>, String> {
    let mut fetched = Vec::new();
    write_link(&mut control.send, &LinkFrame::Cursors(cursors.clone())).await?;
    while let Some(frame) = read_link(&mut control.recv, MAX_FRAME_BYTES).await? {
        let LinkFrame::Frames { frames, more } = frame else {
            return Err("the device answered something else than retained frames".into());
        };
        let messages = frames
            .iter()
            .map(|(_, message)| message.clone())
            .collect::<Vec<_>>();
        advance(&mut cursors, &messages);
        fetched.extend(frames);
        if !more {
            return Ok(fetched);
        }
        write_link(&mut control.send, &LinkFrame::Cursors(cursors.clone())).await?;
    }
    Err("the device's store ended the history before the last frame".into())
}

/// Whether `device` is one of the devices of the readers the reader set
/// `readers` names, as `peer`'s governance has them now: a document sealed to
/// that set reaches no other device over a link.
fn reads_named(peer: &StatePeer, readers: &str, device: [u8; 32]) -> bool {
    let Some(named) = collab_types::Readers::parse(readers).and_then(|set| set.named()) else {
        return false;
    };
    let now = tilo_clock::wall();
    // The person the workspace names `device` as a device of, whether or not a link brought
    // its certificate yet: a device's link opens with the catch-up before its own hello is
    // read, and the records its person reads reach it all the same.
    peer.person_of_device(&device)
        .is_some_and(|person| peer.governance().reads_named(&named, &person, now))
}

impl StatePeer {
    /// Whether `device` reads `app`/`document`, as its `readers` and the workspace's policy say.
    fn device_reads(
        &self,
        device: [u8; 32],
        app: &str,
        document: &str,
        readers: Option<&str>,
        keeping: bool,
        now: SystemTime,
    ) -> bool {
        readers.is_none_or(|readers| reads_named(self, readers, device))
            && (keeping || self.check_document_read(device, app, document, now).is_ok())
    }
}

/// The certificate `device` takes part in `peer`'s workspace under: its own
/// in the member list, or, for a device the workspace names among those
/// keeping it, the one its signed address carries. A device keeping the
/// workspace for another person is no member, and takes the store of a
/// device keeping it all the same ([`DirectSync::take_store`]).
fn certified(peer: &StatePeer, device: [u8; 32]) -> Option<tilo_user_identity::DeviceCert> {
    peer.certificates()
        .into_iter()
        .chain(
            peer.governance()
                .keeping_devices()
                .into_iter()
                .map(|address| address.host),
        )
        .find(|certificate| certificate.device_public_key == device)
}

/// Where `store` stands on `workspace`: a cursor per author's line, at the
/// latest frame it keeps there.
#[cfg(not(target_arch = "wasm32"))]
fn standing(store: &Store, workspace: WorkspaceId) -> Vec<Cursor> {
    store
        .stands(workspace)
        .into_iter()
        .map(|(cursor, _)| cursor)
        .collect()
}

/// What this device's owner decided of `message`, `author`'s frame, as the
/// link hands it on: landed when it changed what the workspace holds.
fn heard_of(
    author: [u8; 32],
    message: NeighbourMsg,
    report: Result<crate::AdmissionReport, crate::AdmissionError>,
    retained: bool,
) -> Heard {
    let (landed, report) = match report {
        Ok(report) => (report.changed || report.metadata_changed, Ok(report)),
        Err(error) if error.is_device_failure() => {
            tracing::warn!(
                %error,
                "this device could not decide a link's frame; nothing was refused"
            );
            (false, Err(error))
        }
        Err(error) => {
            tracing::warn!(%error, "a direct link carried a frame the workspace refused");
            (false, Err(error))
        }
    };
    Heard {
        author,
        message,
        landed,
        retained,
        report,
        fresh: true,
    }
}

/// Write `frame` as the control stream's next record.
async fn write_link<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    frame: &LinkFrame,
) -> Result<(), String> {
    let bytes = postcard::to_allocvec(frame).map_err(|error| error.to_string())?;
    crate::frames::write_frame(writer, &bytes).await
}

/// The next control frame, or `None` once the stream ended cleanly before one started.
async fn read_link<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<Option<LinkFrame>, String> {
    match crate::frames::read_frame(reader, max).await? {
        Some(bytes) => LinkFrame::decode(&bytes)
            .map(Some)
            .map_err(|error| error.to_string()),
        None => Ok(None),
    }
}

impl LinkFrame {
    /// The control frame `bytes` holds, whole.
    fn decode(bytes: &[u8]) -> Result<Self, postcard::Error> {
        match postcard::take_from_bytes(bytes)? {
            (frame, []) => Ok(frame),
            _ => Err(postcard::Error::DeserializeBadEncoding),
        }
    }
}

/// What one link may do beyond the workspace's own rules, as the host admits
/// the device at its other end ([`Serving::admitting`]).
///
/// Nothing here wards a device off the workspace's admission: every frame a
/// link brings is still admitted as its author's. A scope narrows what a link
/// is sent and what it may pass on, for a device the workspace lets in but for
/// less than a member device.
/// A scope that names nothing admits nothing beyond the workspace's own
/// admission: a host says what a link reaches, and says it fails closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkScope {
    /// The record channels the link's device reaches, when it reaches no
    /// more: it is sent frames of those records and frames of no record, and
    /// nothing of any other, and an open of another record is answered with
    /// nothing. An empty list reaches no record at all.
    pub reads: Option<Vec<[u8; 32]>>,
    /// Whether the link carries only frames its own device authored: a device
    /// that may not pass another device's frame on, nor name another as the
    /// source of one. Every link from a device that does not keep the
    /// workspace carries its own device's frames alone, whatever the hook
    /// says.
    pub own_frames_only: bool,
    /// Whether the link's device is admitted for the workspace's channel keys:
    /// it joins each channel's group and may publish the commits that settle
    /// it. A link without it may ask a channel to admit it
    /// ([`NeighbourMsg::MlsAccessRequest`]) but may not publish a group's
    /// commit, so a visitor's many links cannot churn the workspace's channels.
    pub key_access: bool,
    /// Whether the link's device is one the workspace lets in once it lists
    /// itself, and does not list yet: the link carries the member list to it
    /// and its own row back, and nothing else either way. The host ends the
    /// link once the row is in ([`Refusal::Listed`]), and the device dials
    /// again as the member device it now is.
    pub lists_itself: bool,
}

/// The scope of a link from a device placed for `records`.
fn placed_scope(records: &tilo_user_identity::PlacedRecords) -> LinkScope {
    LinkScope {
        reads: Some(records.channels().to_vec()),
        own_frames_only: true,
        key_access: false,
        lists_itself: false,
    }
}

impl LinkScope {
    /// The scope of a link from the device `certificate` certifies when it
    /// was placed for records of `workspace` alone
    /// ([`tilo_user_identity::DeviceCapabilities::records`]): those records,
    /// its own frames, and none of the workspace's channel keys. `None` for a
    /// certificate placed for no records of `workspace`. Whoever serves the
    /// link reads the confinement from the certificate, whatever else it knows.
    #[must_use]
    pub fn of_placed_device(
        certificate: &tilo_user_identity::DeviceCert,
        workspace: &str,
    ) -> Option<Self> {
        certificate
            .capabilities
            .placed_in(workspace)
            .map(placed_scope)
    }

    /// Whether the link's device reaches the record told by `channel`.
    #[must_use]
    pub fn reaches(&self, channel: &[u8; 32]) -> bool {
        self.reads
            .as_ref()
            .is_none_or(|reads| reads.contains(channel))
    }

    /// The scope of a device a host admits to everything its membership
    /// allows: every record, its own frames, and the workspace's channel keys.
    /// A host with no admission hook admits its members' devices so.
    #[cfg(not(target_arch = "wasm32"))]
    fn admitting() -> Self {
        Self {
            reads: None,
            own_frames_only: false,
            key_access: true,
            lists_itself: false,
        }
    }

    /// The scope of a device that signs its own row on the link before it is
    /// a member device ([`Self::enrol`]).
    #[must_use]
    pub const fn listing_itself() -> Self {
        Self {
            reads: None,
            own_frames_only: true,
            key_access: false,
            lists_itself: true,
        }
    }
}

/// What frames a link carries besides the ones its own device authored.
#[derive(Clone, Copy, Debug)]
enum Carries {
    /// Its own device's frames alone, as the scope says
    /// ([`LinkScope::own_frames_only`]).
    #[cfg(not(target_arch = "wasm32"))]
    OwnFrames,
    /// Its own device's frames, and another device's while that device keeps
    /// the workspace: a link this side accepted. Read for each frame, so a
    /// device named to keep the workspace after its link came up passes on
    /// what the others wrote from then, and one no longer named stops.
    #[cfg(not(target_arch = "wasm32"))]
    OthersWhileKept,
    /// Any device's: the side that dialled, which dialled the device it meant
    /// to reach.
    AnyDevice,
}

/// What a link may send and be sent, beyond the workspace's admission: a
/// scope for what it is sent, and the checks on what it may send.
#[derive(Clone, Debug)]
struct LinkAdmit {
    /// The scope of what the link is sent ([`LinkScope::reads`]).
    #[cfg(not(target_arch = "wasm32"))]
    scope: LinkScope,
    /// Whose frames the link carries ([`Carries`]).
    carries: Carries,
    /// Whether the link may carry only the frames a device takes the
    /// workspace's records with, and nothing a member device alone may send:
    /// a link from a device that said it takes records only as it opens them.
    records_only: bool,
    /// Whether the link's device may publish a channel's commits
    /// ([`LinkScope::key_access`]); asking a channel to admit it is allowed
    /// either way.
    key_access: bool,
}

impl LinkAdmit {
    /// What a link from `remote` is limited to: the scope the host admitted it
    /// with, and, while its device does not keep the workspace, its own frames
    /// alone.
    ///
    /// A device this replica knows as placed for records reaches those
    /// records alone, its own frames and no channel keys, whatever the host's
    /// admission answered: its certificate says so on every device.
    #[cfg(not(target_arch = "wasm32"))]
    fn of(link: &DirectSync, remote: [u8; 32], scope: LinkScope, records_only: bool) -> Self {
        let scope = {
            let replica = link.0.replica.lock();
            match replica.placed_device(&remote, tilo_clock::wall()) {
                Some(Ok(placed)) => placed_scope(&placed.records),
                // One whose certificate ran out or was revoked, or whose person left, reaches no
                // record at all.
                Some(Err(_)) => LinkScope {
                    reads: Some(Vec::new()),
                    own_frames_only: true,
                    key_access: false,
                    lists_itself: false,
                },
                None => scope,
            }
        };
        Self {
            carries: if scope.own_frames_only {
                Carries::OwnFrames
            } else {
                Carries::OthersWhileKept
            },
            records_only,
            key_access: scope.key_access,
            scope,
        }
    }

    /// What the side that dialled holds its link to: nothing beyond the
    /// workspace's admission, since it dialled the device it meant to reach.
    fn dialling() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            scope: LinkScope::admitting(),
            carries: Carries::AnyDevice,
            records_only: false,
            key_access: true,
        }
    }

    /// Whether a frame from the link's device may be admitted: its own
    /// authorship ([`Self::carries`]), the frames a device that does not keep
    /// the workspace may send at all ([`Self::records_only`]), and a channel's
    /// commit only from a device admitted for its keys ([`Self::key_access`]).
    fn permits(
        &self,
        remote: [u8; 32],
        authored: &Authored,
        keeps_workspace: impl FnOnce() -> bool,
    ) -> bool {
        // A placed device writes the records it was placed for and no other:
        // what it sends of another is refused here, as the same scope refuses
        // to send it another's frames.
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(&authored.message, NeighbourMsg::AppDocument { .. })
            && record_of(&authored.message).is_some_and(|record| !self.scope.reaches(&record))
        {
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.scope.lists_itself && !own_row_frame(&authored.message) {
            return false;
        }
        if self.records_only && !records_frame(&authored.message) {
            return false;
        }
        if !self.key_access && matches!(authored.message, NeighbourMsg::MlsGovernance { .. }) {
            return false;
        }
        if by_remote(&authored.message, authored.from, remote) {
            return true;
        }
        // A browser only dials, never accepts a link, so no frame it is sent waits on who keeps
        // the workspace.
        #[cfg(target_arch = "wasm32")]
        let _ = keeps_workspace;
        match self.carries {
            #[cfg(not(target_arch = "wasm32"))]
            Carries::OwnFrames => false,
            #[cfg(not(target_arch = "wasm32"))]
            Carries::OthersWhileKept => keeps_workspace(),
            Carries::AnyDevice => true,
        }
    }
}

/// Whether `message` travels on a link whose device signs its own row
/// ([`LinkScope::lists_itself`]): its identity and the member list's changes.
fn own_row_frame(message: &NeighbourMsg) -> bool {
    matches!(
        message,
        NeighbourMsg::SyncResp { .. }
            | NeighbourMsg::IdentityHello { .. }
            // A device says what it holds as its link opens ([`DirectSync::holds_tell`]):
            // an ask for state, and no write of the workspace's.
            | NeighbourMsg::SyncReq { .. }
    )
}

/// Whether `message` is one a device that takes the workspace's records only
/// as it opens them sends: a record's write, a channel's governance, the
/// workspace's own state, its identity, and what it asks for and answers about
/// a record's content. Anything a member device alone sends — a shared
/// screen's frames, remote input, a permission grant — is not.
fn records_frame(message: &NeighbourMsg) -> bool {
    matches!(
        message,
        NeighbourMsg::AppDocument { .. }
            | NeighbourMsg::SyncResp { .. }
            | NeighbourMsg::SyncReq { .. }
            | NeighbourMsg::IdentityHello { .. }
            | NeighbourMsg::MlsGovernance { .. }
            | NeighbourMsg::MlsAccessRequest { .. }
            | NeighbourMsg::DocumentContentWants { .. }
            | NeighbourMsg::DocumentContentPieces { .. }
            | NeighbourMsg::DocumentContentLacks { .. }
            | NeighbourMsg::DocumentContentRefused { .. }
            | NeighbourMsg::DocumentContentKept { .. }
            | NeighbourMsg::DocumentContentKeptMany { .. }
            | NeighbourMsg::DocumentContentReleased { .. }
            | NeighbourMsg::WriteRemakeWanted { .. }
    )
}

/// Whether `message`, which the link's stream says `from` wrote, is the frame
/// of `remote`, the device the transport proved, and names no other device in
/// the places a frame carries one: a write's signed author, an ask's
/// requester and an answer's responder, a channel frame's signer.
fn by_remote(message: &NeighbourMsg, from: [u8; 32], remote: [u8; 32]) -> bool {
    if from != remote {
        return false;
    }
    match message {
        NeighbourMsg::AppDocument { peer, envelope, .. } => {
            envelope.author.as_bytes() == &remote && *peer == peer_handle(&remote)
        }
        NeighbourMsg::IdentityHello { cert, .. } => cert.device_public_key == remote,
        NeighbourMsg::DocumentContentWants { requester, .. }
        | NeighbourMsg::DocumentContentReleased { requester, .. }
        | NeighbourMsg::WriteRemakeWanted { requester, .. } => *requester == peer_handle(&remote),
        // An answer is the link's device's own; whoever asked is the host's to
        // carry it to, or one of its own readers: a host's server asks under a
        // key of its own, not always the one its links sign with.
        NeighbourMsg::DocumentContentPieces { responder, .. }
        | NeighbourMsg::DocumentContentLacks { responder, .. }
        | NeighbourMsg::DocumentContentRefused { responder, .. }
        | NeighbourMsg::DocumentContentKept { responder, .. }
        | NeighbourMsg::DocumentContentKeptMany { responder, .. } => {
            *responder == peer_handle(&remote)
        }
        NeighbourMsg::MlsGovernance { frame, .. } => frame.signed_by.as_bytes() == &remote,
        NeighbourMsg::MlsAccessRequest { request, .. } => request.device.as_bytes() == &remote,
        _ => true,
    }
}

/// The records a link that takes them only as it opens them is replayed: every
/// record every device is sent, and each chain's newest part. Read once per
/// answer, from what this device holds ([`neighbour_wire::document_sync`]).
#[cfg(not(target_arch = "wasm32"))]
struct EagerRecords {
    /// The newest part each chain this device holds has, by its app and base:
    /// its number, and its channel.
    newest: BTreeMap<(String, String), (u64, [u8; 32])>,
}

#[cfg(not(target_arch = "wasm32"))]
impl EagerRecords {
    /// What `link` is replayed of the records its device does not open.
    fn of(link: &DirectSync) -> Self {
        let mut newest = BTreeMap::new();
        for (app, record) in link.listing() {
            let neighbour_wire::DocumentSync::Part { base, index } =
                neighbour_wire::document_sync(&record)
            else {
                continue;
            };
            let channel = neighbour_wire::app_document_group(&app, &record);
            let entry = newest
                .entry((app, base.to_owned()))
                .or_insert((index, channel));
            if index >= entry.0 {
                *entry = (index, channel);
            }
        }
        Self { newest }
    }

    /// The channels a link replayed these records follows: each chain's newest
    /// part, and the chain it belongs to, so a write to the part after reaches
    /// it ([`opened_admits`]).
    fn followed(&self) -> Vec<[u8; 32]> {
        let mut channels = Vec::with_capacity(self.newest.len().saturating_mul(2));
        for ((app, base), (_, part)) in &self.newest {
            channels.push(*part);
            channels.push(neighbour_wire::app_document_group(
                app,
                &neighbour_wire::chain_head(base),
            ));
        }
        channels
    }

    /// Whether `message`, a frame of this device's history, is one the link is
    /// replayed: a record every device is sent, or a chain's newest part.
    /// Governance, identity and asks carry no record and are replayed.
    fn admits(&self, message: &NeighbourMsg) -> bool {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            ..
        } = message
        else {
            return true;
        };
        match neighbour_wire::document_sync(document_id) {
            neighbour_wire::DocumentSync::Eager => true,
            neighbour_wire::DocumentSync::Part { base, index } => self
                .newest
                .get(&(app_id.clone(), base.to_owned()))
                .is_none_or(|(newest, _)| index >= *newest),
            neighbour_wire::DocumentSync::OnDemand
            | neighbour_wire::DocumentSync::Chunk { .. }
            | neighbour_wire::DocumentSync::ChainHead { .. } => false,
        }
    }
}

/// The newest part this device holds of each chain, by its app and base: what
/// a link following the chain is sent the parts after ([`opened_admits`]).
#[cfg(not(target_arch = "wasm32"))]
fn newest_parts(link: &DirectSync) -> BTreeMap<(String, String), u64> {
    EagerRecords::of(link)
        .newest
        .into_iter()
        .map(|(key, (index, _))| (key, index))
        .collect()
}

/// A page's link carries what a host sends it, never its records: it follows
/// no chain of its own, so no part past one it opened reaches it here.
#[cfg(target_arch = "wasm32")]
fn newest_parts(_link: &DirectSync) -> BTreeMap<(String, String), u64> {
    BTreeMap::new()
}

/// The record a frame belongs to, as a link's device counts what it reaches:
/// a record's write, its channel's governance. `None` for a frame of no record
/// — the workspace's own document, an identity, an ask, and content, which is
/// answered to the device that asked for it and reaches no other — which every
/// link of the workspace carries.
fn record_of(message: &NeighbourMsg) -> Option<[u8; 32]> {
    match message {
        NeighbourMsg::AppDocument {
            app_id,
            document_id,
            ..
        } => Some(neighbour_wire::app_document_group(app_id, document_id)),
        NeighbourMsg::MlsGovernance { workspace, .. }
        | NeighbourMsg::MlsAccessRequest { workspace, .. } => {
            match neighbour_wire::KeyScope::parse(workspace)? {
                neighbour_wire::KeyScope::Document { app, document, .. } => {
                    Some(neighbour_wire::app_document_group(&app, &document))
                }
                neighbour_wire::KeyScope::Workspace(_) => None,
            }
        }
        _ => None,
    }
}

/// The message an authored frame `bytes` holds, with the device that wrote it, read as
/// [`NeighbourMsg::decode`] reads a message.
fn decode_authored(bytes: &[u8]) -> Result<([u8; 32], NeighbourMsg), postcard::Error> {
    let (from, message) = bytes
        .split_first_chunk::<32>()
        .ok_or(postcard::Error::DeserializeUnexpectedEnd)?;
    Ok((*from, NeighbourMsg::decode(message)?))
}

/// A device's replica, shared by the device's engine and its direct links.
///
/// Clone it to hand it to an [`iroh::protocol::Router`] under [`DIRECT_ALPN`]
/// (it is the accepting [`ProtocolHandler`]) and to dial with
/// [`Self::connect`]; every clone is the same replica.
#[derive(Clone)]
pub struct DirectSync(Arc<Inner>);

/// Messages [`DirectSync::stage_carry`] staged, for [`DirectSync::carried`] to keep and send
/// out: until then none of them is served or has gone out.
#[derive(Debug)]
#[must_use = "staged messages go out once they are carried"]
pub struct Carrying {
    from: [u8; 32],
    messages: Vec<NeighbourMsg>,
    #[cfg(not(target_arch = "wasm32"))]
    staged: StagedKeep,
}

/// What [`DirectSync::stage_keep`] appended: which messages are frames, and the frames staged
/// at the store, none without a store.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct StagedKeep {
    frames: Vec<bool>,
    staged: Option<crate::store::StagedFrames>,
}

/// A frame a link brought into this device's engine, as its engine sees it.
#[derive(Clone)]
pub struct Heard {
    /// The device that authored it: what its signed content names, else the
    /// device whose frame the host forwarded.
    pub author: [u8; 32],
    pub message: NeighbourMsg,
    /// Whether the workspace took it in.
    pub landed: bool,
    /// Whether it came from the other device's retained history rather than
    /// live traffic.
    pub retained: bool,
    /// What the workspace's admission decided: the frame is already in, and
    /// this says how. An [`crate::AdmissionError::Device`] means this device
    /// could not decide it, never that the frame was refused.
    pub report: Result<crate::AdmissionReport, crate::AdmissionError>,
    /// Whether this device had not taken the frame in before, on any carrier:
    /// a sealed frame its store already held is one it carried on already.
    pub fresh: bool,
}

/// A reader of what a device's links bring its engine ([`DirectSync::reader`]).
///
/// The links hand each frame to a channel that keeps the newest ones and drops
/// the oldest for a reader that falls behind. A dropped frame the workspace
/// retains is still in its store, so this reader takes those it missed from
/// there, after where it stands, before it reads on: each once, judged by the
/// workspace again, never one this device wrote itself, and a frame the
/// channel still held after the catch-up handed it is not read twice. What
/// the store never keeps — presence, channel governance — is asked again by
/// whoever wants it. Content, the asks for it and their answers, comes on a
/// queue of its own that drops nothing: a reader that falls behind it holds
/// the links that bring it back instead.
pub struct Reader {
    link: DirectSync,
    heard: broadcast::Receiver<Arc<Heard>>,
    /// The content frames the links bring, none dropped ([`Inner::content_readers`]).
    content: tokio::sync::mpsc::Receiver<Arc<Heard>>,
    /// Where this reader stands in the workspace's retained history, indexed
    /// by lineage for O(1) live cursor updates.
    cursors: std::collections::HashMap<crate::retained::Lineage, u64>,
    /// The frames the last catch-up handed, whose copy still in the channel
    /// is skipped.
    caught: std::collections::BTreeSet<(crate::retained::Lineage, u64)>,
    pending: std::collections::VecDeque<Heard>,
    /// Whether this reader fell behind and has not caught up yet.
    behind: bool,
}

impl Reader {
    fn advance_cursor(&mut self, lineage: crate::retained::Lineage, seq: u64) {
        let after = self.cursors.entry(lineage).or_insert(0);
        *after = (*after).max(seq);
    }

    /// The content frames this reader would bring, taken out of it: they come
    /// through the receiver answered, at their own pace, and [`Self::recv`]
    /// brings the workspace's writes alone from here on. A write never waits
    /// behind a crowd of content frames its reader has yet to take in.
    pub fn take_content(&mut self) -> tokio::sync::mpsc::Receiver<Arc<Heard>> {
        let (_, closed) = tokio::sync::mpsc::channel(1);
        std::mem::replace(&mut self.content, closed)
    }

    /// The next frame the link brought, or `None` once the link is gone.
    /// Cancel-safe: a catch-up cut short is taken again on the next call.
    pub async fn recv(&mut self) -> Option<Heard> {
        loop {
            if self.behind {
                self.catch_up().await;
            }
            if let Some(heard) = self.pending.pop_front() {
                return Some(heard);
            }
            let heard = tokio::select! {
                biased;
                heard = self.heard.recv() => heard,
                Some(content) = self.content.recv() => return Some(Arc::unwrap_or_clone(content)),
            };
            match heard {
                Ok(heard) => {
                    if let Ok(frame) = Frame::of(&heard.message) {
                        if self.caught.remove(&(frame.lineage, frame.seq)) {
                            continue;
                        }
                        self.advance_cursor(frame.lineage, frame.seq);
                    }
                    return Some(Arc::unwrap_or_clone(heard));
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::info!(
                        missed,
                        "a reader fell behind its link; it takes what it missed from the workspace's history"
                    );
                    self.behind = true;
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    /// Take the retained frames after this reader's cursors in, judged by the
    /// workspace as the link judged them when they came.
    async fn catch_up(&mut self) {
        let cursors: Vec<Cursor> = self
            .cursors
            .iter()
            .map(|(&lineage, &after_seq)| Cursor { lineage, after_seq })
            .collect();
        let missed = match self.link.missed(&cursors).await {
            Ok(missed) => missed,
            Err(error) => {
                tracing::warn!(%error, "a reader that fell behind its link could not catch up");
                self.behind = false;
                return;
            }
        };
        self.behind = false;
        self.caught.clear();
        for message in missed {
            let Some(author) = author_of(&message) else {
                continue;
            };
            let identity = Frame::of(&message).map(|frame| (frame.lineage, frame.seq));
            if let Ok((lineage, seq)) = identity {
                self.advance_cursor(lineage, seq);
                self.caught.insert((lineage, seq));
            }
            self.pending
                .push_back(self.link.judge(author, message, true, false).await);
        }
    }
}

/// A frame on its way to this device's links, with the device that authored
/// it: a workspace's host forwards a member's frame under the member's name,
/// so every member knows whose it is.
#[derive(Clone)]
struct Authored {
    from: [u8; 32],
    message: NeighbourMsg,
    /// Whether this device published the frame itself just now, rather than
    /// carrying it from its replica or forwarding another device's: a device
    /// hosting its own workspace shares its key with the member it serves, so
    /// whose name a frame bears does not say whether the other end has it.
    published: bool,
}

/// What one link carries besides what this device sends every link: its own
/// ask for the other device's state, and its answer to the other's. Several
/// waiting at once go out as one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnlyHere {
    /// A frame here waits for history: ask the other device for its state.
    Ask,
    /// The other device asked for this device's state.
    Answer,
}

/// What a link's device said of itself as the link opened: the peer version
/// its hello named, and the workspace document's heads it holds, which a
/// device that works this build's tell names right after its hello
/// ([`DirectSync::holds_tell`]). What it says decides what the link sends it: the
/// changes it lacks, or its whole state when it says nothing.
///
/// A device that said nothing is answered everything, exactly as builds
/// before the tell were: the tell only ever takes bytes away.
#[derive(Clone)]
struct Opening {
    /// This device dialled the link: the device at its other end is the host it syncs from.
    dialled: bool,
    /// The peer version the other device's hello named, once it came.
    protocol: watch::Sender<Option<u32>>,
    /// The workspace document's heads it said it holds: `None` for a device
    /// that named none, and every change is its to take.
    holds: Arc<std::sync::Mutex<Option<Vec<automerge::ChangeHash>>>>,
    /// Whether this link already answered the other device's state: the tell's
    /// answer, or the whole state on its first ask. The state is sent once.
    answered: watch::Sender<bool>,
}

impl Opening {
    fn new(dialled: bool) -> Self {
        Self {
            dialled,
            protocol: watch::channel(None).0,
            holds: Arc::default(),
            answered: watch::channel(false).0,
        }
    }

    /// Whether this link sends its device the apps the workspace runs: this device accepted it,
    /// and the device's hello names a peer version that reads them
    /// ([`neighbour_wire::NeighbourMsg::WorkspaceApps`]).
    fn sends_apps(&self) -> bool {
        !self.dialled
            && self
                .protocol
                .borrow()
                .is_some_and(|protocol| protocol >= APPS_PEER_VERSION)
    }
}

/// The first peer version that reads the apps a host sends
/// ([`neighbour_wire::NeighbourMsg::WorkspaceApps`]): a device of an earlier one is never sent
/// them, and decides by the app versions map as it always did.
///
/// Kept while the oldest supported build is 61782b0f16a, which reads it.
const APPS_PEER_VERSION: u32 = 73;

/// Two devices of one workspace in one process, paired from the moment this
/// was made ([`DirectSync::pairing`]): their link, ready to sync.
#[cfg(not(target_arch = "wasm32"))]
pub struct Pairing {
    member: DirectSync,
    holder: DirectSync,
    live_mine: broadcast::Receiver<Arc<Authored>>,
    live_theirs: broadcast::Receiver<Arc<Authored>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Pairing {
    /// Sync the two devices until the process ends ([`DirectSync::pair`]).
    ///
    /// # Errors
    ///
    /// Either device is not in the workspace's roster.
    pub async fn sync(self) -> Result<(), String> {
        let Self {
            member,
            holder,
            live_mine,
            live_theirs,
        } = self;
        let (own, theirs) = (member.device(), holder.device());
        holder.admits(own, false)?;
        member.admits(theirs, false)?;
        // Each side's catch-up is history, however old what it carries: it is
        // judged as retained, never as a late live frame.
        member
            .admit_history(
                holder
                    .catch_up(false)?
                    .into_iter()
                    .map(|authored| (authored.from, authored.message))
                    .collect(),
            )
            .await;
        for authored in member.catch_up(false)? {
            holder.admit(authored.from, authored.message, true).await;
        }
        member.replay_from(&holder).await?;
        if member.0.store.is_none() {
            *member.0.other_store.lock_recover() = Some(OtherStore::Paired(holder.clone()));
        }
        member.0.caught_up.send_replace(true);
        holder.0.caught_up.send_replace(true);
        let to_holder = forward(live_mine, &member, &holder, false);
        let to_member = forward(live_theirs, &holder, &member, false);
        let (content_to_holder, to_holder_queue) = ContentLink::new(theirs);
        let _content_to_holder = ContentLinked::new(&member, content_to_holder);
        let (content_to_member, to_member_queue) = ContentLink::new(own);
        let _content_to_member = ContentLinked::new(&holder, content_to_member);
        tokio::try_join!(
            to_holder,
            to_member,
            carry_content(to_holder_queue, &holder, own),
            carry_content(to_member_queue, &member, theirs),
        )?;
        Ok(())
    }
}

/// A round of a workspace's frames one device hands another, each with its author
/// ([`StoreExport::next_round`]).
pub type AuthoredFrames = Vec<([u8; 32], NeighbourMsg)>;

/// What a device keeps of a workspace that another may read, a round at a time
/// ([`DirectSync::export_for`]).
#[cfg(not(target_arch = "wasm32"))]
pub struct StoreExport {
    link: DirectSync,
    reaches: Box<dyn Fn(&NeighbourMsg) -> bool + Send + Sync>,
    /// The state still to go, in its order: its governance before the records it admits.
    state: std::collections::VecDeque<([u8; 32], NeighbourMsg)>,
    /// Where the store's frames were read up to.
    cursors: Vec<Cursor>,
    done: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl StoreExport {
    /// The next round, each frame with its author: at most a round's worth of bytes
    /// ([`Budget`]), and at least one frame however large. `None` once everything went.
    ///
    /// # Errors
    ///
    /// A frame the store keeps could not be read back.
    pub fn next_round(&mut self) -> Result<Option<AuthoredFrames>, String> {
        let mut frames = Vec::new();
        let mut bytes = 0_u64;
        while let Some((_, message)) = self.state.front() {
            let size = postcard::to_allocvec(message).map_or(u64::MAX, |bytes| {
                u64::try_from(bytes.len()).unwrap_or(u64::MAX)
            });
            if !frames.is_empty() && bytes.saturating_add(size) > Budget::default().max_bytes {
                return Ok(Some(frames));
            }
            bytes = bytes.saturating_add(size);
            frames.extend(self.state.pop_front());
        }
        while !self.done {
            let (kept, more) = self.link.replayed(&self.cursors)?;
            advance(&mut self.cursors, &kept);
            self.done = !more || kept.is_empty();
            let own = self.link.device();
            frames.extend(
                kept.into_iter()
                    .filter(|message| (self.reaches)(message))
                    .map(|message| (author_of(&message).unwrap_or(own), message)),
            );
            if !frames.is_empty() {
                return Ok(Some(frames));
            }
        }
        Ok((!frames.is_empty()).then_some(frames))
    }
}

/// How many links are up between this device and another, by which end dialled them.
///
/// Two devices that list each other both dial, so a pair can come to hold two links. The one the
/// lesser device key dialled carries the pair and the other ends, on both ends alike: a link never
/// depends on both devices still listing each other, and a pair keeps one link once both are up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PairLinks {
    /// Links this device dialled.
    dialled: u32,
    /// Links the other device dialled.
    accepted: u32,
}

/// A link counted in [`PairLinks`] while it runs.
struct PairLink {
    links: watch::Sender<BTreeMap<[u8; 32], PairLinks>>,
    remote: [u8; 32],
    dialing: bool,
}

impl PairLink {
    fn new(
        links: &watch::Sender<BTreeMap<[u8; 32], PairLinks>>,
        remote: [u8; 32],
        dialing: bool,
    ) -> Self {
        links.send_modify(|links| {
            let pair = links.entry(remote).or_default();
            if dialing {
                pair.dialled = pair.dialled.saturating_add(1);
            } else {
                pair.accepted = pair.accepted.saturating_add(1);
            }
        });
        Self {
            links: links.clone(),
            remote,
            dialing,
        }
    }
}

impl Drop for PairLink {
    fn drop(&mut self) {
        let (remote, dialing) = (self.remote, self.dialing);
        self.links.send_modify(|links| {
            if let Some(pair) = links.get_mut(&remote) {
                if dialing {
                    pair.dialled = pair.dialled.saturating_sub(1);
                } else {
                    pair.accepted = pair.accepted.saturating_sub(1);
                }
                if *pair == PairLinks::default() {
                    links.remove(&remote);
                }
            }
        });
    }
}

/// The streams of a dialled link after the other device admitted this one:
/// what runs it, once its dialer has answered.
pub struct Dialed {
    transport: Arc<dyn Transport>,
    /// The device dialled: whose the frames are that the other end's history names no author
    /// for.
    device: [u8; 32],
    /// Whether this device takes the workspace's records only as it opens
    /// them ([`DirectSync::when_opened`]).
    opens: bool,
    control: Control,
    /// Subscribed when the dial was answered: what this device sends from
    /// then on is the link's to carry, never lost between the dial and the
    /// link running.
    live: broadcast::Receiver<Arc<Authored>>,
}

impl Dialed {
    /// Sync with the device on the other end until the link ends.
    ///
    /// # Errors
    ///
    /// As [`DirectSync::connect`]; a link the other device refused ends with
    /// the reason it gave ([`DirectSync::end`]).
    pub async fn run(self, link: &DirectSync) -> Result<(), Refusal> {
        let ran = link
            .link(
                self.transport.as_ref(),
                Some(self.device),
                self.control,
                self.live,
                self.opens,
                LinkAdmit::dialling(),
            )
            .await
            .map_err(Refusal::Other);
        self.transport.close_reason().map_or(ran, Err)
    }
}

/// Where this device's answers to the other device's writes go, and what
/// writes them on the stream it opens for them ([`ANSWERS_STREAM`]). A device
/// that keeps no copy of the workspace (`answers` false) answers nothing and
/// opens no stream.
async fn answering(
    transport: &dyn Transport,
    answers: bool,
    traffic: Counters,
) -> Result<
    (
        Option<tokio::sync::mpsc::UnboundedSender<Answered>>,
        std::pin::Pin<Box<impl std::future::Future<Output = Result<(), String>>>>,
    ),
    String,
> {
    let (answering, answered) = tokio::sync::mpsc::unbounded_channel::<Answered>();
    if !answers {
        return Ok((None, Box::pin(answer_all(None, answered))));
    }
    let stream = open_stream(transport, ANSWERS_STREAM).await?;
    let stream: StreamSend = Box::new(CountedWrite {
        inner: stream,
        counters: traffic,
    });
    Ok((
        Some(answering),
        Box::pin(answer_all(Some(stream), answered)),
    ))
}

/// Write each of `answers` on `stream` as it comes; on no stream, wait for the link to end.
async fn answer_all(
    stream: Option<StreamSend>,
    mut answers: tokio::sync::mpsc::UnboundedReceiver<Answered>,
) -> Result<(), String> {
    let Some(mut stream) = stream else {
        return std::future::pending().await;
    };
    while let Some(answered) = answers.recv().await {
        let bytes = postcard::to_allocvec(&answered).map_err(|error| error.to_string())?;
        crate::frames::write_frame(&mut stream, &bytes).await?;
    }
    Ok(())
}

/// The wall clock in nanoseconds since the Unix epoch: when a device's
/// certificate expires, and a fresh value for a state request.
fn now_ns() -> u64 {
    tilo_clock::wall()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_nanos()).ok())
        .unwrap_or(u64::MAX)
}

#[derive(Clone)]
struct Admission {
    owner: crate::owner::DeviceWorkspaces,
    workspace: tilo_desktop_model::WorkspaceId,
}

/// What [`Inner::retire_asked`] remembers: the workspace's heads, the certificate roster and
/// revocations a device's keys are counted under, and each unchecked checkpoint's app, record,
/// author and number with the signature of the checkpoint leading its record. A check arrives as
/// a workspace change, a revocation as a hello of its own, and another checkpoint leading a
/// record is a new lead; nothing else decides whether the writes a checkpoint stands for may go.
#[cfg(not(target_arch = "wasm32"))]
type RetireAsked = Option<(
    Option<Vec<automerge::ChangeHash>>,
    u64,
    Vec<([u8; 32], [u8; 32], u64)>,
    Vec<(String, String, [u8; 32], u64, Option<[u8; 64]>)>,
)>;

struct Inner {
    replica: Replica,
    /// Where this device's engine owns the workspace: frames are admitted into
    /// its live replica and published as they land.
    admission: Option<Admission>,
    /// This device's ownership of its key, which signs what the link writes.
    signer: Arc<dyn DeviceSigner>,
    /// The certificate this device was placed with, when the host that placed it serves it one
    /// record and the workspace's roster lists it nowhere ([`DirectSync::placed`]).
    placed: Option<tilo_user_identity::DeviceCert>,
    /// The sealed history this device keeps for the workspace, when it is a
    /// store device. A page keeps none: it takes the records it opens from the
    /// device it dialled ([`OtherStore::Dialled`]).
    #[cfg(not(target_arch = "wasm32"))]
    store: Option<Arc<Store>>,
    outgoing: broadcast::Sender<Arc<Authored>>,
    heard: broadcast::Sender<Arc<Heard>>,
    /// Each link's queue of content frames ([`ContentLink`]): content travels
    /// apart from the workspace's frames, on a stream of its own per link, so
    /// a bulk transfer never holds a record's write back and no content frame
    /// is dropped for a link that falls behind.
    content_links: ContentLinks,
    /// Where each [`Reader`] takes the content frames the links bring: every
    /// frame reaches every reader, and a reader that falls behind holds the
    /// links back rather than losing one.
    content_readers: Arc<std::sync::Mutex<Vec<tokio::sync::mpsc::Sender<Arc<Heard>>>>>,
    /// The asks for content no link could carry yet ([`Waiting`]): sent as the
    /// first link that carries content registers.
    content_waiting: Arc<std::sync::Mutex<Vec<Waiting>>>,
    /// Counts the links that started carrying content ([`DirectSync::content_linked`]).
    content_linked: watch::Sender<u64>,
    /// What the devices at this device's links' other ends answered of its writes.
    answered: broadcast::Sender<Answered>,
    changed: watch::Sender<u64>,
    /// Set once the other device's retained history is in hand.
    caught_up: watch::Sender<bool>,
    /// How many frames this device's links brought live and are being admitted: the retained
    /// history goes aside for each of them, so a key or a governance frame never waits behind it.
    live_waiting: watch::Sender<usize>,
    /// Set once this device has written what the other one lacks — its
    /// certificate, the revocations and the workspace's governance — to the
    /// link. The other one decides the retained history it asks for next
    /// against that governance, so the history waits for it.
    catch_up_written: watch::Sender<bool>,
    /// Why the workspace ended for good here, once it did ([`DirectSync::end`]).
    ended: watch::Sender<Option<Refusal>>,
    /// The devices whose links this device ended, and why: a device that lost
    /// its access is sent nothing and refused a new link until a host admits
    /// it again ([`DirectSync::end_link`]).
    ended_links: Arc<RwLock<BTreeMap<[u8; 32], Refusal>>>,
    /// The links up to each other device, by which end dialled them ([`PairLinks`]).
    pair_links: watch::Sender<BTreeMap<[u8; 32], PairLinks>>,
    /// Told each link whose device's links this device ends, while it runs
    /// ([`DirectSync::end_link`]).
    endings: broadcast::Sender<([u8; 32], Refusal)>,
    /// Asks the link this device dialled to read the other device's retained
    /// history again ([`DirectSync::ask_replay`]).
    replay: Arc<tokio::sync::Notify>,
    /// What hears a device whose frames this build does not take in, for a reason the person is
    /// told of ([`DirectSync::announcing`]).
    versions: Option<Arc<Versions>>,
    /// The workspace state [`DirectSync::retire_checked`] last asked its question of: the
    /// workspace's heads and each checkpoint whose writes the store still keeps, with the
    /// checkpoint leading its record. Nothing else decides whether those writes may go.
    #[cfg(not(target_arch = "wasm32"))]
    retire_asked: std::sync::Mutex<RetireAsked>,
    /// This device is the workspace's host on its links: what they bring in,
    /// it sends on to its other links, so a member's frame reaches every
    /// member through one path.
    fan_out: std::sync::atomic::AtomicBool,
    /// The geneses of the workspace's group this host carries.
    geneses: Geneses,
    /// The governance frames this host sent on lately ([`DirectSync::sent_on_before`]).
    sent_on: SentOn,
    /// The other device's store, for a device that keeps none: where a reader
    /// that fell behind takes the frames it missed ([`Reader`]).
    other_store: Arc<std::sync::Mutex<Option<OtherStore>>>,
    /// Whether this device takes the workspace's records only as it opens
    /// them, and says so to the device it dials ([`DirectSync::when_opened`]):
    /// a page reaches its workspace that way.
    opens: bool,
    /// This device's certificate, when the workspace may not list it yet
    /// ([`DirectSync::with_certificate`]).
    certificate: Option<tilo_user_identity::DeviceCert>,
    /// The records this device asks the one it dialled to open
    /// ([`DirectSync::open_record`]), while the link runs.
    opening: Arc<std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<RecordAsk>>>>,
    /// The records this device opened before the link took the other device's state in and
    /// could ask for them: asked for the moment it has, in the order they were opened.
    waiting_opens: Arc<std::sync::Mutex<Vec<RecordAsk>>>,
    /// The frame bytes this device's links carried, each way ([`Traffic`]).
    traffic: Counters,
    /// The apps the workspace runs as this device last told its links ([`DirectSync::tell_apps`]):
    /// what a link sends its device as it answers its state.
    apps_told: Arc<std::sync::Mutex<Option<Authored>>>,
    /// Answers a test loses, as a link that ended before they came
    /// ([`DirectSync::lose_answers`]).
    #[cfg(feature = "test-support")]
    lost_answers: Arc<std::sync::atomic::AtomicUsize>,
}

/// The geneses of a workspace's group its host carries, each with its
/// author: what it answers a member's access request with
/// ([`DirectSync::answer_request`]). Taken from the channel history as a link
/// starts, and from every frame the host sends its links.
type Geneses =
    Arc<std::sync::Mutex<std::collections::HashMap<collab_types::WorkspaceId, Vec<Authored>>>>;

/// How many governance frames a host remembers sending on: far more than reach it while one
/// goes round the hosts linked to each other.
const SENT_ON: usize = 4096;

/// The governance frames a host sent on lately, by the hash of their bytes, oldest first.
type SentOn = Arc<
    std::sync::Mutex<(
        std::collections::VecDeque<[u8; 32]>,
        std::collections::HashSet<[u8; 32]>,
    )>,
>;

/// The store on the other end of a device's link.
#[derive(Clone)]
enum OtherStore {
    /// The device it pairs with in this process ([`DirectSync::pair`]).
    #[cfg(not(target_arch = "wasm32"))]
    Paired(DirectSync),
    /// The device it dialled, asked over the link's control stream.
    Dialled(tokio::sync::mpsc::UnboundedSender<HistoryAsk>),
}

/// An ask for the frames a store holds after some cursors, and where the
/// answer goes.
type HistoryAsk = (
    Vec<Cursor>,
    tokio::sync::oneshot::Sender<Result<Vec<NeighbourMsg>, String>>,
);

/// A round of frames each with its author, and whether more are left: what a
/// device that opens a record is answered.
#[cfg(not(target_arch = "wasm32"))]
type Round = (Vec<([u8; 32], NeighbourMsg)>, bool);

/// An ask for one record's frames, by its channel, and where the answer goes.
type RecordAsk = ([u8; 32], tokio::sync::oneshot::Sender<Result<(), String>>);

impl std::fmt::Debug for DirectSync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectSync")
            .field("device", &hex::encode(self.0.signer.device_public_key()))
            .finish_non_exhaustive()
    }
}

/// One frame a link brought live, being admitted: the count the history waits on is let go of
/// whether it is taken in or the link ends with it.
struct LiveAdmission<'a>(&'a watch::Sender<usize>);

impl Drop for LiveAdmission<'_> {
    fn drop(&mut self) {
        self.0
            .send_modify(|waiting| *waiting = waiting.saturating_sub(1));
    }
}

impl DirectSync {
    /// Share `replica`, the replica of the device `signer` is the ownership of
    /// (and whose key its iroh endpoint's secret key is).
    #[must_use]
    pub fn new(replica: StatePeer, signer: impl DeviceSigner + 'static) -> Self {
        Self::over(Replica::new(replica), signer)
    }

    /// Sync `replica`, which other parts of the engine read as well: the
    /// action service authorizes against the state this link admits into.
    #[must_use]
    pub fn over(replica: Replica, signer: impl DeviceSigner + 'static) -> Self {
        // The replica is this device's copy: told so, it keeps as this device
        // what a base it adopts lacks (`StatePeer::write_as_device`).
        replica.write(|peer| peer.write_as_device(signer.device_public_key()));
        Self(Arc::new(Inner {
            replica,
            admission: None,
            signer: Arc::new(signer),
            placed: None,
            #[cfg(not(target_arch = "wasm32"))]
            store: None,
            outgoing: broadcast::channel(OUTGOING).0,
            heard: broadcast::channel(OUTGOING).0,
            content_links: Arc::default(),
            content_readers: Arc::default(),
            content_waiting: Arc::default(),
            content_linked: watch::channel(0).0,
            answered: broadcast::channel(OUTGOING).0,
            changed: watch::channel(0).0,
            caught_up: watch::channel(false).0,
            live_waiting: watch::channel(0).0,
            catch_up_written: watch::channel(false).0,
            ended: watch::channel(None).0,
            ended_links: Arc::default(),
            pair_links: watch::channel(BTreeMap::new()).0,
            endings: broadcast::channel(ENDINGS).0,
            replay: Arc::default(),
            versions: None,
            fan_out: std::sync::atomic::AtomicBool::new(false),
            geneses: Geneses::default(),
            sent_on: SentOn::default(),
            other_store: Arc::default(),
            opens: false,
            certificate: None,
            opening: Arc::default(),
            waiting_opens: Arc::default(),
            traffic: Counters::default(),
            apps_told: Arc::default(),
            #[cfg(feature = "test-support")]
            lost_answers: Arc::default(),
            #[cfg(not(target_arch = "wasm32"))]
            retire_asked: std::sync::Mutex::new(None),
        }))
    }

    /// This link's channels, device and state, for a link built on it.
    fn copied(&self) -> Inner {
        Inner {
            replica: self.0.replica.clone(),
            admission: self.0.admission.clone(),
            signer: Arc::clone(&self.0.signer),
            placed: self.0.placed.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            store: self.0.store.clone(),
            outgoing: self.0.outgoing.clone(),
            heard: self.0.heard.clone(),
            content_links: Arc::clone(&self.0.content_links),
            content_readers: Arc::clone(&self.0.content_readers),
            content_waiting: Arc::clone(&self.0.content_waiting),
            content_linked: self.0.content_linked.clone(),
            answered: self.0.answered.clone(),
            changed: self.0.changed.clone(),
            caught_up: self.0.caught_up.clone(),
            live_waiting: self.0.live_waiting.clone(),
            catch_up_written: self.0.catch_up_written.clone(),
            ended: self.0.ended.clone(),
            ended_links: Arc::clone(&self.0.ended_links),
            pair_links: self.0.pair_links.clone(),
            versions: self.0.versions.clone(),
            endings: self.0.endings.clone(),
            replay: Arc::clone(&self.0.replay),
            fan_out: std::sync::atomic::AtomicBool::new(self.fans_out()),
            geneses: Arc::clone(&self.0.geneses),
            sent_on: Arc::clone(&self.0.sent_on),
            other_store: Arc::clone(&self.0.other_store),
            opens: self.0.opens,
            certificate: self.0.certificate.clone(),
            opening: Arc::clone(&self.0.opening),
            waiting_opens: Arc::clone(&self.0.waiting_opens),
            traffic: self.0.traffic.clone(),
            apps_told: Arc::clone(&self.0.apps_told),
            #[cfg(feature = "test-support")]
            lost_answers: Arc::clone(&self.0.lost_answers),
            #[cfg(not(target_arch = "wasm32"))]
            retire_asked: std::sync::Mutex::new(self.0.retire_asked.lock_recover().clone()),
        }
    }

    /// Keep this workspace's sealed history and channel governance at `store`
    /// and hand them to the devices that ask: what a store device does with
    /// every link. Call it before cloning the link to its handlers.
    #[must_use]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_store(&self, store: Arc<Store>) -> Self {
        Self(Arc::new(Inner {
            store: Some(store),
            ..self.copied()
        }))
    }

    /// Prove this device by `certificate`, the one the host that placed it issued, where the
    /// workspace's roster does not list it: a device placed for records is no member, and the
    /// host admits its link by the certificate it placed it with, confined to those records.
    /// Call it before cloning the link to its handlers.
    ///
    /// # Errors
    ///
    /// The certificate is for another key than the one this device signs with.
    pub fn placed(&self, certificate: tilo_user_identity::DeviceCert) -> Result<Self, String> {
        if certificate.device_public_key != self.device() {
            return Err("the certificate it was placed with is another device's".into());
        }
        // Its own replica decides its writes as every other does, by the certificate: a placed
        // device takes in what it writes to its records and nothing else. A replica
        // without the workspace's rules yet defers it until they arrive.
        if certificate.capabilities.records.is_some() {
            let hello = NeighbourMsg::IdentityHello {
                protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
                cert: Box::new(certificate.clone()),
                revocations: Vec::new(),
            };
            self.0
                .replica
                .lock()
                .receive_from(
                    crate::TransportOrigin::ServerDelta(certificate.device_public_key),
                    hello,
                    tilo_clock::wall(),
                )
                .map_err(|error| error.to_string())?;
        }
        Ok(Self(Arc::new(Inner {
            placed: Some(certificate),
            ..self.copied()
        })))
    }

    /// This device is `certificate`'s, whether or not the workspace lists it
    /// yet: a dial names it, and a device the workspace does not list signs
    /// its own row on the link it dials ([`LinkScope::lists_itself`]).
    #[must_use]
    pub fn with_certificate(&self, certificate: tilo_user_identity::DeviceCert) -> Self {
        Self(Arc::new(Inner {
            certificate: Some(certificate),
            ..self.copied()
        }))
    }

    /// Take the workspace's records only as this device opens them, and say
    /// so to the device it dials: it is replayed the records every device is
    /// sent and each chain's newest part, and every other record's history
    /// only once this device opens it ([`Self::open_record`]). What a page
    /// keeps no store to hold the workspace's records with does.
    #[must_use]
    pub fn when_opened(&self) -> Self {
        Self(Arc::new(Inner {
            opens: true,
            ..self.copied()
        }))
    }

    /// Ask the device this one dialled for the record on `channel`: what its
    /// store keeps of the record reaches this device, and every write of it
    /// from then on. A chain's head (`neighbour_wire::chain_head`) names
    /// whichever part is the chain's newest. An ask made before the link took
    /// the other device's state in waits for it, and is made once it has.
    ///
    /// # Errors
    ///
    /// This device dialled no link, or the link ended before the record came.
    pub async fn open_record(&self, channel: [u8; 32]) -> Result<(), String> {
        let (answer, answered) = tokio::sync::oneshot::channel();
        let opening = self.0.opening.lock_recover().clone();
        let Some(opening) = opening else {
            // The link is dialled but has not taken in the other device's state, so it has no
            // opening to ask on yet: the ask waits, and is made as soon as it has. A page opens
            // a record the moment it joins, and losing that ask to the order the two arrive in
            // left the record never asked for at all.
            self.queue_open(channel, answer);
            return answered.await.map_err(|_| "the link ended".to_owned())?;
        };
        opening
            .send((channel, answer))
            .map_err(|_| "the link ended".to_owned())?;
        answered.await.map_err(|_| "the link ended".to_owned())?
    }

    /// Keep `channel`'s ask, and where its answer goes, until the link can make it.
    fn queue_open(
        &self,
        channel: [u8; 32],
        answer: tokio::sync::oneshot::Sender<Result<(), String>>,
    ) {
        self.0.waiting_opens.lock_recover().push((channel, answer));
    }

    /// The asks kept before the link could make them, in the order they were made.
    fn take_queued_opens(&self) -> Vec<RecordAsk> {
        std::mem::take(&mut *self.0.waiting_opens.lock_recover())
    }

    /// Whether the workspace names `device` among the devices keeping it: one
    /// that holds its records and may pass another device's frames on, rather
    /// than the device of a page, or a device placed for records.
    fn keeps_workspace(&self, device: [u8; 32]) -> bool {
        self.0
            .replica
            .lock()
            .governance()
            .keeping_devices()
            .iter()
            .any(|address| address.host.device_public_key == device)
    }

    /// Hear every device whose frames this build does not take in for a reason the person is told
    /// of, by `hook`: its hello names a peer protocol this build does not work with, or it sent
    /// member changes no operation signed. What the daemon tells the person, once for each device
    /// and reason.
    #[must_use]
    pub fn announcing(self, hook: Arc<Versions>) -> Self {
        Self(Arc::new(Inner {
            versions: Some(hook),
            ..self.copied()
        }))
    }

    /// Admit every frame this link brings into `owner`'s live replica of
    /// `workspace` and publish it, instead of into this device's copy alone:
    /// what a link brings is durable as it lands, and the device's own engine
    /// decides it. The link then syncs that replica.
    pub fn owning(
        &self,
        owner: crate::owner::DeviceWorkspaces,
        workspace: tilo_desktop_model::WorkspaceId,
    ) -> Result<Self, String> {
        let replica = owner.replica(workspace)?;
        Ok(Self(Arc::new(Inner {
            replica,
            admission: Some(Admission { owner, workspace }),
            ..self.copied()
        })))
    }

    /// The replica this link syncs.
    #[must_use]
    pub fn replica(&self) -> Replica {
        self.0.replica.clone()
    }

    /// Tell the devices linked to this one the apps the workspace runs, `apps`, as this device
    /// read them from the workspace's apps resource: each device keeping no store decides its
    /// members' writes by them. A link sends them only to a device whose peer version reads
    /// them, and sends the last told to each device as it answers its state.
    pub fn tell_apps(&self, apps: &crate::WorkspaceApps) {
        let Ok(workspace) = self.workspace() else {
            return;
        };
        let told = Authored {
            from: self.device(),
            message: apps.message(&workspace.to_string()),
            published: false,
        };
        *self.0.apps_told.lock_recover() = Some(told.clone());
        let _ = self.0.outgoing.send(Arc::new(told));
    }

    /// Read `authored`, the apps a link brought, as the apps the workspace runs: only from the
    /// host this device dialled, in its own frame, and only by a device that keeps no store to
    /// read them from. Any other device's apps are ignored.
    fn read_host_apps(&self, remote: [u8; 32], authored: &Authored, opening: &Opening) {
        let from_host = opening.dialled && authored.from == remote;
        #[cfg(not(target_arch = "wasm32"))]
        let keeps_store = self.0.store.is_some();
        #[cfg(target_arch = "wasm32")]
        let keeps_store = false;
        if !from_host || keeps_store {
            tracing::debug!(
                workspace = ?self.workspace().ok(),
                from = %short(&authored.from),
                "apps that are not the dialled host's own are ignored"
            );
            return;
        }
        let Ok(workspace) = self.workspace() else {
            return;
        };
        let Some(apps) = crate::WorkspaceApps::sent(&authored.message, &workspace.to_string())
        else {
            return;
        };
        let read = self
            .0
            .replica
            .write(|peer| peer.read_apps(apps, tilo_clock::wall()));
        if let Some(report) = read {
            self.0.changed.send_modify(bump);
            if report.replay_wanted {
                self.ask_replay();
            }
        }
    }

    /// The store this device keeps the workspace's history at, when it is a
    /// store device.
    #[must_use]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn store(&self) -> Option<&Arc<Store>> {
        self.0.store.as_ref()
    }

    /// Read the replica.
    pub fn read<R>(&self, read: impl FnOnce(&StatePeer) -> R) -> R {
        self.0.replica.read(read)
    }

    /// Make a local change the caller signed, e.g.
    /// `publication_mut().publish_incremental`, keep the message it returns at
    /// this device's store, send it to every open link, and return it.
    ///
    /// A write that also commits the workspace's own document — a checkpoint's
    /// coverage, say — sends that change on the same links as the write did:
    /// the workspace's changes are eager, and a device holding a frame until
    /// its coverage comes would still wait for it if the coverage waited for
    /// an ask.
    ///
    /// # Errors
    /// `write` refused or its frame could not be kept.
    pub fn publish(
        &self,
        write: impl FnOnce(&mut StatePeer) -> Result<NeighbourMsg, String>,
    ) -> Result<NeighbourMsg, String> {
        let (message, workspace) = {
            let mut peer = self.0.replica.lock();
            let heads = peer.workspace_heads().unwrap_or_default();
            let before = peer.clone();
            let message = write(&mut peer)?;
            if written_clear(&message) {
                *peer = before;
                return Err(WRITTEN_CLEAR.into());
            }
            (message, peer.workspace_changes_since(&heads))
        };
        #[cfg(not(target_arch = "wasm32"))]
        self.keep(&message, false)
            .map_err(|error| error.to_string())?;
        #[cfg(not(target_arch = "wasm32"))]
        self.note_own(&message);
        self.0.changed.send_modify(bump);
        self.outgoing(Authored {
            from: self.device(),
            message: message.clone(),
            published: true,
        });
        if !workspace.is_empty() {
            self.outgoing(Authored {
                from: self.device(),
                message: NeighbourMsg::SyncResp {
                    changes: workspace,
                    workspace: self.0.replica.workspace(),
                },
                published: true,
            });
        }
        Ok(message)
    }

    /// Make `change` to the replica in one signed turn of the device's signer:
    /// each run changes a copy of the replica as it stands, and only a run that
    /// asked for no signature the signer had not given yet replaces it. The
    /// signer signs between runs, with the replica unlocked.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the replica stays held until the change replaces the state it was made from"
    )]
    async fn signed_change<T>(
        &self,
        mut change: impl FnMut(&mut StatePeer, &dyn DeviceSigner, SystemTime) -> Result<T, String>,
    ) -> Result<T, String> {
        let now = tilo_clock::wall();
        crate::owner::write::signed_turn(&*self.0.signer, |signed| {
            let mut replica = self.0.replica.lock();
            let mut candidate = replica.clone();
            let changed = change(&mut candidate, signed, now)?;
            signed.settled()?;
            *replica = candidate;
            Ok(changed)
        })
        .await
    }

    /// [`Self::signed_change`], and what it changed of the workspace's own document sent on every
    /// open link as it is made: the workspace's changes are eager. One left for the next sync
    /// would reach the linked devices only once the workspace changed again.
    async fn signed_change_sent(
        &self,
        mut change: impl FnMut(&mut StatePeer, &dyn DeviceSigner, SystemTime) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let (changed, made) = self
            .signed_change(|peer, signer, now| {
                let heads = peer.workspace_heads().unwrap_or_default();
                let changed = change(peer, signer, now)?;
                let made = if changed {
                    peer.workspace_changes_since(&heads)
                } else {
                    Vec::new()
                };
                Ok((changed, made))
            })
            .await?;
        self.send_workspace_changes(made);
        Ok(changed)
    }

    /// Send `changes`, this device's own changes of the workspace's document, on every open link.
    fn send_workspace_changes(&self, changes: Vec<Vec<u8>>) {
        if changes.is_empty() {
            return;
        }
        self.outgoing(Authored {
            from: self.device(),
            message: NeighbourMsg::SyncResp {
                changes,
                workspace: self.0.replica.workspace(),
            },
            published: true,
        });
    }

    /// Ticks whenever the replica changed, by a local change or a frame a
    /// link admitted.
    #[must_use]
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// What the devices at this device's links' other ends answer of its own
    /// writes, on links of [`DIRECT_ALPN`]. A receiver that falls behind loses
    /// answers, and the writes they name wait for the next link's catch-up.
    /// A store device keeps every answer besides ([`Self::record_reach`]).
    #[must_use]
    pub fn answers(&self) -> broadcast::Receiver<Answered> {
        self.0.answered.subscribe()
    }

    /// Whether any peer link is currently connected to this workspace.
    #[must_use]
    pub fn has_active_links(&self) -> bool {
        !self.0.pair_links.borrow().is_empty()
    }

    /// Every frame a link brings this device's engine, in the order the
    /// workspace took them in. A receiver that falls behind loses frames;
    /// [`Self::reader`] does not.
    #[must_use]
    pub fn heard(&self) -> broadcast::Receiver<Arc<Heard>> {
        self.0.heard.subscribe()
    }

    /// A reader of every frame a link brings this device's engine, from now
    /// on, that misses none of the workspace's retained frames: one that fell
    /// behind takes those it missed from the workspace's store
    /// ([`Reader::recv`]).
    #[must_use]
    pub fn reader(&self) -> Reader {
        let (content, taken) = tokio::sync::mpsc::channel(READER_CONTENT);
        self.0.content_readers.lock_recover().push(content);
        let heard = self.heard();
        let mut cursors = std::collections::HashMap::new();
        for cursor in self.cursors() {
            let after = cursors.entry(cursor.lineage).or_insert(0);
            *after = (*after).max(cursor.after_seq);
        }
        Reader {
            heard,
            content: taken,
            cursors,
            link: self.clone(),
            caught: std::collections::BTreeSet::new(),
            pending: std::collections::VecDeque::new(),
            behind: false,
        }
    }

    /// The retained frames after `cursors` a reader of this device's links
    /// missed, each with whether it is the first copy this device took in:
    /// from this device's store, the frames its links brought it; from the
    /// other device's, every frame not this device's own, as the other device
    /// sent them all here.
    async fn missed(&self, cursors: &[Cursor]) -> Result<Vec<NeighbourMsg>, String> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(store) = &self.0.store {
            let workspace = self.workspace()?;
            let mut cursors = cursors.to_vec();
            let mut missed = Vec::new();
            loop {
                let replay = store
                    .replay(workspace, &cursors, Budget::default())
                    .map_err(|error| error.to_string())?;
                advance(&mut cursors, &replay.frames);
                missed.extend(replay.frames.into_iter().filter(|message| {
                    Frame::of(message).is_ok_and(|frame| store.taken_from_link(workspace, &frame))
                }));
                if !replay.more {
                    return Ok(missed);
                }
            }
        }
        let other = self.0.other_store.lock_recover().clone();
        let frames = match other {
            None => return Err("neither end of the link keeps the workspace's history".into()),
            #[cfg(not(target_arch = "wasm32"))]
            Some(OtherStore::Paired(host)) => {
                let mut cursors = cursors.to_vec();
                let mut frames = Vec::new();
                loop {
                    let (round, more) = host.replayed(&cursors)?;
                    advance(&mut cursors, &round);
                    frames.extend(round);
                    if !more {
                        break frames;
                    }
                }
            }
            Some(OtherStore::Dialled(asks)) => {
                let (answer, answered) = tokio::sync::oneshot::channel();
                asks.send((cursors.to_vec(), answer))
                    .map_err(|_| "the link ended".to_owned())?;
                answered.await.map_err(|_| "the link ended".to_owned())??
            }
        };
        let own = self.device();
        Ok(frames
            .into_iter()
            .filter(|message| author_of(message).is_some_and(|author| author != own))
            .collect())
    }

    /// Read the other device's retained history again, from where this
    /// device's replica stands, on the link this device dialled: something
    /// held here waits for what that history carries
    /// ([`crate::ReceiveOutcome::replay_wanted`]). Asked while the link reads
    /// the history already, it reads it once more after.
    pub fn ask_replay(&self) {
        self.0.replay.notify_one();
    }

    /// Lose the next `count` answers this device's links bring, as a link that
    /// ended after the other device kept a write and before its answer came:
    /// what a write waits for the next link's catch-up to be asked again on.
    #[cfg(feature = "test-support")]
    pub fn lose_answers(&self, count: usize) {
        self.0
            .lost_answers
            .store(count, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the other device's retained history is in hand on the link this
    /// device dialled: true once this link has taken its store in, and false
    /// again while a link being made takes it in. The device that was dialled
    /// takes the other device's history in as it answers, and says so then.
    #[must_use]
    pub fn caught_up(&self) -> watch::Receiver<bool> {
        self.0.caught_up.subscribe()
    }

    /// Send `message` to every open link, as this device's live traffic: what
    /// the workspace keeps of it does not come from here.
    ///
    /// # Errors
    ///
    /// The frame could not be kept.
    pub fn send(&self, message: NeighbourMsg) -> Result<(), String> {
        if written_clear(&message) {
            return Err(WRITTEN_CLEAR.into());
        }
        // Content goes on each link's own content stream, never kept: one that
        // sends much of it waits for room with [`Self::send_content`].
        if content_frame(&message) {
            let authored = self.own_content(message);
            // An ask no link can carry yet is kept for the first one that can: the link a session
            // asks on is dialled before its content stream starts.
            if !self.route_content_now(&authored, None) {
                self.hold_content(authored, None);
            }
            return Ok(());
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.keep(&message, false)
            .map_err(|error| error.to_string())?;
        #[cfg(not(target_arch = "wasm32"))]
        self.note_own(&message);
        self.outgoing(Authored {
            from: self.device(),
            message,
            published: true,
        });
        Ok(())
    }

    /// Send `message`, an ask for content or an answer to one, to the links it
    /// reaches as [`Self::send`] does, waiting while a link's queue is full:
    /// an ask reaches every link, an answer the link of the device that asked.
    /// What waits is what holds the sender back, so a device answering many
    /// asks sends no faster than the link carries.
    ///
    /// # Errors
    ///
    /// `message` is no content frame.
    pub async fn send_content(&self, message: NeighbourMsg) -> Result<(), String> {
        for (link, frame) in self.content_out(message)? {
            link.queue(frame).await;
        }
        Ok(())
    }

    /// Send `message`, a content frame, as [`Self::send_content`] does, and
    /// answer one receiver for each link that took it, each resolving once
    /// that link's content stream has written the frame: what a push waits for
    /// before it goes, so content written meanwhile gathers for the next one.
    /// A link that ended answers at once: what it could not carry is going
    /// again on the next push.
    ///
    /// # Errors
    ///
    /// `message` is no content frame.
    pub async fn send_content_written(
        &self,
        message: NeighbourMsg,
    ) -> Result<Vec<tokio::sync::oneshot::Receiver<()>>, String> {
        let mut wrote = Vec::new();
        for (link, frame) in self.content_out(message)? {
            wrote.extend(link.queue_written(frame).await);
        }
        Ok(wrote)
    }

    /// Room for one content frame on the link to `asker`, waited for: what an
    /// answer to `asker` is sent in ([`Self::send_content_in`]). Taken before
    /// the answer is read, it lets the link decide how many answers are read at
    /// once: as many as it has room for, so a fast link has more read ahead
    /// and a slow one fewer. `None` when no link to `asker` carries content: an
    /// answer would go nowhere, and the asker asks again on its next link.
    pub async fn content_room(&self, asker: [u8; 32]) -> Option<ContentRoom> {
        // Subscribe before choosing a link. A device can reconnect while the
        // previous connection is still full and waiting for its idle timeout.
        let mut linked = self.content_linked();
        loop {
            let link = self
                .0
                .content_links
                .lock_recover()
                .get(&asker)?
                .last()?
                .clone();
            tokio::select! {
                room = Arc::clone(&link.room).acquire_owned() => {
                    if let Ok(room) = room {
                        return Some(ContentRoom { link, room });
                    }
                    // The link ended. Another one may still carry this device.
                }
                changed = linked.changed() => changed.ok()?,
            }
        }
    }

    /// [`Self::send_content`] in `room`, taken on the link to its asker
    /// ([`Self::content_room`]); a link the frame goes to besides is waited
    /// for as `send_content` waits.
    ///
    /// # Errors
    ///
    /// `message` is no content frame.
    pub async fn send_content_in(
        &self,
        room: ContentRoom,
        message: NeighbourMsg,
    ) -> Result<(), String> {
        let mut room = Some(room);
        for (link, frame) in self.content_out(message)? {
            match room.take() {
                Some(reserved) if Arc::ptr_eq(&reserved.link.room, &link.room) => {
                    let _ = link.queue.send((frame, Some(reserved.room), None));
                }
                other => {
                    room = other;
                    link.queue(frame).await;
                }
            }
        }
        drop(room);
        Ok(())
    }

    /// Changes each time one of this device's links starts carrying content:
    /// an asker asks again then for what it is still gathering, since what a
    /// link that ended carried of its asks and their answers ended with it.
    #[must_use]
    pub fn content_linked(&self) -> watch::Receiver<u64> {
        self.0.content_linked.subscribe()
    }

    /// An answer from this host can satisfy an ask that waited for another device.
    /// Only the host's own answers retire those asks, never frames a link brought.
    fn own_content(&self, message: NeighbourMsg) -> Authored {
        let from = self.device();
        if self.fans_out()
            && let NeighbourMsg::DocumentContentPieces {
                responder,
                requester,
                cluster_id,
                pieces,
            } = &message
            && *responder == peer_handle(&from)
        {
            self.0.content_waiting.lock_recover().retain_mut(|held| {
                if held.asker.is_some()
                    && let NeighbourMsg::DocumentContentWants {
                        requester: asking,
                        cluster_id: workspace,
                        wants,
                    } = &mut held.authored.message
                    && asking == requester
                    && workspace == cluster_id
                {
                    wants.retain(|want| !answered_in(want, pieces));
                    return !wants.is_empty();
                }
                true
            });
        }
        Authored {
            from,
            message,
            published: true,
        }
    }

    /// The links `authored`, a content frame, goes to: an ask to every device
    /// but the one it came by (`came_by`) and its asker, an answer to its
    /// asker's link alone. Use the same link as [`Self::content_room`].
    fn content_targets(&self, authored: &Authored, came_by: Option<[u8; 32]>) -> Vec<ContentLink> {
        self.0
            .content_links
            .lock_recover()
            .values()
            .filter_map(|links| links.last())
            .filter(|link| {
                Some(link.remote) != came_by
                    && !already_theirs(authored, link.remote)
                    && (content_reaches(&authored.message, link.remote)
                        // An answer to a device this one is not linked to goes on every link of
                        // a device that is no host: the workspace's host hands it to whoever asked,
                        // and a reader that asked no such thing passes it over
                        // ([`Self::tell_content`]). A host sends an answer to its asker alone,
                        // never to every member it carries for.
                        || (content_answer(&authored.message) && !self.fans_out()))
            })
            .cloned()
            .collect()
    }

    /// `message`, a content frame of this device's, for each link it goes to
    /// ([`Self::content_targets`]): the last link takes the frame itself, since
    /// a frame of content is the bytes it carries. Nothing when no link takes
    /// it, and then an ask is held for the next ([`Self::hold_content`]).
    fn content_out(
        &self,
        message: NeighbourMsg,
    ) -> Result<impl Iterator<Item = (ContentLink, Authored)> + use<>, String> {
        if !content_frame(&message) {
            return Err(format!("{} is no content frame", message.kind()));
        }
        let authored = self.own_content(message);
        let mut targets = self.content_targets(&authored, None).into_iter().peekable();
        let mut authored = if targets.peek().is_none() {
            self.hold_content(authored, None);
            None
        } else {
            Some(authored)
        };
        Ok(std::iter::from_fn(move || {
            let link = targets.next()?;
            let frame = if targets.peek().is_some() {
                authored.clone()?
            } else {
                authored.take()?
            };
            Some((link, frame))
        }))
    }

    /// Queue `authored` on each link it goes to without waiting for room: a caller that cannot
    /// wait sends its frame at a time ([`DirectSync::send`], and what
    /// [`Self::flush_content`] was holding).
    fn route_content_now(&self, authored: &Authored, came_by: Option<[u8; 32]>) -> bool {
        let targets = self.content_targets(authored, came_by);
        let went = !targets.is_empty();
        for link in targets {
            link.queue_now(authored.clone());
        }
        went
    }

    /// Keep `authored`, an ask for content no link could carry, for the first
    /// link that does ([`Self::flush_content`]). An answer no link takes is
    /// dropped instead: the link of the device that asked ended with its ask.
    fn hold_content(&self, authored: Authored, asker: Option<[u8; 32]>) {
        if !held_until_linked(&authored.message) {
            return;
        }
        let mut waiting = self.0.content_waiting.lock_recover();
        // A link may have registered since the first routing attempt. Check this
        // ask again under the lock its registration takes to flush the others.
        if self.route_content_now(&authored, asker) {
            return;
        }
        if !waiting.iter().any(|held| {
            held.authored.from == authored.from && held.authored.message == authored.message
        }) {
            waiting.push(Waiting { authored, asker });
        }
    }

    /// Send the asks held for a content link ([`Self::hold_content`]) on the
    /// links that carry content now: a workspace's devices link at their own
    /// pace, and the one that keeps what an ask names may link after it. An ask
    /// still with no link to carry it keeps waiting.
    fn flush_content(&self) {
        let mut waiting = self.0.content_waiting.lock_recover();
        if waiting.is_empty() {
            return;
        }
        let linked: BTreeSet<_> = self
            .0
            .content_links
            .lock_recover()
            .keys()
            .copied()
            .collect();
        waiting.retain(|held| {
            held.asker.is_none_or(|asker| linked.contains(&asker))
                && !self.route_content_now(&held.authored, held.asker)
        });
    }

    /// Hand `heard`, a content frame a link brought, to every reader, waiting
    /// for each to have room: what holds the link's stream, and so the device
    /// sending, back.
    async fn tell_content(&self, heard: Heard) {
        let readers = {
            let mut readers = self.0.content_readers.lock_recover();
            readers.retain(|reader| !reader.is_closed());
            readers.clone()
        };
        let heard = Arc::new(heard);
        for reader in readers {
            let _ = reader.send(Arc::clone(&heard)).await;
        }
    }

    /// Carry `message`, `from`'s signed frame this device took in apart from
    /// its links (its own service's write, or one it wrote for an agent of
    /// its own), to every device on this link, once: kept at this device's
    /// store, the history a device that joins later replays, and sent live to
    /// the devices linked now. A frame the store already holds went out when
    /// it first arrived, and is not sent again. Returns whether it went out.
    ///
    /// # Errors
    ///
    /// The store could not keep it; nothing went out.
    pub fn carry(&self, from: [u8; 32], message: &NeighbourMsg) -> Result<bool, String> {
        self.carry_all(from, std::slice::from_ref(message))
            .map(|carried| carried.first().copied().unwrap_or(false))
    }

    /// [`Self::carry`] each of `messages`, `from`'s, in order: the store keeps them all with one
    /// sync, so an action that wrote several documents waits for the disk once, and each it did
    /// not hold already then goes out, in the order given. Returns whether each went out.
    ///
    /// # Errors
    ///
    /// The store could not keep them; nothing went out. Those kept before the one that failed
    /// are served as the store serves every frame it keeps.
    pub fn carry_all(
        &self,
        from: [u8; 32],
        messages: &[NeighbourMsg],
    ) -> Result<Vec<bool>, String> {
        self.carried(self.stage_carry(from, messages))
    }

    /// The first half of [`Self::carry_all`]: `messages` appended to the store, in order, none
    /// synced or gone out yet. [`Self::carried`] finishes them, apart from whatever the caller
    /// held while it staged them: the store's sync waits for the disk.
    pub fn stage_carry(&self, from: [u8; 32], messages: &[NeighbourMsg]) -> Carrying {
        Carrying {
            from,
            messages: messages.to_vec(),
            #[cfg(not(target_arch = "wasm32"))]
            staged: self.stage_keep(messages),
        }
    }

    /// Finish what [`Self::stage_carry`] staged: kept at the store with one sync, then each it
    /// did not hold already goes out, in the order given. Returns whether each went out.
    ///
    /// # Errors
    ///
    /// As [`Self::carry_all`].
    pub fn carried(&self, carrying: Carrying) -> Result<Vec<bool>, String> {
        let Carrying {
            from,
            messages,
            #[cfg(not(target_arch = "wasm32"))]
            staged,
        } = carrying;
        #[cfg(not(target_arch = "wasm32"))]
        let kept = self
            .keep_staged(staged)
            .map_err(|error| error.to_string())?;
        #[cfg(target_arch = "wasm32")]
        let kept = vec![true; messages.len()];
        for (message, kept) in messages.iter().zip(&kept) {
            if !kept {
                continue;
            }
            #[cfg(not(target_arch = "wasm32"))]
            if from == self.device() {
                self.note_own(message);
            }
            self.outgoing(Authored {
                from,
                message: message.clone(),
                published: false,
            });
        }
        Ok(kept)
    }

    /// Note `message`, this device's own write, as pending at its store until
    /// another device keeping the workspace takes it in ([`crate::reach`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn note_own(&self, message: &NeighbourMsg) {
        if let (Some(store), Ok(workspace)) = (&self.0.store, self.workspace()) {
            store.note_own_write(workspace, message);
        }
    }

    /// This device's writes of `app`'s `record` that no other device keeping
    /// the workspace has taken in yet, and those it refused, as this device's
    /// store keeps them; `None` for a device that keeps no store.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn record_reach(&self, app: &str, record: &str) -> Option<crate::reach::RecordReach> {
        let store = self.0.store.as_ref()?;
        let workspace = self.workspace().ok()?;
        Some(store.record_reach(workspace, app, record))
    }

    /// This device's own writes no other device keeping the workspace has
    /// answered yet, each to go out once more as a link starts: the device at
    /// its other end answers each, whether it took it in just now or before.
    #[cfg(not(target_arch = "wasm32"))]
    fn unreached(&self) -> Vec<Authored> {
        let (Some(store), Ok(workspace)) = (&self.0.store, self.workspace()) else {
            return Vec::new();
        };
        let device = self.device();
        store
            .unreached(workspace)
            .into_iter()
            .map(|message| Authored {
                from: device,
                message,
                published: true,
            })
            .collect()
    }

    /// Hand `authored` to every open link; no open link is no error, as the
    /// next one catches up from the replica.
    fn outgoing(&self, authored: Authored) {
        if self.fans_out() {
            self.note_genesis(&authored);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.keep_permissions(&authored);
        let author = authored.from;
        let links = self.0.outgoing.send(Arc::new(authored)).unwrap_or(0);
        tracing::debug!(
            workspace = ?self.workspace().ok(),
            author = %short(&author),
            links,
            "a frame goes out on the links up now"
        );
    }

    /// Keep `authored` at this device's store when it is governance and this
    /// device is the workspace's host on its links: what a device that links
    /// later joins each channel's group from ([`Store::keep_channel`]) and is
    /// replayed the workspace's own changes from
    /// ([`Store::keep_workspace_change`]). Only the host keeps and hands
    /// it, so a member's older copy never stands in for the newest.
    #[cfg(not(target_arch = "wasm32"))]
    fn keep_permissions(&self, authored: &Authored) {
        if !self.fans_out() {
            return;
        }
        let channels = carried_governance(&authored.message);
        if !channels && !matches!(authored.message, NeighbourMsg::SyncResp { .. }) {
            return;
        }
        let (Some(store), Ok(workspace)) = (&self.0.store, self.workspace()) else {
            return;
        };
        let kept = if channels {
            store.keep_channel(workspace, authored.from, &authored.message)
        } else {
            store.keep_workspace_change(workspace, authored.from, &authored.message)
        };
        if let Err(error) = kept {
            tracing::warn!(%error, "governance was not kept at the store; a device that links later asks its members for it");
        }
    }

    /// Note `authored` when it is a group's genesis this host carries.
    fn note_genesis(&self, authored: &Authored) {
        let NeighbourMsg::MlsGovernance { frame, .. } = &authored.message else {
            return;
        };
        if !matches!(frame.action, collab_types::MlsGovernanceAction::Genesis) {
            return;
        }
        let mut geneses = self.0.geneses.lock_recover();
        let known = geneses.entry(frame.workspace).or_default();
        if !known.iter().any(|kept| kept.message == authored.message) {
            known.push(authored.clone());
        }
        drop(geneses);
    }

    /// Answer `message` when it is a member's access request: with the
    /// geneses of its group this host carries, so the device asks to join
    /// the group.
    fn answer_request(&self, message: &NeighbourMsg) {
        let NeighbourMsg::MlsAccessRequest { request, .. } = message else {
            return;
        };
        let known = self
            .0
            .geneses
            .lock_recover()
            .get(&request.workspace)
            .cloned();
        for answer in known.unwrap_or_default() {
            let _ = self.0.outgoing.send(Arc::new(answer));
        }
    }

    /// Make this device the workspace's host on its links: what they bring in
    /// it sends on to its other links.
    fn host(&self) {
        self.0
            .fan_out
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether this device is the workspace's host on its links
    /// ([`Serving::serve`]).
    fn fans_out(&self) -> bool {
        self.0.fan_out.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Dial `device` at `addr` from `endpoint` and answer its admission,
    /// leaving the link ready to run ([`Dialed::run`]): the other device
    /// listens before this returns, so what this device publishes from now on
    /// reaches it. `addr` is the device's own key, or the service address of a
    /// server its signed host hint binds to it: a server answers on a key of
    /// its own, and what its history names no author for is still its device's.
    ///
    /// # Errors
    ///
    /// The connection fails, the other device refuses this one, or this
    /// device is not in the workspace's roster. A holder that refuses this
    /// device while it dials gives the reason typed, so a workspace its owner
    /// deleted says so here and not only on a link that had come up.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn dial(
        &self,
        endpoint: &Endpoint,
        addr: impl Into<EndpointAddr>,
        device: [u8; 32],
    ) -> Result<Dialed, Refusal> {
        let dialed = self.reach(endpoint, addr, device, false).await?;
        self.list_self().await.map_err(Refusal::Other)?;
        // Who the dialled device is, this one learns from what it sends: its
        // certificate is in the frames it opens with, and a device that has
        // not synced yet holds no roster to refuse by.
        self.certificate().map_err(Refusal::Other)?;
        Ok(dialed)
    }

    /// Dial `device` over `transport`, a link this device already opened to it
    /// — a page's WebTransport session — and answer its admission, as
    /// [`Self::dial`] does.
    ///
    /// # Errors
    ///
    /// As [`Self::dial`].
    pub async fn dial_over(
        &self,
        transport: Arc<dyn Transport>,
        device: [u8; 32],
    ) -> Result<Dialed, Refusal> {
        let dialed = self.named_over(transport, device, false).await?;
        self.list_self().await.map_err(Refusal::Other)?;
        self.certificate().map_err(Refusal::Other)?;
        Ok(dialed)
    }

    /// Sign this device's own row onto the workspace's member list, when the
    /// list does not have it yet and the device knows its certificate
    /// ([`Self::with_certificate`]), and send it on the link just dialled:
    /// the device lists itself, and no host writes it in its place. Asked
    /// after the dial subscribed to what this device publishes, so the row
    /// reaches the host on that link.
    async fn list_self(&self) -> Result<(), String> {
        let Some(certificate) = self.0.certificate.clone() else {
            return Ok(());
        };
        if self.certificate().is_ok() {
            return Ok(());
        }
        self.signed_change_sent(|peer, signer, now| {
            peer.governance_mut()
                .admit_member_device(&certificate, signer, now)
        })
        .await?;
        self.0.changed.send_modify(bump);
        Ok(())
    }

    /// Dial `device` at `addr` from `endpoint` and answer its admission, as
    /// [`Self::dial`] does, whether or not the workspace as this device has
    /// it names it yet. A device that `takes` only the other's store says so
    /// ([`LinkFrame::Take`]), and the other admits it by what the workspace
    /// there names.
    #[cfg(not(target_arch = "wasm32"))]
    async fn reach(
        &self,
        endpoint: &Endpoint,
        addr: impl Into<EndpointAddr>,
        device: [u8; 32],
        takes: bool,
    ) -> Result<Dialed, Refusal> {
        let addr: EndpointAddr = addr.into();
        let connection = endpoint
            .connect(addr, DIRECT_ALPN)
            .await
            .map_err(|error| Refusal::Other(error.to_string()))?;
        // The link's first stream proves this device to the one dialled, and that one back,
        // before the dial names its workspace: every host reads the proof first.
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .map_err(|error| Refusal::Other(error.to_string()))?;
        let workspace = self.workspace().map_err(Refusal::Other)?;
        crate::link_proof::prove_dialled(
            &mut send,
            &mut recv,
            &self.certificate().map_err(Refusal::Other)?,
            self.0.signer.as_ref(),
            &self.revocations(),
            &workspace.to_string(),
            device,
        )
        .await?;
        send.finish()
            .map_err(|error| Refusal::Other(error.to_string()))?;
        self.named_over(Arc::new(connection), device, takes).await
    }

    /// Prove the device at the other end of `connection`, a link this device accepted, on its
    /// first stream ([`crate::link_proof`]), as the device the connection's own key names.
    ///
    /// # Errors
    ///
    /// The device did not prove itself, or proved another device than the connection's.
    #[cfg(not(target_arch = "wasm32"))]
    async fn prove_accepted(&self, connection: &Connection) -> Result<(), String> {
        let (mut send, mut recv) = connection
            .accept_bi()
            .await
            .map_err(|error| error.to_string())?;
        let proved = crate::link_proof::proved_dialler(
            &mut send,
            &mut recv,
            &self.certificate()?,
            self.0.signer.as_ref(),
            &self.revocations(),
        )
        .await?;
        if proved != Transport::remote(connection) {
            return Err("the dialling device proved another key than its connection's".into());
        }
        Ok(())
    }

    /// The revocations this device's replica of the workspace holds: what a link's proof checks
    /// the device at the other end against.
    #[cfg(not(target_arch = "wasm32"))]
    fn revocations(&self) -> tilo_user_identity::RevocationList {
        let mut revocations = tilo_user_identity::RevocationList::new();
        let held = self.0.replica.lock().revocations();
        for entry in held {
            // An entry this workspace cannot verify is one it does not keep.
            let _ = revocations.insert(entry);
        }
        revocations
    }

    /// Name this device's workspace on `transport` ([`LinkFrame::Workspace`])
    /// and wait for the other device to say it listens.
    async fn named_over(
        &self,
        transport: Arc<dyn Transport>,
        device: [u8; 32],
        takes: bool,
    ) -> Result<Dialed, Refusal> {
        let (mut send, mut recv) = transport.open_bi().await.map_err(Refusal::Other)?;
        let workspace = self.workspace().map_err(Refusal::Other)?;
        let named = if takes {
            LinkFrame::Take(workspace)
        } else {
            LinkFrame::Workspace {
                id: workspace,
                opens: self.0.opens,
                certificate: self
                    .certificate()
                    .ok()
                    .or_else(|| self.0.certificate.clone())
                    .map(Box::new),
            }
        };
        write_link(&mut send, &named)
            .await
            .map_err(Refusal::Other)?;
        // The other device listens before this returns, so what the caller
        // publishes from now on reaches it: an unsealed write it missed is in
        // no store to catch up from.
        match read_link(&mut recv, MAX_FRAME_BYTES).await {
            Ok(Some(LinkFrame::Ready)) => {}
            Ok(other) => {
                return Err(Refusal::Other(format!(
                    "the device answered {other:?} instead of that it listens"
                )));
            }
            // A device that refuses the dial closes with its reason typed: a
            // workspace its owner deleted is one this device forgets rather
            // than dials again.
            Err(error) => {
                return Err(transport.close_reason().unwrap_or(Refusal::Other(error)));
            }
        }
        // Subscribed before the dial returns: the caller may send at once.
        let live = self.0.outgoing.subscribe();
        Ok(Dialed {
            transport,
            device,
            opens: self.0.opens,
            control: Control { send, recv },
            live,
        })
    }

    /// Sync with the device at `addr` until the link ends.
    ///
    /// # Errors
    ///
    /// As [`Self::dial`].
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn connect(
        &self,
        endpoint: &Endpoint,
        addr: impl Into<EndpointAddr>,
    ) -> Result<(), Refusal> {
        let addr = addr.into();
        let device = *addr.id.as_bytes();
        let dialed = self.dial(endpoint, addr, device).await?;
        dialed.run(self).await
    }

    /// Take in, from the store of `device` dialled at `addr`, every frame of
    /// the workspace it keeps that this device's store does not, and answer
    /// where this device's store stands once each of them is kept here: what
    /// a device that is handed the workspace does before the device handing
    /// it may let it go, and what a device that stays does before another
    /// lets it go. The frames are asked for from this device's store's own
    /// cursors, so whatever reached its copy by another way is taken all the
    /// same, and admitted as the history a link's catch-up brings is. The
    /// link ends once they are kept.
    ///
    /// # Errors
    ///
    /// This device keeps no store, the dial failed or was refused, the other
    /// device's history did not arrive whole, or a frame of it was not kept.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn take_store(
        &self,
        endpoint: &Endpoint,
        addr: impl Into<EndpointAddr>,
        device: [u8; 32],
    ) -> Result<Vec<Cursor>, Refusal> {
        let store = self
            .0
            .store
            .clone()
            .ok_or_else(|| Refusal::Other("this device keeps no store".into()))?;
        let workspace = self.workspace().map_err(Refusal::Other)?;
        let Dialed {
            transport,
            mut control,
            ..
        } = self.reach(endpoint, addr, device, true).await?;
        let fetched = fetch_store(&mut control, standing(&store, workspace))
            .await
            .map_err(|error| transport.close_reason().unwrap_or(Refusal::Other(error)))?;
        let frames: Vec<Frame> = fetched
            .iter()
            .filter_map(|(_, message)| Frame::of(message).ok())
            .collect();
        self.admit_history(fetched).await;
        // Each is in this device's store before it says where it stands: one
        // the admission kept is there already, and one it did not keep is
        // written now, or the store says why not.
        for frame in &frames {
            store
                .retain(workspace, frame)
                .map_err(|error| Refusal::Other(format!("a frame was not kept: {error}")))?;
        }
        transport.close(0, b"taken");
        tracing::debug!(
            workspace = ?workspace,
            from = %short(&device),
            frames = frames.len(),
            "the other device's store is taken in"
        );
        Ok(standing(&store, workspace))
    }

    /// What this device keeps of the workspace that `device` may read, as a link answers a
    /// device that asks from nothing: the state first, then every frame its store keeps, a round
    /// of bytes at a time ([`StoreExport::next_round`]). What a device handing the workspace over
    /// sends with the hand-over, over the connection it hands it on.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn export_for(&self, device: [u8; 32]) -> StoreExport {
        let reaches = self.reach_of(device, LinkScope::default());
        let state = self
            .answer_state_request(false)
            .into_iter()
            .filter(|state| reaches(&state.message))
            .map(|state| (state.from, state.message))
            .collect();
        StoreExport {
            link: self.clone(),
            reaches: Box::new(reaches),
            state,
            cursors: Vec::new(),
            done: false,
        }
    }

    /// Take in `frames`, a round of what another device keeping the workspace exported
    /// ([`Self::export_for`]), as a link takes in what it fetched: admitted as history, and each
    /// one kept in this device's store.
    ///
    /// # Errors
    ///
    /// This device keeps no store, or a frame was not kept.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn take_frames(&self, frames: AuthoredFrames) -> Result<(), String> {
        let store = self
            .0
            .store
            .clone()
            .ok_or_else(|| "this device keeps no store".to_owned())?;
        let workspace = self.workspace()?;
        let kept: Vec<Frame> = frames
            .iter()
            .filter_map(|(_, message)| Frame::of(message).ok())
            .collect();
        self.admit_history(frames).await;
        for frame in &kept {
            store
                .retain(workspace, frame)
                .map_err(|error| format!("a frame was not kept: {error}"))?;
        }
        Ok(())
    }

    /// Sync `member` with `holder`, two devices of one workspace in one
    /// process: what a link carries, with no network in between — each side's
    /// certificate and checkpoint, then the retained history `member` lacks
    /// from `holder`'s store, then every frame either publishes while both
    /// live, until the process ends.
    ///
    /// # Errors
    ///
    /// Either device is not in the workspace's roster.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn pair(member: &Self, holder: &Self) -> Result<(), String> {
        Self::pairing(member, holder).sync().await
    }

    /// The pairing of `member` with `holder` ([`Self::pair`]), taking what
    /// either publishes from now on: a write `member` makes before the pairing
    /// syncs reaches `holder` all the same, as a dialled link takes what its
    /// device publishes from the dial on.
    #[must_use]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn pairing(member: &Self, holder: &Self) -> Pairing {
        Pairing {
            live_mine: member.0.outgoing.subscribe(),
            live_theirs: holder.0.outgoing.subscribe(),
            member: member.clone(),
            holder: holder.clone(),
        }
    }

    /// Take in every frame `host` retains that this device's cursors do not
    /// cover, round by round.
    #[cfg(not(target_arch = "wasm32"))]
    async fn replay_from(&self, host: &Self) -> Result<(), String> {
        let mut cursors = self.cursors();
        loop {
            let (frames, more) = host.replayed(&cursors)?;
            let mut authored = Vec::with_capacity(frames.len());
            for message in &frames {
                let author = author_of(message)
                    .ok_or("the store replayed a message that is not a document frame")?;
                authored.push((author, message.clone()));
            }
            if self.admit_history(authored).await {
                let state = host.answer_state_request(false);
                self.admit_history(
                    state
                        .into_iter()
                        .map(|state| (state.from, state.message))
                        .collect(),
                )
                .await;
            }
            advance(&mut cursors, &frames);
            if !more {
                return Ok(());
            }
        }
    }

    /// The frames `cursors` do not cover at this device's store, and whether
    /// more are left.
    ///
    /// A record whose frames the store no longer reaches back to — a
    /// compaction retired what the cursors name, and no checkpoint leads what
    /// it kept — is answered with its whole state as this device holds it
    /// ([`StatePeer::record_state`]) in place of the frames it kept: a device
    /// sent the part left would hold a record it cannot apply. The decision is
    /// this one, taken wherever a store answers for a device.
    #[cfg(not(target_arch = "wasm32"))]
    fn replayed(&self, cursors: &[Cursor]) -> Result<(Vec<NeighbourMsg>, bool), String> {
        let Some(store) = &self.0.store else {
            return Ok((Vec::new(), false));
        };
        let replay = store
            .replay(self.workspace()?, cursors, Budget::default())
            .map_err(|error| error.to_string())?;
        let gapped = Self::gapped_records(cursors, &replay.frames);
        if gapped.is_empty() {
            return Ok((replay.frames, replay.more));
        }
        let mut frames: Vec<NeighbourMsg> = replay
            .frames
            .into_iter()
            .filter(|message| {
                Frame::of(message).map_or(true, |frame| !gapped.contains(&frame.lineage.record))
            })
            .collect();
        for record in &gapped {
            frames.extend(self.record_state(*record));
        }
        Ok((frames, replay.more))
    }

    /// The records whose frames `frames` cannot carry `cursors` on from: a line
    /// whose first kept frame is past the one after the cursor, or whose numbers
    /// jump. A store that compacted without a checkpoint leading what it kept
    /// leaves such a hole, and a device sent the frames after it alone would hold
    /// a record it cannot apply.
    #[cfg(not(target_arch = "wasm32"))]
    fn gapped_records(cursors: &[Cursor], frames: &[NeighbourMsg]) -> BTreeSet<[u8; 32]> {
        let mut next: BTreeMap<crate::retained::Lineage, u64> = cursors
            .iter()
            .map(|cursor| (cursor.lineage, cursor.after_seq))
            .collect();
        let mut gapped = BTreeSet::new();
        for message in frames {
            let Ok(frame) = Frame::of(message) else {
                continue;
            };
            let after = next.get(&frame.lineage).copied().unwrap_or(0);
            if frame.seq > after.saturating_add(1) {
                gapped.insert(frame.lineage.record);
            }
            let entry = next.entry(frame.lineage).or_insert(0);
            *entry = (*entry).max(frame.seq);
        }
        gapped
    }

    /// Every write this device holds of the record on `channel`, as frames:
    /// [`StatePeer::record_state`] of the app and record the channel names.
    #[cfg(not(target_arch = "wasm32"))]
    fn record_state(&self, channel: [u8; 32]) -> Vec<NeighbourMsg> {
        let Some((app, record)) = self
            .listing()
            .into_iter()
            .find(|(app, record)| neighbour_wire::app_document_group(app, record) == channel)
        else {
            return Vec::new();
        };
        self.read(|peer| peer.record_state(&app, &record))
    }

    /// The device key this link signs for.
    #[must_use]
    pub fn device(&self) -> [u8; 32] {
        self.0.signer.device_public_key()
    }

    /// The frame bytes this device's links carried so far, each way
    /// ([`Traffic`]): what they wrote and what they read. Summed over every
    /// link this device ran since it started, a test reads the difference
    /// across one link's life to measure what it cost.
    #[must_use]
    pub fn traffic(&self) -> Traffic {
        self.0.traffic.traffic()
    }

    /// Serve the link a device dialled this one: its first frame names the
    /// workspace.
    ///
    /// # Errors
    ///
    /// The device named no workspace, or one this replica is not.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn serve(&self, transport: &dyn Transport) -> Result<(), String> {
        let dialed = dialed_workspace(transport).await?;
        if dialed.workspace != self.workspace()? {
            return Err(refuse(
                transport,
                &Refusal::Other("this device holds no such workspace".into()),
            ));
        }
        self.serve_as(transport, dialed, LinkScope::admitting())
            .await
    }

    /// Serve the link `dialed` named, the host having admitted its device with
    /// `scope` ([`Serving::admitting`]).
    #[cfg(not(target_arch = "wasm32"))]
    #[tracing::instrument(level = "trace", name = "link.serve", skip_all)]
    async fn serve_as(
        &self,
        transport: &dyn Transport,
        dialed: DialedWorkspace,
        scope: LinkScope,
    ) -> Result<(), String> {
        let DialedWorkspace {
            takes,
            opens,
            control,
            ..
        } = dialed;
        if let Some(refusal) = self.ended_link(transport.remote()) {
            return Err(refuse(transport, &refusal));
        }
        if takes {
            return self.give_store(transport, control, scope).await;
        }
        let live = self.0.outgoing.subscribe();
        let admit = LinkAdmit::of(self, transport.remote(), scope, opens);
        self.link(transport, None, control, live, opens, admit)
            .await
    }

    /// Sync with the device on the other end of `transport` until the link ends, whichever side
    /// dialled: `dialled` names the device this side dialled, and the side that accepted reads it
    /// off the transport. What a link starts by sending: the dialling device's catch-up, and the
    /// channels' governance a host hands with it from its store ([`Store::channels`]). The device
    /// that accepted the dial hands its replica's catch-up with the history the other one asks for
    /// ([`Self::answer_store`]), where it is judged as history: on the live stream, what it carries
    /// that was written more than the live window ago was refused as a late frame.
    fn link_catch_up(
        &self,
        dialing: bool,
        #[cfg_attr(
            target_arch = "wasm32",
            expect(
                unused_variables,
                reason = "a page keeps no store to gather history from"
            )
        )]
        opens: bool,
    ) -> Result<Vec<Authored>, String> {
        #[cfg_attr(
            target_arch = "wasm32",
            allow(unused_mut, reason = "a page keeps no store to open the link with")
        )]
        let mut catch_up = if dialing {
            self.catch_up(true)?
        } else {
            Vec::new()
        };
        // A device that takes the workspace's records only as it opens them keeps no history of
        // them, so a catch-up of every channel's governance is bulk it cannot place, and it is
        // written before the answers it asked for: it asks each record's channel when it opens
        // the record.
        #[cfg(not(target_arch = "wasm32"))]
        if let (true, Some(store), Ok(workspace)) =
            (self.fans_out(), &self.0.store, self.workspace())
            && !opens
        {
            let history: Vec<Authored> = store
                .channels(workspace)
                .into_iter()
                .map(|(from, message)| Authored {
                    from,
                    message,
                    published: false,
                })
                .collect();
            for authored in &history {
                self.note_genesis(authored);
            }
            catch_up.extend(history);
        }
        Ok(catch_up)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "a link's sending, receiving, answers and history run as one select over its streams"
    )]
    async fn link(
        &self,
        transport: &dyn Transport,
        dialled: Option<[u8; 32]>,
        control: Control,
        live: broadcast::Receiver<Arc<Authored>>,
        opens: bool,
        admit: LinkAdmit,
    ) -> Result<(), String> {
        let dialing = dialled.is_some();
        let remote = dialled.unwrap_or_else(|| transport.remote());
        // What this link writes and reads is counted as it goes, for
        // [`DirectSync::traffic`]: both of its control stream's ways, and each
        // one-way stream it opens or takes.
        let traffic = self.0.traffic.clone();
        let mut control = Control {
            send: Box::new(CountedWrite {
                inner: control.send,
                counters: traffic.clone(),
            }),
            recv: Box::new(CountedRead {
                inner: control.recv,
                counters: traffic.clone(),
            }),
        };
        // Counted while it runs: of two links between this device and `remote`, the one the
        // greater device key dialled ends once the other is up ([`PairLinks`]).
        let _pair = PairLink::new(&self.0.pair_links, remote, dialing);
        let own = self.device();
        let dialler_greater = if dialing { own > remote } else { remote > own };
        let superseded = async {
            if !dialler_greater {
                return std::future::pending().await;
            }
            let mut pairs = self.0.pair_links.subscribe();
            let other = |pairs: &BTreeMap<[u8; 32], PairLinks>| {
                pairs.get(&remote).is_some_and(|pair| {
                    if dialing {
                        pair.accepted > 0
                    } else {
                        pair.dialled > 0
                    }
                })
            };
            if pairs.wait_for(other).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        // Subscribed before the ended devices are read: an ending sent
        // between the two is seen by the channel or by the read, whichever.
        let mut endings = self.0.endings.subscribe();
        if let Some(refusal) = self.ended_link(remote) {
            return Err(refuse(transport, &refusal));
        }
        // The records this link opened ([`LinkFrame::Open`]), for the frames
        // it is sent from then on.
        let opened = Arc::new(RwLock::new(BTreeSet::new()));
        // The device that accepted a dial refuses one of the workspace's
        // roster it does not know before a frame is read; the one that
        // dialled cannot judge, and takes only what its roster verifies. A
        // device the host placed for records is in no roster:
        // the host's admission, which confined it, is what admits it.
        #[cfg(not(target_arch = "wasm32"))]
        let placed = admit.scope.reads.is_some() || admit.scope.lists_itself;
        #[cfg(target_arch = "wasm32")]
        let placed = false;
        // A device the workspace names among its holders is no member and is
        // in no roster row: the address it signed, which its naming carries,
        // is the name it is known by here.
        if !dialing && !placed {
            let names_holder = self.names_holder(remote);
            if let Err(reason) = self.admits(remote, names_holder) {
                return Err(refuse(transport, &self.refusal_to(remote, reason)));
            }
        }
        if !dialing {
            // Subscribed by the caller already: the dialling device publishes
            // nothing before this reaches it.
            write_link(&mut control.send, &LinkFrame::Ready).await?;
        }
        // Taken after the catch-up, which the caller subscribed before: a
        // change published in between reaches the link after the history
        // rather than not at all.
        #[cfg_attr(
            target_arch = "wasm32",
            allow(
                unused_mut,
                reason = "a page keeps no store of its writes to send again"
            )
        )]
        let mut catch_up = self.link_catch_up(dialing, opens)?;
        // What this device holds of the workspace's own history, said as the
        // link opens: the device it dialled answers only the changes it lacks
        // ([`Self::holds_tell`]).
        if dialing {
            catch_up.push(self.holds_tell());
        }
        // The member may have stopped after keeping changes to the workspace document
        // but before its host saw them. Send the originals on this dial, after the hello
        // and the history request. Publishing them on the live broadcast instead can
        // overflow it before the first read, ending every subsequent dial the same way.
        #[cfg(not(target_arch = "wasm32"))]
        if dialing
            && !opens
            && !self.fans_out()
            && self.0.placed.is_none()
            && self.0.certificate.is_some()
            && let Some(store) = &self.0.store
        {
            let workspace = self.workspace()?;
            let store = Arc::clone(store);
            let changes = tokio::task::spawn_blocking(move || store.member_changes(workspace, own))
                .await
                .map_err(|error| error.to_string())?;
            catch_up.extend(changes.into_iter().map(|message| Authored {
                from: own,
                message,
                published: true,
            }));
        }
        // A restarted host may still lack this device's signed membership changes.
        // Send them before its records: the host judges each record when it arrives,
        // and a refusal at that point can retire the pending write.
        // This device's writes no device keeping the workspace answered yet go
        // once more, after what the link opens with: the other device answers
        // each, so a write made while it was away reaches it and says so. A
        // device keeping a store answers the other one's ask from that store,
        // which already holds them: sending them here would send each twice.
        #[cfg(not(target_arch = "wasm32"))]
        if dialing || self.0.store.is_none() {
            catch_up.extend(self.unreached());
        }
        tracing::debug!(
            workspace = ?self.workspace().ok(),
            remote = %short(&remote),
            dialing,
            opens,
            catch_up = catch_up.len(),
            "a direct link starts"
        );
        let send = open_stream(transport, FRAMES_STREAM).await?;
        let send: StreamSend = Box::new(CountedWrite {
            inner: send,
            counters: traffic.clone(),
        });
        // Both ends answer each other's writes, except a device that takes the
        // records only as it opens them: it keeps no copy of the workspace, so
        // its taking a write in is no write reaching the workspace.
        let (answering, answer_all) =
            answering(transport, !(dialing && self.0.opens), traffic.clone()).await?;
        // Content goes on a stream of its own, from a queue that waits when
        // full: what a bulk transfer sends never holds back a record's write,
        // and none of it is dropped.
        let content_send = open_stream(transport, CONTENT_STREAM).await?;
        let content_send: StreamSend = Box::new(CountedWrite {
            inner: content_send,
            counters: traffic.clone(),
        });
        // What the device at the link's other end said of itself as it opened:
        // its peer version and what it holds, and whether its state was
        // answered here yet ([`Opening`]).
        let opening = Opening::new(dialing);
        let (content_link, content_queue) = ContentLink::new(remote);
        let _content_link = ContentLinked::new(self, content_link);
        let content_out = Box::pin(write_content(
            self,
            content_send,
            remote,
            content_queue,
            opening.protocol.subscribe(),
        ));
        // What this link alone carries, besides what every link does: this
        // device's asks for the other's state, and its answers to the other's.
        let (own, only_here) = tokio::sync::mpsc::unbounded_channel();
        // The accepting device's live frames follow the first history it
        // answers, which carries the governance they are judged against.
        let (answered, first_answer) = watch::channel(dialing);
        // A page keeps no store and answers no ask for history.
        #[cfg(target_arch = "wasm32")]
        drop(answered);
        let sending = send_authored(
            self,
            send,
            Sending {
                remote,
                dialing,
                // A link takes the records its device opens only when that is
                // the device on the other end: this side's own flag is what
                // this side's catch-up already obeys.
                opens: opens && !dialing,
                #[cfg(not(target_arch = "wasm32"))]
                scope: admit.scope.clone(),
                #[cfg(target_arch = "wasm32")]
                scope: LinkScope::default(),
                catch_up,
                first_answer,
                opened: Arc::clone(&opened),
                opening: opening.clone(),
                newest: newest_parts(self),
            },
            live,
            only_here,
        );
        // The dialling device takes the other device's retained history in
        // before the live writes the link brings meanwhile: each author's
        // writes to a record apply in the order the author wrote them.
        let (history_in_hand, in_hand) = watch::channel(!dialing);
        let receiving = Box::pin(self.receive_all(
            transport,
            remote,
            &own,
            in_hand,
            Answering {
                sender: answering.as_ref(),
            },
            admit.clone(),
            opening.clone(),
        ));
        let history = async {
            #[cfg(not(target_arch = "wasm32"))]
            if !dialing {
                // The other device asks for the history as the link starts,
                // and again whenever it wants more of it.
                self.answer_store(
                    &mut control,
                    remote,
                    &answered,
                    admit.scope.clone(),
                    opens,
                    &opened,
                    &opening,
                )
                .await?;
                self.0.caught_up.send_replace(true);
                return std::future::pending().await;
            }
            // A link being made has the other device's history to take in again,
            // however much of it an earlier link brought: what waits for this
            // link to catch up knows it is not in hand until this one says so.
            self.0.caught_up.send_replace(false);
            self.ask_store(&mut control, remote, answering.clone().as_ref())
                .await?;
            history_in_hand.send_replace(true);
            // The history is in hand: the frames from here on are the live
            // ones the link brings. When something held here waits for what
            // the other device's history carries, the history is read again
            // from where the replica stands. A reader of this link that fell behind it asks the same
            // history for the frames it missed.
            // Installed before the link says it caught up: a caller that
            // waits for that may open a record at once.
            let (asks, mut asked) = tokio::sync::mpsc::unbounded_channel();
            *self.0.other_store.lock_recover() = Some(OtherStore::Dialled(asks));
            let (opening, mut opens) = tokio::sync::mpsc::unbounded_channel();
            *self.0.opening.lock_recover() = Some(opening);
            self.0.caught_up.send_replace(true);
            // The records this device opened while the link was still taking the other
            // device's state in are asked for now, in the order it opened them.
            for (channel, answer) in self.take_queued_opens() {
                let opened = self.open_record_here(&mut control, channel).await;
                let failed = opened.as_ref().err().cloned();
                let _ = answer.send(opened);
                if let Some(error) = failed {
                    return Err(error);
                }
            }
            loop {
                tokio::select! {
                    () = self.0.replay.notified() => {
                        self.ask_store(&mut control, remote, answering.clone().as_ref()).await?;
                    }
                    Some((cursors, answer)) = asked.recv() => {
                        let fetched = Self::fetch_history(&mut control, cursors).await;
                        let failed = fetched.as_ref().err().cloned();
                        let _ = answer.send(fetched);
                        if let Some(error) = failed {
                            return Err(error);
                        }
                    }
                    Some((channel, answer)) = opens.recv() => {
                        let opened = self.open_record_here(&mut control, channel).await;
                        let failed = opened.as_ref().err().cloned();
                        let _ = answer.send(opened);
                        if let Some(error) = failed {
                            return Err(error);
                        }
                    }
                }
            }
        };
        let ended = async {
            let mut ended = self.0.ended.subscribe();
            ended.wait_for(Option::is_some).await.ok()?.clone()
        };
        // This device's links to its own peer, ended alone ([`DirectSync::end_link`]):
        // the workspace's other links keep running.
        let ending = async {
            loop {
                match endings.recv().await {
                    Ok((device, refusal)) if device == remote => return Some(refusal),
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // A missed ending is still in the state that keeps it.
                        if let Some(refusal) = self.ended_link(remote) {
                            return Some(refusal);
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => {
                        return std::future::pending().await;
                    }
                }
            }
        };
        // A refusal closes the connection before the link's other halves are dropped: dropping
        // its send stream finishes it, and a device that read that finish before the refusal
        // would take its link for one that ended well.
        let refusing = |reason: Option<Refusal>| reason.map(|reason| refuse(transport, &reason));
        let ending = async { refusing(ending.await) };
        let ended = async { refusing(ended.await) };
        let ended = tokio::select! {
            result = receiving => result,
            result = sending => result,
            result = answer_all => result,
            result = content_out => result,
            result = history => result,
            Some(refused) = ending => Err(refused),
            Some(refused) = ended => Err(refused),
            () = superseded => {
                tracing::debug!(
                    remote = %short(&remote),
                    dialing,
                    "a link ends as its duplicate: the lesser device key's link carries the pair"
                );
                Err(SUPERSEDED.into())
            }
        };
        tracing::debug!(
            workspace = ?self.workspace().ok(),
            remote = %short(&remote),
            dialing,
            ended = ?ended,
            "a direct link ended"
        );
        ended
    }

    /// Ask the device this one dialled for the record `channel`
    /// ([`LinkFrame::Open`]) from where this device stands, taking each round
    /// in as it comes.
    async fn open_record_here(
        &self,
        control: &mut Control,
        channel: [u8; 32],
    ) -> Result<(), String> {
        let mut cursors = self.cursors();
        write_link(
            &mut control.send,
            &LinkFrame::Open {
                channel,
                cursors: cursors.clone(),
            },
        )
        .await?;
        loop {
            let Some(LinkFrame::Frames { frames, more }) =
                read_link(&mut control.recv, MAX_FRAME_BYTES).await?
            else {
                return Err("the device answered something else than retained frames".into());
            };
            let messages: Vec<NeighbourMsg> =
                frames.iter().map(|(_, message)| message.clone()).collect();
            advance(&mut cursors, &messages);
            self.admit_history(frames).await;
            if !more {
                return Ok(());
            }
            write_link(
                &mut control.send,
                &LinkFrame::Open {
                    channel,
                    cursors: cursors.clone(),
                },
            )
            .await?;
        }
    }

    /// The workspace ended for good on this device, for `reason`: every link of
    /// it closes, refused with that reason, which the device on the other end
    /// reads ([`Dialed::run`]).
    pub fn end(&self, refusal: Refusal) {
        self.0.ended.send_replace(Some(refusal));
    }

    /// End this device's links to `remote` alone, telling it `reason`: what a
    /// host does to a device that lost its access, revoked or narrowed, while
    /// the workspace's other links stay up and are sent what it writes. A link
    /// `remote` starts afterwards is refused the same way, and its frames are
    /// not sent, until a host admits it again ([`Self::reopen_link`]).
    pub fn end_link(&self, remote: [u8; 32], refusal: Refusal) {
        self.0
            .ended_links
            .write_recover()
            .insert(remote, refusal.clone());
        let _ = self.0.endings.send((remote, refusal));
    }

    /// Admit `remote`'s links again, as a host does when a device it ended the
    /// links of is admitted once more ([`Self::end_link`]).
    pub fn reopen_link(&self, remote: [u8; 32]) {
        self.0.ended_links.write_recover().remove(&remote);
    }

    /// Whether a link `remote` dialled carries this device's pair with it now: the one a pair is
    /// served by when this device's key is the greater of the two ([`Self::pair_carried_by`]).
    #[must_use]
    pub fn pair_carried(&self, remote: [u8; 32]) -> bool {
        self.0
            .pair_links
            .borrow()
            .get(&remote)
            .is_some_and(|pair| pair.accepted > 0)
    }

    /// Wait while a link `remote` dialled carries this device's pair with it, when this device's
    /// key is the greater of the two: a link this device dials then ends as soon as it is up
    /// ([`PairLinks`]), so it dials again only once that one ended.
    pub async fn pair_carried_by(&self, remote: [u8; 32]) {
        if self.device() < remote {
            return;
        }
        let mut pairs = self.0.pair_links.subscribe();
        let _ = pairs
            .wait_for(|pairs| pairs.get(&remote).is_none_or(|pair| pair.accepted == 0))
            .await;
    }

    /// Why this device ended its links to `remote`, while it has them ended
    /// ([`Self::end_link`]).
    #[must_use]
    pub fn ended_link(&self, remote: [u8; 32]) -> Option<Refusal> {
        self.0.ended_links.read_recover().get(&remote).cloned()
    }

    /// Ask the other device for the history this device lacks, round by round
    /// while it says more are left, and return once it says no more are: the
    /// history is in hand. Each ask's first round opens with the other
    /// device's state, its catch-up ([`Self::catch_up`]), and the frames its
    /// store keeps follow; each frame is judged under the device the round
    /// names as its author. A frame still waiting for history after that waits
    /// for what the other device lacks too: asking again would bring nothing.
    async fn ask_store(
        &self,
        control: &mut Control,
        remote: [u8; 32],
        answering: Option<&tokio::sync::mpsc::UnboundedSender<Answered>>,
    ) -> Result<(), String> {
        let mut cursors = self.cursors();
        let mut taken = 0_usize;
        write_link(&mut control.send, &LinkFrame::Cursors(cursors.clone())).await?;
        // Each round is taken in as it comes, while the other device reads
        // the next: what the device's apps open first is here before the
        // last of a long history is.
        while let Some(frame) = read_link(&mut control.recv, MAX_FRAME_BYTES).await? {
            let LinkFrame::Frames { frames, more } = frame else {
                return Err("the device answered something else than retained frames".into());
            };
            let messages = frames
                .iter()
                .map(|(_, message)| message.clone())
                .collect::<Vec<_>>();
            advance(&mut cursors, &messages);
            taken = taken.saturating_add(frames.len());
            if more {
                write_link(&mut control.send, &LinkFrame::Cursors(cursors.clone())).await?;
            }
            let acknowledged = frames
                .iter()
                .filter(|(author, _)| *author == remote)
                .map(|(_, message)| message.clone())
                .collect::<Vec<_>>();
            let lacked = self.admit_history(frames).await;
            if !lacked {
                // The other device's own writes this one took in are answered
                // here as the ones a link brings live are: the store keeps
                // them, and their author stops sending them once it knows.
                for message in &acknowledged {
                    self.answer_kept(answering, remote, message);
                }
            }
            if !more {
                tracing::debug!(
                    workspace = ?self.workspace().ok(),
                    frames = taken,
                    "the other device's history is taken in"
                );
                return Ok(());
            }
        }
        Err("the device's store ended the history before the last frame".into())
    }

    /// The frames the other device's store holds after `cursors`, read over
    /// the link's control stream for a reader of this device's links that
    /// fell behind them.
    async fn fetch_history(
        control: &mut Control,
        cursors: Vec<Cursor>,
    ) -> Result<Vec<NeighbourMsg>, String> {
        let fetched = fetch_store(control, cursors).await?;
        Ok(fetched.into_iter().map(|(_, message)| message).collect())
    }

    /// Answer the dialling device's cursors from this device's store, for as
    /// long as it asks: the history is in its hands once the first answer
    /// with no more left is sent, and it asks again whenever it wants more.
    ///
    /// Each ask's first round opens with this device's state, its catch-up
    /// ([`Self::catch_up`]): history, which the other device judges as such
    /// however old what it carries. A device that told this one what it holds
    /// as the link opened has had the state it lacks answered by that tell
    /// ([`Self::state_since`]), so its first ask is answered the history
    /// alone. `answered` is set once the first round is written.
    #[cfg(not(target_arch = "wasm32"))]
    async fn answer_store(
        &self,
        control: &mut Control,
        remote: [u8; 32],
        answered: &watch::Sender<bool>,
        scope: LinkScope,
        opens: bool,
        opened: &RwLock<BTreeSet<[u8; 32]>>,
        opening: &Opening,
    ) -> Result<(), String> {
        // The history this answers is decided by the other device against the
        // governance it has not been sent yet: it arrives with the catch-up,
        // and the frames asked for before it are the ones it cannot admit.
        // The answer waits for the catch-up to be written, so a device that
        // joins takes the workspace's governance in before its records.
        let mut written = self.0.catch_up_written.subscribe();
        while !*written.borrow_and_update() {
            if written.changed().await.is_err() {
                return Ok(());
            }
        }
        self.await_opening(opening).await;
        self.answer_asks(
            control,
            remote,
            Some(answered),
            scope,
            opens,
            opened,
            opening,
        )
        .await
    }

    /// Wait until the device at the link's other end has said how it opens.
    /// Its hello, which every device sends first, names its peer version; one
    /// that works this build's tell names what it holds right after it
    /// ([`Self::holds_tell`]), and its state is answered there rather than
    /// again with its first ask. A device that said nothing is answered its
    /// state with that ask, exactly as builds that know no tell are.
    #[cfg(not(target_arch = "wasm32"))]
    async fn await_opening(&self, opening: &Opening) {
        let mut protocol = opening.protocol.subscribe();
        loop {
            let version = *protocol.borrow_and_update();
            match version {
                None => {
                    if protocol.changed().await.is_err() {
                        return;
                    }
                }
                Some(version) if version < neighbour_wire::PEER_PROTOCOL_VERSION => return,
                Some(_) => break,
            }
        }
        let mut answered = opening.answered.subscribe();
        while !*answered.borrow_and_update() {
            if answered.changed().await.is_err() {
                return;
            }
        }
    }

    /// Answer each ask of the device `remote` on `control` until it asks no
    /// more: the history after its cursors with the state this device holds
    /// first, or the history of one record it opens. Each answer of a live
    /// link is told to `answered`. A link that takes records only as it opens
    /// them (`opens`) is sent the records every device is replayed and each
    /// chain's newest part, and the history of a record it opens
    /// ([`LinkFrame::Open`]), which is added to `opened`.
    #[expect(
        clippy::too_many_lines,
        reason = "an answer reads the device's ask, this device's state and the record rounds it carries, in the order the link writes them"
    )]
    #[cfg(not(target_arch = "wasm32"))]
    async fn answer_asks(
        &self,
        control: &mut Control,
        remote: [u8; 32],
        answered: Option<&watch::Sender<bool>>,
        scope: LinkScope,
        opens: bool,
        opened: &RwLock<BTreeSet<[u8; 32]>>,
        opening: &Opening,
    ) -> Result<(), String> {
        let mut opens_an_ask = true;
        // Whether this ask was answered the state: a tell answers the link's
        // first ask, and every ask after it is answered the state again, so a
        // change held there finds what it waits for.
        let mut state_sent = *opening.answered.borrow();
        // The state an ask opens with that earlier answers had not allocated.
        let mut state = std::collections::VecDeque::new();
        // How far this link's asks read each line the device was sent nothing of: its cursors
        // count only what it took, and a round of frames all held back ended in the same
        // round again at every ask, so its history never ended. Kept for this link alone.
        let mut passed: BTreeMap<crate::retained::Lineage, u64> = BTreeMap::new();
        let own = self.device();
        let reaches = self.reach_of(remote, scope.clone());
        while let Some(frame) = read_link(&mut control.recv, MAX_FRAME_BYTES).await? {
            let cursors = match frame {
                LinkFrame::Cursors(cursors) => cursors,
                LinkFrame::Open { channel, cursors } => {
                    // A record outside what the link's scope reaches is
                    // answered as one this device keeps nothing of: the
                    // device that asked is told nothing of it, and nothing of
                    // it reaches the link from then on.
                    let answer = self.openable(&scope, channel);
                    if let Some(answer) = answer {
                        let mut opened = opened.write_recover();
                        opened.insert(channel);
                        opened.insert(answer);
                    }
                    let (frames, more) = match answer {
                        Some(answer) => self.record_round(answer, &cursors, &reaches)?,
                        None => (Vec::new(), false),
                    };
                    tracing::debug!(
                        workspace = ?self.workspace().ok(),
                        record = %short(&channel),
                        frames = frames.len(),
                        more,
                        "a link's open of a record is answered"
                    );
                    write_link(&mut control.send, &LinkFrame::Frames { frames, more }).await?;
                    continue;
                }
                _ => return Err("the device asked for something else than retained frames".into()),
            };
            if let Some(store) = &self.0.store {
                // What the device asks from is what it holds: the store keeps
                // what it still lacks when it compacts.
                store
                    .holds(self.workspace()?, remote, &cursors)
                    .map_err(|error| error.to_string())?;
            }
            // The records a device that opens them is replayed, read once per
            // answer: a chain's newest part is what this device holds now, and
            // the link follows each chain it is replayed from then on.
            let eager = opens.then(|| EagerRecords::of(self));
            if let Some(eager) = &eager
                && opens_an_ask
            {
                opened.write_recover().extend(eager.followed());
            }
            if opens_an_ask && !state_sent {
                // A device whose tell named the heads it holds is sent the workspace's changes
                // it lacks, not the state again: it took the state in as it joined, and a
                // workspace of hundreds of members is not merged twice on it. A device that
                // said nothing is answered the whole state, exactly as builds before the tell
                // were.
                // The store's frames follow the state, from where the device
                // asking stands.
                let told = opening.holds.lock_recover().clone().filter(|heads| {
                    !heads.is_empty()
                        && self
                            .read(|peer| heads.iter().all(|head| peer.workspace_holds_change(head)))
                });
                let answering = match &told {
                    Some(heads) => self.state_since(heads),
                    None => self.answer_state_request(false),
                };
                state.extend(
                    answering
                        .into_iter()
                        .filter(|state| reaches(&state.message))
                        .filter(|state| {
                            eager
                                .as_ref()
                                .is_none_or(|eager| eager.admits(&state.message))
                        })
                        .map(|state| (state.from, state.message)),
                );
            }
            // An answer carries a round's worth of bytes: the state holds a
            // checkpoint of every record, and in one answer a workspace's
            // records outgrew what a link takes in one frame, which ended the
            // link at every try. The state goes first, a round at a time, in
            // its order (its governance before the records it admits); the
            // store's frames follow once it is all sent.
            let with_state = !state.is_empty();
            if with_state {
                opening.answered.send_replace(true);
            }
            let mut frames = Vec::new();
            let mut bytes = 0_u64;
            while let Some((_, message)) = state.front() {
                let size = postcard::to_allocvec(message).map_or(u64::MAX, |bytes| {
                    u64::try_from(bytes.len()).unwrap_or(u64::MAX)
                });
                if !frames.is_empty() && bytes.saturating_add(size) > Budget::default().max_bytes {
                    break;
                }
                bytes = bytes.saturating_add(size);
                frames.extend(state.pop_front());
            }
            let more = if state.is_empty() {
                let mut from: BTreeMap<_, u64> = BTreeMap::new();
                for (lineage, seq) in cursors
                    .iter()
                    .map(|cursor| (cursor.lineage, cursor.after_seq))
                    .chain(passed.iter().map(|(lineage, seq)| (*lineage, *seq)))
                {
                    let at = from.entry(lineage).or_insert(seq);
                    *at = (*at).max(seq);
                }
                let from: Vec<Cursor> = from
                    .into_iter()
                    .map(|(lineage, after_seq)| Cursor { lineage, after_seq })
                    .collect();
                let (kept, more) = self.replayed(&from)?;
                let mut sent = BTreeSet::new();
                for message in kept {
                    let lineage = Frame::of(&message)
                        .ok()
                        .map(|frame| (frame.lineage, frame.seq));
                    if reaches(&message)
                        && eager.as_ref().is_none_or(|eager| eager.admits(&message))
                    {
                        sent.extend(lineage.map(|(lineage, _)| lineage));
                        // A frame the store keeps names its own author; one
                        // that does not is this device's.
                        frames.push((author_of(&message).unwrap_or(own), message));
                    } else if let Some((lineage, seq)) = lineage {
                        let at = passed.entry(lineage).or_insert(seq);
                        *at = (*at).max(seq);
                    }
                }
                passed.retain(|lineage, _| !sent.contains(lineage));
                more
            } else {
                true
            };
            tracing::debug!(
                workspace = ?self.workspace().ok(),
                frames = frames.len(),
                more,
                with_state,
                "a link's ask for history is answered"
            );
            write_link(&mut control.send, &LinkFrame::Frames { frames, more }).await?;
            opens_an_ask = !more;
            if opens_an_ask {
                state_sent = false;
            }
            if let Some(answered) = answered {
                answered.send_replace(true);
                if !more {
                    self.0.caught_up.send_replace(true);
                }
            }
        }
        Ok(())
    }

    /// One round of the frames of `channel` this device's store keeps after
    /// `cursors`, each with its author, and whether more are left: what a
    /// device that opens the record is sent.
    #[cfg(not(target_arch = "wasm32"))]
    fn record_round(
        &self,
        channel: [u8; 32],
        cursors: &[Cursor],
        reaches: &impl Fn(&NeighbourMsg) -> bool,
    ) -> Result<Round, String> {
        let Some(store) = &self.0.store else {
            return Ok((Vec::new(), false));
        };
        let replay = store
            .replay_record(self.workspace()?, channel, cursors, Budget::default())
            .map_err(|error| error.to_string())?;
        // The store kept no checkpoint the cursors lead into: the record's
        // whole state goes in the frames it kept of it.
        let frames = if Self::gapped_records(cursors, &replay.frames).is_empty() {
            replay.frames
        } else {
            self.record_state(channel)
        };
        let own = self.device();
        let frames = frames
            .into_iter()
            .filter(|message| reaches(message))
            .map(|message| (author_of(&message).unwrap_or(own), message))
            .collect();
        Ok((frames, replay.more))
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// The channel a record `channel` is opened as, for a link whose scope is
    /// `scope`: the record itself, or the newest part of the chain whose head
    /// it named. `None` for a record outside the scope, which the link is
    /// answered nothing of.
    fn openable(&self, scope: &LinkScope, channel: [u8; 32]) -> Option<[u8; 32]> {
        if !scope.reaches(&channel) {
            return None;
        }
        Some(self.newest_part(channel).unwrap_or(channel))
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// The channel of the newest part of the chain whose head `head` names,
    /// when this device holds a part of it: a chain's head names whichever
    /// part is its newest, and holds nothing of its own.
    fn newest_part(&self, head: [u8; 32]) -> Option<[u8; 32]> {
        let mut newest: Option<(u64, [u8; 32])> = None;
        for (app, record) in self.listing() {
            let neighbour_wire::DocumentSync::Part { base, index } =
                neighbour_wire::document_sync(&record)
            else {
                continue;
            };
            if neighbour_wire::app_document_group(&app, &neighbour_wire::chain_head(base)) != head {
                continue;
            }
            if newest.is_none_or(|(newest, _)| index > newest) {
                newest = Some((index, neighbour_wire::app_document_group(&app, &record)));
            }
        }
        newest.map(|(_, channel)| channel)
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Every record this device holds, by its app and its record id.
    fn listing(&self) -> Vec<(String, String)> {
        self.read(|peer| {
            peer.plaintext_routes()
                .into_iter()
                .chain(peer.sealed_routes())
                .collect()
        })
    }

    /// Where this device's store stands on its workspace: a cursor per
    /// author's line, at the latest frame it keeps there. What a catch-up
    /// answers with when the caller's own link already brought its store
    /// here, and no dial back is needed.
    ///
    /// # Errors
    ///
    /// This device keeps no store, or names no workspace.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn standing(&self) -> Result<Vec<Cursor>, String> {
        let store = self
            .0
            .store
            .as_ref()
            .ok_or_else(|| "this device keeps no store".to_owned())?;
        let workspace = self.workspace()?;
        Ok(standing(store, workspace))
    }

    /// What this device's replica holds, as the cursors it asks a store to
    /// continue from.
    #[must_use]
    pub fn cursors(&self) -> Vec<Cursor> {
        self.read(cursors_of)
    }

    /// Every frame of the record on `channel` this device's store keeps, in the
    /// order a device that opens the record is sent them, and `None` when this
    /// device keeps no store. Read once, whole: a record that outgrows one
    /// round's budget is read on from where the last round ended.
    ///
    /// # Errors
    ///
    /// A kept frame could not be read back.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn kept_record(&self, channel: [u8; 32]) -> Result<Option<Vec<NeighbourMsg>>, String> {
        let Some(store) = &self.0.store else {
            return Ok(None);
        };
        let workspace = self.workspace()?;
        let mut frames = Vec::new();
        let mut cursors = Vec::new();
        loop {
            let replay = store
                .replay_record(workspace, channel, &cursors, Budget::default())
                .map_err(|error| error.to_string())?;
            advance(&mut cursors, &replay.frames);
            frames.extend(replay.frames);
            if !replay.more {
                return Ok(Some(frames));
            }
        }
    }

    /// Whether `device` may read `message`, judged as this device judges each
    /// frame before its link sends it another: the record's readers name it,
    /// and the workspace's policy lets it read the record.
    pub fn reads_of(&self, device: [u8; 32]) -> impl Fn(&NeighbourMsg) -> bool + use<> {
        self.reach_of(device, LinkScope::default())
    }

    /// Whether the workspace removed `device`'s person: it reads nothing the
    /// workspace says from then on, and what it sends is no longer taken.
    fn removed(&self, device: [u8; 32]) -> bool {
        self.0.replica.lock().governance().removed_device(device)
    }

    /// What the recipient may read when each frame is sent, `scope` naming the
    /// records its device reaches when it reaches no more
    /// ([`LinkScope::reads`]).
    fn reach_of(
        &self,
        device: [u8; 32],
        scope: LinkScope,
    ) -> impl Fn(&NeighbourMsg) -> bool + use<> {
        let link = self.clone();
        move |message| {
            if scope.lists_itself && !own_row_frame(message) {
                return false;
            }
            if let Some(record) = record_of(message)
                && !scope.reaches(&record)
            {
                return false;
            }
            match message {
                // What answers a device's ask is addressed to it in the
                // handle the workspace knows it by: a piece of content goes
                // to its requester's link alone, not to every member's. The
                // ask itself reaches every other device, which may answer it.
                NeighbourMsg::DocumentContentPieces { requester, .. }
                | NeighbourMsg::DocumentContentLacks { requester, .. }
                | NeighbourMsg::DocumentContentRefused { requester, .. }
                | NeighbourMsg::DocumentContentKept { requester, .. }
                | NeighbourMsg::DocumentContentKeptMany { requester, .. } => {
                    *requester == peer_handle(&device)
                }
                NeighbourMsg::AppDocument {
                    app_id,
                    document_id,
                    readers,
                    ..
                } => {
                    let replica = link.0.replica.lock();
                    // A device the workspace names among those keeping it is
                    // sent what it keeps: the workspace's policy answers a
                    // member's access, and such a device is no member, so what
                    // a member wrote never reached the device it links to.
                    let keeping = replica
                        .governance()
                        .keeping_devices()
                        .iter()
                        .any(|hint| hint.host.device_public_key == device);
                    replica.device_reads(
                        device,
                        app_id,
                        document_id,
                        readers.as_deref(),
                        keeping || !replica.has_governance(),
                        tilo_clock::wall(),
                    )
                }
                NeighbourMsg::MlsGovernance { workspace, .. }
                | NeighbourMsg::MlsAccessRequest { workspace, .. } => {
                    match neighbour_wire::KeyScope::parse(workspace) {
                        Some(neighbour_wire::KeyScope::Document {
                            app,
                            document,
                            readers,
                            ..
                        }) => {
                            let replica = link.0.replica.lock();
                            replica.device_reads(
                                device,
                                &app,
                                &document,
                                readers.as_deref(),
                                false,
                                tilo_clock::wall(),
                            )
                        }
                        // The workspace's own channels are the keys of every record: a
                        // device confined to some records is sent none of their groups.
                        _ => scope.reads.is_none(),
                    }
                }
                _ => true,
            }
        }
    }

    /// Answer a device that takes this device's store over `transport`
    /// ([`Self::take_store`]) with what the store keeps that it may read,
    /// and nothing live. A device the workspace names among those keeping
    /// it is let take it ([`certified`]), dialling on the service key its
    /// signed address binds to it.
    #[cfg(not(target_arch = "wasm32"))]
    async fn give_store(
        &self,
        transport: &dyn Transport,
        mut control: Control,
        scope: LinkScope,
    ) -> Result<(), String> {
        let remote = self.device_at(transport.remote());
        if let Err(reason) = self.admits(remote, true) {
            return Err(refuse(transport, &self.refusal_to(remote, reason)));
        }
        write_link(&mut control.send, &LinkFrame::Ready).await?;
        let opened = RwLock::new(BTreeSet::new());
        self.answer_asks(
            &mut control,
            remote,
            None,
            scope,
            false,
            &opened,
            // A device taking this one's store names no tell: its first ask
            // is answered the whole state.
            &Opening::new(false),
        )
        .await
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// The device whose link dials this one from the endpoint `endpoint`: a
    /// device the workspace names among those keeping it may answer on a
    /// service key of its own, which its signed address binds to it; any
    /// other dials on its own key.
    fn device_at(&self, endpoint: [u8; 32]) -> [u8; 32] {
        self.0
            .replica
            .lock()
            .governance()
            .keeping_devices()
            .into_iter()
            .find(|address| address.service_public_key == endpoint)
            .map_or(endpoint, |address| address.host.device_public_key)
    }

    /// Whether `device` may sync with this replica: a certified device of
    /// its roster, or, when it only takes this device's store (`keeping`), of
    /// those the workspace names as keeping it ([`certified`]); unrevoked and
    /// unexpired, of a person the workspace has not removed.
    fn admits(&self, device: [u8; 32], keeping: bool) -> Result<(), String> {
        if self.removed(device) {
            return Err(REMOVED.into());
        }
        let replica = self.0.replica.lock();
        let certificate = if keeping {
            certified(&replica, device)
        } else {
            replica
                .certificates()
                .into_iter()
                .find(|certificate| certificate.device_public_key == device)
        };
        // A revocation reaches the keys its own root certified: another
        // person's entry naming this key refuses nothing of its device's.
        let revoked = certificate.as_ref().is_some_and(|certificate| {
            replica.revocations().iter().any(|entry| {
                (entry.user_public_key, entry.revoked_device_public_key)
                    == (certificate.user_public_key, device)
            })
        });
        drop(replica);
        let certificate = certificate.ok_or("the device is not in the workspace roster")?;
        if revoked {
            return Err("the device is revoked".into());
        }
        let now = now_ns();
        if certificate
            .expires_at_ns
            .is_some_and(|expiry| expiry <= now)
        {
            return Err("the device's certificate expired".into());
        }
        Ok(())
    }

    /// Whether the workspace names `device` among its holders: a device that
    /// keeps the workspace links to it without being one of its members.
    fn names_holder(&self, device: [u8; 32]) -> bool {
        self.0
            .replica
            .lock()
            .governance()
            .keeping_devices()
            .iter()
            .any(|hint| hint.host.device_public_key == device)
    }

    /// Why this device turned `device` away, `reason` being what
    /// [`Self::admits`] said: a device that was retired is told so with the
    /// root-signed entry that says it, which it keeps as an announced
    /// revocation, so a server that was away learns to let go rather than only
    /// that it is not admitted. A device lost, stolen or compromised is told
    /// only that it was removed: the entry says why, and the reason is the
    /// person's.
    fn refusal_to(&self, device: [u8; 32], reason: String) -> Refusal {
        self.revocation_of(device).map_or_else(
            || Refusal::NotAMember(reason),
            |entry| Refusal::Revoked(Box::new(entry)),
        )
    }

    /// The root-signed entry that retires `device`, as the replica carries it:
    /// the entry `device`'s roster certificate's root signed with
    /// [`RevocationReason::Retired`] ([`Self::admits`]). `None` when the replica
    /// carries none for it, or carries one for another reason
    /// ([`Self::refusal_to`]).
    fn revocation_of(&self, device: [u8; 32]) -> Option<tilo_user_identity::RevocationEntry> {
        let (certificates, revocations) = {
            let replica = self.0.replica.lock();
            (replica.certificates(), replica.revocations())
        };
        let certificate = certificates
            .into_iter()
            .find(|certificate| certificate.device_public_key == device)?;
        // A device retired and later reported stolen is told nothing: what is reported of it
        // decides, never the first entry found ([`tilo_user_identity::RevocationList::retired`]).
        let mut held = tilo_user_identity::RevocationList::new();
        for entry in revocations.into_iter().filter(|entry| {
            (entry.user_public_key, entry.revoked_device_public_key)
                == (certificate.user_public_key, device)
        }) {
            if let Err(error) = held.insert(entry) {
                tracing::warn!(%error, "a revocation the replica carries does not verify");
            }
        }
        held.retired(&certificate.user_public_key, &device).cloned()
    }

    /// Whether `device` may send `workspace`'s frames to this device: a
    /// certified device of its roster, in its member list, unrevoked and
    /// unexpired ([`Self::admits`]). What a session's author is checked
    /// against, at the one point a link's other end is.
    ///
    /// # Errors
    ///
    /// Why the device may not: it is not in the roster, is revoked, expired,
    /// or of a person the workspace removed.
    pub fn admits_author(&self, device: [u8; 32]) -> Result<(), String> {
        self.admits(device, false)
    }

    /// What the other device may lack: this device's certificate and the
    /// revocations its person signed, then, from a holder of the workspace of
    /// its owning person, the governance and, with `history`, every write its
    /// store keeps, as its author signed it. No device signs anything for a
    /// catch-up: a checkpoint it signed would take a number of its key's own
    /// sequence, which the same key may be writing elsewhere.
    fn catch_up(&self, history: bool) -> Result<Vec<Authored>, String> {
        let device = self.device();
        let hello = self.hello()?;
        let bootstraps = {
            let replica = self.0.replica.lock();
            // Only a device that keeps the workspace sends its governance and history: a member
            // device's link is to a keeping device, which has every write the member made.
            let keeping = replica.governance().keeping_devices();
            let keeps_or_unplaced = keeping.is_empty()
                || keeping
                    .iter()
                    .any(|address| address.host.device_public_key == device);
            self.0.admission.is_none()
                && replica.has_governance()
                && replica.signed_by_administrator(&device)
                && keeps_or_unplaced
        };
        let mut messages = vec![hello];
        if bootstraps {
            let authored = |message: NeighbourMsg| Authored {
                from: author_of(&message).unwrap_or(device),
                message,
                published: false,
            };
            messages.push(authored(self.0.replica.lock().workspace_message()));
            // A page keeps no store of its own to send history from.
            #[cfg(not(target_arch = "wasm32"))]
            if history {
                messages.extend(self.kept()?.into_iter().map(authored));
            }
            #[cfg(target_arch = "wasm32")]
            let _ = history;
        }
        Ok(messages)
    }

    /// This device's hello: its certificate and the revocations its person
    /// signed, which every link sends first and no change can carry.
    ///
    /// # Errors
    ///
    /// This device is not in the workspace's roster.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the device's state is read once for the certificate and the revocations it carries, and the guard is gone before the hello is built"
    )]
    fn hello(&self) -> Result<Authored, String> {
        let device = self.device();
        let (cert, revocations) = {
            let replica = self.0.replica.lock();
            // A holder of the workspace is no member, and is named by the
            // address it signed among those keeping it: the same name a member
            // device is in the roster by ([`certified`]). A device placed to
            // serve one record without a roster row comes with the certificate
            // its host placed it with.
            let cert = certified(&replica, device)
                .or_else(|| self.0.placed.clone())
                .ok_or("this device is not in the workspace roster")?;
            let revocations = replica
                .revocations()
                .into_iter()
                .filter(|entry| entry.user_public_key == cert.user_public_key)
                .collect();
            (cert, revocations)
        };
        Ok(Authored {
            from: device,
            message: NeighbourMsg::IdentityHello {
                protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
                cert: Box::new(cert),
                revocations,
            },
            published: false,
        })
    }

    /// What this device holds of the workspace's own history, said to the
    /// device it dials as the link opens: the workspace document's heads,
    /// which the engine already keeps ([`StatePeer::workspace_heads`]).
    /// A device that holds nothing names none, and is sent every change.
    ///
    /// The heads travel in [`NeighbourMsg::SyncReq`]'s `since`, which a device
    /// that does not know the tell ignores as it always did.
    fn holds_tell(&self) -> Authored {
        let heads: Vec<[u8; 32]> = self.read(|peer| {
            peer.workspace_heads()
                .unwrap_or_default()
                .into_iter()
                .map(|head| head.0)
                .collect()
        });
        Authored {
            from: self.device(),
            message: NeighbourMsg::SyncReq {
                since: postcard::to_allocvec(&heads).unwrap_or_default(),
                workspace: self.0.replica.workspace(),
                invite_id: None,
                nonce: now_ns(),
            },
            published: true,
        }
    }

    /// The heads a [`Self::holds_tell`] names, when `since` is one: what that
    /// device already holds of the workspace's own history. `None` for a
    /// device that said nothing, and for a `SyncReq` that asks for the state.
    fn told(since: &[u8]) -> Option<Vec<automerge::ChangeHash>> {
        if since.is_empty() {
            return None;
        }
        let heads: Vec<[u8; 32]> = postcard::from_bytes(since).ok()?;
        Some(heads.into_iter().map(automerge::ChangeHash).collect())
    }

    /// The state a tell asks for: this device's hello, then the workspace's
    /// changes the device that told lacks. Heads this device's change graph
    /// cannot place — another epoch's, or a history compacted past them —
    /// answer every change, so the device is never left behind: that decision
    /// is the change graph's, in the one place changes are read from a version
    /// ([`StatePeer::workspace_changes_since`]).
    fn state_since(&self, heads: &[automerge::ChangeHash]) -> Vec<Authored> {
        let mut messages = Vec::new();
        if let Ok(hello) = self.hello() {
            messages.push(hello);
        }
        let changes = self.read(|peer| peer.workspace_changes_since(heads));
        if !changes.is_empty() {
            messages.push(Authored {
                from: self.device(),
                message: NeighbourMsg::SyncResp {
                    changes,
                    workspace: self.0.replica.workspace(),
                },
                published: false,
            });
        }
        messages
    }

    /// Admit every frame the other device sends until its stream ends. A
    /// frame the replica refuses is that message's verdict, not the link's: the link
    /// stays up for the frames after it, and the device files what it refused
    /// as its own verdict in the workspace document, so the write's author
    /// reads why it is not here.
    ///
    /// A frame that leaves something waiting for history asks `remote` for
    /// its state, and `remote`'s ask for this device's is answered, each on
    /// `link`, this link alone: no other device sent the frame, or asked.
    ///
    /// An app write waits until `history` says the link's retained history is
    /// in hand: written after that history, it applies after it. The stream
    /// is read meanwhile, so the other device's writes never stall.
    async fn receive_all(
        &self,
        transport: &dyn Transport,
        remote: [u8; 32],
        link: &tokio::sync::mpsc::UnboundedSender<OnlyHere>,
        history: watch::Receiver<bool>,
        answering: Answering<'_>,
        admit: LinkAdmit,
        opening: Opening,
    ) -> Result<(), String> {
        let (frames_stream, frames_accepted) = tokio::sync::oneshot::channel();
        let (answers_stream, answers_accepted) = tokio::sync::oneshot::channel();
        let (content_stream, content_accepted) = tokio::sync::oneshot::channel();
        let sorting = Box::pin(sort_streams(
            transport,
            [frames_stream, answers_stream, content_stream],
            self.0.traffic.clone(),
        ));
        // Frames are taken off the stream as they are admitted; only the
        // app writes held for the history pile up while it is read.
        let (read, frames) = tokio::sync::mpsc::channel(1);
        let reading = async move {
            let Ok(mut recv) = frames_accepted.await else {
                return std::future::pending().await;
            };
            while let Some(authored) = read_authored(&mut recv).await? {
                if read.send(authored).await.is_err() {
                    break;
                }
            }
            Ok::<(), String>(())
        };
        let admitting = self.admit_in_order(
            remote,
            link,
            answering.sender,
            frames,
            history,
            &admit,
            &opening,
        );
        let received = async {
            tokio::try_join!(reading, async {
                admitting.await;
                Ok(())
            })
            .map(|_| ())
        };
        // Content and the other device's answers travel on streams of their own, and are taken by
        // tasks of their own: a content frame read, hashed and gathered on this link's task would
        // hold the workspace's records back behind it, bulk behind a frame's worth of a move.
        // A page's streams are its runtime's alone to take, so they share its link's task.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut content_taker = {
                let link = self.clone();
                let admit = admit.clone();
                tokio::spawn(
                    async move { link.receive_content(content_accepted, remote, &admit).await },
                )
            };
            let mut answers_taker = {
                let link = self.clone();
                tokio::spawn(async move { link.take_answers(answers_accepted).await })
            };
            let ended = tokio::select! {
                result = received => result,
                result = &mut answers_taker => joined(result),
                result = &mut content_taker => joined(result),
                result = sorting => result,
            };
            // The link ended: nothing of its other streams is taken any more.
            content_taker.abort();
            answers_taker.abort();
            ended
        }
        #[cfg(target_arch = "wasm32")]
        {
            tokio::select! {
                result = received => result,
                result = Box::pin(self.take_answers(answers_accepted)) => result,
                result = Box::pin(self.receive_content(content_accepted, remote, &admit)) => result,
                result = sorting => result,
            }
        }
    }

    /// Take the content frames the device at the link's other end sends on
    /// its content stream, each as [`Self::take_content`] does, one at a time:
    /// a reader with no room holds the stream, and so its sender, back.
    async fn receive_content(
        &self,
        stream: tokio::sync::oneshot::Receiver<StreamRecv>,
        remote: [u8; 32],
        admit: &LinkAdmit,
    ) -> Result<(), String> {
        let Ok(mut recv) = stream.await else {
            return std::future::pending().await;
        };
        while let Some(authored) = read_authored(&mut recv).await? {
            self.take_content(remote, admit, authored)
                .instrument(tracing::trace_span!("link.take_content"))
                .await;
        }
        std::future::pending().await
    }

    /// Take in `authored`, a content frame `remote` sent: refused unless the
    /// link's device may send it ([`LinkAdmit::permits`]) and its author is a
    /// device of the workspace, as every frame a link brings is. The
    /// workspace's host carries it on to the links it goes to
    /// ([`Self::content_targets`]); the readers here take an ask, and an
    /// answer to this device's own.
    async fn take_content(&self, remote: [u8; 32], admit: &LinkAdmit, mut authored: Authored) {
        let refused = if !content_frame(&authored.message) {
            Some("a link's content stream carried another frame".to_owned())
        } else if !admit.permits(remote, &authored, || self.keeps_workspace(remote)) {
            Some("the link's device may not send it".to_owned())
        } else {
            // A server keeping the workspace asks for the content it lacks as one of those the
            // workspace names to keep it, in no member's roster row.
            self.admits(authored.from, true).err()
        };
        if let Some(reason) = refused {
            tracing::warn!(
                workspace = ?self.workspace().ok(),
                remote = %short(&remote),
                from = %short(&authored.from),
                kind = authored.message.kind(),
                %reason,
                "a link sent a content frame that is refused"
            );
            return;
        }
        // A release is the hosts' own to take: a host carries it to no one.
        if self.fans_out()
            && !matches!(
                &authored.message,
                NeighbourMsg::DocumentContentReleased { .. }
            )
        {
            let carried = Authored {
                published: false,
                ..authored
            };
            // The readers here take the frame too, so a link it goes on takes a copy: none is
            // made for a frame that goes nowhere, as content pushed to its host does.
            let targets = self.content_targets(&carried, Some(remote));
            if targets.is_empty() {
                // An ask no other link can carry yet waits for one that can
                // ([`Self::flush_content`]): a workspace's devices link at their own pace, and
                // the device that keeps what the ask names may link after it.
                if held_until_linked(&carried.message) {
                    self.hold_content(carried.clone(), Some(remote));
                }
            } else {
                queue_content(targets, carried.clone()).await;
            }
            authored = carried;
        }
        // Every reader here takes what it asked for and passes over the rest: a
        // host's server asks under a key of its own, so whether an answer is
        // this device's is the reader's to say, not the link's key.
        self.tell_content(Heard {
            author: authored.from,
            message: authored.message,
            landed: false,
            retained: false,
            report: Err(crate::AdmissionError::malformed(NOT_WORKSPACE_STATE)),
            fresh: true,
        })
        .await;
    }

    /// Take what the device at the link's other end answers of this device's
    /// writes, on the stream it opens for them (`stream`, once
    /// [`sort_streams`] has it), and keep each at this device's store
    /// ([`crate::reach`]). A device that answers nothing opens no such stream,
    /// and this waits for the link to end.
    async fn take_answers(
        &self,
        stream: tokio::sync::oneshot::Receiver<StreamRecv>,
    ) -> Result<(), String> {
        let Ok(mut recv) = stream.await else {
            return std::future::pending().await;
        };
        while let Some(bytes) = crate::frames::read_frame(&mut recv, MAX_FRAME_BYTES).await? {
            let answered: Answered =
                postcard::from_bytes(&bytes).map_err(|error| error.to_string())?;
            #[cfg(feature = "test-support")]
            if self
                .0
                .lost_answers
                .fetch_update(
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                    |lost| lost.checked_sub(1),
                )
                .is_ok()
            {
                tracing::debug!("a test loses an answer this link brought");
                continue;
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let (Some(store), Ok(workspace)) = (&self.0.store, self.workspace()) {
                store.answered_own_write(workspace, answered.write, &answered.kept);
            }
            let _ = self.0.answered.send(answered);
        }
        std::future::pending().await
    }

    /// Take in `frames`, the other device's live frames in the order it sent
    /// them, holding its app writes back until `history` is in hand.
    async fn admit_in_order(
        &self,
        remote: [u8; 32],
        link: &tokio::sync::mpsc::UnboundedSender<OnlyHere>,
        answering: Option<&tokio::sync::mpsc::UnboundedSender<Answered>>,
        mut frames: tokio::sync::mpsc::Receiver<Authored>,
        mut history: watch::Receiver<bool>,
        admit: &LinkAdmit,
        opening: &Opening,
    ) {
        let mut waiting = Vec::new();
        loop {
            let next = tokio::select! {
                biased;
                Ok(_) = history.wait_for(|in_hand| *in_hand), if !waiting.is_empty() => None,
                next = frames.recv() => match next {
                    Some(authored) => Some(authored),
                    None => return,
                },
            };
            let in_hand = *history.borrow();
            if in_hand {
                for authored in std::mem::take(&mut waiting) {
                    self.receive_live_counted(remote, link, answering, authored, admit, opening)
                        .await;
                }
            }
            let Some(authored) = next else {
                continue;
            };
            if !in_hand && matches!(authored.message, NeighbourMsg::AppDocument { .. }) {
                waiting.push(authored);
                continue;
            }
            self.receive_live_counted(remote, link, answering, authored, admit, opening)
                .await;
        }
    }

    /// [`Self::receive_live`], with the frame noted as being admitted while it is
    /// ([`Self::let_live_through`]).
    #[tracing::instrument(level = "trace", name = "link.receive_live", skip_all)]
    async fn receive_live_counted(
        &self,
        remote: [u8; 32],
        link: &tokio::sync::mpsc::UnboundedSender<OnlyHere>,
        answering: Option<&tokio::sync::mpsc::UnboundedSender<Answered>>,
        authored: Authored,
        admit: &LinkAdmit,
        opening: &Opening,
    ) {
        self.0
            .live_waiting
            .send_modify(|waiting| *waiting = waiting.saturating_add(1));
        // Counted while it runs, and let go of even when the link ends with it.
        let _admitting = LiveAdmission(&self.0.live_waiting);
        self.receive_live(remote, link, answering, authored, admit, opening)
            .await;
    }

    /// Wait until no frame a link brought live is being admitted: the history is taken in one
    /// frame after another, and goes aside for a key or a governance frame before the next.
    async fn let_live_through(&self) {
        let mut waiting = self.0.live_waiting.subscribe();
        while *waiting.borrow_and_update() > 0 && waiting.changed().await.is_ok() {}
    }

    /// Whether `authored`, a frame `remote` sent live on its link, is decided as history: a
    /// member's own record write to the workspace this device hosts. A member keeps its writes
    /// held while its host is away, or while ownership's head is full, and sends them when it
    /// can: how long one waited says nothing of it. A server host decides a member's writes the
    /// same way, whatever carried them ([`TransportOrigin::RetainedServerDelta`]).
    ///
    /// What stands in for the live window is what a server host relies on too: the write's own
    /// signature by its author, its author's sequence on the record (a write replayed or
    /// numbered below one already taken is never taken again), and its author's access in the
    /// workspace's current governance (the role it holds now, not the one it held when it
    /// wrote, and no revoked device), decided as of the write's own time for what is timed. The
    /// link's other end is besides the device the link authenticated, and is still a device
    /// of the roster, unrevoked, unexpired and of a person not removed ([`Self::admits`]), as
    /// a server's session proves of the member it carries. A write that founds a record this
    /// device does not hold yet is history only from a device that may edit the record now, as
    /// a server host founds a record only for one. Any other frame, and every frame a device
    /// that does not host the workspace takes in, is judged live.
    fn member_history(&self, remote: [u8; 32], authored: &Authored) -> bool {
        let NeighbourMsg::AppDocument {
            app_id,
            document_id,
            envelope,
            ..
        } = &authored.message
        else {
            return false;
        };
        if authored.from != remote
            || envelope.author.as_bytes() != &remote
            || !self.fans_out()
            || self.admits(remote, false).is_err()
        {
            return false;
        }
        let now = tilo_clock::wall();
        let replica = self.0.replica.lock();
        replica.holds_document(app_id, document_id)
            || replica.permissions(remote, now).is_ok_and(|member| {
                let node = collab_types::validator::document_node(
                    &member.policy.workspace,
                    app_id,
                    document_id,
                );
                let cx = tilo_action_policy::Context::at_time(now);
                member.answer(&node, tilo_action_types::ActionKind::Undoable, &cx)
                    == tilo_action_policy::Answer::Allow
            })
    }

    /// A page keeps no store, so nothing it takes in from another device's
    /// history is kept durably here, and none of it is answered as kept.
    #[cfg(target_arch = "wasm32")]
    #[expect(
        clippy::unused_self,
        reason = "the device build answers what its store keeps; a page has none"
    )]
    fn answer_kept(
        &self,
        _: Option<&tokio::sync::mpsc::UnboundedSender<Answered>>,
        _: [u8; 32],
        _: &NeighbourMsg,
    ) {
    }

    /// Answer `message`, the link's device's own write this one took in from
    /// the other device's history, as a live write of its is answered: its
    /// frame's hash and sequence, kept durably here.
    #[cfg(not(target_arch = "wasm32"))]
    fn answer_kept(
        &self,
        answering: Option<&tokio::sync::mpsc::UnboundedSender<Answered>>,
        remote: [u8; 32],
        message: &NeighbourMsg,
    ) {
        let (Some(answering), Some(store)) = (answering, &self.0.store) else {
            return;
        };
        let NeighbourMsg::AppDocument { envelope, .. } = message else {
            return;
        };
        let (Ok(workspace), Ok(frame)) = (self.workspace(), Frame::of(message)) else {
            return;
        };
        if envelope.author.as_bytes() != &remote
            || !store.holds_frame(workspace, &frame).unwrap_or(false)
        {
            return;
        }
        let write = postcard::to_allocvec(message)
            .ok()
            .map(|bytes| *blake3::hash(&bytes).as_bytes());
        if let Some(write) = write {
            let _ = answering.send(Answered {
                write,
                seq: envelope.seq,
                kept: Kept::Durable,
            });
        }
    }

    /// Take in one frame the other device sent live on the link.
    /// Admit `message`, `author`'s signed frame, exactly as a frame a link
    /// brings is admitted: judged as a member's own write is, by its signature,
    /// its author's sequence on its record and the author's access in the
    /// workspace now ([`Self::member_history`]), kept at this device's store and
    /// taken into the workspace's replica. Whether the write's author is a
    /// device that may send here at all is [`Self::admits_author`], checked
    /// before this is called, as a link's other end is.
    ///
    /// Returns whether the frame waits for history this device lacks, and
    /// whether the workspace kept it.
    pub async fn admit_one(&self, author: [u8; 32], message: NeighbourMsg) -> (bool, Option<Kept>) {
        let history = self.member_history(
            author,
            &Authored {
                from: author,
                message: message.clone(),
                published: false,
            },
        );
        self.admit_kept(author, message, false, history).await
    }

    async fn receive_live(
        &self,
        remote: [u8; 32],
        link: &tokio::sync::mpsc::UnboundedSender<OnlyHere>,
        answering: Option<&tokio::sync::mpsc::UnboundedSender<Answered>>,
        authored: Authored,
        admit: &LinkAdmit,
        opening: &Opening,
    ) {
        // What a link from a device that does not keep the workspace carries:
        // its own frames, and none but those a device that opens the records
        // it reads takes. A frame it may not send is that frame's refusal,
        // never the link's, as a frame the workspace refuses is.
        if !admit.permits(remote, &authored, || self.keeps_workspace(remote)) {
            tracing::warn!(
                workspace = ?self.workspace().ok(),
                remote = %short(&remote),
                from = %short(&authored.from),
                kind = authored.message.kind(),
                "a link sent a frame its device may not send; it is refused"
            );
            return;
        }
        // The version the other device's hello names, and what its tell says
        // it holds: the link answers only what that device lacks.
        if let NeighbourMsg::IdentityHello { protocol, .. } = &authored.message
            && authored.from == remote
        {
            opening.protocol.send_replace(Some(*protocol));
        }
        if matches!(authored.message, NeighbourMsg::WorkspaceApps { .. }) {
            self.read_host_apps(remote, &authored, opening);
            return;
        }
        // An ask another device made reached this one only because a
        // host forwarded it, and is not this device's to answer.
        if let NeighbourMsg::SyncReq { since, .. } = &authored.message {
            if authored.from == remote {
                if let Some(heads) = Self::told(since) {
                    *opening.holds.lock_recover() = Some(heads);
                }
                let _ = link.send(OnlyHere::Answer);
            }
            return;
        }
        // The other device's own write is answered, named as its ownership names it.
        let write = match &authored.message {
            NeighbourMsg::AppDocument { envelope, .. } if authored.from == remote => {
                postcard::to_allocvec(&authored.message)
                    .ok()
                    .map(|bytes| (*blake3::hash(&bytes).as_bytes(), envelope.seq))
            }
            _ => None,
        };
        let (lacks_history, kept) = self.admit_one(authored.from, authored.message).await;
        if lacks_history {
            let _ = link.send(OnlyHere::Ask);
        }
        if let (Some(answering), Some((write, seq)), Some(kept)) = (answering, write, kept) {
            let _ = answering.send(Answered { write, seq, kept });
        }
    }

    /// Take `message` in as `claimed`'s frame, admitted into this device's
    /// workspace, kept at its store and handed to its engine. What the frame
    /// itself signs names its author over what the link says.
    ///
    /// Returns whether the frame left something waiting for history this
    /// device does not hold ([`crate::ReceiveOutcome::lacks_history`]): the
    /// device that sent it is asked for its state. What the workspace
    /// refuses of a frame is that frame's verdict, never the link's.
    async fn admit(&self, claimed: [u8; 32], message: NeighbourMsg, retained: bool) -> bool {
        self.admit_kept(claimed, message, retained, false).await.0
    }

    /// [`Self::admit`], answering besides whether the workspace keeps the frame, where that
    /// is settled: it took it in, or refused it for good. A frame that waits for history, or was
    /// refused for now, is answered nothing yet. A live frame that is `history` is judged as
    /// history all the same ([`Self::member_history`]).
    #[tracing::instrument(level = "trace", name = "link.admit", skip_all)]
    async fn admit_kept(
        &self,
        claimed: [u8; 32],
        message: NeighbourMsg,
        retained: bool,
        history: bool,
    ) -> (bool, Option<Kept>) {
        let author = author_of(&message).unwrap_or(claimed);
        if carried_governance(&message) {
            if self.fans_out() && !retained {
                self.answer_request(&message);
            }
            self.carry_governance(author, message, retained);
            return (false, None);
        }
        let heard = self.judge(author, message, retained, history).await;
        // A host keeps the workspace's own changes a device sends it, as it
        // keeps the channel governance: a device that links to it later is
        // replayed them from its store. Only a change the workspace took in —
        // now, or once what it waits for arrives — is history: one it refused
        // is served to nobody, since every device it reached would refuse it
        // too.
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(&heard.message, NeighbourMsg::SyncResp { .. }) && heard.report.is_ok() {
            self.keep_permissions(&Authored {
                from: author,
                message: heard.message.clone(),
                published: false,
            });
        }
        self.settle(heard)
    }

    /// Admit `frames`, history the other device holds, each with its author,
    /// in order: [`Self::admit`] for each of them, except that this device's
    /// owner takes in each batch of them between two carried governance frames
    /// together and commits the workspace once for the batch, not once for each
    /// frame. A device's first sync is its workspace's whole history, and a
    /// commit per frame rewrote what the device held for every one of them.
    ///
    /// Returns whether any frame left something waiting for history this
    /// device does not hold.
    async fn admit_history(&self, frames: Vec<([u8; 32], NeighbourMsg)>) -> bool {
        let Some(admission) = &self.0.admission else {
            let mut lacks_history = false;
            for (author, message) in frames {
                // A frame a link brought live goes before the next one of the history.
                self.let_live_through().await;
                lacks_history |= self.admit(author, message, true).await;
            }
            return lacks_history;
        };
        let mut lacks_history = false;
        let mut batch = Vec::with_capacity(frames.len());
        for (claimed, message) in frames {
            let author = author_of(&message).unwrap_or(claimed);
            if carried_governance(&message) {
                lacks_history |= self
                    .admit_batch(admission, std::mem::take(&mut batch))
                    .await;
                self.carry_governance(author, message, true);
                continue;
            }
            batch.push((author, message));
        }
        lacks_history | self.admit_batch(admission, batch).await
    }

    /// Take `batch`, frames of retained history with their authors, into this
    /// device's owner in one commit, keep its verdicts on them, and settle each
    /// as [`Self::admit`] does. Whether any of them waits for history.
    async fn admit_batch(
        &self,
        admission: &Admission,
        batch: Vec<([u8; 32], NeighbourMsg)>,
    ) -> bool {
        if batch.is_empty() {
            return false;
        }
        let now = tilo_clock::wall();
        let inputs = batch
            .iter()
            .map(|(author, message)| {
                (
                    TransportOrigin::RetainedServerDelta(*author),
                    message.clone(),
                )
            })
            .collect();
        let reports = match admission
            .owner
            .receive_batch(admission.workspace, inputs, now)
        {
            Ok(reports) => reports,
            // The commit failed: so did every frame of it, as one frame's
            // failed commit fails that frame. This device failed to keep them,
            // which is no verdict on what their writers wrote.
            Err(error) => batch
                .iter()
                .map(|_| Err(crate::AdmissionError::Device(error.clone())))
                .collect(),
        };
        let verdicts: Vec<_> = batch
            .iter()
            .map(|(_, message)| message)
            .zip(&reports)
            .filter(|(_, report)| !report.as_ref().is_err_and(arrived_late))
            .collect();
        if !verdicts.is_empty() {
            self.keep_verdicts(admission, &verdicts, now).await;
        }
        drop(verdicts);
        let mut lacks_history = false;
        for ((author, message), report) in batch.into_iter().zip(reports) {
            lacks_history |= self.settle(heard_of(author, message, report, true)).0;
        }
        lacks_history
    }

    /// What `heard`, a frame this device's workspace decided, settles: it is
    /// kept at this device's store, carried on to the workspace's other
    /// devices where this one is their host, and handed to its engine.
    /// Whether it waits for history, and whether the workspace keeps it.
    fn settle(&self, mut heard: Heard) -> (bool, Option<Kept>) {
        let retained = heard.retained;
        let lacks_history = heard
            .report
            .as_ref()
            .is_ok_and(|report| report.lacks_history);
        #[cfg(not(target_arch = "wasm32"))]
        {
            heard.fresh = match self.keep(&heard.message, true) {
                Ok(fresh) => fresh,
                Err(error) => {
                    tracing::warn!(%error, "a link's frame was not kept at the store");
                    return (true, None);
                }
            };
        }
        #[cfg(target_arch = "wasm32")]
        {
            heard.fresh = true;
        }
        // The store keeps no change of the workspace's own document, and no
        // device's hello, to say it was here before: one that changed nothing
        // here, and waits for nothing, was carried on when it first came.
        // Carried on again, two devices that each host the workspace on their
        // links send it back and forth for as long as both are up, until their
        // links fall behind and drop what else they carry.
        if matches!(
            heard.message,
            NeighbourMsg::SyncResp { .. } | NeighbourMsg::IdentityHello { .. }
        ) && !lacks_history
        {
            heard.fresh &= heard.landed;
        }
        let kept = match &heard.report {
            Ok(report) if !report.lacks_history => Some(Kept::Durable),
            Ok(_) => None,
            // A frame this device could not decide is no verdict on it: it is
            // not kept as refused, and the writer's next frame proceeds.
            Err(error) if error.is_device_failure() || arrived_late(error) => None,
            Err(error) => error.reason().permanent().then(|| Kept::Refused {
                reason: error.to_string(),
            }),
        };
        if let Err(error) = &heard.report
            && error.is_device_failure()
        {
            tracing::warn!(
                workspace = ?self.workspace().ok(),
                author = %short(&heard.author),
                %error,
                "this device could not decide a link's frame; nothing was refused"
            );
        }
        tracing::debug!(
            workspace = ?self.workspace().ok(),
            device = %short(&self.device()),
            author = %short(&heard.author),
            message = heard.message.kind(),
            retained,
            landed = heard.landed,
            fresh = heard.fresh,
            lacks_history,
            refused = ?heard.report.as_ref().err(),
            "a link's frame is judged"
        );
        if heard.landed {
            self.0.changed.send_modify(bump);
        }
        // What a write let go here waited for came with this frame: the
        // write is still in the other device's history, read again for it.
        if heard
            .report
            .as_ref()
            .is_ok_and(|report| report.replay_wanted)
        {
            self.ask_replay();
        }
        // The workspace's host is its members' one path: what one member's
        // link brings reaches every other, under the member's own name, once:
        // a frame its store already held went out when it first arrived.
        if self.fans_out() && heard.report.is_ok() && heard.fresh {
            self.outgoing(Authored {
                from: heard.author,
                message: heard.message.clone(),
                published: false,
            });
        }
        self.tell(heard);
        (lacks_history, kept)
    }

    /// What this device sends the other end of a link to ask for the state
    /// it holds: a frame here waits for history this device lacks.
    fn state_request(&self) -> Authored {
        Authored {
            from: self.device(),
            message: NeighbourMsg::SyncReq {
                since: Vec::new(),
                workspace: self.0.replica.workspace(),
                invite_id: None,
                nonce: now_ns(),
            },
            published: true,
        }
    }

    /// Answer the other end of a link's ask for the state this device holds:
    /// what the link started with, again ([`Self::catch_up`]).
    fn answer_state_request(&self, history: bool) -> Vec<Authored> {
        self.catch_up(history).unwrap_or_else(|error| {
            tracing::warn!(%error, "a device's ask for this device's state went unanswered");
            Vec::new()
        })
    }

    /// Every frame this device's store keeps of the workspace.
    #[cfg(not(target_arch = "wasm32"))]
    fn kept(&self) -> Result<Vec<NeighbourMsg>, String> {
        let (mut cursors, mut kept) = (Vec::new(), Vec::new());
        loop {
            let (frames, more) = self.replayed(&cursors)?;
            advance(&mut cursors, &frames);
            let done = !more || frames.is_empty();
            kept.extend(frames);
            if done {
                return Ok(kept);
            }
        }
    }

    /// Admit `message`, `author`'s frame, into this device's workspace: what
    /// the workspace decided of it, as its engine hears it. A retained frame, or
    /// one that is `history` ([`Self::member_history`]), is decided as history: as of
    /// when its author signed it, never refused for how long it took to come.
    #[tracing::instrument(level = "trace", name = "link.judge", skip_all)]
    async fn judge(
        &self,
        author: [u8; 32],
        message: NeighbourMsg,
        retained: bool,
        history: bool,
    ) -> Heard {
        if written_clear(&message) {
            let refused = crate::AdmissionError::Rejected {
                reason: neighbour_wire::RefusalReason::Forbidden,
                detail: WRITTEN_CLEAR.into(),
            };
            return heard_of(author, message, Err(refused), retained || history);
        }
        if let NeighbourMsg::IdentityHello { protocol, .. } = &message
            && !neighbour_wire::works_with_peer_version(*protocol)
        {
            // A device at another peer protocol version is refused by the workspace state; the
            // person is told which side updates, through the hook the daemon set.
            if let Some(versions) = &self.0.versions {
                versions(author, PeerNotice::Protocol(*protocol));
            }
        }
        let origin = if retained || history {
            TransportOrigin::RetainedServerDelta(author)
        } else {
            TransportOrigin::ServerDelta(author)
        };
        let heard = match &self.0.admission {
            Some(admission) => {
                self.admit_owned(admission, (author, origin), message, retained)
                    .await
            }
            None => self.admit_local((author, origin), message, retained).await,
        };
        // Changes to the workspace's members that no operation of their writer's signed are
        // refused from whoever sends them, for good: the person is told, through the same hook.
        if let (Some(notices), NeighbourMsg::SyncResp { .. }, Err(refused)) =
            (&self.0.versions, &heard.message, &heard.report)
            && refused.reason() == neighbour_wire::RefusalReason::Unsigned
            && let Ok(workspace) = self.0.replica.id()
        {
            notices(author, PeerNotice::Unsigned(workspace));
        }
        heard
    }

    /// Hand `heard` to this device's engine.
    fn tell(&self, heard: Heard) {
        let _ = self.0.heard.send(Arc::new(heard));
    }

    /// Carry `message`, `author`'s channel governance, without admitting it:
    /// a channel's group is settled between its members, never in the
    /// workspace's state, so no admission decides it. The workspace's host
    /// sends it on to its other links, as it does every member's frame, and
    /// this device's own channel service takes it from [`Self::heard`]. A host
    /// that dropped it left each member founding the channel's group alone,
    /// sealing what it wrote under keys no other member held.
    fn carry_governance(&self, author: [u8; 32], message: NeighbourMsg, retained: bool) {
        if self.fans_out() && !self.sent_on_before(&message) {
            self.outgoing(Authored {
                from: author,
                message: message.clone(),
                published: false,
            });
        }
        self.tell(Heard {
            author,
            message,
            landed: false,
            retained,
            report: Err(crate::AdmissionError::malformed(NOT_WORKSPACE_STATE)),
            fresh: true,
        });
    }

    /// Whether this device, a host, sent `message`, a governance frame, on to its links lately,
    /// noting it sent now when not. A host sends what one link brings on to its other links, and
    /// never back to the link it came by ([`already_theirs`]); three hosts linked to each other
    /// would still hand a frame round between them for as long as they are up, each naming the
    /// one it came from. This limits only what goes on: the device itself still hears every copy
    /// ([`Self::carry_governance`]). A copy with the same bytes that comes again while the frame
    /// is remembered, a resend included, is not sent on again; a device that links later is
    /// still replayed the frame from the store that kept it.
    fn sent_on_before(&self, message: &NeighbourMsg) -> bool {
        let Ok(bytes) = postcard::to_allocvec(message) else {
            return false;
        };
        let hash = *blake3::hash(&bytes).as_bytes();
        let mut sent_on = self.0.sent_on.lock_recover();
        let (order, seen) = &mut *sent_on;
        let before = !seen.insert(hash);
        if !before {
            order.push_back(hash);
            if order.len() > SENT_ON
                && let Some(oldest) = order.pop_front()
            {
                seen.remove(&oldest);
            }
        }
        drop(sent_on);
        before
    }

    /// Take `message` into the workspace's own live replica, which the
    /// device's engine decides on: durable as it lands.
    async fn admit_owned(
        &self,
        admission: &Admission,
        (author, origin): ([u8; 32], TransportOrigin),
        message: NeighbourMsg,
        retained: bool,
    ) -> Heard {
        let now = tilo_clock::wall();
        let report = admission
            .owner
            .receive(admission.workspace, origin, message.clone(), now);
        // A write that only came late is no verdict on the write ([`arrived_late`]).
        if !report.as_ref().is_err_and(arrived_late) {
            self.keep_verdicts(admission, &[(&message, &report)], now)
                .await;
        }
        heard_of(author, message, report, retained)
    }

    /// Keep this device's verdicts on the writes `heard` names in its own slice of the workspace
    /// its owner holds, and send what that changed on every open link: a refused write reaches its
    /// author as it is refused, not once the workspace changes again.
    async fn keep_verdicts(
        &self,
        admission: &Admission,
        heard: &[(
            &NeighbourMsg,
            &Result<crate::AdmissionReport, crate::AdmissionError>,
        )],
        now: SystemTime,
    ) {
        match admission
            .owner
            .keep_verdicts(admission.workspace, heard, &*self.0.signer, now)
            .await
        {
            Ok(changes) => self.send_workspace_changes(changes),
            Err(error) => tracing::warn!(%error, "a document write's verdict was not kept"),
        }
    }

    /// Keep this device's verdicts on the sealed writes it opens now and kept before it could
    /// ([`crate::owner::DeviceWorkspaces::keep_opened_verdicts`]), and send what that changed on
    /// every open link: the author reads the verdict as it is kept, not once the workspace changes
    /// again.
    ///
    /// # Errors
    /// This link has no owner holding the workspace, or the owner did not keep the verdicts.
    pub async fn keep_opened_verdicts(&self, now: SystemTime) -> Result<(), String> {
        let admission = self
            .0
            .admission
            .as_ref()
            .ok_or("this link keeps no verdicts: no owner holds its workspace")?;
        let changes = admission
            .owner
            .keep_opened_verdicts(admission.workspace, &*self.0.signer, now)
            .await?;
        self.send_workspace_changes(changes);
        Ok(())
    }

    /// Take `message` into this device's own replica: whether it is the
    /// workspace's host decides there too, and what it refuses is filed
    /// where the write's author reads why.
    async fn admit_local(
        &self,
        (author, origin): ([u8; 32], TransportOrigin),
        message: NeighbourMsg,
        retained: bool,
    ) -> Heard {
        // The certificate the verdicts below are filed under is this device's
        // own, read before the replica is locked: a replica locked already is
        // not to be read again. A device not in the roster files none.
        let own = matches!(
            message,
            NeighbourMsg::AppDocument { .. } | NeighbourMsg::SyncResp { .. }
        )
        .then(|| self.certificate().ok())
        .flatten();
        let received =
            self.0
                .replica
                .lock()
                .receive_from_report(origin, message.clone(), tilo_clock::wall());
        let mut landed = received
            .as_ref()
            .is_ok_and(|report| report.changed || report.metadata_changed);
        if received.is_ok() && matches!(&message, NeighbourMsg::SyncResp { .. }) {
            // The workspace's state came with this frame: its governance, members and grants moved
            // with it, and everything this device decides for others reads them. A device holding
            // the workspace as a member copy has no publication of its own to wake them, as the
            // device keeping it has, so they are woken here.
            crate::owner::policy_changed();
        }
        // The verdict is this device's own, filed under its own certificate:
        // a document write the workspace refuses is filed where its author
        // reads why it is not here, and a landed one clears the verdicts it
        // lands on. Either goes out on the links as it is made, so the author
        // reads it without waiting for the workspace's next change. The
        // carrier's certificate says who sent the frame, not whose verdicts
        // these are. Any other frame is the link's alone to drop.
        // A frame this device could not decide is no refusal to file: the
        // writer's write is not marked as missing, and its next one proceeds.
        let refused = received
            .as_ref()
            .err()
            .filter(|error| !error.is_device_failure() && !arrived_late(error));
        // A write this device filed no verdict on has nothing here to clear. The turn that
        // clears one is signed only where one is filed: a device landing a record's history
        // would otherwise write and sign its workspace once for every frame of it.
        let clearing = own.as_ref().is_some_and(|own| {
            self.0
                .replica
                .lock()
                .workspace()
                .files_write_refusal(own, &message)
        });
        if let Some(own) = own.filter(|_| refused.is_some() || clearing) {
            let filed = self
                .signed_change_sent(|peer, signer, now| match (&received, refused) {
                    (Ok(_), _) => peer
                        .workspace_mut()
                        .clear_landed_write(&own, &message, signer, now),
                    (Err(_), Some(reason)) => peer
                        .workspace_mut()
                        .refuse_write(&own, &message, reason, signer, now),
                    (Err(_), None) => Ok(false),
                })
                .await;
            match filed {
                Ok(filed) => landed |= filed,
                Err(error) => tracing::warn!(%error, "a write's verdict was not kept"),
            }
        }
        Heard {
            author,
            message,
            landed,
            retained,
            report: received,
            fresh: true,
        }
    }

    /// Keep `message` at this device's store when it is a sealed document
    /// frame, the only history a store holds, as one a link brought when
    /// `from_link`. Returns `Ok(false)` for a frame the store already held.
    #[cfg(not(target_arch = "wasm32"))]
    fn keep(&self, message: &NeighbourMsg, from_link: bool) -> Result<bool, StoreError> {
        let Some(store) = &self.0.store else {
            return Ok(true);
        };
        let Ok(workspace) = self.0.replica.id() else {
            return Ok(true);
        };
        self.retire_checked(store, workspace);
        let Ok(frame) = Frame::of(message) else {
            return Ok(true);
        };
        let retained = if from_link {
            store.retain_from_link(workspace, &frame)
        } else {
            store.retain(workspace, &frame)
        };
        retained.map(|retained| {
            matches!(
                retained,
                crate::store::Retained::New | crate::store::Retained::Beside
            )
        })
    }

    /// The frames among `messages`, this device's own, appended to the store, to be kept with
    /// one sync for all of them ([`Self::keep_staged`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn stage_keep(&self, messages: &[NeighbourMsg]) -> StagedKeep {
        let frames: Vec<bool> = messages
            .iter()
            .map(|message| Frame::of(message).is_ok())
            .collect();
        let staged = self.0.store.as_ref().and_then(|store| {
            let workspace = self.0.replica.id().ok()?;
            self.retire_checked(store, workspace);
            let kept: Vec<Frame> = messages
                .iter()
                .filter_map(|message| Frame::of(message).ok())
                .collect();
            Some(store.stage_all(workspace, kept))
        });
        StagedKeep { frames, staged }
    }

    /// Sync and serve what [`Self::stage_keep`] appended: whether each message is new to the
    /// store, which a message that is no frame always is.
    #[cfg(not(target_arch = "wasm32"))]
    fn keep_staged(&self, staged: StagedKeep) -> Result<Vec<bool>, StoreError> {
        let StagedKeep { frames, staged } = staged;
        let (Some(store), Some(staged)) = (&self.0.store, staged) else {
            return Ok(vec![true; frames.len()]);
        };
        let mut retained = store.kept(staged)?.into_iter();
        Ok(frames
            .iter()
            .map(|frame| {
                !*frame
                    || retained.next().is_some_and(|retained| {
                        matches!(
                            retained,
                            crate::store::Retained::New | crate::store::Retained::Beside
                        )
                    })
            })
            .collect())
    }

    /// Whether the question [`Self::retire_checked`] asks of `unchecked` was answered at this
    /// workspace state already. A device's check of a checkpoint arrives as a workspace change; a
    /// revocation arrives as a hello of its own, under the roster and revocations the devices
    /// holding the record's keys are counted with; and a checkpoint leading a record in another's
    /// place is a new lead. Nothing else decides whether the writes a checkpoint stands for may
    /// go.
    #[cfg(not(target_arch = "wasm32"))]
    fn retire_answered(&self, unchecked: &[crate::store::UncheckedCheckpoint]) -> bool {
        let asked: RetireAsked = {
            let replica = self.0.replica.lock();
            let heads = replica.workspace_heads();
            let certificates = replica.certificates_generation();
            let revocations = replica.revocations_held();
            let led = unchecked
                .iter()
                .map(|checkpoint| {
                    let leading = replica
                        .publication()
                        .leading_checkpoint((checkpoint.app.as_str(), checkpoint.record.as_str()))
                        .map(|head| head.signature.0);
                    (
                        checkpoint.app.clone(),
                        checkpoint.record.clone(),
                        checkpoint.author,
                        checkpoint.seq,
                        leading,
                    )
                })
                .collect();
            drop(replica);
            Some((heads, certificates, revocations, led))
        };
        let mut last = self.0.retire_asked.lock_recover();
        if last.as_ref() == asked.as_ref() {
            return true;
        }
        *last = asked;
        false
    }

    /// Let go of the writes of each sealed compaction every device with its record's keys has
    /// checked: the checks reach this device in the workspace's own document, any message later.
    #[cfg(not(target_arch = "wasm32"))]
    fn retire_checked(&self, store: &Store, workspace: WorkspaceId) {
        let unchecked = store.unchecked(workspace);
        if !unchecked.is_empty() && !self.retire_answered(&unchecked) {
            let checked: Vec<_> = {
                let replica = self.0.replica.lock();
                unchecked
                    .into_iter()
                    .filter(|checkpoint| {
                        replica.publication().checkpoint_reached(
                            (checkpoint.app.as_str(), checkpoint.record.as_str()),
                            (checkpoint.author, checkpoint.seq),
                        )
                    })
                    .collect()
            };
            for checkpoint in &checked {
                store.retire_checked(workspace, checkpoint);
            }
        }
    }

    fn workspace(&self) -> Result<WorkspaceId, String> {
        self.0.replica.id()
    }

    /// This device's certificate in the replica's roster, or the one the address naming it
    /// among the workspace's holders carries: the one its key signs for. A device placed to
    /// serve one record without a roster row comes with the certificate its host placed it with.
    fn certificate(&self) -> Result<tilo_user_identity::DeviceCert, String> {
        let device = self.device();
        let replica = self.0.replica.lock();
        certified(&replica, device)
            .or_else(|| self.0.placed.clone())
            .ok_or_else(|| "this device is not in the workspace roster".into())
    }
}

/// Where this device's answers to the other device's writes go on one link: through `sender`,
/// where this device answers them.
#[derive(Clone, Copy)]
struct Answering<'a> {
    sender: Option<&'a tokio::sync::mpsc::UnboundedSender<Answered>>,
}

/// The control stream of one link: what a device asks the other for, and what
/// it answers with.
struct Control {
    send: StreamSend,
    recv: StreamRecv,
}

#[cfg(not(target_arch = "wasm32"))]
/// What a dialling device named first on the link it opened: the workspace,
/// whether it takes the workspace's records only as it opens them, whether it
/// only takes this device's store ([`LinkFrame::Take`])
/// ([`DirectSync::take_store`]), and the control stream it asked on.
struct DialedWorkspace {
    workspace: WorkspaceId,
    takes: bool,
    opens: bool,
    /// The certificate the dialling device named itself by.
    certificate: Option<tilo_user_identity::DeviceCert>,
    control: Control,
}

#[cfg(not(target_arch = "wasm32"))]
/// Read the workspace a dialling device names first, off its control stream.
async fn dialed_workspace(transport: &dyn Transport) -> Result<DialedWorkspace, String> {
    let (send, mut recv) = transport.accept_bi().await?;
    let (workspace, takes, opens, certificate) = match read_link(&mut recv, MAX_FRAME_BYTES).await?
    {
        Some(LinkFrame::Workspace {
            id,
            opens,
            certificate,
        }) => (
            id,
            false,
            opens,
            certificate.map(|certificate| *certificate),
        ),
        Some(LinkFrame::Take(id)) => (id, true, false, None),
        _ => {
            return Err(refuse(
                transport,
                &Refusal::Invalid("the device did not name its workspace".into()),
            ));
        }
    };
    Ok(DialedWorkspace {
        workspace,
        takes,
        opens,
        certificate,
        control: Control { send, recv },
    })
}

/// Close `transport`, refused for `refusal`, which the device on the other
/// end reads typed ([`Transport::close_reason`]); its text, for this side's
/// log.
fn refuse(transport: &dyn Transport, refusal: &Refusal) -> String {
    let said = postcard::to_allocvec(refusal).unwrap_or_default();
    transport.close(REFUSED, &said);
    refusal.to_string()
}

#[cfg(not(target_arch = "wasm32"))]
impl ProtocolHandler for DirectSync {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        // A connection this device accepts is a member's, so this device is
        // the workspace's host on it.
        self.host();
        async {
            self.prove_accepted(&connection).await?;
            self.serve(&connection).await
        }
        .await
        .map_err(|error| AcceptError::from_err(std::io::Error::other(error)))
    }
}

/// A host's direct links, one per workspace it serves, answering
/// [`DIRECT_ALPN`] on one router.
///
/// The dialling device names its workspace in the link's first frame; a
/// workspace this host holds and does not serve yet is refused, one it does
/// not hold at all is refused the same way, and one its owner deleted is
/// refused as deleted. The device at the other end is admitted for the
/// workspace before the link listens, by the hook a host installs
/// ([`Serving::admitting`]).
#[derive(Clone, Default)]
pub struct Serving {
    links: Arc<RwLock<BTreeMap<WorkspaceId, DirectSync>>>,
    /// The workspaces deleted here, refused as deleted to whoever names one
    /// ([`Self::delete`]), each with its owner's signed deletion where its owner deleted it.
    deleted: Arc<RwLock<BTreeMap<WorkspaceId, Option<Arc<DeletedHere>>>>>,
    /// What admits the device at the other end of a link to the workspace it
    /// names, before the link listens ([`Self::admitting`]).
    #[cfg(not(target_arch = "wasm32"))]
    admitting: Option<Arc<Admitting>>,
    /// Transparently wakes a hibernated workspace when a remote peer dials it.
    #[cfg(not(target_arch = "wasm32"))]
    waking: Option<Arc<Waking>>,
    /// Fallback host identity for proving the connection when all workspaces are hibernated.
    #[cfg(not(target_arch = "wasm32"))]
    host_proof: Option<(Arc<dyn DeviceSigner>, tilo_user_identity::DeviceCert)>,
}

/// A workspace its owner deleted here: the deletion one of their devices signed, and the people
/// (their roots) it had as members then, the only ones told of it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeletedHere {
    pub deletion: WorkspaceDeletion,
    pub members: Vec<[u8; 32]>,
}

/// What a device naming a deleted workspace is told: its owner's signed deletion, where there is
/// one.
fn refusal_of_deleted(by_its_owner: Option<&DeletedHere>) -> Refusal {
    by_its_owner.map_or(Refusal::WorkspaceDeleted, |deleted| {
        Refusal::Deleted(Box::new(deleted.deletion.clone()))
    })
}

/// What hears a device whose frames this build does not take in, for a reason the person is told
/// of: the device they came from, and why. The daemon posts the person their notice from it.
pub type Versions = dyn Fn([u8; 32], PeerNotice) + Send + Sync;

/// Why the person is told of a device's frames ([`Versions`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PeerNotice {
    /// Its hello names this peer protocol version, which this build does not work with.
    Protocol(u32),
    /// It sent changes to the workspace's members that no operation of their writer's signed:
    /// an older build wrote them, or they were changed on the way. They are refused for good.
    /// The workspace they would have changed, whose name and owner the person is told.
    Unsigned(WorkspaceId),
}

/// What [`Serving::admitting`] installs: the scope a device at `remote`
/// reaches in `link`'s workspace, or why it is refused.
pub type Admitting = dyn Fn([u8; 32], Option<&tilo_user_identity::DeviceCert>, &DirectSync) -> Result<LinkScope, Refusal>
    + Send
    + Sync;

/// Async hook installed by [`Serving::waking`] to transparently wake a hibernated
/// workspace when a remote peer dials it.
#[cfg(not(target_arch = "wasm32"))]
pub type Waking = dyn Fn(
        WorkspaceId,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<DirectSync>> + Send>>
    + Send
    + Sync;

impl std::fmt::Debug for Serving {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Serving")
            .field("workspaces", &self.links.read_recover().len())
            .finish_non_exhaustive()
    }
}

impl Serving {
    /// A host serving no workspace yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Admit the device at the other end of every link by `hook`, before the
    /// link listens: the host's one admission, which answers the scope the
    /// device reaches ([`LinkScope`]) or the refusal the dialling device is
    #[cfg(not(target_arch = "wasm32"))]
    /// told. A host without one admits every certified device of the workspace
    /// to everything it serves.
    #[must_use]
    pub fn admitting(self, hook: Arc<Admitting>) -> Self {
        Self {
            admitting: Some(hook),
            ..self
        }
    }

    /// Install a wake hook for hibernated workspaces alongside the host's identity
    /// so connections can still be accepted and proved even when all workspaces are
    /// hibernated.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn waking(
        self,
        signer: impl DeviceSigner + 'static,
        cert: tilo_user_identity::DeviceCert,
        hook: Arc<Waking>,
    ) -> Self {
        Self {
            waking: Some(hook),
            host_proof: Some((Arc::new(signer), cert)),
            ..self
        }
    }

    /// Serve `link`'s workspace, and answer the link this host already serves it with where
    /// there is one: a device attaching to the workspace joins the instance the devices already
    /// there are on, so what this host publishes after the second link was built still reaches
    /// them.
    ///
    /// # Errors
    ///
    /// The link's replica names no workspace id.
    pub fn serve(&self, link: DirectSync) -> Result<DirectSync, String> {
        let workspace = link.workspace()?;
        let mut links = self.links.write_recover();
        if let Some(serving) = links.get(&workspace) {
            return Ok(serving.clone());
        }
        link.host();
        links.insert(workspace, link.clone());
        drop(links);
        Ok(link)
    }

    /// Stop serving `workspace`: a workspace this host released.
    pub fn release(&self, workspace: WorkspaceId) {
        self.links.write_recover().remove(&workspace);
    }

    /// `workspace` was deleted here, for good: every link of it ends and a
    /// device that names it from now on is refused. Where its owner deleted it
    /// (`by_its_owner`), each is told so with the deletion they signed
    /// ([`Refusal::Deleted`]), which a device holding a copy checks before it
    /// lets the copy go; a workspace this host deleted on its own call has no
    /// such deletion, and is said deleted with nothing to check
    /// ([`Refusal::WorkspaceDeleted`]).
    /// A device that knows the workspace's random id learns nothing more than
    /// that it is gone.
    pub fn delete(&self, workspace: WorkspaceId, by_its_owner: Option<DeletedHere>) {
        let by_its_owner = by_its_owner.map(Arc::new);
        let refusal = refusal_of_deleted(by_its_owner.as_deref());
        self.deleted.write_recover().insert(workspace, by_its_owner);
        let link = self.links.write_recover().remove(&workspace);
        if let Some(link) = link {
            link.end(refusal);
        }
    }

    /// Whether `workspace` was deleted here ([`Self::delete`]).
    #[must_use]
    pub fn deleted(&self, workspace: WorkspaceId) -> bool {
        self.deleted.read_recover().contains_key(&workspace)
    }

    /// The deletions their owners signed of the workspaces deleted here that had `person` (a
    /// root) among their members: what a device of theirs is told when this host admits them
    /// nowhere any more. Nobody else hears of them.
    #[must_use]
    pub fn deletions_for(&self, person: &[u8; 32]) -> Vec<WorkspaceDeletion> {
        self.deleted
            .read_recover()
            .values()
            .flatten()
            .filter(|deleted| deleted.members.contains(person))
            .map(|deleted| deleted.deletion.clone())
            .collect()
    }

    /// The link serving `workspace`, when this host serves it.
    #[must_use]
    pub fn link(&self, workspace: WorkspaceId) -> Option<DirectSync> {
        self.links.read_recover().get(&workspace).cloned()
    }

    /// Serve one link a device dialled: the workspace it names, admitted by
    /// [`Self::admitting`] before the link listens.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn serve_link(&self, transport: &dyn Transport) -> Result<(), String> {
        let dialed = dialed_workspace(transport).await?;
        let deleted = self.deleted.read_recover().get(&dialed.workspace).cloned();
        if let Some(by_its_owner) = deleted {
            return Err(refuse(
                transport,
                &refusal_of_deleted(by_its_owner.as_deref()),
            ));
        }
        let link = if let Some(link) = self.link(dialed.workspace) {
            link
        } else {
            let woken = if let Some(wake) = &self.waking {
                wake(dialed.workspace).await
            } else {
                None
            };
            woken.ok_or_else(|| {
                refuse(
                    transport,
                    &Refusal::Other("this host holds no such workspace".into()),
                )
            })?
        };
        let scope = match &self.admitting {
            Some(hook) => {
                hook(transport.remote(), dialed.certificate.as_ref(), &link).map_err(|refusal| {
                    tracing::info!(
                        %refusal,
                        remote = %short(&transport.remote()),
                        "a host refused a link's device before it listened"
                    );
                    refuse(transport, &refusal)
                })?
            }
            None => LinkScope::admitting(),
        };
        link.serve_as(transport, dialed, scope).await
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ProtocolHandler for Serving {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        async {
            // Every link this host serves is this device's: any of them proves it, and the dial
            // proves its device before it names the workspace it wants.
            let any = self.links.read_recover().values().next().cloned();
            if let Some(link) = any {
                link.prove_accepted(&connection).await?;
            } else if let Some((signer, cert)) = &self.host_proof {
                let (mut send, mut recv) = connection
                    .accept_bi()
                    .await
                    .map_err(|error| error.to_string())?;
                let revocations = tilo_user_identity::RevocationList::default();
                let proved = crate::link_proof::proved_dialler(
                    &mut send,
                    &mut recv,
                    cert,
                    signer.as_ref(),
                    &revocations,
                )
                .await?;
                if proved != Transport::remote(&connection) {
                    return Err(
                        "the dialling device proved another key than its connection's".into(),
                    );
                }
            } else {
                return Err(refuse(
                    &connection,
                    &Refusal::Other("this host holds no such workspace".into()),
                ));
            }
            self.serve_link(&connection).await
        }
        .await
        .map_err(|error| AcceptError::from_err(std::io::Error::other(error)))
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Take every frame `live`, the links of `sender`, publishes into
/// `device`'s workspace, in its author's name: what `device` wrote itself
/// does not come back to it. A frame that leaves `device` waiting for
/// history takes in what `sender` holds, as a link asks for it.
async fn forward(
    mut live: broadcast::Receiver<Arc<Authored>>,
    sender: &DirectSync,
    device: &DirectSync,
    retained: bool,
) -> Result<(), String> {
    loop {
        match live.recv().await {
            Ok(authored) if already_theirs(&authored, device.device()) => {}
            Ok(authored) => {
                if device
                    .admit(authored.from, authored.message.clone(), retained)
                    .await
                {
                    for state in sender.answer_state_request(true) {
                        // What still waits after the answer waits for history
                        // the sender lacks too: asking again brings nothing.
                        device.admit(state.from, state.message, true).await;
                    }
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {
                return Err("the link fell behind the device's changes".into());
            }
            Err(broadcast::error::RecvError::Closed) => return Ok(()),
        }
    }
}

/// Hand each content frame `queued` holds for `device`, from the device `from`
/// it pairs with in this process, to `device` as its link would
/// ([`DirectSync::take_content`]).
#[cfg(not(target_arch = "wasm32"))]
async fn carry_content(
    mut queued: tokio::sync::mpsc::UnboundedReceiver<Queued>,
    device: &DirectSync,
    from: [u8; 32],
) -> Result<(), String> {
    while let Some((authored, room, written)) = queued.recv().await {
        device
            .take_content(
                from,
                &LinkAdmit::dialling(),
                Authored {
                    published: false,
                    ..authored
                },
            )
            .await;
        drop(room);
        if let Some(written) = written {
            let _ = written.send(());
        }
    }
    std::future::pending().await
}

/// Whether `error` refused a frame only for arriving after the live window: a write judged live
/// (one not its author's own on a link to its host, [`DirectSync::member_history`]) that waited
/// somewhere on its way. That says nothing of the write, so it is
/// neither answered as refused nor filed as a verdict: the writer keeps it, in its replica and
/// in its ownership, rather than losing an edit the workspace never judged.
fn arrived_late(error: &crate::AdmissionError) -> bool {
    error
        .to_string()
        .contains(&collab_types::validator::ValidationError::OutsideValidityWindow.to_string())
}

/// Why a link to a device ends, or is refused: the workspace removed its
/// person.
pub const REMOVED: &str = "the workspace removed the device's person";

/// Why a link ends that the greater device key of its pair dialled, once the link the lesser one
/// dialled is up ([`DirectSync::pair_carried_by`]).
pub const SUPERSEDED: &str = "the link the lesser device key dialled carries this pair";

/// Why a record's write in the clear is refused.
pub const WRITTEN_CLEAR: &str =
    "a workspace's records are sealed under its members' keys; a write in the clear is refused";

/// Whether `message` writes a record in the clear: a workspace keeps every
/// record sealed under its group's keys, and refuses a write that is not.
fn written_clear(message: &NeighbourMsg) -> bool {
    matches!(message, NeighbourMsg::AppDocument { envelope, .. } if envelope.encryption.is_none())
}

/// What a link's one-way stream carries, named by the byte it opens with: its
/// device's frames, its answers to the other device's writes, and content.
const FRAMES_STREAM: u8 = 0;
const ANSWERS_STREAM: u8 = 1;
const CONTENT_STREAM: u8 = 2;

/// The content frames a link holds for its stream before a sender waits: a
/// few answers' pieces, so a link to a slow device holds little and its
/// senders slow to its pace.
const LINK_CONTENT: usize = 256;

/// The bytes a link holds for its content stream before a sender waits: its
/// [`LINK_CONTENT`] frames, each carrying up to
/// [`neighbour_wire::content::ANSWER_BYTES`] of pieces. A sender that reads
/// content to send stops at this window, since a frame past it would only
/// wait for room on the link.
pub const CONTENT_WINDOW_BYTES: usize = LINK_CONTENT * neighbour_wire::content::ANSWER_BYTES;

/// The content frames a reader holds before the links bringing them wait.
const READER_CONTENT: usize = 32;

/// Open a one-way stream on `transport` for what `kind` names
/// ([`FRAMES_STREAM`]): the other device sorts its streams by that byte
/// ([`sort_streams`]), whichever order they reach it in.
async fn open_stream(transport: &dyn Transport, kind: u8) -> Result<StreamSend, String> {
    use tokio::io::AsyncWriteExt as _;
    let mut send = transport.open_uni().await?;
    send.write_all(&[kind])
        .await
        .map_err(|error| error.to_string())?;
    send.flush().await.map_err(|error| error.to_string())?;
    Ok(send)
}

/// Hand each one-way stream the other device opens on `transport` to the
/// slot its first byte names ([`open_stream`]), until every slot has its
/// stream; then wait for the link to end.
async fn sort_streams(
    transport: &dyn Transport,
    slots: [tokio::sync::oneshot::Sender<StreamRecv>; 3],
    traffic: Counters,
) -> Result<(), String> {
    use tokio::io::AsyncReadExt as _;
    let mut slots = slots.map(Some);
    while slots.iter().any(Option::is_some) {
        let mut recv = transport.accept_uni().await?;
        let mut kind = [0_u8];
        recv.read_exact(&mut kind)
            .await
            .map_err(|error| error.to_string())?;
        let slot = slots
            .get_mut(usize::from(kind[0]))
            .and_then(Option::take)
            .ok_or("the other device opened a stream the link does not carry")?;
        let recv: StreamRecv = Box::new(CountedRead {
            inner: recv,
            counters: traffic.clone(),
        });
        let _ = slot.send(recv);
    }
    std::future::pending().await
}

/// Whether `message` is content: an ask for a blob a record names, or an
/// answer to one. Content goes on each link's content stream
/// ([`ContentLink`]), never with the workspace's frames.
fn content_frame(message: &NeighbourMsg) -> bool {
    matches!(
        message,
        NeighbourMsg::DocumentContentWants { .. }
            | NeighbourMsg::DocumentContentPieces { .. }
            | NeighbourMsg::DocumentContentLacks { .. }
            | NeighbourMsg::DocumentContentRefused { .. }
            | NeighbourMsg::DocumentContentKept { .. }
            | NeighbourMsg::DocumentContentKeptMany { .. }
            | NeighbourMsg::DocumentContentReleased { .. }
            // An ask for a record's write made again: asked and answered like content, never
            // kept, and carried by a host to the device that wrote it.
            | NeighbourMsg::WriteRemakeWanted { .. }
    )
}

/// Whether content `message` goes to `device`: an answer to the device that
/// asked, in the handle the workspace knows it by, and an ask to any device,
/// which may answer it.
fn content_reaches(message: &NeighbourMsg, device: [u8; 32]) -> bool {
    match message {
        NeighbourMsg::DocumentContentPieces { requester, .. }
        | NeighbourMsg::DocumentContentLacks { requester, .. }
        | NeighbourMsg::DocumentContentRefused { requester, .. }
        | NeighbourMsg::DocumentContentKept { requester, .. }
        | NeighbourMsg::DocumentContentKeptMany { requester, .. } => {
            *requester == peer_handle(&device)
        }
        _ => true,
    }
}

/// Whether `message` answers an ask for content: pieces of it, a device's
/// word that it lacks some, or its refusal of the ask.
fn content_answer(message: &NeighbourMsg) -> bool {
    matches!(
        message,
        NeighbourMsg::DocumentContentPieces { .. }
            | NeighbourMsg::DocumentContentLacks { .. }
            | NeighbourMsg::DocumentContentRefused { .. }
            | NeighbourMsg::DocumentContentKept { .. }
            | NeighbourMsg::DocumentContentKeptMany { .. }
    )
}

/// Whether this answer carries the whole content in order. A partial answer
/// leaves the ask available to a device that links later.
fn answered_in(
    want: &neighbour_wire::content::Wanted,
    pieces: &[neighbour_wire::content::Piece],
) -> bool {
    let mut end = 0_u64;
    for piece in pieces {
        if piece.offset == end
            && piece.app_id == want.app_id
            && piece.hash.eq_ignore_ascii_case(&want.hash)
        {
            end = end.saturating_add(u64::try_from(piece.bytes.len()).unwrap_or(u64::MAX));
            if end == piece.total {
                return true;
            }
        }
    }
    false
}

/// An ask for content no link could carry when it came: kept until a link that
/// carries content registers ([`DirectSync::flush_content`]), so an ask made as
/// a workspace's devices link is not dropped before the one that keeps what it
/// names is linked.
struct Waiting {
    authored: Authored,
    /// The link the ask came by, when another device asked: an ask whose asker's
    /// link ended is answered nowhere. A device's own ask waits for any link.
    asker: Option<[u8; 32]>,
}

/// One link's queue of content frames for its content stream, and the room
/// left in it: a sender that finds none waits ([`Self::queue`]).
#[derive(Clone)]
struct ContentLink {
    /// The device on the link's other end.
    remote: [u8; 32],
    queue: tokio::sync::mpsc::UnboundedSender<Queued>,
    room: Arc<tokio::sync::Semaphore>,
}

/// Room for one content frame on one link ([`DirectSync::content_room`]).
pub struct ContentRoom {
    link: ContentLink,
    room: tokio::sync::OwnedSemaphorePermit,
}

/// A content frame waiting for a link's stream, with the room it takes in the
/// link's queue, if it took any ([`ContentLink::queue_now`] takes none), and
/// what answers once the stream has written it, if a sender waits for that
/// ([`ContentLink::queue_written`]).
type Queued = (
    Authored,
    Option<tokio::sync::OwnedSemaphorePermit>,
    Option<tokio::sync::oneshot::Sender<()>>,
);

impl ContentLink {
    fn new(remote: [u8; 32]) -> (Self, tokio::sync::mpsc::UnboundedReceiver<Queued>) {
        let (queue, queued) = tokio::sync::mpsc::unbounded_channel();
        (
            Self {
                remote,
                queue,
                room: Arc::new(tokio::sync::Semaphore::new(LINK_CONTENT)),
            },
            queued,
        )
    }

    /// Queue `authored` once the link has room for it; a link that ended
    /// takes nothing more, and its device asks again on the next.
    async fn queue(&self, authored: Authored) {
        let Ok(room) = Arc::clone(&self.room).acquire_owned().await else {
            return;
        };
        let _ = self.queue.send((authored, Some(room), None));
    }

    /// Queue `authored` now, room or not: what a caller that cannot wait
    /// sends ([`DirectSync::send`]), a frame at a time.
    fn queue_now(&self, authored: Authored) {
        let _ = self.queue.send((authored, None, None));
    }

    /// Queue `authored` once the link has room for it, answering a receiver
    /// that resolves once the content stream has written the frame; `None`
    /// when the link ended and nothing will write it.
    async fn queue_written(
        &self,
        authored: Authored,
    ) -> Option<tokio::sync::oneshot::Receiver<()>> {
        let Ok(room) = Arc::clone(&self.room).acquire_owned().await else {
            return None;
        };
        let (written, wrote) = tokio::sync::oneshot::channel();
        self.queue
            .send((authored, Some(room), Some(written)))
            .ok()?;
        Some(wrote)
    }
}

/// Content travels once per device, over its most recently opened link. A
/// reconnect can overlap a stale connection to the same authenticated device.
/// Sending to both would let the old queue hold up every read on the new one.
/// Keep the earlier links in order in case a duplicate ends first.
type ContentLinks = Arc<std::sync::Mutex<BTreeMap<[u8; 32], Vec<ContentLink>>>>;

/// A link's [`ContentLink`] among its device's, for as long as the link runs.
struct ContentLinked {
    links: ContentLinks,
    remote: [u8; 32],
    room: Arc<tokio::sync::Semaphore>,
}

impl ContentLinked {
    fn new(sync: &DirectSync, link: ContentLink) -> Self {
        let room = Arc::clone(&link.room);
        let remote = link.remote;
        sync.0
            .content_links
            .lock_recover()
            .entry(remote)
            .or_default()
            .push(link);
        sync.0.content_linked.send_modify(bump);
        // The asks that waited for a link that carries content go on this one.
        sync.flush_content();
        Self {
            links: Arc::clone(&sync.0.content_links),
            remote,
            room,
        }
    }
}

impl Drop for ContentLinked {
    fn drop(&mut self) {
        let mut links = self.links.lock_recover();
        if let Some(pair) = links.get_mut(&self.remote) {
            pair.retain(|link| !Arc::ptr_eq(&link.room, &self.room));
            if pair.is_empty() {
                links.remove(&self.remote);
            }
        }
        drop(links);
        // A sender waiting for room on the link that ended waits no more.
        self.room.close();
    }
}

/// Write each content frame `queued` holds on `send`, the link's content
/// stream, in the order they were queued, until the workspace removes the
/// device on the other end. A device whose hello (`protocol`) names a peer
/// version before [`REMAKE_PEER_VERSION`] is sent no ask for a write made
/// again, which it could not read.
async fn write_content(
    link: &DirectSync,
    mut send: StreamSend,
    remote: [u8; 32],
    mut queued: tokio::sync::mpsc::UnboundedReceiver<Queued>,
    mut protocol: watch::Receiver<Option<u32>>,
) -> Result<(), String> {
    while let Some((authored, room, written)) = queued.recv().await {
        if link.removed(remote) {
            return Err(REMOVED.into());
        }
        // Whether the other device reads the ask is known once its hello came: an ask queued
        // before it waits for it rather than being dropped.
        let reads = !matches!(authored.message, NeighbourMsg::WriteRemakeWanted { .. })
            || protocol
                .wait_for(Option::is_some)
                .await
                .is_ok_and(|named| named.is_some_and(|version| version >= REMAKE_PEER_VERSION));
        if reads {
            write_authored(&mut send, &authored).await?;
        }
        drop(room);
        // The stream has the frame: a push that waited for this goes, and content
        // written meanwhile gathers for the next one.
        if let Some(written) = written {
            let _ = written.send(());
        }
    }
    std::future::pending().await
}

/// The first peer version that reads an ask for a write made again
/// ([`NeighbourMsg::WriteRemakeWanted`]): a device of an earlier one is never sent one.
///
/// Kept while the oldest supported peer version is before it.
const REMAKE_PEER_VERSION: u32 = 75;

/// Why a channel's governance is never admitted into the workspace: what a
/// [`Heard`] carrying it reports.
const NOT_WORKSPACE_STATE: &str =
    "channel governance is settled by the channel's members, not admitted into the workspace";

/// Whether `message` is a channel's governance: a frame of its group, or a
/// device asking to join it.
fn carried_governance(message: &NeighbourMsg) -> bool {
    message.governance_workspace().is_some()
}

/// Whether `authored` is the other end's already: the device `remote` sent it
/// itself. A change to the workspace's own state signs no author of its own:
/// the name it travels under is the device whose link brought it, and a host
/// that kept it names that device whenever it hands it on.
fn already_theirs(authored: &Authored, remote: [u8; 32]) -> bool {
    !authored.published
        && (from_device(&authored.message, remote)
            || (authored.from == remote
                && (matches!(authored.message, NeighbourMsg::SyncResp { .. })
                    || carried_governance(&authored.message))))
}

/// What one link's live stream sends besides the frames published live.
struct Sending {
    /// The device on the other end.
    remote: [u8; 32],
    /// Whether this device dialled: the device that did asks the other one
    /// for its state over the link's control stream, with its history.
    dialing: bool,
    /// Whether the device on the other end takes the workspace's records only
    /// as it opens them: it is sent a write of a record it did not open only
    /// when the record is one every device is sent.
    opens: bool,
    /// What the host admitted the device on the other end to
    /// ([`LinkScope::reads`]): a placed device is sent its records' live
    /// writes and no other's, as its history is.
    scope: LinkScope,
    /// What this stream opens with.
    catch_up: Vec<Authored>,
    /// Set once the first history this device answers is written: its live
    /// frames follow it.
    first_answer: watch::Receiver<bool>,
    /// The records the device on the other end opened ([`LinkFrame::Open`]):
    /// their writes reach it from then on.
    opened: Arc<RwLock<BTreeSet<[u8; 32]>>>,
    /// What the device on the other end said of itself as it opened: the
    /// state it holds, which a tell names ([`Opening`]).
    opening: Opening,
    /// The newest part this device held of each chain as the link started, by
    /// its app and base: a part numbered above it is the chain's new head and
    /// reaches a link following the chain, while an earlier part reaches it
    /// only once it opens that part.
    newest: BTreeMap<(String, String), u64>,
}

/// Whether `message`, a write this link would send, is one the device at its
/// other end takes: a record it opened, a chain it follows, or one every
/// device is sent. A link that is sent every record takes this one.
fn opened_admits(
    message: &NeighbourMsg,
    opens: bool,
    opened: &RwLock<BTreeSet<[u8; 32]>>,
    newest: &BTreeMap<(String, String), u64>,
) -> bool {
    if !opens {
        return true;
    }
    let NeighbourMsg::AppDocument {
        app_id,
        document_id,
        ..
    } = message
    else {
        return true;
    };
    match neighbour_wire::document_sync(document_id) {
        neighbour_wire::DocumentSync::Eager => true,
        // A part the link opened reaches it; one it did not reaches it only as
        // the chain's head, and only while it is the head: following a chain
        // passes a link the part after the one it holds, never an earlier part
        // it never opened.
        neighbour_wire::DocumentSync::Part { base, index } => {
            let opened = opened.read_recover();
            opened.contains(&neighbour_wire::app_document_group(app_id, document_id))
                || (opened.contains(&neighbour_wire::app_document_group(
                    app_id,
                    &neighbour_wire::chain_head(base),
                )) && newest
                    .get(&(app_id.clone(), base.to_owned()))
                    .is_none_or(|newest| index > *newest))
        }
        // No document lives under a chain's head: it is a name a device opens
        // the chain by, never a record with writes of its own.
        neighbour_wire::DocumentSync::ChainHead { .. } => false,
        neighbour_wire::DocumentSync::OnDemand | neighbour_wire::DocumentSync::Chunk { .. } => {
            opened
                .read_recover()
                .contains(&neighbour_wire::app_document_group(app_id, document_id))
        }
    }
}

/// Write `sending`'s catch-up, then every frame published live, to `send`,
/// under the name of the device that authored each, until the workspace
/// removes the device on the other end: the governance that removes it is
/// the last frame it is sent, and the link ends there.
async fn send_authored(
    link: &DirectSync,
    mut send: StreamSend,
    sending: Sending,
    mut live: broadcast::Receiver<Arc<Authored>>,
    mut only_here: tokio::sync::mpsc::UnboundedReceiver<OnlyHere>,
) -> Result<(), String> {
    let Sending {
        remote,
        dialing,
        opens,
        scope,
        catch_up,
        mut first_answer,
        opened,
        opening,
        newest,
    } = sending;
    let reaches = link.reach_of(remote, scope);
    let takes = |message: &NeighbourMsg| {
        reaches(message) && opened_admits(message, opens, &opened, &newest)
    };
    // What the link opens with names each frame's author as the store kept it, so a device is
    // not handed back what it wrote itself, the workspace changes it signed among them. A device
    // under this one's own key is the one case the name does not tell apart: it gets them all.
    let own = link.device();
    for authored in catch_up.into_iter().filter(|authored| {
        takes(&authored.message) && (remote == own || !already_theirs(authored, remote))
    }) {
        write_authored(&mut send, &authored).await?;
    }
    link.0.catch_up_written.send_replace(true);
    // The device that told this one what it holds is answered before this
    // device's first history answer: that answer waits for the tell's, so the
    // state it carries is the changes the other device lacks alone.
    while !*first_answer.borrow_and_update() {
        tokio::select! {
            changed = first_answer.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
            }
            Some(first) = only_here.recv() => {
                let waiting = gather(&mut only_here, first);
                answer_only_here(link, &mut send, dialing, &waiting, &takes, &opening).await?;
            }
        }
    }
    loop {
        let next = tokio::select! {
            Some(first) = only_here.recv() => {
                if link.removed(remote) {
                    return Err(REMOVED.into());
                }
                let waiting = gather(&mut only_here, first);
                answer_only_here(link, &mut send, dialing, &waiting, &takes, &opening).await?;
                continue;
            }
            next = live.recv() => next,
        };
        match next {
            Ok(authored) if already_theirs(&authored, remote) || !takes(&authored.message) => {}
            Ok(authored)
                if matches!(authored.message, NeighbourMsg::WorkspaceApps { .. })
                    && !opening.sends_apps() => {}
            Ok(authored) => {
                // The governance that removes the device is the last frame it
                // is sent, whichever path told this device of the removal.
                let governance = matches!(authored.message, NeighbourMsg::SyncResp { .. });
                if !governance && link.removed(remote) {
                    return Err(REMOVED.into());
                }
                write_authored(&mut send, &authored).await?;
                if governance && link.removed(remote) {
                    return Err(REMOVED.into());
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {
                return Err("the link fell behind the device's changes".into());
            }
            Err(broadcast::error::RecvError::Closed) => return Ok(()),
        }
    }
}

/// `first`, and every other ask already waiting with it: they go out as one
/// answer.
fn gather(
    only_here: &mut tokio::sync::mpsc::UnboundedReceiver<OnlyHere>,
    first: OnlyHere,
) -> Vec<OnlyHere> {
    let mut waiting = vec![first];
    while let Ok(more) = only_here.try_recv() {
        waiting.push(more);
    }
    waiting
}

/// Answer what the device at a link's other end asked on `send`: this device's
/// state, its own ask carried on, and the state a tell names only what that
/// device lacks.
async fn answer_only_here(
    link: &DirectSync,
    send: &mut StreamSend,
    dialing: bool,
    waiting: &[OnlyHere],
    takes: &(impl Fn(&NeighbourMsg) -> bool + collab_types::signer::MaybeSendSync),
    opening: &Opening,
) -> Result<(), String> {
    // The device that dialled reads the other one's state with its history,
    // judged as history; the one that accepted asks on this stream.
    if waiting.contains(&OnlyHere::Ask) {
        if dialing {
            link.ask_replay();
        } else {
            write_authored(send, &link.state_request()).await?;
        }
    }
    if waiting.contains(&OnlyHere::Answer) {
        // A tell says what its device holds: it is sent the workspace's
        // changes it lacks, and none of its history again. A device that said
        // nothing, and one that lost what it was sent, is sent the whole
        // state.
        let told = opening
            .holds
            .lock_recover()
            .clone()
            .filter(|_| !*opening.answered.borrow());
        let states = match &told {
            Some(heads) => link.state_since(heads),
            None => link.answer_state_request(true),
        };
        for state in &states {
            if takes(&state.message) {
                write_authored(send, state).await?;
            }
        }
        if told.is_some() {
            opening.answered.send_replace(true);
        }
        let apps = link.0.apps_told.lock_recover().clone();
        if let Some(apps) = apps.filter(|_| opening.sends_apps()) {
            write_authored(send, &apps).await?;
        }
    }
    Ok(())
}

/// Queue `authored`, a content frame, on each of `targets`, waiting for room on each: the last
/// takes the frame itself, the others a copy.
async fn queue_content(targets: Vec<ContentLink>, authored: Authored) {
    let mut targets = targets.into_iter().peekable();
    while let Some(link) = targets.next() {
        if targets.peek().is_none() {
            link.queue(authored).await;
            return;
        }
        link.queue(authored.clone()).await;
    }
}

/// Whether `message`, a content frame no link could carry, waits for the first link that can
/// ([`DirectSync::hold_content`]): an ask, or a release, does; an answer goes nowhere else.
fn held_until_linked(message: &NeighbourMsg) -> bool {
    matches!(
        message,
        NeighbourMsg::DocumentContentWants { .. }
            | NeighbourMsg::DocumentContentReleased { .. }
            | NeighbourMsg::WriteRemakeWanted { .. }
    )
}

/// Write `authored` as this link's next record: the device that authored it,
/// then its frame.
async fn write_authored(send: &mut StreamSend, authored: &Authored) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;
    let framed = crate::frames::encode_frame(&(authored.from, &authored.message), MAX_FRAME_BYTES)?;
    send.write_all(&framed)
        .await
        .map_err(|error| error.to_string())
}

/// The next frame this link brought, with its author, or `None` once the
/// other side finished its stream.
async fn read_authored(recv: &mut StreamRecv) -> Result<Option<Authored>, String> {
    match crate::frames::read_frame(recv, MAX_FRAME_BYTES).await? {
        Some(bytes) => tracing::trace_span!("link.decode")
            .in_scope(|| decode_authored(&bytes))
            .map(|(from, message)| {
                Some(Authored {
                    from,
                    message,
                    published: false,
                })
            })
            .map_err(|error| error.to_string()),
        None => Ok(None),
    }
}

/// A device key, short, as the logs name it.
fn short(key: &[u8; 32]) -> String {
    hex::encode(&key[..4])
}

/// What a stream's own task answered the link, once it ended: a task that panicked ended the
/// stream it took, which ends the link.
#[cfg(not(target_arch = "wasm32"))]
fn joined(joined: Result<Result<(), String>, tokio::task::JoinError>) -> Result<(), String> {
    joined.unwrap_or_else(|error| Err(format!("a stream of the link ended: {error}")))
}

#[cfg(test)]
#[path = "direct_history_tests.rs"]
mod history_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use tilo_user_identity::{
        DeviceCert, RevocationEntry, RevocationList, RevocationReason, sign_revocation_entry,
    };

    use crate::fixture::member_cert;
    const WORKSPACE: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

    /// A member device `n` certified by `root`.
    fn device(root: &SigningKey, n: u8) -> (SigningKey, DeviceCert) {
        let key = SigningKey::from_bytes(&[n; 32]);
        let cert = member_cert(root, &key, &format!("device-{n}"));
        (key, cert)
    }

    fn revocation(root: &SigningKey, device: [u8; 32]) -> RevocationEntry {
        let mut entry = RevocationEntry {
            user_public_key: root.verifying_key().to_bytes(),
            revoked_device_public_key: device,
            revoked_at_ns: 1,
            reason: RevocationReason::Lost,
            signature: [0; 64],
        };
        sign_revocation_entry(&mut entry, root).unwrap();
        entry
    }

    /// A link over a replica of `roster`'s workspace, its first certificate
    /// the authority's, holding `revocations`.
    fn link(roster: &[(SigningKey, DeviceCert)], revocations: RevocationList) -> DirectSync {
        let (key, authority) = roster.first().unwrap();
        let now = tilo_clock::wall();
        let mut peer = StatePeer::new(
            WORKSPACE,
            authority.clone(),
            roster
                .iter()
                .map(|(_, certificate)| certificate.clone())
                .collect(),
            revocations,
            now,
        )
        .unwrap();
        peer.select_exact_admissions().unwrap();
        let roster = roster
            .iter()
            .map(|(_, certificate)| certificate.clone())
            .collect::<Vec<_>>();
        peer.install_seed(
            crate::SeedState {
                workspace_changes: crate::seed_workspace(WORKSPACE, (authority, key), &roster)
                    .unwrap(),
                documents: Vec::new(),
            },
            std::sync::Arc::new((*key).clone()),
            now,
        )
        .unwrap();
        DirectSync::new(peer, key.clone())
    }

    /// A push waits for the link to write its frame: the answer is not given when the frame is
    /// queued, only once the content stream has written it, and a link that ends with it queued
    /// answers as well.
    #[tokio::test]
    async fn content_sent_to_be_written_is_answered_when_the_link_writes_it() {
        let root = SigningKey::from_bytes(&[0x71; 32]);
        let roster = vec![device(&root, 0x72), device(&root, 0x73)];
        let sender = link(&roster, RevocationList::new());
        let theirs = roster[1].1.device_public_key;
        let (content, mut queued) = ContentLink::new(theirs);
        let _linked = ContentLinked::new(&sender, content);
        let wrote = sender
            .send_content_written(piece_frame(&sender, theirs))
            .await
            .expect("a content frame");
        assert_eq!(wrote.len(), 1, "the link takes the frame");
        let mut first = wrote.into_iter().next().expect("the link takes the frame");
        assert!(
            first.try_recv().is_err(),
            "the answer waits for the link to write the frame"
        );
        // The content stream writes it, as `write_content` does after the frame goes.
        let (_authored, permit, ack) = queued.recv().await.expect("the link queued the frame");
        drop(permit);
        ack.expect("the sender waits for the write")
            .send(())
            .expect("the sender still waits");
        first.await.expect("the write answers the sender");

        // A link that ends with the frame queued answers as well, so no push waits on it.
        let wrote = sender
            .send_content_written(piece_frame(&sender, theirs))
            .await
            .expect("a content frame");
        let (_authored, permit, ack) = queued.recv().await.expect("the link queued the frame");
        drop(permit);
        drop(ack);
        wrote
            .into_iter()
            .next()
            .expect("the link takes the frame")
            .await
            .expect_err("a link that ended before writing answers too");
    }

    /// A frame sent to be written that waits for room on a full link is answered when the link
    /// ends: the link closing its room lets the sender go with nothing taken, so a push behind a
    /// link that ended waits on it no more.
    #[tokio::test]
    async fn content_waiting_for_room_on_a_link_that_ends_goes_on() {
        let root = SigningKey::from_bytes(&[0x7a; 32]);
        let roster = vec![device(&root, 0x7b), device(&root, 0x7c)];
        let sender = link(&roster, RevocationList::new());
        let theirs = roster[1].1.device_public_key;
        let (content, _queued) = ContentLink::new(theirs);
        let linked = ContentLinked::new(&sender, content);
        let mut full = Vec::new();
        for _ in 0..LINK_CONTENT {
            full.push(
                sender
                    .content_room(theirs)
                    .await
                    .expect("the link has room"),
            );
        }
        let mut sending = Box::pin(sender.send_content_written(piece_frame(&sender, theirs)));
        let mut looked = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(
            std::future::Future::poll(sending.as_mut(), &mut looked).is_pending(),
            "the frame waits for room on the full link"
        );
        drop(linked);
        let std::task::Poll::Ready(wrote) =
            std::future::Future::poll(sending.as_mut(), &mut looked)
        else {
            panic!("the link's end lets the sender go");
        };
        assert!(
            wrote.expect("a content frame").is_empty(),
            "a link that ended takes nothing"
        );
        drop(full);
    }

    /// Frames a link held queued when it ended are answered, each as not written: a push waiting
    /// for them goes on.
    #[tokio::test]
    async fn frames_queued_on_a_link_that_ends_are_answered() {
        let root = SigningKey::from_bytes(&[0x7d; 32]);
        let roster = vec![device(&root, 0x7e), device(&root, 0x7f)];
        let sender = link(&roster, RevocationList::new());
        let theirs = roster[1].1.device_public_key;
        let (content, queued) = ContentLink::new(theirs);
        let linked = ContentLinked::new(&sender, content);
        let mut wrote = Vec::new();
        for _ in 0..4 {
            wrote.extend(
                sender
                    .send_content_written(piece_frame(&sender, theirs))
                    .await
                    .expect("a content frame"),
            );
        }
        assert_eq!(wrote.len(), 4, "the link takes every frame");
        drop(queued);
        drop(linked);
        for mut answer in wrote {
            assert_eq!(
                answer.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Closed),
                "a frame the ended link held is answered as not written"
            );
        }
    }

    /// A frame of one small piece, addressed to `remote` as its requester.
    fn piece_frame(sender: &DirectSync, remote: [u8; 32]) -> NeighbourMsg {
        NeighbourMsg::DocumentContentPieces {
            responder: peer_handle(&sender.device()),
            requester: peer_handle(&remote),
            cluster_id: WORKSPACE.into(),
            pieces: vec![neighbour_wire::content::Piece {
                app_id: "so.tilo.files".into(),
                hash: "ab".into(),
                total: 64,
                offset: 0,
                bytes: vec![7; 64],
            }],
        }
    }

    /// The content writer answers a frame to whoever sent it to be written only once the stream
    /// has it: a stream that takes part of the frame leaves the answer waiting, the write
    /// finishing answers it, and a stream that ends under it answers as well.
    #[tokio::test]
    async fn the_content_writer_answers_a_frame_once_the_stream_has_it() {
        let root = SigningKey::from_bytes(&[0x77; 32]);
        let roster = vec![device(&root, 0x78), device(&root, 0x79)];
        let sender = link(&roster, RevocationList::new());
        let remote = roster[1].1.device_public_key;
        let (content, queued) = ContentLink::new(remote);
        let _linked = ContentLinked::new(&sender, content);
        let mut sent = sender
            .send_content_written(piece_frame(&sender, remote))
            .await
            .expect("a content frame");
        assert_eq!(sent.len(), 1, "the link takes the frame");
        let mut ack = sent.pop().expect("the link takes the frame");
        // The stream takes 16 bytes and no more until this side reads: the frame does not fit.
        let (write, mut read) = tokio::io::duplex(16);
        let (_protocol, protocol) = tokio::sync::watch::channel(None::<u32>);
        let writing = {
            let sender = sender.clone();
            tokio::spawn(async move {
                write_content(&sender, Box::new(write), remote, queued, protocol).await
            })
        };
        let mut began = [0_u8; 16];
        tokio::io::AsyncReadExt::read_exact(&mut read, &mut began)
            .await
            .expect("the frame begins to go");
        assert!(
            ack.try_recv().is_err(),
            "the answer waits until the stream has the frame"
        );
        // The rest of the frame is read as it comes: the write finishing answers the sender.
        let draining = tokio::spawn(async move {
            let mut buf = [0_u8; 1024];
            loop {
                if tokio::io::AsyncReadExt::read(&mut read, &mut buf)
                    .await
                    .unwrap_or(0)
                    == 0
                {
                    return;
                }
            }
        });
        ack.await.expect("the write answers the sender");
        draining.abort();
        writing.abort();

        // A stream that ends under the writer answers the sender too, so no push waits on it.
        let (content, queued) = ContentLink::new(remote);
        let _linked = ContentLinked::new(&sender, content);
        let mut sent = sender
            .send_content_written(piece_frame(&sender, remote))
            .await
            .expect("a content frame");
        let ack = sent.pop().expect("the link takes the frame");
        let (write, read) = tokio::io::duplex(16);
        drop(read);
        let (_protocol, protocol) = tokio::sync::watch::channel(None::<u32>);
        let writing = {
            let sender = sender.clone();
            tokio::spawn(async move {
                write_content(&sender, Box::new(write), remote, queued, protocol).await
            })
        };
        ack.await
            .expect_err("a stream that ended answers the sender too");
        let _ = writing.await;
    }

    /// A checkpoint's retirement question is asked again when a revocation arrives, though no
    /// workspace change came with it: the devices with the record's keys are counted under the
    /// revocations this copy holds.
    #[test]
    fn a_revocation_alone_asks_a_checkpoints_question_again() {
        let root = SigningKey::from_bytes(&[0x61; 32]);
        let roster = vec![device(&root, 0x62), device(&root, 0x63)];
        let link = link(&roster, RevocationList::new());
        let unchecked = vec![crate::store::UncheckedCheckpoint {
            app: "so.tilo.chat".into(),
            record: "lounge".into(),
            author: roster[0].0.verifying_key().to_bytes(),
            seq: 1,
        }];
        assert!(!link.retire_answered(&unchecked), "the question is asked");
        assert!(
            link.retire_answered(&unchecked),
            "and not asked again as the state stands"
        );
        // The authority's device carries the other one's revocation: revocations alone, no
        // change to the workspace's document.
        let hello = NeighbourMsg::IdentityHello {
            protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
            cert: Box::new(roster[0].1.clone()),
            revocations: vec![revocation(&root, roster[1].0.verifying_key().to_bytes())],
        };
        link.replica()
            .write(|peer| {
                peer.receive_from(
                    TransportOrigin::UntrustedPresence(roster[0].1.device_public_key),
                    hello,
                    tilo_clock::wall(),
                )
            })
            .unwrap();
        assert!(
            !link.retire_answered(&unchecked),
            "a revocation asks the checkpoint's question again"
        );
    }

    /// Three devices of one workspace, the first the device the tests link.
    fn three_devices() -> Vec<(SigningKey, DeviceCert)> {
        let root = SigningKey::from_bytes(&[0x47; 32]);
        vec![
            device(&root, 0x48),
            device(&root, 0x49),
            device(&root, 0x4a),
        ]
    }

    /// `member`'s access request to the workspace's group, its `delivery`th.
    fn access_request(member: &SigningKey, delivery: u64) -> NeighbourMsg {
        let group = tilo_desktop_model::WorkspaceId::parse(WORKSPACE).unwrap();
        NeighbourMsg::MlsAccessRequest {
            workspace: WORKSPACE.into(),
            request: Box::new(
                collab_types::MlsAccessRequestV1::signed(group, vec![1], 1, member).unwrap(),
            ),
            delivery,
        }
    }

    /// The access requests `out` holds, each with the device it goes out under.
    fn requests_sent(out: &mut broadcast::Receiver<Arc<Authored>>) -> Vec<Arc<Authored>> {
        let mut sent = Vec::new();
        while let Ok(authored) = out.try_recv() {
            if matches!(authored.message, NeighbourMsg::MlsAccessRequest { .. }) {
                sent.push(authored);
            }
        }
        sent
    }

    /// A host sends a member's governance frame on to its other links, never back to the link it
    /// came by: two hosts linked to each other do not hand it back and forth. A third host sends
    /// it on again under its own name, so the copy that comes round goes no further. The member's
    /// next delivery of the same request is bytes of its own, and goes out as the first did.
    #[tokio::test]
    async fn a_host_sends_a_members_request_on_once_and_never_back() {
        let roster = three_devices();
        let request = |delivery| access_request(&roster[1].0, delivery);
        let host = link(&roster, RevocationList::new());
        host.host();
        let mut out = host.0.outgoing.subscribe();
        let (member, other_host) = (roster[1].1.device_public_key, roster[2].1.device_public_key);
        host.admit(other_host, request(1), false).await;
        let sent = requests_sent(&mut out);
        assert_eq!(sent.len(), 1, "the request goes out on the host's links");
        assert!(
            already_theirs(&sent[0], other_host),
            "the request does not go back to the host it came from"
        );
        host.admit(member, request(1), false).await;
        host.admit(other_host, request(1), true).await;
        assert!(
            requests_sent(&mut out).is_empty(),
            "the request that came round goes no further"
        );
        host.admit(member, request(2), false).await;
        assert_eq!(
            requests_sent(&mut out).len(),
            1,
            "the member's next delivery goes out"
        );
    }

    /// A device hears a governance frame from every link that brings it, a host included: its
    /// channel service judges each copy by the device that brought it, so a copy from a device
    /// the workspace does not list yet leaves the next copy still to be taken in.
    #[tokio::test]
    async fn a_device_hears_a_key_frame_from_each_device_that_brings_it() {
        let roster = three_devices();
        let request = |delivery| access_request(&roster[1].0, delivery);
        for hosting in [false, true] {
            let device = link(&roster, RevocationList::new());
            if hosting {
                device.host();
            }
            let mut heard = device.0.heard.subscribe();
            let carriers = [roster[1].1.device_public_key, roster[2].1.device_public_key];
            for carrier in carriers {
                device.admit(carrier, request(1), false).await;
            }
            let mut authors = Vec::new();
            while let Ok(heard) = heard.try_recv() {
                if matches!(heard.message, NeighbourMsg::MlsAccessRequest { .. }) {
                    authors.push(heard.author);
                }
            }
            assert_eq!(authors, carriers, "hosting: {hosting}");
        }
    }

    /// A device that starts hosting sends on a governance frame it heard while it did not: it
    /// sent nothing on then, so nothing holds the frame back.
    #[tokio::test]
    async fn a_device_that_starts_hosting_sends_on_what_it_heard_before() {
        let roster = three_devices();
        let request = |delivery| access_request(&roster[1].0, delivery);
        let device = link(&roster, RevocationList::new());
        let mut out = device.0.outgoing.subscribe();
        let member = roster[1].1.device_public_key;
        device.admit(member, request(1), false).await;
        assert!(
            requests_sent(&mut out).is_empty(),
            "a member sends nothing on"
        );
        device.host();
        device.admit(member, request(1), false).await;
        assert_eq!(
            requests_sent(&mut out).len(),
            1,
            "the device sends the request on once it hosts"
        );
    }

    /// A copy reads the apps the workspace runs only from the host it dialled, in that host's own
    /// frame, and only where it keeps no store to read them from: apps any other device sends, or
    /// a device that dialled this one, are ignored.
    #[test]
    fn a_copy_reads_the_apps_only_its_host_tells_it() {
        let root = SigningKey::from_bytes(&[0x57; 32]);
        let roster = vec![device(&root, 0x58), device(&root, 0x59)];
        let (host, other) = (roster[0].1.device_public_key, roster[1].1.device_public_key);
        let plain = link(&roster, RevocationList::new());
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(
            directory.path().join("store"),
            crate::store::Appetite::StoreAll,
        );
        let stored = plain.with_store(Arc::new(store.unwrap()));
        let owner = crate::owner::open_file(&directory.path().join("joined.json")).unwrap();
        let copy = DirectSync(Arc::new(Inner {
            admission: Some(Admission {
                owner,
                workspace: tilo_desktop_model::WorkspaceId::parse(WORKSPACE).unwrap(),
            }),
            ..plain.copied()
        }));
        let release = crate::workspace_membership::AppRelease {
            app: "so.tilo.notes".into(),
            version: "1.0.0".into(),
            surface: hex::encode([3; 32]),
            package: "00".repeat(32),
            publisher: "00".repeat(32),
            payload: crate::workspace_membership::AppPayload::Tapp,
            ..crate::workspace_membership::AppRelease::default()
        };
        let apps = crate::WorkspaceApps::default()
            .installing(
                &release.app.clone(),
                Some(crate::InstalledApp {
                    release,
                    installed_by: hex::encode(root.verifying_key().to_bytes()),
                    installed_at_ns: 1,
                }),
            )
            .at(vec![[9; 32]]);
        let told = |from: [u8; 32]| Authored {
            from,
            message: apps.message(WORKSPACE),
            published: false,
        };
        let runs = |link: &DirectSync| link.read(|peer| !peer.apps().running().is_empty());

        stored.read_host_apps(host, &told(host), &Opening::new(true));
        assert!(!runs(&stored), "a copy that keeps a store reads its own");
        copy.read_host_apps(host, &told(other), &Opening::new(true));
        assert!(!runs(&copy), "apps another device sends on are ignored");
        copy.read_host_apps(other, &told(other), &Opening::new(false));
        assert!(
            !runs(&copy),
            "a device that dialled this one is not its host"
        );
        copy.read_host_apps(host, &told(host), &Opening::new(true));
        assert!(runs(&copy), "the host it dialled tells it the apps");
        assert_eq!(copy.read(|peer| peer.apps().heads().to_vec()), [[9; 32]]);
    }

    /// The state a tell asks for is the changes its device lacks: heads this
    /// device holds are answered none, and heads it cannot place — another
    /// epoch's, a history compacted past them — every change, so a device is
    /// never left behind.
    #[test]
    fn a_tell_is_answered_the_changes_its_device_lacks() {
        let root = SigningKey::from_bytes(&[0x77; 32]);
        let roster = vec![device(&root, 0x78), device(&root, 0x79)];
        let link = link(&roster, RevocationList::new());
        let all = link.read(|peer| peer.workspace_changes_since(&[]));
        assert!(!all.is_empty(), "a founded workspace has changes");

        let changes = |heads: &[automerge::ChangeHash]| -> usize {
            link.state_since(heads)
                .into_iter()
                .filter_map(|authored| match authored.message {
                    NeighbourMsg::SyncResp { changes, .. } => Some(changes.len()),
                    _ => None,
                })
                .sum()
        };
        let heads = link.read(StatePeer::workspace_heads).unwrap();
        assert_eq!(
            changes(&heads),
            0,
            "a device holding the heads lacks nothing"
        );
        assert_eq!(
            changes(&[automerge::ChangeHash([0x11; 32])]),
            all.len(),
            "heads this device cannot place are answered every change"
        );
    }

    /// A copy whose changes to the workspace's members no operation signed is refused, and the
    /// person hears why once, naming the device that sent it, through the hook the daemon sets.
    #[tokio::test]
    async fn a_refused_copy_of_unsigned_member_changes_is_told_to_the_person() {
        use automerge::transaction::Transactable as _;
        let (peer, owner_key, other_key, other, _) = crate::fixture::seeded();
        let workspace = peer.workspace_id().to_owned();
        let sender = other.device_public_key;
        // A row its own change writes with no operation, and an operation in a change after it.
        let mut doc = peer.admitted_workspace().unwrap().clone();
        let before = doc.get_heads();
        doc.put(automerge::ROOT, "name", "Renamed").unwrap();
        doc.commit();
        crate::members::op::tests_support::sign_into(
            &mut doc,
            &(other_key, other),
            1_000,
            Vec::new(),
        );
        doc.commit();
        let changes = doc
            .get_changes(&before)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect();
        let told = Arc::new(std::sync::Mutex::new(Vec::new()));
        let hook: Arc<Versions> = Arc::new({
            let told = Arc::clone(&told);
            move |device, notice| told.lock().unwrap().push((device, notice))
        });
        let id = WorkspaceId::parse(&workspace).unwrap();
        let link = DirectSync::new(peer, owner_key).announcing(hook);
        link.admit(sender, NeighbourMsg::SyncResp { changes, workspace }, false)
            .await;
        assert_eq!(*told.lock().unwrap(), [(sender, PeerNotice::Unsigned(id))]);
    }

    /// An ask for content from `from`, naming `requester` as its asker.
    fn want(from: [u8; 32], requester: [u8; 32], hash: &str) -> Authored {
        Authored {
            from,
            message: NeighbourMsg::DocumentContentWants {
                requester: peer_handle(&requester),
                cluster_id: WORKSPACE.into(),
                wants: vec![neighbour_wire::content::Wanted {
                    app_id: "files".into(),
                    hash: hash.into(),
                    have: Vec::new(),
                }],
            },
            published: false,
        }
    }

    /// A restarted reader dials while its previous link still holds a full
    /// queue of answers. The host must be able to answer it immediately.
    #[tokio::test]
    async fn a_reconnected_reader_does_not_wait_for_its_previous_link() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3), device(&root, 4)];
        let asker = roster[1].1.device_public_key;
        let sync = link(&roster, RevocationList::new());
        sync.host();
        let (old, mut backlog) = ContentLink::new(asker);
        let _old = ContentLinked::new(&sync, old);
        let (other, mut unrelated) = ContentLink::new(roster[2].1.device_public_key);
        let _other = ContentLinked::new(&sync, other);
        let answer = |hash| lacks(sync.device(), sync.device(), asker, hash).message;
        for _ in 0..LINK_CONTENT {
            sync.send_content(answer("aa")).await.unwrap();
        }
        let waiting = sync.content_room(asker);
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("the old link is full"),
            () = std::future::ready(()) => {}
        }

        let (new, mut current) = ContentLink::new(asker);
        let new = ContentLinked::new(&sync, new);
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            sync.send_content_in(waiting.await.unwrap(), answer("bb"))
                .await
                .unwrap();
            sync.send_content(answer("cc")).await.unwrap();
        })
        .await
        .expect("the old queue held up the reconnected reader");
        assert_eq!(current.try_recv().unwrap().0.message, answer("bb"));
        assert_eq!(current.try_recv().unwrap().0.message, answer("cc"));
        assert!(unrelated.try_recv().is_err());

        // The newer link can itself end as a duplicate. Its predecessor can
        // carry the device again without leaking answers to another reader.
        drop(new);
        for _ in 0..LINK_CONTENT {
            assert_eq!(backlog.try_recv().unwrap().0.message, answer("aa"));
        }
        sync.send_content(answer("dd")).await.unwrap();
        assert_eq!(backlog.try_recv().unwrap().0.message, answer("dd"));
        assert!(unrelated.try_recv().is_err());
    }

    /// A host can answer a member reading a tree on its own. The next member to
    /// connect is asked only for content the first could not get from the host.
    #[tokio::test]
    async fn a_late_link_is_asked_only_for_content_still_wanted() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3), device(&root, 4)];
        let asker = roster[1].1.device_public_key;
        let other = roster[2].1.device_public_key;
        let sync = link(&roster, RevocationList::new());
        sync.host();
        let (first, mut answers) = ContentLink::new(asker);
        let _first = ContentLinked::new(&sync, first);
        let admit = LinkAdmit {
            carries: Carries::OwnFrames,
            ..LinkAdmit::dialling()
        };
        let missing = blake3::hash(b"on another device").to_hex();
        for _ in 0..2 {
            sync.take_content(asker, &admit, want(asker, asker, &missing))
                .await;
        }
        for n in 0_u32..512 {
            let bytes = n.to_le_bytes();
            let hash = blake3::hash(&bytes).to_hex();
            let request = want(asker, asker, &hash);
            let mut answer = None;
            neighbour_wire::content::answer_each(
                &sync.device(),
                &asker,
                &request.message,
                |_, _, _| Some(bytes.to_vec()),
                |message| answer = Some(message),
            );
            sync.take_content(asker, &admit, request).await;
            sync.send_content_in(sync.content_room(asker).await.unwrap(), answer.unwrap())
                .await
                .unwrap();
            let (received, _, _) = answers.try_recv().unwrap();
            assert!(matches!(
                received.message,
                NeighbourMsg::DocumentContentPieces { .. }
            ));
        }
        let (late, mut asks) = ContentLink::new(other);
        let _late = ContentLinked::new(&sync, late);
        let (pending, _, _) = asks.try_recv().unwrap();
        assert_eq!(pending.message, want(asker, asker, &missing).message);
        assert!(
            asks.try_recv().is_err(),
            "the host already answered the rest"
        );
    }

    /// A partial reply and content with the same hash in another app still need a holder.
    #[tokio::test]
    async fn a_late_link_gets_the_unanswered_part_of_a_mixed_ask() {
        use neighbour_wire::content::{PIECE_BYTES, Wanted, answer_each};

        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3), device(&root, 4)];
        let asker = roster[1].1.device_public_key;
        let other = roster[2].1.device_public_key;
        let sync = link(&roster, RevocationList::new());
        sync.host();
        let (first, mut answers) = ContentLink::new(asker);
        let _first = ContentLinked::new(&sync, first);
        let bytes = vec![7; PIECE_BYTES + 1];
        let hash = blake3::hash(&bytes).to_hex();
        let mut request = want(asker, asker, &hash);
        let NeighbourMsg::DocumentContentWants { wants, .. } = &mut request.message else {
            panic!("expected a request")
        };
        wants.push(Wanted {
            app_id: "another".into(),
            hash: hash.to_string(),
            have: Vec::new(),
        });
        let mut reply = None;
        answer_each(
            &sync.device(),
            &asker,
            &request.message,
            |app, _, _| (app == "files").then(|| bytes.clone()),
            |message| {
                if matches!(message, NeighbourMsg::DocumentContentPieces { .. }) {
                    reply = Some(message);
                }
            },
        );
        let reply = reply.unwrap();
        let mut partial = reply.clone();
        let NeighbourMsg::DocumentContentPieces { pieces, .. } = &mut partial else {
            panic!("expected the two pieces")
        };
        assert_eq!(pieces.len(), 2);
        pieces.pop();
        let admit = LinkAdmit {
            carries: Carries::OwnFrames,
            ..LinkAdmit::dialling()
        };
        sync.take_content(asker, &admit, request.clone()).await;
        sync.send_content(partial).await.unwrap();
        answers.try_recv().unwrap();
        {
            let (late, mut asks) = ContentLink::new(other);
            let _late = ContentLinked::new(&sync, late);
            assert_eq!(asks.try_recv().unwrap().0.message, request.message);
        }
        sync.take_content(asker, &admit, request).await;
        sync.send_content(reply).await.unwrap();
        answers.try_recv().unwrap();
        let (late, mut asks) = ContentLink::new(other);
        let _late = ContentLinked::new(&sync, late);
        let (pending, _, _) = asks.try_recv().unwrap();
        let NeighbourMsg::DocumentContentWants { wants, .. } = pending.message else {
            panic!("expected the unanswered request")
        };
        assert!(matches!(wants.as_slice(), [left] if left.app_id == "another"));
        assert!(asks.try_recv().is_err());
    }

    /// Each content frame a link brings is judged on its own: a stranger's ask,
    /// and one a member sends in another device's name, are refused, and the
    /// member's own ask beside them reaches the device's readers all the same.
    #[tokio::test]
    async fn a_content_frame_refused_leaves_the_others_on_the_link_as_they_were() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3)];
        let member = roster[1].1.device_public_key;
        let stranger = SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes();
        let sync = link(&roster, RevocationList::new());
        let mut reader = sync.reader();
        // A link from a device that keeps no copy of the workspace carries its
        // own frames alone.
        let admit = LinkAdmit {
            carries: Carries::OwnFrames,
            ..LinkAdmit::dialling()
        };

        // A host carries its members' frames on: one whose author is no device
        // of the workspace is refused all the same.
        sync.take_content(
            member,
            &LinkAdmit::dialling(),
            want(stranger, stranger, "aa"),
        )
        .await;
        sync.take_content(member, &admit, want(member, stranger, "bb"))
            .await;
        sync.take_content(member, &admit, want(member, member, "cc"))
            .await;

        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), reader.recv())
            .await
            .expect("the member's own ask reaches the reader")
            .expect("the link is up");
        assert!(
            matches!(
                &heard.message,
                NeighbourMsg::DocumentContentWants { wants, .. }
                    if wants.iter().any(|wanted| wanted.hash == "cc")
            ),
            "the member's own ask is what arrived"
        );
        assert_eq!(heard.author, member);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), reader.recv())
                .await
                .is_err(),
            "neither refused ask reached the reader"
        );
    }

    /// A link this side accepted passes another device's frame only while its own device keeps
    /// the workspace, read as each frame comes: a device that keeps none of it (a hosted
    /// environment) passes its own frames alone, and one named a keeper passes the others' too.
    #[test]
    fn a_link_passes_others_frames_only_while_its_device_keeps_the_workspace() {
        let remote = [3; 32];
        let other = [4; 32];
        let accepted = LinkAdmit {
            carries: Carries::OthersWhileKept,
            ..LinkAdmit::dialling()
        };
        let own = want(remote, remote, "own");
        let theirs = want(remote, other, "theirs");
        assert!(
            accepted.permits(remote, &own, || false),
            "its own frame passes"
        );
        assert!(
            !accepted.permits(remote, &theirs, || false),
            "another device's frame from a device that keeps nothing is refused"
        );
        assert!(
            accepted.permits(remote, &theirs, || true),
            "a device that keeps the workspace passes the others' frames on"
        );
    }

    /// A member's word that it lacks `hash`, from `from` as `responder`, to the
    /// ask `requester` made.
    fn lacks(from: [u8; 32], responder: [u8; 32], requester: [u8; 32], hash: &str) -> Authored {
        Authored {
            from,
            message: NeighbourMsg::DocumentContentLacks {
                responder: peer_handle(&responder),
                requester: peer_handle(&requester),
                app_id: "files".into(),
                cluster_id: WORKSPACE.into(),
                hash: hash.into(),
            },
            published: false,
        }
    }

    /// A host asks its members for content as the device its server is, which
    /// is not always the key its links sign with: a member's answer to that ask
    /// reaches the host's readers, which take the answers to their own asks.
    /// An answer a member sends in another device's name is refused.
    #[tokio::test]
    async fn a_members_answer_reaches_whoever_on_the_host_asked_for_it() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3), device(&root, 4)];
        let member = roster[1].1.device_public_key;
        let other = roster[2].1.device_public_key;
        // The host's server asks under a key of its own, not its link's.
        let server = SigningKey::from_bytes(&[5; 32]).verifying_key().to_bytes();
        let sync = link(&roster, RevocationList::new());
        let mut reader = sync.reader();
        let admit = LinkAdmit {
            carries: Carries::OwnFrames,
            ..LinkAdmit::dialling()
        };

        sync.take_content(member, &admit, lacks(member, other, server, "aa"))
            .await;
        sync.take_content(member, &admit, lacks(member, member, server, "bb"))
            .await;

        let heard = tokio::time::timeout(std::time::Duration::from_secs(5), reader.recv())
            .await
            .expect("the member's answer reaches the host's readers")
            .expect("the link is up");
        assert!(
            matches!(&heard.message, NeighbourMsg::DocumentContentLacks { hash, .. } if hash == "bb"),
            "the member's own answer is what arrived"
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), reader.recv())
                .await
                .is_err(),
            "the answer sent in another member's name reached no reader"
        );
    }

    /// A revocation refuses the device of the root that signed it, and no
    /// other: another root's entry naming the same key leaves the device a
    /// device of the workspace's.
    #[test]
    fn a_revocation_refuses_only_the_device_its_own_root_certified() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3)];
        let member = roster[1].1.clone();
        let stranger = SigningKey::from_bytes(&[7; 32]);

        let mut theirs = RevocationList::new();
        theirs
            .insert(revocation(&stranger, member.device_public_key))
            .unwrap();
        let sync = link(&roster, theirs);
        assert_eq!(
            sync.admits(member.device_public_key, false),
            Ok(()),
            "a stranger's entry refuses nothing of the member's device"
        );
        assert_eq!(
            sync.admits(
                SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes(),
                false
            ),
            Err("the device is not in the workspace roster".to_owned())
        );

        // The member's own root's entry is what refuses it.
        assert!(
            sync.0
                .replica
                .write(|peer| {
                    peer.governance_mut().publish_member_revocations(
                        &[revocation(&root, member.device_public_key)],
                        &roster[0].0,
                        tilo_clock::wall(),
                    )
                })
                .unwrap()
        );
        assert_eq!(
            sync.admits(member.device_public_key, false),
            Err("the device is revoked".to_owned())
        );
    }

    /// A device whose key its person's root retired is told so with the entry
    /// the root signed, which it keeps as an announced revocation and so lets a
    /// server that was away retire itself. A key lost, stolen or compromised is
    /// told only that it is not a member: the entry names why, and the reason
    /// is the person's.
    #[test]
    fn a_retired_device_is_told_the_entry_that_retired_it() {
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3)];
        let member = roster[1].1.clone();
        for (reason, told) in [
            (RevocationReason::Retired, true),
            (RevocationReason::Lost, false),
            (RevocationReason::Stolen, false),
            (RevocationReason::Compromised, false),
        ] {
            let mut entry = revocation(&root, member.device_public_key);
            entry.reason = reason;
            entry.signature = [0; 64];
            sign_revocation_entry(&mut entry, &root).unwrap();
            // The replica held the device before its root revoked it, and
            // carries the entry its governance was sent: a replica is never
            // made over a roster that holds a revoked device.
            let sync = link(&roster, RevocationList::new());
            assert!(
                sync.0
                    .replica
                    .lock()
                    .governance_mut()
                    .publish_member_revocations(
                        std::slice::from_ref(&entry),
                        &roster[0].0,
                        tilo_clock::wall(),
                    )
                    .unwrap()
            );
            let Err(said) = sync.admits(member.device_public_key, false) else {
                panic!("a revoked device is refused");
            };
            assert_eq!(said, "the device is revoked");
            match (told, sync.refusal_to(member.device_public_key, said)) {
                (true, Refusal::Revoked(entry)) => {
                    assert_eq!(entry.reason, RevocationReason::Retired);
                }
                (false, Refusal::NotAMember(said)) => assert_eq!(said, "the device is revoked"),
                (_, other) => panic!("{reason:?} is told {other:?}"),
            }
        }
        // Retired, then reported stolen, both carried: the device is told only that it is not
        // a member, as a stolen one is.
        let entry = |reason, at_ns| {
            let mut entry = revocation(&root, member.device_public_key);
            entry.reason = reason;
            entry.revoked_at_ns = at_ns;
            entry.signature = [0; 64];
            sign_revocation_entry(&mut entry, &root).unwrap();
            entry
        };
        let sync = link(&roster, RevocationList::new());
        sync.0
            .replica
            .lock()
            .governance_mut()
            .publish_member_revocations(
                &[
                    entry(RevocationReason::Retired, 1_000),
                    entry(RevocationReason::Stolen, 2_000),
                ],
                &roster[0].0,
                tilo_clock::wall(),
            )
            .unwrap();
        assert!(matches!(
            sync.refusal_to(member.device_public_key, "the device is revoked".to_owned()),
            Refusal::NotAMember(_)
        ));
    }

    /// The record the live write is about: its app, and its name.
    const APP: &str = "test.app";
    const RECORD: &str = "tab:1";

    /// A write the other device sent live while this one still reads the
    /// history written before it waits for that history: the author's writes
    /// to a record apply in the order the author wrote them, even where the
    /// later one does not build on the earlier.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_live_write_waits_for_the_history_written_before_it() {
        use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
        use collab_types::CommitNamed as _;
        let root = SigningKey::from_bytes(&[1; 32]);
        let roster = [device(&root, 2), device(&root, 3)];
        let mut record = AutoCommit::new();
        record.put(ROOT, "start", "here").unwrap();
        record.commit_edit("fixture", "start", &root.verifying_key().to_bytes());
        let directory = tempfile::tempdir().unwrap();
        let host = link(&roster, RevocationList::new()).with_store(Arc::new(
            Store::open(directory.path(), crate::store::Appetite::StoreAll).unwrap(),
        ));
        // The record and its writes, sealed under the keys its members hold.
        let keys = key_group::KeyGroup::create(
            collab_types::WorkspaceId::parse(WORKSPACE).unwrap(),
            key_group::MemberKey::generate("member").unwrap(),
        )
        .unwrap()
        .content_keys()
        .unwrap();
        let artifact = collab_types::document_artifact_id(APP, WORKSPACE, RECORD);
        let seal = |plaintext: &[u8]| {
            keys.seal_content(
                artifact,
                collab_types::ContentRetention::of_frame(plaintext),
                plaintext,
            )
            .map_err(|error| error.to_string())
        };
        host.publish(|host| {
            host.publication_mut().publish_sealed_checkpoint(
                APP,
                RECORD,
                record.save(),
                &mut { seal },
                &roster[0].0,
                tilo_clock::wall(),
            )
        })
        .unwrap();
        let member = DirectSync::new(
            StatePeer::from_join(
                WORKSPACE,
                roster[0].1.clone(),
                roster.iter().map(|(_, cert)| cert.clone()).collect(),
                &[],
                tilo_clock::wall(),
            )
            .unwrap(),
            roster[1].0.clone(),
        );
        let state = host.catch_up(true).unwrap();
        // Two writes on the record as the member's history has it, neither
        // built on the other.
        let mut edit = |field: &str, actor: u8| {
            let mut edit = record
                .fork()
                .with_actor(automerge::ActorId::from(vec![actor; 16]));
            let heads = edit.get_heads();
            edit.put(ROOT, field, "written").unwrap();
            edit.commit_edit("fixture", field, &root.verifying_key().to_bytes());
            edit.save_after(&heads)
        };
        let (first, second) = (edit("first", 4), edit("second", 5));
        let publish = |bytes: Vec<u8>| {
            host.publish(|host| {
                host.publication_mut().publish_sealed_incremental(
                    APP,
                    RECORD,
                    bytes,
                    &mut { seal },
                    &roster[0].0,
                    tilo_clock::wall(),
                )
            })
            .unwrap()
        };
        let (first, second) = (publish(first), publish(second));

        takes_a_live_write_after_the_history(&member, host.device(), state, first, second, &keys)
            .await;
    }

    /// The member takes the history in as one link read it, while the host sends the later write
    /// live first: every write applies, in the order its author wrote them.
    async fn takes_a_live_write_after_the_history(
        member: &DirectSync,
        host_device: [u8; 32],
        state: Vec<Authored>,
        first: NeighbourMsg,
        second: NeighbourMsg,
        keys: &key_group::ContentKeys,
    ) {
        use automerge::{AutoCommit, ROOT, ReadDoc as _};
        // The later write comes live before the member has read the history that holds the
        // earlier one.
        let (live, frames) = tokio::sync::mpsc::channel(1);
        live.try_send(Authored {
            from: host_device,
            message: second,
            published: false,
        })
        .unwrap();
        let (in_hand, history) = watch::channel(false);
        let (asks, _asked) = tokio::sync::mpsc::unbounded_channel();
        let reading_history = async {
            for authored in state {
                member.admit(authored.from, authored.message, true).await;
            }
            member.admit(host_device, first, true).await;
            in_hand.send_replace(true);
            drop(live);
        };
        let admit = LinkAdmit::dialling();
        let opening = Opening::new(false);
        tokio::join!(
            member.admit_in_order(host_device, &asks, None, frames, history, &admit, &opening),
            reading_history
        );

        let mut open = |op: &collab_types::SignedOp| {
            let metadata = op.encryption.ok_or("not sealed")?;
            let ciphertext =
                collab_types::sealed_ciphertext(op).map_err(|error| error.to_string())?;
            keys.open_content(op.artifact, &metadata, &ciphertext)
                .map(|plaintext| plaintext.to_vec())
                .map_err(|error| error.to_string())
        };
        let opened = member.read(|member| {
            member
                .publication()
                .opened_document(APP, RECORD, &mut open)
                .unwrap()
                .unwrap()
        });
        let held = AutoCommit::load(&opened.document).unwrap();
        for field in ["start", "first", "second"] {
            assert!(
                held.get(ROOT, field).unwrap().is_some(),
                "the member holds the {field} write"
            );
        }
    }

    /// A member device of an administrator that does not keep the workspace must
    /// not send workspace governance or other devices' retained history in
    /// `catch_up`, because the keeping host refuses every frame authored by
    /// another device from a non-keeping link (`LinkAdmit::permits`).
    #[test]
    fn a_non_keeping_member_catch_up_does_not_send_other_devices_history() {
        let root = SigningKey::from_bytes(&[0x61; 32]);
        let host_entry = device(&root, 0x62);
        let member_entry = device(&root, 0x63);
        let roster = vec![host_entry.clone(), member_entry.clone()];
        let host_key = host_entry.0.clone();
        let member_key = member_entry.0;

        let host_link = link(&roster, RevocationList::new());
        let hint = tilo_workspace_join::sign_transport_hint(
            "iroh",
            "host-addr",
            host_entry.1.clone(),
            [7; 32],
            &host_key,
        )
        .unwrap();
        let gov = {
            let mut replica = host_link.0.replica.lock();
            assert!(
                replica
                    .governance_mut()
                    .author_keeping_device(&hint, &host_key, tilo_clock::wall())
                    .unwrap()
            );
            replica.workspace_message()
        };

        let mut member_peer = StatePeer::from_join(
            WORKSPACE,
            host_entry.1.clone(),
            roster.iter().map(|(_, cert)| cert.clone()).collect(),
            &[],
            tilo_clock::wall(),
        )
        .unwrap();
        member_peer
            .receive_from(
                TransportOrigin::ServerDelta(host_entry.1.device_public_key),
                gov,
                tilo_clock::wall(),
            )
            .unwrap();

        let member_link = DirectSync::new(member_peer, member_key);

        let host_catch_up = host_link.catch_up(true).unwrap();
        assert!(
            host_catch_up
                .iter()
                .any(|a| matches!(a.message, NeighbourMsg::SyncResp { .. })),
            "the keeping host sends workspace governance in catch_up"
        );

        let member_catch_up = member_link.catch_up(true).unwrap();
        assert_eq!(
            member_catch_up.len(),
            1,
            "a non-keeping member sends only its IdentityHello in catch_up, not governance or other devices' history"
        );
        assert!(matches!(
            member_catch_up[0].message,
            NeighbourMsg::IdentityHello { .. }
        ));
    }
}
