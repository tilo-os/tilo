//! A workspace's keys are looked up under its lock and waited for with the lock let go.
//!
//! A write is drafted and kept under its workspace's lock, and the device's key service can take
//! up to [`OPEN_WAIT`](super::sealed_documents::OPEN_WAIT) to open a group: the first write of a
//! document sealed to its own readers founds that group, and a device that just came to a
//! workspace waits to be let into it. Waited for under the lock, that would hold up every other
//! user of the workspace for as long (a hand-over catching the workspace up gives up first). So
//! under the lock a write only looks the keys up; when they are not here it lets the lock go,
//! waits for them, and takes the lock again to make the write anew against the workspace as it
//! stands then. What reads a record under the lock on its own (a compaction, a checkpoint's
//! check) asks for the keys in the background instead, and reads it the next time it runs.

use std::sync::Arc;

use key_group::{ContentKeys, KeysNow};

use super::sealed_documents::DocumentKeys;
use super::{DeviceKeys, HostedWorkspace};
use crate::documents::sealed::DocumentKeyAsk;

/// The keys of a group a write needs and this device does not hold yet: `readers`' group `group`
/// ([`GroupKeys::group_keys`](super::GroupKeys::group_keys)).
#[derive(Clone)]
pub(in crate::workspaces) struct WantedKeys {
    device: DeviceKeys,
    group: String,
    readers: String,
}

impl WantedKeys {
    pub(in crate::workspaces) fn new(device: &DeviceKeys, group: String, readers: String) -> Self {
        Self {
            device: Arc::clone(device),
            group,
            readers,
        }
    }

    /// The group the keys open, and the reader set it is of.
    pub(in crate::workspaces) fn names(&self) -> (&str, &str) {
        (&self.group, &self.readers)
    }

    /// Wait for the keys, opening the group when it has none yet: called with no workspace's
    /// lock taken.
    async fn arrive(&self) -> Result<ContentKeys, String> {
        match self
            .device
            .group_keys(&self.group, &self.readers, true)
            .await
        {
            Some(Ok(keys)) => Ok(keys),
            Some(Err(error)) => Err(error),
            None => Err("this device holds no keys of the document's readers yet".into()),
        }
    }

    /// Ask for the keys on a task of their own, which holds no workspace's lock: what reads a
    /// record under the lock without them reads it once they are here, the next time it runs.
    pub(in crate::workspaces) fn ask_later(self) {
        tokio::spawn(async move {
            if let Err(error) = self.arrive().await {
                tracing::debug!(group = %self.group, %error, "a group's keys are not here yet");
            }
        });
    }
}

/// The keys `ask` names, looked up and never waited for: what a holder of a workspace's lock
/// reads a document's keys with. [`Unkept::Keys`] when this device holds none of the group yet,
/// and [`Unkept::Busy`] while its key service is in a pass of its own: either way the ask is
/// made again where the write is, with the lock let go.
///
/// The lookup answers both in one look ([`KeysNow`]): a pass that ended between the lookup and
/// a second check of the service must not be read as the keys' absence, or the write would wait
/// for keys that were here, find them, and take the same keys as a group founded twice.
pub(in crate::workspaces) async fn looked_up(
    device: &DeviceKeys,
    ask: DocumentKeyAsk,
) -> Result<DocumentKeys, Unkept> {
    match device.group_keys_now(&ask.group, ask.readers()).await {
        KeysNow::Keys(keys) => Ok(ask.with_keys_now(device, keys).await),
        KeysNow::Busy => Err(Unkept::Busy(WantedKeys::new(
            device,
            ask.group.clone(),
            ask.readers().to_owned(),
        ))),
        KeysNow::Absent(_) | KeysNow::Uninvolved => Err(Unkept::Keys(WantedKeys::new(
            device,
            ask.group.clone(),
            ask.readers().to_owned(),
        ))),
    }
}

/// Why a write under its workspace's lock did not go through.
pub(in crate::workspaces) enum Unkept {
    /// It was refused, saying why.
    Refused(String),
    /// It needs keys this device does not hold yet: they are waited for with the lock let go,
    /// and the write is made again.
    Keys(WantedKeys),
    /// Its keys are here, but the key service was in a pass of its own when the write looked:
    /// the lookup waited the pass out, and the write is made again. Unlike [`Self::Keys`], the
    /// same keys may answer again: they were never absent.
    Busy(WantedKeys),
    /// It was drafted against a store that had not taken in a record the workspace holds: the
    /// store took it in, and the write is drafted again at once.
    Behind,
}

impl From<String> for Unkept {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

impl From<&str> for Unkept {
    fn from(why: &str) -> Self {
        Self::Refused(why.to_owned())
    }
}

impl std::fmt::Debug for Unkept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(why) => f.write_str(why),
            Self::Keys(wanted) | Self::Busy(wanted) => {
                write!(f, "waiting for the keys of {}", wanted.group)
            }
            Self::Behind => f.write_str("drafted before a record it changes was taken in"),
        }
    }
}

/// The waits of one write for its keys: the group it last waited for and the keys that answered,
/// so keys that arrived and are not there when the write looks under the lock end the write
/// rather than loop. Other keys of the same group answering are no loop: two devices created the
/// group at once, this device's genesis lost, and it joined the group that won (what it sealed
/// under its own opens for every reader once it hands those keys over), so the write is made
/// again under the winner's keys.
#[derive(Default)]
pub(in crate::workspaces) struct KeyWaits {
    answered: Option<(String, String, ContentKeys)>,
    /// Whether the write was drafted again for a record it was behind on ([`Unkept::Behind`]).
    behind: bool,
}

impl KeyWaits {
    /// Wait for the keys `unkept` names, with no workspace's lock taken: `Ok` to make the write
    /// again, else why it is refused.
    pub(in crate::workspaces) async fn wait(&mut self, unkept: Unkept) -> Result<(), String> {
        let wanted = match unkept {
            Unkept::Refused(why) => return Err(why),
            // Drafted again on what the store just took in, a write is behind no more: one that
            // is behind again took nothing in, and drafting it once more would never end.
            Unkept::Behind if self.behind => {
                return Err(
                    "the write was drafted again on the records it lacked and still lacked them"
                        .to_owned(),
                );
            }
            Unkept::Behind => {
                self.behind = true;
                return Ok(());
            }
            Unkept::Keys(wanted) => wanted,
            // The keys were here and the pass that hid them is waited out: they are no arrival
            // the write looked for and found gone, so they are not kept against it.
            Unkept::Busy(wanted) => {
                wanted.arrive().await?;
                return Ok(());
            }
        };
        let keys = wanted.arrive().await?;
        if let Some((group, readers, answered)) = &self.answered
            && *group == wanted.group
            && *readers == wanted.readers
            && answered.same_write_key(&keys)
        {
            return Err(format!(
                "the keys of {} arrived and were gone again when the write looked for them",
                wanted.group
            ));
        }
        self.answered = Some((wanted.group, wanted.readers, keys));
        Ok(())
    }
}

/// Make `write` under `state`'s lock until it goes through or is refused: when it needs keys this
/// device does not hold yet, the lock is let go (`write` owns the guard and drops it as it
/// answers), the keys are waited for, and `write` runs again under a new hold of the lock.
pub(in crate::workspaces) async fn write_with_keys<T, F, Fut>(
    state: &Arc<tokio::sync::Mutex<HostedWorkspace>>,
    mut write: F,
) -> Result<T, String>
where
    F: FnMut(tokio::sync::OwnedMutexGuard<HostedWorkspace>) -> Fut,
    Fut: Future<Output = Result<T, Unkept>>,
{
    let mut waits = KeyWaits::default();
    loop {
        let hosted = Arc::clone(state).lock_owned().await;
        match write(hosted).await {
            Ok(written) => return Ok(written),
            Err(unkept) => waits.wait(unkept).await?,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use key_group::{KeyGroup, KeysNow, MemberKey};

    use super::super::{GroupKeys, GroupKeysAnswerFuture, KeysNowFuture};
    use super::*;

    /// A device's keys of one group as they answer in turn: the first answer is the keys of a
    /// genesis that loses, the next the winner's, and the last answers from then on.
    struct Answers(Mutex<Vec<ContentKeys>>);

    impl GroupKeys for Answers {
        fn group_keys<'a>(
            &'a self,
            _workspace: &'a str,
            _readers: &'a str,
            _create: bool,
        ) -> GroupKeysAnswerFuture<'a> {
            let mut answers = self.0.lock().unwrap();
            let keys = if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers[0].clone()
            };
            Box::pin(std::future::ready(Some(Ok(keys))))
        }
    }

    fn created(group: &str) -> ContentKeys {
        KeyGroup::create(
            collab_types::WorkspaceId::parse(group).unwrap(),
            MemberKey::generate(group).unwrap(),
        )
        .unwrap()
        .content_keys()
        .unwrap()
    }

    /// Two devices created a group at once and this one's genesis lost: the keys its write
    /// waited for are gone when it looks, and the winner's answer. The write is made again under
    /// those, and only the same keys answering a second time ends it.
    #[tokio::test]
    async fn a_write_whose_keys_lost_to_another_genesis_is_made_again_under_the_winners() {
        let group = collab_types::WorkspaceId::new().to_string();
        let device: DeviceKeys =
            Arc::new(Answers(Mutex::new(vec![created(&group), created(&group)])));
        let wanted = || {
            Unkept::Keys(WantedKeys::new(
                &device,
                group.clone(),
                collab_types::EVERY_MEMBER.to_owned(),
            ))
        };
        let mut waits = KeyWaits::default();
        waits
            .wait(wanted())
            .await
            .expect("the keys of its own genesis");
        waits
            .wait(wanted())
            .await
            .expect("the winner's keys: the write is made again");
        let refused = waits
            .wait(wanted())
            .await
            .expect_err("the same keys answering again would loop");
        assert!(refused.contains("arrived and were gone again"), "{refused}");
    }

    /// A device whose key service is in a pass answers that it is busy, though it holds the
    /// keys, and its waiting lookup answers them: a key service that just joined a device's
    /// groups runs passes in quick succession while a write waits.
    struct BusyThenKeys(ContentKeys);

    impl GroupKeys for BusyThenKeys {
        fn group_keys<'a>(
            &'a self,
            _workspace: &'a str,
            _readers: &'a str,
            _create: bool,
        ) -> GroupKeysAnswerFuture<'a> {
            Box::pin(std::future::ready(Some(Ok(self.0.clone()))))
        }

        fn group_keys_now<'a>(
            &'a self,
            _workspace: &'a str,
            _readers: &'a str,
        ) -> KeysNowFuture<'a> {
            Box::pin(std::future::ready(KeysNow::Busy))
        }
    }

    /// A pass that ends before the write looks again is no absence of the keys: the lookup
    /// answers that it is busy in the same look that finds the service held. Read apart, a pass
    /// that let go between two looks counted the keys absent, the write waited for keys that were
    /// here and took the same keys answering again as a group founded twice, and a write that had
    /// done nothing wrong was refused.
    #[tokio::test]
    async fn a_lookup_that_found_the_service_in_a_pass_waits_it_out_rather_than_counting_the_keys_absent()
     {
        let group = collab_types::WorkspaceId::new().to_string();
        let device: DeviceKeys = Arc::new(BusyThenKeys(created(&group)));
        let ask = DocumentKeyAsk::of(&device, &group, ("test.app", "record"), false, None)
            .expect("a keys ask for the record");
        let asked = looked_up(&device, ask).await;
        let wanted = match asked {
            Err(Unkept::Busy(wanted)) => wanted,
            Err(other) => panic!("a pass is busy, not the keys' absence: {other:?}"),
            Ok(_) => panic!("a pass says the keys were not looked for"),
        };
        // Waited out, and the write made again: the same keys answering here are the pass's own,
        // never a genesis the write lost.
        let mut waits = KeyWaits::default();
        waits
            .wait(Unkept::Busy(wanted))
            .await
            .expect("the pass is waited out, not counted as an arrival that went");
    }
}
