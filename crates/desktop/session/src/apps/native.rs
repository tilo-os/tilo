//! A package's native part ([`crate::native_part`]), run beside the windows of its package: asked
//! of the person the first time a window of the package opens on this device, started once they
//! allowed it, and ended when the package's last window here closes or they take the answer back.
//!
//! The part is the package's own launch (`tilo-launcher run --native`), decided by the device's
//! daemon like any launch, so its link to the daemon is the package's: it calls the package's own
//! actions over it, and its window is the package's window, with the system's chrome.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future as _;

use tilo_action_policy::Answer;
use tilo_app_launch::{Launch, Workspace};
use tilo_capabilities::DeviceCap;
use tilo_service::{Asked, Question};

use super::{Apps, Planning};

/// A package in a workspace: its native part runs once there.
type Key = (String, String);

/// The native parts this session asked about and runs.
#[derive(Default)]
pub(super) struct NativeParts {
    /// The questions up for the person, each with the package and workspace it is about.
    asking: RefCell<Vec<(Asked, Key)>>,
    /// The packages asked about this session: a no is not asked again until the next one.
    asked: RefCell<BTreeSet<Key>>,
    /// The launch running each part.
    running: RefCell<BTreeMap<Key, u64>>,
}

/// What became of a question about a native part.
pub(crate) enum NativeAnswer {
    /// The person allowed it: the part started.
    Allowed,
    /// The person declined it: the rest of the package runs, and the part is off.
    Declined,
}

impl Apps {
    /// A window of `app` opened in `workspace`: start its native part when it carries one for
    /// this machine and the person allowed it here, or ask them the first time.
    pub(super) fn open_native_part(&self, app: &str, workspace: &Workspace) {
        if !workspace.is_workspace() || !carries_native_part(app) {
            return;
        }
        let key = (workspace.id.clone(), app.to_owned());
        if self.native.running.borrow().contains_key(&key) {
            return;
        }
        match self.native_answer(app, &workspace.id) {
            Answer::Allow => self.start_native_part(app, &workspace.id),
            Answer::Deny => {}
            Answer::Ask => {
                if !self.native.asked.borrow_mut().insert(key.clone()) {
                    return;
                }
                let Some(questions) = self.questions() else {
                    return;
                };
                let asked = questions.in_workspace(&workspace.id).ask(Question {
                    handle: format!("{}:{}:{app}", crate::native_part::KIND, workspace.id),
                    kind: crate::native_part::KIND.to_owned(),
                    app_id: Some(app.to_owned()),
                    label: crate::app_names::claimant(app),
                    details: serde_json::Value::Null,
                });
                self.native.asking.borrow_mut().push((asked, key));
            }
        }
    }

    /// What the person answered about `app`'s native part in `workspace` on this device.
    fn native_answer(&self, app: &str, workspace: &str) -> Answer {
        self.device_answers
            .borrow()
            .as_ref()
            .map_or(Answer::Ask, |grants| {
                grants.decide(app, Some(workspace), DeviceCap::Native)
            })
    }

    /// Start `app`'s native part in `workspace`: the package's launch as the daemon decides it,
    /// run as its native part. Made again once the daemon decided, when it is deciding.
    fn start_native_part(&self, app: &str, workspace: &str) {
        let launch = Launch::Package {
            app: app.to_owned(),
            open: None,
        };
        let placed = self.workspace_named(workspace);
        let planned = match self.plan(&launch, &placed, false, None) {
            Ok(Planning::Planned(planned)) => planned.native_part(),
            Ok(Planning::Deciding(id)) => {
                let (again, workspace) = (app.to_owned(), workspace.to_owned());
                self.when_decided(
                    id,
                    app.to_owned(),
                    None,
                    Box::new(move |apps| {
                        apps.start_native_part(&again, &workspace);
                        Ok(true)
                    }),
                );
                return;
            }
            Err(error) => {
                tracing::warn!(app, %error, "the app's native part was not planned");
                return;
            }
        };
        match self.spawn(&planned, None, workspace, None, None, None) {
            Ok(id) => {
                self.native
                    .running
                    .borrow_mut()
                    .insert((workspace.to_owned(), app.to_owned()), id);
            }
            Err(error) => tracing::warn!(app, ?error, "the app's native part did not start"),
        }
    }

    /// The questions about native parts the person answered since the last look: a yes is kept as
    /// their answer about this device and starts the part.
    pub(crate) fn answered_native(&self) -> Vec<(NativeAnswer, String)> {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        let mut answered = Vec::new();
        let asking = std::mem::take(&mut *self.native.asking.borrow_mut());
        for (mut asked, (workspace, app)) in asking {
            match std::pin::Pin::new(&mut asked).poll(&mut context) {
                std::task::Poll::Ready(Some(answer)) => {
                    if let Some(grants) = self.device_answers.borrow().as_ref() {
                        grants.answer(
                            &app,
                            DeviceCap::Native,
                            Answer::Allow,
                            tilo_portal::consent::lifetime_of(&answer),
                        );
                    }
                    self.start_native_part(&app, &workspace);
                    answered.push((NativeAnswer::Allowed, app));
                }
                std::task::Poll::Ready(None) => answered.push((NativeAnswer::Declined, app)),
                std::task::Poll::Pending => self
                    .native
                    .asking
                    .borrow_mut()
                    .push((asked, (workspace, app))),
            }
        }
        answered
    }

    /// End each native part whose package has no window here any more, or whose answer the
    /// person took back, and forget the ones that ended by themselves.
    pub(super) fn follow_native_parts(&self) {
        let links = self.state.borrow().links.clone();
        let running: Vec<(Key, u64)> = self
            .native
            .running
            .borrow()
            .iter()
            .map(|(key, id)| (key.clone(), *id))
            .collect();
        for ((workspace, app), id) in running {
            let state = self.state.borrow();
            let ends = if !state.spawner.runs(id) {
                false
            } else if self.native_answer(&app, &workspace) != Answer::Allow {
                tracing::info!(%app, %workspace, "the native part's answer was taken back");
                true
            } else if links
                .as_ref()
                .is_some_and(|links| !links.serves(&app, &workspace))
            {
                tracing::info!(%app, %workspace, "the package's last window closed");
                true
            } else {
                continue;
            };
            if ends {
                state.spawner.end_one(id);
            }
            drop(state);
            self.native.running.borrow_mut().remove(&(workspace, app));
        }
    }
}

/// Whether the installed `app` carries a native part for this machine.
fn carries_native_part(app: &str) -> bool {
    let Some(target) = tilo_app_package::manifest::Native::host_target() else {
        return false;
    };
    app_catalogue::apps::read_one_from_env(app)
        .ok()
        .flatten()
        .is_some_and(|installed| installed.manifest.native.program_for(&target).is_some())
}
