//! A device entering a workspace on its session
//! ([`tilo_server_protocol::entering`]): through the entry, which lets the
//! person in as its HTTP form did and issues the invitation, or with an
//! invitation of its own; the workspace admits the device, which proved it
//! holds its key on the session's connection, with that invitation, by the
//! admission it signed itself: an entry that would let it in is answered
//! [`Entered::Sign`] first, and the device asks again with what it signed.

use tilo_lock::MutexRecover as _;
use tilo_server_protocol::directory::EntryJoin;
use tilo_server_protocol::entering::{EnterRefusal, Entered, Entering, Entry, Through};
use tilo_server_protocol::web::{MAX_DISPLAY_NAME_CHARS, kept};
use tilo_server_protocol::workspaces::JoinReply;
use tilo_user_identity::DeviceCert;

use super::Listed;
use crate::handshake::{Admit, EntryFuture};
use crate::workspace_access::person_device;
use crate::workspaces::mode::{Mode, PAUSED_RETRY_AFTER_SECS};
use crate::workspaces::pages::Presented;
use crate::workspaces::{Carried, Workspaces};

/// What a device whose person the workspace's member list lacks is told when it asks to
/// write its own row there.
pub(crate) const UNLISTED_PERSON_REFUSED: &str =
    "this workspace's member list doesn't have this device's person: they come in by an invitation";

/// Refuse `cert`'s device a row of its own in `hosted` unless the member list has its person,
/// as the workspace's owner or in a role.
///
/// # Errors
///
/// The member list lacks the device's person, or does not read.
pub(crate) fn refuse_unlisted_person(
    hosted: &crate::workspaces::HostedWorkspace,
    cert: &DeviceCert,
) -> Result<(), String> {
    let policy = hosted.peer().governance().member_policy()?;
    let person = hex::encode(cert.user_public_key);
    if policy.is_owner(&person) || policy.active_role(&person).is_some() {
        Ok(())
    } else {
        Err(UNLISTED_PERSON_REFUSED.to_owned())
    }
}

/// A refusal of the join itself, after the entry let the person in.
const fn refused(reason: String) -> EnterRefusal {
    EnterRefusal::Workspace(reason)
}

impl Admit for Workspaces {
    #[expect(
        clippy::too_many_lines,
        reason = "the entry's one answer: which refusals come first, and which path a device takes"
    )]
    fn enter<'a>(&'a self, cert: &'a DeviceCert, entry: Entry) -> EntryFuture<'a, Entered> {
        Box::pin(async move {
            // An admission signed on a member list this host has since moved to a newer base
            // builds on changes it no longer holds, and writes nothing here. The device is
            // answered as it was when it first asked, without an admission: by the entry's own
            // checks, and then with the list as it is now, to sign again on.
            if self
                .signed_on_replaced(&entry.entering.workspace, &entry.entering.admission)
                .await
            {
                let mut entry = entry;
                entry.entering.admission.clear();
                return Admit::enter(self, cert, entry).await;
            }
            let asked = entry.clone();
            let Entry {
                entering, access, ..
            } = entry;
            let device = cert.device_public_key;
            // A device this host placed for a Browser environment enters nothing, whichever
            // way it asks: not as a member's further device, not as one already listed, not by
            // an invitation.
            if let Err(refusal) = self
                .inner
                .host
                .environments
                .refuse_joining(&device, tilo_clock::unix_now_ns())
            {
                return Entered::Refused(refused(refusal.to_string()));
            }
            if self.removed_before_entry(cert, &entering).await {
                return Entered::Refused(refused(
                    tilo_peer_state::REMOVED_DEVICE_REFUSED.to_owned(),
                ));
            }
            // A device asking again under an entry the workspace already
            // admitted (its answer was lost with its connection) is in.
            if let Ok(hosted) = self.workspace(&entering.workspace).await {
                let again = {
                    let workspace = hosted.lock().await;
                    (workspace.admitted_device(entering.request_id) == Some(device)).then(|| {
                        Self::admitted(&workspace, device, tilo_clock::unix_now_ns()).map_or_else(
                            |error| Entered::Refused(refused(error.to_string())),
                            entered,
                        )
                    })
                };
                if let Some(again) = again {
                    return self.with_host(&entering.workspace, cert, again).await;
                }
            }
            // A device that is a member already — a `tilo mcp` restarted, a
            // page opened again — enters with the workspace's own admission:
            // the entry has nothing to decide for it, and an entry that asked
            // it anyway would issue an invitation into the workspace's
            // governance for someone already in, publish that to everyone
            // here and spend it, on every run.
            if entering.through == Through::Entry
                && let Some(member) = self.member_already(cert, &entering.workspace).await
            {
                return self.with_host(&entering.workspace, cert, member).await;
            }
            // A further device of someone the workspace has in it — a second
            // tab, a new computer of theirs — is theirs, not a newcomer's:
            // it comes in at the part its person holds, whatever the entry
            // says to strangers, with no invitation.
            let member_device = match entering.through {
                Through::Entry => {
                    self.member_device(
                        cert,
                        (&entering.workspace, entering.request_id),
                        &entering.admission,
                    )
                    .await
                }
                Through::Invitation { .. } => None,
            };
            // The operator's kill switch: a paused host admits nobody new. A device of someone it
            // already has in it is not new, and enters as it does at any other time. The person is
            // told the wait a host at its bound asks for, in the mode's own words.
            if member_device.is_none()
                && let Some(refusal) = self.paused_entry_refusal()
            {
                return Entered::Refused(refusal);
            }
            let entered = match (member_device, entering.through) {
                (Some(entered), _) => entered,
                (None, Through::Entry) => {
                    self.entered_by_entry(
                        cert,
                        (
                            &entering.workspace,
                            &entering.name,
                            entering.request_id,
                            &entering.admission,
                        ),
                    )
                    .await
                }
                (None, Through::Invitation { invitation, token }) => {
                    // The keys the entry asks for are the named workspace's group's: an
                    // invitation into another is not this entry's.
                    let names = tilo_workspace_join::invitation_workspace(
                        &invitation,
                        tilo_clock::unix_now_ns(),
                    );
                    if names.ok().map(|workspace| workspace.to_string()).as_deref()
                        != Some(entering.workspace.as_str())
                    {
                        return Entered::Refused(refused(
                            "the invitation is not for the workspace this device enters".to_owned(),
                        ));
                    }
                    if entering.admission.is_empty() {
                        let presented = Presented {
                            invitation,
                            cert: cert.clone(),
                            request_id: entering.request_id,
                        };
                        if let Err(refusal) = self.redeemable(&entering.workspace, &presented).await
                        {
                            return Entered::Refused(refused(refusal));
                        }
                        let through = Through::Invitation {
                            invitation: presented.invitation,
                            token,
                        };
                        return self
                            .sign_on(&entering.workspace, (cert, entering.request_id), through)
                            .await;
                    }
                    entered(
                        self.redeem_on_connection(
                            Presented {
                                invitation,
                                cert: cert.clone(),
                                request_id: entering.request_id,
                            },
                            entering.admission,
                            &entering.name,
                            token.as_deref(),
                        )
                        .await,
                    )
                }
            };
            // The list may also move on while the admission is taken in: it is answered the same.
            if matches!(entered, Entered::Refused(_))
                && self
                    .signed_on_replaced(&asked.entering.workspace, &asked.entering.admission)
                    .await
            {
                let mut entry = asked;
                entry.entering.admission.clear();
                return Admit::enter(self, cert, entry).await;
            }
            if !matches!(entered, Entered::Admitted { .. }) {
                return entered;
            }
            if let Some(access) = access {
                self.key_arrival(&entering.workspace, cert, access).await;
            }
            self.with_host(&entering.workspace, cert, entered).await
        })
    }
}

impl Workspaces {
    /// What a device that asks `workspace`'s entry hears: the workspace lets
    /// it sign its own admission under the entry, hands it an invitation the
    /// workspace holds for it, or takes the admission it signed and lets it
    /// in. No host signs anything for it.
    async fn entered_by_entry(
        &self,
        cert: &DeviceCert,
        (workspace, name, request_id, admission): (&str, &str, [u8; 32], &[Vec<u8>]),
    ) -> Entered {
        if admission.is_empty() {
            return match self.entry(cert, workspace, name).await {
                Ok(Listed::Open) => {
                    self.sign_on(workspace, (cert, request_id), Through::Entry)
                        .await
                }
                Ok(Listed::Invited(issued)) => {
                    let through = Through::Invitation {
                        invitation: issued.signed_invitation,
                        token: None,
                    };
                    self.sign_on(workspace, (cert, request_id), through).await
                }
                Err(refused) => Entered::Refused(refused),
            };
        }
        entered(
            self.admit_entered(cert, workspace, request_id, admission)
                .await,
        )
    }

    /// Whether `workspace` lets `presented`'s device redeem its invitation, as
    /// it stands now: the check the admission the device signs meets when it
    /// comes back ([`Presented::redeem`]), made before the device signs. An
    /// invitation another person holds, one spent under another request or
    /// withdrawn is the workspace's refusal, said once and final, never a
    /// failure of the device's own signing that it asks again after.
    async fn redeemable(&self, workspace: &str, presented: &Presented) -> Result<(), String> {
        let hosted = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let hosted = hosted.lock().await;
        presented
            .redeem(&hosted, self.device_cert(), tilo_clock::unix_now_ns())
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Whether `admission` was signed on a member list `workspace` no longer
    /// holds: one of its changes builds on a change that is neither held here
    /// nor among its own, as when the list moved to a newer base after the
    /// device was sent it. An admission that writes nothing builds on nothing.
    async fn signed_on_replaced(&self, workspace: &str, admission: &[Vec<u8>]) -> bool {
        let changes: Vec<automerge::Change> = admission
            .iter()
            .filter_map(|bytes| automerge::Change::try_from(bytes.as_slice()).ok())
            .collect();
        if changes.is_empty() {
            return false;
        }
        let Ok(hosted) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = hosted.lock().await;
        let own: std::collections::BTreeSet<_> =
            changes.iter().map(automerge::Change::hash).collect();
        changes
            .iter()
            .flat_map(automerge::Change::deps)
            .any(|dep| !own.contains(dep) && !hosted.peer().workspace_holds_change(dep))
    }

    /// What `cert`'s device, which may come into `workspace` by its entry
    /// `request_id`, is answered before it signs its own admission: the
    /// workspace's member list it writes it on, where this host's join service
    /// gives it that list for this entry (its signed address), and how to come
    /// back with it (`through`). The join service gives the list to this device
    /// for this entry for [`ENTERING_DEADLINE`] from now
    /// ([`Self::entry_answer_stands`]).
    ///
    /// [`ENTERING_DEADLINE`]: tilo_server_protocol::entering::ENTERING_DEADLINE
    async fn sign_on(
        &self,
        workspace: &str,
        (cert, request_id): (&DeviceCert, [u8; 32]),
        through: Through,
    ) -> Entered {
        use crate::join_log::GovernanceMessages as _;
        let answer = match self.workspace(workspace).await {
            Ok(hosted) => {
                let hosted = hosted.lock().await;
                // A host with no address of its own for the workspace sends the list in its
                // answer, as it did before it took the list apart.
                let host = match self
                    .transport_hint(&hosted)
                    .map_err(|error| error.to_string())
                    .and_then(|hint| postcard::to_stdvec(&hint).map_err(|error| error.to_string()))
                {
                    Ok(host) => Some(host),
                    Err(error) => {
                        tracing::warn!(%workspace, %error, "this host has no address to give an entering device the member list at; it sends the list in its answer");
                        None
                    }
                };
                let governance = hosted.peer().governance_messages();
                drop(hosted);
                governance.map(|governance| (governance, host))
            }
            Err(error) => Err(error.to_string()),
        };
        match answer {
            Ok((governance, host)) => {
                self.answered_entry(workspace, cert, request_id);
                Entered::Sign {
                    governance,
                    through,
                    host,
                }
            }
            Err(reason) => Entered::Refused(refused(reason)),
        }
    }

    /// Note that this host answered `cert`'s device, asking `workspace`'s entry under
    /// `request_id`, that it may sign its own admission: its join service gives that device the
    /// member list for that entry ([`Self::entry_answer_stands`]) until [`ENTERING_DEADLINE`] from
    /// now. Answers no longer given are let go.
    ///
    /// [`ENTERING_DEADLINE`]: tilo_server_protocol::entering::ENTERING_DEADLINE
    fn answered_entry(&self, workspace: &str, cert: &DeviceCert, request_id: [u8; 32]) {
        let now = tilo_clock::unix_now_ns();
        let deadline = u64::try_from(tilo_server_protocol::entering::ENTERING_DEADLINE.as_nanos())
            .unwrap_or(u64::MAX);
        let mut answered = self.inner.entries_answered.lock_recover();
        answered.retain(|_, (_, until)| *until > now);
        answered.insert(
            (workspace.to_owned(), cert.device_public_key, request_id),
            (cert.clone(), now.saturating_add(deadline)),
        );
    }

    /// Whether this host answered `cert`'s device, asking `workspace`'s entry under `request_id`,
    /// that it may sign its own admission, and that answer still stands at `now`: the device is
    /// given the member list it signs on, as the answer gave it before, and no other device is.
    pub(crate) fn entry_answer_stands(
        &self,
        workspace: &str,
        cert: &DeviceCert,
        request_id: [u8; 32],
        now: u64,
    ) -> bool {
        self.inner
            .entries_answered
            .lock_recover()
            .get(&(workspace.to_owned(), cert.device_public_key, request_id))
            .is_some_and(|(answered, until)| answered == cert && *until > now)
    }

    /// Let `cert`'s person, named `name`, in through `workspace`'s entry: the
    /// invitation it issued them and its one-time token, or why not.
    async fn entry(
        &self,
        cert: &DeviceCert,
        workspace: &str,
        name: &str,
    ) -> Result<super::Listed, EnterRefusal> {
        let wait_list = self.waiting_offer(workspace).await;
        // A key acting for someone the workspace has in it is no device of
        // theirs: the entry would hand it its person's part, and its
        // redemption would hold it unbounded. It comes in by an invitation,
        // which records it within its certificate's scope.
        if !person_device(cert)
            && self
                .member_role(workspace, cert.user_public_key)
                .await
                .is_some()
        {
            return Err(EnterRefusal::Entry {
                retry_after_secs: None,
                refused: crate::workspaces::EntryRefusal::Refused(
                    "an agent's key comes into a workspace by an invitation, within its certificate's scope, not through the entry"
                        .to_owned(),
                )
                .answer_with(wait_list.as_ref()),
            });
        }
        let join = EntryJoin {
            user_public_key: hex::encode(cert.user_public_key),
            display_name: kept(name, MAX_DISPLAY_NAME_CHARS),
        };
        let admitted = self.admit_listed(workspace, &join).await;
        admitted.map_err(|refusal| EnterRefusal::Entry {
            retry_after_secs: match refusal {
                crate::workspaces::EntryRefusal::Full { retry_after_secs } => {
                    Some(retry_after_secs)
                }
                _ => None,
            },
            refused: refusal.answer_with(wait_list.as_ref()),
        })
    }

    /// Whether `entering` is one the removed `cert` may not make: a device the
    /// workspace met and took off its member list comes back by a deliberate
    /// admission — the workspace handed to it again, a ticket or an invitation
    /// — never by presenting the certificate the workspace still holds. An
    /// invitation is that deliberate admission, so the entry it comes through
    /// decides for itself.
    async fn removed_before_entry(&self, cert: &DeviceCert, entering: &Entering) -> bool {
        entering.through == Through::Entry
            && match self.workspace(&entering.workspace).await {
                Ok(hosted) => {
                    let hosted = hosted.lock().await;
                    hosted.peer().governance().removed_from_member_list(cert)
                }
                Err(_) => false,
            }
    }

    /// The refusal a host that admits nobody new gives, in its mode's own
    /// words: a host paused or watch-only admits none. `None` while it admits
    /// joins.
    fn paused_entry_refusal(&self) -> Option<EnterRefusal> {
        let mode = self.mode();
        if mode.allows_joins() {
            return None;
        }
        let said = if mode == Mode::BackSoon {
            "the host is paused; back soon"
        } else {
            "the host is watch-only right now; come back soon"
        };
        Some(EnterRefusal::Entry {
            refused: tilo_server_protocol::directory::EntryRefused {
                code: tilo_server_protocol::directory::EntryRefusalCode::Full,
                error: said.to_owned(),
                ..Default::default()
            },
            retry_after_secs: Some(PAUSED_RETRY_AFTER_SECS),
        })
    }

    /// What `cert`'s device hears when it is a member of `workspace` already,
    /// and the entry keeps nobody out of it: the workspace's own admission,
    /// with what devices may do there, which its changes are decided against, brought up to
    /// date first. `None` for a device the workspace does not admit, and for
    /// one whose person the entry refuses.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the workspace stays locked until its device_access are settled and the device's admission is read from it"
    )]
    async fn member_already(&self, cert: &DeviceCert, workspace: &str) -> Option<Entered> {
        let now = tilo_clock::unix_now_ns();
        let hosted = self.workspace(workspace).await.ok()?;
        let mut hosted = hosted.lock().await;
        // The refusals the entry would answer: a person banned or removed here
        // does not come back in by the admission it gave them before.
        // Read from the workspace's governance, not through this host's own
        // permissions: a server that keeps another person's workspace is no
        // member of it, and lets its members in all the same.
        let policy = hosted.peer().governance().member_policy().ok()?;
        if policy.is_blocked(&hex::encode(cert.user_public_key))
            || hosted.removals.refuses(cert.user_public_key, now)
        {
            return None;
        }
        // The workspace's own admission of this device, never another's: a
        // stranger holds no permissions here.
        hosted
            .peer()
            .permissions(cert.device_public_key, tilo_clock::wall())
            .ok()?;
        // An entry cut off between committing an admission and settling it
        // leaves the device in governance and out of the device_access this
        // workspace decides its changes against: settle before answering, as
        // a device that enters once more does.
        if !self
            .decides_for(hosted.workspace_id(), cert.device_public_key)
            .await
        {
            self.settle(&mut hosted).await.ok()?;
        }
        Some(entered(
            Self::admitted(&hosted, cert.device_public_key, now).ok()?,
        ))
    }

    /// Take `admission`, the row `cert`'s device signed for itself on the
    /// member list ([`tilo_peer_state::own_admission`]), into `hosted`, as
    /// every member takes it: judged under its author, the device; this host
    /// carries it and writes nothing of its own. Settled, so the device is
    /// admitted here from now on.
    ///
    /// The row reaches the workspace's other holders and members as the
    /// device's own change, carried before anything this host writes after
    /// it: this host's later changes build on it, and a holder that lacked it
    /// would ask for this host's whole state, in which every device's row
    /// arrives at once, and each device's row reads as written by the others.
    ///
    /// A device writes its own row only for a person the signed member list
    /// already has: its certificate comes from that person's root, and every
    /// receiver judges the row by the role the list gives them. A server
    /// holding the workspace for someone else carries a member's further
    /// device in this way, and refuses a device whose person the list lacks:
    /// who comes in is the member list's and its owners' to decide.
    ///
    /// # Errors
    ///
    /// The device's person is not on the member list, the row does not let
    /// the device in, or the workspace could not keep or carry it.
    pub(crate) async fn take_own_row(
        &self,
        hosted: &mut crate::workspaces::HostedWorkspace,
        cert: &DeviceCert,
        admission: &[Vec<u8>],
        now: u64,
    ) -> Result<(), String> {
        refuse_unlisted_person(hosted, cert)?;
        let key = self.inner.host.key.clone();
        let mut candidate = hosted.peer().clone();
        if !candidate.admit_own(
            cert,
            admission.to_vec(),
            crate::workspaces::system_time(now),
        )? {
            return Err("the device's own row does not let it in".to_owned());
        }
        let state = hosted.collaboration().clone();
        hosted.keep(
            candidate,
            &key,
            crate::workspaces::system_time(now),
            |_, _| Ok(state),
        )?;
        self.carry_signed(hosted.workspace_id(), cert, admission.to_vec())
            .map_err(|error| format!("the device's own row was not carried: {error}"))?;
        self.settle(hosted).await
    }

    /// Carry `changes`, which `cert`'s device signed and `workspace` took in here, to the
    /// workspace's other devices: live to those linked now, and kept for those that link later.
    /// Taken in from what the device asked of this host, not from its link, they reach the
    /// workspace's members only by this host passing them on.
    ///
    /// # Errors
    /// The changes do not encode, or the workspace could not carry them.
    pub(crate) fn carry_signed(
        &self,
        workspace: tilo_server_protocol::WorkspaceId,
        cert: &DeviceCert,
        changes: Vec<Vec<u8>>,
    ) -> Result<(), String> {
        let row = neighbour_wire::NeighbourMsg::SyncResp {
            changes,
            workspace: workspace.to_string(),
        };
        let body = postcard::to_stdvec(&row).map_err(|error| error.to_string())?;
        self.inner.records.carry(
            workspace,
            cert.device_public_key,
            &crate::workspace_documents::HostCommit { body },
        )?;
        // A workspace kept here for a member serves no link the changes could go out on: they go
        // to the device serving the workspace as its other writes do. Carried alone, they reached
        // that device only with the catch-up of a link made after them, never on a link already up.
        if self.member_link(workspace).is_some() {
            self.forward_member_document(workspace, row);
        }
        Ok(())
    }

    /// Take `admission`, the changes `cert`'s device signed for itself
    /// through `workspace`'s entry, as every member takes them: judged under
    /// their author, the device, while this host carries them and signs
    /// nothing of its own. The entry the guest named must still be the one
    /// the workspace records, so a close or an invitation-only change since
    /// it looked refuses it here; an admission already in the history is
    /// judged by the entry its own place held, never by this one.
    ///
    /// The host's answer: the workspace's admission, or why it refused.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the workspace stays locked from reading the entry until its device is committed and settled"
    )]
    pub async fn admit_entered(
        &self,
        cert: &DeviceCert,
        workspace: &str,
        request_id: [u8; 32],
        admission: &[Vec<u8>],
    ) -> JoinReply {
        let refused = |reason: String| JoinReply::Refused(reason);
        if !crate::workspace_access::person_device(cert) {
            return refused(
                "an agent's key comes into a workspace by an invitation, within its certificate's scope, not through the entry"
                    .to_owned(),
            );
        }
        let now = tilo_clock::unix_now_ns();
        let Ok(state) = self.workspace(workspace).await else {
            return refused("this host holds no such workspace".to_owned());
        };
        let mut hosted = state.lock().await;
        if hosted.admitted_device(request_id) == Some(cert.device_public_key) {
            return Self::admitted(&hosted, cert.device_public_key, now)
                .unwrap_or_else(|error| refused(error.to_string()));
        }
        let entry = hosted.peer().governance().workspace_entry();
        let Some(role) = entry.open_role() else {
            return refused("this workspace's entry does not take people who ask".to_owned());
        };
        let Ok(digest) = tilo_peer_state::entry_digest(&entry) else {
            return refused("the workspace's entry does not read".to_owned());
        };
        if hosted
            .peer()
            .governance()
            .member_policy()
            .is_ok_and(|policy| policy.is_blocked(&hex::encode(cert.user_public_key)))
        {
            return refused("this person is banned from the workspace".to_owned());
        }
        if hosted.removals.refuses(cert.user_public_key, now)
            || hosted.peer().governance().removed_from_member_list(cert)
        {
            return refused(tilo_peer_state::REMOVED_DEVICE_REFUSED.to_owned());
        }
        let key = self.inner.host.key.clone();
        let mut candidate = hosted.peer().clone();
        if let Err(error) = candidate.admit_own(
            cert,
            admission.to_vec(),
            crate::workspaces::system_time(now),
        ) {
            return refused(error);
        }
        let mut collaboration = hosted.collaboration().clone();
        {
            let host = hosted.hosted(self.device_cert());
            if let Err(error) = collaboration.completed_entry(&host, cert, request_id, digest, role)
            {
                return refused(error.to_string());
            }
        }
        if let Err(error) = hosted.keep(
            candidate,
            &key,
            crate::workspaces::system_time(now),
            |_, _| Ok(collaboration),
        ) {
            return refused(error);
        }
        if let Err(error) = self.settle(&mut hosted).await {
            return refused(error);
        }
        Self::admitted(&hosted, cert.device_public_key, now)
            .unwrap_or_else(|error| refused(error.to_string()))
    }

    /// Admit `cert`'s device to `workspace` as a device of its person, who
    /// is a member there already, by `admission`, the row the device signed
    /// itself ([`tilo_peer_state::own_admission::sign_entry`]): the workspace
    /// lists the device under them, so it holds exactly the part its person
    /// holds, and the answer waits until that is retained, as a redemption's
    /// does. A device the workspace does not list yet, or under another
    /// certificate, that sent no row is answered [`Entered::Sign`]. Membership
    /// follows the person, not one device key: a browser tab is a device of
    /// its own, and every further one its person opens comes in this way.
    ///
    /// `None` when this is not for it, and the entry decides as it does for
    /// anyone: a key acting for the person under no grant their root signed
    /// for this workspace ([`crate::workspace_access::granted_agent_key`]),
    /// a person the workspace does not have in it, or
    /// one it banned or removed within the day.
    async fn member_device(
        &self,
        cert: &DeviceCert,
        (workspace, request_id): (&str, [u8; 32]),
        admission: &[Vec<u8>],
    ) -> Option<Entered> {
        if !person_device(cert) && !crate::workspace_access::granted_agent_key(cert, workspace) {
            return None;
        }
        let now = tilo_clock::unix_now_ns();
        if let Err(refusal) = self
            .inner
            .host
            .environments
            .refuse_joining(&cert.device_public_key, now)
        {
            return Some(Entered::Refused(refused(refusal.to_string())));
        }
        let hosted = self.workspace(workspace).await.ok()?;
        let reply = {
            let mut hosted = hosted.lock().await;
            let policy = hosted.peer().governance().member_policy().ok()?;
            let person = hex::encode(cert.user_public_key);
            // A workspace of the person's own names them its owner from the
            // moment it is made, so a device of theirs comes in before any
            // of theirs has entered it.
            if policy.is_blocked(&person)
                || hosted.removals.refuses(cert.user_public_key, now)
                || policy.active_role(&person).is_none()
            {
                return None;
            }
            // A device the workspace met and took off its member list comes back
            // by a deliberate admission, never by presenting the certificate
            // the workspace still holds: it is told so in words.
            if hosted.peer().governance().removed_from_member_list(cert) {
                return Some(Entered::Refused(refused(
                    tilo_peer_state::REMOVED_DEVICE_REFUSED.to_owned(),
                )));
            }
            let listed = hosted.peer().certificates().contains(cert);
            if !listed {
                if admission.is_empty() {
                    drop(hosted);
                    return Some(
                        self.sign_on(workspace, (cert, request_id), Through::Entry)
                            .await,
                    );
                }
                if let Err(error) = self.take_own_row(&mut hosted, cert, admission, now).await {
                    return Some(Entered::Refused(refused(error)));
                }
                tracing::info!(
                    %workspace,
                    person = %person,
                    device = %hex::encode(cert.device_public_key),
                    outcome = "member device admitted",
                    "a member's further device came in through the entry by its own row"
                );
            }
            Self::admitted(&hosted, cert.device_public_key, now)
                .unwrap_or_else(|error| JoinReply::Refused(error.to_string()))
        };
        Some(entered(reply))
    }
}

impl Workspaces {
    /// Hand `workspace`'s channel key holders the request `cert`'s device
    /// made in its entry, as they take every member's. The Welcome it asks
    /// for is kept for the device's subscription, whose replay writes it
    /// first; the entry's answer waits neither
    /// for it nor for the request to be retained, so the key holders commit
    /// it while the answer travels and the device subscribes. A request for
    /// another group than the workspace's own, by another device, or not
    /// signed by it is not handed on.
    async fn key_arrival(
        &self,
        workspace: &str,
        cert: &DeviceCert,
        access: collab_types::MlsAccessRequestV1,
    ) {
        let device = cert.device_public_key;
        if access.device.as_bytes() != &device
            || access.workspace.to_string() != workspace
            || access.verify().is_err()
        {
            tracing::debug!(%workspace, "an entry's channel request was not the device's own for the workspace's group");
            return;
        }
        if self.workspace(workspace).await.is_err() {
            return;
        }
        let request = neighbour_wire::NeighbourMsg::MlsAccessRequest {
            workspace: workspace.to_owned(),
            request: Box::new(access),
            delivery: 0,
        };
        // Retaining the request is the key holders' business, not the
        // answer's: the device is expected, so its replay waits for the
        // Welcome however late the request is taken.
        let workspaces = self.clone();
        let workspace = workspace.to_owned();
        tokio::spawn(async move {
            if let Err(error) = workspaces
                .take_governance(&workspace, device, request, Carried::Unkept)
                .await
            {
                tracing::warn!(%workspace, %error, "an entry's channel request was not taken");
            }
        });
    }

    /// `entered`, with this host's signed address for the workspace, where a
    /// desktop takes it in, and the device listed in the record of the person's
    /// devices where the workspace is their own: a page that places that
    /// workspace and a daemon that settles are listed there as this entry's
    /// device is, so every device of theirs reads it among their own.
    async fn with_host(&self, workspace: &str, cert: &DeviceCert, entered: Entered) -> Entered {
        let Entered::Admitted {
            workspace: uuid,
            workspace_id,
            name,
            role,
            ..
        } = entered
        else {
            return entered;
        };
        crate::workspaces::person_workspace::devices::keep_if_own(self, workspace, cert).await;
        #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
        self.list_entered_agent(workspace_id, cert).await;
        let host = match self.workspace(workspace).await {
            Ok(hosted) => {
                let hint = self.transport_hint(&*hosted.lock().await);
                hint.ok().and_then(|hint| postcard::to_stdvec(&hint).ok())
            }
            Err(_) => None,
        };
        Entered::Admitted {
            workspace: uuid,
            workspace_id,
            name,
            role,
            host,
        }
    }

    /// Name the agent whose key `cert` is in `workspace`'s list of its agents as it enters, on
    /// a device of the agent's person: its next call is judged on that list, which nothing else
    /// on its way in writes. It is the record's own `create-agent`, asked as the person, so an
    /// agent the list names in any state (paused, retired) is left as it is, and another
    /// person's agent is listed only by a device of theirs.
    #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
    async fn list_entered_agent(
        &self,
        workspace: tilo_server_protocol::WorkspaceId,
        cert: &DeviceCert,
    ) {
        let own = self.signing_device().cert.clone();
        let Ok(Some(agent)) = crate::workspace_access::certified_agent(cert) else {
            return;
        };
        let id = workspace.to_string();
        if own.user_public_key != cert.user_public_key
            || !tilo_member_types::is_key_agent(&agent, &cert.device_public_key)
            || self.agent_name(&id, &agent).await.is_some()
        {
            return;
        }
        let mut arguments = serde_json::Map::new();
        arguments.insert("name".into(), cert.device_label.clone().into());
        arguments.insert("id".into(), agent.clone().into());
        arguments.insert("mcp_client".into(), cert.device_label.clone().into());
        let request = tilo_actions::remote::InvokeRequest::plain(
            tilo_actions::remote::RemoteActionTarget::workspace_governance(
                &id,
                tilo_actions::remote::WORKSPACE_AGENT_CREATE,
            ),
            arguments,
        );
        let person = crate::service::local_caller(&own).in_workspace(&id);
        if let Err(error) = self.agents_invoke(workspace, &person, &request).await {
            tracing::warn!(workspace = %id, %agent, %error, "an entering agent is not listed in the workspace's agents");
        }
    }
}

/// The workspace's answer to a proved join, as the session tells it.
fn entered(reply: JoinReply) -> Entered {
    match reply {
        JoinReply::Admitted {
            workspace,
            workspace_id,
            name,
            role,
        } => Entered::Admitted {
            workspace,
            workspace_id,
            name,
            role,
            host: None,
        },
        JoinReply::Refused(reason) => Entered::Refused(refused(reason)),
        JoinReply::Invitation { .. } => Entered::Refused(refused(
            "the workspace answered something other than an admission".to_owned(),
        )),
    }
}

impl Workspaces {
    /// `cert`'s device asking for `entry` here, as a device does on its session: where the host
    /// answers that it may come in once it signs its own admission, `signer` (its key) signs it
    /// ([`tilo_peer_state::own_admission::sign_entry`]) and it asks again, signing again on the
    /// member list answered where it moved on meanwhile, up to
    /// [`SIGN_TRIES`](tilo_server_protocol::entering::SIGN_TRIES) times. The host's last answer.
    ///
    /// # Errors
    /// The key does not sign what the host answered, or the member list kept moving on.
    pub async fn enter_signed_by(
        &self,
        (signer, cert): (&dyn collab_types::signer::DeviceSigner, &DeviceCert),
        mut entry: Entry,
    ) -> Result<Entered, String> {
        use tilo_server_protocol::entering::{KEPT_CHANGING, SIGN_TRIES};
        let mut answered = Admit::enter(self, cert, entry.clone()).await;
        for _ in 0..SIGN_TRIES {
            let Entered::Sign {
                governance,
                through,
                ..
            } = answered
            else {
                return Ok(answered);
            };
            let invitation = match &through {
                Through::Invitation { invitation, .. } => Some(invitation.as_slice()),
                Through::Entry => None,
            };
            let entering = &entry.entering;
            let admission = tilo_peer_state::own_admission::sign_entry(
                &entering.workspace,
                (&governance, &[]),
                (invitation, entering.request_id),
                Some(entering.name.as_str()),
                (cert, signer),
                tilo_clock::wall(),
            )
            .await
            .map_err(|error| error.to_string())?;
            entry.entering.through = through;
            entry.entering.admission = admission;
            answered = Admit::enter(self, cert, entry.clone()).await;
        }
        match answered {
            Entered::Sign { .. } => Err(KEPT_CHANGING.to_owned()),
            answered => Ok(answered),
        }
    }

    /// Bring the key `cert` certifies for an agent of its person into `workspace`, named `name`,
    /// as a further device of its person's comes into one: by the row it signs itself
    /// (`signer`), which the grant its person's root signed for that agent in that workspace
    /// admits, and no invitation of this host's. A computer its person let in may invite nobody,
    /// yet its agent comes in. The workspace records it as that agent, within its certificate's
    /// scope, and a key it lists already is let in as it is.
    ///
    /// # Errors
    /// The key's scope does not reach the workspace, its person is not in it, the workspace does
    /// not let the key in, or the key does not sign.
    pub async fn enter_agent_key(
        &self,
        (signer, cert): (&dyn collab_types::signer::DeviceSigner, &DeviceCert),
        workspace: &str,
        name: &str,
    ) -> Result<(), String> {
        if !crate::workspace_access::granted_agent_key(cert, workspace) {
            return Err("the agent's key is not granted this workspace".to_owned());
        }
        if self
            .member_role(workspace, cert.user_public_key)
            .await
            .is_none()
        {
            return Err("the agent's person is not in this workspace".to_owned());
        }
        let entry = Entry {
            entering: Entering {
                workspace: workspace.to_owned(),
                name: name.to_owned(),
                request_id: rand::random(),
                through: Through::Entry,
                admission: Vec::new(),
            },
            access: None,
            proof: [0; 64],
        };
        match self.enter_signed_by((signer, cert), entry).await? {
            Entered::Admitted { .. } => Ok(()),
            refused => Err(format!(
                "the workspace did not let the agent's key in: {refused:?}"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::SigningKey;
    use tilo_server_protocol::directory::EntryRefusalCode;
    use tilo_server_protocol::entering::{EnterRefusal, Entered, Entering, Entry, Through};
    use tilo_server_protocol::workspaces::{JoinReply, Role};
    use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert, sign_device_cert};

    use crate::handshake::Admit;
    use crate::workspaces::fixtures::{hosting_device, signed_pre_admission_as, test_host};
    use crate::workspaces::mode::HostMode;
    use crate::workspaces::{PreAdmitRequest, Workspaces};

    /// A device `root` certifies with `capabilities`, as the person's own
    /// root signs each tab or computer of theirs.
    fn device_of(root: &SigningKey, capabilities: DeviceCapabilities) -> (SigningKey, DeviceCert) {
        let key = SigningKey::from_bytes(&rand::random());
        let now = tilo_clock::unix_now_ns();
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: key.verifying_key().to_bytes(),
            device_label: "tab".into(),
            capabilities,
            issued_at_ns: now.saturating_sub(1_000_000_000),
            expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
            signature: [0; 64],
            issuer: None,
        };
        sign_device_cert(&mut cert, root).unwrap();
        (key, cert)
    }

    /// `cert`'s device asks to come into `workspace` through its entry, on a
    /// session whose proof the handshake checked.
    async fn through_the_entry(
        workspaces: &Workspaces,
        workspace: &str,
        (key, cert): (&SigningKey, &DeviceCert),
    ) -> Entered {
        workspaces
            .enter_signed(
                (key, cert),
                Entry {
                    entering: Entering {
                        workspace: workspace.to_owned(),
                        name: "Ada".into(),
                        request_id: rand::random(),
                        through: Through::Entry,
                        admission: Vec::new(),
                    },
                    access: None,
                    proof: [0; 64],
                },
            )
            .await
    }

    /// Make `root`'s person a member of `workspace` at `role` with a first
    /// device of theirs, by an invitation its owner pre-admitted them with.
    async fn member_at(
        workspaces: &Workspaces,
        owner: &DeviceCert,
        workspace: &str,
        root: &SigningKey,
        role: Role,
    ) {
        let (first_key, first) = device_of(root, DeviceCapabilities::member());
        let token: [u8; 16] = rand::random();
        let issued = workspaces
            .pre_admit(
                owner,
                PreAdmitRequest {
                    request_id: rand::random(),
                    grant: signed_pre_admission_as(workspace, &token, role),
                    recipient_user_public_key: Some(first.user_public_key),
                    inviter_name: None,
                },
            )
            .await
            .unwrap();
        let reply = workspaces
            .admit_proven(
                issued.signed_invitation,
                (first, &first_key),
                rand::random(),
                "Ada",
                Some(&token),
            )
            .await;
        assert!(
            matches!(reply, JoinReply::Admitted { role: admitted, .. } if admitted == role),
            "{reply:?}"
        );
    }

    async fn role_of(workspaces: &Workspaces, workspace: &str, person: [u8; 32]) -> Option<String> {
        workspaces
            .summary(workspace)
            .await
            .unwrap()
            .members
            .iter()
            .find(|member| member.root() == Some(person) && !member.removed)
            .map(|member| format!("{:?}", member.role))
    }

    /// A person a workspace has in it brings in every further device their
    /// root certifies — a second tab is a device of its own — through the
    /// entry of a workspace that takes strangers by invitation only, and of
    /// one that is not listed at all, at the part they hold there: a
    /// Moderator stays a Moderator, never the listing's default. A stranger
    /// is still turned away from both.
    /// The member list an entry's answer used to carry goes from the host's join service to the
    /// device the entry answered that it may sign itself in, for that entry and while the answer
    /// stands, and to nobody else: not to another device under the entry's id, not to the device
    /// from an endpoint that does not speak for it, not under another entry. A device that holds
    /// the list already is sent only what it lacks, which together with what it holds is the
    /// whole.
    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "one entry's list asked for every way a device may ask it, each refusal named"
    )]
    async fn the_member_list_goes_only_to_the_device_its_entry_answered() {
        use tilo_peer_state::member_list_since;
        use tilo_workspace_join::{
            JoinTransportRequest, JoinTransportResponse, MembershipChallengeRequest,
        };
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let lounge = workspaces.create("Lounge").await.unwrap();
        workspaces
            .found_entry(&lounge.workspace, &owner, |entry| {
                entry.listing = Some(tilo_action_policy::ListingPolicy {
                    description: String::new(),
                    default_role: Role::Viewer,
                });
            })
            .await
            .unwrap();
        let ada = SigningKey::from_bytes(&rand::random());
        let (_, guest) = device_of(&ada, DeviceCapabilities::member());
        let request_id = rand::random();
        let Entered::Sign {
            governance, host, ..
        } = Admit::enter(
            workspaces,
            &guest,
            Entry {
                entering: Entering {
                    workspace: lounge.workspace.clone(),
                    name: "Ada".into(),
                    request_id,
                    through: Through::Entry,
                    admission: Vec::new(),
                },
                access: None,
                proof: [0; 64],
            },
        )
        .await
        else {
            panic!("the open entry asks the guest to sign itself in");
        };
        assert!(host.is_some(), "the answer says where the list is");

        let join = workspaces.join_service();
        let ask = |cert: &DeviceCert, request_id| {
            JoinTransportRequest::EntryList(MembershipChallengeRequest {
                workspace_id: lounge.workspace_id,
                device_cert: cert.clone(),
                request_id,
                delegation: None,
            })
        };
        let now = tilo_clock::unix_now_ns();
        assert_eq!(
            join.answer(guest.device_public_key, ask(&guest, request_id), now)
                .await,
            JoinTransportResponse::EntryList {
                governance: governance.clone()
            },
            "the device the entry answered is given the list"
        );
        let (_, other) = device_of(&ada, DeviceCapabilities::member());
        let lapsed = now.saturating_add(
            u64::try_from(tilo_server_protocol::entering::ENTERING_DEADLINE.as_nanos()).unwrap(),
        );
        for (refused, endpoint, request, at) in [
            (
                "another device under the entry's id",
                other.device_public_key,
                ask(&other, request_id),
                now,
            ),
            (
                "an endpoint that does not speak for the device",
                other.device_public_key,
                ask(&guest, request_id),
                now,
            ),
            (
                "another entry",
                guest.device_public_key,
                ask(&guest, rand::random()),
                now,
            ),
            (
                "once the answer lapsed",
                guest.device_public_key,
                ask(&guest, request_id),
                lapsed,
            ),
        ] {
            assert!(
                matches!(
                    join.answer(endpoint, request, at).await,
                    JoinTransportResponse::Error { .. }
                ),
                "{refused} is refused the list"
            );
        }

        let since = join
            .answer(
                guest.device_public_key,
                JoinTransportRequest::Since {
                    heads: member_list_since::heads(&governance).unwrap(),
                    request: Box::new(ask(&guest, request_id)),
                },
                now,
            )
            .await;
        let JoinTransportResponse::Since { heads, response } = &since else {
            panic!("a request since some heads is answered so: {since:?}");
        };
        assert_eq!(heads, &member_list_since::heads(&governance).unwrap());
        let JoinTransportResponse::EntryList { governance: rest } = response.as_ref() else {
            panic!("the answer is the list: {response:?}");
        };
        let sent: usize = rest.iter().map(Vec::len).sum();
        let whole: usize = governance.iter().map(Vec::len).sum();
        assert!(
            sent < whole / 10,
            "only what the device lacks: {sent} of {whole} bytes"
        );
        let JoinTransportResponse::EntryList { governance: back } =
            member_list_since::received(since, &governance).unwrap()
        else {
            panic!("the answer is the list");
        };
        assert_eq!(
            member_list_since::heads(&back).unwrap(),
            member_list_since::heads(&governance).unwrap()
        );
        server.shutdown().await;
    }

    #[tokio::test]
    async fn a_members_further_device_enters_through_the_entry_at_their_part() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let closed = workspaces.create("Lounge").await.unwrap().workspace;
        workspaces
            .found_entry(&closed, &owner, |entry| {
                entry.listing = Some(tilo_action_policy::ListingPolicy {
                    description: String::new(),
                    default_role: Role::Viewer,
                });
            })
            .await
            .unwrap();
        workspaces
            .found_entry(&closed, &owner, |entry| entry.invitation_only = true)
            .await
            .unwrap();
        let unlisted = workspaces.create("Team").await.unwrap().workspace;

        let ada = SigningKey::from_bytes(&rand::random());
        member_at(workspaces, &owner, &closed, &ada, Role::Moderator).await;
        member_at(workspaces, &owner, &unlisted, &ada, Role::Commenter).await;
        let before = role_of(workspaces, &closed, ada.verifying_key().to_bytes()).await;

        for (workspace, role) in [(&closed, Role::Moderator), (&unlisted, Role::Commenter)] {
            let (tab_key, tab) = device_of(&ada, DeviceCapabilities::member());
            let entered = through_the_entry(workspaces, workspace, (&tab_key, &tab)).await;
            assert!(
                matches!(entered, Entered::Admitted { role: admitted, .. } if admitted == role),
                "{workspace}: {entered:?}"
            );
            // In now, the device enters again as a member's.
            let again = through_the_entry(workspaces, workspace, (&tab_key, &tab)).await;
            assert!(
                matches!(again, Entered::Admitted { role: admitted, .. } if admitted == role),
                "{workspace} again: {again:?}"
            );
        }
        assert_eq!(
            role_of(workspaces, &closed, ada.verifying_key().to_bytes()).await,
            before,
            "the person's part is untouched"
        );

        for workspace in [&closed, &unlisted] {
            let (stranger_key, stranger) = device_of(
                &SigningKey::from_bytes(&rand::random()),
                DeviceCapabilities::member(),
            );
            let entered =
                through_the_entry(workspaces, workspace, (&stranger_key, &stranger)).await;
            assert!(
                matches!(entered, Entered::Refused(_)),
                "{workspace}: {entered:?}"
            );
        }
        server.shutdown().await;
    }

    /// The entry itself, asked for a person an invitation-only workspace has
    /// in it, answers a further device of theirs [`Entered::Sign`]: under the
    /// entry rather than an invitation, the row the device writes itself, which
    /// lets it in at the part its person holds without changing it.
    #[tokio::test]
    async fn an_invitation_only_entry_lets_a_member_in_at_their_part() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let workspace = workspaces.create("Lounge").await.unwrap().workspace;
        workspaces
            .found_entry(&workspace, &owner, |entry| {
                entry.listing = Some(tilo_action_policy::ListingPolicy {
                    description: String::new(),
                    default_role: Role::Viewer,
                });
            })
            .await
            .unwrap();
        workspaces
            .found_entry(&workspace, &owner, |entry| entry.invitation_only = true)
            .await
            .unwrap();
        let ada = SigningKey::from_bytes(&rand::random());
        member_at(workspaces, &owner, &workspace, &ada, Role::Moderator).await;
        let before = role_of(workspaces, &workspace, ada.verifying_key().to_bytes()).await;

        let (tab_key, tab) = device_of(&ada, DeviceCapabilities::member());
        let request_id = rand::random();
        let asked = Entry {
            entering: Entering {
                workspace: workspace.clone(),
                name: "Ada".into(),
                request_id,
                through: Through::Entry,
                admission: Vec::new(),
            },
            access: None,
            proof: [0; 64],
        };
        let Entered::Sign {
            governance,
            through,
            ..
        } = Admit::enter(workspaces, &tab, asked).await
        else {
            panic!("the entry lets a further device of a member sign its own row");
        };
        assert_eq!(
            through,
            Through::Entry,
            "a member's further device signs under the entry, not by an invitation"
        );
        let admission = tilo_peer_state::own_admission::sign_entry(
            &workspace,
            (&governance, &[]),
            (None, request_id),
            Some("Ada"),
            (&tab, &tab_key),
            tilo_clock::wall(),
        )
        .await
        .unwrap();
        let reply = Admit::enter(
            workspaces,
            &tab,
            Entry {
                entering: Entering {
                    workspace: workspace.clone(),
                    name: "Ada".into(),
                    request_id,
                    through,
                    admission,
                },
                access: None,
                proof: [0; 64],
            },
        )
        .await;
        assert!(
            matches!(
                reply,
                Entered::Admitted {
                    role: Role::Moderator,
                    ..
                }
            ),
            "{reply:?}"
        );
        assert_eq!(
            role_of(workspaces, &workspace, ada.verifying_key().to_bytes()).await,
            before
        );
        server.shutdown().await;
    }

    /// A person the workspace banned, or removed, brings no new device in
    /// through the entry; nor does a key acting for a member under a grant
    /// naming no workspace of theirs, which never comes in as the person.
    #[tokio::test]
    async fn a_banned_or_removed_persons_device_and_a_members_agent_stay_out() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let banned = SigningKey::from_bytes(&rand::random());
        let removed = SigningKey::from_bytes(&rand::random());
        let ada = SigningKey::from_bytes(&rand::random());
        for root in [&banned, &removed, &ada] {
            member_at(workspaces, &owner, &workspace, root, Role::Editor).await;
        }
        workspaces
            .change(
                &workspace,
                (&owner, [7; 32]),
                tilo_action_policy::Change::Ban {
                    person: hex::encode(banned.verifying_key().to_bytes()),
                },
            )
            .await
            .unwrap();
        workspaces
            .change(
                &workspace,
                (&owner, [8; 32]),
                tilo_action_policy::Change::RemoveMember {
                    person: hex::encode(removed.verifying_key().to_bytes()),
                },
            )
            .await
            .unwrap();
        for (who, root) in [("banned", &banned), ("removed", &removed)] {
            let (tab_key, tab) = device_of(root, DeviceCapabilities::member());
            let entered = through_the_entry(workspaces, &workspace, (&tab_key, &tab)).await;
            assert!(matches!(entered, Entered::Refused(_)), "{who}: {entered:?}");
        }

        let (agent_key, agent) = device_of(
            &ada,
            DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
        );
        let entered = through_the_entry(workspaces, &workspace, (&agent_key, &agent)).await;
        assert!(matches!(entered, Entered::Refused(_)), "{entered:?}");
        let held = workspaces.workspace(&workspace).await.unwrap();
        assert!(
            held.lock()
                .await
                .peer()
                .permissions(agent.device_public_key, tilo_clock::wall())
                .is_err(),
            "the agent holds nothing here"
        );
        server.shutdown().await;
    }

    /// While the operator's switch pauses the host, nobody new is admitted, and the entry answers
    /// the way a host at its bound does: the person comes back after a wait. A device of someone
    /// the workspace already has in it is not new and enters at their part; back to normal, the
    /// next newcomer walks in.
    #[tokio::test]
    async fn a_paused_host_admits_nobody_new_while_a_members_device_enters() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let workspace = workspaces.create("Lounge").await.unwrap().workspace;
        workspaces
            .found_entry(&workspace, &owner, |entry| {
                entry.listing = Some(tilo_action_policy::ListingPolicy {
                    description: String::new(),
                    default_role: Role::Viewer,
                });
            })
            .await
            .unwrap();
        let ada = SigningKey::from_bytes(&rand::random());
        member_at(workspaces, &owner, &workspace, &ada, Role::Editor).await;

        // The operator pauses the host: a stranger is turned away with the wait a host at its
        // bound asks for.
        workspaces.hold_mode(HostMode::held(
            dir.path().to_owned(),
            crate::workspaces::mode::Mode::SpectatorOnly,
        ));
        let (stranger_key, stranger) = device_of(
            &SigningKey::from_bytes(&rand::random()),
            DeviceCapabilities::member(),
        );
        let refused = through_the_entry(workspaces, &workspace, (&stranger_key, &stranger)).await;
        let Entered::Refused(EnterRefusal::Entry {
            refused: answer,
            retry_after_secs,
        }) = refused
        else {
            panic!("a paused host admits nobody new: {refused:?}");
        };
        assert_eq!(answer.code, EntryRefusalCode::Full);
        assert_eq!(
            retry_after_secs,
            Some(crate::workspaces::mode::PAUSED_RETRY_AFTER_SECS)
        );
        assert!(
            answer.error.contains("watch-only"),
            "a watch-only host says so: {}",
            answer.error
        );

        // Paused entirely, the host says it is paused, not merely watch-only.
        workspaces.hold_mode(HostMode::held(
            dir.path().to_owned(),
            crate::workspaces::mode::Mode::BackSoon,
        ));
        let Entered::Refused(EnterRefusal::Entry {
            refused: answer, ..
        }) = through_the_entry(workspaces, &workspace, (&stranger_key, &stranger)).await
        else {
            panic!("a back-soon host admits nobody new");
        };
        assert!(
            answer.error.contains("paused"),
            "a back-soon host says so: {}",
            answer.error
        );

        // A device of a member is not new: it enters at the part its person holds.
        let (tab_key, tab) = device_of(&ada, DeviceCapabilities::member());
        assert!(
            matches!(
                through_the_entry(workspaces, &workspace, (&tab_key, &tab)).await,
                Entered::Admitted {
                    role: Role::Editor,
                    ..
                }
            ),
            "a member's further device enters while the host is paused"
        );

        // Back to normal, the next newcomer walks in.
        workspaces.hold_mode(HostMode::held(
            dir.path().to_owned(),
            crate::workspaces::mode::Mode::Normal,
        ));
        assert!(
            matches!(
                through_the_entry(workspaces, &workspace, (&stranger_key, &stranger)).await,
                Entered::Admitted { .. }
            ),
            "an unpaused host admits the stranger"
        );
        server.shutdown().await;
    }

    /// An agent's key comes into its workspace by its own row, under its person's root's grant
    /// and no invitation, at its person's own place and never above it: a Viewer's agent edits
    /// nothing, and the key of someone the workspace does not have is refused.
    #[tokio::test]
    async fn an_agents_key_enters_at_its_persons_place_and_never_for_a_stranger() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
        let scope = || {
            DeviceCapabilities::agent_grant(AgentScope::agent_in(
                *id.as_uuid().as_bytes(),
                "scribe",
            ))
        };
        let viewer = SigningKey::from_bytes(&rand::random());
        member_at(workspaces, &owner, &workspace, &viewer, Role::Viewer).await;
        let (agent_key, agent) = device_of(&viewer, scope());
        workspaces
            .enter_agent_key((&agent_key, &agent), &workspace, "Scribe")
            .await
            .expect("the viewer's agent comes in");
        let now = tilo_clock::wall();
        let hosted = workspaces.workspace(&workspace).await.unwrap();
        let hosted = hosted.lock().await;
        let role = hosted.peer().role(&agent.device_public_key, now).unwrap();
        let access = hosted
            .peer()
            .permissions(agent.device_public_key, now)
            .unwrap();
        drop(hosted);
        assert_eq!(
            role,
            collab_types::Role::Viewer,
            "the agent holds its person's place"
        );
        assert!(
            !access.allows(
                &tilo_action_policy::TreePath::workspace(&workspace),
                tilo_action_types::ActionKind::Undoable,
                now
            ),
            "a viewer's agent edits nothing"
        );
        assert!(
            role_of(workspaces, &workspace, viewer.verifying_key().to_bytes())
                .await
                .is_some_and(|role| role.contains("Viewer")),
            "the person keeps their place"
        );
        // The grant is what admits it: the same person's agent granted another workspace is
        // refused at this one's entry.
        let elsewhere = DeviceCapabilities::agent_grant(AgentScope::agent_in(rand::random(), "x"));
        let (other_key, other) = device_of(&viewer, elsewhere);
        assert!(
            matches!(
                through_the_entry(workspaces, &workspace, (&other_key, &other)).await,
                Entered::Refused(_)
            ),
            "an agent granted another workspace is refused here"
        );
        let stranger = SigningKey::from_bytes(&rand::random());
        let (stranger_key, strangers) = device_of(&stranger, scope());
        assert_eq!(
            workspaces
                .enter_agent_key((&stranger_key, &strangers), &workspace, "Scribe")
                .await,
            Err("the agent's person is not in this workspace".to_owned())
        );
        server.shutdown().await;
    }

    /// A device of the person's that the host lets into their own workspace through its entry
    /// is listed with their devices there: the record carries it to every other device of
    /// theirs, and it is what admits the device's windows and that workspace's live session.
    /// The device writes nothing itself: it holds no copy of the workspace yet.
    #[tokio::test]
    async fn a_device_let_in_is_listed_with_the_persons_devices() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let server = test_host(dir.path(), &key, &owner).await;
        let workspaces = server.workspaces();
        let person = SigningKey::from_bytes(&[1; 32]);
        let own = crate::workspaces::person_workspace::found_named_by_the_fixture(workspaces)
            .await
            .expect("the person's own workspace is founded on their server");
        let (phone_key, phone) = device_of(&person, DeviceCapabilities::member());

        let entered = through_the_entry(workspaces, &own, (&phone_key, &phone)).await;
        assert!(
            matches!(entered, Entered::Admitted { .. }),
            "the phone enters the person's own workspace through its entry: {entered:?}"
        );
        let listed =
            crate::workspaces::person_workspace::devices::of(workspaces, &phone.user_public_key)
                .await
                .listed(&phone.user_public_key);
        assert!(
            listed
                .iter()
                .any(|listed| listed.cert.device_public_key == phone.device_public_key),
            "the device the host let into the person's own workspace is listed with their \
             devices: {listed:?}"
        );
        server.shutdown().await;
    }
}
