//! The apps the workspaces this device holds run, as their hosts publish them: what
//! `session:apps` adds to this computer's packages, so an app that runs no version yet waits.
//!
//! Which of them the person may open is the workspace's answer, the one an agent and a page are
//! given too: its catalogue's apps to open ([`CataloguePage::apps_to_open`]), asked as the person
//! in each workspace. An app the person may not open is not listed to them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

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
    /// When it was asked and told nothing it could take, or `None` once an answer was taken: the
    /// workspace is asked again once the pause is over, so one that cannot answer is not asked on
    /// every pass the session reads its lists on.
    waiting: Option<Instant>,
}

/// How long after a page that was not the whole answer the workspace is asked again.
const ASK_AGAIN_AFTER: Duration = Duration::from_secs(2);

/// The most pages one answer takes. A page is bounded by the catalogue's own limits; a listing
/// longer than this is no answer rather than a part of one, and the workspace is asked again.
const MAX_PAGES: usize = 8;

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
    let now = Instant::now();
    let (stale, answered, due) = OPENABLE
        .lock_recover()
        .get(workspace)
        .map_or((true, None, true), |answer| {
            (
                answer.asked_for != asking,
                answer.apps.clone(),
                answer.waiting.is_none_or(|waiting| {
                    now.saturating_duration_since(waiting) >= ASK_AGAIN_AFTER
                }),
            )
        });
    if stale && due {
        // Noted before it is asked, so its answer finds where it goes; asked again on the next
        // read when there is no one to ask yet.
        let noted = |asked_for: Option<AskedFor>| {
            OPENABLE
                .lock_recover()
                .entry(workspace.to_owned())
                .or_insert(Answer {
                    asked_for: None,
                    apps: None,
                    waiting: None,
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

/// What the pages of a workspace's answer amount to, as they arrive: the apps each page offers to
/// open, the cursor the next one is asked at, and the revision it belongs to.
#[derive(Default)]
struct Listing {
    apps: BTreeSet<String>,
    revision: Option<String>,
    cursor: Vec<u8>,
}

/// What one page of a listing is.
enum Page {
    /// The listing ended, and its [`Listing`] holds every app it named.
    Ended,
    /// More follows, at this cursor.
    More(Vec<u8>),
    /// The cursor belonged to another revision: the listing starts again.
    Restart,
    /// The page is not an answer: it was cut at a work limit, names an app it could not list, or
    /// ended with neither a cursor nor the end of the listing.
    NoAnswer,
}

impl Listing {
    /// Take `page`. A page that is not the whole answer is no answer at all: taking it would list
    /// the person only the apps that page happened to hold, and keep them listed.
    fn take(&mut self, page: CataloguePage) -> Page {
        if page.unavailable.is_some() || page.budget_exhausted {
            return Page::NoAnswer;
        }
        if page.stale_cursor {
            *self = Self::default();
            return Page::Restart;
        }
        self.apps
            .extend(page.apps_to_open().into_iter().map(|(app, _)| app));
        self.revision = Some(page.revision.clone());
        if page.exhausted {
            return Page::Ended;
        }
        if page.next_cursor.is_empty() {
            return Page::NoAnswer;
        }
        Page::More(page.next_cursor)
    }
}

/// Note that `workspace` was asked and told nothing it could take: what it last answered stands,
/// and it is asked again once [`ASK_AGAIN_AFTER`] has passed.
fn unasked(workspace: &str) {
    if let Some(answer) = OPENABLE.lock_recover().get_mut(workspace) {
        answer.asked_for = None;
        answer.waiting = Some(Instant::now());
    }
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
        let mut listing = Listing::default();
        let mut ended = false;
        for _ in 0..MAX_PAGES {
            let query = CatalogueQuery {
                action: Some(APPLICATION_OPEN_ACTION.to_owned()),
                max_results: u32::MAX,
                cursor: listing.cursor.clone(),
                revision: listing.revision.clone(),
                ..CatalogueQuery::default()
            };
            let page = match dispatch.query(&caller, query).await {
                Some(Ok(page)) => page,
                Some(Err(error)) => {
                    tracing::warn!(
                        %error,
                        %workspace,
                        "the apps a person may open were not answered"
                    );
                    break;
                }
                None => break,
            };
            match listing.take(page) {
                Page::Ended => {
                    ended = true;
                    break;
                }
                Page::More(cursor) => listing.cursor = cursor,
                Page::Restart => {}
                Page::NoAnswer => break,
            }
        }
        if !ended {
            tracing::warn!(%workspace, "the apps a person may open came back as part of an answer");
            unasked(&workspace);
            return;
        }
        let apps = std::mem::take(&mut listing.apps);
        let moved = OPENABLE
            .lock_recover()
            .get_mut(&workspace)
            .is_some_and(|answer| {
                answer.waiting = None;
                answer.apps.replace(apps.clone()).as_ref() != Some(&apps)
            });
        if moved {
            MOVED.fetch_add(1, Ordering::AcqRel);
            crate::app_icons::wake_loop();
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::remote::{
        CatalogueRow, APPLICATION_RESOURCE_KIND, APPLICATION_RESOURCE_PREFIX,
    };
    use tilo_actions::{
        ActionAddress, ActionContract, ActionDescriptor, ActionState, ExecutionLocus, InputSpec,
        OperationKind,
    };

    /// The row a workspace lists for the app `package`, which its person may open.
    fn open_row(package: &str) -> CatalogueRow {
        CatalogueRow::for_action(
            "applications",
            package,
            ActionDescriptor {
                address: ActionAddress::new(
                    format!("{APPLICATION_RESOURCE_PREFIX}{package}"),
                    APPLICATION_OPEN_ACTION,
                ),
                semantic_identity: None,
                resource_kind: APPLICATION_RESOURCE_KIND.to_owned(),
                resource_label: package.to_owned(),
                action_label: format!("Open {package}"),
                keywords: Vec::new(),
                did: None,
                icon: None,
                description: None,
                state: ActionState::default(),
                locus: ExecutionLocus::default(),
                kind: OperationKind::default(),
                contract: ActionContract::default(),
                input: InputSpec::None,
                params: Vec::new(),
                view: None,
            },
        )
    }

    fn page(rows: Vec<CatalogueRow>) -> CataloguePage {
        CataloguePage {
            rows,
            exhausted: true,
            ..CataloguePage::default()
        }
    }

    /// A workspace that names apps answers them a page at a time: the first page is not the
    /// answer, and the apps it names are the person's only once the listing ends.
    #[test]
    fn a_listing_is_taken_page_after_page() {
        let mut listing = Listing::default();
        let mut first = page(vec![open_row("so.tilo.notes")]);
        first.exhausted = false;
        first.next_cursor = b"more".to_vec();
        first.revision = "one".into();
        let Page::More(cursor) = listing.take(first) else {
            panic!("a page with a cursor ends the listing");
        };
        assert_eq!(cursor, b"more".to_vec());
        assert_eq!(listing.revision.as_deref(), Some("one"));
        let mut second = page(vec![open_row("so.tilo.tasks")]);
        second.revision = "two".into();
        assert!(matches!(listing.take(second), Page::Ended));
        assert_eq!(
            listing.apps.iter().cloned().collect::<Vec<_>>(),
            ["so.tilo.notes", "so.tilo.tasks"]
        );
    }

    /// A page that is not the whole answer is no answer at all: one cut at a work limit, one
    /// naming an app it could not list, and one that ends with neither a cursor nor the end.
    /// Taken as an answer, the person is listed only what that page held, and it stands until
    /// something else moves.
    #[test]
    fn a_page_that_is_not_the_whole_answer_is_not_the_persons() {
        let mut listing = Listing::default();
        assert!(matches!(
            listing.take(page(vec![open_row("so.tilo.notes")])),
            Page::Ended
        ));
        // A page cut at a work limit still carries rows and a cursor to go on by: taken, they
        // are the person's, and the apps the pages it never asked about hold are lost.
        let cut_short = CataloguePage {
            rows: vec![open_row("so.tilo.tasks")],
            next_cursor: b"more".to_vec(),
            budget_exhausted: true,
            ..CataloguePage::default()
        };
        assert!(matches!(listing.take(cut_short), Page::NoAnswer));
        assert!(!listing.apps.contains("so.tilo.tasks"));
        let unavailable = CataloguePage {
            rows: vec![open_row("so.tilo.photos")],
            unavailable: Some("the app keeps no records here".into()),
            ..CataloguePage::default()
        };
        assert!(matches!(listing.take(unavailable), Page::NoAnswer));
        assert!(!listing.apps.contains("so.tilo.photos"));
        let no_cursor = CataloguePage {
            rows: vec![open_row("so.tilo.calendar")],
            ..CataloguePage::default()
        };
        assert!(matches!(listing.take(no_cursor), Page::NoAnswer));
        // A cursor of another revision starts the listing again, and what it had is not the
        // answer either.
        let stale = CataloguePage {
            stale_cursor: true,
            ..CataloguePage::default()
        };
        assert!(matches!(listing.take(stale), Page::Restart));
        assert!(listing.apps.is_empty());
    }
}
