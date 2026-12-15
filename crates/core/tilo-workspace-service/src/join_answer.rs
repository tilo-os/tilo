//! Answering the workspace-join exchange for a workspace this device holds.
//!
//! This device's [`Workspaces`] decide where a workspace lives and how a
//! change to it becomes durable and reaches its members.
//! Everything else (which invitation a device redeems, what a challenge
//! binds, who is admitted, which certificate a member holds) is decided
//! here, against the workspace's [`JoinLog`] and its committed governance, so
//! a workspace is joined the same way whichever device answers.

use crate::join_log::{JoinLog, Listed, Redeeming, request_digest};
use crate::workspaces::Workspaces;
use std::time::{Duration, SystemTime};
use tilo_delivery_protocol::workspace_join::WorkspaceJoinService;
use tilo_peer_state::StatePeer;
use tilo_user_identity::DeviceCert;
use tilo_workspace_join::WorkspaceId;
use tilo_workspace_join::{
    JoinBootstrap, JoinChallengeRequest, JoinChallengeResponse, JoinCompleteRequest,
    JoinInspection, JoinTransportRequest, JoinTransportResponse, MembershipChallengeRequest,
    MembershipChallengeResponse, MembershipCompleteRequest,
};
use tilo_workspace_join::{JoinError, invitation_workspace};

/// One workspace as its holder keeps it while it decides: locked, so nothing
/// else changes it meanwhile.
pub trait WorkspaceTxn {
    /// The workspace's id.
    fn workspace(&self) -> &str;
    /// The workspace as committed now, as its join log reads it.
    fn hosted(&self) -> Listed<'_>;
    /// The workspace's join log as it stands, staged changes included.
    fn log(&self) -> &JoinLog;
    /// Stage `log` as the workspace's join log. The store makes it durable
    /// before the answer it belongs to is given.
    fn stage_log(&mut self, log: JoinLog);
    /// Commit `peer` as the workspace's next governance, signed at `now`, and,
    /// against the workspace as then committed, `log`'s answer as its join
    /// log: durable when this returns, and sent to the workspace's members
    /// before the answer it belongs to is given. Nothing changes when
    /// `log` refuses.
    ///
    /// # Errors
    /// `log` refuses, or the change cannot be committed.
    fn commit_governance(
        &mut self,
        peer: StatePeer,
        now: u64,
        log: &mut dyn FnMut(&Listed<'_>) -> Result<JoinLog, JoinError>,
    ) -> Result<(), JoinError>;

    /// [`Self::commit_governance`] of a change that only admits people
    /// through their invitations ([`admit`]), each by the admission its own
    /// device signed, and changes nothing else. A store may publish it as an
    /// addition to earlier admissions rather than starting the workspace over;
    /// by default it is committed like any other change.
    ///
    /// # Errors
    /// As [`Self::commit_governance`].
    fn commit_admission(
        &mut self,
        peer: StatePeer,
        now: u64,
        log: &mut dyn FnMut(&Listed<'_>) -> Result<JoinLog, JoinError>,
    ) -> Result<(), JoinError> {
        self.commit_governance(peer, now, log)
    }

    /// Carry `changes`, the row `device` signed for itself and the last commit took in, to the
    /// workspace's other devices under `device`'s name as that commit is sent: the row came with
    /// the device's request, over no link, so no link passes it on. A store with no other
    /// devices to tell carries nothing.
    fn carry_own_row(&mut self, device: [u8; 32], changes: Vec<Vec<u8>>) {
        let _ = (device, changes);
    }
}

/// The workspace-join exchange answered for this device's workspaces.
#[derive(Clone, Debug)]
pub struct JoinAnswer(pub Workspaces);

/// `now`, in nanoseconds since the Unix epoch, as a clock reading.
fn at(now: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_nanos(now))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The workspace a join request is about, read without trusting it: the
/// log then verifies it against what that workspace issued.
pub fn requested_workspace(
    request: &JoinTransportRequest,
    now: u64,
) -> Result<WorkspaceId, JoinError> {
    Ok(match request {
        JoinTransportRequest::Inspect { signed_invitation } => {
            invitation_workspace(signed_invitation, now)?
        }
        JoinTransportRequest::Challenge(request) => {
            invitation_workspace(&request.signed_invitation, now)?
        }
        JoinTransportRequest::Complete(request) => request.proof.challenge.workspace_id,
        JoinTransportRequest::MembershipChallenge(request)
        | JoinTransportRequest::EntryList(request) => request.workspace_id,
        JoinTransportRequest::MembershipComplete(request) => request.proof.challenge.workspace_id,
        JoinTransportRequest::ResolveInvitation { reference, .. } => reference.workspace,
        JoinTransportRequest::Since { request, .. } => requested_workspace(request, now)?,
    })
}

/// Admit the verified `joins` to `workspace` in one change: each the
/// admission its own device signed, which this device takes in as that
/// device's and passes on unchanged, writing nothing of its own. Each is
/// checked on its own and refused alone; everyone admitted is then committed
/// and recorded in the workspace's log, together. Answers each join in
/// order, with its admission: what the bootstrap says of the device, without
/// the workspace's state, which [`crate::join_log::Listed::filled`] adds
/// for a device it is sent to.
pub fn admit(
    workspace: &mut dyn WorkspaceTxn,
    joins: &[Redeeming<'_>],
    now: u64,
) -> Result<Vec<Result<JoinBootstrap, JoinError>>, JoinError> {
    let mut candidate = workspace.hosted().peer.clone();
    let refusals = workspace.log().admit(&mut candidate, joins, now);
    for (join, refused) in joins.iter().zip(&refusals) {
        if let Some(error) = refused {
            tracing::warn!(
                workspace = %workspace.workspace(),
                invite_id = %hex::encode(join.redemption.join().invite_id()),
                person = %hex::encode(join.redemption.certificate().user_public_key),
                outcome = "replay_rejected",
                reason = %error,
                "workspace invitation redemption rejected"
            );
        }
    }
    if refusals.iter().all(Option::is_some) {
        return Ok(refusals.into_iter().flatten().map(Err).collect());
    }
    // Each joiner builds its replica of the workspace the admission commits, and refuses the
    // workspace when it cannot: that refusal is made here, before the commit, so a redeem the
    // joiner would refuse never uses up its invitation.
    candidate
        .joinable_through(workspace.hosted().host, now)
        .map_err(|error| JoinError::new(format!("the workspace could not be joined: {error}")))?;
    let mut delivered = Vec::new();
    let log = workspace.log().clone();
    workspace.commit_admission(candidate, now, &mut |hosted| {
        let mut completed = log.clone();
        delivered = completed.complete(hosted, joins, &refusals)?;
        Ok(completed)
    })?;
    for bootstrap in delivered.iter().flatten() {
        tracing::info!(
            workspace = %bootstrap.workspace_id,
            invite_id = %hex::encode(bootstrap.invite_id),
            person = %hex::encode(bootstrap.device_cert.user_public_key),
            device = %hex::encode(bootstrap.device_cert.device_public_key),
            role = ?bootstrap.role,
            outcome = "redeemed",
            "workspace invitation redemption committed"
        );
    }
    Ok(delivered)
}

impl JoinAnswer {
    /// Answer one workspace-join request from the device at
    /// `remote_endpoint`, its authenticated transport key.
    pub async fn answer(
        &self,
        remote_endpoint: [u8; 32],
        request: JoinTransportRequest,
        now: u64,
    ) -> JoinTransportResponse {
        let refused = |error: JoinError| JoinTransportResponse::Error {
            code: error.code(),
            message: error.to_string(),
        };
        // A device that holds the governance up to some heads already is sent the rest of it.
        let JoinTransportRequest::Since { heads, request } = request else {
            return self
                .decide(remote_endpoint, request, now)
                .await
                .unwrap_or_else(refused);
        };
        let answered = if matches!(*request, JoinTransportRequest::Since { .. }) {
            refused(JoinError::new("a request since some heads names no other"))
        } else {
            self.decide(remote_endpoint, *request, now)
                .await
                .unwrap_or_else(refused)
        };
        tilo_peer_state::member_list_since::trimmed(answered, heads)
    }

    /// Decide one workspace-join request from the device at
    /// `remote_endpoint`: its answer, or why it is refused.
    pub async fn decide(
        &self,
        remote_endpoint: [u8; 32],
        request: JoinTransportRequest,
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        let workspace = requested_workspace(&request, now)?.to_string();
        Ok(match request {
            JoinTransportRequest::ResolveInvitation {
                reference,
                device_cert,
            } => {
                self.resolve_invitation(&workspace, &reference, &device_cert, remote_endpoint, now)
                    .await?
            }
            JoinTransportRequest::Inspect { signed_invitation } => {
                self.answer_inspect(&workspace, &signed_invitation, now)
                    .await?
            }
            JoinTransportRequest::Challenge(request) => {
                self.answer_challenge(&workspace, remote_endpoint, request, now)
                    .await?
            }
            JoinTransportRequest::Complete(request) => {
                self.answer_complete(&workspace, remote_endpoint, &request, now)
                    .await?
            }
            JoinTransportRequest::MembershipChallenge(request) => {
                self.answer_membership_challenge(&workspace, remote_endpoint, request, now)
                    .await?
            }
            JoinTransportRequest::MembershipComplete(request) => {
                self.answer_membership_complete(&workspace, remote_endpoint, &request, now)
                    .await?
            }
            JoinTransportRequest::EntryList(request) => {
                self.answer_entry_list(&workspace, remote_endpoint, &request, now)
                    .await?
            }
            JoinTransportRequest::Since { .. } => {
                return Err(JoinError::new("a request since some heads names no other"));
            }
        })
    }

    /// The member list for a device this device's entry answered that it may sign its own
    /// admission into `workspace`, under the request id that entry was asked with, from the
    /// endpoint at `remote_endpoint`: the device's own key, or one it signed for. The list the
    /// entry's answer carried before, to the same device for the same entry, and to no other.
    async fn answer_entry_list(
        &self,
        workspace: &str,
        remote_endpoint: [u8; 32],
        request: &MembershipChallengeRequest,
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        crate::join_log::membership_endpoint(request, remote_endpoint, now)?;
        if !self
            .0
            .entry_answered(workspace, &request.device_cert, request.request_id, now)
        {
            return Err(JoinError::new(
                "this host did not answer this device's entry that it may sign itself in",
            ));
        }
        self.0
            .with_workspace(workspace, |workspace| {
                let hosted = workspace.hosted();
                if hosted.workspace_id != request.workspace_id {
                    return Err(JoinError::new(
                        "membership request does not match authenticated workspace endpoint",
                    ));
                }
                Ok(JoinTransportResponse::EntryList {
                    governance: hosted.governance()?,
                })
            })
            .await
    }

    /// The invitation `signed_invitation` inspected as this device reads it.
    async fn answer_inspect(
        &self,
        workspace: &str,
        signed_invitation: &[u8],
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        self.0
            .with_workspace(workspace, |workspace| {
                let join = workspace
                    .log()
                    .inspect(&workspace.hosted(), signed_invitation, now)?;
                Ok(JoinTransportResponse::Inspection(JoinInspection {
                    invite_id: join.invite_id(),
                    grant: join.grant().clone(),
                }))
            })
            .await
    }

    /// The challenge this device issues for `request`, once the invitation verified for the
    /// device at `remote_endpoint`.
    async fn answer_challenge(
        &self,
        workspace: &str,
        remote_endpoint: [u8; 32],
        request: JoinChallengeRequest,
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        let nonce = Workspaces::nonce()?;
        self.0
            .readmit_invited(
                workspace,
                &request.device_cert,
                &request.signed_invitation,
                now,
            )
            .await?;
        self.0
            .with_workspace(workspace, |workspace| {
                let mut log = workspace.log().clone();
                let hosted = workspace.hosted();
                // A device the workspace removed is invited back only by a device that
                // keeps its person's root, which took it back above.
                if hosted
                    .peer
                    .governance()
                    .removed_from_member_list(&request.device_cert)
                {
                    return Err(JoinError::new(tilo_peer_state::REMOVED_DEVICE_REFUSED));
                }
                // The challenge is issued only once the invitation
                // verified for the device at the authenticated
                // endpoint: only then is it given the governance it
                // writes its own admission on.
                let challenge = log.challenge(&hosted, remote_endpoint, request, nonce, now)?;
                let governance = hosted.governance()?;
                drop(hosted);
                workspace.stage_log(log);
                Ok(JoinTransportResponse::Challenge(JoinChallengeResponse {
                    challenge,
                    governance,
                }))
            })
            .await
    }

    /// The admission of the device at `remote_endpoint`, which proved `request`.
    async fn answer_complete(
        &self,
        workspace: &str,
        remote_endpoint: [u8; 32],
        request: &JoinCompleteRequest,
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        // A store that admits through its own action does so in one change of
        // its own; the exchange decides it here only for a store that does not.
        if let Some(admitted) = self.0.admit_completed(remote_endpoint, request, now).await {
            return admitted.map(JoinTransportResponse::Complete);
        }
        self.0
            .with_workspace(workspace, |workspace| {
                complete(workspace, remote_endpoint, request, now)
                    .map(JoinTransportResponse::Complete)
            })
            .await
    }

    /// The challenge this device issues for a further device of a member,
    /// which needs no invitation.
    async fn answer_membership_challenge(
        &self,
        workspace: &str,
        remote_endpoint: [u8; 32],
        request: MembershipChallengeRequest,
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        let nonce = Workspaces::nonce()?;
        self.0
            .with_workspace(workspace, |workspace| {
                // A further device of someone the workspace has in it
                // needs no invitation: it is challenged as that
                // member's device, given the governance it writes its
                // own row on, and sends that row with its proof.
                let mut log = workspace.log().clone();
                let hosted = workspace.hosted();
                if hosted
                    .peer
                    .governance()
                    .removed_from_member_list(&request.device_cert)
                {
                    return Err(JoinError::new(tilo_peer_state::REMOVED_DEVICE_REFUSED));
                }
                let challenge =
                    log.membership_challenge(&hosted, remote_endpoint, request, nonce, now)?;
                let governance = hosted.governance()?;
                drop(hosted);
                workspace.stage_log(log);
                Ok(JoinTransportResponse::MembershipChallenge(
                    MembershipChallengeResponse {
                        challenge,
                        governance,
                    },
                ))
            })
            .await
    }

    /// The member row of the device at `remote_endpoint`, which proved `request`.
    async fn answer_membership_complete(
        &self,
        workspace: &str,
        remote_endpoint: [u8; 32],
        request: &MembershipCompleteRequest,
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        self.0
            .with_workspace(workspace, |workspace| {
                membership_complete(workspace, remote_endpoint, request, now)
                    .map(JoinTransportResponse::MembershipComplete)
            })
            .await
    }
}

impl JoinAnswer {
    /// Resolve `reference`, an invitation to `workspace` this device issued, for the device
    /// `device_cert` names: the signed invitation, or why it is no longer available here.
    async fn resolve_invitation(
        &self,
        workspace: &str,
        reference: &tilo_workspace_join::native::InvitationRef,
        device_cert: &DeviceCert,
        remote_endpoint: [u8; 32],
        now: u64,
    ) -> Result<JoinTransportResponse, JoinError> {
        let store = &self.0;
        store
            .with_workspace(workspace, |workspace| {
                let hosted = workspace.hosted();
                if hosted.host.device_public_key != store.signer().device_public_key() {
                    return Err(JoinError::new(
                        "the invitation is no longer available to this device",
                    ));
                }
                let signed_invitation = workspace.log().resolve_invitation(
                    &hosted,
                    reference,
                    device_cert,
                    remote_endpoint,
                    now,
                )?;
                drop(hosted);
                Ok(JoinTransportResponse::ResolvedInvitation { signed_invitation })
            })
            .await
    }
}

/// Admit the device at `remote_endpoint` that proved `request`, by the
/// admission it signed and sent with its proof, or answer again what its
/// earlier, identical request was answered.
fn complete(
    workspace: &mut dyn WorkspaceTxn,
    remote_endpoint: [u8; 32],
    request: &JoinCompleteRequest,
    now: u64,
) -> Result<JoinBootstrap, JoinError> {
    let request_id = request.proof.challenge.request_id;
    let proof_digest = request_digest(&request.proof)?;
    let prior = {
        let hosted = workspace.hosted();
        workspace
            .log()
            .completed(&hosted, remote_endpoint, request_id, proof_digest, now)?
    };
    if let Some(prior) = prior {
        return Ok(prior);
    }
    let redemption =
        workspace
            .log()
            .redeem(&workspace.hosted(), remote_endpoint, &request.proof, now)?;
    let joins = [Redeeming {
        remote_endpoint,
        request_id,
        proof_digest,
        redemption: &redemption,
        admission: &request.admission,
    }];
    let admitted = admit(workspace, &joins, now)?
        .pop()
        .unwrap_or_else(|| Err(JoinError::new("join bootstrap was not built")))?;
    // The device is sent the workspace as the admission committed it.
    workspace.hosted().filled(admitted)
}

/// Take in the further device's own row that `request` carries, when it
/// carries one: the device that proved the membership signed it, as a device
/// certified by the root of a person the workspace has in it, and it is
/// committed and sent before the device is answered. A device the workspace
/// already holds sends none.
///
/// A device the workspace has met and taken off its member list is refused in
/// words rather than let in again: only a fresh ticket or invitation, or the
/// workspace handed to it again, writes its row back.
fn admit_member_device(
    workspace: &mut dyn WorkspaceTxn,
    remote_endpoint: [u8; 32],
    request: &MembershipCompleteRequest,
    now: u64,
) -> Result<(), JoinError> {
    if request.admission.is_empty() {
        return Ok(());
    }
    let device =
        workspace
            .log()
            .membership_device(&workspace.hosted(), remote_endpoint, request, now)?;
    if workspace
        .hosted()
        .peer
        .governance()
        .removed_from_member_list(&device)
    {
        return Err(JoinError::new(tilo_peer_state::REMOVED_DEVICE_REFUSED));
    }
    let mut candidate = workspace.hosted().peer.clone();
    if !candidate
        .admit_own(&device, request.admission.clone(), at(now))
        .map_err(JoinError::new)?
    {
        return Err(JoinError::new("the device's own row does not let it in"));
    }
    let log = workspace.log().clone();
    workspace.commit_governance(candidate, now, &mut |_| Ok(log.clone()))?;
    workspace.carry_own_row(device.device_public_key, request.admission.clone());
    tracing::info!(
        workspace = %workspace.workspace(),
        person = %hex::encode(device.user_public_key),
        device = %hex::encode(device.device_public_key),
        outcome = "member device admitted",
        "a member's device admitted itself without an invitation"
    );
    Ok(())
}

/// The workspace's current state for a member that proved its membership,
/// with the row the device signed itself taken in first: a further device's,
/// or a renewed certificate's in place of the one it replaces
/// ([`tilo_peer_state::own_admission::sign_further_device_row`]), committed and sent
/// before the answer. No answering device writes a row for another.
fn membership_complete(
    workspace: &mut dyn WorkspaceTxn,
    remote_endpoint: [u8; 32],
    request: &MembershipCompleteRequest,
    now: u64,
) -> Result<JoinBootstrap, JoinError> {
    admit_member_device(workspace, remote_endpoint, request, now)?;
    workspace
        .log()
        .membership_complete(&workspace.hosted(), remote_endpoint, request, now)
}

impl WorkspaceJoinService for JoinAnswer {
    async fn handle(
        &self,
        remote_endpoint: [u8; 32],
        request: JoinTransportRequest,
    ) -> JoinTransportResponse {
        #[cfg(test)]
        self.0.stalling_joins().stall().await;
        self.answer(remote_endpoint, request, tilo_clock::unix_now_ns())
            .await
    }
}

/// A test's hold on a host's join answers: a host that never answers is how a join is held at
/// its wait on the link, while another join and a take-in must not wait with it.
#[cfg(test)]
#[derive(Debug)]
pub struct StallingJoins {
    /// Whether answers are held from now on.
    holding: std::sync::atomic::AtomicBool,
    /// Gives one permit each time an answer is held, so a test waits for the hold itself.
    reached: tokio::sync::Semaphore,
    /// Whether held answers go on: a `watch` keeps the latest word, so a hold taken and let go
    /// between two polls is not missed.
    released: tokio::sync::watch::Sender<bool>,
}

#[cfg(test)]
impl Default for StallingJoins {
    fn default() -> Self {
        let (released, _) = tokio::sync::watch::channel(true);
        Self {
            holding: std::sync::atomic::AtomicBool::new(false),
            reached: tokio::sync::Semaphore::new(0),
            released,
        }
    }
}

#[cfg(test)]
impl StallingJoins {
    /// Hold every join answer from here until [`Self::let_go`].
    pub fn hold(&self) {
        self.released.send_replace(false);
        self.holding
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Wait until a join answer is held.
    pub async fn held(&self) {
        self.reached
            .acquire()
            .await
            .expect("the permits are never closed")
            .forget();
    }

    /// Let every held join answer go, and answer every later one at once.
    pub fn let_go(&self) {
        self.holding
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.released.send_replace(true);
    }

    /// Wait here while answers are held.
    async fn stall(&self) {
        if !self.holding.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        self.reached.add_permits(1);
        let mut open = self.released.subscribe();
        while !*open.borrow() {
            if open.changed().await.is_err() {
                return;
            }
        }
    }
}
