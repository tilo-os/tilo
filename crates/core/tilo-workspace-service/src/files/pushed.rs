//! The versions written through a workspace's folder on this device, pushed to the device
//! serving the workspace. A version is this device's alone until that device keeps it.
//!
//! An editor saves a file often, and each save is a version. A file has one push going at a
//! time: the versions saved while it goes only replace the one that goes next, so a version a
//! later one replaced before it left is never pushed, and a file saved a hundred times while its
//! first push goes is pushed twice.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use iroh_blobs::Hash;
use tilo_fs::tree_sync::FILES_APP;
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;
use tokio::sync::Notify;

use crate::workspaces::Workspaces;

/// The bytes this device keeps under a hash, waited for on the calling thread: a version's
/// manifest, read from the store the folder wrote it to.
pub type Kept = Arc<dyn Fn(Hash) -> Option<Vec<u8>> + Send + Sync>;

/// How often what goes is looked at even when nothing said it moved: a host that dropped its
/// link answers nothing until it is back.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// The versions written into one workspace's files here, pushed to its host as they are written.
/// Dropping it stops the pushing; what was pushed stays in the workspace's push ledger.
pub struct WrittenPushes {
    shared: Arc<Shared>,
}

struct Shared {
    files: Mutex<Files>,
    /// The versions written since the files last took them in, in the order they were written.
    /// A save adds to these and nothing else, so it never waits while the pushes look at every
    /// file going under the files' lock.
    written: Mutex<Vec<(u64, Hash)>>,
    /// The newest version for each inode still in this adapter's care. None after
    /// drop. Never held across the manifest read, which can wait for another process.
    queued: Mutex<Option<BTreeMap<u64, Hash>>>,
    wrote: Notify,
    workspaces: Workspaces,
    workspace: String,
    /// The versions written and not pushed yet ([`Files::unpushed`]): the workspace counts
    /// them as going while they are read to push.
    unpushed: Arc<AtomicUsize>,
}

type ReadVersion = (u64, Hash, Option<Vec<String>>);

impl Shared {
    /// Serialize the handoff with a newer save and drop. The batch of blobs must
    /// be counted and durable before the original manifests can be forgotten.
    fn submit(&self, read: Vec<ReadVersion>) -> Option<Vec<(u64, Vec<String>)>> {
        let mut queued = self.queued.lock_recover();
        let waiting = queued.as_mut()?;
        let mut pushed = Vec::new();
        let mut handed = Vec::new();
        let mut missing = Vec::new();
        for (file, version, content) in read {
            if waiting.get(&file) != Some(&version) {
                pushed.push((file, Vec::new()));
                continue;
            }
            waiting.remove(&file);
            if let Some(content) = content {
                handed.push(version.to_hex());
                pushed.push((file, content));
            } else {
                missing.push(version.to_hex());
                pushed.push((file, Vec::new()));
            }
        }
        if !missing.is_empty() {
            self.workspaces
                .detach_versions(&self.workspace, missing.into_iter());
        }
        let content: Vec<_> = pushed
            .iter()
            .flat_map(|(_, content)| content.iter().cloned())
            .collect();
        if !content.is_empty() {
            if self
                .workspaces
                .submit_contents(&self.workspace, FILES_APP, &content)
            {
                let handed: Vec<_> = handed.iter().map(String::as_str).collect();
                self.workspaces.handed_versions(&self.workspace, &handed);
            } else {
                self.workspaces
                    .detach_versions(&self.workspace, handed.into_iter());
            }
        }
        drop(queued);
        Some(pushed)
    }

    /// Change the files, the versions written since taken in first, counting again what is not
    /// pushed yet under their lock and the written versions' lock, so two changes and a save
    /// count in the order they were made. Whether the count started or stopped being none, to
    /// tell with no lock held ([`Self::tell`]).
    fn change<T>(&self, change: impl FnOnce(&mut Files) -> T) -> (T, bool) {
        let mut files = self.files.lock_recover();
        let written = std::mem::take(&mut *self.written.lock_recover());
        for (file, version) in written {
            files.wrote(file, version);
        }
        let changed = change(&mut files);
        let written = self.written.lock_recover();
        let unpushed = files.unpushed().saturating_add(written.len());
        let before = self.unpushed.swap(unpushed, Ordering::AcqRel);
        drop(written);
        drop(files);
        (changed, (before == 0) != (unpushed == 0))
    }

    /// `file` now holds `version`: noted for the pushes to take in, and counted as not pushed
    /// at once. Whether the count stopped being none, to tell with no lock held, and whether
    /// this is the first version noted since the pushes last took them in: only that one wakes
    /// them, as every version noted after it is taken in with it.
    fn wrote(&self, file: u64, version: Hash) -> (bool, bool) {
        let mut written = self.written.lock_recover();
        let first = written.is_empty();
        written.push((file, version));
        // Counted under the written versions' lock, which a change counts them under too.
        let before = self.unpushed.fetch_add(1, Ordering::AcqRel);
        drop(written);
        (before == 0, first)
    }

    /// Tell whoever waits for what goes to look again, when `moved`.
    fn tell(&self, moved: bool) {
        if moved {
            self.workspaces.unpushed_moved(&self.workspace);
        }
    }
}

/// Each file's newest version not pushed yet, and what its push still waits for.
#[derive(Default)]
struct Files {
    /// The newest version of each file that was not pushed yet.
    newest: BTreeMap<u64, Hash>,
    /// The content each file's push waits for the host to keep; `None` while it is being read
    /// to push.
    going: BTreeMap<u64, Option<Vec<String>>>,
    /// How many of `going` are being read to push.
    reading: usize,
    /// How many of `going` were left the last time all of them were looked at.
    looked_at: usize,
}

impl Files {
    fn wrote(&mut self, file: u64, version: Hash) {
        self.newest.insert(file, version);
    }

    /// The versions due now, each file's newest whose last push the host has kept: they are
    /// being pushed from here on.
    ///
    /// Only the files saved again are looked at each time: a folder copied in has many thousands
    /// of pushes going while it is written, and the copy's every save waits for this lock. The
    /// pushes the host kept are let go of once as many again went out since the last time all
    /// were looked at.
    fn due(&mut self, going: impl Fn(&[String]) -> bool) -> Vec<(u64, Hash)> {
        if self.going.len() >= self.looked_at.saturating_mul(2).max(64) {
            self.going
                .retain(|_, waits| waits.as_deref().is_none_or(&going));
            self.looked_at = self.going.len();
        }
        let due: Vec<(u64, Hash)> = self
            .newest
            .iter()
            .filter(|(file, _)| {
                self.going
                    .get(file)
                    .is_none_or(|waits| waits.as_deref().is_some_and(|waits| !going(waits)))
            })
            .map(|(file, version)| (*file, *version))
            .collect();
        for (file, _) in &due {
            self.newest.remove(file);
            self.going.insert(*file, None);
        }
        self.reading = self.reading.saturating_add(due.len());
        due
    }

    /// `file`'s push went out, and waits for the host to keep `content`.
    fn pushed(&mut self, file: u64, content: Vec<String>) {
        if self
            .going
            .insert(file, Some(content))
            .is_some_and(|was| was.is_none())
        {
            self.reading = self.reading.saturating_sub(1);
        }
    }

    /// The versions written and not pushed yet: each file's newest that waits, and each being
    /// read to push.
    fn unpushed(&self) -> usize {
        self.newest.len().saturating_add(self.reading)
    }
}

impl WrittenPushes {
    /// Push what is written into `workspace`'s files, whose manifests `kept` reads, through
    /// `workspaces`.
    /// The pushing runs on the part's runtime, which ends with the part that asked for it: the
    /// push holds what it was asked by, and a runtime its caller drives only while it sets the
    /// folder up would leave it waiting.
    #[must_use]
    pub fn start(workspaces: Workspaces, workspace: WorkspaceId, kept: Kept) -> Self {
        let shared = Arc::new(Shared {
            files: Mutex::default(),
            written: Mutex::default(),
            queued: Mutex::new(Some(BTreeMap::new())),
            wrote: Notify::new(),
            workspaces: workspaces.clone(),
            workspace: workspace.to_string(),
            unpushed: Arc::default(),
        });
        workspaces.count_unpushed(&shared.workspace, &shared.unpushed);
        drop(tilo_rt::part().handle().spawn(push(
            Arc::downgrade(&shared),
            workspaces,
            workspace,
            kept,
        )));
        Self { shared }
    }

    /// Reserve the transfer before installing a locally stored version. This
    /// does not start a push. Only [`Self::wrote`] follows publication.
    ///
    /// # Errors
    /// The workspace is no longer held or its pending transfers could not be
    /// recorded. The caller must leave the previous version installed.
    pub fn prepare(&self, version: Hash) -> std::io::Result<()> {
        if self
            .shared
            .workspaces
            .reserve_version(&self.shared.workspace, &version.to_hex())
        {
            Ok(())
        } else {
            Err(std::io::Error::other(
                "could not record the pending Files transfer",
            ))
        }
    }

    /// `file` (its inode) now holds `version`.
    ///
    /// A folder copied in writes thousands of versions while the pushes take in the first: each
    /// save woke them, and the copy's thread gave up its core to the pushes once per file. The
    /// pushes take in every version noted at once, so only the first since they last did wakes
    /// them.
    pub fn wrote(&self, file: u64, version: Hash) {
        let mut queued = self.shared.queued.lock_recover();
        let Some(waiting) = queued.as_mut() else {
            return;
        };
        let copies = &self.shared.workspaces;
        let workspace = &self.shared.workspace;
        copies.queue_version(workspace, &version.to_hex());
        if let Some(old) = waiting.insert(file, version)
            && old != version
            && !waiting.values().any(|other| *other == old)
        {
            copies.handed_versions(workspace, &[&old.to_hex()]);
        }
        let (moved, first) = self.shared.wrote(file, version);
        drop(queued);
        self.shared.tell(moved);
        if first {
            self.shared.wrote.notify_one();
        }
    }
}

impl Drop for WrittenPushes {
    /// Hand the count to the service before the adapter disappears. A manifest
    /// read already in progress cannot publish an old version after this point.
    fn drop(&mut self) {
        let queued = self.shared.queued.lock_recover().take().unwrap_or_default();
        self.shared.workspaces.detach_versions(
            &self.shared.workspace,
            queued.into_values().map(|hash| hash.to_hex()),
        );
        self.shared.wrote.notify_one();
        let unpushed = self.shared.unpushed.swap(0, Ordering::AcqRel);
        self.shared.tell(unpushed > 0);
    }
}

/// Push each file's newest version once its last push is kept, for as long as `shared` lives.
async fn push(shared: Weak<Shared>, workspaces: Workspaces, workspace: WorkspaceId, kept: Kept) {
    let name = workspace.to_string();
    loop {
        let Some(held) = shared.upgrade() else {
            return;
        };
        let moved = workspaces.content_moved();
        // The whole run of pushes is decided under the state's lock once, not once each.
        let (due, moved_unpushed) = {
            let going = workspaces.going_now(&name);
            held.change(|files| files.due(|content| going.any(content)))
        };
        held.tell(moved_unpushed);
        if due.is_empty() {
            tokio::select! {
                () = held.wrote.notified() => {}
                () = moved => {}
                () = tokio::time::sleep(LOOK_EVERY) => {}
            }
            continue;
        }
        drop(moved);
        let kept = Arc::clone(&kept);
        let queue = Arc::clone(&held);
        let submitted = tokio::task::spawn_blocking(move || {
            let _pushes = tracing::trace_span!("pushes.due").entered();
            let read = due
                .into_iter()
                .map(|(file, version)| (file, version, version_content(&*kept, version)))
                .collect();
            queue.submit(read)
        })
        .await
        .unwrap_or_else(|error| std::panic::resume_unwind(error.into_panic()));
        let Some(pushed) = submitted else {
            return;
        };
        // Handed to the pushes, which count what it is made of as going until the host keeps it.
        let ((), moved_unpushed) = held.change(|files| {
            for (file, content) in pushed {
                files.pushed(file, content);
            }
        });
        held.tell(moved_unpushed);
    }
}

/// What `version`, a version this device wrote into the files of `workspace`, is made of, by
/// hash: its manifest and every chunk it lists, which go to the device serving the workspace,
/// each until that device keeps it ([`Workspaces::push_contents`]).
fn version_content(
    kept: &(dyn Fn(Hash) -> Option<Vec<u8>> + Send + Sync),
    version: Hash,
) -> Option<Vec<String>> {
    let bytes = kept(version)?;
    if Hash::new(&bytes) != version {
        return None;
    }
    let mut pushed = vec![version.to_hex()];
    if !tilo_fs::content::begins_manifest(&bytes) {
        return Some(pushed);
    }
    let manifest = tilo_fs::content::Manifest::decode(&bytes).ok()?;
    pushed.extend(
        manifest
            .chunks()
            .iter()
            .map(|chunk| Hash::from(chunk.hash).to_hex()),
    );
    Some(pushed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(n: u8) -> Hash {
        Hash::new([n])
    }

    /// An editor saving a file a hundred times while its first push goes pushes it twice: the
    /// first save, and the last once the first is kept. A version replaced before it left never
    /// goes, and another file's saves are not held up by it.
    #[test]
    fn saves_while_a_push_goes_push_only_the_newest_once_it_is_kept() {
        let mut files = Files::default();
        let kept = std::cell::RefCell::new(std::collections::BTreeSet::<String>::new());
        let going = |content: &[String]| content.iter().any(|hash| !kept.borrow().contains(hash));

        files.wrote(1, version(0));
        assert_eq!(files.due(going), vec![(1, version(0))]);
        files.pushed(1, vec![version(0).to_hex()]);

        for n in 1..=100 {
            files.wrote(1, version(n));
        }
        files.wrote(2, version(200));
        assert_eq!(
            files.due(going),
            vec![(2, version(200))],
            "the first file's push still goes; the other file goes at once"
        );
        assert!(files.due(going).is_empty(), "nothing is pushed twice");

        kept.borrow_mut().insert(version(0).to_hex());
        assert_eq!(
            files.due(going),
            vec![(1, version(100))],
            "once the first push is kept, only the newest save goes"
        );
    }

    /// A folder copied in pushes every file once: the pushes the host kept are let go of as the
    /// copy goes on, and a file saved again after its push was kept goes at once.
    #[test]
    fn pushes_kept_are_let_go_of_as_a_copy_goes_on() {
        let mut files = Files::default();
        let kept = std::cell::RefCell::new(std::collections::BTreeSet::<String>::new());
        let going = |content: &[String]| content.iter().any(|hash| !kept.borrow().contains(hash));
        for n in 0..=250u8 {
            files.wrote(u64::from(n), version(n));
            assert_eq!(files.due(going), vec![(u64::from(n), version(n))]);
            files.pushed(u64::from(n), vec![version(n).to_hex()]);
            kept.borrow_mut().insert(version(n).to_hex());
        }
        assert!(
            files.going.len() < 128,
            "{} pushes kept are still held",
            files.going.len()
        );
        files.wrote(3, version(3));
        assert_eq!(files.due(going), vec![(3, version(3))]);
    }

    /// A file saved while its version is still being read to push waits for that push, rather
    /// than going beside it.
    #[test]
    fn a_save_while_its_push_is_read_waits_for_it() {
        let mut files = Files::default();
        let going = |_: &[String]| false;
        files.wrote(1, version(1));
        assert_eq!(files.due(going), vec![(1, version(1))]);
        files.wrote(1, version(2));
        assert!(files.due(going).is_empty(), "the first is still being read");
        files.pushed(1, Vec::new());
        assert_eq!(files.due(going), vec![(1, version(2))]);
    }

    /// A version is on this device alone from the moment it is written, and still while what it
    /// is made of is read to push: what a folder says only it holds, and what a device leaving
    /// the workspace waits for, count it. A folder of a hundred thousand files is read for many
    /// seconds before the last of them is pushed, and meanwhile the earlier pushes are kept.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_version_being_read_to_push_is_still_going() {
        let scratch = tempfile::tempdir().unwrap();
        let (key, cert) = crate::workspaces::fixtures::hosting_device();
        let host = crate::workspaces::fixtures::test_host(scratch.path(), &key, &cert).await;
        let workspaces = host.workspaces().clone();
        let workspace = WorkspaceId::from_u128(0x7075_7368);
        let name = workspace.to_string();
        // The manifest's read waits until the test lets it end.
        let (reading, read_began) = std::sync::mpsc::channel::<()>();
        let (end_read, read_ends) = std::sync::mpsc::channel::<()>();
        let read_ends = Mutex::new(read_ends);
        let kept: Kept = Arc::new(move |_| {
            let _ = reading.send(());
            let _ = read_ends.lock_recover().recv();
            None
        });
        let written = WrittenPushes::start(workspaces.clone(), workspace, kept);
        assert_eq!(workspaces.content_going(&name), 0, "nothing is written yet");

        written.wrote(1, version(1));
        assert_eq!(
            workspaces.content_going(&name),
            1,
            "a version written is going before its push starts"
        );
        tokio::task::spawn_blocking(move || read_began.recv_timeout(Duration::from_secs(30)))
            .await
            .unwrap()
            .expect("the version is read to push");
        assert_eq!(
            workspaces.content_going(&name),
            1,
            "a version being read to push is going"
        );
        assert_eq!(
            workspaces
                .content_delivered(&name, Duration::from_millis(200))
                .await,
            1,
            "a device leaving waits for the version being read"
        );

        // Read, it is handed to the pushes, which count it from then on: this workspace has no
        // host to push it to here, so nothing of it goes on.
        end_read.send(()).unwrap();
        assert_eq!(
            workspaces
                .content_delivered(&name, Duration::from_secs(30))
                .await,
            0,
            "a version handed to the pushes is no longer counted as being read"
        );
        drop(written);
    }

    /// Versions written while the pushes read another are all pushed, though only the first of
    /// them woke the pushes.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_version_written_while_a_push_is_read_is_pushed() {
        let scratch = tempfile::tempdir().unwrap();
        let (key, cert) = crate::workspaces::fixtures::hosting_device();
        let host = crate::workspaces::fixtures::test_host(scratch.path(), &key, &cert).await;
        let workspaces = host.workspaces().clone();
        let workspace = WorkspaceId::from_u128(0x7761_6b65);
        // Each version read to push is told; the first read waits until the test lets it end.
        let (read, reads) = std::sync::mpsc::channel::<Hash>();
        let (end_read, read_ends) = std::sync::mpsc::channel::<()>();
        let read_ends = Mutex::new(Some(read_ends));
        let kept: Kept = Arc::new(move |version| {
            let _ = read.send(version);
            let first = read_ends.lock_recover().take();
            if let Some(ends) = first {
                let _ = ends.recv();
            }
            None
        });
        let written = WrittenPushes::start(workspaces, workspace, kept);
        let next = move || reads.recv_timeout(Duration::from_secs(30));

        written.wrote(1, version(1));
        let first = tokio::task::spawn_blocking(move || (next(), next))
            .await
            .unwrap();
        assert_eq!(first.0, Ok(version(1)), "the first version is read to push");
        let next = first.1;
        for n in 2..=40 {
            written.wrote(u64::from(n), version(n));
        }
        end_read.send(()).unwrap();
        let mut pushed = tokio::task::spawn_blocking(move || {
            (2..=40)
                .map(|_| next().expect("each version is read"))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap();
        pushed.sort_unstable_by_key(|hash| *hash.as_bytes());
        let mut wrote: Vec<Hash> = (2..=40).map(version).collect();
        wrote.sort_unstable_by_key(|hash| *hash.as_bytes());
        assert_eq!(pushed, wrote);
        drop(written);
    }
}
