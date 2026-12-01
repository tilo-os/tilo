//! An app the person installed, held at its first start in a workspace while they are asked
//! what network it may reach ([`crate::network_reach`]). A tilolang app's window is held only when
//! it draws its own page: its code runs in the host of its workspace and app, and only its
//! connector waits for the answer, while a page engine runs in the window and reaches the network
//! itself, so the answer fixes that window's sandbox.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::future::Future as _;

use tilo_app_launch::{Launch, Workspace};
use tilo_service::{AskSender, Asked};

use super::Apps;

/// What [`Apps`] asks about apps' network, and what it asked.
#[derive(Default)]
pub(super) struct Reach {
    /// Where the person is asked, once the session lent it ([`Apps::lend_questions`]).
    questions: RefCell<Option<AskSender>>,
    /// The questions up for the person, each with the launch it holds.
    waiting: RefCell<Vec<(Asked, ReachFirst)>>,
    /// The apps, by workspace and app, whose network this session has looked at: each is asked
    /// about at most once a session, so an app the person declined starts without it.
    seen: RefCell<BTreeSet<(String, String)>>,
    /// The launches the person allowed whose grant waits for the workspace's policy to arrive:
    /// nothing is started until the workspace itself holds what they said.
    awaiting_policy: RefCell<Vec<ReachFirst>>,
}

/// What became of the question a launch waited on.
pub(crate) enum Reached {
    /// The person allowed it, or someone in the workspace answered meanwhile: what waited starts.
    Allowed,
    /// The person declined it: what waited does not start, and says why where they look.
    Declined,
}

/// A launch held until the person answered what the app it starts may reach.
pub(crate) struct ReachFirst {
    pub(crate) app: String,
    pub(crate) workspace: String,
    /// The hosts the app declares, `*` for any.
    pub(crate) hosts: Vec<String>,
    /// It asks for calls: audio and video over UDP while a call of it is live.
    pub(crate) calls: bool,
    /// The launches of the app the answer starts, in the order they were asked for: the one
    /// that asked, and every one that came while the question waited (its background program
    /// first, then the window the person opened).
    launches: Vec<Held>,
    /// A tilolang app's window stands already, drawing while the question waits: a decline says
    /// why in it, never that the app did not open.
    pub(crate) opened: bool,
}

/// One launch a question holds.
struct Held {
    launch: Launch,
    new_window: bool,
    instance: Option<u64>,
    reveal: Option<String>,
}

impl Apps {
    /// Where the person is asked about an app before it first starts, once the session lent it.
    pub(super) fn questions(&self) -> Option<AskSender> {
        self.reach.questions.borrow().clone()
    }

    /// Lend where the person is asked what an app may reach before it first starts.
    pub(crate) fn lend_questions(&self, questions: AskSender) {
        *self.reach.questions.borrow_mut() = Some(questions);
    }

    /// Hold `launch` while the person is asked what its app may reach, when it is an app they
    /// installed whose declared network nobody in `workspace` answered yet
    /// ([`Workspace::unanswered_reach`]). A launch of an app whose question waits joins it: a
    /// window the person opens while its program's question waits shows that question, and
    /// opens once they answer. Whether it was held.
    ///
    /// A tilolang app's window is held only when it draws its own page: its code runs in the host
    /// of its workspace and app, not in a launcher sandbox the answer fixes, and what reaches the
    /// network from its code is the connector the answer starts. A window that draws a page has
    /// its engine in the window itself, which reaches the network, so it waits for the answer as
    /// a native app's window does, and opens once they allow it.
    pub(super) fn held_for_reach(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
        reveal: Option<&str>,
    ) -> bool {
        let (Some(app), true) = (launch.package(), workspace.is_workspace()) else {
            return false;
        };
        let Some(questions) = self.reach.questions.borrow().clone() else {
            return false;
        };
        let held = Held {
            launch: launch.clone(),
            new_window,
            instance,
            reveal: reveal.map(str::to_owned),
        };
        // A hosted app's window opens now: the answer starts no window of it later, and its
        // connector is what waits for the grants. One whose window draws its own page is the
        // exception: the page engine runs in that window and reaches the network itself, so the
        // answer fixes the sandbox its window starts in, as it does a native app's.
        let hosted = self.runs_in_process(app) && !super::window_is_its_page(app);
        if let Some((_, first)) = self
            .reach
            .waiting
            .borrow_mut()
            .iter_mut()
            .find(|(_, first)| first.workspace == workspace.id && first.app == app)
        {
            if !hosted {
                first.launches.push(held);
            }
            return !hosted;
        }
        if !self
            .reach
            .seen
            .borrow_mut()
            .insert((workspace.id.clone(), app.to_owned()))
        {
            return false;
        }
        let Some(installed) = app_catalogue::apps::read_one_from_env(app).ok().flatten() else {
            return false;
        };
        let Some(declared) = workspace.unanswered_reach(
            app,
            &installed.manifest.sandbox.net,
            package_store::layout::image_shipped(&installed.payload_root),
        ) else {
            return false;
        };
        let first = ReachFirst {
            app: app.to_owned(),
            workspace: workspace.id.clone(),
            hosts: declared.hosts,
            calls: declared.calls,
            launches: if hosted { Vec::new() } else { vec![held] },
            opened: hosted,
        };
        let asked = crate::network_reach::ask(&questions, &first);
        self.reach.waiting.borrow_mut().push((asked, first));
        !hosted
    }

    /// The held launches whose question went since the last look, with what became of it. A
    /// question someone else in the workspace answered meanwhile is withdrawn as the workspace's
    /// answer: the member who answered it on their own device answered it for everyone, and the
    /// launch starts with what the workspace grants now.
    pub(crate) fn answered_reach(&self) -> Vec<(Reached, ReachFirst)> {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        let mut answered = Vec::new();
        let asked = std::mem::take(&mut *self.reach.waiting.borrow_mut());
        for (mut asked, first) in asked {
            let answered_elsewhere = || {
                self.workspace_named(&first.workspace)
                    .answers_reach(&first.app)
            };
            match std::pin::Pin::new(&mut asked).poll(&mut context) {
                std::task::Poll::Ready(Some(_)) => answered.push((Reached::Allowed, first)),
                std::task::Poll::Ready(None) if answered_elsewhere() => {
                    answered.push((Reached::Allowed, first));
                }
                std::task::Poll::Ready(None) => answered.push((Reached::Declined, first)),
                std::task::Poll::Pending if answered_elsewhere() => {
                    drop(asked);
                    answered.push((Reached::Allowed, first));
                }
                std::task::Poll::Pending => self.reach.waiting.borrow_mut().push((asked, first)),
            }
        }
        answered
    }

    /// Keep `first` until `workspace`'s policy has arrived: the person allowed its app, and
    /// nothing starts before the workspace itself holds the grant the answer writes.
    pub(crate) fn await_workspace_policy(&self, first: ReachFirst) {
        self.reach.awaiting_policy.borrow_mut().push(first);
    }

    /// The allowed launches whose workspace policy `arrived` now says this session holds: what
    /// waited for it, ready to have its grant written and start.
    pub(crate) fn grants_ready(&self, mut arrived: impl FnMut(&str) -> bool) -> Vec<ReachFirst> {
        let mut awaiting = self.reach.awaiting_policy.borrow_mut();
        let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut *awaiting)
            .into_iter()
            .partition(|first| arrived(&first.workspace));
        *awaiting = waiting;
        ready
    }

    /// The person declined what `first`'s app may reach here: its launches start nothing, and each
    /// one that held a window the person opened says why in that window's place. Whether any of
    /// them had a window to say it in.
    pub(crate) fn refuse_reached(&self, first: &ReachFirst) -> bool {
        self.refuse_in_window(first, &crate::network_reach::declined())
    }

    /// The person allowed what `first`'s app may reach, but this computer is not in that
    /// workspace: nothing is written there, and each launch that held a window says why in that
    /// window's place. Whether any of them had a window to say it in.
    pub(crate) fn refuse_not_here(&self, first: &ReachFirst) -> bool {
        self.refuse_in_window(first, &crate::network_reach::not_here())
    }

    /// The launches held for `first` start nothing, and each one that held a window the person
    /// opened says `why` in that window's place. Whether any of them had a window to say it in.
    fn refuse_in_window(&self, first: &ReachFirst, why: &str) -> bool {
        let mut said = false;
        for held in &first.launches {
            if held.instance.is_none() {
                continue;
            }
            self.could_not_open(held.instance, held.launch.app(), None, why);
            said = true;
        }
        said
    }

    /// Start the launches held for `first` , now that the person answered: with what the
    /// workspace grants its app now.
    pub(crate) fn start_reached(&self, first: &ReachFirst) {
        let workspace = self.workspace_named(&first.workspace);
        for held in &first.launches {
            if let Err(error) = self.start_window(
                &held.launch,
                &workspace,
                held.new_window,
                held.instance,
                held.reveal.as_deref(),
            ) {
                tracing::warn!(app = %first.app, ?error, "the app did not start after its network was answered");
            }
        }
    }
}
