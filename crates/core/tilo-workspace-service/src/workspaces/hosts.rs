//! The holders of a workspace held here: this device and each one its owners
//! asked to hold the workspace as well, every one alike ([`super::holding`]):
//! another device of the owner's person, or another person's server whose
//! operator takes that work.
//!
//! Each holder signs its own address, and the address says how it holds the
//! workspace ([`CopyRole`]): as a key holder, which reads it and takes its work,
//! or as a store, which keeps and forwards its ciphertext alone. The
//! workspace's governance names its holders
//! ([`tilo_peer_state::WORKSPACE_KEEPING_DEVICES_KEY`]), so every member learns
//! of each, and how it holds the workspace, as it learns any change to the
//! workspace, and the workspace's join answers carry them all: a member
//! reaches the workspace wherever it is held. Being named there is what admits
//! a holder everywhere the workspace is held: its device holds the workspace,
//! and its person may reach the holders that do
//! ([`tilo_peer_state::MemberListAccess`]). Being named a key holder is what gives
//! it the workspace's keys ([`tilo_peer_state::PeerGovernance::key_holders`]),
//! never a part among its members: a key holder of another person reads the
//! workspace without changing who is in it. A device of the owner's own
//! person is also admitted as one of the owner's devices before it is handed
//! the workspace, whatever role it holds it in.

use std::sync::Arc;
use std::time::Duration;

use iroh_base::EndpointAddr;
use serde_json::{Map, Value};
use tilo_actions::InvocationUpdate;
use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget};
use tilo_actions::{ActionAddress, InvocationId};
use tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1;
use tilo_peer_state::CopyRole;
use tilo_peer_state::actions::RemoteDevice;
use tilo_server_protocol::workspaces::WorkspaceHolder;
use tilo_server_protocol::workspaces::{
    HOST_ACTIONS_PROVIDER, HOST_FRAMES, HOST_WORKSPACE, HOST_WORKSPACES_RESOURCE, UNHOST_WORKSPACE,
    WorkspaceHosted,
};
use tilo_user_identity::DeviceCert;
use tilo_workspace_join::{Role, TransportHint};

use super::{CollaborationError, HostedWorkspace, Workspaces};
use tilo_lock::{MutexRecover as _, RwLockRecover as _};
use tilo_server_protocol::WorkspaceId;

/// How many bytes of a round of a workspace's frames one ask carries to another host
/// ([`HOST_FRAMES`]): in hex, well within
/// [`tilo_actions::remote::MAX_REMOTE_ACTION_FRAME_BYTES`].
const FRAME_PIECE_BYTES: usize = 384 * 1024;

/// The most bytes a round of a workspace's frames another host sends grows to: a round's own
/// budget, and one frame past it at the most.
const ROUND_BYTES_AT_MOST: usize = 80 * 1024 * 1024;

/// How long a device handing a workspace over waits without progress for the server to keep the
/// content it pushed ([`Workspaces::hand_content_to`]).
pub(super) const CONTENT_SETTLES_WITHIN: Duration = Duration::from_secs(300);

/// A piece of a round of a workspace's frames a device keeping it sends ([`HOST_FRAMES`]).
pub(crate) struct FramePiece {
    /// The round, as its sender names it.
    pub upload: String,
    /// Where in the round the piece starts.
    pub offset: usize,
    pub bytes: Vec<u8>,
    /// Whether the round ends with it.
    pub last: bool,
}

/// How long a host's operation waits for another host to finish it.
const HOST_ANSWERED: Duration = Duration::from_secs(120);

/// A hand-over of a workspace to a server under way ([`Workspaces::handing_to`]), until dropped:
/// then those following the workspace's governance read it again, the server holding it or not.
struct Handing<'a> {
    workspaces: &'a Workspaces,
    key: (String, [u8; 32]),
}

impl<'a> Handing<'a> {
    fn begin(workspaces: &'a Workspaces, workspace: &str, device: [u8; 32]) -> Self {
        let key = (workspace.to_owned(), device);
        workspaces.inner.handing.lock_recover().insert(key.clone());
        Self { workspaces, key }
    }
}

impl Drop for Handing<'_> {
    fn drop(&mut self) {
        self.workspaces
            .inner
            .handing
            .lock_recover()
            .remove(&self.key);
        // No one may be following the changes now; the next to follow reads the holders anew.
        let _ = self.workspaces.inner.changes.send(self.key.0.clone());
    }
}

/// The device a signed host address names.
const fn host_device(hint: &TransportHint) -> [u8; 32] {
    hint.host.device_public_key
}

impl Workspaces {
    /// Whether `device` is being handed `workspace` now ([`Self::attach_server`]): named among
    /// those keeping it, but not yet saying it keeps all of it. A device entering its person's
    /// workspaces through one of their servers goes to none of these: the hand-over may still
    /// fail and the server be named no more. Once it answers, the workspace's governance
    /// changes say so again.
    #[must_use]
    pub fn handing_to(&self, workspace: &str, device: &[u8; 32]) -> bool {
        self.inner
            .handing
            .lock_recover()
            .contains(&(workspace.to_owned(), *device))
    }

    /// Every holder of `workspace`, each its own signed address, by device
    /// key: the holders are equal, so nothing here comes first. A host the
    /// workspace's governance does not name yet (one founded here before it
    /// named itself) is listed at its own signed address all the same.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here, or this host's address cannot be
    /// signed.
    pub async fn hosts(&self, workspace: &str) -> Result<Vec<TransportHint>, CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let hosted = hosted.lock().await;
        let own = self.transport_hint(&hosted)?;
        let mut hosts = hosted.peer().governance().keeping_devices();
        if !hosts
            .iter()
            .any(|hint| hint.host.device_public_key == own.host.device_public_key)
        {
            hosts.push(own);
        }
        drop(hosted);
        hosts.sort_by_key(|hint| hint.host.device_public_key);
        Ok(hosts)
    }

    /// The devices that hold `workspace`'s keys now, as every device reads it
    /// from its governance ([`tilo_peer_state::PeerGovernance::key_holders`]):
    /// who can read it.
    ///
    /// # Errors
    ///
    /// The workspace is not held here, or its governance does not read.
    pub async fn key_holders(
        &self,
        workspace: &str,
    ) -> Result<std::collections::BTreeSet<[u8; 32]>, String> {
        let hosted = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let hosted = hosted.lock().await;
        hosted.peer().governance().key_holders(tilo_clock::wall())
    }

    /// Whether `hosted`'s governance names this device a store of the
    /// workspace's ciphertext: it then asks for none of its keys and compacts
    /// none of what it cannot read.
    #[cfg_attr(
        not(feature = "device-keys"),
        allow(
            dead_code,
            reason = "sealed histories are followed only where they are read"
        )
    )]
    pub(super) fn holds_as_store(&self, hosted: &HostedWorkspace) -> bool {
        hosted
            .peer()
            .governance()
            .holder_role(&self.inner.host.cert.device_public_key)
            == Some(CopyRole::Store)
    }

    /// Whether `workspace`'s governance names this device a store of its
    /// ciphertext, which reads none of it; `false` for one not hosted here.
    pub async fn stores_only(&self, workspace: &str) -> bool {
        let Ok(hosted) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = hosted.lock().await;
        self.holds_as_store(&hosted)
    }

    /// Whether `workspace`'s governance names the device `device` among its
    /// hosts.
    pub(crate) async fn names_server(&self, workspace: &str, device: [u8; 32]) -> bool {
        let Ok(hosted) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = hosted.lock().await;
        hosted
            .peer()
            .governance()
            .keeping_devices()
            .iter()
            .any(|hint| host_device(hint) == device)
    }

    /// Put this host's certificate in place of the earlier one of its device that `hosted`
    /// holds, the way any member device renews its own: its own row, signed by its key, as
    /// [`Self::enter`] signs it. Its person's root certified the device again since the
    /// workspace listed it (a renewal, or the root lifting the cap a ticket login gave it), and
    /// every row this host writes as itself (its verdicts on refused writes, the checkpoints it
    /// checked, the leases it claims) is checked against the certificate the workspace holds for
    /// it, exactly. A workspace that holds this certificate already, a newer one, or none of the
    /// device changes nothing. Answers whether the workspace took the certificate.
    ///
    /// # Errors
    /// The row could not be signed, or the workspace refused it.
    pub(super) async fn renew_own_certificate(
        &self,
        hosted: &mut HostedWorkspace,
    ) -> Result<bool, String> {
        use crate::join_log::GovernanceMessages as _;
        let host = &self.inner.host;
        let now = tilo_clock::unix_now_ns();
        let renews = hosted
            .peer()
            .governance()
            .renewal_of(&host.cert, super::system_time(now))
            .is_ok_and(|replaced| replaced.is_some());
        if !renews {
            return Ok(false);
        }
        let workspace = hosted.workspace().to_owned();
        let _turn =
            tilo_peer_state::own_admission::signing_turn(&workspace, host.cert.device_public_key)
                .await;
        let own = self.own_admissions(hosted.workspace_id(), &host.cert.device_public_key);
        let governance = hosted.peer().governance_messages()?;
        let row = tilo_peer_state::own_admission::sign_further_device_row(
            &workspace,
            (&governance, &own),
            &host.cert,
            &host.key,
            super::system_time(now),
        )
        .await
        .map_err(|error| error.to_string())?;
        if row.is_empty() {
            return Ok(false);
        }
        self.take_own_row(hosted, &host.cert, &row, now).await?;
        Ok(true)
    }

    /// Name this host's own signed address among the workspace's hosts, so
    /// every member reads where the workspace is served from the replica it
    /// already holds. Naming it as it is named changes nothing. A host
    /// keeping another person's workspace, as neither its owner nor one of
    /// its administrators, says only its own word beside the entry they named
    /// it by: where it answers now, and less work than it says as its work
    /// setting changed. Its role and the rest stay theirs to name. Nor does a
    /// host its owners have not named yet, other than the device the
    /// workspace was founded on: whoever hands it the workspace names it, in
    /// the role they chose for it.
    pub(super) async fn name_own_host(&self, hosted: &mut HostedWorkspace) -> Result<(), String> {
        let addr = self.endpoint_addr();
        self.name_own_host_at(hosted, &addr).await
    }

    /// [`Self::name_own_host`], answering at `addr`.
    pub(super) async fn name_own_host_at(
        &self,
        hosted: &mut HostedWorkspace,
        addr: &EndpointAddr,
    ) -> Result<(), String> {
        let host = &self.inner.host;
        let own = host.cert.device_public_key;
        let (others, unnamed) = {
            let peer = hosted.peer();
            (
                !peer.administers_history(&host.cert.user_public_key),
                peer.governance().holder_role(&own).is_none()
                    && peer.governance().founder() != Some(own),
            )
        };
        if unnamed {
            return Ok(());
        }
        let hint = if others {
            // A device signs its own address anew, as neither the workspace's owner nor one of
            // its administrators, only where it answers now and to take less than it named:
            // offering more is theirs to allow.
            let Some((named, wanted)) = self.own_address(hosted) else {
                return Ok(());
            };
            let mut resigned = named.clone();
            resigned.runs_work &= wanted.runs_work;
            resigned.takes_members_work &= wanted.takes_members_work;
            // Answering where it was named, it keeps the address as the administrators named it.
            let at = tilo_delivery_protocol::workspace_join::reachable(addr);
            if at != tilo_delivery_protocol::workspace_join::reachable(&named.endpoint_addr) {
                resigned.packet_relay_url = relay_of(&at);
                resigned.endpoint_addr = at;
            }
            if resigned == named {
                return Ok(());
            }
            resigned
                .transport_hint(&host.key)
                .map_err(|error| error.to_string())?
        } else {
            self.signed_hint(hosted.workspace_id(), self.own_role(hosted), addr)
                .map_err(|error| error.to_string())?
        };
        // A start that answers where it answered before changes nothing: the copy is cloned for
        // a change only when the workspace names another address for this host.
        if hosted.peer().governance().keeping_devices().contains(&hint) {
            return Ok(());
        }
        let now = tilo_clock::wall();
        let named = hosted.change(
            &host.key,
            now,
            |_, candidate| {
                let governance = candidate.governance_mut();
                let named = if others {
                    governance.author_own_address(&hint, &host.key, now)?
                } else {
                    governance.author_keeping_device(&hint, &host.key, now)?
                };
                Ok((named, named))
            },
            |record, _| Ok(record.collaboration.clone()),
        )?;
        if named {
            self.settle(hosted).await?;
        }
        Ok(())
    }

    /// Name this host's own signed address in every workspace it hosts,
    /// after where it answers changed: what their governance names is where
    /// members and invitees dial this host.
    pub(super) async fn name_own_hosts(&self) {
        let workspaces = self.inner.workspaces.values();
        for workspace in workspaces {
            let mut workspace = workspace.lock().await;
            if let Err(error) = self.name_own_host(&mut workspace).await {
                tracing::error!(
                    workspace = %workspace.workspace(),
                    %error,
                    "the host's address is not named in the workspace's governance"
                );
            }
        }
    }

    /// Follow the relays this host answers through: each change of home relay
    /// is named in the workspaces it hosts, so an invitation always carries
    /// an address a stranger can dial. A host that has lost its relays names
    /// nothing: the address it named stays what a workspace says, and a member
    /// reaches it again through the server once it comes back.
    pub(super) fn follow_own_address(&self) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let workspaces = Arc::downgrade(&self.inner);
        let following =
            tilo_endpoint_reachability::follow(&self.inner.host.endpoint, &runtime, move |_| {
                let workspaces = workspaces.clone();
                async move {
                    let Some(inner) = workspaces.upgrade() else {
                        return;
                    };
                    Self { inner }.name_own_hosts().await;
                }
            });
        let _ = self.inner.own_address.set(following);
    }

    /// Change which hosts `workspace`'s governance names with `change`, as its
    /// host.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the workspace stays locked until its decision is committed and settled"
    )]
    pub(super) async fn name_host(
        &self,
        workspace: &str,
        change: impl FnOnce(
            tilo_peer_state::PeerGovernanceMut<'_>,
            &ed25519_dalek::SigningKey,
            std::time::SystemTime,
        ) -> Result<bool, String>,
    ) -> Result<(), String> {
        let host = &self.inner.host;
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut hosted = state.lock().await;
        let now = tilo_clock::wall();
        let changed = hosted.change(
            &host.key,
            now,
            |_, candidate| {
                let changed = change(candidate.governance_mut(), &host.key, now)?;
                Ok((changed, changed))
            },
            |record, _| Ok(record.collaboration.clone()),
        )?;
        if changed {
            self.settle(&mut hosted).await?;
        }
        Ok(())
    }

    /// The server of `person`'s that holds their own workspace, at the address it signed there:
    /// a device of theirs other than this one that holds its keys and did not found it. `None`
    /// while no server of theirs holds it.
    pub(super) async fn persons_server(
        &self,
        person: &[u8; 32],
    ) -> Option<(TransportHint, EndpointAddr)> {
        let state = self
            .state(&tilo_server_protocol::servers::person_workspace_id(person))
            .await?;
        let governance = state.governance();
        let own = self.inner.host.cert.device_public_key;
        let founder = governance.founder();
        let holding = governance.key_holders(tilo_clock::wall()).ok()?;
        governance.keeping_devices().into_iter().find_map(|hint| {
            let device = host_device(&hint);
            let theirs = hint.host.user_public_key == *person
                && device != own
                && Some(device) != founder
                && holding.contains(&device);
            let addr = WorkspaceDeviceHintV1::from_transport_hint(&hint)
                .ok()?
                .endpoint_addr;
            theirs.then_some((hint, addr))
        })
    }

    /// Open the person's own workspace's group on this device before handing that workspace to
    /// a server that keeps its keys.
    ///
    /// The list of the person's workspaces lives in their own workspace. Opening that
    /// workspace's group here, on the device handing it over, before the hand-over means the
    /// server that takes it in joins a group that exists: it writes the list as part of the
    /// take-in, before it answers, and waits for no group still to be founded. A group this
    /// device does not found is the founders' to hand it, as any join is. Only a host that holds
    /// the workspace's keys opens its group, and waits for the key service to admit it.
    ///
    /// # Errors
    ///
    /// The group didn't open in time: a server handed the workspace then would take it in
    /// unable to read the records sealed under the group's keys.
    #[cfg_attr(
        not(feature = "device-keys"),
        allow(
            clippy::unused_async,
            reason = "only a host that keeps keys awaits its key service"
        )
    )]
    async fn open_persons_group(&self, workspace: &str, role: CopyRole) -> Result<(), String> {
        #[cfg(feature = "device-keys")]
        if role == CopyRole::KeyHolder
            && workspace
                == tilo_server_protocol::servers::person_workspace_id(
                    &self.inner.host.cert.user_public_key,
                )
            && self.device_keys().is_some()
        {
            let bounded =
                key_group::founding_wait().saturating_add(std::time::Duration::from_secs(2));
            if !matches!(
                tokio::time::timeout(bounded, self.join_keys(workspace)).await,
                Ok(true)
            ) {
                return Err(
                    "your own workspace's keys aren't open on this device yet, so the server \
                     can't be handed it; try again in a moment"
                        .into(),
                );
            }
        }
        #[cfg(not(feature = "device-keys"))]
        let _ = (workspace, role);
        Ok(())
    }

    /// Have the server `device`, at `addr`, hold `workspace` as well, as
    /// `role`, as its owners chose ([`Workspaces::chooses_servers`]): ask the
    /// address it signs for the workspace, name it among the workspace's
    /// holders, and hand the workspace over with [`HOST_WORKSPACE`], which a
    /// hand-over that names no server is refused. A device of this device's own
    /// person is admitted to the workspace as one of the owner's devices first;
    /// another person's server takes the workspace only when its operator's work
    /// setting does. Asked again, the server is handed the workspace afresh, as
    /// `role`. Answers that address once the server says it keeps every change
    /// this device's store keeps of the workspace
    /// ([`Self::push_store_to`]): only then may this device go without the
    /// workspace losing any of them. Before this answers, every other device the
    /// workspace names to keep it that can be reached takes in the change naming
    /// the new one, so whichever device goes next, the rest still reach one
    /// another.
    ///
    /// # Errors
    ///
    /// The workspace is not held here, `device` is this device, the server
    /// cannot be reached or is not that device, or it refused or answered an
    /// address that is not its own for the workspace in that role. Or it did
    /// not say it keeps every change this device keeps: this device keeps
    /// the workspace then, and a server named for this hand-over alone is
    /// named no more.
    pub async fn attach_server(
        &self,
        workspace: &str,
        device: [u8; 32],
        addr: EndpointAddr,
        role: CopyRole,
    ) -> Result<TransportHint, String> {
        self.attach_site(workspace, (device, addr), role, &mut None)
            .await
    }

    /// [`Self::attach_server`], saying in `passed` why the site took nothing when it did not
    /// answer or is another person's device and `workspace` that person's own.
    pub(super) async fn attach_site(
        &self,
        workspace: &str,
        (device, addr): ([u8; 32], EndpointAddr),
        role: CopyRole,
        passed: &mut Option<String>,
    ) -> Result<TransportHint, String> {
        if device == self.inner.host.cert.device_public_key {
            return Err("this device holds the workspace already".into());
        }
        let reached = self.reach_host(device, addr).await;
        let reached = reached.map_err(|why| passed.insert(why).clone())?;
        let (host, member) = (&self.inner.host, reached.certificate.clone());
        // Only a person's own devices keep their own workspace, and a site their root's word has
        // keep it for them.
        let policy = self.policy_of(workspace).await;
        let policy = policy.ok_or("the workspace reads no policy here")?;
        if !tilo_peer_state::workspace::membership::keeps_it(&policy, workspace, &member) {
            return Err(passed.insert(self.kept_by_persons_devices(&member)).clone());
        }
        // Named before it keeps the workspace, the server is not one to go to yet: whoever reads
        // the workspace's holders to enter through one passes it over until this answers.
        let _handing = Handing::begin(self, workspace, device);
        self.open_persons_group(workspace, role).await?;
        self.readmit_removed(workspace, &member).await?;
        let named_before = self.names_server(workspace, device).await;
        // The hand-over carries this device's change naming the server among the
        // workspace's holders; the server takes the workspace in only once it is
        // named, and answers the address it was named by.
        let (workspace_id, hint, arguments) = match self.hand_over(workspace, &reached, role).await
        {
            Ok(handed) => handed,
            Err(error) => return Err(self.unnamed(workspace, device, named_before, error).await),
        };
        let answer = match reached.ask(HOST_WORKSPACE, arguments).await {
            Ok(answer) => answer,
            Err(error) => return Err(self.unnamed(workspace, device, named_before, error).await),
        };
        let hosted: WorkspaceHosted =
            serde_json::from_value(answer).map_err(|error| error.to_string())?;
        // The device signs its address again as it answers, and its direct addresses may have
        // moved since it signed the one named: what must match is who signed it, the endpoint it
        // terminates at, the workspace and the role.
        let answered: TransportHint = super::decode_hex(&hosted.host_hint)?;
        let signed = |hint: &TransportHint| {
            let hint = WorkspaceDeviceHintV1::from_transport_hint(hint).ok()?;
            Some((
                hint.device_certificate,
                hint.endpoint_addr.id,
                hint.workspace_id,
                hint.holds_keys,
            ))
        };
        if signed(&answered).is_none() || signed(&answered) != signed(&hint) {
            return Err(self
                .unnamed(
                    workspace,
                    device,
                    named_before,
                    "the device answered an address that is not the one it signed for the \
                     workspace in the role it was asked to hold it in"
                        .into(),
                )
                .await);
        }
        // A server of a person the workspace has signs its own row on the member list as it
        // takes the workspace in, and answers it: whoever asked for the server writes through it
        // once this answers, so the row is on this device's list before then.
        if let Err(error) = self
            .take_servers_row(workspace, &member, &hosted.own_row)
            .await
        {
            return Err(self.unnamed(workspace, device, named_before, error).await);
        }
        // Handed its person's own workspace, their own server answers the other workspaces it
        // keeps for them: this device, which holds their root, lists them under its own key, and
        // before it asks whether the server keeps every change it does, so the server takes the
        // entries in with the rest and a login that reads the list there finds them. A server
        // never writes the list itself.
        let person = host.cert.user_public_key;
        if role == CopyRole::KeyHolder
            && member.user_public_key == person
            && workspace == tilo_server_protocol::servers::person_workspace_id(&person)
        {
            let kept = hosted.kept.len();
            if self.list_kept_by(&person, device, &hosted.kept).await {
                tracing::info!(%workspace, server = %hex::encode(device), kept, "listed the workspaces a server keeps for its person");
            } else {
                tracing::warn!(%workspace, server = %hex::encode(device), kept, "the workspaces a server keeps were not all listed for its person");
            }
        }
        let _ = self.inner.changes.send(workspace.to_owned());
        // The holder answered over the action connection, so it is reachable from
        // here. The workspace's own link to it is dialed from this side too: a
        // device that keeps a workspace from behind a network others cannot dial
        // into would otherwise never be handed the keys of its group, and the
        // hand-over would be answered before the holder could write what it must.
        self.dial_attached(workspace, device, &answered).await;
        // Named, the server may link to this device's: it takes in what this
        // device keeps over that link, which only a device the workspace
        // names may.
        if let Err(error) = self.push_store_to(workspace, workspace_id, &reached).await {
            let said = self
                .unnamed(
                    workspace,
                    device,
                    named_before,
                    format!("this device keeps the workspace: {error}"),
                )
                .await;
            let _ = self.inner.changes.send(workspace.to_owned());
            tracing::warn!(%workspace, server = %hex::encode(device), %error, "a server handed the workspace did not say it keeps all of it; this device keeps it");
            return Err(said);
        }
        // A device that keeps the workspace but never hears of the one just named cannot link
        // to it once this device has gone, and nothing else would tell it: each takes in the
        // change before this answers.
        self.tell_the_others(workspace, workspace_id, device).await;
        // Added again, no removal of it left from before takes it out.
        self.removals_over(workspace, &device).await;
        tracing::info!(%workspace, server = %hex::encode(device), person = %hex::encode(member.user_public_key), ?role, "another device holds the workspace");
        // A server that runs this workspace's machine controls the machine for its
        // administrators, by a grant in this person's own workspace naming each of them.
        if role == CopyRole::KeyHolder
            && member.user_public_key == host.cert.user_public_key
            && let Err(error) = self.grant_server_controls(workspace, device).await
        {
            tracing::warn!(%workspace, server = %hex::encode(device), %error, "a server's administrators were not granted its controls");
        }
        Ok(hint)
    }

    /// Take in `row`, the changes `server` signed listing itself on `workspace`'s member list as
    /// it took the workspace in (hex postcard, as its [`HostedWorkspace`] answer carries them),
    /// as every device's own row is taken in ([`Self::take_own_row`]). Nothing to take in when
    /// it signed none, or the row is here already.
    ///
    /// # Errors
    ///
    /// The row does not decode, or the workspace refuses it.
    async fn take_servers_row(
        &self,
        workspace: &str,
        server: &DeviceCert,
        row: &str,
    ) -> Result<(), String> {
        if row.is_empty() {
            return Ok(());
        }
        let row: Vec<Vec<u8>> = super::decode_hex(row)?;
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut governed = state.lock().await;
        if own_row_settled(&governed, server, tilo_clock::wall()) {
            return Ok(());
        }
        self.take_own_row(&mut governed, server, &row, tilo_clock::unix_now_ns())
            .await
            .map_err(|error| {
                format!("the server's own row on the member list was refused: {error}")
            })
    }

    /// Dial `device`, the holder that just answered this device's hand-over of
    /// `workspace` at `answered`, over the workspace's own link, unless this
    /// device dials it already. The hand-over proves the holder reachable from
    /// here even where the order of the holders' keys leaves the dial to it.
    async fn dial_attached(&self, workspace: &str, device: [u8; 32], answered: &TransportHint) {
        let Ok(state) = self.workspace(workspace).await else {
            return;
        };
        let mut hosted = state.lock().await;
        // A session there already is left as it is: the hand-over names the holder in the
        // governance, and the next `dial_holders` moves the session to that address.
        if hosted.holders.sessions.contains_key(&device) {
            return;
        }
        let Some(link) = self.inner.direct.link(hosted.workspace_id()) else {
            return;
        };
        let Ok(signed) =
            tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::from_transport_hint(
                answered,
            )
        else {
            return;
        };
        self.hold_session(&mut hosted, &link, device, signed.endpoint_addr);
        drop(hosted);
    }

    /// The address `reached` signs for `workspace` in `role`, checked to be its
    /// own for the workspace, and this device's change naming it among the
    /// workspace's holders: what the hand-over carries, and the address it
    /// answers.
    ///
    /// # Errors
    ///
    /// The device answered an address that is not its own for the workspace in
    /// that role, or the change could not be written here.
    async fn named_for_hand_over(
        &self,
        reached: &OtherHost,
        workspace: &str,
        workspace_id: WorkspaceId,
        role: CopyRole,
        groups: &[WorkspaceId],
    ) -> Result<Asked, String> {
        let asked = reached
            .address(workspace, workspace_id, role, groups)
            .await?;
        let hint = &asked.hint;
        let address =
            WorkspaceDeviceHintV1::from_transport_hint(hint).map_err(|error| error.to_string())?;
        if hint.host != reached.certificate
            || address.holds_keys != (role == CopyRole::KeyHolder)
            || address.workspace_id != workspace_id
        {
            return Err(
                "the device answered an address that is not its own for the workspace in the \
                 role it was asked to hold it in"
                    .into(),
            );
        }
        self.name_host(workspace, |governance, key, now| {
            governance.author_keeping_device(hint, key, now)
        })
        .await?;
        Ok(asked)
    }

    /// Undo the naming this call made for `device`, unless `named_before`, and
    /// answer why the hand-over failed: a server named among a workspace's
    /// holders that does not hold it is named no more.
    async fn unnamed(
        &self,
        workspace: &str,
        device: [u8; 32],
        named_before: bool,
        error: String,
    ) -> String {
        if named_before {
            return error;
        }
        match self
            .name_host(workspace, |governance, key, now| {
                governance.author_keeping_device_removed(&device, key, now)
            })
            .await
        {
            Ok(()) => error,
            Err(unnamed) => {
                format!("{error}; the server is still named among those keeping it ({unnamed})")
            }
        }
    }

    /// Have every device that keeps `workspace`, besides this one and `named`, take in every
    /// change this device keeps, the change naming `named` among them: a device that never
    /// hears of a newly named one cannot link to it once the device that named both is gone.
    /// One that cannot be reached is no live copy to tell, and is told when it next links;
    /// nothing of the workspace is lost by answering without it.
    async fn tell_the_others(&self, workspace: &str, workspace_id: WorkspaceId, named: [u8; 32]) {
        let own = self.inner.host.cert.device_public_key;
        let Ok(devices) = self.hosts(workspace).await else {
            tracing::warn!(%workspace, "the devices that keep a workspace were not read to tell them of a newly named one");
            return;
        };
        for hint in devices {
            let device = host_device(&hint);
            if device == own || device == named {
                continue;
            }
            let told = async {
                let address = WorkspaceDeviceHintV1::from_transport_hint(&hint)
                    .map_err(|error| error.to_string())?;
                let reached = self.reach_host(device, address.endpoint_addr).await?;
                self.push_store_to(workspace, workspace_id, &reached).await
            }
            .await;
            if let Err(error) = told {
                tracing::warn!(%workspace, device = %hex::encode(device), %error, "a device that keeps the workspace did not take in a newly named one; it may not reach it");
            }
        }
    }

    /// Send `reached`, a device `workspace` names among those keeping it, every frame this
    /// device's store keeps of it that the device may read, over the connection the hand-over
    /// itself goes over ([`HOST_FRAMES`]), a round at a time, each kept in its store before the
    /// next goes; then push it the content this device keeps of the workspace, and wait for it to
    /// say it keeps it all ([`Self::hand_content_to`]).
    ///
    /// # Errors
    ///
    /// The device did not take a round in (a build before it, or one that refused it), or did
    /// not keep the content in time.
    async fn push_store_to(
        &self,
        workspace: &str,
        workspace_id: WorkspaceId,
        reached: &OtherHost,
    ) -> Result<(), String> {
        let Some(link) = self.inner.direct.link(workspace_id) else {
            // No link serves the workspace here: this device keeps none of
            // its changes in a store to hand over.
            return Ok(());
        };
        let server = reached.certificate.device_public_key;
        let mut export = link.export_for(server);
        let piece_bytes = self.frame_piece_bytes();
        let started = tilo_clock::unix_now_ns();
        let mut rounds: u64 = 0;
        let mut reconnected: Option<OtherHost> = None;
        while let Some(round) = export.next_round()? {
            rounds = rounds.saturating_add(1);
            let bytes = postcard::to_stdvec(&round).map_err(|error| error.to_string())?;
            let mut taken = false;
            for attempt in 1_u8..=3 {
                let upload = format!("{started}-{rounds}-{attempt}");
                let target = reconnected.as_ref().unwrap_or(reached);
                let mut round_err = None;
                taken = false;
                for (index, piece) in bytes.chunks(piece_bytes).enumerate() {
                    let offset = index.saturating_mul(piece_bytes);
                    let mut arguments = Map::new();
                    arguments.insert("workspace".into(), Value::String(workspace.to_owned()));
                    arguments.insert("upload".into(), Value::String(upload.clone()));
                    arguments.insert("offset".into(), Value::from(offset));
                    arguments.insert("bytes".into(), Value::String(hex::encode(piece)));
                    arguments.insert(
                        "last".into(),
                        Value::Bool(offset.saturating_add(piece.len()) == bytes.len()),
                    );
                    match target.ask(HOST_FRAMES, arguments).await {
                        Ok(answer) => {
                            taken = answer.get("taken").and_then(Value::as_bool) == Some(true);
                        }
                        Err(error) => {
                            round_err = Some(error);
                            break;
                        }
                    }
                }
                let Some(error) = round_err else {
                    break;
                };
                let transient =
                    error.contains("remote actions are unavailable") || error.contains("io:");
                if attempt < 3 && transient {
                    tracing::warn!(
                        %workspace,
                        server = %hex::encode(server),
                        rounds,
                        attempt,
                        %error,
                        "reconnecting to retry a hand-over frame round after a transport drop"
                    );
                    if let Ok(fresh) = self.reach_host(server, reached.addr.clone()).await {
                        reconnected = Some(fresh);
                        continue;
                    }
                }
                return Err(format!(
                    "the server {} did not take in the changes this device keeps: {error}",
                    hex::encode(server)
                ));
            }
            if !taken {
                return Err(format!(
                    "the server {} did not keep the changes this device sent it",
                    hex::encode(server)
                ));
            }
        }
        self.hand_content_to(workspace, server).await
    }

    /// Take in `piece`, a piece of a round of `workspace`'s frames `caller`, a device the
    /// workspace names among those keeping it or the one that handed it here, sends
    /// ([`Self::push_store_to`]): kept aside until the round's last piece is here, then admitted
    /// and kept in this device's store, as a link takes in what it fetched: its link's reader takes
    /// the record writes into this device's copy from there, as it does every frame. A piece
    /// of a round other than the one under way from the caller starts that round afresh. Answers
    /// whether a round was kept.
    ///
    /// # Errors
    ///
    /// The workspace is not kept here, the caller is not a device keeping it, the piece does not
    /// follow the one before it, the round grew past [`ROUND_BYTES_AT_MOST`], or its frames do
    /// not decode or were not kept.
    pub(crate) async fn take_frames_from(
        &self,
        caller: &DeviceCert,
        workspace: &str,
        piece: FramePiece,
    ) -> Result<bool, String> {
        let workspace_id = WorkspaceId::parse(workspace)
            .ok_or_else(|| "a workspace is named by its id".to_owned())?;
        self.handing(caller, workspace).await?;
        let round = {
            let key = (caller.device_public_key, workspace.to_owned());
            let mut arriving = self.inner.frames_arriving.lock_recover();
            let (upload, bytes) = arriving.entry(key.clone()).or_default();
            if *upload != piece.upload {
                upload.clone_from(&piece.upload);
                bytes.clear();
            }
            if piece.offset != bytes.len()
                || bytes.len().saturating_add(piece.bytes.len()) > ROUND_BYTES_AT_MOST
            {
                arriving.remove(&key);
                return Err(
                    "a piece of the workspace's frames did not follow the one before it, or the \
                     round grew too large"
                        .into(),
                );
            }
            bytes.extend_from_slice(&piece.bytes);
            if !piece.last {
                return Ok(false);
            }
            arriving
                .remove(&key)
                .map(|(_, bytes)| bytes)
                .unwrap_or_default()
        };
        let frames: tilo_peer_state::direct::AuthoredFrames = postcard::from_bytes(&round)
            .map_err(|error| format!("the workspace's frames do not decode: {error}"))?;
        let link = self
            .inner
            .direct
            .link(workspace_id)
            .ok_or("no link serves the workspace on this device")?;
        link.take_frames(frames).await?;
        // Kept is read: whoever asks the copy here once this answers reads the round.
        self.followed(workspace).await;
        Ok(true)
    }

    /// How many bytes of a round of frames one ask carries ([`Self::push_store_to`]).
    #[cfg_attr(
        not(any(test, feature = "test-support")),
        allow(
            clippy::unused_self,
            reason = "only a test build sends its frames in pieces of its own size"
        )
    )]
    fn frame_piece_bytes(&self) -> usize {
        #[cfg(any(test, feature = "test-support"))]
        if let set @ 1.. = self
            .inner
            .frame_piece_bytes
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return set;
        }
        FRAME_PIECE_BYTES
    }

    /// Send a workspace's frames to another host `bytes` at a time from now on
    /// ([`Self::push_store_to`]): what a test sends a store of a few records in many pieces with.
    #[cfg(any(test, feature = "test-support"))]
    pub fn send_frames_in_pieces_of(&self, bytes: usize) {
        self.inner
            .frame_piece_bytes
            .store(bytes, std::sync::atomic::Ordering::Release);
    }

    /// Take no frames a device keeping a workspace sends ([`HOST_FRAMES`]) from now on, as a build
    /// before the hand-over carried them does not. What a test hands a workspace to such a build
    /// with.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_no_frames(&self) {
        self.inner
            .takes_no_frames
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Have this service, asked to hand a workspace on before it is taken out, never finish
    /// doing so: what a test takes out a server that hands nothing on with.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_hand_on(&self) {
        self.inner
            .holds_hand_on
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether this service never finishes handing on ([`Self::hold_hand_on`]).
    #[cfg(any(test, feature = "test-support"))]
    fn holds_hand_on_now(&self) -> bool {
        self.inner
            .holds_hand_on
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// Whether this service takes no frames in ([`Self::take_no_frames`]).
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn takes_no_frames_now(&self) -> bool {
        self.inner
            .takes_no_frames
            .load(std::sync::atomic::Ordering::Acquire)
    }

    /// The address of `caller`, a device `workspace` names among those
    /// keeping it, or the device that handed it to this one. Read without
    /// the workspace's lock ([`super::readings`]): a write holds it while it
    /// waits for the keys a copy just handed over does not have yet, and the
    /// device that handed it over asks this before that wait is over.
    ///
    /// # Errors
    ///
    /// The workspace is not kept here, or the caller is not a device keeping
    /// it.
    async fn handing(
        &self,
        caller: &DeviceCert,
        workspace: &str,
    ) -> Result<WorkspaceDeviceHintV1, String> {
        let workspace_id = WorkspaceId::parse(workspace)
            .ok_or_else(|| "a workspace is named by its id".to_owned())?;
        let (keeping, policy) = self
            .governing(workspace_id, |governance| {
                let governance = governance.peer.governance();
                (
                    governance.keeping_devices(),
                    governance.member_policy().ok(),
                )
            })
            .await
            .ok_or_else(|| "this device does not have that workspace".to_owned())?;
        let handed =
            super::holding::handed_by(&self.inner.dir.join(format!("{workspace_id}.workspace")));
        let named = keeping
            .into_iter()
            .find(|hint| host_device(hint) == caller.device_public_key)
            .map(|hint| WorkspaceDeviceHintV1::from_transport_hint(&hint))
            .transpose()
            .map_err(|error| error.to_string())?;
        // The device that handed the workspace over is reached at the address
        // the hand-over itself carried: it is fresher than the one its naming
        // in the governance keeps, and until the change naming it among those
        // keeping the workspace arrives, the only one there is.
        handed
            .filter(|handed| {
                handed.device_certificate.device_public_key == caller.device_public_key
                    // A site the person's word no longer stands for hands nothing more.
                    && policy.as_ref().is_none_or(|policy| {
                        tilo_peer_state::workspace::membership::keeps_it(
                            policy,
                            workspace,
                            &handed.device_certificate,
                        )
                    })
            })
            .or(named)
            .ok_or_else(|| "only a device keeping the workspace hands its changes over".to_owned())
    }

    /// Take in what `device` at `addr`, one keeping `workspace`
    /// (`workspace_id`), keeps of it and this device's store lacks, over the
    /// workspace's device link, into this device's one store as a cold start
    /// takes a workspace in, so a page and the content kept here read it at
    /// once. Answers where this device's store stands then.
    ///
    /// # Errors
    ///
    /// No link serves the workspace here, or its changes could not be taken in.
    async fn take_store_of(
        &self,
        workspace_id: WorkspaceId,
        addr: EndpointAddr,
        device: [u8; 32],
    ) -> Result<Vec<tilo_peer_state::store::Cursor>, String> {
        let link = self
            .inner
            .direct
            .link(workspace_id)
            .ok_or("no link serves the workspace on this device")?;
        let cursors = link
            .take_store(&self.inner.host.endpoint, addr, device)
            .await
            .map_err(|refusal| {
                format!(
                    "the changes {} keeps were not taken in: {refusal}",
                    hex::encode(device)
                )
            })?;
        // The store it took is the one it keeps: every change it holds is in
        // its own history already, and what its copy needs of them follows
        // from there.
        Ok(cursors)
    }

    /// Hand `workspace` to the device `reached` is, to hold it as `role`: this
    /// device's change naming it among the workspace's holders, the workspace as
    /// a joining member gets it, and this device's own signed address, under the
    /// workspace's id. Being a holder is the person's decision, signed into the
    /// workspace, so a hand-over that names no server is refused by the host it
    /// is handed to. The naming is the server's only row there: a holder's, with
    /// no person and no role, and this device writes no other row for it; named
    /// a store, it holds no keys all the same
    /// ([`tilo_peer_state::PeerGovernance::key_holders`]). Answers the address
    /// the host signed for the workspace, which it answers with at the
    /// hand-over.
    pub(super) async fn hand_over(
        &self,
        workspace: &str,
        reached: &OtherHost,
        role: CopyRole,
    ) -> Result<(WorkspaceId, TransportHint, Map<String, Value>), String> {
        let member = &reached.certificate;
        let workspace_id = {
            let hosted = self
                .workspace(workspace)
                .await
                .map_err(|error| error.to_string())?;
            hosted.lock().await.workspace_id()
        };
        // The address the host signs for the workspace, asked ahead of the
        // hand-over: naming the host needs the address it signed, and the
        // hand-over carries the change naming it.
        // A host of the person's own that keeps the workspace's keys is one of their devices: it
        // reads what they read, the records of the workspace's reader sets among them, so it is
        // offered the groups of those this device holds too. Another person's server keeps the
        // workspace's own keys only.
        let groups = match (role, self.device_keys()) {
            (CopyRole::KeyHolder, Some(device))
                if member.user_public_key == self.device_cert().user_public_key =>
            {
                device.reader_groups(workspace_id)
            }
            _ => Vec::new(),
        };
        let asked = self
            .named_for_hand_over(reached, workspace, workspace_id, role, &groups)
            .await?;
        let named = asked.hint;
        // Named among the holders of its keys, the host is committed into the workspace's own
        // group and the reader sets' groups it asked for here, and the commits travel with the
        // hand-over: it opens what it holds as it takes the workspace in, waiting on no other
        // device to admit it, and never founds a group of its own beside one this device holds.
        let mut keys = Vec::new();
        if role == CopyRole::KeyHolder {
            let requests = asked
                .request
                .into_iter()
                .chain(asked.group_requests)
                .collect::<Vec<_>>();
            if !requests.is_empty() {
                let device = self
                    .device_keys()
                    .ok_or("this device keeps no keys of the workspace to hand over")?;
                for request in requests {
                    let group = request.workspace;
                    keys.extend(device.admit(group, request).await.map_err(|error| {
                        format!("the server was not admitted into the workspace's keys: {error}")
                    })?);
                }
            }
        }
        let (holder_hint, bootstrap) = {
            let hosted = self
                .workspace(workspace)
                .await
                .map_err(|error| error.to_string())?;
            let mut hosted = hosted.lock().await;
            // The signed member list travels whole in the hand-over's one frame: a history past what
            // it holds starts over from a base this device signs first.
            if member_list_bytes(&hosted)? > HAND_OVER_MEMBER_LIST_BYTES {
                hosted.start_history_over(&self.inner.host.key, tilo_clock::wall())?;
                self.settle(&mut hosted).await?;
            }
            let mut bootstrap = hosted
                .hosted(self.device_cert())
                .bootstrap([0; 32], member.clone(), Role::Editor)
                .map_err(|error| error.to_string())?;
            // The host follows governance alone: records reach it over the
            // attach session, and leaving them here keeps the hand-over
            // within one action frame.
            bootstrap.records.clear();
            let hint = self
                .transport_hint(&hosted)
                .map_err(|error| error.to_string())?;
            drop(hosted);
            (hint, bootstrap)
        };
        let mut arguments = Map::new();
        arguments.insert("workspace".into(), Value::String(workspace.to_owned()));
        arguments.insert(
            "workspace_id".into(),
            Value::String(workspace_id.to_string()),
        );
        arguments.insert(
            "holder_hint".into(),
            Value::String(hex_postcard(&holder_hint)?),
        );
        arguments.insert("bootstrap".into(), Value::String(hex_postcard(&bootstrap)?));
        // A site of another operator's that keeps the workspace is no member of it: it is
        // granted the workspace's record of asked calls alone, where it keeps what an agent asks
        // there for the person's root.
        #[cfg(not(target_arch = "wasm32"))]
        if role == CopyRole::KeyHolder
            && member.user_public_key != self.device_cert().user_public_key
            && let Some(grant) =
                Box::pin(self.grant_asks(workspace, workspace_id, member.device_public_key)).await?
        {
            arguments.insert("asks_grant".into(), Value::String(hex_postcard(&grant)?));
        }
        if !keys.is_empty() {
            arguments.insert("keys".into(), Value::String(hex_postcard(&keys)?));
        }
        arguments.insert(
            "role".into(),
            serde_json::to_value(role).map_err(|error| error.to_string())?,
        );
        Ok((workspace_id, named, arguments))
    }

    /// Hand `workspace` to the device `device` at `addr` as its owner's
    /// choice of it does, but under the name `named`, and answer what that
    /// device said: what a test asks with whether a device that is handed a
    /// workspace takes it under any name but its own id.
    ///
    /// # Errors
    ///
    /// The device was not reached, or refused.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn hand_over_named(
        &self,
        workspace: &str,
        device: [u8; 32],
        addr: EndpointAddr,
        named: &str,
    ) -> Result<Value, String> {
        let reached = self.reach_host(device, addr).await?;
        let (_, _, mut arguments) = self
            .hand_over(workspace, &reached, CopyRole::KeyHolder)
            .await?;
        arguments.insert("workspace".into(), Value::String(named.to_owned()));
        reached.ask(HOST_WORKSPACE, arguments).await
    }

    /// Stop having the holder `device` hold `workspace`, as its owner or an administrator chose,
    /// signed by this device, which must be one of theirs:
    /// its address leaves the workspace's holders, and the holder is asked to
    /// stop ([`UNHOST_WORKSPACE`]) at `addr` when given. A device the workspace
    /// held only to serve it leaves its roster too, so nothing it writes
    /// reaches the workspace after this: it is admitted there again only as a
    /// device its person's root certifies afresh. A device this one
    /// reaches hands over what it keeps first: this device takes in every
    /// change of the workspace that device's store keeps and its own lacks,
    /// so none of them goes with it. This device itself goes only once another
    /// device keeping the workspace says it keeps every change this one does
    /// ([`Self::push_store_to`]). What only that holder did passes on
    /// with its entry: the workspace's compacted base is made by the holder
    /// governance names for it
    /// ([`tilo_peer_state::PeerGovernance::base_maker`]), so with this one
    /// gone the next key holder of the owner makes it. Answers whether the
    /// holder confirmed it stopped; one that could not be reached is still no
    /// longer named to members.
    ///
    /// # Errors
    ///
    /// This device is not one of the owner's or an administrator's, the
    /// workspace is not held here, its hosts could not be recorded, or
    /// the changes a device reached keeps, or this device's, were not taken
    /// in: that device keeps the workspace then.
    pub async fn detach_host(
        &self,
        workspace: &str,
        device: [u8; 32],
        addr: Option<EndpointAddr>,
    ) -> Result<bool, String> {
        let (workspace_id, known, refused, linked) = {
            let hosted = self
                .workspace(workspace)
                .await
                .map_err(|error| error.to_string())?;
            let hosted = hosted.lock().await;
            // Taking a host out is a signed change of the workspace's hosts, and only a device of
            // its owner or of one of its administrators signs it: being named among the hosts
            // gives a host no role, over itself or any other host.
            let me = hex::encode(self.inner.host.cert.user_public_key);
            let policy = hosted.peer().governance().member_policy()?;
            if !policy.is_owner(&me) && !policy.is_administrator(&me) {
                return Err(
                    "only a device of the workspace's owner or one of its administrators takes a host out"
                        .to_owned(),
                );
            }
            let known = hosted
                .peer()
                .governance()
                .keeping_devices()
                .iter()
                .find(|known| host_device(known) == device)
                .and_then(|known| WorkspaceDeviceHintV1::from_transport_hint(known).ok());
            let cert = known.as_ref().map(|known| &known.device_certificate);
            let refused = cert.is_some_and(|cert| self.revocations().refuses(cert));
            // Only the person's own devices share the device link a store is taken over.
            let own = self.inner.host.cert.user_public_key;
            let linked = cert.is_some_and(|cert| cert.user_public_key == own);
            let known = known.map(|known| known.endpoint_addr);
            (hosted.workspace_id(), known, refused, linked)
        };
        // Whether the server handed what it keeps on before it was taken out: it then lets the
        // workspace go itself once the change taking it out reaches it, and passes that change
        // on first ([`Self::dial_holders`]). Told to stop before the change reached it, it would
        // let go with the change unheard by any device keeping the workspace.
        let mut handed_on = false;
        let mut now = self.told_now(workspace, device);
        let reached = if device == self.inner.host.cert.device_public_key {
            self.caught_up_elsewhere(workspace, workspace_id).await?;
            None
        } else if refused {
            // A device whose key its root revoked hands nothing on: whatever it keeps is refused
            // here, and it learns it is out from that revocation, not from being asked.
            None
        } else if let Some(addr) = addr.or(known) {
            match self.reach_host(device, addr.clone()).await {
                // A device that keeps no store of the workspace (the owner's
                // own, holding a member copy) has the server hand what it
                // keeps on to another device keeping it, and let it go, before
                // it takes the server out. Told to take it out now, it does so without, and tells
                // the server to stop, as one that will not hand on is.
                Ok(reached) if self.inner.direct.link(workspace_id).is_none() => {
                    handed_on = hand_on(&reached, workspace, &mut now)
                        .await
                        .map_err(|error| {
                            format!("the server keeps the workspace still: {error}")
                        })?;
                    Some(reached)
                }
                Ok(reached) if !linked => {
                    // Another person's server is taken out once it handed on, or refused to, or
                    // at once when the person says so: its owner or administrators keep the
                    // remedy against a server that will not. It shares no device link the change
                    // taking it out would reach it over, so it is told to stop, as the change
                    // already is here.
                    hand_on_or_say(&reached, workspace, &mut now).await;
                    Some(reached)
                }
                Ok(reached) => {
                    self.take_store_of(workspace_id, addr, device)
                        .await
                        .map_err(|error| {
                            format!("the server keeps the workspace still: {error}")
                        })?;
                    Some(reached)
                }
                Err(error) => {
                    tracing::info!(%workspace, host = %hex::encode(device), %error, "a detached host was not reached");
                    None
                }
            }
        } else {
            None
        };
        let named = self.names_server(workspace, device).await;
        // A site their root vouched for keeps the person's own workspace no more: their word for
        // it, and with it the place of the site's person, is taken back in the step that takes
        // the site out, so it is never named, or a member, with no word for it, and lets go
        // knowing it was taken out.
        let word = self.takes_back_word(workspace, device).await?;
        self.name_host(workspace, |governance, key, now| {
            governance.author_kept_device_removed(&device, word, key, now)
        })
        .await?;
        // A device the workspace held because it was handed it to serve stops being one of its
        // devices with the serving: what it writes into the workspace from then on is refused,
        // and it is admitted again only as a device its person's root certifies afresh. A row
        // that carries an admission, a delegation or a revocation stays, as one the workspace
        // keeps for its own sake.
        if named
            && device != self.inner.host.cert.device_public_key
            && let Err(error) = self
                .name_host(workspace, |governance, key, now| {
                    governance.forget_device(device, key, now)
                })
                .await
        {
            tracing::warn!(%workspace, host = %hex::encode(device), %error, "a detached server's row was not taken out of the workspace");
        }
        let _ = self.inner.changes.send(workspace.to_owned());
        // A server that serves the workspace no more controls the machines it ran for its
        // administrators, unless another workspace keeps them there.
        if let Err(error) = self.release_server_controls(device).await {
            tracing::warn!(%workspace, server = %hex::encode(device), %error, "a released server's controls were not taken back");
        }
        let Some(reached) = reached else {
            return Ok(false);
        };
        Ok(handed_on || tell_to_stop(&reached, workspace).await)
    }

    /// Wait until another device keeping `workspace` took in every change this device's store
    /// keeps of it ([`Self::caught_up_elsewhere`]): what a device does before it stops reaching
    /// the others, so its last writes are kept where it is still reached.
    ///
    /// # Errors
    ///
    /// The workspace is not held here, or no other device keeping it took its changes in.
    pub async fn taken_in_elsewhere(&self, workspace: &str) -> Result<(), String> {
        let workspace_id = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?
            .lock()
            .await
            .workspace_id();
        self.caught_up_elsewhere(workspace, workspace_id).await
    }

    /// Have another device keeping `workspace` take in every change this
    /// device keeps of it ([`Self::caught_up_elsewhere`]), as `caller` asks
    /// before it takes this device out: the workspace's owner, one of its
    /// administrators, or this device's own person. A hand-on outlasts what one ask waits for, so
    /// the first ask starts it and each answers whether it is done: `true`
    /// once another device said it keeps every change this one does.
    ///
    /// # Errors
    ///
    /// `caller` may not ask it, the workspace is not held here, or the
    /// hand-on ended with no other device keeping it having taken in its
    /// changes: the next ask starts it again.
    pub(super) async fn hand_on_before_leaving(
        &self,
        caller: &DeviceCert,
        workspace: &str,
    ) -> Result<bool, String> {
        let (workspace_id, takes_out) = {
            let hosted = self
                .workspace(workspace)
                .await
                .map_err(|error| error.to_string())?;
            let hosted = hosted.lock().await;
            let caller_hex = hex::encode(caller.user_public_key);
            let policy = hosted.peer().governance().member_policy()?;
            (
                hosted.workspace_id(),
                policy.is_owner(&caller_hex) || policy.is_administrator(&caller_hex),
            )
        };
        // Whoever may take this host out asks it to hand the workspace on first.
        if !takes_out && caller.user_public_key != self.inner.host.cert.user_public_key {
            return Err(
                "only its own person, the workspace's owner or one of its administrators asks a \
                 host to hand it on"
                    .into(),
            );
        }
        let (mut ended, start) =
            join_or_start(&mut self.inner.handing_on.lock_recover(), workspace);
        if let Some(end) = start {
            let (this, workspace) = (self.clone(), workspace.to_owned());
            tokio::spawn(async move {
                #[cfg(any(test, feature = "test-support"))]
                if this.holds_hand_on_now() {
                    std::future::pending::<()>().await;
                }
                let handed = this.caught_up_elsewhere(&workspace, workspace_id).await;
                let _ = end.send(Some(handed));
            });
        }
        // Each ask waits on the hand-on ending for a while, and answers that it has not yet after.
        let waited = tokio::time::timeout(HAND_ON_REPORTED_WITHIN, ended.wait_for(Option::is_some));
        let Ok(handed) = waited.await else {
            return Ok(false);
        };
        let handed = handed.map(|handed| (*handed).clone()).ok().flatten();
        // This hand-on is over, whoever hears it: the next ask starts another.
        let mut handing = self.inner.handing_on.lock_recover();
        if handing
            .get(workspace)
            .is_some_and(|running| running.same_channel(&ended))
        {
            handing.remove(workspace);
        }
        drop(handing);
        handed
            .unwrap_or_else(|| Err("the hand-on stopped before it ended".to_owned()))
            .map(|()| true)
    }

    /// Have another device keeping `workspace` take in every change this
    /// device's store keeps of it ([`Self::push_store_to`]), as this
    /// device does before it stops keeping the workspace itself: the first
    /// that says it keeps them all is enough.
    ///
    /// # Errors
    ///
    /// No other device keeps the workspace, or none of them said it keeps
    /// every change this one does.
    pub(super) async fn caught_up_elsewhere(
        &self,
        workspace: &str,
        workspace_id: WorkspaceId,
    ) -> Result<(), String> {
        let own = self.inner.host.cert.device_public_key;
        let mut why = Vec::new();
        let others = self
            .hosts(workspace)
            .await
            .map_err(|error| error.to_string())?;
        for hint in others.iter().filter(|hint| host_device(hint) != own) {
            let caught_up = async {
                let address = WorkspaceDeviceHintV1::from_transport_hint(hint)
                    .map_err(|error| error.to_string())?;
                let reached = self
                    .reach_host(host_device(hint), address.endpoint_addr)
                    .await?;
                self.push_store_to(workspace, workspace_id, &reached).await
            }
            .await;
            match caught_up {
                Ok(()) => return Ok(()),
                Err(error) => why.push(error),
            }
        }
        Err(if why.is_empty() {
            "this device keeps the workspace: no other device keeps it to take its changes".into()
        } else {
            format!(
                "this device keeps the workspace: no other device keeping it took in its \
                 changes ({})",
                why.join("; ")
            )
        })
    }

    /// Whether `caller` chooses which hosts serve `hosted`: a device of the
    /// workspace's owner, who decides where it lives. Never a key, a person's
    /// server key included: a key acts within the workspace and administers
    /// nothing, as an agent's grant does. Never a device for being of the
    /// person whose host this is either: every holder answers it alike.
    pub(super) fn chooses_servers(hosted: &HostedWorkspace, caller: &DeviceCert) -> bool {
        caller.capabilities.agent.is_none() && caller.user_public_key == hosted.peer().owner()
    }

    /// The servers keeping `workspace`, as its governance names them: this
    /// one, the server asked, first, then each other one by the name it signs
    /// into its own address.
    ///
    /// # Errors
    ///
    /// The workspace is not held here.
    pub async fn keeping_devices(&self, workspace: &str) -> Result<Vec<KeepingDevice>, String> {
        let hosts = self
            .hosts(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut holders = holders_of(&hosts);
        let here = hex::encode(self.inner.host.cert.device_public_key);
        holders.sort_by_key(|holder| holder.device != here);
        let removing = self.removals_of(workspace).await;
        Ok(holders
            .into_iter()
            .map(|holder| KeepingDevice {
                here: holder.device == here,
                removing: removing.contains(&holder.device),
                device: holder.device,
                person: holder.person,
                label: holder.label,
                reads: holder.reads,
                cloud: holder.cloud,
            })
            .collect())
    }

    /// Have the server whose own line is `host` hold `workspace` as well, as
    /// `role`: the line names its certificate and where it is dialled
    /// (`tilo_server_protocol::web::ServerInfo::web_host_json`), its operator
    /// hands it over, and the server is then handed the workspace
    /// ([`Self::attach_server`]), which it takes as its own rules for whom it
    /// keeps workspaces say.
    ///
    /// # Errors
    ///
    /// As [`Self::attach_server`], or `host` is no host's own line.
    pub async fn add_server(
        &self,
        workspace: &str,
        host: &str,
        role: CopyRole,
    ) -> Result<TransportHint, String> {
        let (device, addr) = named_host(host)?;
        self.attach_server(workspace, device, addr, role).await
    }

    /// Stop having the holder `named` hold `workspace`: named by its device
    /// key (64 hex) or by the name [`Self::keeping_devices`] lists it under.
    /// Answers whether the holder confirmed it let the workspace go
    /// ([`Self::detach_host`]).
    ///
    /// # Errors
    ///
    /// The holder is not one of the workspace's, or no holder of it goes by
    /// `named`.
    pub async fn remove_server(&self, workspace: &str, named: &str) -> Result<bool, String> {
        let device = self.server_named(workspace, named).await?;
        let mut ended = self.removing(workspace, device, false);
        let ended = ended.wait_for(Option::is_some).await.ok();
        removal_end(ended.and_then(|ended| (*ended).clone()))
    }

    /// [`Self::remove_server`], answered once the server is out or `within` passed, whichever is
    /// first: `None` while it still hands what it keeps on, which the removal goes on waiting
    /// for. `now` takes it out without waiting, the removal waiting already included, as one that
    /// will not hand on is: what only it keeps is not kept anywhere else then.
    ///
    /// # Errors
    ///
    /// As [`Self::remove_server`].
    pub(super) async fn remove_server_reporting(
        &self,
        workspace: &str,
        named: &str,
        now: bool,
        within: Duration,
    ) -> Result<Option<bool>, String> {
        let device = self.server_named(workspace, named).await?;
        let mut ended = self.removing(workspace, device, now);
        let Ok(ended) = tokio::time::timeout(within, ended.wait_for(Option::is_some)).await else {
            return Ok(None);
        };
        removal_end(ended.ok().and_then(|ended| (*ended).clone())).map(Some)
    }

    /// The removal of the server `device` from `workspace`, started now unless one runs: how it
    /// ends ([`Self::detach_host`]). `now` has it stop waiting for the server to hand what it
    /// keeps on.
    pub(super) fn removing(&self, workspace: &str, device: [u8; 32], now: bool) -> RemovalEnded {
        let key = (workspace.to_owned(), device);
        let mut removing = self.inner.removing.lock_recover();
        if let Some(running) = removing.get(&key) {
            if now {
                running.now.send_replace(true);
            }
            return running.ended.clone();
        }
        let (end, ended) = tokio::sync::watch::channel(None);
        let now = tokio::sync::watch::channel(now).0;
        let running = Removing {
            now,
            ended: ended.clone(),
        };
        removing.insert(key.clone(), running);
        drop(removing);
        let this = self.clone();
        tokio::spawn(async move {
            // Ended however it ends, a panic included, the next removal starts afresh.
            let over = RemovalOver(this.clone(), key);
            let (workspace, device) = &over.1;
            this.note_removal(workspace, device, true).await;
            let removed = Box::pin(this.detach_host(workspace, *device, None)).await;
            if let Err(error) = &removed {
                let server = hex::encode(device);
                tracing::warn!(%workspace, %server, %error, "a server was not taken out of a workspace");
            }
            this.note_removal(workspace, device, false).await;
            drop(over);
            let _ = end.send(Some(removed));
        });
        ended
    }

    /// Whether the person said to take `device` out of `workspace` now, as a removal of it
    /// running hears ([`Self::removing`]); never, for a removal of no one's asking.
    fn told_now(&self, workspace: &str, device: [u8; 32]) -> tokio::sync::watch::Receiver<bool> {
        let key = (workspace.to_owned(), device);
        let running =
            (self.inner.removing.lock_recover().get(&key)).map(|running| running.now.subscribe());
        running.unwrap_or_else(|| tokio::sync::watch::channel(false).1)
    }

    /// The device key of the server `named` keeping `workspace`: its device key (64 hex) or the
    /// name [`Self::keeping_devices`] lists it under.
    async fn server_named(&self, workspace: &str, named: &str) -> Result<[u8; 32], String> {
        let named = named.trim();
        let device = match device_key(named) {
            Some(device) => device,
            None => self
                .keeping_devices(workspace)
                .await?
                .into_iter()
                .find(|holder| holder.label == named)
                .and_then(|holder| device_key(&holder.device))
                .ok_or_else(|| format!("no server keeping the workspace goes by {named:?}"))?,
        };
        if !self.names_server(workspace, device).await {
            return Err(format!("{named} does not hold the workspace"));
        }
        Ok(device)
    }

    /// Move `workspace` from the server `from` (its device key, or the name
    /// [`Self::keeping_devices`] lists it under) to the server whose own line
    /// is `host` ([`Self::move_holder`]).
    ///
    /// # Errors
    ///
    /// As [`Self::move_holder`], or `from` names no holder and `host` is no
    /// host's own line.
    pub async fn move_server(
        &self,
        workspace: &str,
        from: &str,
        host: &str,
    ) -> Result<bool, String> {
        let from = from.trim();
        let old = match device_key(from) {
            Some(device) => device,
            None => self
                .keeping_devices(workspace)
                .await?
                .into_iter()
                .find(|holder| holder.label == from)
                .and_then(|holder| device_key(&holder.device))
                .ok_or_else(|| format!("no server keeping the workspace goes by {from:?}"))?,
        };
        let (new, addr) = named_host(host)?;
        self.move_holder(workspace, old, new, addr)
            .await
            .map_err(|error| {
                error
                    .replace("the old server", from)
                    .replace("the new server", host)
            })
    }

    /// Move `workspace` from the server `old` to the server `new` at `addr`:
    /// `new` keeps it as well first, in the role `old` kept it in, and says it
    /// keeps every change this device keeps ([`Self::attach_server`]); then
    /// `old` hands over what it keeps and keeps the workspace no more
    /// ([`Self::detach_host`]). Answers whether `old` confirmed it let the
    /// workspace go.
    ///
    /// # Errors
    ///
    /// `old` does not keep the workspace, or `new` did not take it: the
    /// workspace then stays where it was. Or `new` took it and `old` could
    /// not be let go: both keep it then, and the error says so.
    pub async fn move_holder(
        &self,
        workspace: &str,
        old: [u8; 32],
        new: [u8; 32],
        addr: EndpointAddr,
    ) -> Result<bool, String> {
        if !self.names_server(workspace, old).await {
            return Err("the old server does not keep the workspace".into());
        }
        let role = self
            .hosts(workspace)
            .await
            .ok()
            .and_then(|hosts| {
                hosts
                    .iter()
                    .find(|hint| host_device(hint) == old)
                    .map(tilo_peer_state::holder_role)
            })
            .unwrap_or(CopyRole::KeyHolder);
        self.attach_server(workspace, new, addr, role)
            .await
            .map_err(|error| {
                format!(
                    "the new server did not take the workspace, which stays where it was: {error}"
                )
            })?;
        self.detach_host(workspace, old, None).await.map_err(|error| {
            format!("the new server keeps the workspace now, and so does the old server still: {error}")
        })
    }

    /// `device`, a host at `addr`, reached for its host operations: its
    /// certificate, as its dispatch hands it, and the dispatch it is asked on.
    /// The connection pins the device, whoever's it is.
    async fn reach_host(&self, device: [u8; 32], addr: EndpointAddr) -> Result<OtherHost, String> {
        let host = &self.inner.host;
        // The host's own operations are asked naming no workspace: the other host decides them
        // by the signed invocation each one carries, not by a workspace's roster.
        // A host takes a workspace handed to it in whole before it answers, which for a large
        // workspace takes longer than a plain call's answer does.
        let actions = Arc::new(self.action_service().remote_answering_within(
            &host.endpoint,
            &addr,
            "",
            HOST_ANSWERED,
        ));
        if actions.device() != device {
            return Err(format!(
                "the device reached is {}, not {}",
                hex::encode(actions.device()),
                hex::encode(device)
            ));
        }
        let certificate = actions
            .certificate()
            .await
            .map_err(|error| format!("the host did not say who it is: {error}"))?;
        // Each operation is signed as this host, the holder its hand-overs name:
        // one device, one key.
        let (signer, signing) = host.endpoint_identity();
        Ok(OtherHost {
            certificate,
            addr,
            actions,
            signer,
            signing,
        })
    }
}

/// The most a hand-over's signed member list may weigh before the workspace's history starts over from
/// a base: the hand-over is one action frame
/// ([`tilo_actions::remote::MAX_REMOTE_ACTION_FRAME_BYTES`]), its bootstrap travels as hex, and
/// the certificates and keys travel beside it.
const HAND_OVER_MEMBER_LIST_BYTES: usize = tilo_actions::remote::MAX_REMOTE_ACTION_FRAME_BYTES / 4;

/// What `hosted`'s signed member list weighs as a hand-over carries it.
fn member_list_bytes(hosted: &HostedWorkspace) -> Result<usize, String> {
    use crate::join_log::GovernanceMessages as _;
    Ok(hosted
        .peer()
        .governance_messages()?
        .iter()
        .map(Vec::len)
        .sum())
}

/// What a host answered when asked for its address ahead of a hand-over
/// ([`OtherHost::address`]).
pub(super) struct Asked {
    /// The address it signed for the workspace in the role asked.
    pub(super) hint: TransportHint,
    /// Its request for the keys of the workspace's own group: none when it keeps none or is in
    /// the group already.
    pub(super) request: Option<collab_types::MlsAccessRequestV1>,
    /// Its requests for the keys of the reader sets' groups it was offered.
    pub(super) group_requests: Vec<collab_types::MlsAccessRequestV1>,
}

/// Another host, reached for its host operations ([`Workspaces::reach_host`]).
pub(super) struct OtherHost {
    /// Its certificate, as its dispatch handed it.
    certificate: DeviceCert,
    /// Where to re-dial the host if a long transfer drops its transport.
    addr: EndpointAddr,
    /// Its actions, asked over the link this host holds to it.
    actions: Arc<RemoteDevice>,
    /// What this host signs each operation it asks with: its own key.
    signer: Arc<dyn collab_types::signer::DeviceSigner>,
    /// The certificate of that key, which each signed operation carries.
    signing: DeviceCert,
}

impl OtherHost {
    /// The address this host signs for `workspace_id` as `role`, asked before
    /// the workspace is handed over: it takes nothing in for it. A host about to keep the
    /// workspace's keys answers its request for them with it.
    async fn address(
        &self,
        workspace: &str,
        workspace_id: WorkspaceId,
        role: CopyRole,
        groups: &[WorkspaceId],
    ) -> Result<Asked, String> {
        let mut arguments = Map::new();
        arguments.insert("workspace".into(), Value::String(workspace.to_owned()));
        arguments.insert(
            "workspace_id".into(),
            Value::String(workspace_id.to_string()),
        );
        arguments.insert(
            "role".into(),
            serde_json::to_value(role).map_err(|error| error.to_string())?,
        );
        if !groups.is_empty() {
            arguments.insert(
                "groups".into(),
                Value::Array(
                    groups
                        .iter()
                        .map(|group| Value::String(group.to_string()))
                        .collect(),
                ),
            );
        }
        let answer = self.ask(HOST_WORKSPACE, arguments).await?;
        let hosted: WorkspaceHosted =
            serde_json::from_value(answer).map_err(|error| error.to_string())?;
        let request = if hosted.access_request.is_empty() {
            None
        } else {
            Some(super::decode_hex(&hosted.access_request)?)
        };
        let group_requests = hosted
            .group_requests
            .iter()
            .map(|request| super::decode_hex(request))
            .collect::<Result<Vec<collab_types::MlsAccessRequestV1>, String>>()?;
        // A request for a group the handing device did not name is no request of this hand-over.
        if let Some(stray) = group_requests
            .iter()
            .find(|request| !groups.contains(&request.workspace))
        {
            return Err(format!(
                "the device asked for the keys of a group it was not offered: {}",
                stray.workspace
            ));
        }
        Ok(Asked {
            hint: super::decode_hex(&hosted.host_hint)?,
            request,
            group_requests,
        })
    }

    /// Ask the host the host operation `action` with `arguments`, and answer
    /// what it produced.
    async fn ask(&self, action: &str, arguments: Map<String, Value>) -> Result<Value, String> {
        let mut request = host_invocation(action, arguments);
        // A request naming no workspace proves its device by the invocation it carries.
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation(
                "",
                &request,
                &self.signing,
                self.signer.as_ref(),
                tilo_clock::unix_now_ns(),
            )
            .await
            .map_err(|error| error.to_string())?,
        ));
        match Arc::clone(&self.actions)
            .invoke_until_settled(request, HOST_ANSWERED)
            .await
        {
            Some(Ok(InvocationUpdate::Succeeded { output, .. })) => {
                Ok(output.value.unwrap_or_default())
            }
            Some(Ok(InvocationUpdate::Failed { error, .. })) => Err(error.message),
            Some(Ok(_)) => Err("the host did not finish the call".to_owned()),
            Some(Err(error)) => Err(error.to_string()),
            None => Err("the host did not answer".to_owned()),
        }
    }
}

/// How long a removal waits before it answers that the server it takes out still hands what it
/// keeps on ([`Workspaces::remove_server_reporting`]): it says so, and goes on waiting.
pub(super) const REMOVAL_REPORTED_WITHIN: Duration = Duration::from_secs(10);

/// How long a server asked to hand what it keeps on waits for that before it answers that it has
/// not yet ([`Workspaces::hand_on_before_leaving`]): well within what an ask waits for.
const HAND_ON_REPORTED_WITHIN: Duration = Duration::from_secs(30);

/// What ends a hand-on ([`super::HandOnEnded`]).
type HandOnEnd = tokio::sync::watch::Sender<Option<Result<(), String>>>;

/// The hand-on of `workspace` running in `handing`, or one entered now, with what ends it for the
/// caller to start ([`Workspaces::hand_on_before_leaving`]).
fn join_or_start(
    handing: &mut std::collections::HashMap<String, super::HandOnEnded>,
    workspace: &str,
) -> (super::HandOnEnded, Option<HandOnEnd>) {
    if let Some(running) = handing.get(workspace) {
        return (running.clone(), None);
    }
    let (end, running) = tokio::sync::watch::channel(None);
    handing.insert(workspace.to_owned(), running.clone());
    (running, Some(end))
}

/// Tell `reached`, a server taken out of `workspace`, to stop keeping it ([`UNHOST_WORKSPACE`]):
/// whether it said it did.
async fn tell_to_stop(reached: &OtherHost, workspace: &str) -> bool {
    let mut arguments = Map::new();
    arguments.insert("workspace".into(), Value::String(workspace.to_owned()));
    let stopped = reached.ask(UNHOST_WORKSPACE, arguments).await;
    if let Err(error) = &stopped {
        let host = hex::encode(reached.certificate.device_public_key);
        tracing::info!(%workspace, %host, %error, "a detached host did not say it stopped");
    }
    stopped.is_ok()
}

/// How a removal ended, as its watch last said: `None` where it stopped unheard.
fn removal_end(ended: Option<Result<bool, String>>) -> Result<bool, String> {
    ended.unwrap_or_else(|| Err("the server was not taken out".to_owned()))
}

/// Takes a removal out of the ones running once dropped ([`Workspaces::removing`]).
struct RemovalOver(Workspaces, (String, [u8; 32]));

impl Drop for RemovalOver {
    fn drop(&mut self) {
        self.0.inner.removing.lock_recover().remove(&self.1);
    }
}

/// A removal of a server from a workspace running ([`Workspaces::removing`]).
pub(super) struct Removing {
    /// Whether the person said to take it out now.
    now: tokio::sync::watch::Sender<bool>,
    ended: RemovalEnded,
}

/// How a removal of a server ended, once it did: whether the server confirmed it let go.
type RemovalEnded = tokio::sync::watch::Receiver<Option<Result<bool, String>>>;

/// Have `reached`, a server about to be taken out of `workspace`, hand what it keeps on to another
/// device keeping it ([`UNHOST_WORKSPACE`] with `hand_on`), asking again until it says it did, or
/// until `now` says to take it out without: whether it did.
///
/// # Errors
///
/// The server refused, or stopped answering.
async fn hand_on(
    reached: &OtherHost,
    workspace: &str,
    now: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<bool, String> {
    loop {
        let mut arguments = Map::new();
        arguments.insert("workspace".into(), Value::String(workspace.to_owned()));
        arguments.insert("hand_on".into(), Value::Bool(true));
        // The server answers once it handed on, or that it has not yet after a while of
        // waiting on that itself ([`HAND_ON_REPORTED_WITHIN`]).
        let answer = tokio::select! {
            answer = reached.ask(UNHOST_WORKSPACE, arguments) => answer?,
            () = told(now) => return Ok(false),
        };
        if answer.get("handed").and_then(Value::as_bool) == Some(true) {
            return Ok(true);
        }
        // A server that answers at once is not asked again at once.
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(250)) => {}
            () = told(now) => return Ok(false),
        }
    }
}

/// Once `now` says to take a server out without waiting; never, where no one can say so.
async fn told(now: &mut tokio::sync::watch::Receiver<bool>) {
    if now.wait_for(|now| *now).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// [`hand_on`], saying so when `reached` did not: another person's server is taken out of
/// `workspace` whether or not it hands what it keeps on.
async fn hand_on_or_say(
    reached: &OtherHost,
    workspace: &str,
    now: &mut tokio::sync::watch::Receiver<bool>,
) {
    if let Err(error) = hand_on(reached, workspace, now).await {
        let host = hex::encode(reached.certificate.device_public_key);
        tracing::warn!(%workspace, %host, %error, "another person's server did not hand what it keeps on before it was taken out");
    }
}

/// The invocation of the host operation `action` with `arguments`.
fn host_invocation(action: &str, arguments: Map<String, Value>) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: HOST_ACTIONS_PROVIDER.into(),
            address: ActionAddress::new(HOST_WORKSPACES_RESOURCE.to_owned(), action),
        },
        argument: InvokeArgument::Json(arguments),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// `value` as the hand-over sends it: postcard in hex.
fn hex_postcard(value: &impl serde::Serialize) -> Result<String, String> {
    postcard::to_stdvec(value)
        .map(hex::encode)
        .map_err(|error| error.to_string())
}

/// One host of a workspace, as its owners list them ([`Workspaces::keeping_devices`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one fact of the host a person reads on its own row"
)]
pub struct KeepingDevice {
    /// The host's device key, hex: what removing it may name it by.
    pub device: String,
    /// The person the host runs for, by their user public key, hex.
    pub person: String,
    /// Whether this is the server asked: the one the list was read from.
    pub here: bool,
    /// What it calls itself, as its own signed address names it.
    pub label: String,
    /// Whether it holds the workspace's keys: it reads the workspace. A store
    /// keeps its ciphertext and reads none of it.
    pub reads: bool,
    /// Whether the machine under it is rented from a cloud provider, whose
    /// operator can read what it holds.
    pub cloud: bool,
    /// Whether a device of the person is taking it out of the workspace, waiting for it to hand
    /// what it keeps on ([`Workspaces::remove_server`]).
    #[serde(default)]
    pub removing: bool,
}

/// `holders` as a member reads them: each named by its own signed address. A
/// holder that names itself nowhere goes by its device's label, and one whose
/// address does not decode reads as holding no keys.
pub(super) fn holders_of(holders: &[TransportHint]) -> Vec<WorkspaceHolder> {
    let mut keepers: Vec<WorkspaceHolder> = holders
        .iter()
        .map(|hint| {
            let payload = WorkspaceDeviceHintV1::from_transport_hint(hint).ok();
            let label = payload
                .as_ref()
                .map(|payload| payload.label.trim())
                .filter(|label| !label.is_empty())
                .unwrap_or(&hint.host.device_label);
            WorkspaceHolder {
                device: hex::encode(hint.host.device_public_key),
                person: hex::encode(hint.host.user_public_key),
                label: label.to_owned(),
                reads: payload.as_ref().is_some_and(|payload| payload.holds_keys),
                cloud: payload.as_ref().is_some_and(|payload| payload.cloud),
            }
        })
        .collect();
    keepers.sort_by(|a, b| a.label.cmp(&b.label));
    keepers
}

/// `text` as a device key, when it is 64 hex characters.
pub(super) fn device_key(text: &str) -> Option<[u8; 32]> {
    use hex::FromHex as _;
    <[u8; 32]>::from_hex(text).ok()
}

/// The host `text` names, as the host's own line says
/// (`tilo_server_protocol::web::ServerInfo::web_host_json`): its certificate,
/// where it is dialled, and the web origin its links name. Its operator hands
/// it over, as a ticket is handed over; no site of the host's is read to learn
/// where it is.
fn named_host(text: &str) -> Result<([u8; 32], EndpointAddr), String> {
    let host: tilo_server_protocol::web::PageHost = serde_json::from_str(text.trim())
        .map_err(|error| format!("that is not the host's own web-host.json line: {error}"))?;
    let address = host
        .address
        .ok_or("that host names no address to reach it at")?;
    Ok((host.server_cert.device_public_key, address.endpoint_addr))
}

impl Workspaces {
    /// The signed Iroh address a joining device dials to redeem an
    /// invitation of `workspace`, saying the role this device holds it in as
    /// its governance names it (a key holder until it names one): the relay
    /// this host is reached through and the addresses a stranger can dial,
    /// never the ones only the network around this host knows
    /// (`tilo_delivery_protocol::workspace_join::reachable`).
    pub(super) fn transport_hint(
        &self,
        workspace: &HostedWorkspace,
    ) -> Result<tilo_workspace_join::TransportHint, CollaborationError> {
        self.transport_hint_as(workspace, self.own_role(workspace))
    }

    /// The role this device's governance names it in `workspace`, a key
    /// holder until it names one.
    fn own_role(&self, workspace: &HostedWorkspace) -> CopyRole {
        workspace
            .peer()
            .governance()
            .holder_role(&self.inner.host.cert.device_public_key)
            .unwrap_or(CopyRole::KeyHolder)
    }

    /// The address an invitation names: this device's once it is reached through one of its
    /// relays, which wake for it and are waited for up to a net report, because a link signed
    /// before this device reached one names only the network it stands in. A device that reaches
    /// none in that time names the address it has, so one with no way out still hands out a link.
    /// With nothing held back, a service that opened before its endpoint reached one of its
    /// relays ([`tilo_endpoint_reachability::Reaching::WhenNeeded`]) waits for it the same way;
    /// any other names the address the endpoint has. Asked before the workspace is locked: the
    /// wait belongs to the invitation, not to everything the workspace answers.
    pub(super) async fn invitation_addr(&self) -> EndpointAddr {
        match self
            .reachability()
            .reached_addr("an invitation names this device's address")
        {
            Some(reached) => reached.await,
            None if self.inner.host.reaching
                == tilo_endpoint_reachability::Reaching::WhenNeeded =>
            {
                tilo_endpoint_reachability::await_relay(&self.inner.host.endpoint).await
            }
            None => self.endpoint_addr(),
        }
    }

    /// The address an invitation `device` asked for names: this device's own as it stands, where
    /// `device` is this device, which redeems the invitation in process and dials nothing; else
    /// [`Self::invitation_addr`], for a device that dials this one from wherever it is.
    pub(super) async fn invitation_addr_for(&self, device: &DeviceCert) -> EndpointAddr {
        let here = self.endpoint_addr();
        if here.id.as_bytes() == &device.device_public_key {
            return here;
        }
        self.invitation_addr().await
    }

    /// The hint an invitation of `workspace` carries, signed for this device answering at `addr`.
    pub(super) fn invitation_hint(
        &self,
        workspace: &HostedWorkspace,
        addr: &EndpointAddr,
    ) -> Result<tilo_workspace_join::TransportHint, CollaborationError> {
        self.signed_hint(workspace.workspace_id(), self.own_role(workspace), addr)
    }

    /// [`Self::transport_hint`], saying this device holds `workspace` as
    /// `role`: a store neither holds its keys nor takes its work.
    pub(super) fn transport_hint_as(
        &self,
        workspace: &HostedWorkspace,
        role: CopyRole,
    ) -> Result<tilo_workspace_join::TransportHint, CollaborationError> {
        let addr = self.endpoint_addr();
        self.signed_hint(workspace.workspace_id(), role, &addr)
    }

    /// The signed address this host answers at for `workspace_id`, holding it
    /// as `role`: what a hand-over names it by, asked before it holds the
    /// workspace, since the person's device names it in the change it hands
    /// over with.
    pub(super) fn host_address(
        &self,
        workspace_id: WorkspaceId,
        role: CopyRole,
    ) -> Result<TransportHint, CollaborationError> {
        let addr = self.endpoint_addr();
        self.signed_hint(workspace_id, role, &addr)
    }

    /// Sign `workspace_id`'s answer for this device holding it `role`, answering at `addr`.
    fn signed_hint(
        &self,
        workspace_id: WorkspaceId,
        role: CopyRole,
        addr: &EndpointAddr,
    ) -> Result<TransportHint, CollaborationError> {
        let holds_keys = role == CopyRole::KeyHolder;
        let host = &self.inner.host;
        // An invitation is handed to whoever the link reaches, so what this
        // host answers at inside its own network stays out of it.
        let endpoint_addr = tilo_delivery_protocol::workspace_join::reachable(addr);
        let packet_relay_url = relay_of(&endpoint_addr);
        let claim = host.holder();
        let (runs_work, takes_members_work) = {
            let work = host.work.read_recover();
            let runs_work = holds_keys && !work.takes_nothing();
            (
                runs_work,
                runs_work && work.from.takes_members_of(&workspace_id),
            )
        };
        tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1 {
            version: 1,
            holds_keys,
            runs_work,
            takes_members_work,
            label: claim.label,
            cloud: claim.cloud,
            origin: claim.origin,
            workspace_id,
            endpoint_addr,
            user_public_key: host.cert.user_public_key,
            device_certificate: host.cert.clone(),
            packet_relay_url,
        }
        .transport_hint(&host.key)
        .map_err(|error| CollaborationError::new(error.to_string()))
    }

    /// Name this keeper among the holders of every workspace it serves as
    /// `label`, which its signed addresses carry from now on: a server's name
    /// its person changed in their admin workspace, so members read the name
    /// it goes by now.
    pub async fn name_holder(&self, label: &str) {
        let label = label.trim();
        self.claim(|claim| {
            if claim.label == label {
                return false;
            }
            claim.label.clear();
            claim.label.push_str(label);
            true
        })
        .await;
    }

    /// Take the work setting `latest` reads from now on, as its person changed this device's
    /// work setting, and sign its address anew in every workspace it serves when that changed
    /// anything: the address says whether it runs the members' work there, their shortcuts among
    /// it ([`tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::takes_members_work`]).
    /// Changes are taken one at a time, each reading the setting when its turn comes, so an
    /// earlier change taken late never overtakes a later one.
    ///
    /// Gives `answer`, while the turn is still taken, the names of the workspaces it keeps that
    /// still name it as taking less than the setting now gives, which only one of each one's
    /// administrators can widen: a device signs its own address anew, whatever its person's
    /// role, only to take less. Answered in turn, the last answer given is the one for the
    /// setting as it stands.
    pub async fn take_work(
        &self,
        latest: impl FnOnce() -> tilo_server_protocol::WorkSetting + Send,
        answer: impl FnOnce(Vec<String>) + Send,
    ) {
        let _turn = self.inner.host.work_turn.lock().await;
        let work = latest();
        let changed = {
            let mut current = self.inner.host.work.write_recover();
            let changed = *current != work;
            *current = work;
            changed
        };
        if changed {
            self.name_own_hosts().await;
        }
        let workspaces = self.inner.workspaces.values();
        let mut waiting = Vec::new();
        for workspace in workspaces {
            let hosted = workspace.lock().await;
            if let Some((named, wanted)) = self.own_address(&hosted)
                && widens(&named, &wanted)
            {
                waiting.push(
                    hosted
                        .peer()
                        .governance()
                        .workspace_name()
                        .unwrap_or_else(|| named.workspace_id.to_string()),
                );
            }
        }
        waiting.sort();
        answer(waiting);
    }

    /// The address `hosted`'s governance names this device by, and the same address as this
    /// device's work setting says it now: what it runs of the workspace's work, and whether its
    /// members' too. `None` while the workspace names no address of this device's.
    fn own_address(
        &self,
        hosted: &HostedWorkspace,
    ) -> Option<(WorkspaceDeviceHintV1, WorkspaceDeviceHintV1)> {
        let own = self.inner.host.cert.device_public_key;
        let named = hosted
            .peer()
            .governance()
            .keeping_devices()
            .into_iter()
            .find(|hint| hint.host.device_public_key == own)?;
        let named = tilo_failure::ignored!(
            "an address another build signed is not one this one changes",
            WorkspaceDeviceHintV1::from_transport_hint(&named).ok()
        )?;
        let mut wanted = named.clone();
        {
            let work = self.inner.host.work.read_recover();
            wanted.runs_work = named.holds_keys && !work.takes_nothing();
            wanted.takes_members_work =
                wanted.runs_work && work.from.takes_members_of(&named.workspace_id);
        }
        Some((named, wanted))
    }

    /// Whether this device takes the work of `workspace`'s members other than its own person, as
    /// its work setting says now: whatever the address it signed there says, it runs none of
    /// their shortcuts once its person stopped it.
    #[must_use]
    pub fn takes_members_work_in(&self, workspace: &str) -> bool {
        WorkspaceId::parse(workspace).is_some_and(|workspace| {
            self.inner
                .host
                .work
                .read_recover()
                .from
                .takes_members_of(&workspace)
        })
    }

    /// Change what this keeper says of itself among the holders with
    /// `change`, and sign its address anew in every workspace it serves when
    /// that changed anything.
    async fn claim(&self, change: impl FnOnce(&mut crate::workspaces::HolderClaim) -> bool) {
        {
            let mut claim = self.inner.host.holder.write_recover();
            if !change(&mut claim) {
                return;
            }
        }
        self.name_own_hosts().await;
    }
}

/// Whether `wanted` offers more than `named`: work, or its members' work, that the address a
/// workspace names leaves out.
fn widens(named: &WorkspaceDeviceHintV1, wanted: &WorkspaceDeviceHintV1) -> bool {
    (wanted.runs_work && !named.runs_work)
        || (wanted.takes_members_work && !named.takes_members_work)
}

/// Whether `hosted`'s member list holds `handed`'s own row at `now`, or needs none: its person
/// is no member, or the device was taken out.
fn own_row_settled(
    hosted: &super::HostedWorkspace,
    handed: &DeviceCert,
    now: web_time::SystemTime,
) -> bool {
    let peer = hosted.peer();
    let governance = peer.governance();
    // The server's own row, not the member devices: the workspace counts a device it names
    // among its servers apart from its members' devices, so a server that keeps it is never one.
    let settled = governance.removed_device(handed.device_public_key)
        || governance.lists_device(handed)
        || governance
            .member_list_access(now)
            .is_ok_and(|access| !access.member_user_roots.contains(&handed.user_public_key));
    drop(peer);
    settled
}

/// The relay a signed address names packets to go through: its first, or none.
fn relay_of(addr: &EndpointAddr) -> String {
    addr.relay_urls()
        .next()
        .map_or_else(|| "iroh:direct".to_owned(), ToString::to_string)
}

impl Workspaces {
    /// Why `server`, another person's device, keeps no person's own workspace, in the words the
    /// person handing it over reads.
    fn kept_by_persons_devices(&self, server: &DeviceCert) -> String {
        let mut words = tilo_history::FluentArgs::new();
        words.set("server", server.device_label.clone());
        match self.person_name(&server.user_public_key) {
            Some(person) => {
                words.set("person", person);
                crate::i18n::message(None, "workspace-kept-by-persons-devices", &words)
            }
            None => crate::i18n::message(None, "workspace-kept-by-persons-devices-unnamed", &words),
        }
    }
}
