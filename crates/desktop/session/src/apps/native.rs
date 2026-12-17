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
    /// The packages asked about this session: a no is not asked again until the next one, and a
    /// part that ran is asked about again once it ended, should its answer be gone by then.
    asked: RefCell<BTreeSet<Key>>,
    /// The launch running each part.
    running: RefCell<BTreeMap<Key, u64>>,
    /// The parts the person allowed once: for as long as that run of the part lasts, kept nowhere.
    once: RefCell<BTreeSet<Key>>,
    /// The packages whose part this device cannot run, to tell the person about.
    cannot: RefCell<Vec<String>>,
    /// The packages a tilolang process here runs a window of: their records are read through the
    /// package's own actions, which answer only once its process holds a window's instance.
    hosted: std::sync::Arc<std::sync::Mutex<BTreeSet<Key>>>,
    /// The parts allowed to start, waiting for their package's process to hold its first window.
    waiting: RefCell<BTreeSet<Key>>,
    /// The parts whose launch the daemon is deciding: each starts once, however many windows of
    /// its package open meanwhile.
    deciding: RefCell<BTreeSet<Key>>,
}

/// What became of a question about a native part.
pub(crate) enum NativeAnswer {
    /// The person allowed it: the part started.
    Allowed,
    /// The person declined it: the rest of the package runs, and the part is off.
    Declined,
    /// This device has no Vulkan to draw the part with: the rest of the package runs, and the
    /// person is not asked.
    NoVulkan,
}

impl Apps {
    /// What notes that a tilolang process holds a window of `app` in `workspace`, from the thread
    /// that handed it the instance, and wakes the session's loop to start its part.
    pub(super) fn native_hosted(&self) -> impl Fn(&str, &str) + Send + 'static {
        let (hosted, wake) = (
            std::sync::Arc::clone(&self.native.hosted),
            self.state.borrow().wake.clone(),
        );
        move |app: &str, workspace: &str| {
            hosted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert((workspace.to_owned(), app.to_owned()));
            if let Some(wake) = &wake {
                wake();
            }
        }
    }

    /// Start `app`'s native part in `workspace` once its package's process holds a window there:
    /// the part reads the package's record through the package's actions from its first frame.
    /// A session that hands the package's windows to no process of it has none to wait for.
    fn start_native_part_when_hosted(&self, app: &str, workspace: &str) {
        let key = (workspace.to_owned(), app.to_owned());
        let hands_over = self.runs_in_process(app) && self.device_processes().is_ok();
        tracing::debug!(
            app,
            hands_over,
            "native part: when its package's window is hosted"
        );
        let hosted = !hands_over
            || self
                .native
                .hosted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&key);
        if hosted {
            self.start_native_part(app, workspace);
        } else {
            tracing::debug!(app, "native part: waiting for its package's window");
            self.native.waiting.borrow_mut().insert(key);
        }
    }

    /// A window of `app` opened in `workspace`: start its native part when it carries one for
    /// this machine and the person allowed it here, or ask them the first time.
    pub(super) fn open_native_part(&self, app: &str, workspace: &Workspace) {
        tracing::debug!(app, "native part: a window opened");
        if !workspace.is_workspace() {
            tracing::debug!(app, "native part: the personal space starts none");
            return;
        }
        if !carries_native_part(app) {
            tracing::debug!(
                app,
                "native part: its package carries none for this machine"
            );
            return;
        }
        let key = (workspace.id.clone(), app.to_owned());
        if self.native.running.borrow().contains_key(&key) {
            tracing::debug!(app, "native part: it runs already");
            return;
        }
        if !self.draws_with_vulkan() {
            tracing::debug!(app, "native part: this device draws nothing with Vulkan");
            if self.native.asked.borrow_mut().insert(key) {
                self.native.cannot.borrow_mut().push(app.to_owned());
            }
            return;
        }
        match self.native_answer(app, &workspace.id) {
            Answer::Allow => self.start_native_part_when_hosted(app, &workspace.id),
            Answer::Deny => {
                tracing::debug!(app, "native part: the person answered no");
            }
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
                tracing::debug!(app, "native part: asking the person");
                self.native.asking.borrow_mut().push((asked, key));
            }
        }
    }

    /// Whether this device has the Vulkan a native part draws with: a driver of the GPU the
    /// compositor draws on, or the software renderer. Yes while the compositor has not said what
    /// it draws on yet: the part is asked about, and finds out itself.
    #[cfg(target_os = "linux")]
    fn draws_with_vulkan(&self) -> bool {
        let state = self.state.borrow();
        if state.render_node.is_none() && !state.software {
            return true;
        }
        let search = launcher::gpu::IcdSearch::default();
        state.render_node.as_ref().is_some_and(|node| {
            launcher::gpu::select_for_node(node, &search)
                .vulkan_icd_json
                .is_some()
        }) || launcher::gpu::software_pin(&search).is_ok()
    }

    #[cfg(not(target_os = "linux"))]
    fn draws_with_vulkan(&self) -> bool {
        true
    }

    /// What the person answered about `app`'s native part in `workspace` on this device.
    fn native_answer(&self, app: &str, workspace: &str) -> Answer {
        if self
            .native
            .once
            .borrow()
            .contains(&(workspace.to_owned(), app.to_owned()))
        {
            return Answer::Allow;
        }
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
        tracing::debug!(app, workspace, "native part: starting it");
        let key = (workspace.to_owned(), app.to_owned());
        if self.native.running.borrow().contains_key(&key)
            || self.native.deciding.borrow().contains(&key)
        {
            return;
        }
        let launch = Launch::Package {
            app: app.to_owned(),
            open: None,
        };
        let mut placed = self.workspace_named(workspace);
        // An answer for this run alone is kept nowhere the launch reads it from: it goes with it.
        let allowed = (app.to_owned(), DeviceCap::Native);
        if self.native_answer(app, workspace) == Answer::Allow && !placed.devices.contains(&allowed)
        {
            placed.devices.push(allowed);
        }
        let (planned, bound) = match self.plan(&launch, &placed, false, None) {
            Ok(Planning::Planned(planned, bound)) => (planned.native_part(), bound),
            Ok(Planning::Deciding(id)) => {
                self.native.deciding.borrow_mut().insert(key);
                let (again, workspace) = (app.to_owned(), workspace.to_owned());
                self.when_decided(
                    id,
                    app.to_owned(),
                    None,
                    Box::new(move |apps| {
                        apps.native
                            .deciding
                            .borrow_mut()
                            .remove(&(workspace.clone(), again.clone()));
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
        match self.spawn(&planned, bound, None, workspace, None, None, None) {
            Ok(id) => {
                tracing::debug!(app, id, "native part: spawned");
                self.native
                    .running
                    .borrow_mut()
                    .insert((workspace.to_owned(), app.to_owned()), id);
            }
            Err(error) => tracing::warn!(app, ?error, "native part: did not start"),
        }
    }

    /// The questions about native parts the person answered since the last look: a yes is kept as
    /// their answer about this device and starts the part.
    pub(crate) fn answered_native(&self) -> Vec<(NativeAnswer, String)> {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        let mut answered: Vec<(NativeAnswer, String)> = self
            .native
            .cannot
            .borrow_mut()
            .drain(..)
            .map(|app| (NativeAnswer::NoVulkan, app))
            .collect();
        let asking = std::mem::take(&mut *self.native.asking.borrow_mut());
        for (mut asked, (workspace, app)) in asking {
            match std::pin::Pin::new(&mut asked).poll(&mut context) {
                std::task::Poll::Ready(Some(answer)) => {
                    match tilo_portal::consent::lifetime_of(&answer) {
                        tilo_action_types::Lifetime::Once => {
                            self.native
                                .once
                                .borrow_mut()
                                .insert((workspace.clone(), app.clone()));
                        }
                        lifetime => {
                            if let Some(grants) = self.device_answers.borrow().as_ref() {
                                grants.answer(&app, DeviceCap::Native, Answer::Allow, lifetime);
                            }
                        }
                    }
                    self.start_native_part_when_hosted(&app, &workspace);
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
        let ready: Vec<Key> = {
            let hosted = self
                .native
                .hosted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut waiting = self.native.waiting.borrow_mut();
            let ready = waiting
                .iter()
                .filter(|key| hosted.contains(*key))
                .cloned()
                .collect();
            waiting.retain(|key| !hosted.contains(key));
            ready
        };
        for (workspace, app) in ready {
            self.start_native_part(&app, &workspace);
        }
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
            let key = (workspace, app);
            self.native
                .hosted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&key);
            self.native.once.borrow_mut().remove(&key);
            self.native.asked.borrow_mut().remove(&key);
            self.native.running.borrow_mut().remove(&key);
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
