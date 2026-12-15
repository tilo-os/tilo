//! Handing the workspaces this device hosts to the person's servers.
//!
//! Which workspaces a server holds is each workspace's governance: its holders
//! list names the server, and the workspace's actions add, move and remove it.
//! The Servers workspace's document ([`super::SERVERS`]) adds only what
//! governance cannot say yet or must follow:
//!
//! - every server of the person takes part in the Servers workspace itself, as
//!   a key holder, once it enrolled an address;
//! - a planned machine keeps the workspaces its plan names: a device hosting
//!   one names the machine there once it enrolled, then marks it handed in the
//!   plan, so a device taken out of a workspace later stays out;
//! - a retired server keeps nothing: a device hosting a workspace that names
//!   it takes it out.
//!
//! Every holder of the Servers workspace applies this, not only a server: a
//! person whose only device is a desktop approves their first server there, and
//! it holds the workspace from then on. [`Workspaces::follow_servers`] applies it
//! now and again after each change, and [`attach_named`] is the one pass it
//! makes, so a caller that wants to know what it did reads it too.

use std::collections::BTreeSet;
use std::time::Duration;

use iroh_base::EndpointAddr;
use tilo_lock::MutexRecover as _;
use tilo_peer_state::CopyRole;

use super::{Server, Servers, person_workspace_id, read};
use crate::workspaces::Workspaces;

/// The workspaces this device handed to a server, and the ones it detached it
/// from, by workspace id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    /// The workspaces a server now holds here.
    pub held: Vec<String>,
    /// The workspaces a server no longer holds from here.
    pub released: Vec<String>,
}

impl Attached {
    /// Whether this device did nothing.
    #[must_use]
    pub fn none(&self) -> bool {
        self.held.is_empty() && self.released.is_empty()
    }
}

/// Name each enrolled server in the Servers workspace, hand a planned machine
/// the workspaces its plan names that this device hosts, and take a retired
/// server out of every workspace this device hosts: one pass.
///
/// A workspace this device does not host is its host's to change, so it is
/// skipped here.
///
/// # Errors
/// The document could not be read or written, or a workspace's keeping
/// devices could not be changed.
pub async fn attach_named(workspaces: &Workspaces) -> Result<Attached, String> {
    // A device that has no Servers workspace yet names nobody in it.
    if !super::holds_person_workspace(workspaces).await {
        return Ok(Attached::default());
    }
    // One pass at a time: one asked while another runs waits for it, and reads what it left.
    let (passing, pending) = (
        workspaces.kept::<Passing>(),
        workspaces.kept::<PendingSites>(),
    );
    let _passing = passing.0.lock().await;
    let admin = person_workspace_id(&workspaces.device_cert().user_public_key);
    let servers = read(workspaces).await?;
    let own = workspaces.device_cert().device_public_key;
    let here = serde_json::to_string(&workspaces.endpoint_addr()).map_err(|e| e.to_string())?;
    let seen = workspaces
        .devices_of(&workspaces.device_cert().user_public_key)
        .await;
    // A retired server's key is refused before the server is taken out of anything: once it is,
    // nothing is asked of it, and a server that is away is not waited for. A server that retired
    // itself refuses its own key only once another holder kept its retirement
    // ([`super::Servers::RETIRE_SERVER`]), which its own pass of the document waits for.
    if !servers
        .servers
        .get(&super::device_id(&own))
        .is_some_and(|server| server.retired)
    {
        super::refuse_retired(workspaces, &servers).await?;
    }
    let mut hosted = workspaces
        .list()
        .await
        .into_iter()
        .map(|summary| summary.workspace)
        .collect::<BTreeSet<_>>();
    hosted.insert(admin.clone());
    let mut attached = Attached::default();
    for (device, server) in servers.servers.iter() {
        let Some(key) = tilo_failure::ignored!(
            "a server is named by its device key in hex",
            <[u8; 32]>::try_from(hex::decode(device.as_str()).unwrap_or_default()).ok()
        ) else {
            continue;
        };
        if key == own {
            continue;
        }
        if server.retired {
            for workspace in &hosted {
                if names(workspaces, workspace, device.as_str()).await == Some(true) {
                    workspaces.remove_server(workspace, device.as_str()).await?;
                    attached.released.push(workspace.clone());
                }
            }
            continue;
        }
        let Some(endpoint) = endpoint(server) else {
            // Not enrolled yet: there is no address to hand it anything at.
            continue;
        };
        // A site that did not take a workspace, away or another person's, holds up nothing else.
        // It stays pending, and is asked again as soon as something says it may answer now: the
        // site seen again, its entry changed, or where this device answers.
        let reach = Reach::of((key, server), &here, &seen);
        let hand = async |workspace: &str, role: CopyRole| {
            let site = (reach.clone(), workspace.to_owned());
            Box::pin(hand_site(
                workspaces,
                &pending,
                site,
                endpoint.clone(),
                role,
            ))
            .await
        };
        if names(workspaces, &admin, device.as_str()).await == Some(false)
            && hand(&admin, CopyRole::KeyHolder).await?
        {
            attached.held.push(admin.clone());
        }
        for (workspace, planned) in server.plan.hosting.iter() {
            let workspace = workspace.as_str();
            if planned.handed || workspace == admin {
                continue;
            }
            // Only the workspace's host names a device in it.
            let Some(named) = names(workspaces, workspace, device.as_str()).await else {
                continue;
            };
            if !named {
                let role = if planned.mode == "store" {
                    CopyRole::Store
                } else {
                    CopyRole::KeyHolder
                };
                if !hand(workspace, role).await? {
                    continue;
                }
                attached.held.push(workspace.to_owned());
            }
            super::apply(
                workspaces,
                Servers::HAND_PLANNED_WORKSPACE.with((device.clone(), workspace.to_owned())),
            )
            .await?;
        }
    }
    Ok(attached)
}

/// Whether `workspace` names the device `device` (hex) among its keeping
/// devices: `None` when this device does not host the workspace.
async fn names(workspaces: &Workspaces, workspace: &str, device: &str) -> Option<bool> {
    let keeping = workspaces.keeping_devices(workspace).await.ok()?;
    Some(keeping.iter().any(|keeper| keeper.device == device))
}

/// The address `server` enrolled, as it is dialled: none when it enrolled
/// none.
fn endpoint(server: &Server) -> Option<EndpointAddr> {
    tilo_failure::ignored!(
        "a server's address is the one it enrolled, and one that does not read names none",
        serde_json::from_str(&server.endpoint).ok()
    )
}

/// How long [`Workspaces::follow_servers`] waits to apply the servers' document again after it
/// was not applied once; each failure after it doubles the wait, up to [`LAST_RETRY`].
const FIRST_RETRY: Duration = Duration::from_secs(1);
/// The longest [`Workspaces::follow_servers`] waits to apply the servers' document again.
const LAST_RETRY: Duration = Duration::from_secs(300);

/// The wait before the pass after one that failed, which is none when the servers' document is
/// still arriving: a pass that could not read it runs again when its last write lands.
fn retry_wait(failed: Duration, arriving: bool) -> Duration {
    if arriving {
        Duration::ZERO
    } else {
        failed.saturating_mul(2).clamp(FIRST_RETRY, LAST_RETRY)
    }
}

/// [`retry_wait`] spread by up to a quarter either way, so the devices of a workspace whose
/// server is away do not all dial again in the same moment; never above [`LAST_RETRY`].
///
/// A pass that failed is not made again on the next change it hears: what it changed itself
/// (a server named, then named no more) would start the next at once, and a peer that is away
/// would be dialled as fast as the changes come.
#[must_use]
pub fn retry_after(failed: Duration, arriving: bool) -> Duration {
    let wait = retry_wait(failed, arriving);
    let spread = wait.as_nanos() / 4;
    if spread == 0 {
        return wait;
    }
    let span = spread.saturating_mul(2).saturating_add(1);
    let towards = u128::from(tilo_clock::unix_now_ns())
        .checked_rem(span)
        .unwrap_or(0);
    let jittered = wait
        .as_nanos()
        .saturating_sub(spread)
        .saturating_add(towards);
    Duration::from_nanos(u64::try_from(jittered).unwrap_or(u64::MAX)).min(LAST_RETRY)
}

impl Workspaces {
    /// Apply the servers' document to the workspaces this device hosts now
    /// and again after each change to it or to a workspace's keeping devices,
    /// for as long as this device keeps the workspace, and after a pass that
    /// failed, again after a wait that grows with each. A server handed a
    /// workspace after it started is attached as the document says, whoever
    /// hosts the workspace: a desktop that approved it and a server of the
    /// person alike.
    pub(crate) fn follow_servers(&self) {
        let mut writes = self.document_writes();
        let mut governance = self.governance_changes();
        let workspaces = std::sync::Arc::downgrade(&self.inner);
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let admin = person_workspace_id(&self.device_cert().user_public_key);
        runtime.spawn(async move {
            // A pass that failed is not made again on the next change alone: what it changed
            // itself (a server named, then named no more) would start the next at once. It is
            // made again after a wait that grows with each failure, or on a change after that.
            let mut failed = Duration::ZERO;
            loop {
                let Some(inner) = workspaces.upgrade() else {
                    return;
                };
                let this = Self { inner };
                let arriving = this.record_arriving(&admin, super::SERVERS).await;
                match attach_named(&this).await {
                    Ok(attached) => {
                        failed = Duration::ZERO;
                        if !attached.none() {
                            tracing::info!(?attached, "the servers' document applied");
                        }
                    }
                    Err(error) => {
                        failed = retry_after(failed, arriving);
                        if failed.is_zero() {
                            tracing::debug!(%error, "the servers' document is still arriving; the next pass waits for it");
                        } else {
                            tracing::warn!(%error, retry_in_s = failed.as_secs().max(1), "the servers' document was not applied");
                        }
                    }
                }
                drop(this);
                if !failed.is_zero() {
                    tokio::time::sleep(failed).await;
                    // What changed meanwhile is read by the pass made now.
                    writes = writes.resubscribe();
                    governance = governance.resubscribe();
                    continue;
                }
                loop {
                    tokio::select! {
                        write = writes.recv() => match write {
                            // The document names the servers, and the person's devices record
                            // says when one was seen or where it answers: a change to any other
                            // document says nothing about a holder.
                            Ok(write)
                                if write.workspace != admin
                                    || (write.app != super::SERVERS.0
                                        && write.app != crate::workspaces::person_workspace::devices::DEVICES.0) => {}
                            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                        },
                        change = governance.recv() => match change {
                            Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                        },
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod retry_tests {
    use super::{FIRST_RETRY, LAST_RETRY, retry_after, retry_wait};
    use std::time::Duration;

    /// A pass that could not read a servers document still arriving waits for its last write,
    /// not a timer; a pass that failed for anything else waits one second, twice as long each
    /// time after, up to five minutes.
    #[test]
    fn a_document_still_arriving_is_waited_for_not_a_timer() {
        assert_eq!(
            retry_wait(FIRST_RETRY, true),
            Duration::ZERO,
            "a document still arriving is no failure to wait out"
        );
        assert_eq!(retry_wait(Duration::ZERO, false), FIRST_RETRY);
        assert_eq!(retry_wait(FIRST_RETRY, false), Duration::from_secs(2));
        assert_eq!(retry_wait(LAST_RETRY, false), LAST_RETRY);
    }

    /// The wait a pass makes is that one spread by up to a quarter either way, so the devices of
    /// a workspace whose server is away do not dial again together, and never above the longest
    /// wait.
    #[test]
    fn a_failed_pass_waits_a_spread_of_its_growing_time() {
        for _ in 0..20 {
            let wait = retry_after(Duration::ZERO, false);
            assert!(
                wait >= Duration::from_millis(750) && wait <= Duration::from_millis(1250),
                "a first wait is one second, spread: {wait:?}"
            );
        }
        let longest = retry_after(LAST_RETRY, false);
        assert!(
            longest <= LAST_RETRY && longest >= Duration::from_secs(225),
            "never longer than the longest wait, and spread no further down than a quarter: \
             {longest:?}"
        );
        assert_eq!(
            retry_after(Duration::ZERO, true),
            Duration::ZERO,
            "a document still arriving waits on no timer"
        );
    }
}

/// Hand `site`'s workspace to it at `endpoint` as `role`, unless it is pending from a pass
/// before with nothing changed since: whether it took it. One that did not stays pending.
async fn hand_site(
    workspaces: &Workspaces,
    pending: &PendingSites,
    site: (Reach, String),
    endpoint: EndpointAddr,
    role: CopyRole,
) -> Result<bool, String> {
    if pending.0.lock_recover().contains(&site) {
        return Ok(false);
    }
    let (key, mut why) = (site.0.site, None);
    let handed = workspaces.attach_site(&site.1, (key, endpoint), role, &mut why);
    let handed = handed.await;
    let Some(error) = why else {
        return handed.map(|_| true);
    };
    let device = hex::encode(key);
    pending.0.lock_recover().insert(site);
    tracing::info!(%error, %device, "a site that did not take a workspace is asked again once it is seen");
    Ok(false)
}

/// The workspaces each listed site has not taken yet, by what said it might answer when it was
/// last asked ([`Reach`]): pending, never given up on.
#[derive(Default)]
struct PendingSites(std::sync::Mutex<BTreeSet<(Reach, String)>>);

/// The pass this device is making ([`attach_named`]).
#[derive(Default)]
struct Passing(tokio::sync::Mutex<()>);

/// A site as it was last asked: its key, its entry's address and relay, where this device
/// answered then, and when the person's devices record last saw it. Any of them changing is the
/// event it is asked again on.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Reach {
    site: [u8; 32],
    entry: (String, String),
    here: String,
    seen: Option<i64>,
}

impl Reach {
    /// The listed `server` with the key `site` as it stands now, this device answering `here`
    /// and its person's devices record `seen`.
    fn of(
        (site, server): ([u8; 32], &Server),
        here: &str,
        seen: &crate::workspaces::person_workspace::devices::Devices,
    ) -> Self {
        let id = tilo_resource::Id::from_raw(hex::encode(site));
        Self {
            site,
            entry: (server.endpoint.clone(), server.relay.clone()),
            here: here.to_owned(),
            seen: (seen.devices.get(&id))
                .and_then(crate::workspaces::person_workspace::devices::Device::seen_ms),
        }
    }
}
