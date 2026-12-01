//! The person's list of their workspaces, written by a device of theirs that administers their own
//! workspace.
//!
//! A workspace is listed when the person's own daemon makes one for them, redeems the invitation
//! into one, or lets one go, and when their device hands their own workspace to a server of
//! theirs: the server answers the other workspaces it keeps for them, and the device, which holds
//! their root, lists them under its own key before the hand-over is done, so a login that reads
//! the list from that server finds their workspaces, not an empty list. A server handed their own
//! workspace never writes the list itself; a host that merely admits someone holds no copy of
//! their own workspace and writes nothing either. A person whose root is kept in a page has their
//! own workspace founded by the server of the site they made it on, which writes their list as
//! it makes their workspaces.
//!
//! One writer runs for the person's list: the device that founded their own workspace, calling
//! these changes as part of the action that made the workspace, took the device into one that is
//! theirs or admitted the person, and carrying them to wherever that workspace is hosted. So the list is
//! complete without a desktop session, and a workspace removed is remembered as gone so a device
//! that was away lets it go too.

use tilo_resource::Invoke;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_server_protocol::workspaces::{IDENTITY_LIST, KeptWorkspace};
use tilo_user_identity::WorkspaceList;
use tilo_workspace_join::TransportHint;

use super::{Workspaces, person_workspace};

/// Where a workspace is kept: the device keeping it, and the address it signed for it when one of
/// the person's devices knows it.
#[derive(Clone, Debug)]
pub struct KeptAt {
    /// The device that keeps the workspace, by its key.
    pub device: [u8; 32],
    /// Its signed address for the workspace, where it offered one.
    pub hint: Option<TransportHint>,
}

/// The changes that list `workspace` as `name` in the person's list, with the address it is first
/// entered at when `kept` names one.
#[must_use]
pub fn listing(workspace: &str, name: &str, kept: Option<&KeptAt>) -> Vec<Invoke<WorkspaceList>> {
    let mut changes =
        vec![WorkspaceList::LIST_WORKSPACE.with((workspace.to_owned(), name.to_owned()))];
    if let Some(kept) = kept
        && let Some(hint) = &kept.hint
        && let Some(reach) = reaching(workspace, kept.device, hint)
    {
        changes.push(reach);
    }
    changes
}

/// The change that takes `workspace` off the person's list, remembered as gone.
#[must_use]
pub fn unlisting(workspace: &str) -> Invoke<WorkspaceList> {
    WorkspaceList::UNLIST_WORKSPACE.with(workspace.to_owned())
}

/// The change that says `device`, which keeps `workspace`, is reached for it at `hint`.
#[must_use]
pub fn reaching(
    workspace: &str,
    device: [u8; 32],
    hint: &TransportHint,
) -> Option<Invoke<WorkspaceList>> {
    let bytes = postcard::to_allocvec(hint).ok()?;
    Some(reaching_at(workspace, device, &hex::encode(bytes)))
}

/// [`reaching`] at the address `hint` already encoded: postcard, in hex, as a workspace's host
/// signed it.
#[must_use]
pub fn reaching_at(workspace: &str, device: [u8; 32], hint: &str) -> Invoke<WorkspaceList> {
    WorkspaceList::REACH_WORKSPACE.with((
        workspace.to_owned(),
        hex::encode(device),
        hint.to_owned(),
    ))
}

/// The change that says `device` is entered at `workspace` no more: it let it go.
#[must_use]
pub fn unreaching(workspace: &str, device: [u8; 32]) -> Invoke<WorkspaceList> {
    WorkspaceList::UNREACH_WORKSPACE.with((workspace.to_owned(), hex::encode(device)))
}

/// The change that shows `workspace` on `device`, one of the person's, or keeps it off there.
#[must_use]
pub fn showing(workspace: &str, device: [u8; 32], shown: bool) -> Invoke<WorkspaceList> {
    WorkspaceList::SHOW_WORKSPACE.with((workspace.to_owned(), hex::encode(device), shown))
}

/// The change that puts `workspace` right after `after` in the person's order.
#[must_use]
pub fn placing(workspace: &str, after: &str) -> Invoke<WorkspaceList> {
    WorkspaceList::PLACE_WORKSPACE.with((workspace.to_owned(), after.to_owned()))
}

impl Workspaces {
    /// Where `workspace` is kept, as this device reads its governance: the device keeping it, and
    /// the address it signed.
    pub async fn kept_at(&self, workspace: &str) -> Option<KeptAt> {
        let hosted = self.workspace(workspace).await.ok()?;
        let hosted = hosted.lock().await;
        let own = self.device_cert().device_public_key;
        let hosts = hosted.peer().governance().keeping_devices();
        drop(hosted);
        // The device keeping it: this one when it does, else the host of this member copy.
        let hint = hosts
            .iter()
            .find(|hint| hint.host.device_public_key == own)
            .cloned()
            .or_else(|| hosts.into_iter().next())?;
        let device = hint.host.device_public_key;
        Some(KeptAt {
            device,
            hint: Some(hint),
        })
    }

    /// List `workspace` as `name` in `person`'s own list, where this device hosts
    /// their own workspace: whether it wrote. A device that keeps no copy of it
    /// writes nothing, and neither does one keeping a copy another device hosts.
    pub async fn list_for(&self, person: &[u8; 32], workspace: &str, name: &str) -> bool {
        self.listing_landed(person, workspace, name)
            .await
            .unwrap_or(false)
    }

    /// [`Self::list_for`], telling a write that failed from one there was no need for: `None`
    /// where it failed, which is logged, else whether it wrote.
    pub async fn listing_landed(
        &self,
        person: &[u8; 32],
        workspace: &str,
        name: &str,
    ) -> Option<bool> {
        self.listed_for(person, workspace, name)
            .await
            .inspect_err(|error| {
                tracing::warn!(%error, %workspace, "the person's list of workspaces was not written");
            })
            .ok()
    }

    /// [`Self::list_for`], failing as the list's write failed: what a make of a workspace answers,
    /// so a list this device can never write, or waited for another device to let it write and
    /// was not let in, ends the make in those words rather than leaving it under way.
    ///
    /// # Errors
    /// The list's write failed.
    pub(super) async fn listed_for(
        &self,
        person: &[u8; 32],
        workspace: &str,
        name: &str,
    ) -> Result<bool, String> {
        // Their own workspace holds the list; the list never names it.
        if workspace == person_workspace_id(person) {
            return Ok(false);
        }
        // Whether there is a list to write is read before the workspace it would name is opened
        // for its address: a device that writes nothing here opens nothing either.
        if !self.writes_person_list(person).await {
            return Ok(false);
        }
        let kept = self.kept_at(workspace).await;
        let changes = listing(workspace, name, kept.as_ref());
        self.written_person_list(person, changes).await
    }

    /// [`Self::list_for`] by name alone, with no address to enter it at yet: a workspace on its
    /// way to the person's server, whose keep pass takes it in from the hand-over, never by
    /// joining it here first as a member. Whether it wrote.
    pub(super) async fn list_unplaced(
        &self,
        person: &[u8; 32],
        workspace: &str,
        name: &str,
    ) -> bool {
        if workspace == person_workspace_id(person) {
            return false;
        }
        self.write_person_list(person, listing(workspace, name, None))
            .await
    }

    /// Take `workspace` off `person`'s own list, remembered as gone, where this device holds it:
    /// whether it wrote.
    pub async fn unlist_for(&self, person: &[u8; 32], workspace: &str) -> bool {
        if workspace == person_workspace_id(person) {
            return false;
        }
        self.write_person_list(person, vec![unlisting(workspace)])
            .await
    }

    /// Move `workspace` to just after `after` in `person`'s own list, where this device writes it:
    /// whether it wrote.
    pub async fn place_for(&self, person: &[u8; 32], workspace: &str, after: &str) -> bool {
        if workspace == person_workspace_id(person) || after == person_workspace_id(person) {
            return false;
        }
        self.write_person_list(person, vec![placing(workspace, after)])
            .await
    }

    /// Show `workspace` on `device` in `person`'s own list, or keep it off that one: whether it
    /// wrote.
    pub async fn show_for(
        &self,
        person: &[u8; 32],
        workspace: &str,
        device: [u8; 32],
        shown: bool,
    ) -> bool {
        if workspace == person_workspace_id(person) {
            return false;
        }
        self.write_person_list(person, vec![showing(workspace, device, shown)])
            .await
    }

    /// Name `workspace` in `person`'s own list: whether it wrote. The workspace's own governance
    /// keeps the name every device reads; the list says it before one reaches it.
    pub async fn rename_for(&self, person: &[u8; 32], workspace: &str, name: &str) -> bool {
        if workspace == person_workspace_id(person) {
            return false;
        }
        self.write_person_list(person, listing(workspace, name, None))
            .await
    }

    /// Take this device's address for `workspace`, which it let go, off its person's list, as
    /// part of letting it go: the entry is under this device's own key, and no other device takes
    /// it off. A device that keeps no copy of their own workspace has no list to write, and one
    /// the list names no address of writes nothing.
    pub(super) async fn unreach_here(&self, workspace: &str) {
        let cert = self.device_cert();
        let (device, own) = (
            cert.device_public_key,
            person_workspace_id(&cert.user_public_key),
        );
        if workspace == own || self.state(&own).await.is_none() {
            return;
        }
        let key = hex::encode(device);
        let listed = person_workspace::read_on::<WorkspaceList>(self, &own, IDENTITY_LIST)
            .await
            .ok()
            .and_then(|list| {
                let id = tilo_server_protocol::WorkspaceId::parse(workspace)?;
                Some(list.get(id)?.addresses.contains_key(&key))
            })
            .unwrap_or(false);
        if !listed {
            return;
        }
        if let Err(error) = person_workspace::apply_actions_on(
            self,
            &own,
            IDENTITY_LIST,
            vec![unreaching(workspace, device)],
            None,
        )
        .await
        {
            tracing::warn!(%error, %workspace, "this device's address stays on the person's list");
        }
    }

    /// List every workspace this host records `person` in, one they made and one they were invited
    /// into, in their own list: what a device that founds their own workspace writes, so the list
    /// is as complete as this host knows it. Whether none of those writes failed: one that did is
    /// written again by the next listing.
    pub async fn list_known_for(&self, person: &[u8; 32]) -> bool {
        let mut landed = true;
        for (workspace, name) in self.known_for(person).await {
            landed &= self
                .listing_landed(person, &workspace, &name)
                .await
                .is_some();
        }
        landed
    }

    /// The workspaces of `person`'s this server keeps, each with its signed address for it: what
    /// it answers the device of theirs that hands it their own workspace, which lists them.
    pub(super) async fn keeps_for(&self, person: &[u8; 32]) -> Vec<KeptWorkspace> {
        let own = self.device_cert().device_public_key;
        let mut kept = Vec::new();
        for (workspace, name) in self.known_for(person).await {
            let Some(KeptAt {
                device,
                hint: Some(hint),
            }) = self.kept_at(&workspace).await
            else {
                continue;
            };
            let Ok(bytes) = postcard::to_allocvec(&hint) else {
                continue;
            };
            if device == own {
                kept.push(KeptWorkspace {
                    workspace,
                    name,
                    host_hint: hex::encode(bytes),
                });
            }
        }
        kept
    }

    /// List in `person`'s own list, under this device's key, each workspace `kept` names that the
    /// server `server` says it keeps for them, as it answered the hand-over of their own workspace.
    /// Only an address `server` signed for that workspace is taken: it names no workspace kept
    /// elsewhere. Whether every one landed.
    pub async fn list_kept_by(
        &self,
        person: &[u8; 32],
        server: [u8; 32],
        kept: &[KeptWorkspace],
    ) -> bool {
        let mut written = true;
        for entry in kept {
            let Ok(hint) = super::decode_hex::<TransportHint>(&entry.host_hint) else {
                written = false;
                continue;
            };
            let signed =
                tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint(
                    &hint,
                );
            let theirs = signed.is_ok_and(|signed| {
                signed.device_certificate.device_public_key == server
                    && signed.workspace_id.to_string() == entry.workspace
            });
            if !theirs || entry.workspace == person_workspace_id(person) {
                written = false;
                continue;
            }
            let at = KeptAt {
                device: server,
                hint: Some(hint),
            };
            written &= self
                .write_person_list(person, listing(&entry.workspace, &entry.name, Some(&at)))
                .await;
        }
        written
    }

    /// Every workspace this host records `person` in, but their own, by name.
    async fn known_for(&self, person: &[u8; 32]) -> Vec<(String, String)> {
        let their_own = person_workspace_id(person);
        let mut known: Vec<(String, String)> = Vec::new();
        if *person == self.device_cert().user_public_key {
            // What this host keeps that is theirs: the workspaces their member
            // list names them in. A host that runs other people's workspaces
            // beside them hosts those as well, and none of them is listed here.
            let now = tilo_clock::wall();
            for workspace in self.ids().await {
                let Ok(state) = self.workspace(&workspace.to_string()).await else {
                    continue;
                };
                let hosted = state.lock().await;
                let theirs = hosted
                    .peer()
                    .governance()
                    .member_list(now)
                    .is_ok_and(|list| {
                        list.members
                            .iter()
                            .any(|member| member.root() == Some(*person) && !member.removed)
                    });
                let listed = (hosted.workspace().to_owned(), hosted.name());
                drop(hosted);
                if theirs {
                    known.push(listed);
                }
            }
        }
        let own = self.own().map(|own| own.of(person)).unwrap_or_default();
        let mut invited = self.inner.memberships.of(person);
        invited.retain(|workspace| !own.contains(workspace));
        for workspace in own.into_iter().chain(invited) {
            if known.iter().any(|(held, _)| *held == workspace) {
                continue;
            }
            if let Ok(summary) = self.summary(&workspace).await {
                known.push((summary.workspace, summary.name));
            }
        }
        known.retain(|(workspace, _)| *workspace != their_own);
        known
    }

    /// Whether this device writes `person`'s own list: it hosts a copy of their own workspace,
    /// founded here, or one a device of theirs that may admit others keeps here.
    async fn writes_person_list(&self, person: &[u8; 32]) -> bool {
        let own = person_workspace_id(person);
        let cert = self.device_cert();
        let roots = cert.user_public_key == *person && cert.capabilities.can_admit_devices;
        if let Some(state) = self.state(&own).await {
            return roots || state.governance().founder() == Some(cert.device_public_key);
        }
        if roots {
            tracing::warn!(
                %own,
                "the person's list of workspaces is not written here: this device hosts no copy \
                 of their own workspace"
            );
        }
        false
    }

    /// Apply `changes` to `person`'s own workspace as the device that founded it: whether every
    /// one landed. The list is written by the device that founded their own workspace: the one
    /// that keeps their root, or the server that keeps it for a person whose root is kept in a
    /// page and so on no device that holds a workspace. A server handed their own workspace holds
    /// it without founding it, and writes nothing here. The founder writes it where it hosts that
    /// workspace, and where another device keeps it, through its copy carried there, as any
    /// record of theirs is written.
    async fn write_person_list(
        &self,
        person: &[u8; 32],
        changes: Vec<Invoke<WorkspaceList>>,
    ) -> bool {
        self.written_person_list(person, changes)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the person's list of workspaces was not written");
                false
            })
    }

    /// [`Self::write_person_list`], failing as the write failed.
    async fn written_person_list(
        &self,
        person: &[u8; 32],
        changes: Vec<Invoke<WorkspaceList>>,
    ) -> Result<bool, String> {
        // Only the device that hosts their own workspace writes its list: a device synced with
        // the one serving it reaches that list through it, and a write here would wait on the
        // group whose keys that device keeps — the wait a caller of this device's own work must
        // not spend on a workspace this computer has not entered yet.
        if !self.writes_person_list(person).await {
            return Ok(false);
        }
        let own = person_workspace_id(person);
        if changes.is_empty() {
            return Ok(true);
        }
        // One write for the whole listing: a listing is up to three changes of the one record, and
        // a write of it is a sync of the record's store. Written one change at a time, a workspace
        // made waits for the disk three times.
        person_workspace::apply_actions_on(self, &own, IDENTITY_LIST, changes, None).await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    //! The list's own actions: placing, showing, naming and unlisting a workspace, each written
    //! by the device that writes the person's list.

    use super::*;
    use tilo_server_protocol::WorkspaceId;

    use crate::workspaces::fixtures::{group_keys, hosting_device, test_host_holding};
    use crate::workspaces::person_workspace;

    #[allow(
        clippy::too_many_lines,
        reason = "one fixture walks the four writes the list answers"
    )]
    #[test]
    fn the_lists_actions_write_what_the_person_chose() {
        let root = tempfile::tempdir().expect("a state directory for the host");
        let (key, cert) = hosting_device();
        let desk = tilo_rt::app()
            .block_on(test_host_holding(root.path(), &key, &cert, group_keys()))
            .expect("the host runs");
        let person = cert.user_public_key;
        let first = uuid::Uuid::new_v4().to_string();
        let second = uuid::Uuid::new_v4().to_string();
        tilo_rt::app()
            .block_on(async {
                person_workspace::found_named_by_the_fixture(desk.workspaces())
                    .await
                    .expect("the person's own workspace is founded");
                assert!(
                    desk.workspaces().list_for(&person, &first, "First").await,
                    "the first is listed"
                );
                assert!(
                    desk.workspaces().list_for(&person, &second, "Second").await,
                    "the second is listed"
                );

                assert!(
                    desk.workspaces().place_for(&person, &first, &second).await,
                    "the first is placed after the second"
                );
                let list =
                    person_workspace::read::<WorkspaceList>(desk.workspaces(), IDENTITY_LIST)
                        .await
                        .expect("the list reads");
                assert_eq!(
                    list.listed()
                        .map(|(workspace, _)| workspace.to_string())
                        .collect::<Vec<_>>(),
                    [second.clone(), first.clone()],
                    "the person's order"
                );

                assert!(
                    desk.workspaces()
                        .rename_for(&person, &first, "Renamed")
                        .await,
                    "the first is renamed"
                );
                let list =
                    person_workspace::read::<WorkspaceList>(desk.workspaces(), IDENTITY_LIST)
                        .await
                        .expect("the list reads");
                assert_eq!(
                    list.get(WorkspaceId::parse(&first).expect("an id"))
                        .map(|entry| entry.name.as_str()),
                    Some("Renamed"),
                    "the name the person chose"
                );

                assert!(
                    desk.workspaces()
                        .show_for(&person, &second, cert.device_public_key, false)
                        .await,
                    "the second is kept off this device"
                );
                let list =
                    person_workspace::read::<WorkspaceList>(desk.workspaces(), IDENTITY_LIST)
                        .await
                        .expect("the list reads");
                assert!(
                    !list
                        .get(WorkspaceId::parse(&second).expect("an id"))
                        .is_some_and(|entry| entry.shows_on(&cert.device_public_key)),
                    "this device does not show it"
                );

                assert!(
                    desk.workspaces().unlist_for(&person, &first).await,
                    "the first is taken off the list"
                );
                let list =
                    person_workspace::read::<WorkspaceList>(desk.workspaces(), IDENTITY_LIST)
                        .await
                        .expect("the list reads");
                assert!(
                    list.went(WorkspaceId::parse(&first).expect("an id")),
                    "and remembered as gone"
                );
            })
            .expect("the list's writes run");
    }

    /// A write the list refuses is told from one there was no need for, so that whoever lists
    /// the person's workspaces writes it again rather than counting it as written.
    #[test]
    fn a_refused_listing_is_not_counted_as_written() {
        let root = tempfile::tempdir().expect("a state directory for the host");
        let (key, cert) = hosting_device();
        let desk = tilo_rt::app()
            .block_on(test_host_holding(root.path(), &key, &cert, group_keys()))
            .expect("the host runs");
        let person = cert.user_public_key;
        let workspace = uuid::Uuid::new_v4().to_string();
        tilo_rt::app()
            .block_on(async {
                person_workspace::found_named_by_the_fixture(desk.workspaces())
                    .await
                    .expect("the person's own workspace is founded");
                let copies = desk.workspaces();
                assert_eq!(
                    copies
                        .listing_landed(&person, &person_workspace_id(&person), "Own")
                        .await,
                    Some(false),
                    "their own workspace needs no entry"
                );
                assert_eq!(
                    copies.listing_landed(&person, &workspace, "a\nname").await,
                    None,
                    "a name the list refuses fails the write"
                );
                assert_eq!(
                    copies.listing_landed(&person, &workspace, "Named").await,
                    Some(true),
                    "written"
                );
            })
            .expect("the list's writes run");
    }
}
