//! What a server does as its entry in the admin workspace's document says.
//!
//! The document ([`tilo_workspace_service::workspaces::servers::SERVERS`]) is the one place a server's configuration
//! lives. Every device of the person partakes in the admin workspace, so each
//! one applies the document it reads:
//!
//! - Which workspaces a server holds is each workspace's governance. A device
//!   that administers a workspace hands a planned machine the workspaces its plan
//!   names once, and takes a retired server out; every enrolled server takes
//!   part in the Servers workspace. Every holder of the Servers workspace does
//!   that, server or desktop alike ([`tilo_workspace_service::workspaces::servers::attach::attach_named`]).
//! - Each server writes the update policy it follows
//!   ([`super::policy`]) and the device configuration it applies
//!   ([`tilo_workspace_service::workspaces::servers::device`]), reports what the root helper said it applied in
//!   the entry's own status, goes by the name its entry gives it, and, once
//!   retired, lets go of every workspace it holds.
//! - Every holder refuses the key of each retired server: the revocation its
//!   person's root signed is in its entry ([`tilo_workspace_service::workspaces::servers::refuse_retired`]).
//!
//! [`follow`] applies the document as it stands, and again after each change to
//! it. Nothing here remembers a setting of its own: what a server is is what
//! its entry says.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::future::BoxFuture;
use tilo_workspace_service::workspaces::servers::attach::retry_after;
use tilo_workspace_service::workspaces::{ResourceWrite, Workspaces};

use super::policy;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_workspace_service::workspaces::servers::{SERVERS, device, device_id, read};

/// The file in a server's state root that says it was retired, which its
/// machine reads to start its daemon no more.
pub(crate) const RETIRED: &str = "decommissioned";

/// Where a server writes what its entry asks of the machine, for the root
/// helpers to apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requests {
    /// The update policy it follows.
    pub policy: PathBuf,
    /// The configuration of the machine itself.
    pub device: device::Paths,
}

impl Requests {
    /// The requests beside the update policy at `policy`, so a test or an
    /// embedder keeps them all in one directory.
    #[must_use]
    pub fn at(policy: impl Into<PathBuf>) -> Self {
        let policy = policy.into();
        let dir = policy
            .parent()
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        Self {
            policy,
            device: device::Paths::under(&dir),
        }
    }
}

/// What applying the servers' document did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each says whether one part of the document applied; they are read one at a time"
)]
pub struct Applied {
    /// The workspaces this device attached a server to.
    pub held: Vec<String>,
    /// The workspaces this device detached a server from, and the ones a
    /// retired server let go of.
    pub released: Vec<String>,
    /// Whether this device's own entry was found.
    pub offered: bool,
    /// Whether the update policy a server follows was written.
    pub policy: bool,
    /// The revision of the device configuration written, when it changed.
    pub device_config: Option<String>,
    /// Whether the machine's last report became the entry's status.
    pub device_status: bool,
    /// Whether this device's own entry says it was retired.
    pub retired: bool,
}

/// Apply the admin workspace's [`SERVERS`] document as it stands: attach and
/// detach the servers of the workspaces this device hosts, and apply this
/// device's own entry, its requests written where the root helpers read them.
///
/// # Errors
/// The document could not be read, or a workspace's hosts could not be changed.
pub async fn reconcile_into(
    workspaces: &Workspaces,
    requests: &Requests,
) -> Result<Applied, String> {
    // A server whose key its person's root revoked is retired, whatever its
    // copy of the Servers workspace says, or whether it still keeps one.
    if revoked(workspaces) {
        return let_go(workspaces).await;
    }
    let mut servers = read(workspaces).await?;
    let cert = workspaces.device_cert().clone();
    let own = device_id(&cert.device_public_key);
    // Asked to retire, it retires its own entry while every holder still
    // reaches it, before it lets go of everything below.
    if servers
        .servers
        .get(&own)
        .is_some_and(|server| !server.retired && !server.revocation.is_empty())
    {
        tilo_workspace_service::workspaces::servers::apply(
            workspaces,
            tilo_workspace_service::workspaces::servers::Servers::RETIRE_SERVER.with(own.clone()),
        )
        .await?;
        // Its retirement is kept by another holder before it refuses its own key below: once
        // the revocation reaches them, they refuse whatever this device writes after it, its
        // retirement included.
        let admin = person_workspace_id(&cert.user_public_key);
        if let Err(error) = workspaces.taken_in_elsewhere(&admin).await {
            tracing::warn!(%error, "a server retired its entry, and no other holder said it keeps that");
        }
        servers = read(workspaces).await?;
    }
    // Every device of the person refuses the key of each retired server,
    // this one's own among them.
    tilo_workspace_service::workspaces::servers::refuse_retired(workspaces, &servers).await?;
    let own_entry = servers.servers.get(&own);
    if own_entry.is_some_and(|server| server.retired) {
        return let_go(workspaces).await;
    }
    let mut applied = Applied {
        offered: own_entry.is_some(),
        ..Applied::default()
    };
    // Every holder of the Servers workspace applies this part of the
    // document first: each enrolled server takes part in the workspace, a
    // planned machine gets the workspaces its plan names once, and a retired
    // server is taken out of every workspace. The same pass runs on every
    // device of the person, so it is applied where it is written rather than
    // only on a server.
    let attached =
        tilo_workspace_service::workspaces::servers::attach::attach_named(workspaces).await?;
    if let Some(entry) = own_entry {
        let settings = apply_settings(workspaces, &cert, entry, requests).await?;
        applied.policy = settings.policy;
        applied.device_config = settings.device_config;
        applied.device_status = settings.device_status;
    }
    applied.held = attached.held;
    applied.released.extend(attached.released);
    Ok(applied)
}

/// Whether this device's own person's root revoked its key: a verified entry
/// in the list it refuses keys by, however that entry reached it. A server
/// retired while it was away learns it so: every device of its person refuses
/// it, and its entry in their Servers workspace never reaches it.
fn revoked(workspaces: &Workspaces) -> bool {
    let cert = workspaces.device_cert();
    workspaces
        .revocations()
        .is_revoked(&cert.user_public_key, &cert.device_public_key)
}

/// What a retired server does: it serves nothing, so it lets go of everything
/// it holds, and its files stay for a later entry that wants them.
async fn let_go(workspaces: &Workspaces) -> Result<Applied, String> {
    let mut applied = Applied {
        retired: true,
        ..Applied::default()
    };
    for summary in workspaces.list().await {
        workspaces.release(&summary.workspace).await?;
        applied.released.push(summary.workspace);
    }
    Ok(applied)
}

/// Apply this device's own entry to itself: the update policy it follows, the
/// configuration of its machine, and the report the machine's root helper
/// left, which becomes the entry's status so the person reads what it applied
/// or why not.
async fn apply_settings(
    workspaces: &Workspaces,
    cert: &tilo_user_identity::DeviceCert,
    entry: &tilo_workspace_service::workspaces::servers::Server,
    requests: &Requests,
) -> Result<Applied, String> {
    let mut applied = Applied {
        policy: policy::write(entry, &requests.policy)?,
        device_config: device::write(entry, &requests.device)?,
        ..Applied::default()
    };
    // The workspaces it holds show it by the name its entry gives it.
    if !entry.label.is_empty() {
        workspaces.name_holder(&entry.label).await;
    }
    if let Some(status) = device::report(&requests.device)
        && entry.device.status != status
    {
        tilo_workspace_service::workspaces::servers::apply(
            workspaces,
            tilo_workspace_service::workspaces::servers::Servers::REPORT_DEVICE_CONFIG.with((
                device_id(&cert.device_public_key),
                status.revision,
                status.state,
                status.detail,
            )),
        )
        .await?;
        applied.device_status = true;
    }
    Ok(applied)
}

/// Apply the document now, and again after each change to it, to the admin
/// workspace's holders or to what this device refuses, for as long as
/// `workspaces` lives, writing the requests to what `requests` names, with
/// its state at `state_root`. A change another holder wrote
/// reaches this one as its copy takes it in; one this device wrote, as it is
/// committed. A server handed the workspace after it started applies it as
/// the hand-over lands.
///
/// When the configuration of the machine itself changed and `endpoint` is the
/// one this device is reached at, the network change is confirmed once this
/// device is reached again ([`device::confirm`]); without a
/// confirmation the root helper puts the previous network back.
#[must_use]
pub fn follow(
    workspaces: &Workspaces,
    requests: Requests,
    endpoint: Option<iroh::Endpoint>,
    state_root: PathBuf,
) -> Following {
    let workspaces = workspaces.clone();
    let admin = person_workspace_id(&workspaces.device_cert().user_public_key);
    let mut authority = tilo_workspace_service::authority_epoch::subscribe();
    authority.mark_unchanged();
    let hears = Changes {
        writes: workspaces.document_writes(),
        governance: workspaces.governance_changes(),
        authority,
        admin,
    };
    Following(Some(tokio::spawn(async move {
        following(
            move || {
                let (workspaces, requests, endpoint, state_root) = (
                    workspaces.clone(),
                    requests.clone(),
                    endpoint.clone(),
                    state_root.clone(),
                );
                async move {
                    apply_now(&workspaces, &requests, endpoint.as_ref(), &state_root).await
                }
            },
            hears,
        )
        .await;
    })))
}

/// A change that wakes the pass applying the servers' document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    /// The document, a workspace's governance, or what this device refuses changed: apply it as
    /// it stands.
    Changed,
    /// A change to something the document says nothing of.
    Unchanged,
    /// What this follows ended.
    Closed,
}

/// What wakes the following of the servers' document.
trait Hears {
    /// The next change, once one comes.
    fn heard(&mut self) -> BoxFuture<'_, Heard>;

    /// Forget what a failed pass heard: what it changed itself, and what changed meanwhile,
    /// which the pass made now reads.
    fn reset(&mut self);
}

/// The changes a server following the document hears.
struct Changes {
    writes: tokio::sync::broadcast::Receiver<ResourceWrite>,
    governance: tokio::sync::broadcast::Receiver<String>,
    /// A revocation of this device's key changes no document: it reaches the list every
    /// admission reads, which announces the change itself.
    authority: tokio::sync::watch::Receiver<u64>,
    admin: String,
}

impl Changes {
    async fn heard(&mut self) -> Heard {
        let admin = self.admin.as_str();
        let ours = tokio::select! {
            write = self.writes.recv() => match write {
                // The app keeps one document, so any write to it is this one.
                Ok(ResourceWrite { workspace, app, .. }) => {
                    Some(workspace == admin && app == SERVERS.0)
                }
                // A device that fell behind applies the document as it stands, which is what
                // every change asked for anyway.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some(true),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
            },
            change = self.governance.recv() => match change {
                Ok(workspace) => Some(workspace == admin),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some(true),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
            },
            // What this device refuses may have narrowed: apply the document as it stands,
            // which asks again whether its own key is revoked.
            _ = self.authority.changed() => Some(true),
        };
        match ours {
            Some(true) => Heard::Changed,
            Some(false) => Heard::Unchanged,
            None => Heard::Closed,
        }
    }
}

impl Hears for Changes {
    fn heard(&mut self) -> BoxFuture<'_, Heard> {
        Box::pin(Changes::heard(self))
    }

    fn reset(&mut self) {
        self.writes = self.writes.resubscribe();
        self.governance = self.governance.resubscribe();
    }
}

/// Follow the servers' document, `document` applying it, for as long as `hears` hears: a pass
/// now, then one after each change it hears. A pass that failed is made again after a wait that
/// grows with each failure and is spread ([`retry_after`]), and is not made again on each change
/// heard meanwhile: a peer that is away would otherwise be dialled as fast as the document
/// changes, and what a failed pass changed itself would start the next at once. A pass that
/// applied resets the wait.
///
/// Nothing here says a server is reachable again: a member copy watches the device serving it
/// ([`tilo_workspace_service::workspaces::Workspaces::member_up`]), but a server is reached
/// through the servers' document, which carries no link of its own. The wait grows and is
/// spread until the pass applies.
async fn following<A, F, H>(mut document: A, mut hears: H)
where
    A: FnMut() -> F,
    F: Future<Output = Result<(), String>>,
    H: Hears,
{
    let mut failed = Duration::ZERO;
    loop {
        match document().await {
            Ok(()) => failed = Duration::ZERO,
            Err(error) => {
                failed = retry_after(failed, false);
                tracing::warn!(
                    %error,
                    retry_in_s = failed.as_secs().max(1),
                    "the servers' document was not applied"
                );
            }
        }
        if !failed.is_zero() {
            tokio::time::sleep(failed).await;
            hears.reset();
            continue;
        }
        loop {
            match hears.heard().await {
                Heard::Changed => break,
                Heard::Unchanged => {}
                Heard::Closed => return,
            }
        }
    }
}

/// The task following the Servers workspace's document, which reaches the device over the
/// endpoint it was given: it runs until whoever asked for it drops this, which aborts it, so
/// nothing that outlives a stopped server keeps the endpoint it bound.
pub struct Following(Option<tokio::task::JoinHandle<()>>);

impl Following {
    /// Wait until the document is no longer followed here.
    pub async fn wait(mut self) {
        // Awaited where it is kept: a stop that ends the waiting task drops this, which then
        // stops the following too, rather than leaving it running with the endpoint.
        if let Some(task) = self.0.as_mut() {
            let _ = task.await;
        }
    }

    /// Stop following, as a server that stops does with the record it followed.
    pub fn abort(&self) {
        if let Some(task) = self.0.as_ref() {
            task.abort();
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

/// [`reconcile_into`], with what it did in the log rather than in an answer,
/// and a changed machine configuration confirmed once the device is reached
/// again. Answers why the document was not applied, for the wait before the
/// next pass.
async fn apply_now(
    workspaces: &Workspaces,
    requests: &Requests,
    endpoint: Option<&iroh::Endpoint>,
    state_root: &Path,
) -> Result<(), String> {
    let applied = match reconcile_into(workspaces, requests).await {
        Ok(applied) if applied != Applied::default() => {
            // Finding its own entry changes nothing: every apply finds it, and the document is
            // applied at each write to it.
            if applied
                != (Applied {
                    offered: applied.offered,
                    ..Applied::default()
                })
            {
                tracing::info!(?applied, "the servers' document applied");
            }
            // A retired server stays out of service: the machine does not
            // start its daemon again once it reads this.
            let retired = state_root.join(RETIRED);
            if applied.retired
                && !retired.exists()
                && let Err(error) = std::fs::write(&retired, b"retired\n")
            {
                tracing::warn!(%error, "a retired server did not note it is out of service");
            }
            if let (Some(revision), Some(endpoint)) = (applied.device_config, endpoint)
                && device::awaits_confirmation(&requests.device)
            {
                tokio::spawn(device::confirm(
                    requests.device.clone(),
                    endpoint.clone(),
                    revision,
                ));
            }
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(error) => Err(error),
    };
    apply_web(workspaces).await;
    applied
}

/// Apply this server's own entry's web UI setting: a server whose person turned it off
/// stops serving its browsers at once, and one they turned back on serves them again.
/// An entry that says nothing serves one, as its image comes.
async fn apply_web(workspaces: &Workspaces) {
    let cert = workspaces.device_cert().clone();
    let Ok(servers) = read(workspaces).await else {
        return;
    };
    let Some(entry) = servers.servers.get(&device_id(&cert.device_public_key)) else {
        return;
    };
    let serving = entry.web != tilo_workspace_service::workspaces::servers::WEB_SERVED[1];
    if let Err(error) = workspaces.serve_web(serving) {
        tracing::debug!(%error, "this server's web UI did not follow its entry");
    }
}

#[cfg(test)]
mod retry_tests {
    use super::{Heard, Hears, following};
    use futures::future::BoxFuture;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// A wake source that always has a change ready, as a document changing under a pass that
    /// keeps failing would.
    struct Flood;

    impl Hears for Flood {
        fn heard(&mut self) -> BoxFuture<'_, Heard> {
            Box::pin(std::future::ready(Heard::Changed))
        }

        fn reset(&mut self) {}
    }

    /// A peer that refuses every pass is dialled a bounded number of times: the pass is made
    /// again after a wait that grows with each failure, never on each change it hears. Without
    /// the wait it would be dialled as fast as the changes come — hundreds of times in seconds.
    #[tokio::test(start_paused = true)]
    async fn a_refused_peer_is_dialled_a_bounded_number_of_times() {
        let dials = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&dials);
        let following = tokio::spawn(following(
            move || {
                counting.fetch_add(1, Ordering::Relaxed);
                std::future::ready(Err("a peer that refuses".to_owned()))
            },
            Flood,
        ));
        tokio::time::sleep(Duration::from_secs(5)).await;
        following.abort();
        let dialled = dials.load(Ordering::Relaxed);
        assert!(
            (2..=4).contains(&dialled),
            "a refused peer was dialled {dialled} times in five seconds"
        );
    }
}
