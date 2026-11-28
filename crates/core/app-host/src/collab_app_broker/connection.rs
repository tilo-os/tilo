//! The connection's authenticated ownership, as the broker checks it around each call that acts
//! beyond the channel's own record: a browser session, external moderation, a service request.
//! No public constructor: the route and original caller are retained from the admitted channel,
//! together with live launcher/host-worker ownership.

use super::{AdmittedJoinIdentity, AppReach, Arc, CrdtRoute, JoinedChannel};

/// Whether the device's one reader still lets a read's caller read its record, once it decided.
type StillReads = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// What a caller whose record its reader need not decide again answers.
fn reads_still() -> StillReads {
    Arc::new(|| Box::pin(std::future::ready(Ok(()))))
}

/// No public constructor. The route and original caller are retained from the
/// admitted channel, together with live launcher/host-worker ownership.
#[derive(Clone)]
pub struct NativeDocumentReadContext {
    route: CrdtRoute,
    certificate: tilo_user_identity::DeviceCert,
    resource_type: Option<String>,
    revalidate: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    still_reads: StillReads,
}

impl NativeDocumentReadContext {
    /// A context for `route` by `certificate`'s device with nothing else to check: what a test of
    /// a document owner outside this crate reads with.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn for_reader(route: CrdtRoute, certificate: tilo_user_identity::DeviceCert) -> Self {
        Self {
            route,
            certificate,
            resource_type: None,
            revalidate: Arc::new(|| Ok(())),
            still_reads: reads_still(),
        }
    }
    /// A context for `route` by `certificate`'s device that this device's broker admitted, as the
    /// seat answers a call the broker forwarded to it (`crate::seat`): only the broker
    /// reaches the seat, and it checks the connection before and after every call it forwards.
    #[must_use]
    pub fn seat_forwarded(
        route: CrdtRoute,
        certificate: tilo_user_identity::DeviceCert,
        resource_type: Option<String>,
    ) -> Self {
        Self {
            route,
            certificate,
            resource_type,
            revalidate: Arc::new(|| Ok(())),
            still_reads: reads_still(),
        }
    }
    pub fn route(&self) -> &CrdtRoute {
        &self.route
    }
    pub fn certificate(&self) -> &tilo_user_identity::DeviceCert {
        &self.certificate
    }
    pub fn resource_type(&self) -> Option<&str> {
        self.resource_type.as_deref()
    }
    /// Re-checks the admitted channel's live ownership and admission.
    ///
    /// # Errors
    /// The connection ended, the launch no longer holds the route, or admission was withdrawn.
    pub fn revalidate(&self) -> Result<(), String> {
        (self.revalidate)()
    }
    /// [`Self::revalidate`], and whether the device's one reader still lets the caller read the
    /// record: a channel that joined another app's record to read is decided again at every read,
    /// awaited where the read is.
    ///
    /// # Errors
    /// As [`Self::revalidate`], and why the reader no longer lets it read.
    pub async fn revalidate_read(&self) -> Result<(), String> {
        self.revalidate()?;
        (self.still_reads)().await
    }
}

impl JoinedChannel {
    /// Answer what the connection is: the original authenticated actor and the exact route the
    /// channel opened, decided by the host and not claimed by the app.
    pub(super) fn connection_answer(
        &self,
        request: runtime_collab::connection::ConnectionRequest,
    ) -> Result<runtime_collab::connection::ConnectionReply, String> {
        match request {
            runtime_collab::connection::ConnectionRequest::Snapshot => {
                let route = self.resource_route();
                let current = self
                    .state
                    .revalidate_admission(&route, &self.verified_identity)
                    .map_err(|error| error.to_string())?;
                let certificate = current
                    .certificate
                    .as_ref()
                    .ok_or("connection snapshot requires a certified actor")?;
                let snapshot = runtime_collab::connection::ConnectionSnapshot {
                    root: certificate.user_public_key,
                    device: certificate.device_public_key,
                    agent: current.agent_id.clone(),
                    app_id: route.app_id,
                    workspace: route.cluster_id,
                    document: route.document_id,
                };
                if !snapshot.valid() {
                    return Err("invalid authenticated connection snapshot".into());
                }
                Ok(runtime_collab::connection::ConnectionReply::Snapshot(
                    snapshot,
                ))
            }
        }
    }

    pub(super) fn document_read_context(&self) -> Result<NativeDocumentReadContext, String> {
        self.read_context()
    }
    /// The connection's context under this channel's ownership. A sealed read of the
    /// channel's own record needs no launcher ownership when the app has none: an app the
    /// person opened directly (an SDK app the runtime starts) reads its sealed record under
    /// its channel's admission, as its own sealed channel does. An agent never reads that way.
    fn read_context(&self) -> Result<NativeDocumentReadContext, String> {
        // The record the channel carries: a renamed app reads the one of the id it had before.
        let route = self.resource_route();
        let admitted = self.verified_identity.clone();
        let certificate = admitted
            .certificate
            .clone()
            .ok_or("a record read requires a certified caller")?;
        let local = self
            .lease
            .as_ref()
            .and_then(|lease| lease.local_media.clone());
        let state = Arc::downgrade(&self.state);
        let checked_route = route.clone();
        let read_only = self.reach() == Ok(AppReach::Reads);
        let still_reads = match local.as_ref() {
            Some(local) if read_only => self.still_reads(&admitted, &route, local.app_id.as_str()),
            _ => reads_still(),
        };
        // Every record of a workspace is sealed under its readers' keys; a store a process holds
        // alone carries no channel and reaches no context.
        let sealed = true;
        let revalidate = Arc::new(move || {
            let state = state.upgrade().ok_or("record read broker ended")?;
            if !state.is_accepting() {
                return Err("record read broker stopped".into());
            }
            if let Some(local) = local.as_ref() {
                // The launch's own routes, a record every app of its workspace
                // opens, or another app's record it joined to read: the owner's
                // grants decide the rest, below and in the owner's own
                // authorization.
                if launch_holds(local, &checked_route, read_only).is_none()
                    || admitted.agent_id.is_some()
                {
                    return Err("record launcher ownership ended".into());
                }
            } else if !sealed || admitted.agent_id.is_some() {
                return Err("a record read requires launcher ownership".into());
            }
            state
                .revalidate_admission(&checked_route, &admitted)
                .map(|_| ())
                .map_err(|_| "record admission ended".into())
        });
        let context = NativeDocumentReadContext {
            route,
            certificate,
            resource_type: self.resource_type.clone(),
            revalidate,
            still_reads,
        };
        context.revalidate()?;
        Ok(context)
    }
    /// Another app's record is read as the device's one reader lets the person read it, as the
    /// join decided, and again at every read: one it would ask about, the person allowed when it
    /// was joined.
    fn still_reads(
        &self,
        admitted: &AdmittedJoinIdentity,
        route: &CrdtRoute,
        app: &str,
    ) -> StillReads {
        let state = Arc::downgrade(&self.state);
        let address = super::session::route_address(route);
        let caller = admitted
            .certified_caller(&address.workspace, false)
            .through_app(app);
        Arc::new(move || {
            let (state, address, caller) = (state.clone(), address.clone(), caller.clone());
            Box::pin(async move {
                use tilo_actions::remote::ActionCallError::ConfirmationRequired;
                let ended = || "the read of another app's record ended".to_owned();
                let reads = state
                    .upgrade()
                    .and_then(|state| state.records())
                    .ok_or_else(ended)?;
                match reads.may_read(&caller, &address).await {
                    Ok(()) | Err(ConfirmationRequired(_)) => Ok(()),
                    Err(_) => Err(ended()),
                }
            })
        })
    }

    pub(super) fn continuation_instance(&self) -> Result<u64, String> {
        self.route()
            .document_id
            .strip_prefix("continuation:")
            .ok_or_else(|| "continuation requires a durable shell tab id".to_owned())?
            .parse::<u64>()
            .map_err(|error| format!("continuation names no durable shell tab id: {error}"))
    }
}

/// Whether `local`'s live launch holds `route` in its own workspace: `Some(true)`
/// for a record of its own, `Some(false)` for another app's it reads — one
/// every app of the workspace opens ([`collab_types::workspace_document`]), or
/// one it joined `read_only` as its surface declares — and `None` otherwise.
fn launch_holds(
    local: &super::app_process::LocalAppConnection,
    route: &CrdtRoute,
    read_only: bool,
) -> Option<bool> {
    if !local.current() || local.workspace_id != route.cluster_id {
        return None;
    }
    if local.app_id == route.app_id {
        return Some(true);
    }
    (read_only
        || collab_types::shared_workspace_document(&route.app_id, &route.document_id).is_some())
    .then_some(false)
}
