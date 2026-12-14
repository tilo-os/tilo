//! A workspace's apps follow the store, as a computer's updater keeps its programs current.
//!
//! The version of an app a device runs is the one its workspace records, and an update is the
//! workspace's change. So the daemon that keeps workspaces for its person keeps each of them
//! current: it moves every app a workspace runs to the newest release the workspace's
//! repositories offer this device, once it answers its person after it starts, every hour after,
//! and at once when an app here fails at start every time or the runtime its release
//! runs on is offered by no repository any more.
//! This is the one updater of a device's apps, for every workspace it keeps alike.
//!
//! The move is the person's own standing choice, made through the workspace's install action as
//! `app update` makes it ([`super::dev_builds::ask_as_person`]): the workspace decides whether
//! they may change its apps, every device fetches the release and checks its signature, package
//! root and publisher against the workspace's trust as for any install, and the workspace's
//! history keeps the release it ran before. An agent changes nothing here: it never acts as the
//! person's device.
//!
//! What a person chose stays: a pinned app is left at its version, a developer's own build is
//! left alone, and an app whose workspace went back to an earlier release (`app rollback`) stays
//! there until it no longer runs here.

use std::sync::Arc;
use std::time::Duration;

use tracing::Instrument as _;

use tilo_actions::remote::{ActionCallError, ReceiptStatus};
use tilo_peer_state::workspace_membership::{AppPayload, AppRelease};

use super::dev_builds::{Unasked, ask_as_person};
use super::workspaces::ServiceWorkspaces;

/// How often the store is asked for newer releases.
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

/// How soon the store is asked again while an app stays on a release that does not run here: a
/// device that came up on a newer Tilo before the store lists the release built for it gets its
/// apps back minutes after the store does, not an hour after.
const STUCK_EVERY: Duration = Duration::from_secs(5 * 60);

/// Whether the release a workspace runs of an app does not run on this device.
pub(crate) type Stuck = dyn Fn(&str, &AppRelease) -> bool + Send + Sync;

/// Move the apps of every workspace this device keeps to the store's newest releases: once this
/// part answers its person after the device starts, every [`CHECK_EVERY`] after, and whenever
/// `failures` stops an app here or `cache` finds a release it cannot run; every [`STUCK_EVERY`]
/// while a check leaves an app on a release that does not run here.
///
/// The first check waits for `serves`, as the installs of what the workspaces run do: a start
/// founds the person's workspace and answers their sign-in first. A registry this device cannot
/// reach then costs that check its [`LISTING`] bound and nothing else, since every step of a
/// check is bounded ([`bounded`]).
pub(crate) fn follow_store(
    workspaces: Arc<ServiceWorkspaces>,
    cache: Arc<super::packages::PackageCache>,
    failures: Arc<crate::apps::Failures>,
    mut serves: tokio::sync::watch::Receiver<bool>,
) {
    tilo_rt::part().spawn(async move {
        let mut stopped = failures.watch();
        let mut cannot_run = cache.watch_cannot_run();
        let installed = Arc::clone(&cache);
        let stuck: Arc<Stuck> = Arc::new(move |workspace, release| {
            failures.stopped(workspace, &release.app) || installed.cannot_run(&release.package)
        });
        tokio::select! {
            answered = serves.wait_for(|serves| *serves) => if answered.is_err() { return; },
            () = tilo_rt::sleep(CHECK_EVERY) => {}
        }
        // From the first check on, a workspace's apps changing is a reason to check too: the
        // check that just ran listed what the person had, so what changed since is what wakes
        // the next one.
        let mut holds = workspaces.copies().holds_changed();
        loop {
            let mut left_stuck = false;
            for summary in workspaces.copies().list().await {
                left_stuck |= follow_store_in(&workspaces, &summary.workspace, &stuck, &cache)
                    .instrument(tracing::info_span!("store check", workspace = %summary.workspace))
                    .await;
            }
            let next = if left_stuck { STUCK_EVERY } else { CHECK_EVERY };
            tokio::select! {
                () = tilo_rt::sleep(next) => {}
                moved = stopped.changed() => if moved.is_err() { return; },
                moved = cannot_run.changed() => if moved.is_err() { return; },
                held = holds.changed() => if held.is_err() { return; },
            }
        }
    });
}

/// How long a read of a workspace's records may wait for the workspace.
const READ: Duration = Duration::from_secs(30);
/// How long the repositories' listing may take.
const LISTING: Duration = Duration::from_secs(120);
/// How long one app's move may take: the workspace's install action, which waits up to a minute
/// for its answer, and whatever the call does before it hands one back.
const MOVE: Duration = Duration::from_secs(90);

/// `step` of a check, within `limit`: `None`, said once, when it takes longer, so the check goes
/// on without it. A step on a blocking thread keeps that thread until it ends; the check does not
/// wait for it.
async fn bounded<T>(
    step: &'static str,
    limit: Duration,
    work: impl std::future::Future<Output = T>,
) -> Option<T> {
    let work = work.instrument(tracing::debug_span!("store check step", step));
    if let Ok(done) = tokio::time::timeout(limit, work).await {
        Some(done)
    } else {
        tracing::warn!(
            step,
            limit_s = limit.as_secs(),
            "a step of the store check did not end in time, so the check goes on without it"
        );
        None
    }
}

/// Move each app `workspace` runs to the newest release its repositories offer this device, as
/// its person, where [`next_release`] says it moves. Every step is [`bounded`], and an app whose
/// step does not end is passed over until the next check, so it holds up no other app. True when
/// an app stays on a release that does not run here.
pub(crate) async fn follow_store_in(
    workspaces: &Arc<ServiceWorkspaces>,
    workspace: &str,
    stuck: &Arc<Stuck>,
    cache: &super::packages::PackageCache,
) -> bool {
    let Some(Ok(installed)) = bounded(
        "read the apps",
        READ,
        workspaces.copies().app_versions(workspace),
    )
    .await
    else {
        return false;
    };
    let running: Vec<AppRelease> = installed
        .into_iter()
        .map(|installed| installed.release)
        .filter(|release| {
            !release.pinned && !release.dev && matches!(release.payload, AppPayload::Tapp)
        })
        .collect();
    let any_stuck = running.iter().any(|release| stuck(workspace, release));
    if running.is_empty() {
        return false;
    }
    let Some(registries) = bounded(
        "read the repositories",
        READ,
        workspaces.copies().registries(workspace),
    )
    .await
    else {
        return any_stuck;
    };
    let registries = app_cli::config::registries_from_rows(&serde_json::json!({
        "registries": registries.unwrap_or_default(),
    }))
    .unwrap_or_default();
    let sources = serde_json::to_string(&registries).unwrap_or_default();
    let listed = tokio::task::spawn_blocking(move || {
        app_cli::config::with_registries(registries, app_cli::all_offers)
    });
    let Some(Ok(mut listing)) = bounded("list the repositories", LISTING, listed).await else {
        return any_stuck;
    };
    // An older catalogue may have omitted a service version. If the follower
    // already found that package unusable here, preserve the working release
    // in every workspace that would fetch it from the same repositories.
    listing
        .apps
        .retain(|offer| !cache.cannot_run_under(&offer.tapp_root_hash_hex, &sources));
    let mut left_stuck = false;
    for release in running {
        let was_stuck = stuck(workspace, &release);
        let span = tracing::info_span!("store check app", app = %release.app);
        let moved = move_app(workspaces, workspace, stuck, &listing.apps, release)
            .instrument(span)
            .await;
        left_stuck |= was_stuck && !moved;
    }
    left_stuck
}

/// Move `release`'s app in `workspace` to the newest of `offers`, where it moves. True when it
/// moved.
async fn move_app(
    workspaces: &Arc<ServiceWorkspaces>,
    workspace: &str,
    stuck: &Arc<Stuck>,
    offers: &[app_cli::CatalogueApp],
    release: AppRelease,
) -> bool {
    let Some(earlier) = bounded(
        "read the earlier releases",
        READ,
        workspaces
            .copies()
            .earlier_app_versions_of(workspace, &release.app),
    )
    .await
    else {
        return false;
    };
    let Some(newest) = next_release(
        &release,
        offers,
        &earlier.unwrap_or_default(),
        stuck(workspace, &release),
    ) else {
        return false;
    };
    let from = release.version.clone();
    let to = newest.version.clone();
    let asked = {
        let workspaces = Arc::clone(workspaces);
        let workspace = workspace.to_owned();
        tokio::task::spawn_blocking(move || {
            ask_as_person(
                &workspaces,
                &workspace,
                tilo_action_policy::roles::governance::INSTALL_APP,
                app_cli::device::release_of(&newest),
            )
        })
    };
    let Some(asked) = bounded("move the app", MOVE, asked).await else {
        return false;
    };
    let app = &release.app;
    match asked {
        Ok(Ok(ReceiptStatus::Completed { .. })) => {
            tracing::info!(%workspace, app, %from, %to, "a workspace's app moved to the store's newest release");
            return true;
        }
        // A workspace that does not let this person change its apps is its owners' to update.
        Ok(Err(Unasked::Refused(
            ActionCallError::UnknownAction | ActionCallError::NotPermitted,
        ))) => {
            tracing::debug!(%workspace, app, %to, "this person may not change the workspace's apps");
        }
        Ok(Err(Unasked::Refused(refused))) => {
            tracing::warn!(%workspace, app, %to, error = %refused.said(), "the workspace refused moving an app to the store's newest release");
        }
        Ok(Ok(status)) => {
            tracing::warn!(%workspace, app, %to, ?status, "moving a workspace's app to the store's newest release did not complete");
        }
        Ok(Err(Unasked::NoWorkspace | Unasked::Unanswered)) | Err(_) => {
            tracing::warn!(%workspace, app, %to, "the workspace did not answer moving an app to the store's newest release");
        }
    }
    false
}

/// The release `running` moves to from `offers`: the newest one of its app, when it is newer.
/// A workspace that went back from a newer release (`earlier` holds one) stays where it went,
/// unless the release it went to does not run here (`stuck`): then the newest release that does
/// run here is the one to run, even one older than the version it holds, and only the release it
/// already runs is no move.
fn next_release(
    running: &AppRelease,
    offers: &[app_cli::CatalogueApp],
    earlier: &[AppRelease],
    stuck: bool,
) -> Option<app_cli::CatalogueApp> {
    let newest = offers
        .iter()
        .filter(|offer| offer.package_id == running.app)
        .max_by(|left, right| tilo_app_package::version::compare(&left.version, &right.version))?;
    if stuck {
        let already = newest.version == running.version
            && newest
                .tapp_root_hash_hex
                .eq_ignore_ascii_case(&running.package);
        return (!already).then(|| newest.clone());
    }
    let newer =
        |version: &str| tilo_app_package::version::compare(version, &running.version).is_gt();
    let went_back = earlier.iter().any(|before| newer(&before.version));
    (!went_back && newer(&newest.version)).then(|| newest.clone())
}
