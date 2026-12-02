//! What this device says of the actions a window shows, for the person at the window.
//!
//! A window decides no permission itself. It names the actions of the records it shows, as they
//! are ([`tilo_actions::shown::ShownAction`]); this device decides each with the person's
//! ordinary answer in the workspace holding the record (the window's, or another: a person's
//! profile record is kept in their own workspace), and answers again when those grants change.
//! The verdicts say how the window shows its controls; running an action is admitted on its own
//! when it is called, by the same dispatch.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tilo_actions::outcome::InvocationId;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, Pending, ReceiptStatus, pending,
};
use tilo_actions::shown::{
    ActionDecision, ActionVerdict, NOT_HERE, Refusal, ShownAction, ShownAsk, UNAVAILABLE,
    UNREADABLE, decide, decisions_revision,
};
use tilo_broker_core::BrokerActor;
use tilo_broker_core::services::WorkspaceAuthority;
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::providers::{Providers, Reach};

/// The actions a window shows, as this device decides them.
pub(crate) struct Shown {
    workspaces: Workspaces,
    /// This device's person, as the window shows their controls: who each verdict is decided
    /// for when the caller names no person of its own.
    person: String,
}

impl Shown {
    /// The provider that decides what this device's windows show, for `person`.
    pub(crate) fn new(workspaces: Workspaces, person: String) -> Self {
        Self { workspaces, person }
    }

    /// Answer the shown actions on this device's dispatch from now on: a window's read, decided
    /// for the person at it.
    pub(crate) fn register(self: Arc<Self>, providers: &Providers) {
        providers.provide(
            tilo_actions::shown::PROVIDER,
            tilo_actions::shown::APP,
            Reach::ThisDevice,
            self,
        );
    }

    /// What this device says of `actions`, shown in a window open in `home`, for `caller` now.
    fn decisions(
        &self,
        caller: &Caller,
        home: Option<&str>,
        actions: &[ShownAction],
    ) -> Vec<ActionDecision> {
        decide_shown(&self.workspaces, &self.actor(caller), home, actions)
    }

    /// Who the verdicts are decided for: see [`actor_for`].
    fn actor(&self, caller: &Caller) -> BrokerActor {
        actor_for(caller, &self.person)
    }
}

/// Who the verdicts for `caller` are decided for. An agent is decided as itself, on what the
/// workspace grants it: never with the answers of the person it works for, whose controls those
/// are not. Anyone else is the person the caller names, else `device_person`, whose window shows
/// them.
fn actor_for(caller: &Caller, device_person: &str) -> BrokerActor {
    if caller.acting().is_agent() {
        // `is_agent` holds only for an actor that is a member agent (`MemberId::Agent`), which
        // carries its own id and the person it works for: `for_caller` always has an agent to
        // decide for, so there is no case here where the agent could not be established.
        return BrokerActor::for_caller(caller).capped(caller.is_foreign_device());
    }
    let person = caller
        .acting()
        .person_id()
        .or_else(|| caller.acting_for_person())
        .unwrap_or(device_person);
    BrokerActor::person(person.to_owned()).capped(caller.is_foreign_device())
}

/// What this device says of the actions `app` declares, at the app's root, and of anything of each
/// app it `uses`, for `person` at a window of it open in `workspace` now, with what the grants say
/// at each node below: handed with the window's launch, so its first frame shows them and acts on
/// them without asking.
pub(crate) fn declared(
    workspaces: &Workspaces,
    apps: &crate::apps::Apps,
    person: &str,
    workspace: &str,
    (app, uses): (&str, &[&str]),
) -> Vec<ActionDecision> {
    let resources = collab_types::app_surface::Surfaces::process().resources_of(app);
    // A desktop knows the surface of every app it ships, started or not.
    #[cfg(target_os = "linux")]
    let resources = if resources.is_empty() {
        fleet_catalogue::surface(app)
            .and_then(|json| collab_types::surface::SurfaceFile::from_json(json).ok())
            .map(|file| file.resources)
            .unwrap_or_default()
    } else {
        resources
    };
    let mut actions = tilo_actions::shown::declared_by(app, &resources);
    for used in uses.iter().filter(|used| **used != app) {
        actions.extend(tilo_actions::shown::declared_by(used, &[]));
    }
    let mut decisions = decide_shown(
        workspaces,
        &BrokerActor::person(person.to_owned()),
        Some(workspace),
        &actions,
    );
    // Whether the app may use the internet here is decided with the same grants its connector's
    // launch reads: one decision for the net, taken at launch.
    if let Some(verdict) = network_decision(workspaces, apps, workspace, app) {
        decisions.push(ActionDecision {
            action: ShownAction::network(app),
            verdict,
        });
    }
    decisions
}

/// What `workspace` says of the network `app`'s signed manifest declares, decided as the
/// launcher decides its connector's launch: allowed when the workspace grants what it declares,
/// refused in words when it declares a network nobody allowed, and `None` when it declares none.
fn network_decision(
    workspaces: &Workspaces,
    apps: &crate::apps::Apps,
    workspace: &str,
    app: &str,
) -> Option<ActionVerdict> {
    use tilo_actions::shown::NETWORK_REFUSED;
    let id = tilo_desktop_model::WorkspaceId::parse(workspace)?;
    // The package the launch itself plans from, never another read of the same id.
    let installed = apps.installed_one(app)?;
    let manifest = launcher::manifest::read_manifest(&installed.manifest_path).ok()?;
    if manifest.sandbox.net.mode == "off" && !manifest.sandbox.net.calls {
        return None;
    }
    let sandbox = workspaces
        .copy_now(id)?
        .peer
        .governance()
        .member_sandbox()
        .ok()?;
    let access = crate::apps::egress_access(&installed, sandbox, &manifest);
    Some(
        if access.decision.shares_host_network() || access.needs_proxy() {
            ActionVerdict::Allowed
        } else {
            ActionVerdict::Refused(Refusal::unnamed(NETWORK_REFUSED))
        },
    )
}

/// What `authority` says of `actions`, shown in a window open in `home`, for `actor` now: each
/// the actor's ordinary answer in the workspace that keeps its record, and what a person reads when
/// that workspace is not kept here or cannot be read.
///
/// Every action one workspace is asked about is asked in one read of its tree, not one read each:
/// a window shows dozens of actions, and a launch hands their decisions before its first frame.
fn decide_shown(
    authority: &(dyn WorkspaceAuthority + 'static),
    actor: &BrokerActor,
    home: Option<&str>,
    actions: &[ShownAction],
) -> Vec<ActionDecision> {
    let now = tilo_clock::try_unix_now();
    let workspace_of =
        |action: &ShownAction| action.workspace.clone().or_else(|| home.map(str::to_owned));
    // A window asks about hundreds of actions: whether one was asked is looked up, never scanned.
    let was_asked: std::collections::BTreeSet<&ShownAction> = actions.iter().collect();
    // Each action asked about, and what it is around it: the action as declared, and at each node
    // below that a grant names. A record made while the window is open takes the nearest.
    let mut asked_about: BTreeMap<String, Vec<&ShownAction>> = BTreeMap::new();
    for action in actions {
        if let Some(workspace) = workspace_of(action) {
            asked_about.entry(workspace).or_default().push(action);
        }
    }
    let mut around = Vec::new();
    for (workspace, group) in &asked_about {
        if let Err(error) = authority.with_workspace(workspace, &mut |held| {
            for action in group {
                around.extend(
                    actor
                        .shown_around(held, action)
                        .into_iter()
                        .filter(|more| !was_asked.contains(more)),
                );
            }
        }) {
            tracing::warn!(%error, %workspace, "a shown action's workspace could not be read");
        }
    }
    around.sort();
    around.dedup();
    let asked: Vec<ShownAction> = actions.iter().cloned().chain(around).collect();
    // An answer besides those asked stands for a record the window did not ask about.
    let standing = |action: &ShownAction| {
        if was_asked.contains(action) {
            action.clone()
        } else {
            action.on_any_record()
        }
    };
    let mut verdicts: BTreeMap<ShownAction, ActionVerdict> = BTreeMap::new();
    match now {
        None => tracing::warn!("shown actions cannot be decided without the policy clock"),
        Some(now) => {
            let mut answers: BTreeMap<String, Vec<ShownAction>> = BTreeMap::new();
            for action in &asked {
                let action = standing(action);
                if let Some(workspace) = workspace_of(&action) {
                    answers.entry(workspace).or_default().push(action);
                }
            }
            for (workspace, group) in &answers {
                if let Err(error) = authority.with_workspace(workspace, &mut |held| {
                    for action in group {
                        verdicts.insert(action.clone(), actor.shown_verdict(held, action, now));
                    }
                }) {
                    tracing::warn!(%error, %workspace, "a shown action's workspace could not be read");
                }
            }
        }
    }
    let without_clock = now.is_none();
    decide(&asked, |action| {
        if without_clock {
            return ActionVerdict::Refused(Refusal::unnamed(UNREADABLE));
        }
        let action = standing(action);
        if workspace_of(&action).is_none() {
            return ActionVerdict::Refused(Refusal::unnamed(NOT_HERE));
        }
        verdicts
            .get(&action)
            .cloned()
            .unwrap_or_else(|| ActionVerdict::Refused(Refusal::unnamed(UNREADABLE)))
    })
}

impl ActionProvider for Shown {
    /// A window reads the actions it shows; it offers none of its own.
    fn query(
        &self,
        _caller: &Caller,
        _query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Err(ActionCallError::Unavailable {
            reason: UNAVAILABLE.into(),
        }))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        request: tilo_actions::remote::InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status: ReceiptStatus::Rejected {
                error: ActionCallError::UnknownAction,
            },
        }))
    }

    fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }

    /// What this device says of `ask` for `caller`: now, or once the grants change or the wait
    /// passes when it names the decisions it shows and a wait.
    fn shown_actions(
        &self,
        caller: &Caller,
        ask: ShownAsk,
    ) -> Pending<Result<Vec<ActionDecision>, ActionCallError>> {
        let home = caller.workspace().map(str::to_owned);
        let now = self.decisions(caller, home.as_deref(), &ask.actions);
        let shown = decisions_revision(&now);
        let wait = ask
            .wait_ms
            .map(|wait_ms| {
                Duration::from_millis(u64::from(wait_ms)).min(tilo_actions::remote::MAX_REMOTE_WAIT)
            })
            .filter(|wait| !wait.is_zero())
            .filter(|_| !ask.actions.is_empty())
            .filter(|_| ask.after.as_deref() == Some(shown.as_str()));
        let Some(wait) = wait else {
            return Pending::ready(Ok(now));
        };
        let (completer, answer) = pending();
        let (workspaces, person) = (self.workspaces.clone(), self.person.clone());
        let caller = caller.clone();
        // The wait holds no thread: it is a task of the app runtime until the decisions move or it
        // passes, and the decision then runs on the runtime's pool of blocking threads.
        tilo_rt::part().spawn(async move {
            // What every decision here reads announces writes of its own, some of which leave
            // these decisions as they stand. Such a notice is not the answer this wait promised:
            // deciding again and answering early with the same decisions would tell every window
            // the device does not hold its waits, and set it polling. So the wait goes on until
            // the decisions differ or its time is up, and only then answers.
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "the deadline is the ask's own wait, a few seconds from now"
            )]
            let until = tokio::time::Instant::now() + wait;
            loop {
                let left = until.saturating_duration_since(tokio::time::Instant::now());
                if left.is_zero() {
                    break;
                }
                if !a_change_within(left).await {
                    break;
                }
                let (workspaces, person, caller) =
                    (workspaces.clone(), person.clone(), caller.clone());
                let actions = ask.actions.clone();
                let home = home.clone();
                let decided = tilo_rt::part().spawn_blocking(move || {
                    let actor = actor_for(&caller, &person);
                    decide_shown(&workspaces, &actor, home.as_deref(), &actions)
                });
                match decided.await {
                    Ok(decided) if decisions_revision(&decided) != shown => {
                        completer.complete(Ok(decided));
                        return;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(%error, "a shown action's wait was not decided");
                    }
                }
            }
            completer.complete(Ok(now));
        });
        answer
    }
}

/// Wait at most `wait` for something every authorization decision here reads to change, holding
/// no thread; whether it did.
///
/// The identity store and the device fleet announce every write, and the policy clock announces
/// what another process writes to the identity directories, so nothing here is polled. A change
/// that arrived between the caller's read and this arming is already there to read, and this
/// answers `true` at once for it instead of waiting for one that came before.
async fn a_change_within(wait: Duration) -> bool {
    let changed = Arc::new(tokio::sync::Notify::new());
    let woken = Arc::clone(&changed);
    let watch = tilo_identity::policy_change::Watch::new(move || woken.notify_one());
    let armed_at = watch.arm();
    // Start the watch on the identity directories: a record another login's process writes is
    // announced as well.
    let _ = tilo_identity::policy_change::identity_files_watched();
    if tilo_identity::policy_change::epoch() != armed_at {
        return true;
    }
    tokio::time::timeout(wait, changed.notified()).await.is_ok()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// An authority that answers nothing and counts how often its tree is read.
    struct Reads(AtomicUsize);

    impl WorkspaceAuthority for Reads {
        fn with_tree(
            &self,
            _read: &mut dyn FnMut(&tilo_desktop_model::Layout),
        ) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    /// A window showing many actions of one workspace asks that workspace once for what stands
    /// around them and once for their verdicts, not once per action: a launch hands their
    /// decisions before the window's first frame.
    #[test]
    fn a_windows_actions_are_read_once_a_workspace_and_not_once_an_action() {
        let authority = Reads(AtomicUsize::new(0));
        let need = tilo_actions::ActionNeed::of(tilo_actions::ActionKind::Undoable);
        let workspace = "3f1e4a02-0000-4000-8000-000000000001".to_owned();
        let nodes: Vec<String> = (0..8)
            .map(|n| format!("person:test.playback/{n}"))
            .collect();
        let actions: Vec<ShownAction> = nodes
            .iter()
            .map(|node| {
                ShownAction::new(
                    Some(&workspace),
                    "so.tilo.notes",
                    ("test.playback", node.as_str(), "mute"),
                    &need,
                )
            })
            .collect();
        let decisions = decide_shown(&authority, &BrokerActor::person("Ada"), None, &actions);
        assert_eq!(decisions.len(), actions.len(), "each action is answered");
        assert_eq!(
            authority.0.load(Ordering::Relaxed),
            2,
            "one read for what stands around the actions, one for their verdicts"
        );
    }
}
