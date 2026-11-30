//! Exact-source discovery using the host's already-owned channel state.
use super::readings::Governance;
use super::{HostedWorkspace, SystemTime, Workspaces};
use collab_types::DocumentRoute;
use tilo_action_policy::MemberAccess;
use tilo_actions::remote::Caller;
use tilo_server_protocol::WorkspaceId;

/// The policy a workspace's records are read under, as its governance decides it at the
/// moment of the read: the caller's member access and the workspace's sandbox, at `unix_time`
/// (what an authority's expiry is read against).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewReadPolicy {
    /// The hosted workspace whose current policy authorized the exact source record.
    pub workspace: String,
    /// The certified caller's current member access in the workspace.
    pub access: MemberAccess,
    /// The workspace's current sandbox capabilities.
    pub sandbox: Vec<tilo_capabilities::CapOverride>,
    /// Host time used to evaluate capability expiry.
    pub unix_time: u64,
}

/// An existing verified source snapshot, for view discovery only.
pub struct ViewDocument {
    /// Replayed snapshot; never returned in the public metadata response.
    pub bytes: Vec<u8>,
    /// Content revision for catalogue freshness.
    pub revision: String,
}

const MAX_VIEW_DOCUMENT_BYTES: usize = 16 * 1024 * 1024;

impl Governance<'_> {
    /// The access `caller` holds here now: only a person on a device this
    /// workspace certified, whose certificate is current and whose membership
    /// it still records. A revoked device, a removed member and a stranger hold
    /// none. What a member may do with what they find is decided per action, by
    /// this access.
    fn admitted(&self, caller: &Caller) -> Option<MemberAccess> {
        if !caller.acting().is_person() {
            return None;
        }
        let device = *caller.device_public_key()?;
        let user = caller.user_public_key()?;
        if !self
            .peer
            .certificates()
            .iter()
            .any(|cert| cert.device_public_key == device && &cert.user_public_key == user)
        {
            return None;
        }
        self.peer.permissions(device, tilo_clock::wall()).ok()
    }

    /// Whether `caller` is someone this workspace admits.
    fn admits(&self, caller: &Caller) -> bool {
        self.admitted(caller).is_some()
    }

    /// `caller`'s access across the workspace now and its sandbox: what
    /// every record's policy holds before the record's own read is checked.
    fn workspace_policy(&self, caller: &Caller) -> Option<ViewReadPolicy> {
        let access = self.admitted(caller)?;
        let sandbox = self.peer.governance().member_sandbox().ok()?;
        Some(ViewReadPolicy {
            workspace: self.workspace.to_owned(),
            access,
            sandbox,
            unix_time: tilo_clock::wall()
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_secs(),
        })
    }

    fn view_read_policy(
        &self,
        caller: &Caller,
        app: &str,
        resource: &str,
    ) -> Option<ViewReadPolicy> {
        let device = *caller.device_public_key()?;
        self.peer
            .check_document_read(device, app, resource, tilo_clock::wall())
            .ok()?;
        self.workspace_policy(caller)
    }
}

impl HostedWorkspace {
    /// Called while holding this hosted workspace's lock, including before keys.
    fn view_read_policy(
        &self,
        caller: &Caller,
        app: &str,
        resource: &str,
    ) -> Option<ViewReadPolicy> {
        Governance {
            peer: &self.peer(),
            workspace: self.workspace(),
        }
        .view_read_policy(caller, app, resource)
    }
}

impl Workspaces {
    /// Whether the workspace `workspace` hosts here admits `caller`: false
    /// for a workspace it does not host, and for anyone its governance does
    /// not certify a device for.
    pub async fn admits(&self, workspace: WorkspaceId, caller: &Caller) -> bool {
        self.governing(workspace, |runtime| runtime.admits(caller))
            .await
            .unwrap_or(false)
    }

    /// Every valid shortcut saved in `workspace`.
    pub async fn workspace_shortcuts(
        &self,
        workspace: WorkspaceId,
    ) -> Vec<tilo_automation::Shortcut> {
        self.governing(workspace, |runtime| {
            runtime
                .peer
                .workspace()
                .workspace_shortcuts()
                .into_iter()
                .filter_map(|saved| {
                    saved
                        .decode()
                        .inspect_err(|error| {
                            tracing::warn!(
                                workspace = %workspace,
                                shortcut = saved.id(),
                                %error,
                                "saved workspace shortcut does not decode"
                            );
                        })
                        .ok()
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    pub async fn resource_view_policy(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
        app: &str,
        record: &str,
    ) -> Option<ViewReadPolicy> {
        self.governing(workspace, |runtime| {
            runtime.view_read_policy(caller, app, record)
        })
        .await
        .flatten()
    }

    /// `caller`'s access across the workspace `workspace` hosted here,
    /// with no record's read checked: what a workspace's content and its new
    /// records are decided by.
    pub async fn workspace_policy(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
    ) -> Option<ViewReadPolicy> {
        self.governing(workspace, |runtime| runtime.workspace_policy(caller))
            .await
            .flatten()
    }

    pub async fn resource_view_document(
        &self,
        workspace: WorkspaceId,
        caller: &Caller,
        source: &DocumentRoute,
    ) -> Result<ViewDocument, String> {
        if source.workspace_id().ok() != Some(workspace) {
            return Err("source workspace mismatch".into());
        }
        let state = self
            .workspace(&source.cluster_id)
            .await
            .map_err(|error| error.to_string())?;
        let runtime = state.lock().await;
        if runtime.workspace_id() != workspace {
            return Err("source workspace mismatch".into());
        }
        // This guard is under the same lock as key access and replay. Revocation
        // cannot slip between a prior policy lookup and the first key access.
        runtime
            .view_read_policy(caller, &source.app_id, &source.document)
            .ok_or("resource read not permitted")?;
        let keys = match runtime.route_keys().await {
            Some(Ok(keys)) => Some(keys),
            _ => None,
        };
        let primary_host = (source.document.is_empty()
            && runtime.peer().holds_document(&source.app_id, ""))
        .then_some(runtime.record.owner.device_public_key);
        if keys.is_none() && primary_host.is_none() {
            return Err(if runtime.seals() {
                "source channel keys unavailable".into()
            } else {
                "this host takes part in no channel of the source's workspace".into()
            });
        }
        let retained = self
            .inner
            .records
            .view_channel(
                runtime.workspace_id(),
                neighbour_wire::app_document_group(&source.app_id, &source.document),
                MAX_VIEW_DOCUMENT_BYTES,
            )
            .await?;
        let bytes = replay_source(source, keys.as_ref(), primary_host, retained)?;
        runtime
            .view_read_policy(caller, &source.app_id, &source.document)
            .ok_or("resource read not permitted")?;
        drop(runtime);
        drop(state);
        Ok(ViewDocument {
            revision: blake3::hash(&bytes).to_hex().to_string(),
            bytes,
        })
    }
}

fn replay_source(
    source: &DocumentRoute,
    keys: Option<&key_group::ContentKeys>,
    primary_host: Option<[u8; 32]>,
    retained: Vec<crate::workspace_documents::RetainedBody>,
) -> Result<Vec<u8>, String> {
    let mut transfers = collab_types::Transfers::default();
    let mut doc = automerge::AutoCommit::new();
    let mut bytes = 0usize;
    let mut found = false;
    for retained in retained {
        let Ok(neighbour_wire::NeighbourMsg::AppDocument {
            app_id,
            cluster_id,
            document_id,
            envelope,
            ..
        }) = tilo_failure::ignored!(
            "a retained write that does not decode is reported where the host takes it in",
            neighbour_wire::NeighbourMsg::decode(&retained.body)
        )
        else {
            continue;
        };
        if app_id != source.app_id
            || cluster_id != source.cluster_id
            || document_id != source.document
        {
            continue;
        }
        match envelope.encryption.as_ref() {
            Some(_) => {}
            None if primary_host == Some(retained.author) => {}
            _ => return Err("source encrypted channel mismatch".into()),
        }
        bytes = bytes
            .checked_add(retained.body.len())
            .ok_or("source replay exceeds read budget")?;
        if bytes > MAX_VIEW_DOCUMENT_BYTES {
            return Err("source replay exceeds read budget".into());
        }
        let frame =
            tilo_peer_state::document_frame::open_frame(&retained.body, retained.author, keys)
                .map_err(|error| error.to_string())?
                .ok_or("source frame missing")?;
        let plaintext = frame
            .decrypted_payload
            .as_deref()
            .unwrap_or(&frame.envelope.payload);
        if let Some(mutation) = transfers.take(frame.author, plaintext)? {
            let (collab_types::DocumentMutation::Snapshot(change)
            | collab_types::DocumentMutation::Incremental(change)) = mutation;
            tilo_automerge::ApplyIncoming::load_incoming(&mut doc, &change)
                .map_err(|error| error.to_string())?;
            found = true;
        }
    }
    if !found || !transfers.is_empty() || !doc.get_missing_deps(&[]).is_empty() {
        return Err("existing source is not completely retained".into());
    }
    Ok(doc.save())
}
