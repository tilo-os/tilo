//! A window's search asked of the app itself: a tilolang app declares an action that searches a
//! service it connects to (`search: Found`, or one whose body asks an origin), and the session
//! runs it when the person searches inside that app's window. What the action writes is what it
//! found: the rows are the records it made, each opening in the app as picking it there does.
//!
//! The action runs through the session's action host, so its answer arrives asynchronously on the
//! dispatch's own runtime: the source asks it once per typed query, asks nothing while an answer
//! is still coming, and reports when the answer is in so the palette asks again. Only a search
//! scoped to an app holds one (`Scope::InApp`); a search over a workspace never asks an app.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use tilo_actions::remote::application_action_target;
use tilo_actions::{ActionAddress, ActionOutput};
use tilo_desktop_search::model::{Hit, InvokeTarget, OPEN_ACTION, Target};
use tilo_desktop_search::providers::{PublishedActions, content_kind};
use tilo_desktop_search::{Source, rank};

use crate::search::AppActions;

/// The group an app's own search answers under: the app itself, as its window says it.
const APP_SEARCH_SOURCE: &str = "window-app";

/// How long a search waits on an app's answer before it stops holding the card: an answer that
/// never comes holds nothing back ([`Source::waiting`]).
const ANSWER_PATIENCE: tilo_process_services::time::Duration =
    tilo_process_services::time::Duration::from_secs(2);

/// The app's own search over a service it connects to, as its window's search asks it.
pub struct AppSearch {
    app: String,
    workspace: String,
    /// The app's declared search, resolved from what it publishes: the action and the resource
    /// it is asked on.
    declared: ActionAddress,
    /// The action host: what runs the search action and answers it.
    apps: Rc<dyn AppActions>,
    /// Wakes the session's loop when an answer lands, so the palette asks again and shows it.
    wake: Option<tilo_service::Wake>,
    /// What the answer said, written on the dispatch's own thread: `Some` once it settled.
    answer: Arc<Mutex<Option<Result<(), String>>>>,
    state: RefCell<State>,
}

/// What the source knows between frames.
#[derive(Default)]
struct State {
    /// The query the app was last asked.
    asked: String,
    /// The resources the app held before it was asked, by the id of each `open`.
    before: BTreeSet<String>,
    /// Whether an ask is outstanding, or answered with the records it wrote not published yet.
    waiting: bool,
    /// When the outstanding ask started.
    since: Option<tilo_process_services::time::Instant>,
    /// What the action answered, once it did: its records publish on the app's next surface, a
    /// frame after the answer, so the rows are read from what it holds from then on.
    settled: Option<Result<(), String>>,
    /// The rows the last answer made, for `asked`.
    rows: Vec<Hit>,
    /// The query the person typed on to while an ask was outstanding: asked once the current
    /// answer is in, so one search is in flight at a time.
    wanted: String,
}

/// One app's search source, when the app declares a search action this host can ask: its window's
/// own search finds what the action wrote, and nothing when it declares none.
#[must_use]
pub fn app_search(
    app: &str,
    workspace: &str,
    apps: Rc<dyn AppActions>,
    wake: Option<tilo_service::Wake>,
) -> Option<Rc<AppSearch>> {
    let declared = declared_search(&apps.published(workspace), app)?;
    Some(Rc::new(AppSearch {
        app: app.to_owned(),
        workspace: workspace.to_owned(),
        declared,
        apps,
        wake,
        answer: Arc::new(Mutex::new(None)),
        state: RefCell::new(State::default()),
    }))
}

/// The address of the search action `app` declares, from what it publishes: the action its
/// package tags `search` or `outside:<origin>.search`.
fn declared_search(published: &[PublishedActions], app: &str) -> Option<ActionAddress> {
    published
        .iter()
        .filter(|published| published.app == app)
        .flat_map(|published| published.actions.iter())
        .find(|action| {
            action
                .contract
                .outside_capabilities()
                .any(|capability| capability.ends_with(".search"))
                || action
                    .contract
                    .tags
                    .iter()
                    .any(|tag| tag == tilo_actions::SEARCH_TAG)
        })
        .map(|action| action.address.clone())
}

impl AppSearch {
    /// The `open` actions `app` publishes in the workspace now, by resource.
    fn held(&self) -> BTreeSet<String> {
        let published = self.apps.published(&self.workspace);
        published
            .iter()
            .filter(|published| published.app == self.app)
            .flat_map(|published| published.actions.iter())
            .filter(|action| action.address.action == OPEN_ACTION)
            .map(|action| action.address.resource.clone())
            .collect()
    }

    /// Ask the app's search action `query`, if it is not what is in flight already: one search at a
    /// time, so typing on asks the service once, for what the person last typed.
    fn ask(&self) {
        let mut state = self.state.borrow_mut();
        if state.waiting {
            return;
        }
        let query = state.wanted.clone();
        if query.is_empty() {
            state.rows.clear();
            state.asked = query;
            return;
        }
        state.asked.clone_from(&query);
        state.before = self.held();
        state.rows.clear();
        state.waiting = true;
        state.settled = None;
        state.since = Some(tilo_process_services::time::now());
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = None;
        drop(state);
        let target = application_action_target(
            &self.workspace,
            &self.app,
            self.declared.resource.clone(),
            self.declared.action.clone(),
        );
        let arguments =
            serde_json::Map::from_iter([("query".to_owned(), serde_json::Value::String(query))]);
        let answer = Arc::clone(&self.answer);
        let wake = self.wake.clone();
        let answered: crate::search::Answered = Box::new(move |settled| {
            let settled = settled.map(|_: ActionOutput| ());
            if let Ok(mut held) = answer.lock() {
                *held = Some(settled);
            }
            if let Some(wake) = &wake {
                wake();
            }
        });
        if let Err(why) = self.apps.invoke_answered(target, arguments, answered) {
            *self.answer.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(Err(why.to_string()));
        }
    }

    /// The rows for the answer that landed: the records the app made that it did not hold before,
    /// each opening in the app through its `open`.
    fn rows_of_answer(&self, query: &str) -> Vec<Hit> {
        let held = self.held();
        let found: Vec<String> = {
            let state = self.state.borrow();
            held.difference(&state.before).cloned().collect()
        };
        let published = self.apps.published(&self.workspace);
        let opens: Vec<&tilo_actions::ActionDescriptor> = published
            .iter()
            .filter(|published| published.app == self.app)
            .flat_map(|published| published.actions.iter())
            .filter(|action| action.address.action == OPEN_ACTION)
            .collect();
        found
            .into_iter()
            .filter_map(|resource| {
                let action = opens
                    .iter()
                    .find(|action| action.address.resource == resource)?;
                let title = action.resource_label.clone();
                let score = rank::record_match_score(query, &title, &resource).unwrap_or_default();
                Some(Hit {
                    row: None,
                    preview: None,
                    faces: Vec::new(),
                    outcome: None,
                    kind: content_kind(&action.resource_kind),
                    provider: APP_SEARCH_SOURCE.into(),
                    id: format!("{}\u{1f}{OPEN_ACTION}", action.address.resource),
                    title,
                    subtitle: action.description.clone().filter(|said| !said.is_empty()),
                    facts: Vec::new(),
                    score,
                    icon: action
                        .icon
                        .as_deref()
                        .and_then(tilo_ui_base::icons::Icon::from_name),
                    target: Target::Invoke(Box::new(InvokeTarget {
                        descriptor: Some((*action).clone()),
                        ..InvokeTarget::action(
                            &self.app,
                            &self.workspace,
                            action.address.resource.as_str(),
                            OPEN_ACTION,
                        )
                    })),
                })
            })
            .collect()
    }
}

impl Source for AppSearch {
    fn id(&self) -> &'static str {
        APP_SEARCH_SOURCE
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        let needle = needle.trim();
        if needle.is_empty() {
            return Vec::new();
        }
        {
            let mut state = self.state.borrow_mut();
            if state.waiting {
                // The person typed on while the app is still answering: the newer words wait for
                // the answer in flight, so one search reaches the service at a time.
                needle.clone_into(&mut state.wanted);
                return state.rows.clone();
            }
            if state.asked == needle {
                // Asked and answered already: the rows are this query's, asked once.
                return state.rows.clone();
            }
            needle.clone_into(&mut state.wanted);
            state.rows.clear();
        }
        self.ask();
        self.state.borrow().rows.clone()
    }

    fn poll(&self) -> bool {
        // The action's answer arrives on the dispatch's thread, once. The guard is let go before
        // the state is read, so the lock is never held across it.
        let landed = self
            .answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(settled) = landed {
            self.state.borrow_mut().settled = Some(settled);
        }
        let (settled, overdue, asked, wanted) = {
            let state = self.state.borrow();
            if !state.waiting {
                return false;
            }
            let overdue = state.since.is_some_and(|since| {
                tilo_process_services::time::now().saturating_duration_since(since)
                    >= ANSWER_PATIENCE
            });
            (
                state.settled.clone(),
                overdue,
                state.asked.clone(),
                state.wanted.clone(),
            )
        };
        match settled {
            Some(Err(why)) => {
                tracing::warn!(app = %self.app, %why, "an app's search action failed");
                let mut state = self.state.borrow_mut();
                state.waiting = false;
                state.since = None;
                state.settled = None;
                state.rows.clear();
                true
            }
            // The answer is in; its records publish on the app's next surface, a frame after it.
            // Until they show, the search is still answering — a source that never sees them stops
            // being waited for once its patience is out.
            Some(Ok(())) => {
                let rows = self.rows_of_answer(&asked);
                if !rows.is_empty() {
                    {
                        let mut state = self.state.borrow_mut();
                        state.rows = rows;
                        state.waiting = false;
                        state.since = None;
                        state.settled = None;
                    }
                    // What the person typed on to while the answer was coming is asked now, so
                    // the newer words reach the service without a frame of idle in between.
                    if wanted != asked && !wanted.is_empty() {
                        self.state.borrow_mut().wanted = wanted;
                        self.ask();
                    }
                    return true;
                }
                if overdue {
                    let mut state = self.state.borrow_mut();
                    state.waiting = false;
                    state.since = None;
                    state.settled = None;
                    return true;
                }
                false
            }
            None if overdue => {
                let mut state = self.state.borrow_mut();
                state.waiting = false;
                state.since = None;
                true
            }
            None => false,
        }
    }

    fn waiting(&self) -> bool {
        let state = self.state.borrow();
        state.waiting
            && state.since.is_none_or(|since| {
                tilo_process_services::time::now().saturating_duration_since(since)
                    < ANSWER_PATIENCE
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::remote::RemoteActionTarget;
    use tilo_actions::{ActionOutput, ApiError, EncodedAction, ExecutionLocus, ResourceSpec};
    use tilo_desktop_search::Target;

    const APP: &str = "so.tilo.tube";

    fn open() -> tilo_actions::ActionSpec {
        tilo_actions::ActionSpec::immediate_encoded(
            OPEN_ACTION,
            "Open",
            ExecutionLocus::ClientLocal,
            EncodedAction {
                type_id: "collab.app.open".into(),
                payload: Vec::new(),
            },
        )
    }

    fn search_action() -> tilo_actions::ActionSpec {
        let mut search = tilo_actions::ActionSpec::immediate_encoded(
            "search",
            "Search",
            ExecutionLocus::ClientLocal,
            EncodedAction {
                type_id: "collab.app.action".into(),
                payload: Vec::new(),
            },
        );
        search
            .type_mut()
            .contract
            .tags
            .push(tilo_actions::SEARCH_TAG.into());
        search
    }

    /// The action host a window's search reaches: what the app publishes, and one ask answered
    /// with the records the service found.
    #[derive(Default)]
    struct Host {
        resources: RefCell<Vec<ResourceSpec>>,
        asks: RefCell<Vec<(ActionAddress, serde_json::Map<String, serde_json::Value>)>>,
        found: RefCell<Vec<ResourceSpec>>,
    }

    impl Host {
        fn with_app() -> Rc<Self> {
            let root = ResourceSpec::new("tl:so.tilo.tube", "tube", "YouTube")
                .with_action(search_action());
            Rc::new(Self {
                resources: RefCell::new(vec![root]),
                ..Self::default()
            })
        }
    }

    impl AppActions for Host {
        fn published(&self, workspace: &str) -> Vec<PublishedActions> {
            vec![PublishedActions::of(
                APP,
                workspace,
                &self.resources.borrow(),
            )]
        }

        fn invoke(
            &self,
            _target: RemoteActionTarget,
            _arguments: serde_json::Map<String, serde_json::Value>,
        ) -> Result<(), ApiError> {
            Ok(())
        }

        fn invoke_answered(
            &self,
            target: RemoteActionTarget,
            arguments: serde_json::Map<String, serde_json::Value>,
            answered: crate::search::Answered,
        ) -> Result<(), ApiError> {
            self.asks.borrow_mut().push((target.address, arguments));
            // The service answered: the records it found are the app's now.
            self.resources
                .borrow_mut()
                .extend(self.found.borrow_mut().drain(..));
            answered(Ok(ActionOutput::default()));
            Ok(())
        }
    }

    tilo_test_env::scenario! {
        fn a_window_asks_its_app_and_its_records_open_in_it;

        phase an_app_that_declares_a_search_is_asked_as_the_person_types;
        {
            let host = Host::with_app();
            *host.found.borrow_mut() = vec![
                ResourceSpec::new("tl:so.tilo.tube:video:v1", "tube.video", "Cats at home")
                    .with_action(open()),
            ];
            let source = app_search(APP, "garden", host.clone(), None)
                .expect("the app declares its search");
            assert!(source.query("cats").is_empty(), "nothing yet while it answers");
            let asks = host.asks.borrow();
            assert_eq!(asks.len(), 1, "the app is asked once");
            assert_eq!(asks[0].0.action, "search");
            assert_eq!(
                asks[0].1.get("query").and_then(serde_json::Value::as_str),
                Some("cats")
            );
            drop(asks);
            assert!(source.poll(), "the answer joined");
            let rows = source.query("cats");
            assert_eq!(rows.len(), 1, "the record it made is the row");
            assert_eq!(rows[0].title, "Cats at home");
            let Target::Invoke(action) = &rows[0].target else {
                panic!("the row opens the record: {:?}", rows[0].target);
            };
            assert_eq!(action.app, APP);
            assert_eq!(action.workspace, "garden");
            assert_eq!(action.address.action, OPEN_ACTION);
            assert_eq!(action.address.resource, "tl:so.tilo.tube:video:v1");
        }

        phase a_query_typed_on_while_answering_is_asked_once_the_answer_is_in;
        {
            let host = Host::with_app();
            *host.found.borrow_mut() = vec![
                ResourceSpec::new("tl:so.tilo.tube:video:v2", "tube.video", "Cats again")
                    .with_action(open()),
            ];
            let source = app_search(APP, "garden", host.clone(), None).expect("declared");
            let _ = source.query("ca");
            let _ = source.query("cats");
            assert_eq!(host.asks.borrow().len(), 1, "one search in flight at a time");
            assert!(source.poll());
            assert_eq!(host.asks.borrow().len(), 2, "the newer words asked after");
        }

        phase an_app_that_declares_no_search_is_not_asked;
        {
            let root = ResourceSpec::new("tl:so.tilo.tube", "tube", "YouTube");
            let host = Rc::new(Host {
                resources: RefCell::new(vec![root]),
                ..Host::default()
            });
            assert!(app_search(APP, "garden", host, None).is_none());
        }
    }
}
