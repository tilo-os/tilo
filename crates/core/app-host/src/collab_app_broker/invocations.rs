//! A workspace's invocations, newest first, as its dispatch lists them.
//!
//! The one source is the device's record of each invocation it was asked for
//! (`tilo_invocations::Invocations`): who asked, the request, when it was
//! asked and how it stands, asked again of the provider it runs at on every read. No listing is
//! kept beside it, so a call that is still going, waiting for its person or ended shows as it is
//! now.
//!
//! This is the one reader of those records. The questions that wait for a person
//! are the same listing with [`InvocationStatus::Waiting`], never a
//! second walk over the records.
//!
//! A caller reads the invocations its grants let it read now, each record checked on its own:
//! a call on a record by that record's node and the Read answer there, a call on no record by a
//! Read across the workspace. Who asked does not decide it; a member invited into a workspace
//! reads the calls on what the workspace's grants open to them. Agents follow
//! their own approval questions. A shared status alone grants no access to
//! another caller's tool output or a result from an unidentified window.

use std::sync::Arc;

use tilo_action_policy::TreePath;
use tilo_action_services::workspace_invocations::{
    ExecutingDevice, Invocation, InvocationBy, InvocationStatus, Invocations as Listed,
    InvocationsQuery, MOST, Origin,
};
use tilo_action_types::ActionKind;
use tilo_actions::remote::{ActionCallError, Caller, CataloguePage, CatalogueQuery, InvokeRequest};
use tilo_actions::{EffectReceiptStatus, InvocationUpdate};
use tilo_invocations::{Invocations, Recorded};

use super::AppBrokerState;
use tilo_workspace_service::workspaces::app_invocations::with_questions;

impl AppBrokerState {
    /// A chat caption never needs the rest of the invocation. Check the
    /// original direct participants and the live grant before projecting it.
    #[cfg(feature = "agents")]
    fn reply_model(
        &self,
        caller: &Caller,
        workspace: &str,
        record: &str,
    ) -> Option<tilo_action_services::workspace_invocations::ReplyModel> {
        use crate::agents::triggered;
        use tilo_action_services::workspace_invocations::ReplyModelRequest;
        use tilo_workspace_service::agent_shortcuts::{CHAT, PROVIDER, answer_address};

        let request = ReplyModelRequest::parse(record)?;
        let actor = tilo_broker_core::BrokerActor::for_caller(caller);
        let person = actor.direct_person()?;
        if caller.key().is_some() || caller.acting().direct_person() != Some(person) {
            return None;
        }
        let recorded = self
            .invocations
            .get()?
            .listed_one(workspace, &request.turn)?;
        if recorded.secret
            || recorded.waiting
            || recorded.undone
            || recorded.waiting_reason.is_some()
            || recorded.request.target.provider != PROVIDER
            || recorded.request.target.address != answer_address(request.agent)
            || !self.reads_invocation(caller, workspace, &recorded)
        {
            return None;
        }
        let (place, event) = triggered::answered(&recorded.request)?;
        if event.workspace != workspace
            || place.app != CHAT
            || place.record != request.conversation
            // A reminder or a different agent may act for this person.
            // Only their own message counts as a direct question.
            || event.actor.person_id() != Some(person)
        {
            return None;
        }
        if triggered::direct_partner(&event, person)?.agent_id() != Some(request.agent) {
            return None;
        }
        self.may_read_resource(caller, workspace, (CHAT, &place.kind, &place.item))
            .ok()?;
        let invocation = described(&recorded, String::new(), &[]);
        if invocation.status != InvocationStatus::Ended
            || invocation.output.as_ref()?.get("taken")?.as_bool() != Some(true)
        {
            return None;
        }
        let caption = invocation.reply_model();
        (!caption.model.trim().is_empty()).then_some(caption)
    }

    /// Share `records`, the device's record of the invocations it was asked for, with this
    /// dispatch: what a listing of `workspace`'s invocations reads from now on, through this
    /// dispatch and through the device's own reader of its workspaces alike, which the person's
    /// shell reads with.
    pub fn serve_invocations(&self, records: Arc<Invocations>) {
        let _ = self.invocations.set(records);
        if let Some(providers) = self.services.providers.as_ref() {
            providers.keep_invocations(self.itself.clone());
        }
    }

    /// Note that the calls `run` makes are the steps of invocation `id`, all but those of the
    /// resource `leaves_out`: what an agent's turn says of its tools' calls, so its record lists
    /// them ([`steps_of`]). A caller in no run of its own names no steps.
    pub(crate) fn note_steps_under(
        &self,
        id: &tilo_actions::InvocationId,
        run: &Caller,
        leaves_out: &str,
    ) {
        if let (Some(records), Some(execution)) = (self.invocations.get(), run.execution_id()) {
            records.note_steps_under(id, execution, leaves_out);
        }
    }

    /// Read records outside their app through `reads`, the device's one record reader: what the
    /// apps and agents this broker admits read with from now on.
    pub fn serve_records(&self, reads: Arc<dyn tilo_actions::remote::ResourceReads>) {
        let _ = self.records.set(reads);
    }

    /// Keep a read the person is asked about through `asked`, the device's dispatch: what an
    /// app's join of such a record waits on from now on ([`Self::app_reads_record`]).
    pub fn serve_asked_reads(&self, asked: Arc<dyn tilo_actions::remote::asked::AskedReads>) {
        *self
            .asked_reads
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(asked);
    }

    /// Let go of what the part that served on this broker installed and reaches it back: the
    /// asked reads, whose closure keeps a facade of this broker, and so of everything the broker
    /// serves.
    pub(crate) fn let_go_of_the_part(&self) {
        *self
            .asked_reads
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Take `placement` as the host that placed this device's window: the device whose link
    /// alone carries the person's word for the page actions it hands the window
    /// ([`tilo_action_services::browser::host_answered`]). Set once, by the session the host
    /// started for that window.
    pub fn placed_by(&self, placement: tilo_action_services::browser::Placement) {
        let _ = self.placement.set(placement);
    }

    /// Where a read the person is asked about waits for them, once its embedder served it.
    pub(crate) fn asked_reads(&self) -> Option<Arc<dyn tilo_actions::remote::asked::AskedReads>> {
        self.asked_reads
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The device's one record reader, once its embedder served it.
    pub(crate) fn records(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        self.records.get().cloned()
    }

    /// The page of `workspace`'s invocations `query` asks for, as `caller` reads it: one record
    /// per call the device was asked for, newest first, each one only when the caller's grants
    /// let it read what the call addressed.
    ///
    /// # Errors
    ///
    /// [`ActionCallError::NotPermitted`] for a caller no grant of the workspace admits; an
    /// unavailable dispatch for a device that shared no record with it.
    pub fn invocation_listing(
        &self,
        workspace: &str,
        caller: &Caller,
        query: &InvocationsQuery,
    ) -> Result<Listed, ActionCallError> {
        self.invocations_of(workspace, caller, query, query.status)
    }

    /// [`Self::invocation_listing`] as the one query function: `only` narrows it to one status
    /// where `query` names none, which is how the questions that wait for a person read the same
    /// listing.
    pub fn invocations_of(
        &self,
        workspace: &str,
        caller: &Caller,
        query: &InvocationsQuery,
        only: Option<InvocationStatus>,
    ) -> Result<Listed, ActionCallError> {
        if self.decide_for(caller, workspace, |_, _, _| ()).is_none() {
            return Err(ActionCallError::NotPermitted);
        }
        let records = self
            .invocations
            .get()
            .ok_or_else(|| ActionCallError::Unavailable {
                reason: "this workspace's dispatch keeps no record of its invocations".into(),
            })?;
        // Apply visibility before linking a turn to its steps. A child the
        // caller cannot read must not appear by id in another record either.
        let mut listed = records.listed(workspace);
        listed.retain(|recorded| self.reads_invocation(caller, workspace, recorded));
        let mut items: Vec<Invocation> = listed
            .iter()
            .map(|recorded| self.invocation_of(caller, workspace, recorded, &listed))
            .collect();
        items.sort_by_key(|invocation| std::cmp::Reverse(key(invocation)));
        let items = of_invocation(items, query.invocation.as_deref());
        let items = of_member(items, query.by.as_deref());
        let items = of_status(items, only);
        Ok(page(items, query))
    }

    /// Whether `caller` may write the resource `origin` names in `workspace` now: what stopping
    /// or running again an invocation someone else made asks of the resource it was made from.
    /// Decided at the resource's node with the caller's actor, as a record's read is
    /// ([`Self::may_read`]).
    #[must_use]
    pub fn may_write_origin(&self, caller: &Caller, workspace: &str, origin: &Origin) -> bool {
        if super::action_provider::check_execution(caller).is_err() {
            return false;
        }
        let app = self.origin_app(&origin.kind);
        self.decide_for(caller, workspace, |workspace, actor, now| {
            let node = tilo_actions::resource_node(
                &workspace.policy.node(),
                &app,
                &origin.kind,
                &origin.id,
            );
            actor.may_in(workspace, &node, ActionKind::Undoable, now)
        })
        .unwrap_or(false)
    }

    /// The app that publishes `kind`, as a kind names its app (`chat.workspace.channels` is
    /// Chat's): the surface an app published of that kind says it, else the name the kind
    /// begins with, which is the app itself.
    fn origin_app(&self, kind: &str) -> String {
        let published = self.published_surfaces();
        if let Some(surface) = published.iter().find(|surface| {
            surface.actions.iter().any(|action| {
                action.resource_kind == kind
                    || action.resource_kind.starts_with(&format!("{kind}."))
                    || kind.starts_with(&format!("{}.", action.resource_kind))
            })
        }) {
            return surface.app_id.clone();
        }
        tilo_actions::tree::type_address(kind)
            .unwrap_or(kind)
            .to_owned()
    }

    fn reads_invocation(&self, caller: &Caller, workspace: &str, recorded: &Recorded) -> bool {
        let target = &recorded.request.target;
        if caller.acting().is_agent()
            && (recorded.waiting || tilo_actions::remote::asked::is_resolve(target))
            && !caller.follows_by_identity(&recorded.caller)
        {
            return false;
        }
        let addressed = tilo_actions::remote::names_app(&target.provider)
            .then_some((target.provider.as_str(), target.address.resource.as_str()));
        self.may_read(caller, workspace, addressed)
    }

    /// The invocation as its admitted reader sees it. Keep shared activity
    /// visible without handing an agent another caller's private result.
    fn invocation_of(
        &self,
        caller: &Caller,
        workspace: &str,
        recorded: &Recorded,
        listed: &[Recorded],
    ) -> Invocation {
        let target = &recorded.request.target;
        let action = described_action(self.services.providers.as_ref(), recorded);
        let mut invocation = described(recorded, action, listed);
        if caller.acting().is_agent()
            && (target.provider == tilo_action_services::agent_tools::PROVIDER
                || !tilo_actions::remote::names_app(&target.provider))
            && !caller.follows_by_identity(&recorded.caller)
        {
            invocation.output = None;
            invocation.made.clear();
        }
        invocation.executing_device = recorded
            .executing_device
            .map(|device| executing_device(self.membership.as_deref(), workspace, device));
        invocation
    }

    /// Whether `caller`'s grants let them read what a call addressed now: the resource of `app` at
    /// the path `record`, through its node and the Read answer there, or, for a call on no record, a Read
    /// across the workspace.
    fn may_read(&self, caller: &Caller, workspace: &str, addressed: Option<(&str, &str)>) -> bool {
        self.decide_for(caller, workspace, |workspace, actor, now| match addressed {
            Some((app, record)) => {
                let node = TreePath::workspace(workspace.id().to_string())
                    .app(app)
                    .rest()
                    .resource(record);
                actor
                    .answer_in(workspace, &node, ActionKind::Read, now)
                    .admits(actor.reaches_asks())
            }
            None => actor.reads_in(workspace, now),
        })
        .unwrap_or(false)
    }

    /// A page of `workspace`'s invocations as a published tree
    /// (`tilo_action_services::workspace_invocations::tree_rows`): the invocations newest first,
    /// read as far as the page reaches, with `waiting`, the calls that wait for their person,
    /// beside them. Its revision is how many there are, so a page read on from a cursor reads
    /// the listing it was cut from.
    ///
    /// A call that waits is one whether or not the device kept a record of it
    /// ([`Self::read_invocations`] reads the same): its asked record is what names it, and a
    /// person answering it reaches it by the id the record gives, so a walk of the workspace's
    /// invocations finds it too.
    pub fn invocation_page(
        &self,
        workspace: &str,
        caller: &Caller,
        query: &CatalogueQuery,
        waiting: &[tilo_remote_actions::asked::Waiting],
    ) -> Result<CataloguePage, ActionCallError> {
        let wanted = query
            .offset()
            .saturating_add(query.page_size())
            .saturating_add(1);
        let mut listed = Vec::new();
        let mut cursor = None;
        let mut total;
        loop {
            let page = self.invocation_listing(
                workspace,
                caller,
                &InvocationsQuery {
                    limit: MOST,
                    cursor: cursor.take(),
                    ..InvocationsQuery::default()
                },
            )?;
            total = page.total;
            listed.extend(page.items);
            match page.next_cursor {
                Some(next) if listed.len() < wanted => cursor = Some(next),
                _ => break,
            }
        }
        let kept = listed.len();
        with_questions(&mut listed, waiting.to_vec(), None);
        let total = total.saturating_add(listed.len().saturating_sub(kept));
        let mut rows = tilo_action_services::workspace_invocations::tree_rows(&listed);
        if caller.acting().is_agent() {
            // An agent can follow the question it asked but can never approve it.
            rows.retain(|row| {
                row.action.as_ref().is_none_or(|action| {
                    action.address.action != tilo_actions::remote::asked::RESOLVE
                })
            });
        }
        Ok(CataloguePage::from_rows(total.to_string(), rows, query))
    }
}

/// The device of key `device` as `workspace` proves it, which carries out one of its calls:
/// whose device it is and its name only from the certificate the workspace's identities verified
/// against that person's root (`authority`'s copy of the workspace), and its short key alone
/// otherwise. Which devices keep the workspace never names one.
pub(crate) fn executing_device(
    authority: Option<&dyn crate::services::WorkspaceAuthority>,
    workspace: &str,
    device: [u8; 32],
) -> ExecutingDevice {
    authority
        .and_then(|authority| authority.verified_device(workspace, &device))
        .filter(|cert| cert.device_public_key == device)
        .map_or_else(
            || ExecutingDevice::unidentified(device),
            |cert| ExecutingDevice::identified(device, cert.user_public_key, &cert.device_label),
        )
}

/// What a recorded call asked for, as the listing names it: the app that publishes it and its
/// action (`so.tilo.notes#rename`): the app the provider registered on this device that answers
/// it registered under, which for an app's record is that app. A call outside any
/// app's tree names the resource it reached (`workspace/invitations#invite`).
fn described_action(
    providers: Option<&tilo_workspace_service::workspaces::providers::Providers>,
    recorded: &Recorded,
) -> String {
    let target = &recorded.request.target;
    let action = target.address.action.as_str();
    if let Some(registered) = providers.and_then(|providers| {
        providers.answering(
            target,
            tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
        )
    }) {
        return format!("{}#{action}", registered.app);
    }
    format!("{}#{action}", target.address.resource)
}

/// The calls `recorded` made as its steps, oldest first, of the records `listed` beside it: those
/// made under the execution it noted ([`Recorded::steps_under`]), all but the calls of the
/// resource it left out (an agent's writes of its own reply into its conversation, including edits
/// of the reply message that write created or edits carrying this turn's invocation id). None for
/// an invocation that noted none.
fn is_left_out(resource: &str, leaves_out: &str) -> bool {
    resource == leaves_out
        || resource
            .strip_prefix(leaves_out)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The app prefix of a tilolang published resource (`tl:<app>:<id>` -> `tl:<app>:`), when
/// `resource` names one.
fn tl_app_prefix(resource: &str) -> Option<&str> {
    let rest = resource.strip_prefix("tl:")?;
    let (_, after) = rest.split_once(':')?;
    resource.strip_suffix(after)
}

/// Whether `step` is an in-place edit of the turn's own reply message in the same tilolang app as
/// `leaves_out` (for example, `Reply::say` editing an existing reply message on a retried turn).
fn is_reply_edit_of_turn(step: &Recorded, recorded: &Recorded, leaves_out: &str) -> bool {
    if step.request.target.address.action != "edit" {
        return false;
    }
    let Some(prefix) = tl_app_prefix(leaves_out) else {
        return false;
    };
    if !step.request.target.address.resource.starts_with(prefix) {
        return false;
    }
    let turn_id = recorded.request.invocation.0.to_string();
    step.request
        .argument
        .object_or_empty()
        .get("turn")
        .and_then(serde_json::Value::as_str)
        == Some(turn_id.as_str())
}

fn steps_of(recorded: &Recorded, listed: &[Recorded]) -> Vec<String> {
    let Some((execution, leaves_out)) = &recorded.steps_under else {
        return Vec::new();
    };
    // Any resource created by a left-out call in this execution (e.g. `tl:so.tilo.chat:<msg_id>`
    // returned by `Reply::send` on `tl:so.tilo.chat:<conv_id>`) is also part of the agent's own
    // reply writes, not a user-visible tool step.
    let left_out_made: std::collections::HashSet<&str> = listed
        .iter()
        .filter(|step| {
            step.request.invocation != recorded.request.invocation
                && step.caller.execution_id() == Some(*execution)
                && is_left_out(&step.request.target.address.resource, leaves_out)
        })
        .filter_map(|step| match &step.state.as_ref()?.update {
            InvocationUpdate::Succeeded { output, .. } => Some(output.resources.as_slice()),
            _ => None,
        })
        .flat_map(|resources| resources.iter().map(String::as_str))
        .collect();
    let mut steps: Vec<&Recorded> = listed
        .iter()
        .filter(|step| {
            let resource = step.request.target.address.resource.as_str();
            step.request.invocation != recorded.request.invocation
                && step.caller.execution_id() == Some(*execution)
                && !is_left_out(resource, leaves_out)
                && !left_out_made.contains(resource)
                && !is_reply_edit_of_turn(step, recorded, leaves_out)
        })
        .collect();
    steps.sort_by_key(|step| step.started_ms);
    steps
        .into_iter()
        .map(|step| step.request.invocation.0.to_string())
        .collect()
}

/// One recorded invocation as the listing states it: its own call, then the steps it made
/// ([`steps_of`]) among the records `listed` beside it.
fn described(recorded: &Recorded, action: String, listed: &[Recorded]) -> Invocation {
    let request = &recorded.request;
    // What it answered when it ended well: its value, and what it made or revealed.
    let succeeded = recorded
        .state
        .as_ref()
        .and_then(|state| match &state.update {
            InvocationUpdate::Succeeded { output, .. } => Some(output),
            _ => None,
        });
    let made = succeeded
        .map(|output| output.resources.clone())
        .unwrap_or_default();
    let changes = made.len();
    Invocation {
        id: Some(recorded.request.invocation.0.to_string()),
        calls: std::iter::once(recorded.request.invocation.0.to_string())
            .chain(steps_of(recorded, listed))
            .collect(),
        origin: recorded.origin.clone(),
        retries: recorded.retries.map(|original| original.0.to_string()),
        spend: recorded.spend.clone(),
        // The undo step its caller's context named: the calls of one tool call share it.
        step: request
            .context
            .as_ref()
            .and_then(|context| context.gesture)
            .map(|gesture| gesture.0.to_string()),
        by: by(&recorded.asked),
        group: request
            .context
            .as_ref()
            .and_then(|context| context.group.clone()),
        title: title(request),
        status: if recorded.undone {
            InvocationStatus::Undone
        } else {
            status(recorded)
        },
        waiting_reason: recorded.waiting_reason,
        executing_device: None,
        failure: recorded.state.as_ref().and_then(
            |state| match EffectReceiptStatus::from_terminal(&state.update) {
                Some(EffectReceiptStatus::Failed { code }) => Some(code),
                _ => None,
            },
        ),
        started_ms: i64::try_from(recorded.started_ms).unwrap_or(i64::MAX),
        ended_ms: recorded
            .ended_ms
            .map(|ended| i64::try_from(ended).unwrap_or(i64::MAX)),
        action: Some(action),
        summary: None,
        output: succeeded.and_then(|output| output.value.clone()),
        made,
        changes,
        undone: usize::from(recorded.undone),
        records: Vec::new(),
        undoable: false,
        undo_blocked: None,
        recorded: false,
        // A broker invocation's ask waits in the person's asked record, not in this listing.
        person: None,
        asked: None,
        remembered: true,
    }
}

/// Who asked for the invocation: its name, its kind, and the member it is.
pub(super) fn by(caller: &Caller) -> InvocationBy {
    // A key's call is the key's: beside the person it acts as, the caller carries the key, and
    // the listing names it as the member every key is (`agent`), never the person it is a key
    // of.
    if let Some(key) = caller.key() {
        return InvocationBy {
            name: key.label().to_owned(),
            kind: "agent".to_owned(),
            id: Some(key.id().to_owned()),
        };
    }
    let acting = caller.acting();
    let kind = if acting.is_agent() {
        "agent"
    } else if acting.is_bot() {
        "bot"
    } else if acting.is_automation() {
        "automation"
    } else {
        "person"
    };
    let name = caller
        .agent_called()
        .map(str::to_owned)
        .or_else(|| {
            acting
                .agent_id()
                .or_else(|| acting.bot_id())
                .map(str::to_owned)
        })
        .or_else(|| {
            acting
                .person_id()
                .map(|person| person.chars().take(8).collect())
        })
        .unwrap_or_else(|| "someone".to_owned());
    InvocationBy {
        name,
        kind: kind.to_owned(),
        id: acting.member_id().map(|member| member.id().to_owned()),
    }
}

/// What its client called the invocation, when it named it: never the session's own name, which
/// the group is named by anyway.
fn title(request: &InvokeRequest) -> Option<String> {
    let label = request.context.as_ref()?.group.as_ref()?.label.as_deref()?;
    let title = tilo_actions::context::one_line(label, tilo_actions::context::MAX_LABEL_CHARS)?;
    (request.said_session_name().as_deref() != Some(title.as_str())).then_some(title)
}

/// How the invocation stands now.
fn status(recorded: &Recorded) -> InvocationStatus {
    match recorded.state.as_ref().map(|state| &state.update) {
        Some(InvocationUpdate::Failed { .. }) => InvocationStatus::Failed,
        Some(InvocationUpdate::Cancelled { .. }) => InvocationStatus::Cancelled,
        Some(update) if update.is_terminal() => InvocationStatus::Ended,
        _ if recorded.waiting || recorded.waiting_reason.is_some() => InvocationStatus::Waiting,
        _ => InvocationStatus::Running,
    }
}

/// The runs of the member `by`, when the query asks for one member's, so an agent reads its own
/// work in a workspace where others work too; every run when it asks for none.
fn of_member(invocations: Vec<Invocation>, by: Option<&str>) -> Vec<Invocation> {
    match by {
        Some(by) => invocations
            .into_iter()
            .filter(|invocation| invocation.by.id.as_deref() == Some(by))
            .collect(),
        None => invocations,
    }
}

/// The invocation `named` names, when the query names one: the one its id is, else the one a
/// call of that id is; every invocation when it names none. A step an invocation lists among its
/// calls ([`steps_of`]) reads as itself, never as the invocation it is a step of.
fn of_invocation(invocations: Vec<Invocation>, named: Option<&str>) -> Vec<Invocation> {
    let Some(named) = named else {
        return invocations;
    };
    let (itself, calling): (Vec<_>, Vec<_>) = invocations
        .into_iter()
        .filter(|invocation| {
            invocation.id.as_deref() == Some(named) || invocation.calls.iter().any(|id| id == named)
        })
        .partition(|invocation| invocation.id.as_deref() == Some(named));
    if itself.is_empty() { calling } else { itself }
}

/// The invocations in `only`, when it names a status; every invocation when it does not.
fn of_status(invocations: Vec<Invocation>, only: Option<InvocationStatus>) -> Vec<Invocation> {
    match only {
        Some(only) => invocations
            .into_iter()
            .filter(|invocation| invocation.status == only)
            .collect(),
        None => invocations,
    }
}

/// Where an invocation sorts, newest first, and what a cursor names it by.
fn key(invocation: &Invocation) -> (i64, String) {
    let name = invocation
        .id
        .clone()
        .unwrap_or_else(|| invocation.step.clone().unwrap_or_default());
    (invocation.started_ms, name)
}

/// The cursor a page ends with, naming its last invocation.
fn cursor_of(invocation: &Invocation) -> String {
    let (started, name) = key(invocation);
    format!("{started}:{name}")
}

/// The page of `items` (newest first) `query` asks for.
fn page(items: Vec<Invocation>, query: &InvocationsQuery) -> Listed {
    let total = items.len();
    let waiting = items
        .iter()
        .filter(|invocation| invocation.asks_person())
        .count();
    let after = query.cursor.as_deref().and_then(|cursor| {
        let (started, name) = cursor.split_once(':')?;
        Some((started.parse::<i64>().ok()?, name.to_owned()))
    });
    let mut rest = items
        .into_iter()
        .filter(|invocation| after.as_ref().is_none_or(|after| key(invocation) < *after))
        .peekable();
    let mut listed = Vec::new();
    while listed.len() < query.page() {
        let Some(invocation) = rest.next() else {
            break;
        };
        listed.push(invocation);
    }
    let next_cursor = rest
        .peek()
        .is_some()
        .then(|| listed.last().map(cursor_of))
        .flatten();
    Listed {
        items: listed,
        total,
        waiting,
        pending: false,
        next_cursor,
    }
}

impl tilo_workspace_service::workspaces::app_invocations::AppInvocations for AppBrokerState {
    fn completed_write(
        &self,
        caller: &Caller,
        workspace: &str,
        invocation: tilo_actions::InvocationId,
        target: tilo_actions::remote::RemoteActionTarget,
    ) {
        if let Some(records) = self.invocations.get() {
            records.record_completed_write(caller, workspace, invocation, target);
        }
    }

    fn read_invocations(
        &self,
        caller: &Caller,
        workspace: &str,
        record: &str,
        asked: Vec<tilo_remote_actions::asked::Waiting>,
    ) -> Result<tilo_actions::remote::ResourceCopy, ActionCallError> {
        super::action_provider::check_execution(caller)?;
        if record.starts_with(tilo_action_services::workspace_invocations::REPLY_MODEL_PREFIX) {
            use tilo_actions::remote::ResourceCopy;
            #[cfg(feature = "agents")]
            if let Some(model) = self.reply_model(caller, workspace, record) {
                return Ok(ResourceCopy::reading(serde_json::json!(model), None));
            }
            // Malformed, private, missing and incomplete records are
            // indistinguishable. Never join a question or a listing here.
            return Ok(ResourceCopy::Absent);
        }
        let one = (!record.is_empty()).then(|| record.to_owned());
        let mut page = self.invocations_of(
            workspace,
            caller,
            &InvocationsQuery {
                limit: MOST,
                invocation: one,
                ..InvocationsQuery::default()
            },
            None,
        )?;
        let kept = page.items.len();
        with_questions(
            &mut page.items,
            asked,
            (!record.is_empty()).then_some(record),
        );
        if record.is_empty() {
            let waiting = page
                .items
                .iter()
                .filter(|invocation| invocation.asks_person())
                .count();
            let total = page
                .total
                .saturating_add(page.items.len().saturating_sub(kept));
            return Ok(tilo_actions::remote::ResourceCopy::reading(
                serde_json::json!({ "items": page.items, "total": total, "waiting": waiting }),
                None,
            ));
        }
        Ok(match page.items.into_iter().next() {
            Some(invocation) => tilo_actions::remote::ResourceCopy::reading(
                serde_json::to_value(invocation).map_err(|error| ActionCallError::Unavailable {
                    reason: error.to_string(),
                })?,
                None,
            ),
            None => tilo_actions::remote::ResourceCopy::Absent,
        })
    }

    fn watch_invocations(
        &self,
        caller: &Caller,
        workspace: &str,
        wake: &tilo_actions::remote::ResourceWake,
    ) -> Result<(), ActionCallError> {
        if self.decide_for(caller, workspace, |_, _, _| ()).is_none() {
            return Err(ActionCallError::NotPermitted);
        }
        let records = self
            .invocations
            .get()
            .ok_or_else(|| ActionCallError::Unavailable {
                reason: "this workspace's dispatch keeps no record of its invocations".into(),
            })?;
        records.watch(workspace, wake);
        Ok(())
    }

    fn reading_caller(&self, caller: &Caller, workspace: &str) -> Result<Caller, ActionCallError> {
        Self::reading_caller(self, caller, workspace)
    }

    fn caller_actor(&self, caller: &Caller) -> super::BrokerActor {
        Self::caller_actor(self, caller)
    }

    fn store_read_record<'a>(
        &'a self,
        caller: &'a Caller,
        address: &'a tilo_actions::remote::ResourceAddress,
        read: serde_json::Value,
    ) -> tilo_workspace_service::workspaces::app_invocations::StoreReading<'a> {
        Box::pin(async move {
            let invalid = |reason: String| ActionCallError::InvalidRequest { reason };
            let reader = self.reading_caller(caller, &address.workspace)?;
            let command: collab_types::store::wire::Command = serde_json::from_value(read)
                .map_err(|error| invalid(format!("not a store command: {error}")))?;
            // A reader reads: what it changes goes through the app's actions, decided there.
            if command.writes() {
                return Err(invalid("a read of resources writes nothing".into()));
            }
            let resources =
                self.services
                    .resources
                    .clone()
                    .ok_or_else(|| ActionCallError::Unavailable {
                        reason: tilo_actions::remote::RESOURCE_READS_UNAVAILABLE.into(),
                    })?;
            // The device's one reader decides the read for the caller, at the record it names, as
            // it decides an app's own: a read of a record's changes nobody decided is refused.
            let mut context = crate::services::ResourceRequestContext::authenticated(
                address.app.clone(),
                &address.workspace,
                reader.clone(),
            )
            .decided_at(address.clone());
            if let Some(reads) = self.records() {
                context = context.deciding_with(reads, reader);
            }
            let decided = context.decide(command).await?;
            // The store answers under the workspace's async lock, and a store on another device answers
            // over its link: the read waits for both without holding the thread that asked.
            let reply = resources
                .command(decided)
                .await
                .map_err(|reason| ActionCallError::Unavailable { reason })?;
            serde_json::to_value(reply).map_err(|error| invalid(error.to_string()))
        })
    }

    fn reach(
        &self,
        workspace: &str,
        device: [u8; 32],
    ) -> Option<tilo_peer_state::actions::RemoteDevice> {
        self.hosted_workspaces()?.reach(workspace, device)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a fixture failing is its test failing")]

    use super::*;
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use tilo_actions::ActionAddress;
    use tilo_actions::remote::RemoteActionTarget;

    /// A call of `action` on `resource` of `provider`, as `caller` asks it, kept in `records`.
    fn asked(
        records: &Invocations,
        caller: &Caller,
        workspace: &str,
        (provider, resource, action): (&str, &str, &str),
    ) -> tilo_actions::InvocationId {
        let request = InvokeRequest::plain(
            RemoteActionTarget {
                provider: provider.to_owned(),
                address: ActionAddress::new(resource, action),
            },
            serde_json::Map::new(),
        );
        records.record_waiting(
            caller,
            &request,
            Some(workspace),
            tilo_action_services::workspace_invocations::WaitingReason::NoAllowedDevice,
        );
        request.invocation
    }

    #[test]
    fn shared_activity_keeps_other_agents_questions_and_tool_results_private() {
        use tilo_action_services::agent_tools;
        let mut workspace = Workspace::new(WorkspaceId::from_u128(42), "Design");
        workspace.policy.set_owner("owner");
        let id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let membership = tree.shared();
        let state =
            AppBrokerState::test_state_only(Some(membership.authority()), membership.services());
        let records = Arc::new(Invocations::default());
        state.serve_invocations(Arc::clone(&records));

        let owner = Caller::local_person("owner").in_workspace(&id);
        let first = owner.clone().delegated_to("first").in_new_execution();
        let second = owner.clone().delegated_to("second").in_new_execution();
        let result = |target, label: &str| {
            let invocation = asked(&records, &first, &id, target);
            records.answered(tilo_actions::remote::InvocationState::new(
                invocation,
                InvocationUpdate::Succeeded {
                    invocation,
                    output: tilo_actions::ActionOutput {
                        value: Some(serde_json::json!({"label":label})),
                        resources: vec![label.to_owned()],
                    },
                },
            ));
            invocation
        };
        let shared = result(("so.tilo.notes", "notes.one", "read"), "shared note");
        let tool = result(
            (
                agent_tools::PROVIDER,
                agent_tools::RESOURCE,
                agent_tools::CALL,
            ),
            "private tool answer",
        );
        let window = result(("12", "page", "read_page"), "window answer");
        let question = asked(
            &records,
            &first,
            &id,
            ("so.tilo.notes", "notes.one", "print"),
        );
        records.note_waiting(&question);
        let read = |caller: &Caller, invocation: tilo_actions::InvocationId| {
            state
                .invocation_listing(
                    &id,
                    caller,
                    &InvocationsQuery {
                        invocation: Some(invocation.0.to_string()),
                        ..InvocationsQuery::default()
                    },
                )
                .unwrap()
                .items
                .into_iter()
                .next()
        };
        for caller in [&owner, &first] {
            assert!(read(caller, question).is_some());
            assert!(read(caller, tool).unwrap().output.is_some());
            assert!(read(caller, window).unwrap().output.is_some());
        }
        assert!(read(&second, question).is_none());
        for invocation in [tool, window] {
            let status = read(&second, invocation).unwrap();
            assert_eq!(status.status, InvocationStatus::Ended);
            assert!(status.output.is_none() && status.made.is_empty());
        }
        let note = read(&second, shared).unwrap();
        assert_eq!(note.output.unwrap()["label"], "shared note");
        assert_eq!(note.made, ["shared note"]);
    }

    /// An agent's turn lists, as its steps, the calls made under the run it noted, read through
    /// the broker's listing as its person's window reads it: not the writes of its own reply into
    /// the conversation it answers, and not a call of another run. A step read by its own id reads
    /// as itself, never as the turn it is a step of.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "end-to-end test covering turn steps, reply edits, and direct step reads"
    )]
    fn a_turn_lists_the_calls_its_run_made_as_its_steps() {
        let mut workspace = Workspace::new(WorkspaceId::from_u128(41), "Home");
        workspace.policy.set_owner("owner");
        let id = workspace.id().to_string();
        let mut tree = WorkspaceTree::default();
        tree.workspaces.push(workspace);
        let membership = tree.shared();
        let state =
            AppBrokerState::test_state_only(Some(membership.authority()), membership.services());
        let records = Arc::new(Invocations::default());
        state.serve_invocations(Arc::clone(&records));

        let person = Caller::local_person("owner").in_workspace(id.clone());
        let conversation = "tl:so.tilo.chat:conversations";
        let turn = asked(&records, &person, &id, ("agents", "agent:scout", "answer"));
        let run = Caller::local_agent("scout", "owner")
            .in_workspace(id.clone())
            .in_new_execution();
        // An action on this device's page remains available to its caller. Neither a
        // listing by id nor the conversation's steps may name it or expose its answer.
        let private = asked(
            &records,
            &run,
            &id,
            ("so.tilo.browser", "tl:so.tilo.browser:page-1", "read_page"),
        );
        records.keep_on_device(&id, &private);
        let answer = InvocationUpdate::Succeeded {
            invocation: private,
            output: tilo_actions::ActionOutput {
                value: Some(serde_json::json!({"page":"private article"})),
                resources: Vec::new(),
            },
        };
        records.answered(tilo_actions::remote::InvocationState::new(
            private,
            answer.clone(),
        ));
        assert_eq!(records.observe(&run, &private).unwrap().update, answer);
        assert!(
            state
                .invocation_listing(
                    &id,
                    &person,
                    &InvocationsQuery {
                        invocation: Some(private.0.to_string()),
                        ..InvocationsQuery::default()
                    }
                )
                .unwrap()
                .items
                .is_empty()
        );
        let step = asked(&records, &run, &id, ("so.tilo.tasks", "tasks", "new_task"));
        records.answered(tilo_actions::remote::InvocationState::new(
            step,
            InvocationUpdate::Succeeded {
                invocation: step,
                output: tilo_actions::ActionOutput {
                    value: None,
                    resources: vec!["tl:so.tilo.tasks:task-1".to_owned()],
                },
            },
        ));
        let reply = asked(&records, &run, &id, ("so.tilo.chat", conversation, "send"));
        records.answered(tilo_actions::remote::InvocationState::new(
            reply,
            InvocationUpdate::Succeeded {
                invocation: reply,
                output: tilo_actions::ActionOutput {
                    value: None,
                    resources: vec!["tl:so.tilo.chat:msg-1".to_owned()],
                },
            },
        ));
        let reply_edit_slash = asked(
            &records,
            &run,
            &id,
            (
                "so.tilo.chat",
                "tl:so.tilo.chat:conversations/msg-1",
                "edit",
            ),
        );
        // Real tilolang Chat messages are published as sibling ids (`tl:so.tilo.chat:<msg_id>`),
        // not `<conv_id>/<msg_id>`, and retried turns edit an existing reply with `turn` set.
        let reply_edit_made = asked(
            &records,
            &run,
            &id,
            ("so.tilo.chat", "tl:so.tilo.chat:msg-1", "edit"),
        );
        let mut retry_args = serde_json::Map::new();
        retry_args.insert("turn".into(), serde_json::json!(turn.0.to_string()));
        let retry_request = InvokeRequest::plain(
            RemoteActionTarget {
                provider: "so.tilo.chat".to_owned(),
                address: ActionAddress::new("tl:so.tilo.chat:msg-existing", "edit"),
            },
            retry_args,
        );
        records.record_waiting(
            &run,
            &retry_request,
            Some(&id),
            tilo_action_services::workspace_invocations::WaitingReason::NoAllowedDevice,
        );
        let reply_edit_retry = retry_request.invocation;
        let other = Caller::local_agent("scout", "owner")
            .in_workspace(id.clone())
            .in_new_execution();
        let elsewhere = asked(
            &records,
            &other,
            &id,
            ("so.tilo.tasks", "tasks", "new_task"),
        );
        records.note_steps_under(&turn, run.execution_id().unwrap(), conversation);

        let read = |named: tilo_actions::InvocationId| {
            let query = InvocationsQuery {
                limit: MOST,
                invocation: Some(named.0.to_string()),
                ..InvocationsQuery::default()
            };
            let page = state.invocations_of(&id, &person, &query, None).unwrap();
            page.items.into_iter().next().unwrap()
        };
        let turn_view = read(turn);
        assert_eq!(
            turn_view.calls,
            vec![turn.0.to_string(), step.0.to_string()],
            "the turn's steps are its run's calls, not its reply {reply:?}, reply edits ({reply_edit_slash:?}, {reply_edit_made:?}, {reply_edit_retry:?}), nor {elsewhere:?}"
        );
        assert_eq!(
            turn_view.changes, 0,
            "the turn itself made no workspace resources; status ticks are not workspace changes"
        );
        let step_view = read(step);
        assert_eq!(
            step_view.id,
            Some(step.0.to_string()),
            "a step reads as itself"
        );
        assert_eq!(
            step_view.changes, 1,
            "a step that created one resource reports one workspace change, not status-tick count"
        );
    }
}
