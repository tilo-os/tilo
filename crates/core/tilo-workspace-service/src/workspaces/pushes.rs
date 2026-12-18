//! The content this device's apps write, pushed to the host of its workspace.
//!
//! A record never carries its binaries: a picture, an attachment, a file's
//! bytes live in the content store beside it, and the record names them by
//! reference. The device that wrote them keeps the only copy until the host
//! keeps one too, so the writer hands them over as it keeps them
//! ([`Workspaces::push_content`]): unasked, in pieces, beside the record, and
//! never holding up the write itself. The host never reads a record to find
//! what it names; it could not read a sealed one anyway.
//!
//! The host answers each content it kept whole with
//! [`NeighbourMsg::DocumentContentKept`]. Until then the push is going
//! ([`Workspaces::content_going`]): pushed again when a link to the host
//! starts and when it went unanswered a while, and what leaving the workspace
//! or removing the device waits for ([`Workspaces::content_delivered`]).
//!
//! Each push is the member's hold on the content at the host. When this
//! device's own write drops a record's last reference to content, as this
//! device sees its records, it releases that hold
//! ([`NeighbourMsg::DocumentContentReleased`]); the host lets the content go
//! once no member holds it.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use automerge::{AutoCommit, ObjId, ObjType, ROOT, ReadDoc as _, ScalarValueRef, ValueRef};
use neighbour_wire::NeighbourMsg;
use neighbour_wire::content::{PIECE_BYTES, Packer, Piece};
use tilo_lock::MutexRecover as _;
use tilo_peer_state::direct::CONTENT_WINDOW_BYTES;
use tilo_peer_state::peer_handle;
use tilo_server_protocol::WorkspaceId;

use super::Workspaces;

#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
mod files;

/// How long a push goes unanswered before it is pushed again: the host answers
/// a whole content at once, and a piece lost on the way leaves it waiting.
const PUSH_PATIENCE_MS: u64 = 30_000;
/// How often the pushes still going are looked at for one due again.
const PUSH_LOOK_EVERY: Duration = Duration::from_secs(5);

/// The content this device pushed to its workspaces' hosts, and what its own
/// records name.
#[derive(Default)]
pub(super) struct Pushes {
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    files: std::sync::Mutex<BTreeMap<WorkspaceId, Option<files::Log>>>,
    state: std::sync::Mutex<Pushed>,
    /// Woken as a push is answered or let go.
    moved: tokio::sync::Notify,
    /// By workspace and host, the contents pushed while a push to that host
    /// goes, each by its app and hash: they go together once it went
    /// ([`Workspaces::send_push`]).
    sending: std::sync::Mutex<BTreeMap<PushedTo, Vec<(String, String)>>>,
}

/// A workspace and one of its hosts, which content of the workspace is pushed to.
type PushedTo = (WorkspaceId, [u8; 32]);

/// A push to one host going: when it ends without having said so (its task
/// dropped as the runtime stops), what waited for it goes again when a link
/// starts or its patience runs out, and the next push to that host goes at
/// once.
struct Sending {
    workspaces: super::WeakWorkspaces,
    key: Option<PushedTo>,
}

impl Drop for Sending {
    fn drop(&mut self) {
        let Some(key) = self.key.take() else {
            return;
        };
        if let Some(workspaces) = self.workspaces.upgrade() {
            let mut sending = workspaces.inner.content.pushes.sending.lock_recover();
            sending.remove(&key);
        }
    }
}

/// The pieces of `app`'s content `hash`, whose bytes are `bytes`, into `packer`.
fn pack<E: FnMut(NeighbourMsg)>(
    packer: &mut Packer<'_, E>,
    (app, hash): (&str, &str),
    bytes: Vec<u8>,
) {
    let total = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    // Content that fits one piece, which nearly every file of a copied folder does, hands its
    // bytes to the piece rather than copying them into it: the frame encodes them once.
    if bytes.len() <= PIECE_BYTES {
        packer.piece(Piece {
            app_id: app.to_owned(),
            hash: hash.to_owned(),
            total,
            offset: 0,
            bytes,
        });
        return;
    }
    let mut offset = 0_usize;
    loop {
        let end = offset.saturating_add(PIECE_BYTES).min(bytes.len());
        packer.piece(Piece {
            app_id: app.to_owned(),
            hash: hash.to_owned(),
            total,
            offset: u64::try_from(offset).unwrap_or(u64::MAX),
            bytes: bytes.get(offset..end).unwrap_or_default().to_vec(),
        });
        offset = end;
        if offset >= bytes.len() {
            break;
        }
    }
}

/// `contents` with each content once, in the order first named: a content
/// pushed again while it waited goes once.
fn unique(contents: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut named = std::collections::HashSet::new();
    contents
        .into_iter()
        .filter(|(_, hash)| named.insert(hash.clone()))
        .collect()
}

/// What a push's read side answers ([`Workspaces::read_push`]): the content it did not read, for
/// the push after, and the bytes it read ahead and did not use, which that push reads with.
type ReadLeft = (Vec<(String, String)>, super::content::ReadKept);

/// Wait until the link has written the frames of the push before this one: the answer a frame
/// sent to be written gives once the content stream has it. On the page nothing waits, since the
/// read side runs on the thread that asked for it there.
#[cfg(not(target_arch = "wasm32"))]
fn wait_written(written: tokio::sync::oneshot::Receiver<()>) {
    let _ = written.blocking_recv();
}

#[cfg(target_arch = "wasm32")]
fn wait_written(_written: tokio::sync::oneshot::Receiver<()>) {}

/// Send each frame `made` carries to `link`, and wait until the link has written them, answering
/// `writes_done` then: a push goes once its frames are in the content stream, not when they are
/// queued, and the push after gathers until the link reports it. A link that ended takes no more
/// frames and answers as well: what it could not carry stays going for the next push. A frame the
/// packer made is content, so the error is never a link's.
async fn send_frames(
    link: tilo_peer_state::direct::DirectSync,
    cluster: String,
    mut made: tokio::sync::mpsc::Receiver<NeighbourMsg>,
    writes_done: tokio::sync::oneshot::Sender<()>,
) {
    let mut written = Vec::new();
    while let Some(frame) = made.recv().await {
        match link.send_content_written(frame).await {
            Ok(wrote) => written.extend(wrote),
            Err(error) => {
                tracing::debug!(%cluster, %error, "a push did not reach the host");
                break;
            }
        }
    }
    drop(made);
    for wrote in written {
        // A link that ended before writing the frame, or let it go, answers as well.
        let _ = wrote.await;
    }
    let _ = writes_done.send(());
}

#[derive(Default)]
struct Pushed {
    unverified: BTreeSet<String>,
    /// Versions whose folder stopped before handing their blobs to the sender.
    versions: BTreeMap<String, BTreeSet<String>>,
    /// Content pushed and not answered yet, by workspace and hash: its app,
    /// and when it was last pushed.
    going: BTreeMap<String, BTreeMap<String, Going>>,
    /// The content each record this device wrote names, as it last read the
    /// record, by workspace, app and record.
    named: BTreeMap<(String, String, String), BTreeSet<String>>,
    /// The apps of each workspace this device pushed content of: only their
    /// records may name content of this device's to let go of.
    pushing_apps: BTreeSet<(String, String)>,
    /// The records being read for what they name, with whether another write
    /// of theirs landed since the read began.
    reading: BTreeMap<(String, String, String), bool>,
    /// By workspace, how many versions each of this device's folders wrote and has not pushed
    /// yet, as it counts them ([`Workspaces::count_unpushed`]): a version still being read to
    /// push is on this device alone as much as one pushed and not answered.
    unpushed: BTreeMap<String, Vec<std::sync::Weak<AtomicUsize>>>,
}

struct Going {
    /// A recovered transfer must pass current tree and permission checks again.
    recovered: bool,
    app: String,
    /// The host it goes to.
    host: [u8; 32],
    pushed_ms: u64,
}

impl Workspaces {
    /// Push `hash` of `app`, content an app on this device wrote for a record
    /// of `workspace`, to the host serving this device's copy of it, and keep
    /// it going until the host says it keeps it. A workspace this device
    /// hosts itself is its own host: nothing goes anywhere.
    pub fn push_content(&self, workspace: &str, app: &str, hash: &str) {
        self.push_contents(workspace, app, &[hash.to_owned()]);
    }

    /// [`Self::push_content`] for each of `hashes` of `app`, together: their
    /// pieces share frames, so a folder of small files goes as a few frames
    /// rather than one for each file.
    pub fn push_contents(&self, workspace: &str, app: &str, hashes: &[String]) {
        self.submit_contents(workspace, app, hashes);
    }

    /// A folder retains its queued version unless the service could take the blobs.
    pub(crate) fn submit_contents(&self, workspace: &str, app: &str, hashes: &[String]) -> bool {
        let Some(host) = WorkspaceId::parse(workspace)
            .filter(|id| self.member_link(*id).is_some())
            .and_then(|id| self.member_material(id))
            .map(|material| material.hint.host.device_public_key)
        else {
            return false;
        };
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        let _log = (app == fs_protocol::tree::FILES_APP).then(|| {
            let added: Vec<_> = hashes.iter().map(String::as_str).collect();
            self.file_log(workspace, Some((files::PUSH, &added)))
        });
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        if app == fs_protocol::tree::FILES_APP && !self.transfers_verified(workspace) {
            self.going_moved(workspace);
            return false;
        }
        let contents = hashes
            .iter()
            .map(|hash| (app.to_owned(), hash.clone()))
            .collect();
        self.push_to(workspace, host, contents);
        true
    }

    /// Push `contents` of `workspace`, each by its app and hash, to the host
    /// `host`, and keep each going until that host says it keeps it.
    fn push_to(&self, workspace: &str, host: [u8; 32], contents: Vec<(String, String)>) {
        let Some(id) = WorkspaceId::parse(workspace) else {
            return;
        };
        if contents.is_empty() {
            return;
        }
        let mut contents: Vec<(String, String)> = contents
            .into_iter()
            .map(|(app, hash)| (app, hash.to_ascii_lowercase()))
            .collect();
        let now = tilo_clock::unix_now_ms();
        let mut state = self.inner.content.pushes.state.lock_recover();
        // A replica reopening its store offers local blobs again. An offer is
        // neither the host's answer nor evidence the current tree names the blob.
        // Keep such a retry on the path that checks the tree and permission.
        if let Some(going) = state.going.get(workspace) {
            contents.retain(|(app, hash)| {
                !going.get(hash).is_some_and(|pending| {
                    pending.recovered && pending.host == host && pending.app == *app
                })
            });
        }
        if contents.is_empty() {
            return;
        }
        for (app, hash) in &contents {
            state
                .pushing_apps
                .insert((workspace.to_owned(), app.clone()));
            state.going.entry(workspace.to_owned()).or_default().insert(
                hash.clone(),
                Going {
                    recovered: false,
                    app: app.clone(),
                    host,
                    pushed_ms: now,
                },
            );
        }
        drop(state);
        self.going_moved(workspace);
        self.send_push(id, host, contents);
    }

    /// Send every piece of `contents`, each by its app and hash, to `host`, a
    /// host of `workspace`, behind what goes to that host now: one push goes to
    /// a host at a time. The link writing a push's frames is what the next push
    /// gathers until: it reads what waited meanwhile ([`Self::read_push`]), up to
    /// [`CONTENT_WINDOW_BYTES`], and the cycle repeats until nothing waits once a
    /// push has been written. A device writing one file after another sends its
    /// first at once, and under load one push is in flight while the next
    /// gathers, so a push carries what was written while the one before it went.
    /// Nothing here reads a clock.
    fn send_push(&self, workspace: WorkspaceId, host: [u8; 32], contents: Vec<(String, String)>) {
        // A write may run on a thread that is no runtime's: the service's writes thread carries
        // the push where its embedder named one, and with none the content stays going to be
        // pushed when a link starts, never holding up the write.
        let Some(runtime) = self.record_writes_runtime() else {
            return;
        };
        let key = (workspace, host);
        {
            let mut sending = self.inner.content.pushes.sending.lock_recover();
            if let Some(waiting) = sending.get_mut(&key) {
                waiting.extend(contents);
                return;
            }
            sending.insert(key, Vec::new());
        }
        let workspaces = self.downgrade();
        runtime.spawn(async move {
            let mut sending = Sending {
                workspaces: workspaces.clone(),
                key: Some(key),
            };
            let mut contents = unique(contents);
            // What the push before read ahead and did not use: the next one reads it no more.
            let mut kept = super::content::ReadKept::default();
            // The push before's frames, written: the read side of this push ends then.
            let mut written: Option<tokio::sync::oneshot::Receiver<()>> = None;
            loop {
                let Some(pushing) = workspaces.upgrade() else {
                    return;
                };
                // This push's frames, and the answer the read side of the push after ends on.
                let (writes_done, writes_written) = tokio::sync::oneshot::channel();
                let Some(read) =
                    pushing.push_now(workspace, host, contents, kept, written.take(), writes_done)
                else {
                    return;
                };
                let (left, read_ahead) = match read.await {
                    Ok(read) => read,
                    Err(error) => {
                        tracing::warn!(%workspace, %error, "reading what goes to the host ended early");
                        (Vec::new(), super::content::ReadKept::default())
                    }
                };
                kept = read_ahead;
                // This push's frames are written while the push after reads, and that read ends
                // when the link reports them: what is pushed until then joins it whole.
                let mut next = left;
                next.append(&mut pushing.take_waiting(key, None));
                written = if next.is_empty() {
                    // With nothing to read, the run ends only once this push's frames are written,
                    // so a host's link holds the frames of a few pushes at most, bounded by its
                    // room, and what is pushed meanwhile goes as one push after them.
                    drop(pushing);
                    let _ = writes_written.await;
                    let Some(pushing) = workspaces.upgrade() else {
                        return;
                    };
                    next = pushing.take_waiting(key, Some(&mut sending));
                    if next.is_empty() {
                        return;
                    }
                    None
                } else {
                    Some(writes_written)
                };
                contents = unique(next);
            }
        });
    }

    /// Start a push: its read side on a thread of its own ([`Self::read_push`]), and its send
    /// side on the runtime, each frame going to the link once it is full. The read side ends once
    /// the link has written the frames of `written`, the push before this one, and `writes_done`
    /// is answered once it has written this push's own, whether or not it could. `None` when this
    /// device holds no link to `host`.
    fn push_now(
        &self,
        workspace: WorkspaceId,
        host: [u8; 32],
        contents: Vec<(String, String)>,
        kept: super::content::ReadKept,
        written: Option<tokio::sync::oneshot::Receiver<()>>,
        writes_done: tokio::sync::oneshot::Sender<()>,
    ) -> Option<tokio::task::JoinHandle<ReadLeft>> {
        let serving = self
            .member_material(workspace)
            .is_some_and(|material| material.hint.host.device_public_key == host);
        let link = if serving {
            self.member_link(workspace)
        } else {
            self.inner.direct.link(workspace)
        }?;
        let cluster = workspace.to_string();
        let (frames, made) = tokio::sync::mpsc::channel::<NeighbourMsg>(2);
        let read = self.read_push(workspace, host, contents, kept, written, frames);
        // The frames go as the read side makes them, behind the push before's on the link: what
        // the push after waits for is `writes_done`, not this task's end.
        drop(tokio::spawn(send_frames(link, cluster, made, writes_done)));
        Some(read)
    }

    /// This push's read side, on a thread of its own: the contents read a few at once
    /// ([`super::content::ReadAhead`]) and each frame packed once it is full, so the first frames
    /// travel while the rest are read, and no more than a couple of frames wait in memory
    /// however much goes. What is pushed while these are read is drained into the same push
    /// between reads. It ends once `written` — the link's answer that the push before this one
    /// has written its frames — has come and nothing more waits, taking what was pushed until
    /// then, or at once when there is no push before it. It reads up to
    /// [`CONTENT_WINDOW_BYTES`], past which the link holds no more frames, and answers the
    /// content it did not read, left to the push after, and the bytes it read ahead and did not
    /// use, which the push after reads with.
    fn read_push(
        &self,
        workspace: WorkspaceId,
        host: [u8; 32],
        contents: Vec<(String, String)>,
        kept: super::content::ReadKept,
        written: Option<tokio::sync::oneshot::Receiver<()>>,
        frames: tokio::sync::mpsc::Sender<NeighbourMsg>,
    ) -> tokio::task::JoinHandle<ReadLeft> {
        let device = self.device_cert().device_public_key;
        let reading = self.clone();
        let waiting = self.clone();
        let key = (workspace, host);
        let read_cluster = workspace.to_string();
        // A file's bytes may be read from its Files daemon: on a thread of its own.
        tokio::task::spawn_blocking(move || {
            let _reads = tracing::trace_span!("pushes.read").entered();
            let wanted: Vec<neighbour_wire::content::Wanted> = contents
                .iter()
                .map(|(app_id, hash)| neighbour_wire::content::Wanted {
                    app_id: app_id.clone(),
                    hash: hash.clone(),
                    have: Vec::new(),
                })
                .collect();
            let mut ahead = super::content::ReadAhead::new(&wanted);
            ahead.take_kept(kept);
            // What the reads ahead read with, held by value: the shared threads read it.
            let reader: super::content::ReadContent = {
                let read_cluster = read_cluster.clone();
                std::sync::Arc::new(move |app: &str, hash: &str| {
                    reading.read_kept(&read_cluster, app, hash)
                })
            };
            let gone = std::cell::Cell::new(false);
            // The bytes this push reads before it goes, and what it leaves for the next one.
            let mut read_bytes = 0_usize;
            let mut left: Vec<(String, String)> = Vec::new();
            let mut packer = Packer::new(
                peer_handle(&device),
                peer_handle(&host),
                &read_cluster,
                |frame| {
                    if frames.blocking_send(frame).is_err() {
                        gone.set(true);
                    }
                },
            );
            let mut written = written;
            let mut contents = contents;
            loop {
                for (app, hash) in &contents {
                    // The push was dropped: nothing carries the rest, and it stays going for
                    // the next one.
                    if gone.get() {
                        break;
                    }
                    // At the window, the rest is the next push's: this one goes now, and the
                    // content that waits is read when the link takes it.
                    if read_bytes >= CONTENT_WINDOW_BYTES {
                        left.push((app.clone(), hash.clone()));
                        continue;
                    }
                    let Some(bytes) = ahead.read(app, hash, &reader) else {
                        tracing::debug!(cluster = %read_cluster, %hash, "content to push is no longer kept here");
                        continue;
                    };
                    read_bytes = read_bytes.saturating_add(bytes.len());
                    pack(&mut packer, (app, hash), bytes);
                }
                if gone.get() || read_bytes >= CONTENT_WINDOW_BYTES {
                    break;
                }
                // What was pushed while these were read joins this push, now: nothing decides
                // that on a clock.
                let more = waiting.take_waiting(key, None);
                if !more.is_empty() {
                    ahead.name_more(&more);
                    contents = more;
                    continue;
                }
                // Nothing is queued: the read side ends once the link has written the frames of
                // the push before this one, taking what was pushed until then.
                let Some(pushed) = written.take() else {
                    break;
                };
                wait_written(pushed);
                let more = waiting.take_waiting(key, None);
                if more.is_empty() {
                    break;
                }
                ahead.name_more(&more);
                contents = more;
            }
            packer.finish();
            (left, ahead.kept())
        })
    }

    /// What is queued to go to `key` behind the push reading now, taken: each
    /// content once, so a piece pushed again while it waited goes once. With
    /// `ending`, the run of pushes to that host ends when nothing is queued,
    /// under the lock the take holds, so a content pushed after it starts a
    /// run of its own rather than waiting here.
    fn take_waiting(&self, key: PushedTo, ending: Option<&mut Sending>) -> Vec<(String, String)> {
        let mut sending = self.inner.content.pushes.sending.lock_recover();
        let taken = sending
            .get_mut(&key)
            .map(std::mem::take)
            .unwrap_or_default();
        if taken.is_empty()
            && let Some(ending) = ending
        {
            sending.remove(&key);
            ending.key = None;
        }
        drop(sending);
        unique(taken)
    }

    /// Push again what is still going to the host of `workspace`: all of it
    /// when `all`, as a link to the host starts, and otherwise what went
    /// unanswered past its patience.
    pub(super) fn push_again(&self, workspace: &str, all: bool) {
        let Some(id) = WorkspaceId::parse(workspace) else {
            return;
        };
        let now = tilo_clock::unix_now_ms();
        let due: Vec<([u8; 32], String, String)> = {
            let mut state = self.inner.content.pushes.state.lock_recover();
            state
                .going
                .get_mut(workspace)
                .map(|going| {
                    going
                        .iter_mut()
                        .filter(|(_, going)| {
                            !going.recovered
                                && (all || now.saturating_sub(going.pushed_ms) >= PUSH_PATIENCE_MS)
                        })
                        .map(|(hash, going)| {
                            going.pushed_ms = now;
                            (going.host, going.app.clone(), hash.clone())
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut by_host: BTreeMap<[u8; 32], Vec<(String, String)>> = BTreeMap::new();
        for (host, app, hash) in due {
            by_host.entry(host).or_default().push((app, hash));
        }
        for (host, contents) in by_host {
            self.send_push(id, host, contents);
        }
    }

    /// Keep pushing what goes to the hosts of `workspace` over `link`, for as long as the link
    /// lasts: all of it again as a link starts, whichever device dialled it (a holder that
    /// restarted reaches this one as often as this one reaches it), and what went unanswered
    /// past its patience.
    pub(super) fn keep_pushing(&self, workspace: &str, link: &tilo_peer_state::direct::DirectSync) {
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        drop(self.file_log(workspace, None));
        let mut linked = link.content_linked();
        let workspaces = self.downgrade();
        let workspace = workspace.to_owned();
        // The link may start off any runtime: the service's writes thread carries the loop
        // where its embedder named one, and with none the content goes when the link starts.
        let Some(runtime) = self.record_writes_runtime() else {
            return;
        };
        let tracked_name = workspace.clone();
        let handle = runtime.spawn(async move {
            let mut look = tokio::time::interval(PUSH_LOOK_EVERY);
            look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let all = tokio::select! {
                    changed = linked.changed() => {
                        if changed.is_err() {
                            return;
                        }
                        true
                    }
                    _ = look.tick() => false,
                };
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                workspaces.push_again(&workspace, all);
                #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
                workspaces.resume_files(&workspace, all).await;
            }
        });
        self.track_workspace_task(&tracked_name, handle.abort_handle());
    }

    /// The host of `workspace` said it keeps `hash`, which this device pushed:
    /// it goes no more.
    pub(super) fn content_pushed(&self, workspace: &str, hash: &str) {
        self.contents_pushed(workspace, &[hash]);
    }

    /// [`Self::content_pushed`] for each of `hashes`, which one answer named:
    /// what is still going is told once for all of them.
    pub(super) fn contents_pushed(&self, workspace: &str, hashes: &[&str]) {
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        let _log = self.file_log(workspace, Some((files::DONE, hashes)));
        let answered = self
            .inner
            .content
            .pushes
            .state
            .lock_recover()
            .going
            .get_mut(workspace)
            .is_some_and(|going| {
                // Every one is taken off, not only up to the first that was going.
                let removed = hashes
                    .iter()
                    .filter(|hash| going.remove(&hash.to_ascii_lowercase()).is_some())
                    .count();
                removed > 0
            });
        if answered {
            self.going_moved(workspace);
        }
    }

    /// The host of `workspace` refused `hash`, which this device pushed, past
    /// a limit its owners set: it goes no more, and the refusal the host
    /// recorded in the workspace says why. Whether it was this device's push.
    pub(super) fn push_refused(&self, workspace: &str, hash: &str) -> bool {
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        let _log = self.file_log(workspace, Some((files::DONE, &[hash])));
        let refused = self
            .inner
            .content
            .pushes
            .state
            .lock_recover()
            .going
            .get_mut(workspace)
            .and_then(|going| going.remove(&hash.to_ascii_lowercase()))
            .is_some();
        if refused {
            tracing::info!(%workspace, %hash, "the workspace's server refused a file past a limit");
            self.going_moved(workspace);
        }
        refused
    }

    /// What goes to the hosts of `workspace` moved: whoever waits for it to
    /// arrive looks again, and the workspace's copy status says how much of
    /// its content is on this device alone.
    fn going_moved(&self, workspace: &str) {
        self.inner.content.pushes.moved.notify_waiters();
        let going = u32::try_from(self.content_going(workspace)).unwrap_or(u32::MAX);
        let (workspaces, workspace) = (self.clone(), workspace.to_owned());
        let work = async move { workspaces.lacks_content(&workspace, going).await };
        // The push is written from whichever thread the app's write ran on, which is not always
        // a runtime's. The service's writes thread carries it where its embedder named one; with
        // no runtime at all there is no pass to read the status on, and the pushes still going
        // are looked at again when a link starts.
        if let Some(runtime) = self.record_writes_runtime() {
            runtime.spawn(work);
        }
    }

    /// Push `server`, a server taking `workspace` over from this device, the
    /// content this device keeps of it, and wait for the server to say it
    /// keeps it all: what its records name, as far as they open here, and
    /// what this device keeps for the members who pushed it here.
    ///
    /// # Errors
    ///
    /// The server did not keep all of it within [`super::hosts`]' patience.
    pub(super) async fn hand_content_to(
        &self,
        workspace: &str,
        server: [u8; 32],
    ) -> Result<(), String> {
        let mut kept: BTreeSet<(String, String)> = self
            .inner
            .content
            .keepers()
            .iter()
            .flat_map(|keeper| keeper.holdings(workspace))
            .collect();
        for (app, record) in self
            .workspace_document_routes(workspace)
            .await
            .unwrap_or_default()
        {
            let Ok(Some(bytes)) = self.resource_document(workspace, &app, &record).await else {
                continue;
            };
            for hash in content_of(&app, &bytes).unwrap_or_default() {
                kept.insert((app.clone(), hash));
            }
        }
        let kept = kept
            .into_iter()
            .filter(|(app, hash)| self.read_kept(workspace, app, hash).is_some())
            .collect();
        self.push_to(workspace, server, kept);
        match self
            .content_delivered(workspace, super::hosts::CONTENT_SETTLES_WITHIN)
            .await
        {
            0 => Ok(()),
            going => Err(format!(
                "the server {} does not keep {going} files of the workspace yet",
                hex::encode(server)
            )),
        }
    }

    /// Push each of `contents`, content members pushed to this host (its app,
    /// its hash, and the devices that pushed it), on to the other holders of
    /// `workspace`, all but the devices that pushed it, which keep it already:
    /// each holder keeps the workspace's content whole, whichever of them a
    /// member reaches. The holders are read once for all of them.
    pub async fn hand_on_content(&self, workspace: &str, contents: &[HandedOn]) {
        let Ok(hosts) = self.hosts(workspace).await else {
            return;
        };
        let own = self.device_cert().device_public_key;
        for hint in hosts {
            let host = hint.host.device_public_key;
            if host == own {
                continue;
            }
            let handed = contents
                .iter()
                .filter(|content| !content.pushed_by.contains(&host))
                .map(|content| (content.app.clone(), content.hash.clone()))
                .collect();
            self.push_to(workspace, host, handed);
        }
    }

    /// This host let go of `hash` of `app` of `workspace`, which no member
    /// holds any more: it pushes it on no more, and the workspace's other
    /// holders hear that this host lets go of its own hold on it.
    pub fn content_let_go(&self, workspace: &str, app: &str, hash: &str) {
        let Some(id) = WorkspaceId::parse(workspace) else {
            return;
        };
        let dropped = self
            .inner
            .content
            .pushes
            .state
            .lock_recover()
            .going
            .get_mut(workspace)
            .and_then(|going| going.remove(hash))
            .is_some();
        if dropped {
            self.going_moved(workspace);
        }
        let Some(link) = self.inner.direct.link(id) else {
            return;
        };
        let release = NeighbourMsg::DocumentContentReleased {
            requester: peer_handle(&self.device_cert().device_public_key),
            app_id: app.to_owned(),
            cluster_id: workspace.to_owned(),
            hash: hash.to_owned(),
        };
        if let Err(error) = link.send(release) {
            tracing::debug!(%workspace, %error, "the other holders did not hear the host let go");
        }
    }

    /// How many contents this device pushed to the host of `workspace` that
    /// the host has not said it keeps, and how many versions its folders wrote
    /// and have not pushed yet: what is on this device alone.
    #[must_use]
    pub fn content_going(&self, workspace: &str) -> usize {
        let (going, unpushed) = self.going_counts(workspace);
        going.saturating_add(unpushed)
    }

    /// Until a pending transfer log can be read, the service cannot know that every
    /// push has completed. Keep this separate from an observed number of missing blobs.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    pub(crate) fn transfers_verified(&self, workspace: &str) -> bool {
        !self
            .inner
            .content
            .pushes
            .state
            .lock_recover()
            .unverified
            .contains(workspace)
    }

    /// The contents of `workspace` pushed and not answered yet, and the versions its folders
    /// wrote and have not handed to the pushes yet ([`Self::content_going`]).
    pub(super) fn going_counts(&self, workspace: &str) -> (usize, usize) {
        let state = self.inner.content.pushes.state.lock_recover();
        let going = state
            .going
            .get(workspace)
            .map_or(0, BTreeMap::len)
            .saturating_add(state.versions.get(workspace).map_or(0, BTreeSet::len))
            .saturating_add(usize::from(state.unverified.contains(workspace)));
        let unpushed: usize = state
            .unpushed
            .get(workspace)
            .into_iter()
            .flatten()
            .filter_map(std::sync::Weak::upgrade)
            .map(|count| count.load(Ordering::Acquire))
            .sum();
        drop(state);
        (going, unpushed)
    }

    /// Count `unpushed`, the versions a folder of `workspace` wrote here and has not pushed yet,
    /// as going ([`Self::content_going`]) for as long as it lives: between a write and its push
    /// the folder reads what the version is made of, and the version is on this device alone
    /// meanwhile, though nothing of it is pushed yet.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    pub(crate) fn count_unpushed(&self, workspace: &str, unpushed: &Arc<AtomicUsize>) {
        let mut state = self.inner.content.pushes.state.lock_recover();
        let counted = state.unpushed.entry(workspace.to_owned()).or_default();
        counted.retain(|count| count.strong_count() > 0);
        counted.push(Arc::downgrade(unpushed));
        drop(state);
    }

    /// A folder of `workspace` started or stopped holding versions it has not pushed: whoever
    /// waits for what goes looks again.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    pub(crate) fn unpushed_moved(&self, workspace: &str) {
        self.going_moved(workspace);
    }

    /// The pushes of `workspace` still going, for a caller deciding many of them at once: each
    /// answer takes the state's lock once for the whole run instead of once for every push
    /// ([`GoingNow::any`]).
    #[must_use]
    pub fn going_now<'a>(&'a self, workspace: &'a str) -> GoingNow<'a> {
        GoingNow {
            state: self.inner.content.pushes.state.lock_recover(),
            workspace,
        }
    }

    /// Resolves once something this device pushed is kept, refused or let go, or a push starts:
    /// what a caller waiting for one of its pushes looks again on. Create it before looking, so
    /// a move between the look and the wait is not missed.
    pub fn content_moved(&self) -> tokio::sync::futures::Notified<'_> {
        self.inner.content.pushes.moved.notified()
    }

    /// Wait until the host of `workspace` keeps everything this device pushed to it, giving up
    /// if no file is confirmed for `within`: what leaving the workspace or handing it over waits
    /// for. How many contents are still going when it stops.
    pub async fn content_delivered(&self, workspace: &str, within: Duration) -> usize {
        let mut last = self.content_going(workspace);
        let mut last_progress = tilo_clock::now();
        loop {
            if last == 0 {
                return 0;
            }
            let moved = self.inner.content.pushes.moved.notified();
            let going = self.content_going(workspace);
            if going == 0 {
                return 0;
            }
            if going < last {
                last = going;
                last_progress = tilo_clock::now();
            }
            let Some(remaining) = within.checked_sub(last_progress.elapsed()) else {
                return going;
            };
            tracing::info!(%workspace, going, "files are still going to the workspace's server");
            if tokio::time::timeout(remaining, moved).await.is_err() {
                return self.content_going(workspace);
            }
        }
    }

    /// This device's own write reached `app`'s `record` of `workspace`: the
    /// content the record named and names no more, that the host keeps, and
    /// that no other record this device wrote names, is released at the host,
    /// as [`released_content`] decides. Only an app this device pushed content
    /// of is read, and a record once at a time: the writes that land while it
    /// is read are looked at together after, so a record taking thousands of
    /// writes is not read whole for each.
    pub(super) fn own_write_landed(&self, workspace: &str, app: &str, record: &str) {
        // A write may run on a thread that is no runtime's: the read goes on the service's
        // writes thread where its embedder named one, and is skipped otherwise, where nothing
        // could be released yet.
        let Some(runtime) = self.record_writes_runtime() else {
            return;
        };
        let key = (workspace.to_owned(), app.to_owned(), record.to_owned());
        {
            let mut state = self.inner.content.pushes.state.lock_recover();
            if !state
                .pushing_apps
                .contains(&(workspace.to_owned(), app.to_owned()))
            {
                return;
            }
            if let Some(again) = state.reading.get_mut(&key) {
                *again = true;
                return;
            }
            state.reading.insert(key.clone(), false);
        }
        let workspaces = self.clone();
        runtime.spawn(async move {
            let (workspace, app, record) = &key;
            loop {
                workspaces.own_write_named(workspace, app, record).await;
                if !workspaces.read_again(&key) {
                    break;
                }
            }
        });
    }

    /// Whether another write of the record `key` landed while it was read:
    /// it is read again then, and is no longer being read otherwise.
    fn read_again(&self, key: &(String, String, String)) -> bool {
        let mut state = self.inner.content.pushes.state.lock_recover();
        let again = state.reading.get(key) == Some(&true);
        if again {
            state.reading.insert(key.clone(), false);
        } else {
            state.reading.remove(key);
        }
        again
    }

    /// What `app`'s `record` of `workspace` names now, against what it named
    /// as last read: what it names no more is released at the host.
    async fn own_write_named(&self, workspace: &str, app: &str, record: &str) {
        let Some(id) = WorkspaceId::parse(workspace) else {
            return;
        };
        // A Files tree record is one part of a chunked tree: a read of it names the files that
        // part holds and not the tree's other parts, so it cannot say that content another part
        // names is named no more. Releasing on that read deletes content the tree still names.
        // Files content is let go of with the tree read whole, not from one of its parts.
        if !releases_content(app) {
            return;
        }
        let Ok(Some(bytes)) = self.resource_document(workspace, app, record).await else {
            return;
        };
        let Ok(names) = content_of(app, &bytes) else {
            return;
        };
        let names: BTreeSet<String> = names.into_iter().collect();
        let released: Vec<String> = {
            let mut state = self.inner.content.pushes.state.lock_recover();
            let key = (workspace.to_owned(), app.to_owned(), record.to_owned());
            let Some(before) = state.named.remove(&key) else {
                // Its first read here: nothing was named before, so nothing is let go of.
                state.named.insert(key, names);
                return;
            };
            let (held, dropped) = released_content(
                &state.named,
                state.going.get(workspace),
                workspace,
                &before,
                &names,
            );
            state.named.insert(key, held);
            drop(state);
            dropped
        };
        self.going_moved(workspace);
        let Some(link) = self.member_link(id) else {
            return;
        };
        let requester = peer_handle(&self.device_cert().device_public_key);
        for hash in released {
            let release = NeighbourMsg::DocumentContentReleased {
                requester,
                app_id: app.to_owned(),
                cluster_id: workspace.to_owned(),
                hash,
            };
            if let Err(error) = link.send(release) {
                tracing::debug!(%workspace, %error, "a release did not reach the host");
            }
        }
    }

    /// Whether the device `device` may write `app`'s records in `workspace`
    /// now: what a host takes content pushed to it from.
    pub async fn may_push_content(&self, workspace: &str, device: [u8; 32], app: &str) -> bool {
        use tilo_action_policy::TreePath;
        use tilo_action_types::ActionKind;
        let Some(peer) = self.state(workspace).await else {
            return false;
        };
        let now = super::clock::system_time(tilo_clock::unix_now_ns());
        peer.permissions(device, now).is_ok_and(|member| {
            member.allows(
                &TreePath::workspace(workspace).app(app),
                ActionKind::Undoable,
                now,
            )
        })
    }
}

/// The pushes of a workspace still going, asked many at once under the state's lock
/// ([`Workspaces::going_now`]): whether any of the content a push was made of is still going.
pub struct GoingNow<'a> {
    state: std::sync::MutexGuard<'a, Pushed>,
    workspace: &'a str,
}

impl GoingNow<'_> {
    /// Whether any of `hashes`, content this device pushed to the host of the workspace, is
    /// still going: not yet kept there, refused or let go.
    #[must_use]
    pub fn any(&self, hashes: &[String]) -> bool {
        self.state
            .going
            .get(self.workspace)
            .is_some_and(|going| hashes.iter().any(|hash| going.contains_key(hash)))
    }
}

/// Content a member pushed to a host, which the host hands on to the workspace's other holders
/// ([`Workspaces::hand_on_content`]).
pub struct HandedOn {
    /// The app whose record names it.
    pub app: String,
    /// Its address.
    pub hash: String,
    /// The devices that pushed it, which keep it already.
    pub pushed_by: Vec<[u8; 32]>,
}

/// The content `document`, a saved Automerge record of `app`, names now, by
/// the references records name content with: each value written as a kept
/// `Bytes` value ([`tilo_resource::Bytes::stored_address`]) or as a
/// `tilo.content:` address ([`tilo_actions::content_hash`]), a file's
/// `tilo-blob://` address, a rich text's picture under its `blob` attribute,
/// and, in a record of the Files tree, the content of each file not in its
/// trash and each version a branch kept. A value that only looks like an
/// address (a device key, an id) names nothing: no content stands behind it.
///
/// # Errors
///
/// Why it does not load.
pub fn content_of(app: &str, document: &[u8]) -> Result<Vec<String>, String> {
    let doc = AutoCommit::load(document).map_err(|error| error.to_string())?;
    let mut named = BTreeSet::new();
    references_in(&doc, &ROOT, &mut named);
    #[cfg(feature = "files")]
    if app == tilo_app_id::apps::FILE_EXPLORER {
        files_content(&doc, document, &mut named)?;
    }
    #[cfg(not(feature = "files"))]
    let _ = app;
    Ok(named.into_iter().collect())
}

/// Whether a write of `app`'s record can tell what content the record names no more, and so
/// let go of it: true for a record read whole, false for one part of a chunked tree, whose read
/// names the nodes that part holds and not the tree's others.
fn releases_content(app: &str) -> bool {
    #[cfg(feature = "files")]
    if app == tilo_app_id::apps::FILE_EXPLORER {
        return false;
    }
    let _ = app;
    true
}

/// What `before` named that `names` no longer does, and that this device may let go of now,
/// with what its record names from now on: each dropped hash that was still going stays named
/// by the record, so the write after it is kept can release it. Content still going to the host
/// was never kept there: the host holds nothing to release, and taking it off the pushes would
/// stop the only copy from reaching the host at all.
///
/// A record read that names less than the record named before — a part of a chunked tree read
/// as the whole, or a record read at a revision the host has not all of — therefore cannot cut
/// a push short.
fn released_content(
    records: &BTreeMap<(String, String, String), BTreeSet<String>>,
    going: Option<&BTreeMap<String, Going>>,
    workspace: &str,
    before: &BTreeSet<String>,
    now: &BTreeSet<String>,
) -> (BTreeSet<String>, Vec<String>) {
    let mut held = now.clone();
    let mut released = Vec::new();
    for hash in before.difference(now) {
        if going.is_some_and(|going| going.contains_key(hash)) {
            held.insert(hash.clone());
        } else if !records
            .iter()
            .any(|((held, ..), named)| held == workspace && named.contains(hash))
        {
            released.push(hash.clone());
        }
    }
    (held, released)
}

/// Add the content every value under `obj` of `doc` names by reference to
/// `named`.
fn references_in(doc: &AutoCommit, obj: &ObjId, named: &mut BTreeSet<String>) {
    let values: Vec<(Option<ObjId>, Option<String>)> = match doc.object_type(obj) {
        Ok(ObjType::Map | ObjType::Table) => doc
            .map_range(obj, ..)
            .map(|item| value_of(item.id(), &item.key, &item.value))
            .collect(),
        Ok(ObjType::List) => doc
            .list_range(obj, ..)
            .map(|item| value_of(item.id(), "", &item.value))
            .collect(),
        Ok(ObjType::Text) | Err(_) => return,
    };
    for (child, text) in values {
        if let Some(address) = text {
            named.insert(address);
        }
        if let Some(child) = child {
            references_in(doc, &child, named);
        }
    }
}

/// An item's object, to read under it, or the content it names, kept under
/// `key` ([`tilo_automerge::rich_text::ATTR_BLOB`] names a picture's content).
fn value_of(id: ObjId, key: &str, value: &ValueRef<'_>) -> (Option<ObjId>, Option<String>) {
    match value {
        ValueRef::Object(_) => (Some(id), None),
        ValueRef::Scalar(ScalarValueRef::Str(text)) => (None, reference_address(key, text)),
        ValueRef::Scalar(_) => (None, None),
    }
}

/// The address the reference `text`, kept under `key`, names its content by,
/// as the content store keeps it: a `Bytes` reference, a `tilo.content:`
/// address, a file's `tilo-blob://` address, or, under a rich text's picture
/// attribute, the hash alone.
fn reference_address(key: &str, text: &str) -> Option<String> {
    tilo_resource::Bytes::stored_address(text)
        .or_else(|| tilo_actions::content_hash(text).and_then(tilo_content::content_address))
        .or_else(|| {
            text.strip_prefix(tilo_content::BLOB_SCHEME)
                .and_then(tilo_content::content_address)
        })
        .or_else(|| {
            (key == tilo_automerge::rich_text::ATTR_BLOB)
                .then(|| tilo_content::content_address(text))
                .flatten()
        })
}

/// Add the content the Files tree `document` (its index or one of its chunks)
/// names to `named`: each file's content, unless it is in the trash, and each
/// earlier version a branch of the workspace kept.
///
/// # Errors
///
/// The tree's nodes are malformed.
#[cfg(feature = "files")]
fn files_content(
    doc: &AutoCommit,
    document: &[u8],
    named: &mut BTreeSet<String>,
) -> Result<(), String> {
    use automerge::Value;
    let tree = fs_protocol::tree::Tree::of_document(document).map_err(|error| error.to_string())?;
    for (id, node) in &tree.nodes {
        if tree.trashed(id) {
            continue;
        }
        if let Some(address) = node.hash.as_deref().and_then(tilo_content::content_address) {
            named.insert(address);
        }
    }
    if let Ok(Some((Value::Object(ObjType::Map), aliases))) =
        doc.get(ROOT, fs_protocol::tree::FILE_VERSION_ALIASES_KEY)
    {
        for item in doc.map_range(&aliases, ..) {
            if let ValueRef::Scalar(ScalarValueRef::Str(version)) = item.value
                && fs_protocol::tree::is_file_content_hash(&version)
            {
                named.insert(version.to_string());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
