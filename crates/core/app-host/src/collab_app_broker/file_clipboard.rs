//! Local Files offers use actual launcher ownership and the existing action policy.
use super::{Arc, JoinedChannel, Rc};
use crate::BrokerError;
use crate::services::FileClipboardContext;
use runtime_collab::file_clipboard::{Command, MAX_WIRE_BYTES};
use tilo_actions::{ActionKind, InvocationId};

impl JoinedChannel {
    fn clipboard_original(
        &self,
        parent: Option<InvocationId>,
    ) -> Result<Option<super::PendingInvocation>, String> {
        let Some(parent) = parent else {
            return Ok(None);
        };
        let registry = self
            .state
            .pending_invocations
            .lock()
            .map_err(|_| "invocation registry unavailable")?;
        let matched = registry
            .values()
            .filter(|p| p.peer_id == self.peer_id && p.update.invocation() == parent)
            .take(2)
            .cloned()
            .collect::<Vec<_>>();
        drop(registry);
        match matched.as_slice() {
            [pending] if pending.cancellation_requested_at.is_none() => Ok(Some(pending.clone())),
            _ => Err("original clipboard invocation cancelled, absent or ambiguous".into()),
        }
    }

    fn file_clipboard_context(
        &self,
        parent: Option<InvocationId>,
        action: &str,
        command: &Command,
    ) -> Result<FileClipboardContext, String> {
        let local = self
            .media_request_context(false)
            .map_err(|error| error.to_string())?;
        if local.app_id() != "so.tilo.file-explorer" {
            return Err("local file offers belong only to admitted Files windows".into());
        }
        let original = self.clipboard_original(parent)?;
        if original.as_ref().is_some_and(|pending| {
            pending
                .original
                .as_ref()
                .is_none_or(|data| !data.permits_clipboard_command(command))
        }) {
            return Err("original invocation does not authorize this clipboard command".into());
        }
        let route = self.route();
        let workspace = route.cluster_id.clone();
        let window = route.channel_key();
        let duplicate = self.clipboard_descriptor_source()?;
        let owner = if let Some(pending) = &original {
            let actor = pending
                .caller
                .as_ref()
                .and_then(|caller| caller.current(&self.state))
                .map(|caller| self.state.caller_actor(&caller))
                .ok_or("original clipboard caller unavailable")?;
            actor.actor().clone()
        } else {
            self.verified_identity.broker_actor().actor().clone()
        };
        let local_action = action.to_owned();
        let (peer, admitted) = (self.peer_id, self.verified_identity.clone());
        let app_id = route.app_id.clone();
        let state = Arc::downgrade(&self.state);
        let check = Arc::new(move |needed: ActionKind| {
            local.revalidate()?;
            let state = state.upgrade().ok_or("clipboard broker retired")?;
            if !state.is_accepting() {
                return Err("clipboard broker retired".into());
            }
            let actor =
                clipboard_actor(&state, &route, &admitted, original.as_ref(), needed, peer)?;
            let now = state
                .checked_policy_time(original.as_ref().and_then(|p| p.policy_time.as_ref()))?
                .1
                / 1_000_000_000;
            let membership = state
                .membership
                .clone()
                .ok_or("clipboard workspace authority unavailable")?;
            drop(state);
            let action = original
                .as_ref()
                .and_then(|p| p.original.as_ref())
                .map_or(local_action.as_str(), |data| data.clipboard_action());
            // Local Files controls operate on the framework root resource.
            // Continued actions retain their originally addressed resource.
            let resource = original
                .as_ref()
                .and_then(|p| p.original.as_ref())
                .map_or("files.folder", |data| data.clipboard_resource());
            let kind = original
                .as_ref()
                .and_then(|p| p.original.as_ref())
                .map_or("files.folder", |data| data.clipboard_resource_kind());
            if !matches!(needed, ActionKind::Read | ActionKind::Undoable) {
                return Err("unsupported clipboard permission".into());
            }
            membership
                .decide_in_workspace(&route.cluster_id, |space| {
                    let space = space.ok_or("clipboard workspace ended")?;
                    let node = tilo_actions::action_node(
                        &space.policy.node(),
                        &route.app_id,
                        kind,
                        resource,
                        None,
                        action,
                    );
                    if !actor.may_in(space, &node, needed, now) {
                        return Err("clipboard caller no longer has the required permission");
                    }
                    Ok(())
                })?
                .map_err(str::to_owned)
        });
        Ok(FileClipboardContext {
            // The clipboard service's session is the connection's, ended
            // with its process.
            peer: self.connection_id,
            window,
            app_id,
            duplicate,
            workspace,
            owner,
            check,
        })
    }

    pub(super) fn file_clipboard_dispatch(
        self: Rc<Self>,
        bytes: &[u8],
        parent: &[u8],
    ) -> Result<super::wire::FileAnswer, BrokerError> {
        let failed = |message: String| BrokerError::failed(message);
        if bytes.len() > MAX_WIRE_BYTES {
            return Err(failed("clipboard command exceeds bound".into()));
        }
        let command: Command =
            serde_json::from_slice(bytes).map_err(|error| failed(error.to_string()))?;
        if !command.valid() {
            return Err(failed("invalid clipboard command".into()));
        }
        // Whatever this command names and does not take, it releases: a
        // handed-over object lives no longer than the request naming it.
        let handed = HandedRelease {
            descriptors: self.handed_descriptors(),
            numbers: command
                .selected()
                .map(|selected| selected.descriptor)
                .collect(),
        };
        let parent = launch_parent(parent)?;
        let action = match &command {
            Command::Publish { cut: false, .. }
            | Command::Capture { .. }
            | Command::CaptureNamed { .. }
            | Command::Release { .. } => "copy-selection",
            Command::Publish { cut: true, .. } => "cut-selection",
            Command::Undo { .. } => "undo",
            Command::Redo { .. } => "redo",
            Command::Recover { .. } => "recover-clipboard-transfers",
            Command::RestoreTrash { .. } => "restore",
            Command::Paste { .. }
            | Command::Snapshot
            | Command::Observe { .. }
            | Command::Cancel { .. } => "paste",
        };
        let context = self
            .file_clipboard_context(parent, action, &command)
            .map_err(failed)?;
        let service = self
            .state
            .services
            .file_clipboard
            .clone()
            // The person's clipboard, which a view opened for someone else finds none of.
            .filter(|_| !self.opened_for_someone_else())
            .ok_or_else(|| failed("local Files clipboard unavailable".into()))?;
        // The clipboard may be the seat's to ask, over a link the broker's event loop carries:
        // awaited, so the loop keeps carrying it. What the command names and does not take is
        // released once it is answered.
        Ok(Box::pin(async move {
            let reply = service.command(&context, command).await.map_err(failed)?;
            drop(handed);
            let reply = serde_json::to_vec(&reply).map_err(|error| failed(error.to_string()))?;
            if reply.len() > MAX_WIRE_BYTES {
                return Err(failed("clipboard reply exceeds bound".into()));
            }
            Ok(reply)
        }))
    }
}

fn launch_parent(bytes: &[u8]) -> Result<Option<InvocationId>, BrokerError> {
    if bytes.is_empty() {
        return Ok(None);
    }
    uuid::Uuid::from_slice(bytes)
        .map(|id| Some(InvocationId(id)))
        .map_err(|_| BrokerError::failed("invalid original launch invocation".into()))
}

struct HandedRelease {
    descriptors: Option<runtime_portal::descriptors::ReceivedDescriptors>,
    numbers: Vec<u32>,
}
impl Drop for HandedRelease {
    fn drop(&mut self) {
        if let Some(descriptors) = &self.descriptors {
            descriptors.discard(self.numbers.drain(..));
        }
    }
}

fn clipboard_actor(
    state: &super::AppBrokerState,
    route: &super::CrdtRoute,
    admitted: &super::AdmittedJoinIdentity,
    original: Option<&super::PendingInvocation>,
    needed: ActionKind,
    peer: u64,
) -> Result<super::BrokerActor, String> {
    let actor = if let Some(pending) = original {
        let data = pending
            .original
            .as_ref()
            .ok_or("original clipboard ownership unavailable")?;
        data.revalidate_clipboard_origin(state)?;
        let registry = state
            .pending_invocations
            .lock()
            .map_err(|_| "invocation registry unavailable")?;
        let cancelled = registry.values().any(|current| {
            current.peer_id == peer
                && current.update.invocation() == pending.update.invocation()
                && current.cancellation_requested_at.is_some()
        });
        drop(registry);
        if cancelled || pending.cancellation_fence.load(super::Ordering::Acquire) {
            return Err("original clipboard invocation cancelled".into());
        }
        if !data.permits_clipboard(needed) {
            return Err("original clipboard authority lapsed".into());
        }
        let caller = pending
            .caller
            .as_ref()
            .and_then(|caller| caller.current(state))
            .ok_or("original clipboard caller no longer admitted")?;
        if caller.execution_id().is_some() && !caller.execution_is_live() {
            return Err("original clipboard execution ended".into());
        }
        state.caller_actor(&caller)
    } else {
        state
            .revalidate_admission(route, admitted)
            .map_err(|error| error.to_string())?
            .broker_actor()
    };
    Ok(actor)
}
