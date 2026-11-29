//! The apps the workspaces this device holds run, as their hosts publish them: what
//! `session:apps` adds to this computer's packages, so an app that runs no version yet waits.
//!
//! Which of them the person may open is the workspace's answer, the one an agent and a page are
//! given too: its catalogue's apps to open ([`CataloguePage::apps_to_open`]), asked as the person
//! in each workspace. An app the person may not open is not listed to them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, ActionProvider, Caller, CataloguePage, CatalogueQuery,
};
use tilo_lock::MutexRecover as _;
use tilo_runtime::in_process::{App, app_rows};
use tilo_session_client::workspace_view::WorkspaceView;

/// The workspaces this session lists the apps of, once the daemon's view is open.
static VIEW: OnceLock<Arc<WorkspaceView>> = OnceLock::new();

/// Where the person's apps to open are asked, and as whom.
static ASKER: OnceLock<Asker> = OnceLock::new();

/// Each workspace's apps to open as last answered, and what they were asked for.
static OPENABLE: Mutex<BTreeMap<String, Answer>> = Mutex::new(BTreeMap::new());

/// Moved by every answer that changed what the person may open: what `session:apps` is read
/// again on.
static MOVED: AtomicU64 = AtomicU64::new(0);

struct Asker {
    dispatch: Arc<dyn ActionProvider + Send + Sync>,
    person: String,
}

/// What a workspace's answer was asked against: this computer's packages' generation and the
/// workspace's apps, each with why it runs none yet.
type AskedFor = (u64, Vec<(String, Option<String>)>);

/// A workspace's apps to open, and the state of its apps they were asked against: the answer is
/// asked again once that moves.
struct Answer {
    asked_for: Option<AskedFor>,
    apps: Option<BTreeSet<String>>,
}

pub(crate) fn lend(view: Arc<WorkspaceView>) {
    let _ = VIEW.set(view);
}

/// Ask which apps the person may open through `dispatch`, the device's dispatch to its daemon, as
/// `person`.
pub(crate) fn ask_as(dispatch: Arc<dyn ActionProvider + Send + Sync>, person: &str) {
    let _ = ASKER.set(Asker {
        dispatch,
        person: person.to_owned(),
    });
}

/// What moves whenever the apps the person may open were answered anew.
pub(crate) fn generation() -> u64 {
    MOVED.load(Ordering::Acquire)
}

/// The apps the workspaces hold now that the person may open, each with why it runs none yet,
/// and the apps the person may open in any of them: what filters this computer's own packages
/// too. Until a workspace answered, none of its apps is listed.
pub(crate) fn current() -> (Vec<App>, BTreeSet<String>) {
    let Some(view) = VIEW.get() else {
        return (Vec::new(), BTreeSet::new());
    };
    let mut rows = Vec::new();
    let mut openable = BTreeSet::new();
    for workspace in view.workspaces() {
        let apps = view.apps(workspace);
        let Some(may_open) = answered(&workspace.to_string(), &apps) else {
            continue;
        };
        // An app no version of which runs here yet is not this device's to open, so the
        // catalogue lists it nowhere: it waits, as the workspace says why.
        rows.extend(apps.into_iter().filter(|(app, pending)| {
            may_open.contains(app) || pending.as_deref().is_some_and(|why| !why.is_empty())
        }));
        openable.extend(may_open);
    }
    (app_rows(rows), openable)
}

/// The apps the person may open in `workspace`, as last answered: asked (again) when its apps
/// moved since, and `None` until it first answers.
fn answered(workspace: &str, apps: &[(String, Option<String>)]) -> Option<BTreeSet<String>> {
    // This computer's packages are offered in every workspace it holds: one installed or taken
    // away is asked about again too.
    let packages = crate::app_icons::app_lists_snapshot().map_or(0, |(generation, _)| generation);
    let asking = Some((packages, apps.to_vec()));
    let (stale, answered) = OPENABLE
        .lock_recover()
        .get(workspace)
        .map_or((true, None), |answer| {
            (answer.asked_for != asking, answer.apps.clone())
        });
    if stale {
        // Noted before it is asked, so its answer finds where it goes; asked again on the next
        // read when there is no one to ask yet.
        let noted = |asked_for: Option<AskedFor>| {
            OPENABLE
                .lock_recover()
                .entry(workspace.to_owned())
                .or_insert(Answer {
                    asked_for: None,
                    apps: None,
                })
                .asked_for = asked_for;
        };
        noted(asking);
        if !ask(workspace) {
            noted(None);
        }
    }
    answered
}

/// Ask `workspace`'s catalogue which apps the person may open, off the session's thread, and
/// wake the loop with the answer. Whether it was asked: not before the session has its daemon's
/// dispatch.
fn ask(workspace: &str) -> bool {
    let (Some(asker), Ok(tasks)) = (ASKER.get(), tilo_rt::try_app()) else {
        return false;
    };
    let caller = Caller::local_person(asker.person.clone()).in_workspace(workspace.to_owned());
    let dispatch = Arc::clone(&asker.dispatch);
    let workspace = workspace.to_owned();
    tasks.spawn(async move {
        let query = CatalogueQuery {
            action: Some(APPLICATION_OPEN_ACTION.to_owned()),
            max_results: u32::MAX,
            ..CatalogueQuery::default()
        };
        let page: CataloguePage = match dispatch.query(&caller, query).await {
            Some(Ok(page)) => page,
            Some(Err(error)) => {
                tracing::warn!(%error, %workspace, "the apps a person may open were not answered");
                return;
            }
            None => return,
        };
        let apps: BTreeSet<String> = page
            .apps_to_open()
            .into_iter()
            .map(|(app, _)| app)
            .collect();
        let moved = OPENABLE
            .lock_recover()
            .get_mut(&workspace)
            .is_some_and(|answer| answer.apps.replace(apps.clone()).as_ref() != Some(&apps));
        if moved {
            MOVED.fetch_add(1, Ordering::AcqRel);
            crate::app_icons::wake_loop();
        }
    });
    true
}
