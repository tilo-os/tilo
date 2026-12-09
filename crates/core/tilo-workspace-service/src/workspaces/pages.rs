//! The workspaces as pages reach them (`/workspaces`, `/invitation`; see
//! [`tilo_server_protocol::workspaces`]), and the redemptions of the devices
//! that enter them on their sessions ([`tilo_server_protocol::entering`]).
//!
//! `/workspaces` is workspace administration with the authorization every action API has
//! ([`Workspaces::authorize`]): the
//! session's device is one of the server's own user, or a member's the
//! workspace's governance lets do what it asks. `/invitation` says what an
//! invitation offers. A redemption is the invitation's own approval of whoever
//! made it, so the device's verified redemption is admitted at once, as at
//! every other action API, or through the queue under the owner's pre-admission
//! token. The
//! addresses left at the entry of a workspace that takes people by invitation
//! are kept with the workspace ([`super::wait_list`]) and listed on their own
//! ([`WorkspacesRequest::WaitList`]).

use std::collections::BTreeSet;

use tilo_action_policy::roles::governance;
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
use tilo_server_protocol::workspaces::{
    DocumentAccess, Inviter, JoinReply, PendingInvite, PreAdmission, Role, ServerEntry,
    WaitListEntry, Workspace, WorkspaceHolder, WorkspacesReply, WorkspacesRequest,
};
use tilo_user_identity::DeviceCert;
use tilo_workspace_join::VerifiedRedemption;

use super::admitting::Admitting;
use super::authority::WorkspaceOp;
use super::collaboration::{InvitedAt, Issuing, SignedAsk, Signing, carried};
use super::hosts::holders_of;
use super::{
    CancelInvitationRequest, CollaborationError, HostedWorkspace, IssueInvitationRequest,
    IssuedInvitation, WorkspaceSummary, Workspaces, system_time,
};
use crate::service_authority::ServiceOperation;
use tilo_actions::remote::{ActionCallError, Caller, Invited};
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;

/// One pre-admission to record: the owner's signed grant and, when the
/// invitation is for one person only, that person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreAdmitRequest {
    /// Caller-chosen idempotency key: the same request again is a retry.
    pub request_id: [u8; 32],
    /// The owner's signed grant.
    pub grant: PreAdmission,
    /// The only person who may redeem the invitation, if restricted.
    pub recipient_user_public_key: Option<[u8; 32]>,
    /// How the invitation names who issued it.
    pub inviter_name: Option<String>,
}

/// A pre-admitted redemption waiting for its workspace's next admission pass,
/// and where its answer goes.
pub(super) struct QueuedAdmission {
    presented: Presented,
    admission: Vec<Vec<u8>>,
    name: String,
    token: Vec<u8>,
    answer: tokio::sync::oneshot::Sender<Result<JoinReply, CollaborationError>>,
}

/// What the card that opens an invitation says of the workspace itself: its
/// name, how many people it has, and the name it shows each of them by.
struct Showing {
    name: String,
    members: usize,
    names: std::collections::BTreeMap<[u8; 32], String>,
}

/// An invitation a device redeems on the connection that carries its entry,
/// on which its host checked the device holds its certificate's key: the
/// device signed keying material exported from that connection
/// ([`tilo_server_protocol::entering`]).
pub(crate) struct Presented {
    pub invitation: Vec<u8>,
    pub cert: DeviceCert,
    pub request_id: [u8; 32],
}

impl Presented {
    /// The device redeeming.
    pub(super) const fn device(&self) -> [u8; 32] {
        self.cert.device_public_key
    }

    /// The workspace the invitation names, read without trusting it: the
    /// redemption is then verified against what that workspace issued.
    fn workspace(&self, now: u64) -> Result<WorkspaceId, CollaborationError> {
        tilo_workspace_join::invitation_workspace(&self.invitation, now)
    }

    /// What the workspace's join receipt keeps of the request, so the same
    /// request again is answered rather than redeemed twice.
    pub(super) fn digest(&self) -> Result<[u8; 32], CollaborationError> {
        super::collaboration::request_digest(&(
            "tilo/redeemed-on-connection/v1",
            &self.invitation,
            self.cert.device_public_key,
            self.request_id,
        ))
    }

    /// The verified redemption, for an invitation `workspace` issued and
    /// still holds redeemable, at the device answering for it.
    pub(super) fn redeem(
        &self,
        workspace: &HostedWorkspace,
        answering: &DeviceCert,
        now: u64,
    ) -> Result<VerifiedRedemption, CollaborationError> {
        workspace.collaboration().redeem_on_connection(
            &workspace.hosted(answering),
            &self.invitation,
            &self.cert,
            self.request_id,
            now,
        )
    }
}

/// `workspace` as a page sees it, with `summary` its people as its
/// governance keeps them, its owner among them, `holders` the holders of it,
/// and `reader` the person the page's device acts for.
fn page_workspace(
    summary: WorkspaceSummary,
    holders: Vec<WorkspaceHolder>,
    reader: [u8; 32],
) -> Workspace {
    let members: Vec<_> = summary
        .members
        .into_iter()
        .map(|mut member| {
            let root = member.root();
            // A person the workspace has not named stays without a name: their device's label
            // names the device, never them.
            // The page shows its reader's own row as theirs, and reads from it
            // what they may do here.
            if root == Some(reader) {
                member = member.claiming_self();
            }
            member
        })
        .collect();
    Workspace {
        workspace: summary.workspace,
        workspace_id: summary.workspace_id,
        name: summary.name,
        generation: summary.generation,
        members,
        holders,
    }
}

fn valid_name(name: &str) -> Result<String, CollaborationError> {
    tilo_user_identity::display_name(name)
        .map(str::to_owned)
        .map_err(|error| CollaborationError::new(error.reason()))
}

/// The name a device joins under: a blank one is none given, so its person stays without a name
/// until they give one; any other must be a display name.
fn joined_name(name: &str) -> Result<String, CollaborationError> {
    if name.trim().is_empty() {
        return Ok(String::new());
    }
    valid_name(name)
}

impl Workspaces {
    /// Answer one `/workspaces` request of `device`, the session's certified
    /// device. A change it asks for is this host's own device's to sign.
    pub async fn page_workspaces(
        &self,
        device: &DeviceCert,
        request: WorkspacesRequest,
    ) -> WorkspacesReply {
        self.page_answer(device, request, None)
            .await
            .and_then(Signing::done)
            .unwrap_or_else(|error| WorkspacesReply::Refused(error.to_string()))
    }

    /// Answer one workspace administration request of `device`, on the
    /// action `caller` asks as, `approved` being its person's yes to the call
    /// it waits in: admitted first as an agent's requests are
    /// ([`Workspaces::admit_page`]), then decided as the workspace each
    /// request names decides it. A host with no workspaces refuses rather than
    /// staying silent. A change the request asks for is the device's to sign: asked without
    /// `signed`, the answer is what it signs on.
    ///
    /// # Errors
    /// Why the request is refused; one an agent's grant leaves to its person
    /// answers [`ActionCallError::ConfirmationRequired`], which the dispatch
    /// keeps as the record they are shown.
    pub async fn answer_administration(
        &self,
        device: &DeviceCert,
        caller: &Caller,
        request: WorkspacesRequest,
        approved: bool,
        signed: Option<Vec<Vec<u8>>>,
    ) -> Result<Signing<WorkspacesReply>, ActionCallError> {
        self.admit_page(device, caller, &request, approved).await?;
        Ok(self
            .page_answer(device, request, signed)
            .await
            .unwrap_or_else(|error| Signing::Done(WorkspacesReply::Refused(error.to_string()))))
    }

    /// [`Self::page_workspaces_inner`], a change the request asks for signed by `device`
    /// ([`Self::govern`]): one to the workspace's roles, or who reads a document.
    pub(super) async fn page_answer(
        &self,
        device: &DeviceCert,
        request: WorkspacesRequest,
        signed: Option<Vec<Vec<u8>>>,
    ) -> Result<Signing<WorkspacesReply>, CollaborationError> {
        let Some(command) = WorkspaceMembershipCommand::of_page_request(&request) else {
            return Ok(Signing::Done(
                self.page_workspaces_inner(device, request).await?,
            ));
        };
        let (workspace, request_id) = match &request {
            WorkspacesRequest::Name { workspace, name } => {
                let ask = SignedAsk {
                    device,
                    request_id: rand::random(),
                    signed,
                };
                return self.name_self(workspace, ask, name).await;
            }
            WorkspacesRequest::EditRoles {
                workspace,
                request_id,
                ..
            }
            | WorkspacesRequest::SetDocumentAccess {
                workspace,
                request_id,
                ..
            } => (workspace, *request_id),
            _ => return Err(CollaborationError::new("not a change a page signs")),
        };
        let ask = SignedAsk {
            device,
            request_id,
            signed,
        };
        Ok(match self.govern(workspace, ask, &command).await? {
            Signing::Sign(facts) => Signing::Sign(facts),
            Signing::Done(_) => Signing::Done(self.page_workspace(workspace, device).await?),
        })
    }

    async fn page_document_access(
        &self,
        workspace: &str,
        device: &DeviceCert,
        now: u64,
    ) -> Result<DocumentAccess, CollaborationError> {
        let state = self.workspace(workspace).await?;
        let workspace = state.lock().await;
        let peer = workspace.peer();
        let at = system_time(now);
        let member = peer.permissions(device.device_public_key, at)?;
        member
            .policy
            .check_action(
                &member.authority(),
                governance::GRANT,
                &tilo_action_policy::Context::at_time(at),
                false,
            )
            .map_err(|refusal| CollaborationError::new(refusal.to_string()))?;
        let documents: BTreeSet<_> = peer
            .records()
            .into_iter()
            .filter_map(|(app, document)| {
                let document = collab_types::document_access_target(&app, &document)?.to_owned();
                peer.check_document_read(device.device_public_key, &app, &document, at)
                    .is_ok()
                    .then_some((app, document))
            })
            .collect();
        drop(peer);
        drop(workspace);
        let documents: Vec<_> = documents.into_iter().collect();
        let documents = collab_types::document_access_scopes(&member.policy, &documents, []);
        let rules = collab_types::document_access_rules(&member.policy, &documents);
        Ok(DocumentAccess { documents, rules })
    }

    async fn page_workspaces_inner(
        &self,
        device: &DeviceCert,
        request: WorkspacesRequest,
    ) -> Result<WorkspacesReply, CollaborationError> {
        let now = tilo_clock::unix_now_ns();
        Ok(match request {
            WorkspacesRequest::List => self.page_list(device, now).await?,
            WorkspacesRequest::Create { name } => self.page_create(device, &name, now).await?,
            WorkspacesRequest::Place { workspace, name } => {
                self.page_place(device, &workspace, &name, now).await?
            }
            request @ (WorkspacesRequest::Invite { .. }
            | WorkspacesRequest::Cancel { .. }
            | WorkspacesRequest::Pending { .. }
            | WorkspacesRequest::WaitList { .. }
            | WorkspacesRequest::Unlist { .. }
            | WorkspacesRequest::MailInvite { .. }) => {
                self.page_invitations(device, request, now).await?
            }
            WorkspacesRequest::DocumentAccess { workspace } => WorkspacesReply::DocumentAccess(
                self.page_document_access(&workspace, device, now).await?,
            ),
            WorkspacesRequest::PreAdmit {
                request_id,
                grant,
                inviter_name,
            } => {
                self.page_pre_admit(device, request_id, grant, inviter_name)
                    .await?
            }
            WorkspacesRequest::Notices { workspace } => {
                self.page_notices(&workspace, device, now).await?
            }
            WorkspacesRequest::Permits { workspace, node } => {
                WorkspacesReply::Permits(self.page_permits(&workspace, device, &node).await?)
            }
            WorkspacesRequest::RetiredShare | WorkspacesRequest::RetiredUnshare => {
                WorkspacesReply::Refused(
                    "a page shares part of a workspace with `grant.set`".into(),
                )
            }
            // The changes a page signs itself ([`Self::page_answer`]).
            WorkspacesRequest::EditRoles { .. }
            | WorkspacesRequest::SetDocumentAccess { .. }
            | WorkspacesRequest::Name { .. } => {
                return Err(CollaborationError::new("the change is the page's to sign"));
            }
            WorkspacesRequest::Servers { workspace } => {
                self.page_servers(device, &workspace).await?
            }
            WorkspacesRequest::Delete { workspace } => self.page_delete(device, &workspace).await?,
        })
    }

    /// A page's invitations to a workspace, its wait list, and what it does
    /// with them.
    async fn page_invitations(
        &self,
        device: &DeviceCert,
        request: WorkspacesRequest,
        now: u64,
    ) -> Result<WorkspacesReply, CollaborationError> {
        Ok(match request {
            WorkspacesRequest::Invite {
                workspace,
                request_id,
                role,
                expires_at_ns,
                inviter_name,
                wait_list_entry,
                recipient,
                administrator,
            } => {
                let request = IssueInvitationRequest {
                    request_id,
                    role,
                    recipient_user_public_key: recipient,
                    invitee_name: None,
                    expires_at_ns,
                    inviter_name,
                };
                self.page_invitation(&workspace, device, request, administrator, wait_list_entry)
                    .await?
            }
            WorkspacesRequest::Cancel {
                workspace,
                request_id,
                invite_id,
            } => {
                self.cancel(
                    &workspace,
                    device,
                    CancelInvitationRequest {
                        request_id,
                        invite_id,
                    },
                )
                .await?;
                self.page_pending(&workspace, device).await?
            }
            WorkspacesRequest::Pending { workspace } => {
                self.page_pending(&workspace, device).await?
            }
            WorkspacesRequest::WaitList { workspace } => {
                WorkspacesReply::WaitList(self.wait_list(&workspace, device, now).await?)
            }
            WorkspacesRequest::Unlist {
                workspace,
                request_id,
            } => {
                self.unlist(&workspace, device, request_id, now).await?;
                WorkspacesReply::WaitList(self.wait_list(&workspace, device, now).await?)
            }
            WorkspacesRequest::MailInvite {
                workspace,
                wait_list_entry,
                link,
            } => {
                self.mail_invite(&workspace, device, wait_list_entry, link, now)
                    .await?;
                WorkspacesReply::WaitList(self.wait_list(&workspace, device, now).await?)
            }
            _ => return Err(CollaborationError::new("not an invitation")),
        })
    }

    /// The workspace's admission notices, for a device that may invite.
    async fn page_notices(
        &self,
        workspace: &str,
        device: &DeviceCert,
        now: u64,
    ) -> Result<WorkspacesReply, CollaborationError> {
        let workspace = self.workspace(workspace).await?;
        let workspace = workspace.lock().await;
        self.authorize(
            device,
            Some(&workspace),
            WorkspaceOp::Govern(governance::ADD_MEMBER),
            now,
        )?;
        Ok(WorkspacesReply::Notices(workspace.admissions.notices()))
    }

    /// Name `ask`'s person `name`, asked in `workspace`: the name they go by there and in every
    /// other workspace kept here that their device is a member of, each a change the device signs
    /// in turn. Once every one took it, the name is kept with their profile, which every device of
    /// theirs reads.
    pub(crate) async fn name_self(
        &self,
        workspace: &str,
        ask: SignedAsk<'_>,
        name: &str,
    ) -> Result<Signing<WorkspacesReply>, CollaborationError> {
        let device = ask.device;
        let name = valid_name(name)?;
        let now = tilo_clock::unix_now_ns();
        if !self.names_themself(workspace, device, None, now).await? {
            return Err(CollaborationError::new(
                "only a person names themself, in a workspace they are a member of",
            ));
        }
        let named_in: Vec<String> = std::iter::once(workspace.to_owned())
            .chain(
                self.inner
                    .workspaces
                    .keys()
                    .into_iter()
                    .filter(|other| other != workspace),
            )
            .collect();
        let command = WorkspaceMembershipCommand::NameSelf { name: name.clone() };
        let mut signed = ask.signed;
        for named in &named_in {
            if !self.names_themself(named, device, Some(&name), now).await? {
                continue;
            }
            let ask = SignedAsk {
                device,
                request_id: ask.request_id,
                signed: signed.take(),
            };
            if let Signing::Sign(facts) = self.govern(named, ask, &command).await? {
                return Ok(Signing::Sign(facts));
            }
        }
        self.keep_person_name(device.user_public_key, &name)?;
        Ok(Signing::Done(WorkspacesReply::Named))
    }

    /// Run `ask`'s person's own work on the device whose key is `device` again (`runs`), or run
    /// none of it there, asked in `workspace`: said there and in every other workspace kept here
    /// that their asking device is a member of, each a change that device signs in turn. Every
    /// host of each workspace reads the person's say from its own copy, whoever's device it is
    /// ([`crate::work`]). Answers how many workspaces the say changed.
    pub(crate) async fn set_device_work(
        &self,
        workspace: &str,
        ask: SignedAsk<'_>,
        device: &str,
        runs: bool,
    ) -> Result<Signing<usize>, CollaborationError> {
        let asking = ask.device;
        let person = hex::encode(asking.user_public_key);
        let key: [u8; 32] = hex::decode(device.trim())
            .ok()
            .and_then(|key| key.try_into().ok())
            .ok_or_else(|| CollaborationError::new(format!("{device} is no device's key")))?;
        let now = tilo_clock::unix_now_ns();
        if !self.names_themself(workspace, asking, None, now).await? {
            return Err(CollaborationError::new(
                "only a person says where their own work runs, in a workspace they are a member of",
            ));
        }
        let said_in: Vec<String> = std::iter::once(workspace.to_owned())
            .chain(
                self.inner
                    .workspaces
                    .keys()
                    .into_iter()
                    .filter(|other| other != workspace),
            )
            .collect();
        let command = WorkspaceMembershipCommand::Member {
            change: tilo_action_policy::Change::SetDeviceWork {
                person: person.clone(),
                device: hex::encode(key),
                runs,
            },
        };
        let mut signed = ask.signed;
        let mut changed = 0_usize;
        for said in &said_in {
            let differs = self
                .policy_of(said)
                .await
                .is_some_and(|policy| policy.excludes_work(&person, &key) == runs);
            if !differs || !self.names_themself(said, asking, None, now).await? {
                continue;
            }
            let ask = SignedAsk {
                device: asking,
                request_id: ask.request_id,
                signed: signed.take(),
            };
            if let Signing::Sign(facts) = self.govern(said, ask, &command).await? {
                return Ok(Signing::Sign(facts));
            }
            changed = changed.saturating_add(1);
        }
        Ok(Signing::Done(changed))
    }

    /// Whether `device` names its own person in `workspace`, one they are a member of through
    /// it, and, given `name`, calls them something else there now. An agent's grant, a stand-in
    /// and a bot act as members of their own: they never name the person they act for.
    async fn names_themself(
        &self,
        workspace: &str,
        device: &DeviceCert,
        name: Option<&str>,
        now: u64,
    ) -> Result<bool, CollaborationError> {
        let person = hex::encode(device.user_public_key);
        let state = self.workspace(workspace).await?;
        let workspace = state.lock().await;
        let at = system_time(now);
        let theirs = !device.capabilities.stand_in
            && workspace
                .peer()
                .permissions(device.device_public_key, at)
                .is_ok_and(|member| {
                    !member.acting.delegated() && member.person_id() == Some(person.as_str())
                });
        let members = workspace
            .peer()
            .governance()
            .member_list(at)
            .map_err(CollaborationError::new)?
            .members;
        drop(workspace);
        Ok(theirs
            && members.iter().any(|member| {
                member.root() == Some(device.user_public_key)
                    && !member.removed
                    && name.is_none_or(|name| member.name != name)
            }))
    }

    /// Whether `device`'s person may make an undoable change at `node` of
    /// `workspace`, decided as their writes there are.
    async fn page_permits(
        &self,
        workspace: &str,
        device: &DeviceCert,
        node: &str,
    ) -> Result<bool, CollaborationError> {
        let node: tilo_action_policy::TreePath = node
            .parse()
            .map_err(|_| CollaborationError::new("not a node of the workspace's tree"))?;
        let state = self.workspace(workspace).await?;
        let hosted = state.lock().await;
        if node.workspace_id() != Some(hosted.workspace()) {
            return Err(CollaborationError::new("the node is not in this workspace"));
        }
        let now = system_time(tilo_clock::unix_now_ns());
        let member = hosted.peer().permissions(device.device_public_key, now)?;
        drop(hosted);
        Ok(member.allows(&node, tilo_action_types::ActionKind::Undoable, now))
    }

    /// A page listing the servers keeping a workspace, the one the workspace
    /// was made on first. Choosing them is the owner's, on a device of theirs
    /// that keeps their identity (`workspace/servers#add`): a server never
    /// signs which servers keep a workspace.
    async fn page_servers(
        &self,
        device: &DeviceCert,
        workspace: &str,
    ) -> Result<WorkspacesReply, CollaborationError> {
        // Which servers keep a workspace is its owner's to read, as the
        // workspace's own `server.*` actions decide it.
        let chooses = {
            let hosted = self.workspace(workspace).await?;
            let hosted = hosted.lock().await;
            Self::chooses_servers(&hosted, device)
        };
        if !chooses {
            return Err(CollaborationError::new(
                "only the workspace's owner chooses the servers that keep it",
            ));
        }
        let servers = self
            .keeping_devices(workspace)
            .await
            .map_err(CollaborationError::new)?;
        Ok(WorkspacesReply::Servers(
            servers
                .into_iter()
                .map(|server| ServerEntry {
                    device: server.device,
                    person: server.person,
                    label: server.label,
                    here: server.here,
                })
                .collect(),
        ))
    }

    /// A page's deletion of `workspace`, a workspace of the calling device's
    /// person with nobody else in it: final, with everything this server keeps
    /// of it. Whose a workspace is, `delete` answers, by the owner its
    /// governance names; a page asks only what the device is shown first, so a
    /// call that may not delete wakes nothing and its people are never counted.
    async fn page_delete(
        &self,
        device: &DeviceCert,
        workspace: &str,
    ) -> Result<WorkspacesReply, CollaborationError> {
        let person = device.user_public_key;
        let theirs = if self.lists_to(device, workspace) {
            self.owner_of(workspace, true)
                .await
                .map_err(CollaborationError::new)?
                .is_some_and(|owner| owner == person)
        } else {
            false
        };
        if !theirs {
            return Err(CollaborationError::new(
                tilo_server_protocol::workspaces::AdminRefusal::NotYourOwn.to_reason(),
            ));
        }
        {
            let hosted = self.workspace(workspace).await?;
            let hosted = hosted.lock().await;
            if self.people(&hosted).people() > 1 {
                return Err(CollaborationError::new("other people are in the workspace"));
            }
        }
        self.delete(workspace, person, None)
            .await
            .map_err(CollaborationError::new)?;
        Ok(WorkspacesReply::Deleted)
    }

    /// A page's pre-admission: an invitation anyone holding the token may
    /// redeem.
    async fn page_pre_admit(
        &self,
        device: &DeviceCert,
        request_id: [u8; 32],
        grant: PreAdmission,
        inviter_name: Option<String>,
    ) -> Result<WorkspacesReply, CollaborationError> {
        let request = PreAdmitRequest {
            request_id,
            grant,
            recipient_user_public_key: None,
            inviter_name,
        };
        let issued = self.pre_admit(device, request).await?;
        Ok(WorkspacesReply::Invitation {
            invite_id: issued.invite_id,
            signed_invitation: issued.signed_invitation,
        })
    }

    /// Issue the single-use invitation of the owner's grant and record the
    /// grant with it. With a recipient, only that person can redeem it.
    ///
    /// # Errors
    ///
    /// Refuses non-administrators, grants the workspace's owner did not sign,
    /// and a full grant table.
    pub async fn pre_admit(
        &self,
        device: &DeviceCert,
        request: PreAdmitRequest,
    ) -> Result<IssuedInvitation, CollaborationError> {
        let PreAdmitRequest {
            request_id,
            grant,
            recipient_user_public_key,
            inviter_name,
        } = request;
        grant.verify()?;
        let workspace = grant.workspace.clone();
        let request = IssueInvitationRequest {
            request_id,
            role: grant.role,
            recipient_user_public_key,
            invitee_name: None,
            expires_at_ns: grant.expires_at_ns,
            inviter_name,
        };
        let at = InvitedAt::Here(self.invitation_addr().await);
        self.issue_from(
            &workspace,
            device,
            (request, false),
            Issuing::PreAdmitted(grant),
            at,
        )
        .await
    }

    async fn page_create(
        &self,
        device: &DeviceCert,
        name: &str,
        now: u64,
    ) -> Result<WorkspacesReply, CollaborationError> {
        self.authorize(
            device,
            None,
            WorkspaceOp::Host(ServiceOperation::CreateWorkspace),
            now,
        )?;
        let created = self.create(name).await?;
        self.page_workspace(&created.workspace, device).await
    }

    /// Host `workspace` here unless this host does, created as `name`. The
    /// device lists itself there on its entry, signing its own row; this host
    /// signs nothing for it.
    async fn page_place(
        &self,
        device: &DeviceCert,
        workspace: &str,
        name: &str,
        now: u64,
    ) -> Result<WorkspacesReply, CollaborationError> {
        self.authorize(
            device,
            None,
            WorkspaceOp::Host(ServiceOperation::CreateWorkspace),
            now,
        )?;
        if !self.inner.workspaces.contains_key(workspace)
            && let Err(error) = self.create_workspace_keeping_its_apps(name, workspace).await
            // Another device of the person placed it meanwhile.
            && !self.inner.workspaces.contains_key(workspace)
        {
            return Err(error.into());
        }
        // A device of the person's asking the host that keeps their own workspace to place it:
        // the record of their devices there lists it as every device of theirs is listed, so the
        // record carries it to the rest. The certificate is the one the host verified for the
        // request, and the write is the host's own, as a daemon's is where it keeps the record.
        super::person_workspace::devices::keep_if_own(self, workspace, device).await;
        self.page_workspace(workspace, device).await
    }

    async fn page_list(
        &self,
        device: &DeviceCert,
        now: u64,
    ) -> Result<WorkspacesReply, CollaborationError> {
        self.authorize(
            device,
            None,
            WorkspaceOp::Host(ServiceOperation::ListWorkspaces),
            now,
        )?;
        let workspaces = self.inner.workspaces.values();
        let mut listed = Vec::with_capacity(workspaces.len());
        for workspace in workspaces {
            let workspace = workspace.lock().await;
            if !self.lists_to(device, workspace.workspace()) {
                continue;
            }
            let summary = self.people(&workspace);
            let holders = holders_of(&workspace.peer().governance().keeping_devices());
            drop(workspace);
            listed.push(page_workspace(summary, holders, device.user_public_key));
        }
        Ok(WorkspacesReply::Workspaces(listed))
    }

    /// Issue the invitation `request` asks, as a page asks it.
    async fn page_invitation(
        &self,
        workspace: &str,
        device: &DeviceCert,
        request: IssueInvitationRequest,
        administrator: bool,
        wait_list_entry: Option<[u8; 32]>,
    ) -> Result<WorkspacesReply, CollaborationError> {
        let issued = self
            .issue_for(workspace, device, request, administrator, wait_list_entry)
            .await?;
        Ok(WorkspacesReply::Invitation {
            invite_id: issued.invite_id,
            signed_invitation: issued.signed_invitation,
        })
    }

    /// Issue the invitation `request` asks; for the wait-list entry
    /// `wait_list_entry`, noted on it, so it shows as invited and leaves the
    /// list once someone joins with it.
    pub(super) async fn issue_for(
        &self,
        workspace: &str,
        device: &DeviceCert,
        request: IssueInvitationRequest,
        administrator: bool,
        wait_list_entry: Option<[u8; 32]>,
    ) -> Result<IssuedInvitation, CollaborationError> {
        let with = wait_list_entry.map_or(Issuing::Alone, Issuing::WaitListed);
        let at = InvitedAt::Here(self.invitation_addr().await);
        self.issue_from(workspace, device, (request, administrator), with, at)
            .await
    }

    async fn page_workspace(
        &self,
        workspace: &str,
        device: &DeviceCert,
    ) -> Result<WorkspacesReply, CollaborationError> {
        let workspace = self.workspace(workspace).await?;
        let workspace = workspace.lock().await;
        let summary = self.people(&workspace);
        let holders = holders_of(&workspace.peer().governance().keeping_devices());
        drop(workspace);
        Ok(WorkspacesReply::Workspace(page_workspace(
            summary,
            holders,
            device.user_public_key,
        )))
    }

    async fn page_pending(
        &self,
        workspace: &str,
        device: &DeviceCert,
    ) -> Result<WorkspacesReply, CollaborationError> {
        Ok(WorkspacesReply::Pending(
            self.pending(workspace, device)
                .await?
                .into_iter()
                .map(|invitation| PendingInvite {
                    invite_id: invitation.invite_id,
                    role: invitation.role,
                    expires_at_ns: invitation.expires_at_ns,
                    recipient: invitation.recipient_user_public_key,
                    invitee_name: invitation.invitee_name,
                    administrator: invitation.administrator,
                })
                .collect(),
        ))
    }

    /// The addresses left at `workspace`'s entry, oldest first, for someone the
    /// workspace lets invite.
    pub(super) async fn wait_list(
        &self,
        workspace: &str,
        device: &DeviceCert,
        now: u64,
    ) -> Result<Vec<WaitListEntry>, CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        self.authorize(
            device,
            Some(&hosted),
            WorkspaceOp::Govern(governance::ADD_MEMBER),
            now,
        )?;
        // Whoever joined by a way that did not take them off already.
        hosted.forget_joined_wait_list();
        Ok(hosted.wait_list.entries(now))
    }

    /// Take the address `request_id` off `workspace`'s wait list, for someone the
    /// workspace lets invite.
    pub(super) async fn unlist(
        &self,
        workspace: &str,
        device: &DeviceCert,
        request_id: [u8; 32],
        now: u64,
    ) -> Result<(), CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        self.authorize(
            device,
            Some(&hosted),
            WorkspaceOp::Govern(governance::ADD_MEMBER),
            now,
        )?;
        if !hosted
            .wait_list
            .remove(request_id, now)
            .map_err(CollaborationError::new)?
        {
            return Err(CollaborationError::new("no such address on the wait list"));
        }
        drop(hosted);
        tracing::info!(%workspace, "an address was taken off the wait list");
        Ok(())
    }

    /// Mail the invitation `link` to the confirmed wait-list entry
    /// `request_id` of `workspace`, for someone the workspace lets invite, once the
    /// server sends mail ([`Workspaces::mail_wait_list`]).
    pub(super) async fn mail_invite(
        &self,
        workspace: &str,
        device: &DeviceCert,
        request_id: [u8; 32],
        link: String,
        now: u64,
    ) -> Result<(), CollaborationError> {
        let Some((entry_url, mail)) = self.inner.entry.mail.get() else {
            return Err(CollaborationError::new("this entry sends no mail"));
        };
        if !tilo_server_protocol::workspaces::invitation_on_entry(entry_url, &link) {
            return Err(CollaborationError::new(
                "only an invitation on this entry is mailed",
            ));
        }
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        self.authorize(
            device,
            Some(&hosted),
            WorkspaceOp::Govern(governance::ADD_MEMBER),
            now,
        )?;
        let (to, removal) = hosted
            .wait_list
            .mail_invite(request_id, now)
            .map_err(CollaborationError::new)?
            .map_err(CollaborationError::new)?;
        // The invitation says who asked the person in, by the name the workspace shows them by.
        let inviter = self
            .member_name_by_root(&hosted, device.user_public_key)
            .unwrap_or_default();
        drop(hosted);
        let (queued, accepted) = tokio::sync::oneshot::channel();
        let sent = mail
            .send(super::WaitListMail {
                queued,
                to,
                link,
                inviter,
                removal,
            })
            .is_ok();
        let accepted = if sent {
            match tokio::time::timeout(std::time::Duration::from_secs(10), accepted).await {
                Ok(Ok(queued)) => Some(queued),
                Ok(Err(_)) | Err(_) => None,
            }
        } else {
            Some(false)
        };
        if accepted == Some(false) {
            use sha2::Digest as _;
            let mut hosted = self.workspace(workspace).await?.lock_owned().await;
            hosted
                .wait_list
                .mail_failed(
                    sha2::Sha256::digest(removal).into(),
                    tilo_clock::unix_now_ns(),
                )
                .map_err(CollaborationError::new)?;
            drop(hosted);
            return Err(CollaborationError::new(
                "the entry did not accept the invitation mail",
            ));
        }
        if accepted.is_none() {
            // Acceptance can precede a lost acknowledgement. Keep the
            // reservation so an uncertain outcome cannot duplicate mail.
            return Err(CollaborationError::new(
                "invitation mail acceptance is uncertain; it may already be queued",
            ));
        }
        tracing::info!(%workspace, "an invitation was queued for an address on the wait list");
        Ok(())
    }

    /// Keep the request of someone who asked at `workspace`'s entry without an
    /// invitation, to be invited at `contact` (an address
    /// [`tilo_server_protocol::workspaces::contact_address`] accepts), while the
    /// workspace keeps fewer than `max`. Whoever may invite sees it on the workspace's
    /// wait list until it leaves it, once confirmed; whoever holds the
    /// secret whose SHA-256 is `secrets.removal` takes it off
    /// ([`Self::leave_wait_list`]), and the one whose SHA-256 is
    /// `secrets.confirm` confirms it ([`Self::confirm_wait_list`]).
    ///
    /// # Errors
    ///
    /// Not an address, the workspace is unknown, or its wait list could not be
    /// written.
    pub async fn wait(
        &self,
        workspace: &str,
        contact: &str,
        secrets: super::WaitListSecrets,
        language: &str,
        max: usize,
    ) -> Result<super::WaitListed, CollaborationError> {
        let contact = tilo_server_protocol::workspaces::contact_address(contact)
            .map_err(CollaborationError::new)?;
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        let kept = hosted
            .wait_list
            .keep(&contact, secrets, language, tilo_clock::unix_now_ns(), max)
            .map_err(CollaborationError::new)?;
        drop(hosted);
        tracing::info!(%workspace, outcome = ?kept, "a request was left at the entry");
        Ok(kept)
    }

    /// Confirm the request whose confirmation secret has the SHA-256
    /// `confirm` on `workspace`'s wait list: whether one had it.
    ///
    /// # Errors
    ///
    /// The workspace is unknown, or its wait list could not be written.
    pub async fn confirm_wait_list(
        &self,
        workspace: &str,
        confirm: [u8; 32],
    ) -> Result<bool, CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        let confirmed = hosted
            .wait_list
            .confirm(confirm, tilo_clock::unix_now_ns())
            .map_err(CollaborationError::new)?;
        drop(hosted);
        if confirmed {
            tracing::info!(%workspace, "an address on the wait list was confirmed");
        }
        Ok(confirmed)
    }

    /// Where the request whose removal secret has the SHA-256 `removal`
    /// stands on `workspace`'s wait list, for whoever left it.
    ///
    /// # Errors
    ///
    /// The workspace is unknown.
    pub async fn wait_list_state(
        &self,
        workspace: &str,
        removal: [u8; 32],
    ) -> Result<tilo_server_protocol::operator::WaitListStatus, CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        hosted.forget_joined_wait_list();
        Ok(hosted.wait_list.state(removal, tilo_clock::unix_now_ns()))
    }

    /// Forget the addresses on `workspace`'s wait list that were not confirmed
    /// in time.
    ///
    /// # Errors
    ///
    /// The workspace is unknown, or its wait list could not be written.
    pub async fn expire_wait_list(&self, workspace: &str) -> Result<(), CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        let expired = hosted
            .wait_list
            .expire(tilo_clock::unix_now_ns())
            .map_err(CollaborationError::new)?;
        drop(hosted);
        if expired > 0 {
            tracing::info!(%workspace, expired, "unconfirmed addresses left the wait list");
        }
        Ok(())
    }

    /// Take the request whose removal secret has the SHA-256 `removal` off
    /// `workspace`'s wait list, for whoever left it. Answers alike whether or not
    /// one had that secret, so the answer tells nobody what is listed; where
    /// to tell the address it left comes back only to whoever runs the workspace,
    /// once the address had been confirmed.
    ///
    /// # Errors
    ///
    /// The workspace is unknown, or its wait list could not be written.
    pub async fn leave_wait_list(
        &self,
        workspace: &str,
        removal: [u8; 32],
    ) -> Result<Option<super::Mailbox>, CollaborationError> {
        self.leave_wait_list_for_operator(workspace, removal)
            .await
            .map(|(told, _)| told)
    }

    /// Remove an entry for the private entry operator, returning its stable
    /// contact digest for cancelling mail even when it was not confirmed.
    /// Neither this digest nor the mailbox belongs in a public response.
    ///
    /// # Errors
    /// The workspace is unknown, or its wait list could not be written.
    pub async fn leave_wait_list_for_operator(
        &self,
        workspace: &str,
        removal: [u8; 32],
    ) -> Result<(Option<super::Mailbox>, Option<[u8; 32]>), CollaborationError> {
        let hosted = self.workspace(workspace).await?;
        let mut hosted = hosted.lock().await;
        let now = tilo_clock::unix_now_ns();
        let contact = hosted.wait_list.removal_contact(removal, now);
        let told = hosted
            .wait_list
            .leave(removal, now)
            .map_err(CollaborationError::new)?;
        drop(hosted);
        if contact.is_some() {
            tracing::info!(%workspace, "someone took their address off the wait list");
        }
        Ok((told, contact))
    }

    /// What `invitation` offers: its workspace, the part it grants, who sent
    /// it and how many people are there; or why this host would not honour
    /// it.
    pub async fn inspect_invitation(&self, invitation: &[u8]) -> JoinReply {
        self.inspected(invitation)
            .await
            .unwrap_or_else(|error| JoinReply::Refused(error.to_string()))
    }

    async fn inspected(&self, invitation: &[u8]) -> Result<JoinReply, CollaborationError> {
        let now = tilo_clock::unix_now_ns();
        let workspace_id = tilo_workspace_join::invitation_workspace(invitation, now)?;
        // Read without the workspace's lock: the card answers at once, however
        // long the workspace stays taken by what it is in the middle of.
        let reading = self
            .reading(workspace_id)
            .await
            .ok_or_else(|| CollaborationError::new("this device does not have that workspace"))?;
        let issued = reading.invitations.now();
        let invite_id = *blake3::hash(invitation).as_bytes();
        let join = crate::join_log::honourable(
            issued.offer(invite_id),
            &self.revocations(),
            invitation,
            now,
        )?;
        let showing = self.showing(&reading);
        Ok(JoinReply::Invitation {
            workspace: reading.workspace,
            workspace_id,
            name: showing.name,
            role: join.grant().member_role(),
            expires_at_ns: join.grant().expires_at_ns,
            inviter: join.inviter().map(|inviter| Inviter {
                user_public_key: inviter.user_public_key,
                // An invitation signed before the workspace knew a name for
                // who asked (a link made early, before they named themselves)
                // is answered under the name the workspace shows them now:
                // the card that opens it names a person, never "someone".
                name: if inviter.name.trim().is_empty() {
                    showing
                        .names
                        .get(&inviter.user_public_key)
                        .cloned()
                        .unwrap_or_default()
                } else {
                    inviter.name.clone()
                },
            }),
            members: showing.members,
            // An owner is an administrator as well: the card says what opening the invitation
            // makes the person.
            administrator: join.administrator() || join.owner(),
            owner: join.owner(),
            wait_list: issued.mailed(invite_id),
        })
    }

    /// What the card that opens an invitation says of the workspace itself:
    /// its name, how many people it has, and the name it shows each of them
    /// by, as its replica holds them now.
    fn showing(&self, reading: &super::readings::Reading) -> Showing {
        reading.replica.read(|peer| {
            let governance = peer.governance();
            let name = governance.workspace_name().unwrap_or_default();
            let listed = governance
                .member_list(tilo_clock::wall())
                .unwrap_or_default()
                .members;
            let own = self.own().is_some();
            let mine = hex::encode(self.device_cert().user_public_key);
            let mut showing = Showing {
                name,
                members: 0,
                names: std::collections::BTreeMap::new(),
            };
            for member in listed {
                if member.removed || (own && member.id.person_id() == Some(mine.as_str())) {
                    continue;
                }
                showing.members = showing.members.saturating_add(1);
                if let (Some(root), Some(name)) = (member.root(), carried(&member.name)) {
                    showing.names.insert(root, name);
                }
            }
            showing
        })
    }

    /// Admit the device `presented` names with its invitation, by the
    /// `admission` it signed: what a session entering with an invitation, or
    /// through an entry, is answered.
    pub(crate) async fn redeem_on_connection(
        &self,
        presented: Presented,
        admission: Vec<Vec<u8>>,
        name: &str,
        token: Option<&[u8]>,
    ) -> JoinReply {
        let now = tilo_clock::unix_now_ns();
        self.presented(presented, admission, name, token, now)
            .await
            .unwrap_or_else(|error| JoinReply::Refused(error.to_string()))
    }

    async fn presented(
        &self,
        presented: Presented,
        admission: Vec<Vec<u8>>,
        name: &str,
        token: Option<&[u8]>,
        now: u64,
    ) -> Result<JoinReply, CollaborationError> {
        let joined = joined_name(name)?;
        match token {
            Some(token) => {
                self.prove_pre_admitted(presented, admission, &joined, token, now)
                    .await
            }
            None => self.enter_invited(presented, admission, &joined, now).await,
        }
    }

    /// Admit the device `presented` names with its invitation, shown to the workspace's people
    /// as `name`: `workspace/members#admit` asked on this device's dispatch as the invitation's
    /// authority, which its issuer's grant decides.
    async fn enter_invited(
        &self,
        presented: Presented,
        admission: Vec<Vec<u8>>,
        name: &str,
        now: u64,
    ) -> Result<JoinReply, CollaborationError> {
        let workspace = presented.workspace(now)?;
        let issuer = crate::join_log::invitation_issuer(&presented.invitation, now)?;
        let caller = Caller::invited(
            presented.device(),
            Invited {
                invitation: presented.invitation.clone(),
                issuer,
            },
        );
        let admitted = self
            .admit_through(
                workspace,
                &caller,
                vec![Admitting::Entry {
                    invitation: presented.invitation,
                    certificate: Box::new(presented.cert),
                    request_id: presented.request_id,
                    name: name.to_owned(),
                    token: None,
                    admission,
                }],
            )
            .await?
            .pop()
            .ok_or_else(|| CollaborationError::new("join bootstrap was not built"))?;
        Ok(admitted.entered())
    }

    /// What a device the workspace just admitted hears: the workspace it is in
    /// and the part it holds there.
    pub(super) fn admitted(
        workspace: &HostedWorkspace,
        device: [u8; 32],
        now: u64,
    ) -> Result<JoinReply, CollaborationError> {
        let role = workspace
            .peer()
            .role(&device, system_time(now))
            .map_err(|error| CollaborationError::new(error.to_string()))?;
        Ok(JoinReply::Admitted {
            workspace: workspace.workspace().to_owned(),
            workspace_id: workspace.workspace_id(),
            name: workspace.name(),
            role: match role {
                collab_types::role::Role::Moderator => Role::Moderator,
                collab_types::role::Role::Commenter => Role::Commenter,
                collab_types::role::Role::Viewer => Role::Viewer,
                collab_types::role::Role::Owner | collab_types::role::Role::Editor => Role::Editor,
            },
        })
    }

    /// Admit the redeeming device at once under the owner's pre-admission
    /// for its invitation, spend the grant and tell the owner.
    ///
    /// A public workspace admits a crowd this way, and each admission is a write
    /// and a publication of the workspace that grow with it. So redemptions only
    /// queue here; the first since the workspace last took them starts a pass
    /// that takes the workspace once and admits all of them in one change.
    async fn prove_pre_admitted(
        &self,
        presented: Presented,
        admission: Vec<Vec<u8>>,
        name: &str,
        token: &[u8],
        now: u64,
    ) -> Result<JoinReply, CollaborationError> {
        let workspace = presented.workspace(now)?;
        let (answer, answered) = tokio::sync::oneshot::channel();
        let first = self.queue_admission(
            &workspace.to_string(),
            QueuedAdmission {
                presented,
                admission,
                name: name.to_owned(),
                token: token.to_vec(),
                answer,
            },
        );
        if first {
            // Its own task: a page that goes away mid-pass must not cut off
            // the answers of everyone else in it.
            let workspaces = self.clone();
            tokio::spawn(async move { workspaces.admit_queued(workspace).await });
        }
        answered
            .await
            .map_err(|_| CollaborationError::new("the workspace stopped admitting"))?
    }

    /// Queue `join` for `workspace`'s next admission pass. True when it is the
    /// first since the workspace last took them, so its sender starts the pass.
    fn queue_admission(&self, workspace: &str, join: QueuedAdmission) -> bool {
        let mut queued = self.inner.queued_admissions.lock_recover();
        let waiting = queued.entry(workspace.to_owned()).or_default();
        waiting.push(join);
        let first = waiting.len() == 1;
        drop(queued);
        first
    }

    /// Admit every pre-admitted redemption queued for `workspace`, all in one ask of
    /// `workspace/members#admit` on this device's dispatch, as this device: the owner's
    /// pre-admissions decide each.
    async fn admit_queued(&self, workspace: WorkspaceId) {
        let identity = workspace.to_string();
        // Redemptions that arrive while the workspace commits another change wait for the next
        // pass together: it starts once the workspace is free.
        if let Ok(hosted) = self.workspace(&identity).await {
            drop(hosted.lock().await);
        }
        let queued = self
            .inner
            .queued_admissions
            .lock_recover()
            .remove(&identity)
            .unwrap_or_default();
        let admissions = queued
            .iter()
            .map(|join| Admitting::Entry {
                invitation: join.presented.invitation.clone(),
                certificate: Box::new(join.presented.cert.clone()),
                request_id: join.presented.request_id,
                name: join.name.clone(),
                token: Some(join.token.clone()),
                admission: join.admission.clone(),
            })
            .collect();
        let answers = self
            .admit_through(workspace, &Caller::local_system(), admissions)
            .await;
        match answers {
            Ok(answers) => {
                for (queued, answer) in queued.into_iter().zip(answers) {
                    let _ = queued.answer.send(Ok(answer.entered()));
                }
            }
            Err(error) => {
                for queued in queued {
                    let _ = queued.answer.send(Err(error.clone()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use collab_types::Person;
    use ed25519_dalek::SigningKey;
    use tilo_workspace_join::Member;

    /// A workspace of one person the page has no name for: the row stays without a name, never
    /// what their device or a key of theirs is called.
    #[test]
    fn a_person_without_a_name_is_named_by_no_device_or_key_on_a_page() {
        let person = SigningKey::from_bytes(&rand::random());
        let root = person.verifying_key().to_bytes();
        let member = Member::of_person(&Person::new(hex::encode(root), ""), Some(Role::Owner));
        let summary = WorkspaceSummary {
            workspace: "team".to_owned(),
            workspace_id: WorkspaceId::from_u128(1),
            name: "Team".to_owned(),
            generation: 1,
            members: vec![member],
            devices: std::collections::BTreeMap::new(),
        };
        let page = page_workspace(summary, Vec::new(), [0; 32]);
        assert_eq!(page.members[0].name, "", "an unnamed person stays unnamed");
    }
}
