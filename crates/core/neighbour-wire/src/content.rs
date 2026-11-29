//! Content a record references and a device lacks (a picture, by its hash),
//! asked of the workspace on its presence as every device asks. The host and
//! any member keeping it answer the asker alone, in pieces. Only pieces of
//! content the device asked for are kept, and the assembled bytes are handed
//! on only when they hash to what was asked for.
//!
//! Every key holder answers such requests ([`answer`]), host or page, from
//! what it keeps: a file a visitor posted from a page is only there until the
//! workspace's host has asked for its own copy, and an app surface is one
//! device's until the workspace has it too.
//!
//! An ask names many contents ([`asks`]), and an answer carries the pieces of
//! many in one frame ([`Packer`]): a tree of small files crosses in frames of
//! about a megabyte rather than one frame a file.
//!
//! A piece can be lost on the way — an answer that does not fit a session's
//! outbound queue is dropped — so an answer carries at most
//! [`PIECES_PER_ANSWER`] of the pieces of one content the asker lacks, and an asker that
//! stops receiving asks again within [`PIECE_PATIENCE_MS`], naming what it
//! holds so the next answer carries the pieces still missing
//! ([`ContentWants::reask`]). Large content therefore crosses the network in
//! windows that never fill a queue, and one dropped piece costs a re-ask
//! rather than the rest of the transfer.

use std::collections::BTreeMap;

/// Largest content one reference names, as the workspace's hosts keep it.
pub const MAX_CONTENT_BYTES: u64 = 64 * 1024 * 1024;
/// Most bytes one piece carries.
pub const PIECE_BYTES: usize = 192 * 1024;
/// How long an unanswered request keeps collecting pieces, and how long
/// before the same content is asked of the workspace again.
pub const WANT_TTL_MS: u64 = 60_000;
/// Requests open at once; past it, the oldest goes.
const MAX_OPEN_WANTS: usize = 256;
/// How long a piece of content being gathered waits for the next one before
/// the asker asks again: a piece a peer's outbound queue dropped leaves the
/// content short, and asking again within this bound of the last piece that
/// arrived is what completes it — and what brings the next window of a large
/// file once the window before it is in. It bounds a transfer that stopped,
/// so it is long enough for one piece still travelling to arrive, and far
/// shorter than [`WANT_TTL_MS`], which only bounds asking for content that
/// never started arriving.
pub const PIECE_PATIENCE_MS: u64 = 1_000;
/// The longest a re-ask waits between attempts, however long a transfer
/// keeps failing.
const REASK_CAP_MS: u64 = 5_000;
/// How long content a device said it lacks waits for that device to hand it
/// over before it is asked again, at first; each silence doubles it up to
/// [`LACKED_CAP_MS`]. Asking again finds a holder whose answer was lost.
pub const LACKED_PATIENCE_MS: u64 = 2_000;
/// The longest content a device said it lacks waits between asks.
const LACKED_CAP_MS: u64 = 30_000;
/// Pieces one answer carries: 64 pieces is 12 MiB, a quarter of the 256 frames
/// a session's outbound queue holds, so a burst of content leaves room for
/// the presence, deltas and answers travelling beside it.
pub const PIECES_PER_ANSWER: usize = 64;
/// Contents one ask names at most: an asker that wants more sends more asks.
pub const WANTS_PER_ASK: usize = 256;
/// Bytes of pieces one answer carries at most: the pieces of many small files
/// travel together, so a frame's own cost (its queueing, encoding, reading and
/// admission at both ends) is paid once per megabyte rather than once per
/// piece. A link carried 16 KiB pieces one to a frame at 154 MB/s and 192 KiB
/// ones at 221 MB/s, measured on one machine: the cost was the frames.
pub const ANSWER_BYTES: usize = 1024 * 1024;

/// One content an ask names: a record of `app_id` references it by its BLAKE3
/// `hash`, and `have` is what the asker holds of it already, which an answer
/// leaves out.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Wanted {
    pub app_id: String,
    pub hash: String,
    pub have: Vec<Span>,
}

/// One bounded piece of content an answer carries: `bytes` start at `offset`
/// of the `total`-byte content of a record of `app_id`, named by `hash`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Piece {
    pub app_id: String,
    pub hash: String,
    pub total: u64,
    pub offset: u64,
    /// As one byte string: a sequence of `u8` decodes byte by byte, the larger
    /// part of what a piece costs to receive. Postcard writes both alike.
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

/// One content a host says it keeps ([`crate::NeighbourMsg::DocumentContentKeptMany`]): a
/// record of `app_id` references it by its BLAKE3 `hash`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Kept {
    pub app_id: String,
    pub hash: String,
}

/// The most contents one [`crate::NeighbourMsg::DocumentContentKeptMany`] names, so a frame
/// answering a folder of files stays well within what a link carries in one frame.
pub const KEPT_PER_FRAME: usize = 1024;

/// How long a want that got nothing waits before it is asked again, after
/// `reasks` asks that brought no piece: the first wait is
/// [`PIECE_PATIENCE_MS`], and each failed ask doubles it up to
/// [`REASK_CAP_MS`]. An asker that waits for content any holder said it
/// lacks asks again after this, naming what it holds, because a holder may
/// keep the bytes a moment later.
#[must_use]
pub fn patience_ms(reasks: u32) -> u64 {
    PIECE_PATIENCE_MS
        .saturating_mul(1_u64 << reasks.min(4))
        .min(REASK_CAP_MS)
}

/// The pieces an answer to an ask carries: at most [`PIECES_PER_ANSWER`] of
/// the content's [`PIECE_BYTES`]-long pieces, in order, leaving out what
/// `have`, the stretches of bytes the asker holds, already covers. A piece is
/// a stretch of `bytes` an answer sends whole.
#[must_use]
pub fn answer_pieces(bytes: &[u8], have: &[Span]) -> Vec<Span> {
    let mut pieces = Vec::new();
    for (index, chunk) in bytes.chunks(PIECE_BYTES).enumerate() {
        if pieces.len() >= PIECES_PER_ANSWER {
            break;
        }
        let offset = u64::try_from(index.saturating_mul(PIECE_BYTES)).unwrap_or(u64::MAX);
        let len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if holds(have, offset, len) {
            continue;
        }
        pieces.push(Span { offset, len });
    }
    pieces
}

/// A run of content bytes: `len` bytes from `offset`. What an asker already
/// holds of what it asks for, so an answer carries only what it lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Span {
    pub offset: u64,
    pub len: u64,
}

/// Whether `spans`, what an asker holds of content, carry the `len` bytes at
/// `offset` in full: what an answer leaves out.
#[must_use]
pub fn holds(spans: &[Span], offset: u64, len: u64) -> bool {
    Span::covering(spans, offset, len).is_some()
}

impl Span {
    const fn end(self) -> u64 {
        self.offset.saturating_add(self.len)
    }

    /// One piece's `len` bytes at `offset`, or `None` for a piece no span
    /// carries in full.
    fn covering(spans: &[Span], offset: u64, len: u64) -> Option<Self> {
        let end = offset.checked_add(len)?;
        spans
            .iter()
            .find(|span| span.offset <= offset && end <= span.end())
            .map(|_| Self {
                offset,
                len: end.saturating_sub(offset),
            })
    }
}

/// Content this device asked a workspace for, and the pieces of it that came.
struct Want<T> {
    /// What the asker names the request by (the record it is for).
    tag: T,
    app_id: String,
    cluster_id: String,
    asked_ms: u64,
    /// When the last piece arrived, and when the last ask went out: what says
    /// whether a transfer stalled and how long to wait before asking again.
    last_piece_ms: u64,
    reasks: u32,
    total: Option<u64>,
    pieces: BTreeMap<u64, Vec<u8>>,
    /// A device asked said it keeps none of the content, and the asker
    /// counts on what was lacking following once a device keeps it
    /// ([`ContentWants::lacks`]): such a want is asked again at once on word
    /// that a holder may have it ([`ContentWants::wake`]), and otherwise only
    /// after a long silence ([`LACKED_PATIENCE_MS`]), in case the holder's
    /// answer was lost.
    lacked: bool,
    /// Woken: asked again by the next [`ContentWants::reask`], however
    /// recently it was asked.
    woken: bool,
    /// The pieces new to the asker that arrived since it last asked: an
    /// answer carries [`PIECES_PER_ANSWER`] at most, so once that many came
    /// the asker asks for the next of a large file at once.
    fresh_since_ask: usize,
}

impl<T> Want<T> {
    /// Whether the pieces cover the content end to end.
    fn whole(&self) -> bool {
        let Some(total) = self.total else {
            return false;
        };
        let mut end = 0_u64;
        for (offset, piece) in &self.pieces {
            if *offset != end {
                return false;
            }
            end = end.saturating_add(u64::try_from(piece.len()).unwrap_or(u64::MAX));
        }
        end == total
    }

    /// The whole content once its pieces cover it, end to end.
    fn assembled(&self) -> Option<Vec<u8>> {
        if !self.whole() {
            return None;
        }
        let total = self.total?;
        let mut bytes = Vec::with_capacity(usize::try_from(total).ok()?);
        for piece in self.pieces.values() {
            bytes.extend_from_slice(piece);
        }
        Some(bytes)
    }

    /// What the asker holds of the content, as the runs of bytes that arrived:
    /// the pieces it keeps, each with the offset it starts at.
    fn have(&self) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::with_capacity(self.pieces.len());
        for (offset, piece) in &self.pieces {
            let len = u64::try_from(piece.len()).unwrap_or(u64::MAX);
            match spans.last_mut() {
                Some(last) if last.end() == *offset => last.len = last.len.saturating_add(len),
                _ => spans.push(Span {
                    offset: *offset,
                    len,
                }),
            }
        }
        spans
    }

    /// How long this want waits for its next piece before asking again: the
    /// first wait is the patience of a transfer that started, and each failed
    /// ask doubles it up to [`REASK_CAP_MS`].
    fn patience_ms(&self) -> u64 {
        patience_ms(self.reasks)
    }

    /// Whether the want went unanswered past [`WANT_TTL_MS`] at `now_ms`:
    /// neither a piece nor word that a device lacks it arrived, so the ask or
    /// its answer was lost on the way.
    fn lapsed(&self, now_ms: u64) -> bool {
        !self.lacked && !self.woken && now_ms.saturating_sub(self.asked_ms) >= WANT_TTL_MS
    }

    /// Whether the want waits for what was lacking to follow: a device said
    /// it keeps none and nothing of it arrived.
    fn waits_for_holder(&self) -> bool {
        self.lacked && self.pieces.is_empty() && !self.woken
    }

    /// How long a silence lasts before this want is asked again: a want a
    /// device said it lacks waits for that device to hand it over, so only a
    /// holder's answer that was lost needs asking again, and that is rare.
    fn silence_ms(&self) -> u64 {
        if self.waits_for_holder() {
            LACKED_PATIENCE_MS
                .saturating_mul(1_u64 << self.reasks.min(4))
                .min(LACKED_CAP_MS)
        } else {
            self.patience_ms()
        }
    }
}

/// Content whose whole, verified bytes arrived.
pub struct Arrived<T> {
    /// What the request was named by.
    pub tag: T,
    /// The content's address, lowercase BLAKE3 hex.
    pub hash: String,
    /// The content itself.
    pub bytes: Vec<u8>,
}

/// Content whose pieces all arrived, not yet checked against its address: checked
/// ([`Self::verified`]) apart from whatever lock keeps the wants, since hashing a large file
/// takes a while and every other piece waits on that lock meanwhile.
pub struct Assembled<T> {
    tag: T,
    hash: String,
    bytes: Vec<u8>,
}

impl<T> Assembled<T> {
    /// The content, when its bytes are the ones its address names.
    #[must_use]
    pub fn verified(self) -> Option<Arrived<T>> {
        (blake3::hash(&self.bytes).to_hex().as_str() == self.hash).then_some(Arrived {
            tag: self.tag,
            hash: self.hash,
            bytes: self.bytes,
        })
    }
}

/// A want asked again ([`ContentWants::reask`]): what goes in an ask to
/// workspace `cluster_id` ([`asks`]), named by the `tag` it was asked with.
pub struct Reasked<T> {
    pub tag: T,
    pub cluster_id: String,
    pub wanted: Wanted,
}

/// The asks device `device` sends workspace `cluster_id` for `wanted`, at
/// most [`WANTS_PER_ASK`] contents each.
#[must_use]
pub fn asks(
    device: &[u8; 32],
    cluster_id: &str,
    wanted: impl IntoIterator<Item = Wanted>,
) -> Vec<Vec<u8>> {
    let mut wanted = wanted.into_iter().peekable();
    let mut asks = Vec::new();
    while wanted.peek().is_some() {
        let wants: Vec<Wanted> = wanted.by_ref().take(WANTS_PER_ASK).collect();
        asks.push(
            crate::NeighbourMsg::DocumentContentWants {
                requester: crate::peer_handle(device),
                cluster_id: cluster_id.to_owned(),
                wants,
            }
            .frame(),
        );
    }
    asks
}

/// The content requests this device has open, by hash.
pub struct ContentWants<T> {
    wants: BTreeMap<String, Want<T>>,
    /// Requests open at once; past it, the oldest goes.
    room: usize,
    /// An answer's last piece arrived for content still short since
    /// [`Self::take_continued`] last looked: its next pieces are asked for
    /// by the next [`Self::reask`].
    continued: bool,
}

impl<T> Default for ContentWants<T> {
    fn default() -> Self {
        Self::with_room(MAX_OPEN_WANTS)
    }
}

impl<T> ContentWants<T> {
    /// Requests that keep at most `room` open at once: an asker that asks
    /// for a whole tree's content at once keeps room for all of it, so an
    /// answer that follows later still finds its request.
    #[must_use]
    pub fn with_room(room: usize) -> Self {
        Self {
            wants: BTreeMap::new(),
            room: room.max(1),
            continued: false,
        }
    }

    /// Whether one more request fits without the oldest going: an asker that
    /// must not lose a request it made asks for more only while this holds.
    #[must_use]
    pub fn has_room(&self) -> bool {
        self.wants.len() < self.room
    }

    /// Take the requests that went unanswered past [`WANT_TTL_MS`] at
    /// `now_ms`, their tags: the ask or its answer was lost on the way, and
    /// [`Self::reask`] drops them too, so an asker that still needs the
    /// content asks afresh.
    pub fn lapsed(&mut self, now_ms: u64) -> Vec<T> {
        let (lapsed, open): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut self.wants)
            .into_iter()
            .partition(|(_, want)| want.lapsed(now_ms) && !want.whole());
        self.wants = open;
        lapsed.into_values().map(|want| want.tag).collect()
    }

    /// What this device asks workspace `cluster_id` for content `hash` a record
    /// of `app_id` references with, named `tag`, to go out in an ask with others
    /// ([`asks`]); `None` when it was asked for within `WANT_TTL_MS`, or when a
    /// device said it lacks it and the asker waits for it to follow
    /// ([`Self::lacks`]).
    pub fn ask(
        &mut self,
        tag: T,
        (app_id, cluster_id): (&str, &str),
        hash: &str,
        now_ms: u64,
    ) -> Option<Wanted> {
        let hash = hash.to_ascii_lowercase();
        if self.wants.get(&hash).is_some_and(|want| {
            now_ms.saturating_sub(want.asked_ms) < WANT_TTL_MS || want.waits_for_holder()
        }) {
            return None;
        }
        if self.wants.len() >= self.room
            && !self.wants.contains_key(&hash)
            && let Some(oldest) = self
                .wants
                .iter()
                .min_by_key(|(_, want)| want.asked_ms)
                .map(|(hash, _)| hash.clone())
        {
            self.wants.remove(&oldest);
        }
        let wanted = Wanted {
            app_id: app_id.to_owned(),
            hash: hash.clone(),
            have: Vec::new(),
        };
        self.wants.insert(
            hash,
            Want {
                tag,
                app_id: app_id.to_owned(),
                cluster_id: cluster_id.to_owned(),
                asked_ms: now_ms,
                last_piece_ms: now_ms,
                reasks: 0,
                total: None,
                pieces: BTreeMap::new(),
                lacked: false,
                woken: false,
                fresh_since_ask: 0,
            },
        );
        Some(wanted)
    }

    /// Take `frame` when it is word, addressed to device `device`, that the
    /// responder keeps none of content this device asked for; whether it
    /// was. The device that said so hands the content over once it keeps
    /// it, so from here on the want is asked again at once only when
    /// [`Self::wake`] says a holder may have it, and otherwise after a long
    /// silence ([`LACKED_PATIENCE_MS`]). Only an asker whose responders hand
    /// over what they lacked takes these.
    pub fn lacks(&mut self, device: &[u8; 32], frame: &[u8]) -> bool {
        crate::NeighbourMsg::decode(frame).is_ok_and(|message| self.lacks_in(device, &message))
    }

    /// [`Self::lacks`], of a frame decoded already.
    pub fn lacks_in(&mut self, device: &[u8; 32], message: &crate::NeighbourMsg) -> bool {
        let Some(hash) = self.lacking(device, message) else {
            return false;
        };
        if let Some(want) = self.wants.get_mut(&hash) {
            want.lacked = true;
        }
        true
    }

    /// Whether `frame` is word, addressed to device `device`, that the
    /// responder keeps none of content this device asked for
    /// ([`Self::lacks`]).
    #[must_use]
    pub fn awaits(&self, device: &[u8; 32], frame: &[u8]) -> bool {
        crate::NeighbourMsg::decode(frame).is_ok_and(|message| self.awaits_in(device, &message))
    }

    /// [`Self::awaits`], of a frame decoded already.
    #[must_use]
    pub fn awaits_in(&self, device: &[u8; 32], message: &crate::NeighbourMsg) -> bool {
        self.lacking(device, message).is_some()
    }

    /// The hash of the want `message`, word addressed to `device` that the
    /// responder lacks it, is about.
    fn lacking(&self, device: &[u8; 32], message: &crate::NeighbourMsg) -> Option<String> {
        let crate::NeighbourMsg::DocumentContentLacks {
            requester,
            app_id,
            cluster_id,
            hash,
            ..
        } = message
        else {
            return None;
        };
        let hash = hash.to_ascii_lowercase();
        (*requester == crate::peer_handle(device)
            && self
                .wants
                .get(&hash)
                .is_some_and(|want| &want.app_id == app_id && &want.cluster_id == cluster_id))
        .then_some(hash)
    }

    /// Ask again for what the devices of workspace `cluster_id` said they
    /// lack, through the next [`Self::reask`]s: a device that may keep it
    /// was reached, or joined. Each want is asked once more, not on a clock.
    pub fn wake(&mut self, cluster_id: &str) {
        for want in self.wants.values_mut() {
            if want.cluster_id == cluster_id && want.lacked && want.pieces.is_empty() {
                want.woken = true;
            }
        }
    }

    /// Ask again, through the next [`Self::reask`], for everything of workspace
    /// `cluster_id` still being gathered: a link to its devices started, and
    /// what a link that ended carried of an ask or its answer went with it.
    /// Each want is asked once more at once, saying what arrived of it.
    pub fn relinked(&mut self, cluster_id: &str) {
        for want in self.wants.values_mut() {
            if want.cluster_id == cluster_id && !want.whole() {
                want.woken = true;
            }
        }
    }

    /// The requests device `device` sends the workspace again for the content
    /// it asked for and is still missing pieces of, `now_ms` being the
    /// current time: one per want whose transfer stalled, saying what arrived
    /// so an answer carries only what is missing. A want is asked again once
    /// its [`PIECE_PATIENCE_MS`] of silence has passed, doubling while the
    /// answers do not bring pieces, so content a peer cannot serve costs the
    /// workspace a handful of asks rather than one a second for ever.
    ///
    /// Nothing is asked again for a want past [`WANT_TTL_MS`]: whoever asked
    /// asks afresh by then ([`Self::ask`]). Each ask comes with the tag the
    /// want was named by, so the caller can send it where it belongs.
    pub fn reask(&mut self, now_ms: u64) -> Vec<Reasked<T>>
    where
        T: Clone,
    {
        self.reask_at_most(now_ms, usize::MAX)
    }

    /// [`Self::reask`], `limit` asks at most: what is left is asked by the
    /// next call, so a burst of wants woken at once ([`Self::wake`]) goes
    /// out at a pace the links carry.
    ///
    /// A want a device said it lacks waits for that device to hand it over
    /// ([`Self::lacks`]): it is not dropped by the clock, and asked again
    /// only after a long silence, or once woken.
    pub fn reask_at_most(&mut self, now_ms: u64, limit: usize) -> Vec<Reasked<T>>
    where
        T: Clone,
    {
        self.wants
            .retain(|_, want| !want.lapsed(now_ms) && !want.whole());
        let mut asks = Vec::new();
        for (hash, want) in &mut self.wants {
            if asks.len() >= limit {
                break;
            }
            let silent = now_ms.saturating_sub(want.last_piece_ms.max(want.asked_ms));
            if !want.woken && silent < want.silence_ms() {
                continue;
            }
            let wanted = Wanted {
                app_id: want.app_id.clone(),
                hash: hash.clone(),
                have: want.have(),
            };
            if want.woken {
                // Asked afresh, of a holder that may have it now; the devices
                // that said they lack it still owe it.
                want.woken = false;
                want.reasks = 0;
                want.asked_ms = now_ms;
                want.last_piece_ms = now_ms;
            } else {
                // The silence counts from this ask: without it, a want silent
                // past its patience is asked again on every call.
                want.reasks = want.reasks.saturating_add(1);
                want.last_piece_ms = now_ms;
            }
            want.fresh_since_ask = 0;
            asks.push(Reasked {
                tag: want.tag.clone(),
                cluster_id: want.cluster_id.clone(),
                wanted,
            });
        }
        asks
    }

    /// Whether an answer's last piece arrived for content still short since
    /// this was last asked: the asker sends the next [`Self::reask`] now,
    /// rather than once the transfer seems to have stalled.
    pub fn take_continued(&mut self) -> bool {
        std::mem::take(&mut self.continued)
    }

    /// Whether `frame` is a piece of content device `device` asked for and
    /// is still collecting: what a workspace's host takes as the answer to
    /// its own request.
    #[must_use]
    pub fn expects(&self, device: &[u8; 32], frame: &[u8]) -> bool {
        crate::NeighbourMsg::decode(frame).is_ok_and(|message| self.expects_in(device, &message))
    }

    /// [`Self::expects`], of a frame decoded already: whether any of its
    /// pieces is one of content this device is still collecting.
    #[must_use]
    pub fn expects_in(&self, device: &[u8; 32], message: &crate::NeighbourMsg) -> bool {
        let crate::NeighbourMsg::DocumentContentPieces {
            requester,
            cluster_id,
            pieces,
            ..
        } = message
        else {
            return false;
        };
        *requester == crate::peer_handle(device)
            && pieces.iter().any(|piece| self.wants(cluster_id, piece))
    }

    /// Whether `piece`, of workspace `cluster_id`, is one of content this
    /// device is still collecting.
    #[must_use]
    pub fn wants(&self, cluster_id: &str, piece: &Piece) -> bool {
        piece.total <= MAX_CONTENT_BYTES
            && self
                .wants
                .get(&piece.hash.to_ascii_lowercase())
                .is_some_and(|want| want.app_id == piece.app_id && want.cluster_id == cluster_id)
    }

    /// The pieces of content a member sent device `device`: each kept when it
    /// belongs to content a device asked for; the contents they made whole
    /// and verified.
    pub fn piece(&mut self, device: &[u8; 32], frame: &[u8], now_ms: u64) -> Vec<Arrived<T>> {
        let Ok(message) = crate::NeighbourMsg::decode(frame) else {
            return Vec::new();
        };
        self.assemble(device, message, now_ms)
            .into_iter()
            .filter_map(Assembled::verified)
            .collect()
    }

    /// [`Self::piece`], of a frame decoded already, taking its bytes: the
    /// contents all of whose pieces are here, still to be checked against
    /// their addresses ([`Assembled::verified`]).
    pub fn assemble(
        &mut self,
        device: &[u8; 32],
        message: crate::NeighbourMsg,
        now_ms: u64,
    ) -> Vec<Assembled<T>> {
        let crate::NeighbourMsg::DocumentContentPieces {
            requester,
            cluster_id,
            pieces,
            ..
        } = message
        else {
            return Vec::new();
        };
        if requester != crate::peer_handle(device) {
            return Vec::new();
        }
        pieces
            .into_iter()
            .filter_map(|piece| self.take(&cluster_id, piece, now_ms))
            .collect()
    }

    /// One piece of content of workspace `cluster_id`: kept when it belongs
    /// to content this device asked for; the content once all its pieces are
    /// here.
    fn take(&mut self, cluster_id: &str, piece: Piece, now_ms: u64) -> Option<Assembled<T>> {
        let Piece {
            app_id,
            hash,
            total,
            offset,
            bytes,
        } = piece;
        let hash = hash.to_ascii_lowercase();
        if total > MAX_CONTENT_BYTES || bytes.len() > PIECE_BYTES {
            return None;
        }
        let want = self.wants.get_mut(&hash)?;
        if want.app_id != app_id || want.cluster_id != cluster_id {
            return None;
        }
        // Pieces arriving say the transfer moves: it is asked again for its
        // next window by the clock, whoever said they lack it.
        want.lacked = false;
        if want.total.is_some_and(|known| known != total) {
            return None;
        }
        let fits = u64::try_from(bytes.len())
            .ok()
            .and_then(|len| offset.checked_add(len))
            .is_some_and(|end| end <= total);
        if !fits {
            return None;
        }
        want.total = Some(total);
        // A piece the asker did not hold yet means the transfer is moving: the
        // next ask waits the patience of a fresh one rather than a failed
        // ask's. A repeated piece says nothing (another answer was in flight)
        // and leaves the backoff where it is.
        let fresh = !want.pieces.contains_key(&offset);
        want.last_piece_ms = now_ms;
        if fresh {
            want.reasks = 0;
            want.fresh_since_ask = want.fresh_since_ask.saturating_add(1);
        }
        want.pieces.entry(offset).or_insert(bytes);
        let Some(assembled) = want.assembled() else {
            // The answer's last piece: the rest is asked for at once.
            if want.fresh_since_ask >= PIECES_PER_ANSWER {
                want.woken = true;
                self.continued = true;
            }
            return None;
        };
        let want = self.wants.remove(&hash)?;
        Some(Assembled {
            tag: want.tag,
            hash,
            bytes: assembled,
        })
    }
}

/// The frames that answer `request`, a member's
/// [`crate::NeighbourMsg::DocumentContentWants`] that device `asker` published,
/// from device `device`, addressed to `asker` ([`answer_each`]), gathered.
pub fn answer(
    device: &[u8; 32],
    asker: &[u8; 32],
    request: &[u8],
    read: impl FnMut(&str, &str, &str) -> Option<Vec<u8>>,
) -> Vec<Vec<u8>> {
    let Ok(request) = crate::NeighbourMsg::decode(request) else {
        return Vec::new();
    };
    let mut frames = Vec::new();
    answer_each(device, asker, &request, read, |message| {
        frames.push(message.frame());
    });
    frames
}

/// Answer `request`, a member's [`crate::NeighbourMsg::DocumentContentWants`]
/// that device `asker` published, from device `device`, addressed to `asker`:
/// `emit` is handed each message as it is made, so the first of a large answer
/// travels while the rest is still read. Of each content named, the pieces of
/// what `read` (given the content's app, the workspace and its hash) keeps
/// that the asker does not hold yet go out in
/// [`crate::NeighbourMsg::DocumentContentPieces`], up to [`ANSWER_BYTES`] of
/// them to a frame; content `read` keeps none of is answered with one
/// [`crate::NeighbourMsg::DocumentContentLacks`], so the asker stops counting
/// on this responder for it. An ask that names another device than the one
/// that sent it is answered with one
/// [`crate::NeighbourMsg::DocumentContentRefused`] for each content it names,
/// addressed to the sender: the ask can never be answered as addressed, and
/// the device that asked logs it instead of waiting on this responder for
/// ever. Nothing when the request is not one this responder answers. What
/// `read` returns is sent only when it hashes to what was asked for.
///
/// `device` may be the asker: a server's own agents join its workspaces as the
/// server's device, with nothing kept from before it started, and the server's
/// store is where they get what its history names. A device answering requests
/// other members fanned out to it leaves its own aside itself.
///
/// At most [`PIECES_PER_ANSWER`] pieces of one content go in one answer, the
/// first of what the asker lacks: the asker asks again for what is still
/// missing, so a large piece of content crosses a session's outbound queue in
/// windows instead of filling it and losing what it cannot carry.
pub fn answer_each(
    device: &[u8; 32],
    asker: &[u8; 32],
    request: &crate::NeighbourMsg,
    mut read: impl FnMut(&str, &str, &str) -> Option<Vec<u8>>,
    mut emit: impl FnMut(crate::NeighbourMsg),
) {
    let crate::NeighbourMsg::DocumentContentWants {
        requester,
        cluster_id,
        wants,
    } = request
    else {
        return;
    };
    let responder = crate::peer_handle(device);
    let sender = crate::peer_handle(asker);
    if *requester != sender {
        for wanted in wants {
            emit(crate::NeighbourMsg::DocumentContentRefused {
                responder,
                requester: sender,
                app_id: wanted.app_id.clone(),
                cluster_id: cluster_id.clone(),
                hash: wanted.hash.to_ascii_lowercase(),
            });
        }
        return;
    }
    let mut packer = Packer::new(responder, sender, cluster_id, &mut emit);
    for wanted in wants {
        let hash = wanted.hash.to_ascii_lowercase();
        let valid = hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
        if !valid {
            continue;
        }
        let Some(bytes) = read(&wanted.app_id, cluster_id, &hash).filter(|bytes| {
            u64::try_from(bytes.len()).is_ok_and(|total| total <= MAX_CONTENT_BYTES)
                && blake3::hash(bytes).to_hex().as_str() == hash
        }) else {
            packer.lacks(&wanted.app_id, &hash);
            continue;
        };
        packer.content(&wanted.app_id, &hash, &bytes, &wanted.have);
    }
    packer.finish();
}

/// Pieces of content on their way from `responder` to `requester` in one
/// workspace, gathered into frames of up to [`ANSWER_BYTES`]: what an answer
/// to an ask ([`answer_each`]) and content handed over unasked are sent as.
pub struct Packer<'a, E: FnMut(crate::NeighbourMsg)> {
    responder: crate::PeerId,
    requester: crate::PeerId,
    cluster_id: &'a str,
    pieces: Vec<Piece>,
    bytes: usize,
    emit: E,
}

impl<'a, E: FnMut(crate::NeighbourMsg)> Packer<'a, E> {
    /// Frames from device handle `responder` to `requester` in workspace
    /// `cluster_id`, each message handed to `emit` once full.
    pub fn new(
        responder: crate::PeerId,
        requester: crate::PeerId,
        cluster_id: &'a str,
        emit: E,
    ) -> Self {
        Self {
            responder,
            requester,
            cluster_id,
            pieces: Vec::new(),
            bytes: 0,
            emit,
        }
    }

    /// The pieces of `bytes`, content `hash` a record of `app_id`
    /// references, the requester does not hold (`have`): one window of them
    /// ([`answer_pieces`]).
    pub fn content(&mut self, app_id: &str, hash: &str, bytes: &[u8], have: &[Span]) {
        let total = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if bytes.is_empty() {
            self.piece(Piece {
                app_id: app_id.to_owned(),
                hash: hash.to_owned(),
                total,
                offset: 0,
                bytes: Vec::new(),
            });
            return;
        }
        for span in answer_pieces(bytes, have) {
            let (Ok(start), Ok(len)) = (usize::try_from(span.offset), usize::try_from(span.len))
            else {
                continue;
            };
            let Some(chunk) = bytes.get(start..start.saturating_add(len)) else {
                continue;
            };
            self.piece(Piece {
                app_id: app_id.to_owned(),
                hash: hash.to_owned(),
                total,
                offset: span.offset,
                bytes: chunk.to_vec(),
            });
        }
    }

    /// One piece, in the frame being gathered, or the next once that is full.
    pub fn piece(&mut self, piece: Piece) {
        if !self.pieces.is_empty() && self.bytes.saturating_add(piece.bytes.len()) > ANSWER_BYTES {
            self.flush();
        }
        self.bytes = self.bytes.saturating_add(piece.bytes.len());
        self.pieces.push(piece);
    }

    /// Word that the responder keeps none of content `hash` a record of
    /// `app_id` references, after the pieces gathered so far.
    pub fn lacks(&mut self, app_id: &str, hash: &str) {
        self.flush();
        (self.emit)(crate::NeighbourMsg::DocumentContentLacks {
            responder: self.responder,
            requester: self.requester,
            app_id: app_id.to_owned(),
            cluster_id: self.cluster_id.to_owned(),
            hash: hash.to_owned(),
        });
    }

    /// Send what is gathered.
    pub fn finish(self) {}

    fn flush(&mut self) {
        if self.pieces.is_empty() {
            return;
        }
        self.bytes = 0;
        (self.emit)(crate::NeighbourMsg::DocumentContentPieces {
            responder: self.responder,
            requester: self.requester,
            cluster_id: self.cluster_id.to_owned(),
            pieces: std::mem::take(&mut self.pieces),
        });
    }
}

impl<E: FnMut(crate::NeighbourMsg)> Drop for Packer<'_, E> {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(total: u64, pieces: &[(u64, &[u8])]) -> Want<()> {
        Want {
            tag: (),
            app_id: "so.tilo.chat".into(),
            cluster_id: String::new(),
            asked_ms: 0,
            last_piece_ms: 0,
            reasks: 0,
            total: Some(total),
            pieces: pieces
                .iter()
                .map(|(at, bytes)| (*at, bytes.to_vec()))
                .collect(),
            lacked: false,
            woken: false,
            fresh_since_ask: 0,
        }
    }

    /// The one ask frame `device` sends for `wanted` in workspace `cluster_id`.
    fn ask_of(device: &[u8; 32], cluster_id: &str, wanted: Wanted) -> Vec<u8> {
        let mut frames = asks(device, cluster_id, [wanted]);
        assert_eq!(frames.len(), 1);
        frames.remove(0)
    }

    /// The asks `device` sends for what `reasked` names, one per want.
    fn reasks_of<T>(device: &[u8; 32], reasked: Vec<Reasked<T>>) -> Vec<Vec<u8>> {
        reasked
            .into_iter()
            .map(|again| ask_of(device, &again.cluster_id, again.wanted))
            .collect()
    }

    /// A frame of one piece from `responder` to `requester`.
    fn piece_frame(
        responder: &[u8; 32],
        requester: &[u8; 32],
        (app_id, cluster_id): (&str, &str),
        hash: &str,
        total: usize,
        (offset, bytes): (usize, &[u8]),
    ) -> Vec<u8> {
        crate::NeighbourMsg::DocumentContentPieces {
            responder: crate::peer_handle(responder),
            requester: crate::peer_handle(requester),
            cluster_id: cluster_id.into(),
            pieces: vec![Piece {
                app_id: app_id.into(),
                hash: hash.into(),
                total: total as u64,
                offset: offset as u64,
                bytes: bytes.to_vec(),
            }],
        }
        .encode()
        .unwrap()
    }

    /// The pieces `frames` carry, by frame.
    fn pieces_in(frames: &[Vec<u8>]) -> Vec<usize> {
        frames
            .iter()
            .map(|frame| match crate::NeighbourMsg::decode(frame) {
                Ok(crate::NeighbourMsg::DocumentContentPieces { pieces, .. }) => pieces.len(),
                other => panic!("pieces, not {other:?}"),
            })
            .collect()
    }

    /// Whatever content `frames` complete for `wants`.
    fn take_all<T>(
        wants: &mut ContentWants<T>,
        device: &[u8; 32],
        frames: &[Vec<u8>],
        now_ms: u64,
    ) -> Vec<Arrived<T>> {
        frames
            .iter()
            .flat_map(|frame| wants.piece(device, frame, now_ms))
            .collect()
    }

    /// What `assembled` gives, by the name of the test each row was: what is wanted with the
    /// pieces that came, and the whole content once they cover its total (none before that).
    #[test]
    fn wanted_content_is_whole_only_once_its_pieces_cover_its_total() {
        let cases = [
            (
                "content_is_whole_once_its_pieces_cover_it_in_any_order",
                vec![
                    (want(6, &[(3, b"def"), (0, b"abc")]), Some(&b"abcdef"[..])),
                    (want(0, &[(0, b"")]), Some(&b""[..])),
                ],
            ),
            (
                "content_with_a_gap_or_short_of_its_total_is_not_whole",
                vec![
                    (want(9, &[(0, b"abc"), (6, b"ghi")]), None),
                    (want(9, &[(0, b"abc"), (3, b"def")]), None),
                    (
                        Want {
                            total: None,
                            ..want(3, &[(0, b"abc")])
                        },
                        None,
                    ),
                ],
            ),
        ];
        for (case, wants) in cases {
            for (row, (wanted, whole)) in wants.into_iter().enumerate() {
                assert_eq!(wanted.assembled().as_deref(), whole, "{case}: row {row}");
            }
        }
    }

    /// Pieces whose bytes are not what their address names are gathered like any others, and
    /// never come out as content: the check against the address runs once all are here, apart
    /// from the wants, and the want is gone by then, so the forged bytes are not asked for
    /// again as if they were still on their way, nor kept.
    #[test]
    fn forged_content_is_assembled_and_never_verified() {
        let device = [7; 32];
        let named = b"the file the record names".to_vec();
        let forged = b"bytes the record never named".to_vec();
        let hash = blake3::hash(&named).to_hex().to_string();
        let mut wants = ContentWants::default();
        let workspace = ("so.tilo.file-explorer", "workspace");
        assert!(wants.ask("files", workspace, &hash, 0).is_some());
        let frame = piece_frame(
            &[1; 32],
            &device,
            workspace,
            &hash,
            forged.len(),
            (0, &forged),
        );
        let message = crate::NeighbourMsg::decode(&frame).unwrap();
        assert!(wants.expects_in(&device, &message), "what it asked for");
        let mut assembled = wants.assemble(&device, message, 0);
        assert_eq!(assembled.len(), 1, "every piece is here");
        assert!(
            assembled.remove(0).verified().is_none(),
            "bytes their address does not name are no content"
        );
        assert!(
            !wants.expects(
                &device,
                &piece_frame(
                    &[1; 32],
                    &device,
                    workspace,
                    &hash,
                    named.len(),
                    (0, &named)
                )
            ),
            "the want ended with the forged answer: it is asked for again, not waited on"
        );
    }

    #[test]
    fn asked_content_comes_back_whole_and_verified_once() {
        let device = [7; 32];
        let bytes = b"a picture someone posted".to_vec();
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mut wants = ContentWants::default();
        let workspace = ("so.tilo.chat", "workspace");
        assert!(wants.ask("general", workspace, &hash, 0).is_some());
        assert!(
            wants.ask("general", workspace, &hash, 1).is_none(),
            "asked once while the request is open"
        );
        let piece = |offset: usize, chunk: &[u8]| {
            piece_frame(
                &[1; 32],
                &device,
                workspace,
                &hash,
                bytes.len(),
                (offset, chunk),
            )
        };
        assert!(
            wants.expects(&device, &piece(0, &bytes[..10])),
            "what it asked for"
        );
        assert!(
            !wants.expects(&[8; 32], &piece(0, &bytes[..10])),
            "not what another device asked for"
        );
        assert!(wants.piece(&device, &piece(10, &bytes[10..]), 0).is_empty());
        let arrived = wants.piece(&device, &piece(0, &bytes[..10]), 0).remove(0);
        assert_eq!(
            (arrived.tag, arrived.hash.as_str(), arrived.bytes.as_slice()),
            ("general", hash.as_str(), bytes.as_slice())
        );
        assert!(
            wants.piece(&device, &piece(0, &bytes[..10]), 0).is_empty(),
            "content arrives once"
        );
        assert!(
            !wants.expects(&device, &piece(0, &bytes[..10])),
            "nor expected once whole"
        );
    }

    #[test]
    fn a_member_answers_a_request_for_what_it_keeps_in_pieces_the_asker_takes() {
        let (host, page) = ([1; 32], [2; 32]);
        let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(PIECE_BYTES * 2 + 5).collect();
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mut wants = ContentWants::default();
        let workspace = ("so.tilo.chat", "workspace");
        let request = ask_of(
            &host,
            workspace.1,
            wants.ask((), workspace, &hash, 0).unwrap(),
        );
        let kept = |app: &str, cluster: &str, asked: &str| {
            ((app, cluster) == workspace && asked == hash).then(|| bytes.clone())
        };
        let frames = answer(&page, &host, &request, kept);
        assert_eq!(
            pieces_in(&frames),
            [3],
            "a piece per {PIECE_BYTES} bytes, in one frame"
        );
        let arrived = take_all(&mut wants, &host, &frames, 0);
        assert_eq!(arrived.len(), 1);
        assert_eq!(
            arrived[0].bytes, bytes,
            "the asker assembles and verifies it"
        );

        assert!(
            refused(
                &answer(&page, &[3; 32], &request, kept),
                &page,
                &[3; 32],
                &hash
            ),
            "a request naming another device is refused to the one that sent it"
        );
        assert_eq!(
            pieces_in(&answer(&host, &host, &request, kept)),
            [3],
            "a server's store answers its own device, which keeps none of it"
        );
        assert!(
            lacks(&answer(&page, &host, &request, |_, _, _| Some(
                b"other".to_vec()
            ))),
            "bytes under another address are never sent"
        );
        assert!(lacks(&answer(&page, &host, &request, |_, _, _| None)));
    }

    /// Many small contents asked at once come back together, many to a frame, each frame no
    /// larger than [`ANSWER_BYTES`] of pieces; what the responder keeps none of is said of
    /// each, in order with the pieces around it.
    #[test]
    fn many_small_contents_cross_many_to_a_frame() {
        let (host, page) = ([1; 32], [2; 32]);
        let workspace = ("so.tilo.files", "workspace");
        let files: Vec<Vec<u8>> = (0..1_000_u32)
            .map(|file| file.to_le_bytes().repeat(4 * 1024))
            .collect();
        let missing = blake3::hash(b"kept nowhere").to_hex().to_string();
        let mut wants = ContentWants::with_room(2_000);
        let mut wanted: Vec<Wanted> = files
            .iter()
            .map(|bytes| {
                let hash = blake3::hash(bytes).to_hex().to_string();
                wants.ask((), workspace, &hash, 0).unwrap()
            })
            .collect();
        wanted.insert(500, wants.ask((), workspace, &missing, 0).unwrap());
        let requests = asks(&host, workspace.1, wanted);
        assert_eq!(
            requests.len(),
            1_001_usize.div_ceil(WANTS_PER_ASK),
            "{WANTS_PER_ASK} contents to an ask"
        );
        let kept: BTreeMap<String, Vec<u8>> = files
            .iter()
            .map(|bytes| (blake3::hash(bytes).to_hex().to_string(), bytes.clone()))
            .collect();
        let mut frames = Vec::new();
        for request in &requests {
            frames.extend(answer(&page, &host, request, |_, _, hash| {
                kept.get(hash).cloned()
            }));
        }
        let mut lacked = 0;
        let mut arrived = 0;
        for frame in &frames {
            match crate::NeighbourMsg::decode(frame).unwrap() {
                crate::NeighbourMsg::DocumentContentPieces { pieces, .. } => {
                    let carried: usize = pieces.iter().map(|piece| piece.bytes.len()).sum();
                    assert!(carried <= ANSWER_BYTES, "a frame carries {carried} bytes");
                }
                lacking @ crate::NeighbourMsg::DocumentContentLacks { .. } => {
                    assert!(wants.lacks_in(&host, &lacking));
                    lacked += 1;
                }
                other => panic!("an answer, not {other:?}"),
            }
            arrived += wants.piece(&host, frame, 0).len();
        }
        assert_eq!((arrived, lacked), (files.len(), 1));
        let bytes: usize = files.iter().map(Vec::len).sum();
        assert!(
            frames.len() <= bytes.div_ceil(ANSWER_BYTES) + requests.len() + 1,
            "{} frames carry {} files of 16 KiB",
            frames.len(),
            files.len()
        );
    }

    /// Whether `frames` is one word that the page keeps none of it.
    fn lacks(frames: &[Vec<u8>]) -> bool {
        matches!(
            frames,
            [frame] if matches!(
                crate::NeighbourMsg::decode(frame),
                Ok(crate::NeighbourMsg::DocumentContentLacks { .. })
            )
        )
    }

    /// Whether `frames` is one refusal that `responder` refuses the ask
    /// `asker` sent for `hash`, addressed to the one that sent it.
    fn refused(frames: &[Vec<u8>], responder: &[u8; 32], asker: &[u8; 32], hash: &str) -> bool {
        matches!(
            frames,
            [frame] if matches!(
                crate::NeighbourMsg::decode(frame),
                Ok(crate::NeighbourMsg::DocumentContentRefused {
                    responder: refused_by,
                    requester,
                    hash: refused_hash,
                    ..
                }) if refused_by == crate::peer_handle(responder)
                    && requester == crate::peer_handle(asker)
                    && refused_hash == hash
            )
        )
    }

    #[test]
    fn a_request_that_names_another_device_is_refused_visibly() {
        let (named, page, stranger) = ([1; 32], [2; 32], [3; 32]);
        let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(PIECE_BYTES + 7).collect();
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let workspace = ("so.tilo.chat", "workspace");
        // The ask was made as `named` would ask it, but `page` sent it: no
        // answer can go where the ask names, so the one that sent it hears
        // why and stops waiting.
        let request = ask_frame(&named, workspace, &hash);
        let kept = |_: &str, _: &str, _: &str| Some(bytes.clone());
        let frames = answer(&page, &stranger, &request, kept);
        assert!(
            refused(&frames, &page, &stranger, &hash),
            "the refusal names the device that sent the ask and is addressed to it"
        );
        assert!(
            answer(&page, &stranger, b"not a request", kept).is_empty(),
            "a frame that is no ask is nothing to refuse"
        );
    }

    #[test]
    fn a_lost_piece_is_asked_again_for_and_only_that_piece_comes_back() {
        let (host, page) = ([1; 32], [2; 32]);
        let bytes: Vec<u8> = (0..=u8::MAX).cycle().take(PIECE_BYTES * 3 + 7).collect();
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mut wants = ContentWants::default();
        let workspace = ("so.tilo.chat", "workspace");
        let request = ask_of(
            &host,
            workspace.1,
            wants.ask((), workspace, &hash, 1_000).unwrap(),
        );
        let kept = |app: &str, cluster: &str, asked: &str| {
            ((app, cluster) == workspace && asked == hash).then(|| bytes.clone())
        };
        let frames = answer(&page, &host, &request, kept);
        let Ok(crate::NeighbourMsg::DocumentContentPieces { pieces, .. }) =
            crate::NeighbourMsg::decode(&frames[0])
        else {
            panic!("pieces");
        };
        assert_eq!(pieces.len(), 4);
        // The second piece is lost on the way: the asker never sees it.
        for (index, piece) in pieces.iter().enumerate() {
            if index != 1 {
                let frame = piece_frame(
                    &page,
                    &host,
                    workspace,
                    &hash,
                    bytes.len(),
                    (usize::try_from(piece.offset).unwrap(), &piece.bytes),
                );
                assert!(
                    wants.piece(&host, &frame, 1_000).is_empty(),
                    "not whole yet"
                );
            }
        }
        assert!(
            wants.reask(1_000 + PIECE_PATIENCE_MS - 1).is_empty(),
            "a transfer whose pieces just arrived waits its patience"
        );
        let again = reasks_of(&host, wants.reask(1_000 + PIECE_PATIENCE_MS));
        assert_eq!(again.len(), 1, "the content is asked for again");
        let recovered = answer(&page, &host, &again[0], kept);
        assert_eq!(
            pieces_in(&recovered),
            [1],
            "only the piece the asker lacks comes back"
        );
        let arrived = take_all(&mut wants, &host, &recovered, 1_000 + PIECE_PATIENCE_MS);
        assert_eq!(
            arrived.into_iter().map(|arrived| arrived.bytes).next(),
            Some(bytes),
            "the piece that was lost completes it"
        );
    }

    #[test]
    fn content_crosses_in_windows_rather_than_all_at_once() {
        let (host, page) = ([1; 32], [2; 32]);
        let windows = 2;
        let bytes = vec![0x83; PIECE_BYTES * PIECES_PER_ANSWER * windows];
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let mut wants = ContentWants::default();
        let workspace = ("so.tilo.chat", "workspace");
        let kept = |app: &str, cluster: &str, asked: &str| {
            ((app, cluster) == workspace && asked == hash).then(|| bytes.clone())
        };
        let mut now_ms = 1_000;
        let mut request = ask_of(
            &host,
            workspace.1,
            wants.ask((), workspace, &hash, now_ms).unwrap(),
        );
        let mut whole = None;
        let mut answered = 0;
        while whole.is_none() {
            let frames = answer(&page, &host, &request, kept);
            let pieces: usize = pieces_in(&frames).iter().sum();
            assert!(
                pieces <= PIECES_PER_ANSWER,
                "an answer never fills a session's outbound queue"
            );
            answered += pieces;
            whole = take_all(&mut wants, &host, &frames, now_ms).pop().or(whole);
            // The answer's last piece asks for the next window at once, not
            // once the transfer seems to have stalled.
            let continued = wants.take_continued();
            let again = reasks_of(&host, wants.reask(now_ms));
            if whole.is_some() {
                assert!(!continued, "a whole file asks for nothing more");
                assert!(again.is_empty(), "nothing is asked for once whole");
                break;
            }
            assert!(continued, "the asker is told to ask for the next window");
            assert_eq!(again.len(), 1, "the next window is asked for at once");
            now_ms += 1;
            request = again[0].clone();
        }
        assert_eq!(answered, windows * PIECES_PER_ANSWER, "each piece once");
        assert_eq!(whole.map(|whole| whole.bytes), Some(bytes));
    }

    /// Asking again is spaced by the silence since the last ask, however long the content takes:
    /// a host looking every 100 ms asks a want it got no word on every few seconds, and one a
    /// device said it lacks (and owes it) every half minute at most, until word that a holder may
    /// have it asks each once more, paced. What it lacks is held until it arrives, so the
    /// device that owed it finds the request still open when it hands it over.
    #[test]
    fn content_is_asked_for_again_after_a_silence_not_on_every_look() {
        let (host, member) = ([1; 32], [2; 32]);
        let workspace = ("so.tilo.files", "workspace");
        let mut wants = ContentWants::default();
        let bytes = b"a file written a moment ago".to_vec();
        let lacked = blake3::hash(&bytes).to_hex().to_string();
        let silent = blake3::hash(b"nobody answered").to_hex().to_string();
        let mut now_ms = 1_000;
        let ask = ask_of(
            &host,
            workspace.1,
            wants.ask((), workspace, &lacked, now_ms).unwrap(),
        );
        wants.ask((), workspace, &silent, now_ms).unwrap();
        let lacking = answer(&member, &host, &ask, |_, _, _| None);
        assert!(wants.lacks(&host, &lacking[0]));
        assert!(
            !wants.lacks(
                &host,
                &answer(
                    &member,
                    &[3; 32],
                    &ask_frame(&[3; 32], workspace, &lacked),
                    |_, _, _| None
                )[0]
            ),
            "word addressed to another device is not this one's"
        );
        let mut asked: BTreeMap<String, usize> = BTreeMap::new();
        let looks = 1_200;
        for _ in 0..looks {
            now_ms += 100;
            for again in wants.reask(now_ms) {
                *asked.entry(again.wanted.hash).or_default() += 1;
            }
        }
        let (lacked_asks, silent_asks) = (asked.get(&lacked).copied(), asked.get(&silent).copied());
        assert!(
            lacked_asks.is_some_and(|asks| (1..=8).contains(&asks)),
            "in {looks} looks, content a device lacks was asked again {lacked_asks:?} times"
        );
        assert!(
            silent_asks.is_some_and(|asks| (1..=(WANT_TTL_MS / REASK_CAP_MS) as usize + 4).contains(&asks)),
            "in {looks} looks, content nobody answered was asked again {silent_asks:?} times"
        );
        assert!(
            wants.ask((), workspace, &lacked, now_ms).is_none(),
            "reading the record again asks nothing while the device owes it"
        );
        wants.wake("another workspace");
        assert!(
            wants.reask(now_ms).is_empty(),
            "word from another workspace wakes none"
        );
        wants.wake(workspace.1);
        assert_eq!(wants.reask(now_ms).len(), 1, "asked once more at once");
        assert!(wants.reask(now_ms).is_empty(), "and only once");
        let repaid = answer(&member, &host, &ask, |_, _, _| Some(bytes.clone()));
        let arrived = take_all(&mut wants, &host, &repaid, now_ms)
            .into_iter()
            .map(|arrived| arrived.bytes)
            .next();
        assert_eq!(
            arrived,
            Some(bytes),
            "what was owed still finds its request"
        );
    }

    /// A link that starts again asks at once for all still being gathered in its workspace,
    /// saying what arrived of each, rather than waiting out each want's silence: what the link
    /// that ended carried of the asks and their answers ended with it.
    #[test]
    fn a_link_that_starts_again_asks_at_once_for_all_still_being_gathered() {
        let (host, member) = ([1; 32], [2; 32]);
        let workspace = ("so.tilo.files", "workspace");
        let mut wants = ContentWants::default();
        let large = vec![0x5a; PIECE_BYTES * 3];
        let started = blake3::hash(&large).to_hex().to_string();
        let unanswered = blake3::hash(b"asked, the link ended").to_hex().to_string();
        let elsewhere = blake3::hash(b"another workspace's").to_hex().to_string();
        let now_ms = 1_000;
        let ask = ask_of(
            &host,
            workspace.1,
            wants.ask((), workspace, &started, now_ms).unwrap(),
        );
        wants.ask((), workspace, &unanswered, now_ms).unwrap();
        wants
            .ask((), ("so.tilo.files", "elsewhere"), &elsewhere, now_ms)
            .unwrap();
        let Ok(crate::NeighbourMsg::DocumentContentPieces { pieces, .. }) =
            crate::NeighbourMsg::decode(
                &answer(&member, &host, &ask, |_, _, _| Some(large.clone()))[0],
            )
        else {
            panic!("pieces");
        };
        let first = piece_frame(
            &member,
            &host,
            workspace,
            &started,
            large.len(),
            (0, &pieces[0].bytes),
        );
        assert!(wants.piece(&host, &first, now_ms).is_empty());
        assert!(
            wants.reask(now_ms + 1).is_empty(),
            "nothing is asked again before its silence"
        );

        wants.relinked(workspace.1);
        let again: BTreeMap<String, Vec<Span>> = wants
            .reask(now_ms + 1)
            .into_iter()
            .map(|again| {
                assert_eq!(again.cluster_id, workspace.1);
                (again.wanted.hash, again.wanted.have)
            })
            .collect();
        assert_eq!(
            again
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>(),
            std::collections::BTreeSet::from([started.clone(), unanswered]),
            "both of the workspace's wants are asked at once, the other workspace's not"
        );
        assert_eq!(
            again[&started],
            vec![Span {
                offset: 0,
                len: PIECE_BYTES as u64
            }],
            "saying what arrived"
        );
        assert!(wants.reask(now_ms + 1).is_empty(), "and only once");
    }

    /// An ask whose answer was lost hands its request back once it lapses, so the asker that
    /// still needs the content asks afresh; content a device said it lacks waits for that device
    /// instead, and an asker short of room asks for no more than it keeps open.
    #[test]
    fn an_unanswered_request_lapses_back_to_its_asker() {
        let (host, member) = ([1; 32], [2; 32]);
        let workspace = ("so.tilo.files", "workspace");
        let mut wants = ContentWants::with_room(3);
        let hash = |name: &str| blake3::hash(name.as_bytes()).to_hex().to_string();
        let now_ms = 1_000;
        wants.ask("lost", workspace, &hash("lost"), now_ms).unwrap();
        let owed = ask_of(
            &host,
            workspace.1,
            wants.ask("owed", workspace, &hash("owed"), now_ms).unwrap(),
        );
        assert!(wants.lacks(&host, &answer(&member, &host, &owed, |_, _, _| None)[0]));
        assert!(wants.has_room(), "two of three requests open");
        wants
            .ask("late", workspace, &hash("late"), now_ms + 30_000)
            .unwrap();
        assert!(!wants.has_room(), "three of three requests open");
        assert!(
            wants.lapsed(now_ms + WANT_TTL_MS - 1).is_empty(),
            "nothing lapses within {WANT_TTL_MS} ms"
        );
        assert_eq!(
            wants.lapsed(now_ms + WANT_TTL_MS),
            ["lost"],
            "only the request nothing answered lapses"
        );
        assert!(wants.has_room(), "a lapsed request leaves room");
        assert!(
            wants
                .ask("lost", workspace, &hash("lost"), now_ms + WANT_TTL_MS)
                .is_some(),
            "and is asked afresh"
        );
    }

    fn ask_frame(device: &[u8; 32], (app_id, cluster_id): (&str, &str), hash: &str) -> Vec<u8> {
        ask_of(
            device,
            cluster_id,
            Wanted {
                app_id: app_id.into(),
                hash: hash.into(),
                have: Vec::new(),
            },
        )
    }

    /// A holder reached wakes everything its workspace's devices said they lack at once, which
    /// for a tree is thousands of blobs: each look asks at most its share, and every one is asked
    /// by the looks that follow.
    #[test]
    fn woken_content_is_asked_for_at_a_pace() {
        let (host, member) = ([1; 32], [2; 32]);
        let workspace = ("so.tilo.files", "workspace");
        let mut wants = ContentWants::default();
        let now_ms = 1_000;
        let blobs = 200_u32;
        for blob in 0..blobs {
            let hash = blake3::hash(&blob.to_le_bytes()).to_hex().to_string();
            let ask = ask_of(
                &host,
                workspace.1,
                wants.ask((), workspace, &hash, now_ms).unwrap(),
            );
            assert!(wants.lacks(&host, &answer(&member, &host, &ask, |_, _, _| None)[0]));
        }
        wants.wake(workspace.1);
        let mut looks = Vec::new();
        loop {
            let asked = wants.reask_at_most(now_ms, 64).len();
            if asked == 0 {
                break;
            }
            looks.push(asked);
        }
        assert_eq!(looks, [64, 64, 64, 8], "{blobs} woken blobs, 64 a look");
    }
}
