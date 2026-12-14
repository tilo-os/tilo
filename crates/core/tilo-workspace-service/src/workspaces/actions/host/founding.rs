//! A workspace a person's own device asks a server of theirs to make, where that server does
//! not found their workspaces: a device that keeps their root founds it.
//!
//! The server keeps the make as its record in the person's own workspace, which both keep, for
//! a device that keeps the root, asked as itself, a device of theirs
//! ([`Workspaces::found_at_their_root`]): the same call every make is
//! as every make is, its site's signed address kept beside it.
//! That device founds it, places it at the server and lists it with the person's others; the
//! server takes it in from that placement. The server founds nothing itself: it keeps the
//! workspace as the person's own once it holds it, and answers with what their root's device
//! answered.

use std::time::Duration;

use serde_json::Value;
use tilo_actions::InvocationUpdate;
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_server_protocol::workspaces::WorkspaceLabels;
use tilo_user_identity::DeviceCert;

use super::persons_own;
use crate::workspaces::providers::Answered;
use crate::workspaces::{NotAtRoot, Workspaces};

/// How long the server waits for a device that keeps the person's root to take the make in.
const REACHED_WITHIN: Duration = Duration::from_secs(30);
/// How long it waits for the person's answer there, where their grants leave it to them.
const ANSWERED_WITHIN: Duration = Duration::from_secs(5 * 60);

impl Workspaces {
    /// Have a device that keeps `device`'s person's root make the workspace `request` asks for,
    /// as `caller` asked it here, where this host does not found it ([`Self::found_for`]): what
    /// that device answered, once the workspace it made is kept here. `None` where this host
    /// founds it itself, or the call is not asked by a device of this host's own person: it is
    /// then decided here as any other.
    ///
    /// # Errors
    /// No device that keeps the root took it in, the person did not answer or said no there,
    /// or it was refused.
    pub(super) async fn found_at_their_root(
        &self,
        (caller, device): (&Caller, &DeviceCert),
        request: &InvokeRequest,
        (args, now): (&super::super::Args, u64),
    ) -> Result<Option<Answered>, ActionCallError> {
        let person = device.user_public_key;
        let labels: Option<WorkspaceLabels> = args.object("labels")?;
        if self.theirs_already(person, args, labels.as_ref()).await? {
            return Ok(None);
        }
        let here = self.device_cert();
        // A device of the person's own founds nothing their governance names another device to
        // found, however the make reached it: this device's own code asking in process, a call
        // another device forwarded, or their own device asking it.
        let theirs =
            caller.is_in_process() || caller.forwarder().is_some() || persons_own((caller, device));
        if here.user_public_key != person || !theirs || !self.let_in(&person, now).await {
            return Ok(None);
        }
        if !self
            .founded_elsewhere(&person, args.text("name")?.is_none() && labels.is_none())
            .await?
        {
            return Ok(None);
        }
        let name = args
            .text("name")?
            .map_or_else(|| crate::i18n::workspace_name(None), str::to_owned);
        // The make itself waits at the person's root, as every make does: the call the asking
        // device signed, its site's address signed for the workspace it asks for beside it.
        let id = args.text("id")?.map_or_else(
            || crate::workspaces::at_root::made_id(request.invocation),
            str::to_owned,
        );
        // Where the workspace will live: this host's address where it keeps workspaces of
        // people's own, and nowhere where it keeps none: the root's device founds it, and the
        // person's devices take it in from their list.
        let place = if self.keeps_own_workspaces() {
            Some(self.make_place(&id).map_err(ActionCallError::refused)?)
        } else {
            None
        };
        let context = crate::workspaces::at_root::make_context(device, place.as_ref())
            .map_err(ActionCallError::refused)?;
        let own = tilo_server_protocol::servers::person_workspace_id(&person);
        let asking =
            Caller::authenticated(person, device.device_public_key).in_workspace(own.clone());
        let facts = crate::workspaces::at_root::make_question(&name, &device.device_label);
        let facts =
            crate::workspaces::at_root::make_facts(facts, Some(device), request, place.as_ref())
                .map_err(ActionCallError::refused)?;
        let ended = self
            .ask_at_root(
                &own,
                (&asking, request),
                &facts,
                (REACHED_WITHIN, ANSWERED_WITHIN),
                Some(context),
            )
            .await;
        let made = match ended {
            Ok(InvocationUpdate::Succeeded { output, .. }) => output.value.unwrap_or(Value::Null),
            Ok(InvocationUpdate::Failed { error, .. }) => {
                return Err(ActionCallError::refused(error.message));
            }
            Ok(InvocationUpdate::Cancelled { message, .. }) => {
                return Err(ActionCallError::refused(message.unwrap_or_default()));
            }
            Ok(other) => {
                return Err(ActionCallError::refused(format!("it ended as {other:?}")));
            }
            Err(NotAtRoot::Unreached(_)) => {
                return Err(ActionCallError::Unavailable {
                    reason: "the device that keeps your identity didn't take it up".into(),
                });
            }
            Err(NotAtRoot::Unanswered(_)) => {
                return Err(ActionCallError::refused(
                    "you didn't answer on the device that keeps your identity",
                ));
            }
            Err(NotAtRoot::Unkept(why)) => return Err(ActionCallError::refused(why)),
        };
        // The root's answer is the CreatedWorkspace, whose workspace stands beside its name:
        // its own id, as the asking device reads it.
        let workspace = made
            .get("workspace_id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ActionCallError::refused("the device that keeps your identity made no workspace")
            })?
            .to_owned();
        self.handed_here(&workspace).await?;
        if let Some(own) = self.own() {
            own.record(&person, &workspace)
                .map_err(ActionCallError::refused)?;
        }
        let summary = self
            .summary(&workspace)
            .await
            .map_err(|error| ActionCallError::refused(error.to_string()))?;
        super::answer(&tilo_server_protocol::workspaces::CreatedWorkspace {
            workspace: super::listing(&summary),
            invitation: None,
        })
        .map(Answered::Value)
        .map(Some)
    }

    /// Wait until `workspace`, which a device that keeps the person's root made at this host's
    /// ask, is kept here: that device places it here, as the host the make was asked of, and
    /// this host takes it in from that hand-over, never by joining it on its own first.
    ///
    /// # Errors
    /// It was not handed here in time, or taking it in was refused.
    async fn handed_here(&self, workspace: &str) -> Result<(), ActionCallError> {
        match tokio::time::timeout(REACHED_WITHIN, self.workspace_kept(workspace)).await {
            Ok(kept) => kept.map_err(ActionCallError::refused),
            Err(_) => Err(ActionCallError::Unavailable {
                reason: "the device that keeps your identity made the workspace, and hasn't \
                         handed it to this server yet"
                    .into(),
            }),
        }
    }

    /// Whether another device of `person`'s founds the workspace asked for here, as their own
    /// workspace's governance names it: `false` where this host founds it, or where a `plain`
    /// ask (one naming nothing) is answered here with their own workspace, which needs no
    /// founder.
    ///
    /// # Errors
    /// This host is theirs and holds no copy of their own workspace yet, which alone says who
    /// founds theirs, and none reached it in time.
    async fn founded_elsewhere(
        &self,
        person: &[u8; 32],
        plain: bool,
    ) -> Result<bool, ActionCallError> {
        // A plain ask answers their own workspace: where this host does not hold it yet, it
        // answers that it doesn't.
        if plain && !matches!(self.founder_of(person).await, super::Founding::Elsewhere(_)) {
            return Ok(false);
        }
        // Only the person's own workspace says which device founds theirs. A server they just
        // added answers them before it is handed that workspace: it waits for it rather than
        // founding the workspace itself.
        match self.founder_known(person, REACHED_WITHIN).await {
            super::Founding::Here => Ok(false),
            super::Founding::Elsewhere(_) => Ok(true),
            super::Founding::NotKnownYet => Err(founder_not_known()),
        }
    }

    /// Whether this host founds `person`'s workspaces, as [`Self::founding_here`], once their
    /// own workspace has said so: where this host is theirs and holds no copy of it yet, it waits
    /// for one to arrive.
    ///
    /// # Errors
    /// Their own workspace names another device as the founder, or none reached this host in
    /// time.
    pub(super) async fn founding_here_once_known(
        &self,
        person: &[u8; 32],
    ) -> Result<(), ActionCallError> {
        match self.founder_known(person, REACHED_WITHIN).await {
            super::Founding::NotKnownYet => Err(founder_not_known()),
            _ => self.founding_here(person).await,
        }
    }

    /// Whether what `args` asks of `person` is theirs already, and answered here: a workspace
    /// the ask names, the first of theirs where it names none, or the one a retried ask labelled.
    async fn theirs_already(
        &self,
        person: [u8; 32],
        args: &super::super::Args,
        labels: Option<&WorkspaceLabels>,
    ) -> Result<bool, ActionCallError> {
        let name = args.text("name")?;
        if args.text("workspace")?.is_some() {
            return Ok(true);
        }
        let Some(own) = self.own() else {
            return Ok(false);
        };
        Ok((name.is_none() && own.any_of(&person))
            || self
                .own_labelled_for(person, (name, None), labels, own)
                .await
                .is_some())
    }
}

/// Why a host of the person's founds nothing while it holds no copy of their own workspace,
/// which alone says which of their devices founds theirs.
fn founder_not_known() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: "this server doesn't hold your own workspace yet, which says which of your \
                 devices makes your workspaces"
            .into(),
    }
}
