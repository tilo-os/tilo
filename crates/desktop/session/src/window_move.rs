//! Carrying a window the person moves to another workspace.
//! A workspace is the sandbox the window's app runs in: its grants, services,
//! authority and records. None of that follows a tab, so what crosses is the tab
//! and, with it, the record the window shows: the workspaces' store moves that
//! record into the destination ([`crate::window_transfer`]), the app starts again
//! there under its grants, on the record, and the window left behind closes once
//! the new window is up. A move into or out of a workspace other people are in is
//! asked about first; one that cannot be made puts the tab back where it was, with
//! the record where it was, and says why. Nothing in a move waits on the workspaces'
//! store on the session's own thread.
//!
//! A window moved to another of the person's devices goes as continuity's offer made to that
//! device alone ([`crate::continuity`]), and closes here once that device says it opened it.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use collab_types::handoff::HandoffReport;
use tilo_app_launch::Launch;
use tilo_compositor::Compositor;
use tilo_desktop_model::{Layout, TabId, TileContent, Workspace, WorkspaceId};
use ui::resource::DocumentId;

use crate::Shared;
use crate::apps::launch_of;
use crate::broker_services::DeviceWorkspaces;
use crate::i18n::{t, t_args};
use crate::platform::notice::{Notice, Notices};
use crate::window_follow::WindowFollow;
use crate::window_transfer::{self, Fault, Profile};
use tilo_session_core::desktop::navigation::LayoutEffect;
use tilo_session_core::desktop::state::window_menu::OtherScreen;
use tilo_workspace_service::workspaces::person_workspace::devices::{
    ContinuityOffer, Devices, MAX_CONTINUITY_SHOWN_MS,
};

/// The action a move's notice offers: carry the window into its destination.
const CARRY: &str = "window-move-carry";

/// The action a move's notice offers: leave the window where it is.
const STAY: &str = "window-move-stay";

/// The action a move's notice offers: leave the window where it is and open its app in the
/// destination on a copy of what it shows.
const COPY: &str = "window-move-copy";

/// The action a move's notice offers: leave the window where it is and open its app in the
/// destination on nothing of the window's.
const FRESH: &str = "window-move-fresh";

/// The action a move's notice offers where the person may not write: ask whoever may to take
/// what the window shows in.
const ASK: &str = "window-move-ask-owner";

/// The action the notice of a sent ask offers: take it back while nobody answered it.
const WITHDRAW: &str = "window-move-withdraw";

/// What the person asked of a window and a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The window and the record it shows go there, and nothing of it stays.
    Move,
    /// The window stays, and its app opens there on a copy of the record it shows.
    Copy,
    /// The window stays, and its app opens there on nothing of the window's.
    Fresh,
}

/// How long the app started where the tab went may take to open a window there.
const OPENING: Duration = Duration::from_secs(30);

/// [`OPENING`] as a name the environment reads: milliseconds. A test that watches a move give up
/// on a window that never opens waits this rather than the production half minute.
pub const OPENING_ENV: &str = "TILO_WINDOW_MOVE_OPENING_MS";

/// [`OPENING`], or the period the environment names.
fn opening_period() -> Duration {
    let Some(named) = std::env::var(OPENING_ENV).ok() else {
        return OPENING;
    };
    match named.trim().parse::<u64>() {
        Ok(millis) => Duration::from_millis(millis),
        Err(error) => {
            tracing::warn!(%error, "a move's opening period that is not milliseconds is not used");
            OPENING
        }
    }
}

/// A move the person was asked about, waiting for their answer.
struct Asked {
    tab: TabId,
    /// The workspace it is in now, where it stays unless they say otherwise.
    from: WorkspaceId,
    /// What the workspace it leaves is called, for the notice that answers a failed move.
    from_name: String,
    to: WorkspaceId,
    /// What the destination is called and its identity: what the app is started into,
    /// and where the record it shows is kept.
    to_name: String,
    to_id: String,
    app: String,
    app_name: String,
    /// The window it shows now, which the move leaves behind.
    window: u64,
    /// Whether the window shows a record of its own, which moves with it.
    carries: bool,
    /// What the person asked for: a move or a copy.
    mode: Mode,
    /// Another window in the workspace it is in shows the same record, which a move would take
    /// from under it: a copy and a fresh window are offered instead.
    blocked: bool,
    /// Whom the person asks to take the record in, by what they are called, when the person may
    /// not write it in the destination themselves.
    whom: Option<String>,
}

/// An ask that whoever may write in the destination take in the record the window shows.
struct Offering {
    /// The ask's id there.
    id: String,
    /// Whether the record stays where it is (a copy) or leaves once taken in (a move).
    keep: bool,
    /// What the record is called, and whom it asks.
    title: String,
    whom: String,
}

/// The record a window shows, on its way to the workspace the person carried it to.
struct Travelling {
    /// Its id where the window showed it.
    id: DocumentId,
    /// Where the window's saved presentation is read and kept.
    workspaces: DeviceWorkspaces,
    /// The device's daemon, which runs the store's move as the person.
    daemon: tilo_session_client::daemon_documents::DaemonShell,
    /// The app's records where the window showed it, and where it is carried to.
    source: Profile,
    destination: Profile,
    /// Its id where it went, once the store moved it there.
    moved: Option<DocumentId>,
}

/// A move under way.
struct Crossing {
    tab: TabId,
    from: WorkspaceId,
    from_name: String,
    from_id: String,
    to_name: String,
    to_id: String,
    app: String,
    app_name: String,
    /// The window the tab showed where it was, which the move leaves behind.
    window: u64,
    /// What the window showed there, when it showed a record of its own.
    record: Option<Travelling>,
    /// The offer of the window to another device of the person's, when it moves there: `to_id`
    /// is that device's key.
    handing: Option<ContinuityOffer>,
    /// The tab a copy or a fresh window leaves as it is, when this is one: `tab` is then the tab
    /// made for the window there, which goes again if the app opens nothing in it.
    copying: Option<TabId>,
    /// The ask that someone else take the record in, when this is one: the window stays as it is.
    offering: Option<Offering>,
    phase: Phase,
}

/// What a move waits for.
enum Phase {
    /// The window's app was asked to make what it shows durable: its answer, or `None` when it
    /// gave none (its connection closed first, or no app shows the window).
    Checkpointing(Receiver<Option<HandoffReport>>),
    /// The workspaces' store is moving the record to where the tab went.
    Moving(Receiver<Result<DocumentId, Fault>>),
    /// The workspaces' store is writing the ask that someone take the record in.
    Offering(Receiver<Result<(), Fault>>),
    /// The tab waits for the window of the app started in the destination, or the device the
    /// window was offered to says it opened it.
    Opening { since: Instant },
    /// Nothing is waited for: the step that left it here is done.
    Finished,
}

/// The windows the person carries between workspaces, and what they answer before one crosses.
pub(crate) struct Moves {
    /// The moves the person was asked about, by the tag of the notice that asked.
    asking: RefCell<BTreeMap<String, Asked>>,
    /// The asks the person sent, by the tag of the notice that offers taking each back: the
    /// workspace it was sent to and its id there.
    offered: RefCell<BTreeMap<String, (String, String)>>,
    crossing: RefCell<Vec<Crossing>>,
    /// What the person's notices are shown on, where the question and its answer go.
    notices: Rc<dyn Notices>,
    /// Wakes the session's loop when a window's app answered.
    wake: tilo_service::Wake,
    tokens: Cell<u64>,
    /// How long the app started where a tab went may take to open a window there
    /// ([`opening_period`]).
    opening: Duration,
}

impl Moves {
    /// Carries asked about through `notices` , whose answers come back here; `wake` wakes the
    /// session's loop when a window's app answers.
    pub(crate) fn new(notices: Rc<dyn Notices>, wake: tilo_service::Wake) -> Self {
        Self {
            asking: RefCell::new(BTreeMap::new()),
            offered: RefCell::new(BTreeMap::new()),
            crossing: RefCell::new(Vec::new()),
            notices,
            wake,
            tokens: Cell::new(0),
            opening: opening_period(),
        }
    }

    /// Carry out the person's answers and carries, and take every move in flight a step further.
    pub(crate) fn follow(
        &self,
        shared: &Shared,
        compositor: &mut Compositor,
        handoff: Option<&WindowFollow>,
    ) {
        for (tag, key) in self.notices.take_chosen_actions() {
            if let Some(sent) = self.offered.borrow_mut().remove(&tag) {
                if key == WITHDRAW {
                    Self::withdraw(shared, sent);
                }
                continue;
            }
            let Some(asked) = self.asking.borrow_mut().remove(&tag) else {
                continue;
            };
            match key.as_str() {
                ASK if asked.whom.is_some() => self.offer(shared, handoff, asked),
                CARRY if !asked.blocked => self.carry(shared, handoff, asked),
                COPY if asked.carries => self.open_again(shared, handoff, asked, Mode::Copy),
                FRESH => self.open_again(shared, handoff, asked, Mode::Fresh),
                // Any other answer keeps the window where it is, which is where it never left.
                _ => {}
            }
        }
        for carried in shared.desktop.with_policy(|policy| policy.take_carried()) {
            let mode = if carried.copy { Mode::Copy } else { Mode::Move };
            self.consider(shared, handoff, (carried.tab, carried.to), mode);
        }
        for (tab, screen) in shared.handle.take_device_moves() {
            self.send(shared, handoff, tab, screen);
        }
        let moving = std::mem::take(&mut *self.crossing.borrow_mut());
        for one in moving {
            self.step(shared, compositor, one);
        }
    }

    /// The person carried `tab` to the workspace at `to`, or asked for a copy of it there: the
    /// app it shows starts again there, on the record it shows or a copy of it, and what touches
    /// other people, or would take a record from under another window, is asked about first.
    fn consider(
        &self,
        shared: &Shared,
        handoff: Option<&WindowFollow>,
        (tab, to): (TabId, WorkspaceId),
        mode: Mode,
    ) {
        let read = shared.desktop.with_policy(|policy| {
            policy.handle().read(|tree| {
                let here = tab_window(tree, tab, &shared.person, &shared.earlier)?;
                let there = workspace_at(tree, to, &shared.person, &shared.earlier)?;
                Some((here, there))
            })
        });
        let Some((here, there)) = read else {
            // Nothing of an app shows in the tab any more, or its destination went: the tab goes
            // where the person put it, and a copy of nothing is no window at all.
            if mode == Mode::Move {
                let _ = shared.desktop.with_policy(|policy| policy.carry(tab, to));
            }
            return;
        };
        let Some(Launch::Package { app, .. }) = launch_of(&here.app) else {
            // One of this machine's own programs runs with no workspace around it, so its tab
            // crosses as any tab does; it keeps what it shows in its process, which no copy
            // reaches.
            if mode == Mode::Move {
                let _ = shared.desktop.with_policy(|policy| policy.carry(tab, to));
            }
            return;
        };
        let shown = Self::travelling(shared, tab);
        let blocked = shown.as_ref().is_some_and(|id| {
            Self::shown_beside(shared, tab, here.workspace.id).contains(&id.as_str().to_owned())
        });
        let carries = shown.is_some();
        // What the person may not write there themselves, whoever may takes in when asked.
        let whom = (carries && mode != Mode::Fresh)
            .then(|| {
                shared.desktop.with_policy(|policy| {
                    policy
                        .handle()
                        .read(|tree| whom_to_ask(tree, to, &shared.person, &app))
                })
            })
            .flatten();
        let asked = Asked {
            tab,
            from: here.workspace.id,
            from_name: here.workspace.name,
            to,
            to_name: there.name,
            to_id: there.id.to_string(),
            app_name: app_name(&app),
            app,
            window: here.window,
            carries,
            mode,
            blocked,
            whom,
        };
        if asked.whom.is_some() {
            self.ask_owner(asked);
            return;
        }
        // A move touches whoever is in either workspace, and one that would take the record from
        // under another window is no move at all; a copy touches only whoever sees it arrive.
        let asks = match mode {
            Mode::Move => here.workspace.others || there.others || blocked,
            Mode::Copy => carries && there.others,
            Mode::Fresh => false,
        };
        if asks {
            self.ask(asked, here.workspace.others, there.others);
        } else if mode == Mode::Move {
            self.carry(shared, handoff, asked);
        } else {
            let mode = if carries { Mode::Copy } else { Mode::Fresh };
            self.open_again(shared, handoff, asked, mode);
        }
    }

    /// The records the other windows of the workspace at `workspace` show, besides `tab`'s.
    fn shown_beside(shared: &Shared, tab: TabId, workspace: WorkspaceId) -> Vec<String> {
        let tabs: Vec<TabId> = shared.desktop.with_policy(|policy| {
            policy.handle().read(|tree| {
                tree.workspaces
                    .iter()
                    .filter(|held| held.id() == workspace)
                    .flat_map(Workspace::tabs)
                    .map(|held| held.id)
                    .filter(|held| *held != tab)
                    .collect()
            })
        });
        tabs.into_iter()
            .filter_map(|other| shared.notes.window_record(other))
            .map(|(id, _)| id)
            .collect()
    }

    /// Ask the person what the move or copy means before anything crosses, on one sheet: what
    /// goes, what stays, and who sees it or loses it; with a move, a copy and a fresh window to
    /// choose from, as far as each can be made, and leaving it as it is.
    fn ask(&self, asked: Asked, here: bool, there: bool) {
        let title = t_args(
            if asked.mode == Mode::Copy {
                "window-move-ask-copy-title"
            } else {
                "window-move-ask-title"
            },
            &[
                ("app", asked.app_name.clone().into()),
                ("workspace", asked.to_name.clone().into()),
            ],
        );
        let from = || [("workspace", asked.from_name.clone().into())];
        let mut lines = Vec::new();
        let moves = asked.mode == Mode::Move && !asked.blocked;
        if moves {
            lines.push(t(if asked.carries {
                "window-move-ask-carries"
            } else {
                "window-move-ask-what"
            }));
        }
        if asked.blocked {
            lines.push(t_args("window-move-ask-blocked", &from()));
        }
        if asked.carries {
            lines.push(t("window-move-ask-copies"));
        }
        lines.push(t("window-move-ask-fresh"));
        if there && asked.carries {
            lines.push(t_args(
                "window-move-ask-they-see",
                &[("workspace", asked.to_name.clone().into())],
            ));
        }
        if here && moves {
            lines.push(t_args(
                if asked.carries {
                    "window-move-ask-they-lose"
                } else {
                    "window-move-ask-you-leave"
                },
                &from(),
            ));
        }
        let mut choices = Vec::new();
        if moves {
            choices.push((CARRY.to_owned(), t("window-move-ask-carry")));
        }
        if asked.carries {
            choices.push((COPY.to_owned(), t("window-move-ask-copy")));
        }
        choices.push((FRESH.to_owned(), t("window-move-ask-open-fresh")));
        choices.push((STAY.to_owned(), t("window-move-ask-stay")));
        let notice =
            Notice::new(t("window-move-app-name"), 1, title, lines.join("\n")).choosing(choices);
        self.asking.borrow_mut().insert(notice.tag.clone(), asked);
        self.notices.show(&notice);
    }

    /// The person may not write what the window shows where they put it: ask them whether to ask
    /// whoever may to take it in instead, the window staying where it is meanwhile.
    fn ask_owner(&self, asked: Asked) {
        let whom = asked.whom.clone().unwrap_or_default();
        let title = t_args(
            "window-move-offer-title",
            &[
                ("app", asked.app_name.clone().into()),
                ("workspace", asked.to_name.clone().into()),
            ],
        );
        let lines = [
            t_args(
                "window-move-offer-reader",
                &[
                    ("workspace", asked.to_name.clone().into()),
                    ("owner", whom.clone().into()),
                ],
            ),
            t_args(
                if asked.mode == Mode::Copy {
                    "window-move-offer-copies"
                } else {
                    "window-move-offer-moves"
                },
                &[("workspace", asked.from_name.clone().into())],
            ),
            t("window-move-offer-withdraw"),
        ];
        let choices = vec![
            (
                ASK.to_owned(),
                t_args("window-move-offer-ask", &[("owner", whom.into())]),
            ),
            (STAY.to_owned(), t("window-move-ask-stay")),
        ];
        let notice =
            Notice::new(t("window-move-app-name"), 1, title, lines.join("\n")).choosing(choices);
        self.asking.borrow_mut().insert(notice.tag.clone(), asked);
        self.notices.show(&notice);
    }

    /// Ask whoever may write in the destination to take in what the window shows, once its app
    /// saved it: the window and its record stay where they are until they accept.
    fn offer(&self, shared: &Shared, handoff: Option<&WindowFollow>, asked: Asked) {
        let title = shared
            .desktop
            .with_policy(|policy| {
                policy
                    .handle()
                    .read(|tree| tab_of(tree, asked.tab).map(|tab| tab.title.clone()))
            })
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| asked.app_name.clone());
        let Asked {
            tab,
            from,
            from_name,
            to_name,
            to_id,
            app,
            app_name,
            window,
            mode,
            whom,
            ..
        } = asked;
        let Some(from_id) = shared.desktop.with_policy(|policy| {
            policy
                .handle()
                .read(|tree| workspace_at(tree, from, &shared.person, &shared.earlier))
        }) else {
            self.stayed(
                &app_name,
                &to_name,
                &from_name,
                &t("window-move-reason-storage"),
            );
            return;
        };
        let from_id = from_id.id.to_string();
        let mut crossing = Crossing {
            tab,
            from,
            from_name,
            from_id: from_id.clone(),
            to_name,
            to_id,
            app,
            app_name,
            window,
            record: None,
            handing: None,
            copying: None,
            offering: Some(Offering {
                id: uuid::Uuid::new_v4().to_string(),
                keep: mode == Mode::Copy,
                title,
                whom: whom.unwrap_or_default(),
            }),
            phase: Phase::Finished,
        };
        let Some(id) = Self::travelling(shared, tab) else {
            return;
        };
        let Some(record) = Self::record(shared, &crossing, &from_id, id) else {
            self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            return;
        };
        crossing.record = Some(record);
        match handoff {
            Some(handoff) => {
                let phase = self.save_first(handoff, &crossing);
                self.waiting(crossing, phase);
            }
            None => self.send_offer(crossing),
        }
    }

    /// Write the ask, as the person, into the record of asks of the workspace it goes to.
    fn send_offer(&self, crossing: Crossing) {
        let (Some(record), Some(offering)) = (crossing.record.as_ref(), crossing.offering.as_ref())
        else {
            return;
        };
        let (daemon, source, destination, id) = (
            record.daemon.clone(),
            record.source.clone(),
            record.destination.clone(),
            record.id.clone(),
        );
        let (offer, keep, title, from_name) = (
            offering.id.clone(),
            offering.keep,
            offering.title.clone(),
            crossing.from_name.clone(),
        );
        let asking = daemon.clone();
        let answers = window_transfer::off_loop_asking(&daemon, async move {
            window_transfer::offer(
                &asking,
                (&source, &destination),
                &id,
                (&offer, keep),
                (&title, &from_name),
            )
            .await
        });
        self.waiting(crossing, Phase::Offering(answers));
    }

    /// What writing the ask came to: once it is there, the person is told whom it waits for, with
    /// taking it back on the notice.
    fn offering(&self, shared: &Shared, crossing: Crossing, answers: Receiver<Result<(), Fault>>) {
        match answers.try_recv() {
            Err(TryRecvError::Empty) => self.waiting(crossing, Phase::Offering(answers)),
            Ok(Ok(())) => {
                let Some(offering) = crossing.offering else {
                    return;
                };
                let notice = Notice::new(
                    t("window-move-app-name"),
                    1,
                    t_args(
                        "window-move-offered-title",
                        &[
                            ("owner", offering.whom.into()),
                            ("title", offering.title.into()),
                        ],
                    ),
                    t_args(
                        "window-move-offered-body",
                        &[("workspace", crossing.to_name.into())],
                    ),
                )
                .choosing(vec![(
                    WITHDRAW.to_owned(),
                    t("window-move-offered-withdraw"),
                )]);
                self.offered
                    .borrow_mut()
                    .insert(notice.tag.clone(), (crossing.to_id, offering.id));
                self.notices.show(&notice);
            }
            Ok(Err(fault)) => self.give_up(shared, &crossing, &reason(&fault)),
            Err(TryRecvError::Disconnected) => {
                self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            }
        }
    }

    /// Take back the ask `offer` the person sent to `workspace`, while nobody answered it.
    fn withdraw(shared: &Shared, (workspace, offer): (String, String)) {
        let daemon = shared.daemon.clone();
        let asking = daemon.clone();
        window_transfer::off_loop_asking_detached(&daemon, async move {
            let mut arguments = serde_json::Map::new();
            arguments.insert("id".to_owned(), offer.into());
            if let Err(fault) =
                window_transfer::on_asks(&asking, &workspace, "withdraw-offer", arguments).await
            {
                tracing::warn!(?fault, "an ask answered meanwhile was not taken back");
            }
        });
    }

    /// Leave the window where it is and open its app in the workspace the person chose, in a tab of
    /// its own: on a copy of the record the window shows, made once the app saved what it holds,
    /// or on nothing of the window's. A copy whose window never comes is taken back, and the tab
    /// made for it goes.
    fn open_again(
        &self,
        shared: &Shared,
        handoff: Option<&WindowFollow>,
        asked: Asked,
        mode: Mode,
    ) {
        let Asked {
            tab,
            from,
            from_name,
            to,
            to_name,
            to_id,
            app,
            app_name,
            ..
        } = asked;
        let unopened = |why: &str| self.unopened(&app_name, &to_name, &from_name, why);
        let Some(from_id) = shared.desktop.with_policy(|policy| {
            policy
                .handle()
                .read(|tree| workspace_at(tree, from, &shared.person, &shared.earlier))
        }) else {
            unopened(&t("window-move-reason-storage"));
            return;
        };
        let placed = shared
            .desktop
            .with_policy(|policy| policy.open_copy(tab, to));
        let opened = match placed {
            Ok(opened) => opened,
            Err(error) => {
                tracing::warn!(%error, %app, "no tab was made for the window's copy");
                unopened(&t("window-move-reason-storage"));
                return;
            }
        };
        if !shared
            .desktop
            .with_policy(|policy| policy.adopt(&app, opened, None))
        {
            shared
                .desktop
                .with_policy(|policy| policy.release_tab(opened));
            unopened(&t("window-move-reason-storage"));
            return;
        }
        let from_id = from_id.id.to_string();
        let mut crossing = Crossing {
            tab: opened,
            from,
            from_name,
            from_id: from_id.clone(),
            to_name,
            to_id,
            app,
            app_name,
            window: 0,
            record: None,
            handing: None,
            copying: Some(tab),
            offering: None,
            phase: Phase::Finished,
        };
        let shown = (mode == Mode::Copy)
            .then(|| Self::travelling(shared, tab))
            .flatten();
        let Some(id) = shown else {
            self.start(shared, crossing);
            return;
        };
        let Some(record) = Self::record(shared, &crossing, &from_id, id) else {
            self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            return;
        };
        crossing.record = Some(record);
        let asked_for = match handoff {
            Some(handoff) => self.save_first(handoff, &crossing),
            None => Phase::Finished,
        };
        if matches!(asked_for, Phase::Finished) {
            self.carry_record(shared, crossing);
        } else {
            self.waiting(crossing, asked_for);
        }
    }

    /// Carry the tab to the workspace the person chose, and take the record the window shows along.
    fn carry(&self, shared: &Shared, handoff: Option<&WindowFollow>, asked: Asked) {
        let Asked {
            tab,
            from,
            from_name,
            to,
            to_name,
            to_id,
            app,
            app_name,
            window,
            ..
        } = asked;
        // The tab takes the first window the app opens in the destination, and waits there.
        if !shared
            .desktop
            .with_policy(|policy| policy.adopt(&app, tab, None))
        {
            return;
        }
        if let Err(error) = shared.desktop.with_policy(|policy| policy.carry(tab, to)) {
            shared
                .desktop
                .with_policy(|policy| policy.give_up_held(&app));
            tracing::warn!(%error, %app, "the window was not carried");
            return;
        }
        let Some(from_id) = shared.desktop.with_policy(|policy| {
            policy
                .handle()
                .read(|tree| workspace_at(tree, from, &shared.person, &shared.earlier))
        }) else {
            Self::put_back(shared, tab, from, &app);
            self.stayed(
                &app_name,
                &to_name,
                &from_name,
                &t("window-move-reason-storage"),
            );
            return;
        };
        let from_id = from_id.id.to_string();
        let mut crossing = Crossing {
            tab,
            from,
            from_name,
            from_id: from_id.clone(),
            to_name,
            to_id,
            app,
            app_name,
            window,
            record: None,
            handing: None,
            copying: None,
            offering: None,
            phase: Phase::Finished,
        };
        let Some(id) = Self::travelling(shared, crossing.tab) else {
            // Nothing of the window's own travels: its app opens what the destination keeps.
            self.start(shared, crossing);
            return;
        };
        let Some(record) = Self::record(shared, &crossing, &from_id, id) else {
            self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            return;
        };
        let asked_for = match handoff {
            Some(handoff) => self.save_first(handoff, &crossing),
            // No app of this session can be reached: the move reads what it last saved.
            None => Phase::Finished,
        };
        crossing.record = Some(record);
        if matches!(asked_for, Phase::Finished) {
            self.carry_record(shared, crossing);
        } else {
            self.waiting(crossing, asked_for);
        }
    }

    /// What the window's app holds in memory is asked to reach the workspace before it is read.
    fn save_first(&self, handoff: &WindowFollow, crossing: &Crossing) -> Phase {
        let (answered, answers) = std::sync::mpsc::channel();
        let wake = Arc::clone(&self.wake);
        let token = self.next_token();
        handoff.save(
            &crossing.from_id,
            &crossing.app,
            crossing.copying.unwrap_or(crossing.tab),
            token,
            move |report| {
                // The pass that takes it up may already have given the move up.
                let _ = answered.send(report);
                wake();
            },
        );
        Phase::Checkpointing(answers)
    }

    /// The person moved `tab` onto `screen` of another of their devices: what its app holds is
    /// saved first, and the device is offered the window, unless it is offline.
    fn send(
        &self,
        shared: &Shared,
        handoff: Option<&WindowFollow>,
        tab: TabId,
        screen: OtherScreen,
    ) {
        let Some((from, from_name)) = shared.desktop.with_policy(|policy| {
            policy.handle().read(|tree| {
                tab_workspace(tree, tab).map(|workspace| (workspace.id(), workspace.name.clone()))
            })
        }) else {
            return;
        };
        let key = tab.to_string();
        let Some(place) = shared
            .layout
            .borrow()
            .reading()
            .places
            .into_iter()
            .find(|place| place.key == key && !place.shows.is_empty())
        else {
            return;
        };
        // Moving a window would both transfer its record and open it without a press
        // on the destination. A page stays on its device. Its ordinary, independent
        // link can be taken through continuity on the person's other device.
        let reason = if shared.handle.withholds_share(tab, &place.shows) {
            Some("window-move-reason-protected")
        } else if shared.window_shares.borrow_mut().page_window(&place.shows) {
            Some("window-move-reason-page")
        } else {
            None
        };
        if let Some(reason) = reason {
            self.stayed(
                &app_name(&place.shows),
                &screen.device_name,
                &from_name,
                &t(reason),
            );
            return;
        }
        let offer = ContinuityOffer {
            app_id: place.shows.clone(),
            app_name: app_name(&place.shows),
            resource: place.resource,
            view: place.shown_as,
            to: screen.device.clone(),
            output: screen.output,
            workspace: from.to_string(),
            ..ContinuityOffer::default()
        };
        let crossing = Crossing {
            tab,
            from,
            from_name,
            from_id: from.to_string(),
            to_name: screen.device_name,
            to_id: screen.device,
            app_name: offer.app_name.clone(),
            app: place.shows,
            window: shared.handle.window_of_tab(tab).unwrap_or_default(),
            record: None,
            handing: Some(offer),
            copying: None,
            offering: None,
            phase: Phase::Finished,
        };
        if !screen.online {
            let why = t_args(
                "window-move-reason-offline",
                &[("device", crossing.to_name.clone().into())],
            );
            self.give_up(shared, &crossing, &why);
            return;
        }
        match handoff {
            // A window of an app this device runs saves what it holds before the other device
            // reads the record.
            Some(handoff) if crossing.window != 0 => {
                let phase = self.save_first(handoff, &crossing);
                self.waiting(crossing, phase);
            }
            _ => self.hand(shared, crossing),
        }
    }

    /// Offer the window to the device it moves to, through the record of the person's devices.
    fn hand(&self, shared: &Shared, mut crossing: Crossing) {
        let Some(devices) = shared.owner_devices.as_ref() else {
            self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            return;
        };
        let Some(offer) = crossing.handing.as_mut() else {
            return;
        };
        let at_ms = i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX);
        offer.from = devices.who().1;
        offer.shown_ms = at_ms;
        offer.until_ms = at_ms.saturating_add(MAX_CONTINUITY_SHOWN_MS);
        devices
            .record()
            .0
            .invoke_unwaited(&Devices::offering_continuity(offer), |made| {
                if let Err(error) = made {
                    tracing::warn!(%error, "a window was not offered to the device it moves to");
                }
            });
        let since = Instant::now();
        self.waiting(crossing, Phase::Opening { since });
    }

    /// The record the window at `tab` shows, when it is a record of its own that may leave the
    /// workspace: one the workspace keeps for the app goes with the workspace.
    fn travelling(shared: &Shared, tab: TabId) -> Option<DocumentId> {
        let (id, _) = shared.notes.window_record(tab)?;
        DocumentId::parse(&id).filter(|id| !id.is_package_primary())
    }

    /// The record `id` the window shows, as the move takes it from where the window shows it to
    /// the workspace the tab went to. `None` while the session holds no workspaces.
    fn record(
        shared: &Shared,
        crossing: &Crossing,
        from_id: &str,
        id: DocumentId,
    ) -> Option<Travelling> {
        let workspaces = shared.device_workspaces.borrow().clone()?;
        let home = launcher::appdir::host_data_home()?;
        Some(Travelling {
            id,
            workspaces,
            daemon: shared.daemon.clone(),
            source: Profile::of(&home, from_id, &crossing.app),
            destination: Profile::of(&home, &crossing.to_id, &crossing.app),
            moved: None,
        })
    }

    /// Take one step of one move, and put it back in flight when it waits for something.
    fn step(&self, shared: &Shared, compositor: &mut Compositor, mut crossing: Crossing) {
        match std::mem::replace(&mut crossing.phase, Phase::Finished) {
            Phase::Checkpointing(answers) => self.checkpointing(shared, crossing, answers),
            Phase::Moving(answers) => self.moving(shared, crossing, answers),
            Phase::Offering(answers) => self.offering(shared, crossing, answers),
            Phase::Opening { since } => self.opening(shared, compositor, crossing, since),
            Phase::Finished => {}
        }
    }

    /// What the window's app answered: the record moves once the workspace holds everything the
    /// window wrote, and stays where it is when the app did not say so, however long it took to
    /// answer: a big document on a loaded device takes a while, and only its answer, or its
    /// connection closing, says how the save went.
    fn checkpointing(
        &self,
        shared: &Shared,
        crossing: Crossing,
        answers: Receiver<Option<HandoffReport>>,
    ) {
        match answers.try_recv() {
            Err(TryRecvError::Empty) => self.waiting(crossing, Phase::Checkpointing(answers)),
            Ok(Some(HandoffReport::Done { .. })) if crossing.handing.is_some() => {
                self.hand(shared, crossing);
            }
            Ok(Some(HandoffReport::Done { .. })) if crossing.offering.is_some() => {
                self.send_offer(crossing);
            }
            Ok(Some(HandoffReport::Done { .. })) => self.carry_record(shared, crossing),
            Ok(Some(HandoffReport::Failed { reason, .. })) => {
                tracing::warn!(app = %crossing.app, %reason, "the window's app did not save what it shows");
                self.give_up(shared, &crossing, &t("window-move-reason-unsaved"));
            }
            Ok(None) | Err(TryRecvError::Disconnected) => {
                tracing::warn!(app = %crossing.app, "the window's app gave no answer to the save");
                self.give_up(shared, &crossing, &t("window-move-reason-unsaved"));
            }
        }
    }

    /// Whether the move of `tab` waits on its window's app to save what it shows.
    #[cfg(test)]
    fn checkpoint_asked(&self, tab: TabId) -> bool {
        self.crossing.borrow().iter().any(|crossing| {
            crossing.copying.unwrap_or(crossing.tab) == tab
                && matches!(crossing.phase, Phase::Checkpointing(_))
        })
    }

    /// What moving the record to where the tab went came to.
    fn moving(
        &self,
        shared: &Shared,
        mut crossing: Crossing,
        answers: Receiver<Result<DocumentId, Fault>>,
    ) {
        match answers.try_recv() {
            Err(TryRecvError::Empty) => self.waiting(crossing, Phase::Moving(answers)),
            Ok(Ok(moved)) => {
                if let Some(record) = crossing.record.as_mut() {
                    record.moved = Some(moved);
                }
                self.start(shared, crossing);
            }
            Ok(Err(fault)) => self.give_up(shared, &crossing, &reason(&fault)),
            Err(TryRecvError::Disconnected) => {
                self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            }
        }
    }

    /// Whether the window the app was started for came where the tab waits: once it did, the
    /// window the tab left closes.
    fn opening(
        &self,
        shared: &Shared,
        compositor: &mut Compositor,
        crossing: Crossing,
        since: Instant,
    ) {
        let landed = match &crossing.handing {
            Some(offer) => answered(shared, offer),
            None => landed(shared, crossing.tab, crossing.window),
        };
        match landed {
            // A copy or a fresh window leaves the window it came from as it is.
            Landed::Came if crossing.copying.is_some() => {}
            // A window the shell draws, moved to another device, closes as its place.
            Landed::Came if crossing.window == 0 => {
                let _ = shared.handle.dispatch(LayoutEffect::CloseTab {
                    tab: crossing.tab.to_string(),
                });
            }
            Landed::Came => compositor.close_window(crossing.window),
            Landed::Refused(why) if !why.is_empty() => self.give_up(shared, &crossing, &why),
            Landed::Waiting if since.elapsed() < self.opening => {
                self.waiting(crossing, Phase::Opening { since });
            }
            // The tab went while its app started: the record is where the person put it.
            Landed::Gone => {}
            _ if crossing.handing.is_some() => {
                let why = t_args(
                    "window-move-reason-no-answer",
                    &[("device", crossing.to_name.clone().into())],
                );
                self.give_up(shared, &crossing, &why);
            }
            _ => self.give_up(shared, &crossing, &t("window-move-reason-no-window")),
        }
    }

    /// Move the record the window shows to the workspace the tab went to.
    fn carry_record(&self, shared: &Shared, crossing: Crossing) {
        let Some(record) = crossing.record.as_ref() else {
            self.start(shared, crossing);
            return;
        };
        let (daemon, workspaces, source, destination, id, tab) = (
            record.daemon.clone(),
            record.workspaces.clone(),
            record.source.clone(),
            record.destination.clone(),
            record.id.clone(),
            crossing.tab,
        );
        let copying = crossing.copying;
        let Some(answers) = window_transfer::off_loop(move || match copying {
            Some(from) => window_transfer::copy(
                &daemon,
                &workspaces,
                (&source, &destination),
                &id,
                (from, tab),
            ),
            None => window_transfer::carry(&daemon, &workspaces, (&source, &destination), &id, tab),
        }) else {
            self.give_up(shared, &crossing, &t("window-move-reason-storage"));
            return;
        };
        self.waiting(crossing, Phase::Moving(answers));
    }

    /// Start the window's app in the workspace the person carried the tab to, on the record that
    /// came along when one did.
    fn start(&self, shared: &Shared, crossing: Crossing) {
        let on = crossing
            .record
            .as_ref()
            .and_then(|record| record.moved.as_ref())
            .map(|moved| Launch::Record {
                app: crossing.app.clone(),
                record: moved.as_str().to_owned(),
                visitor: false,
            });
        let launch = on.unwrap_or_else(|| Launch::Package {
            app: crossing.app.clone(),
            open: None,
        });
        let started = shared.launch.as_deref().is_some_and(|apps| {
            let workspace = apps.workspace_named(&crossing.to_id);
            match apps.start_beside(&launch, &workspace, Some(crossing.tab), None) {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        app = %crossing.app,
                        workspace = %crossing.to_name,
                        "an app did not start where the person carried its window"
                    );
                    false
                }
            }
        });
        if !started {
            self.give_up(shared, &crossing, &t("window-move-reason-no-start"));
            return;
        }
        let since = Instant::now();
        self.waiting(crossing, Phase::Opening { since });
    }

    /// The record the move took to where the tab went goes back where it was, as the person: the
    /// window the tab goes back to shows it there.
    fn bring_back(crossing: &Crossing) {
        let Some(record) = crossing.record.as_ref() else {
            return;
        };
        let Some(moved) = record.moved.clone() else {
            return;
        };
        let (daemon, source, destination, id) = (
            record.daemon.clone(),
            record.source.clone(),
            record.destination.clone(),
            record.id.clone(),
        );
        // A copy goes: the record it was made of never left.
        if crossing.copying.is_some() {
            if let Err(error) = window_transfer::off_loop_detached(move || {
                if let Err(fault) = window_transfer::withdraw_copy(&daemon, &destination, &moved) {
                    tracing::warn!(
                        ?fault,
                        "a copy whose window never came stayed where it went"
                    );
                }
            }) {
                tracing::warn!(%error, "a copy whose window never came stayed where it went");
            }
            return;
        }
        if let Err(error) = window_transfer::off_loop_detached(move || {
            if let Err(fault) =
                window_transfer::move_record(&daemon, &destination, &source, &moved, &id)
            {
                tracing::warn!(?fault, "a record stayed where a failed move took it");
            }
        }) {
            tracing::warn!(%error, "a record stayed where a failed move took it");
        }
    }

    /// The move cannot be made: the record goes back where it was, the tab goes back too, and the
    /// person is told why.
    fn give_up(&self, shared: &Shared, crossing: &Crossing, why: &str) {
        // An ask left everything where it was, and nothing of it was written.
        if crossing.offering.is_some() {
            self.stayed(
                &crossing.app_name,
                &crossing.to_name,
                &crossing.from_name,
                why,
            );
            return;
        }
        // A copy or a fresh window left its window as it was: the copy and the tab made for it go.
        if crossing.copying.is_some() {
            Self::bring_back(crossing);
            shared
                .desktop
                .with_policy(|policy| policy.release_tab(crossing.tab));
            self.unopened(
                &crossing.app_name,
                &crossing.to_name,
                &crossing.from_name,
                why,
            );
            return;
        }
        // A window offered to another device never left: nothing of it comes back.
        if crossing.handing.is_none() {
            Self::bring_back(crossing);
            Self::put_back(shared, crossing.tab, crossing.from, &crossing.app);
        }
        self.stayed(
            &crossing.app_name,
            &crossing.to_name,
            &crossing.from_name,
            why,
        );
    }

    /// Nothing crossed: the tab goes back where it was, still showing the window it had.
    fn put_back(shared: &Shared, tab: TabId, from: WorkspaceId, app: &str) {
        shared
            .desktop
            .with_policy(|policy| policy.give_up_held(app));
        let _ = shared.desktop.with_policy(|policy| policy.carry(tab, from));
    }

    /// Say the window `app` shows did not move to `place` (a workspace or a device) and stayed in
    /// the workspace `source`, and why.
    fn stayed(&self, app: &str, place: &str, source: &str, why: &str) {
        let title = t_args(
            "window-move-stayed-title",
            &[
                ("app", app.to_owned().into()),
                ("place", place.to_owned().into()),
            ],
        );
        let body = t_args(
            "window-move-stayed-body",
            &[
                ("workspace", source.to_owned().into()),
                ("reason", why.to_owned().into()),
            ],
        );
        self.notices
            .show(&Notice::new(t("window-move-app-name"), 1, title, body));
    }

    /// Say `app` did not open again in `place`, the window in `source` is as it was, and why.
    fn unopened(&self, app: &str, place: &str, source: &str, why: &str) {
        let title = t_args(
            "window-move-unopened-title",
            &[
                ("app", app.to_owned().into()),
                ("place", place.to_owned().into()),
            ],
        );
        let body = t_args(
            "window-move-unopened-body",
            &[
                ("workspace", source.to_owned().into()),
                ("reason", why.to_owned().into()),
            ],
        );
        self.notices
            .show(&Notice::new(t("window-move-app-name"), 1, title, body));
    }

    /// Put the move back in flight, waiting for `phase` .
    fn waiting(&self, mut crossing: Crossing, phase: Phase) {
        crossing.phase = phase;
        self.crossing.borrow_mut().push(crossing);
    }

    fn next_token(&self) -> u64 {
        let token = self.tokens.get().wrapping_add(1);
        self.tokens.set(token);
        token
    }
}

impl crate::Session {
    /// Carry out the person's answers and carries since the last pass: asked first
    /// where other people are involved, then the record moves along, the app runs there,
    /// and the window it left closes once the app has one there.
    pub(crate) fn follow_window_moves(&mut self) {
        // The window's app is asked through the device's dispatch, as the person, on the shell's
        // link.
        let handoff = self
            .shared
            .daemon
            .link()
            .ok()
            .map(|link| crate::window_follow::WindowFollow::new(Arc::new(link.dispatch())));
        self.shared
            .moves
            .follow(&self.shared, &mut self.compositor, handoff.as_ref());
    }
}

/// Whether the tab a move waits on took the window the app started for it.
enum Landed {
    /// The tab holds another window of the app now: the move landed.
    Came,
    /// The window has not mapped yet: the tab still shows the one it had.
    Waiting,
    /// The tab is gone.
    Gone,
    /// The device the window was offered to could not open it, and says why.
    Refused(String),
}

/// Whether the tab at `tab` took a window other than `window` .
fn landed(shared: &Shared, tab: TabId, window: u64) -> Landed {
    shared.desktop.with_policy(|policy| {
        policy.handle().read(|tree| match tab_tile(tree, tab) {
            None => Landed::Gone,
            Some(TileContent::Foreign { surface_id, .. }) if *surface_id != window => Landed::Came,
            Some(_) => Landed::Waiting,
        })
    })
}

/// What the device `offer` was made to said of it: it opened it, could not and why, or nothing yet.
fn answered(shared: &Shared, offer: &ContinuityOffer) -> Landed {
    let answer = shared.owner_devices.as_ref().and_then(|devices| {
        let record = devices.devices();
        let kept = record
            .continuity
            .get(&tilo_resource::Id::from_raw(offer.from.clone()))?;
        (kept.shown_ms == offer.shown_ms).then(|| kept.answered_by(&offer.to).cloned())?
    });
    match answer {
        Some(answer) if answer.taken => Landed::Came,
        Some(answer) => Landed::Refused(answer.reason),
        None => Landed::Waiting,
    }
}

/// Why a step of a move failed, as the person is told it.
fn reason(fault: &Fault) -> String {
    match fault {
        Fault::Refused(error) => {
            tracing::warn!(%error, "a record could not be moved");
            t("window-move-reason-record")
        }
        Fault::Profile(error) => {
            tracing::warn!(%error, "a window's app profile could not be read");
            t("window-move-reason-storage")
        }
    }
}

/// A workspace as a move reads it.
struct WorkspaceRead {
    id: WorkspaceId,
    name: String,
    /// Whether anyone besides this person belongs to it: what it holds is shared with them whether
    /// or not they are here.
    others: bool,
}

/// What stands at `tab` : the window filling it, the app that window belongs to, and the workspace
/// it is in.
struct TabWindow {
    app: String,
    window: u64,
    workspace: WorkspaceRead,
}

/// The tab `tab`, as the shell has it.
fn tab_of(tree: &Layout, tab: TabId) -> Option<&tilo_desktop_model::Tab> {
    tree.workspaces
        .iter()
        .flat_map(|workspace| &workspace.strips)
        .flat_map(|strip| &strip.window_groups)
        .flat_map(|group| &group.tabs)
        .find(|held| held.id == tab)
}

/// The tile `tab` holds, as the shell has it.
fn tab_tile(tree: &Layout, tab: TabId) -> Option<&TileContent> {
    tab_of(tree, tab).map(|held| &held.tile)
}

/// Whom `person` asks to take in `app`'s records in the workspace at `to`, by what they are
/// called: `None` when they may write them there themselves. The workspace decides what is
/// written in it again when the record arrives; this only says what to offer.
fn whom_to_ask(tree: &Layout, to: WorkspaceId, person: &str, app: &str) -> Option<String> {
    let workspace = tree.workspaces.iter().find(|held| held.id() == to)?;
    let policy = &workspace.policy;
    // A workspace this shell knows no owner of yet says nothing of who writes there: the move is
    // tried, and the store decides it.
    let owner = policy.owner()?;
    // Only a member is asked about: anyone else has no part of it to ask in.
    policy.role_of(person)?;
    let writes = owner == person
        || policy.answer_at(
            person,
            &policy.node().app(app),
            tilo_action_types::ActionKind::Undoable,
            tilo_clock::unix_now(),
        ) == tilo_action_policy::Answer::Allow;
    if writes {
        return None;
    }
    Some(
        workspace
            .person_name(owner)
            .map_or_else(|| t("window-move-offer-the-owner"), str::to_owned),
    )
}

/// The workspace the tab `tab` stands in.
fn tab_workspace(tree: &Layout, tab: TabId) -> Option<&Workspace> {
    tree.workspaces.iter().find(|workspace| {
        workspace.strips.iter().any(|strip| {
            strip
                .window_groups
                .iter()
                .any(|group| group.tabs.iter().any(|held| held.id == tab))
        })
    })
}

/// The window `tab` shows and the workspace the tab stands in; `None` when the tab is not on the
/// shell or holds no window of an app this device started.
fn tab_window(tree: &Layout, tab: TabId, person: &str, earlier: &[String]) -> Option<TabWindow> {
    let TileContent::Foreign { app_id, surface_id } = tab_tile(tree, tab)? else {
        return None;
    };
    let workspace = tab_workspace(tree, tab)?;
    Some(TabWindow {
        app: app_id.clone(),
        window: *surface_id,
        workspace: read(workspace, person, earlier),
    })
}

fn workspace_at(
    tree: &Layout,
    id: WorkspaceId,
    person: &str,
    earlier: &[String],
) -> Option<WorkspaceRead> {
    tree.workspaces
        .iter()
        .find(|workspace| workspace.id() == id)
        .map(|workspace| read(workspace, person, earlier))
}

fn read(workspace: &Workspace, person: &str, earlier: &[String]) -> WorkspaceRead {
    let mine = |id: &str| id == person || earlier.iter().any(|old| old == id);
    WorkspaceRead {
        id: workspace.id(),
        name: workspace.name.clone(),
        others: workspace
            .policy
            .readers_at(tilo_clock::unix_now())
            .into_iter()
            .any(|(reader, _)| !mine(&reader)),
    }
}

/// What the person calls `app` , when this machine knows a package by that name.
fn app_name(app: &str) -> String {
    app_catalogue::apps::read_one_from_env(app)
        .ok()
        .flatten()
        .map(|installed| installed.display_name)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| app.to_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::banners::Banners as _;
    use collab_types::store::wire::{Command, Edit, Reply};
    use tilo_action_policy::Role;
    use tilo_compositor::OutputConfig;
    use tilo_desktop_model::{Strip, StripId};
    use tilo_desktop_policy::Window;
    use tilo_session_core::desktop::state::window_menu::{
        copy_to_workspace_id, move_to_workspace_id,
    };

    use crate::apps::Apps;
    use crate::{AppActions, Options, Session};

    use super::*;

    /// The app a test installs: a Tilo package whose window fills a tab.
    const PROBE: &str = "so.tilo.probe";

    /// The kind of record the app keeps a window of: a note of its own.
    const NOTE: &str = "probe.note";

    /// The person a workspace of the tests' is founded for, when the person themselves may not
    /// write there.
    const ANOTHER: [u8; 32] = [0x9e; 32];

    /// What the app's package declares of its records: the note, and the verb that writes one.
    const DECLARED: &str = r#"format = 2

[[resources]]
kind = "probe.note"
label = "Note"
version = 1
fields = [
  { path = "body", type = "text" },
]
verbs = [
  { id = "write", label = "Write", kind = "undoable" },
]
"#;

    /// The display every headless session here draws on.
    const WIDTH: i32 = 1280;
    /// See [`WIDTH`].
    const HEIGHT: i32 = 800;

    /// A workspace owned by `owner` , with `members` in it.
    fn workspace(owner: &str, members: &[&str]) -> Workspace {
        let mut workspace = Workspace::new(WorkspaceId::new(), "Studio");
        workspace.policy.set_owner(owner.to_owned());
        for member in members {
            workspace
                .policy
                .add_member((*member).to_owned(), Role::Editor);
        }
        workspace
    }

    /// A move crosses a sharing boundary exactly when someone besides the person may read the
    /// workspace it leaves or enters: the window and the record it takes are theirs to see, or
    /// leaving takes it from them.
    #[test]
    fn a_move_is_shared_when_someone_else_may_read_either_workspace() {
        let alone = workspace("pat", &[]);
        assert!(
            !read(&alone, "pat", &[]).others,
            "the person's own workspace"
        );
        assert!(
            !read(&alone, "pat", &["pat-was".to_owned()]).others,
            "a workspace under the name this person held before"
        );
        assert!(
            !read(&workspace("pat-was", &[]), "pat", &["pat-was".to_owned()]).others,
            "one of the person's own is its owner"
        );
        assert!(
            read(&workspace("pat", &["ada"]), "pat", &[]).others,
            "a member is in it"
        );
        assert!(
            read(&workspace("ada", &["pat"]), "pat", &[]).others,
            "someone else owns it"
        );
    }

    /// A shell with a session on it, and the window of [`PROBE`] in a tab of the workspace in front.
    struct Shell {
        _home: tilo_test_env::TestHome,
        /// What the window's app is told about each save it is asked, and where it says it
        /// listens: [`window_app`].
        app: std::os::unix::net::UnixStream,
        /// Where every start of the app connects to be told: kept, so a later start finds it.
        _apps: std::os::unix::net::UnixListener,
        /// The device's daemon, holding both workspaces on a real workspace service: the
        /// session's shell link, where the move runs as whoever the session is of.
        device: crate::daemon_fixture::TestDaemon,
        /// Where each start is written down.
        started: PathBuf,
        /// What each start was handed.
        arguments: PathBuf,
        session: Session,
        /// The workspace the window is in, and the one behind it.
        from: String,
        to: WorkspaceId,
        to_id: String,
        /// The tab the window fills.
        tab: TabId,
    }

    impl Shell {
        /// A shell of two workspaces of the person's own.
        fn new() -> Self {
            Self::new_elsewhere(None)
        }

        /// A shell of two workspaces, the one `elsewhere` names founded for [`ANOTHER`]: this
        /// device stays one of its administrators, and the person is not its owner.
        #[expect(
            clippy::too_many_lines,
            reason = "one test's whole flow, from its setup to what it proves"
        )]
        fn new_elsewhere(elsewhere: Option<WorkspaceId>) -> Self {
            let mut home = tilo_test_env::TestHome::new().expect("a home");
            let started = home.home().join("started");
            let arguments = home.home().join("arguments");
            install(&mut home);
            // The launches the session records, which the device's daemon admits each app's
            // connection by.
            let launches = std::sync::Arc::new(crate::Launches::default());
            // The workspace in front and the one behind it, as the shell below shows them, kept by
            // the device's daemon, whose store knows the app's records as its package declares them.
            let (from, to) = (WorkspaceId::from_u128(1), WorkspaceId::from_u128(2));
            let (from_id, to_id) = (from.to_string(), to.to_string());
            let elsewhere = elsewhere.map(|workspace| (workspace.to_string(), ANOTHER));
            let device = crate::daemon_fixture::TestDaemon::writing_launched_for(
                &[&from_id, &to_id],
                elsewhere
                    .as_ref()
                    .map(|(workspace, owner)| (workspace.as_str(), *owner)),
                Some(std::sync::Arc::clone(&launches)
                    as std::sync::Arc<
                        dyn tilo_app_host::services::LauncherServices,
                    >),
            );
            let control = home.home().join("app.sock");
            let apps_told =
                std::os::unix::net::UnixListener::bind(&control).expect("the app's control socket");
            // The launcher records what it was asked, then runs the window's app as the launcher
            // runs a package's: the app connects to the device's daemon itself.
            let stand_in = tilo_test_env::stand_in(
                home.home().join("tilo-launcher"),
                &format!(
                    "printf '%s\\n' \"$$\" >> '{started}'\n\
                     printf '%s\\n' \"$*\" >> '{arguments}'\n\
                     exec '{app}' '{socket}' '{control}' '{PROBE}' \"${{TILO_CONTINUITY_INSTANCE:-}}\" \"$@\"\n",
                    started = started.display(),
                    arguments = arguments.display(),
                    app = window_app().display(),
                    socket = device.socket().display(),
                    control = control.display(),
                ),
            )
            .expect("a launcher");
            device.workspaces().declare_package_surface(
                PROBE,
                tilo_surface_compile::compile(DECLARED)
                    .expect("the surface compiles")
                    .as_bytes(),
            );
            // Each workspace runs that version of the app: a store judges an app's writes by the
            // version the workspace pins, and a surface on its own declares nothing a write could
            // name.
            {
                let mut running = vec![from_id.clone(), to_id.clone()];
                if let Some((elsewhere, _)) = &elsewhere
                    && !running.contains(elsewhere)
                {
                    running.push(elsewhere.clone());
                }
                let workspaces = device.workspaces().clone();
                let installed = tilo_rt::app()
                    .block_on(async move {
                        for workspace in &running {
                            tilo_workspace_service::workspaces::fixtures::install_app(
                                &workspaces,
                                workspace,
                                PROBE,
                            )
                            .await?;
                        }
                        Ok::<(), String>(())
                    })
                    .expect("the runtime runs");
                if let Err(why) = installed {
                    panic!("each workspace runs the app whose records it holds: {why}");
                }
            }
            let link = device.shell_link();
            let state = home.state().to_path_buf();
            let mut environment = tilo_app_launch::SessionEnvironment::from_process();
            environment.wayland_socket = Some(home.runtime().join("wayland-7"));
            let apps = Rc::new(Apps::with_launcher(
                environment,
                None,
                Some(stand_in.path().to_owned()),
            ));
            let mut session = Session::headless(
                Options {
                    presentation: ui::headless::fixture_runner_inputs,
                    collab: false,
                    launches,
                    apps: Some(Rc::clone(&apps) as Rc<dyn AppActions>),
                    launch: Some(Rc::clone(&apps)),
                    state: Some(state),
                    shell_link: Some(link),
                    ..Options::default()
                },
                &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
            )
            .expect("a session");
            // The shell this device shows, as a session that came back to one puts it in front.
            session.handle().replace_tree(two_workspaces());
            *session.shared.device_workspaces.borrow_mut() = Some(device.device_workspaces());
            // The person opens the app: the shell holds a tab for its window, which the window's
            // app is started as.
            session
                .desktop()
                .with_policy(|policy| {
                    policy.handle().dispatch(
                        tilo_session_core::desktop::navigation::ChromeEffect::OpenApp {
                            app: PROBE.into(),
                            beside: None,
                            background: None,
                            float: None,
                        },
                    )
                })
                .expect("the person opens the app");
            wait(&mut session, "the app is started", |_| {
                (starts(&started) == 1).then_some(())
            });
            let (app, instance) = listening(&mut session, &apps_told);
            session
                .desktop()
                .with_policy(|policy| policy.map(window(11, PROBE)))
                .expect("the window maps");
            let tab = wait(&mut session, "the window takes a tab", |session| {
                let tabs = tabs_of(session);
                tabs.iter().find_map(|tab| match tile_of(session, *tab) {
                    Some(TileContent::Foreign { surface_id: 11, .. }) => Some(*tab),
                    _ => None,
                })
            });
            assert_eq!(
                tab, instance,
                "the window takes the tab the shell held for it, which its app was started as"
            );
            Self {
                _home: home,
                app,
                _apps: apps_told,
                device,
                started,
                arguments,
                session,
                from: from_id,
                to,
                to_id,
                tab,
            }
        }

        /// The record the window shows: a note the app wrote in the workspace it is in.
        fn showing(&self, body: &str) -> DocumentId {
            let id = DocumentId::minted();
            let stamp = tilo_resource_store::Stamp {
                verb: "write".to_owned(),
                invocation: uuid::Uuid::new_v4().to_string(),
                ..tilo_resource_store::Stamp::default()
            };
            let written = self.command(
                &self.from,
                Command::Batch(vec![
                    Command::Put {
                        kind: NOTE.to_owned(),
                        id: id.as_str().to_owned(),
                        resource: collab_types::store::Resource {
                            readers: collab_types::EVERY_MEMBER.to_owned(),
                            parent: None,
                            order: None,
                            fields: std::collections::BTreeMap::new(),
                            read: None,
                        },
                        stamp: stamp.clone(),
                    },
                    Command::Edit {
                        kind: NOTE.to_owned(),
                        id: id.as_str().to_owned(),
                        edits: vec![Edit::Splice {
                            field: "body".to_owned(),
                            at: 0,
                            delete: 0,
                            insert: body.to_owned(),
                        }],
                        stamp,
                    },
                ]),
            );
            assert!(
                matches!(written, Ok(Reply::Written)),
                "the workspace keeps the note: {written:?}"
            );
            // The window's app holds the record it shows, as its window reports it, which the
            // session keeps beside the window: what the daemon's broker reads afresh each pass
            // would name nothing until the app holds it.
            self.session
                .shared
                .notes
                .note(self.tab, PROBE, &self.from, id.as_str());
            id
        }

        /// `command` as the app's store answers it in `workspace`, for the device's own person.
        fn command(&self, workspace: &str, command: Command) -> Result<Reply, String> {
            command_in(self.device.workspaces(), workspace, command)
        }

        /// What the note `id` of `workspace` holds; `None` while the workspace holds no such note.
        fn note(&self, workspace: &str, id: &DocumentId) -> Option<String> {
            note_in(self.device.workspaces(), workspace, id)
        }

        /// The notes of `workspace`, by id.
        fn notes(&self, workspace: &str) -> Vec<String> {
            notes_in(self.device.workspaces(), workspace)
        }

        /// The person moves the window to the workspace behind.
        fn carry(&mut self) {
            self.carry_asking();
            self.saved();
        }

        /// The person moves the window to the workspace behind, and the move asks the window's
        /// app to make what it shows durable, and waits on it.
        fn carry_asking(&mut self) {
            self.session
                .handle()
                .choose_window_menu(self.tab, &move_to_workspace_id(self.to), None)
                .expect("the person moves the window");
            let tab = self.tab;
            wait(
                &mut self.session,
                "the move asks the app to save",
                |session| session.shared.moves.checkpoint_asked(tab).then_some(()),
            );
        }

        /// The window's app goes on with the save it was asked as `word` says: `saved`, `failed`,
        /// or `quit` mid-save.
        fn answer(&mut self, word: &str) {
            use std::io::Write as _;
            writeln!(self.app, "{word}").expect("the app hears how its save goes");
        }

        /// The window's app wrote everything it shows to the workspace, and says so.
        fn saved(&mut self) {
            self.answer("saved");
        }

        /// What the person typed last in the note `id`, `typed` at its end, as the window's app
        /// writes it to the workspace when it saves.
        fn typed(&self, id: &DocumentId, typed: &str) {
            let held = self.note(&self.from, id).expect("the note is here");
            let written = self.command(
                &self.from,
                Command::Edit {
                    kind: NOTE.to_owned(),
                    id: id.as_str().to_owned(),
                    edits: vec![Edit::Splice {
                        field: "body".to_owned(),
                        at: held.chars().count(),
                        delete: 0,
                        insert: typed.to_owned(),
                    }],
                    stamp: tilo_resource_store::Stamp {
                        verb: "write".to_owned(),
                        invocation: uuid::Uuid::new_v4().to_string(),
                        ..tilo_resource_store::Stamp::default()
                    },
                },
            );
            assert!(
                matches!(written, Ok(Reply::Written)),
                "the workspace keeps what was typed: {written:?}"
            );
        }

        /// `workspace` answers what the person writes there with `answer`, as its owners
        /// granted: reading stays theirs, so what they did there still reads.
        fn grant(&self, workspace: &str, answer: tilo_action_policy::Answer) {
            use tilo_action_policy::{Grant, Grantee, TreePath};
            use tilo_action_types::KindSet;
            let person = hex::encode(self.device.certificate().user_public_key);
            let workspaces = self.device.workspaces().clone();
            let workspace = workspace.to_owned();
            tilo_rt::app()
                .block_on(async move {
                    tilo_workspace_service::workspaces::fixtures::record_grants(
                        &workspaces,
                        &workspace,
                        &[Grant::new(
                            "mover",
                            Grantee::person(person.clone()),
                            TreePath::workspace(&workspace),
                            KindSet::UNDOABLE,
                            answer,
                            Grantee::person(person),
                        )],
                    )
                    .await;
                })
                .expect("the runtime runs");
        }

        /// Wait for the app the move starts where the window went, and what it was handed: the
        /// workspace, and the record it opens.
        fn arrived(&mut self) -> (String, DocumentId) {
            let told = wait(
                &mut self.session,
                "the app runs where the window went",
                |session| {
                    // The launcher writes a start's pid before what it was handed, so a second
                    // pid is not yet a second start to read: wait for the second start's
                    // arguments, which is what the assertions below read. A start that names
                    // another workspace than the move's is read and reported there.
                    let started_twice = started_with(&self.arguments) == 2
                        && handed(&self.arguments, "--workspace-id").is_some();
                    if started_twice {
                        return Some(None);
                    }
                    session
                        .notifications()
                        .feed()
                        .banners
                        .into_iter()
                        .find(|banner| banner.notification.title.contains("Probe"))
                        .map(|banner| Some(banner.notification.body))
                },
            );
            assert_eq!(told, None, "the move is made, not put back");
            assert_eq!(
                handed(&self.arguments, "--workspace-id").as_deref(),
                Some(self.to_id.as_str()),
                "the app runs under the grants of the workspace the window went to"
            );
            let opened = handed(&self.arguments, "--open-uri")
                .expect("the launch opens the record it shows");
            let id = DocumentId::from_uri(&opened)
                .expect("the launch opens the record the window carried");
            (opened, id)
        }

        /// The window the app opened in the destination takes the tab.
        fn land(&mut self) {
            self.session
                .desktop()
                .with_policy(|policy| policy.map(window(12, PROBE)))
                .expect("the window maps");
            wait(
                &mut self.session,
                "the new window takes the tab",
                |session| {
                    matches!(
                        tile_of(session, self.tab),
                        Some(TileContent::Foreign { surface_id: 12, .. })
                    )
                    .then_some(())
                },
            );
        }

        /// What the person is told about the app's window, once they are: its body.
        fn told(&mut self) -> String {
            wait(&mut self.session, "the person is told", |session| {
                session
                    .notifications()
                    .feed()
                    .banners
                    .into_iter()
                    .find(|banner| banner.notification.title.contains("Probe"))
                    .map(|banner| banner.notification.body)
            })
        }
    }

    /// `command` as the app's store in `workspace` of `workspaces` answers it, for the device's
    /// own person.
    fn command_in(
        workspaces: &tilo_workspace_service::workspaces::Workspaces,
        workspace: &str,
        command: Command,
    ) -> Result<Reply, String> {
        tilo_rt::app()
            .block_on(workspaces.own_resource_command(
                &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                    ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                ),
                workspace,
                PROBE,
                command,
                Vec::new(),
            ))
            .expect("the runtime runs")
    }

    /// The notes of `workspace` the store keeps, by id.
    fn notes_in(
        workspaces: &tilo_workspace_service::workspaces::Workspaces,
        workspace: &str,
    ) -> Vec<String> {
        workspaces
            .stored_records(workspace)
            .expect("the device keeps the workspace")
            .into_iter()
            .filter(|(app, _)| app == PROBE)
            .map(|(_, id)| id)
            .collect()
    }

    /// What the note `id` of `workspace` holds; `None` while the workspace holds no such note.
    fn note_in(
        workspaces: &tilo_workspace_service::workspaces::Workspaces,
        workspace: &str,
        id: &DocumentId,
    ) -> Option<String> {
        let found = command_in(
            workspaces,
            workspace,
            Command::Get {
                kind: NOTE.to_owned(),
                id: id.as_str().to_owned(),
            },
        );
        if !matches!(found, Ok(Reply::Resource(Some(_)))) {
            return None;
        }
        match command_in(
            workspaces,
            workspace,
            Command::Content {
                kind: NOTE.to_owned(),
                id: id.as_str().to_owned(),
            },
        ) {
            Ok(Reply::Content(Some(content))) => Some(
                content
                    .get("body")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            ),
            other => panic!("the note's content reads: {other:?}"),
        }
    }

    /// The shell the person is at: the workspace in front, with a strip the app's window takes, and
    /// one behind it.
    fn two_workspaces() -> Layout {
        let mut home = Workspace::new(WorkspaceId::from_u128(1), "Home");
        home.strips = vec![Strip::new(StripId(1), "Main")];
        let mut tree = Layout {
            active: home.id(),
            workspaces: vec![home],
            ..Layout::default()
        };
        tree.active_strip
            .insert(WorkspaceId::from_u128(1), StripId(1));
        tree.set_active_group(StripId(1), 10);
        let mut away = Workspace::new(WorkspaceId::from_u128(2), "Away");
        away.strips = vec![Strip::new(StripId(3), "Later")];
        tree.workspaces.push(away);
        tree
    }

    /// Install [`PROBE`] in the home's own app store: a package whose entrypoint is the launcher's
    /// to start.
    fn install(home: &mut tilo_test_env::TestHome) {
        let store = home.data().join("tilo-apps");
        let payload = store.join("payload").join(PROBE);
        fs::create_dir_all(payload.join("bin")).expect("the package's directory");
        let manifest = payload.join("manifest.toml");
        fs::write(
            &manifest,
            format!(
                "[package]\n\
                 id = \"{PROBE}\"\n\
                 version = \"1.0.0\"\n\
                 kind = \"app\"\n\
                 name = \"Probe\"\n\
                 \n\
                 [publisher]\n\
                 identity = \"ed25519:{key}\"\n\
                 signature = \"\"\n\
                 \n\
                 [sandbox]\n\
                 namespaces = [\"user\"]\n\
                 seccomp = \"tilo-default\"\n\
                 landlock = \"strict\"\n\
                 \n\
                 [sandbox.net]\n\
                 mode = \"off\"\n\
                 \n\
                 [entrypoint]\n\
                 bin = \"bin/app\"\n\
                 type = \"gui\"\n\
                 \n\
                 [providers]\n\
                 schemes = [\"probe\"]\n",
                key = "11".repeat(32),
            ),
        )
        .expect("the package's manifest");
        fs::write(
            store.join("registry.toml"),
            format!(
                "[[entry]]\nid = \"{PROBE}\"\nversion = \"1.0.0\"\n\
                 payload_root = \"{payload}\"\nmanifest_path = \"{manifest}\"\n",
                payload = payload.display(),
                manifest = manifest.display(),
            ),
        )
        .expect("the app registry");
        home.env().set("TILO_APPS_DATA_DIR", &store);
    }

    /// The window's app the launcher runs: [`crate`]'s `tilo-window-probe`.
    fn window_app() -> PathBuf {
        tilo_test_env::sibling_binary("tilo-session", "tilo-window-probe")
    }

    /// The window's app the session started, once it says it listens on its window's route: what
    /// it is told about each save from then on, and the window it was started as.
    fn listening(
        session: &mut Session,
        apps: &std::os::unix::net::UnixListener,
    ) -> (std::os::unix::net::UnixStream, TabId) {
        use std::io::BufRead as _;
        apps.set_nonblocking(true).expect("the control socket");
        let (app, _) = wait(session, "the app connects", |_| apps.accept().ok());
        app.set_nonblocking(false)
            .expect("the app's control connection");
        app.set_read_timeout(Some(tilo_test_env::hang_bound()))
            .expect("the app's control connection");
        let mut said = String::new();
        std::io::BufReader::new(app.try_clone().expect("the app's control connection"))
            .read_line(&mut said)
            .expect("the app says it listens");
        let instance = said
            .trim()
            .strip_prefix("listening ")
            .and_then(|instance| instance.parse().ok())
            .unwrap_or_else(|| panic!("the app listens on its window's route: {said:?}"));
        (app, instance)
    }

    /// Run frames until `asked` answers.
    #[track_caller]
    fn wait<T>(
        session: &mut Session,
        what: &str,
        mut asked: impl FnMut(&Session) -> Option<T>,
    ) -> T {
        let deadline = std::time::Instant::now()
            .checked_add(tilo_test_env::hang_bound())
            .expect("a test deadline");
        loop {
            if let Some(answer) = asked(session) {
                return answer;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{what}: not reached in {:?}",
                tilo_test_env::hang_bound()
            );
            session.step(Duration::from_millis(1)).expect("a frame");
        }
    }

    /// How many starts the launcher wrote down.
    fn starts(started: &Path) -> usize {
        fs::read_to_string(started)
            .map(|written| written.lines().count())
            .unwrap_or_default()
    }

    /// How many starts the launcher wrote down the arguments of: it writes a start's pid before
    /// what it was handed, so a start is whole here a moment after [`starts`] sees it.
    fn started_with(arguments: &Path) -> usize {
        fs::read_to_string(arguments)
            .map(|written| written.lines().count())
            .unwrap_or_default()
    }

    /// What the last start the launcher recorded was handed for `flag` , while it recorded one that
    /// names `flag` : a start's pid reaches the record before what it was handed, so a caller that
    /// needs a start's arguments waits until they are there.
    fn handed(arguments: &Path, flag: &str) -> Option<String> {
        let recorded = fs::read_to_string(arguments).ok()?;
        let arguments: Vec<&str> = recorded.lines().next_back()?.split_whitespace().collect();
        let at = arguments.iter().position(|argument| *argument == flag)?;
        arguments
            .get(at.saturating_add(1))
            .map(|value| (*value).to_owned())
    }

    /// Every tab of the shell.
    fn tabs_of(session: &Session) -> Vec<TabId> {
        session.handle().read(|tree| {
            tree.workspaces
                .iter()
                .flat_map(|workspace| &workspace.strips)
                .flat_map(|strip| &strip.window_groups)
                .flat_map(|group| &group.tabs)
                .map(|tab| tab.id)
                .collect()
        })
    }

    /// What the tab `id` holds.
    fn tile_of(session: &Session, id: TabId) -> Option<TileContent> {
        session.handle().read(|tree| {
            tree.workspaces
                .iter()
                .flat_map(|workspace| &workspace.strips)
                .flat_map(|strip| &strip.window_groups)
                .flat_map(|group| &group.tabs)
                .find(|tab| tab.id == id)
                .map(|tab| tab.tile.clone())
        })
    }

    /// The workspace the tab `id` stands in.
    fn workspace_of(session: &Session, id: TabId) -> Option<WorkspaceId> {
        session.handle().read(|tree| {
            tree.workspaces
                .iter()
                .find(|workspace| {
                    workspace.strips.iter().any(|strip| {
                        strip
                            .window_groups
                            .iter()
                            .any(|group| group.tabs.iter().any(|tab| tab.id == id))
                    })
                })
                .map(tilo_desktop_model::Workspace::id)
        })
    }

    /// A window of `app` the compositor mapped.
    fn window(id: u64, app: &str) -> Window {
        Window {
            id,
            app_id: Some(app.into()),
            title: Some(app.into()),
            ..Window::default()
        }
    }

    /// A window the person moves to another workspace takes the record it shows along: the
    /// workspace it went to holds the record, under an id of its own there, with what the person
    /// wrote in it; the app runs there on it, its window takes the tab, and the workspace it left
    /// holds it no more.
    #[test]
    fn a_moved_window_takes_the_record_it_shows_to_the_workspace_it_moves_to() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.carry();
        let (_, arrived) = shell.arrived();
        assert_ne!(
            arrived, showing,
            "the record arrives under an id of the workspace it went to"
        );
        shell.land();
        assert_eq!(
            shell.note(&shell.to_id, &arrived).as_deref(),
            Some("first draft"),
            "the record is kept where it went, holding what the person wrote"
        );
        assert_eq!(
            shell.note(&shell.from, &showing),
            None,
            "the workspace it left holds it no more"
        );
        assert_eq!(
            workspace_of(&shell.session, shell.tab),
            Some(shell.to),
            "the tab is where the person put it"
        );
    }

    /// An app that opens no window where the person put its tab: the tab goes back where it was,
    /// still showing the window it had, the record goes back to the workspace it left, holding
    /// what it said, nothing of it stays where the tab went, and the person is told why.
    #[test]
    fn a_move_whose_app_opens_no_window_puts_the_tab_and_its_record_back() {
        // The move gives up on the window a moment from now, rather than after production's half
        // minute: what the person is told and what the tab does are the same, sooner.
        const GIVING_UP: Duration = Duration::from_millis(300);
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set(OPENING_ENV, GIVING_UP.as_millis().to_string());
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.carry();
        let _ = shell.arrived();
        // The app starts and runs, but never opens a window there.
        let said = shell.told();
        assert!(!said.trim().is_empty(), "and why: {said:?}");
        assert_eq!(
            workspace_of(&shell.session, shell.tab),
            Some(WorkspaceId::from_u128(1)),
            "the tab went back where it was"
        );
        assert_eq!(
            tile_of(&shell.session, shell.tab),
            Some(TileContent::Foreign {
                surface_id: 11,
                app_id: PROBE.into()
            }),
            "still showing the window it had"
        );
        let (workspaces, from) = (shell.device.workspaces().clone(), shell.from.clone());
        let back = wait(
            &mut shell.session,
            "the record is back where it was",
            |_| note_in(&workspaces, &from, &showing),
        );
        assert_eq!(back, "first draft", "saying what it said");
        let (workspaces, to) = (shell.device.workspaces().clone(), shell.to_id.clone());
        wait(
            &mut shell.session,
            "nothing of it stays where the tab went",
            |_| notes_in(&workspaces, &to).is_empty().then_some(()),
        );
    }

    /// What the person typed just before moving the window is in the record where it went: the
    /// move waits until the window's app saved what it shows, and nothing moves before.
    #[test]
    fn an_edit_made_just_before_a_move_arrives_where_the_window_went() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.carry_asking();
        for _ in 0..5 {
            shell
                .session
                .step(Duration::from_millis(1))
                .expect("a frame");
        }
        assert_eq!(
            shell.note(&shell.from, &showing).as_deref(),
            Some("first draft"),
            "nothing moves before the app saved"
        );
        shell.typed(&showing, ", and the last word");
        shell.saved();
        let (_, arrived) = shell.arrived();
        shell.land();
        assert_eq!(
            shell.note(&shell.to_id, &arrived).as_deref(),
            Some("first draft, and the last word"),
            "the record arrives with everything the person typed"
        );
        assert_eq!(shell.note(&shell.from, &showing), None);
    }

    /// A window whose app cannot save what it shows stays where it is with its record, and the
    /// person is told: moving it would leave what they typed last behind.
    #[test]
    fn a_move_whose_app_cannot_save_leaves_everything_where_it_was() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.carry_asking();
        shell.answer("failed");
        refused(&mut shell, &showing, "window-move-reason-unsaved");
    }

    /// A window whose app goes away while it saves (it crashed, or the person quit it) answers
    /// nothing, however long the move would wait: its connection closing ends the save, and the
    /// window stays where it is with its record, and the person is told.
    #[test]
    fn a_move_whose_app_goes_away_while_it_saves_leaves_everything_where_it_was() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.carry_asking();
        shell.answer("quit");
        refused(&mut shell, &showing, "window-move-reason-unsaved");
    }

    /// A move into a workspace where the person may not write the app's records is refused: the
    /// tab stays where it was with the window it had, the record stays in the workspace it is in,
    /// saying what it said, nothing of it is written where the tab was going, and the person is
    /// told.
    #[test]
    fn a_move_into_a_workspace_the_person_may_not_write_leaves_everything_where_it_was() {
        let _settled = tilo_ui_base::motion::testing::settled();
        // The workspace behind belongs to someone else, who let the person write none of its
        // records.
        let mut shell = Shell::new_elsewhere(Some(WorkspaceId::from_u128(2)));
        let showing = shell.showing("first draft");
        shell.grant(&shell.from.clone(), tilo_action_policy::Answer::Allow);
        shell.grant(&shell.to_id.clone(), tilo_action_policy::Answer::Deny);
        shell.carry();
        refused(&mut shell, &showing, "window-move-reason-record");
    }

    /// A move out of a workspace where the person may not remove the app's records is refused
    /// alike, though they may write them where the tab was going.
    #[test]
    fn a_move_out_of_a_workspace_the_person_may_not_remove_from_leaves_everything_where_it_was() {
        let _settled = tilo_ui_base::motion::testing::settled();
        // The workspace the window is in belongs to someone else: the person writes the note
        // there as one of its editors, and may not take it out.
        let mut shell = Shell::new_elsewhere(Some(WorkspaceId::from_u128(1)));
        shell.grant(&shell.from.clone(), tilo_action_policy::Answer::Allow);
        let showing = shell.showing("first draft");
        shell.grant(&shell.from.clone(), tilo_action_policy::Answer::Deny);
        shell.grant(&shell.to_id.clone(), tilo_action_policy::Answer::Allow);
        shell.carry();
        refused(&mut shell, &showing, "window-move-reason-record");
    }

    impl Shell {
        /// The person asks for a copy of the window in the workspace behind.
        fn copy(&self) {
            self.session
                .handle()
                .choose_window_menu(self.tab, &copy_to_workspace_id(self.to), None)
                .expect("the person copies the window");
        }

        /// The tab made in the workspace behind for the window's copy, once there is one.
        fn copy_tab(&mut self) -> TabId {
            let to = self.to;
            wait(
                &mut self.session,
                "a tab waits there for the copy",
                |session| {
                    tabs_of(session)
                        .into_iter()
                        .find(|tab| workspace_of(session, *tab) == Some(to))
                },
            )
        }

        /// The window the app opened in the destination takes the tab `tab` made there.
        fn land_in(&mut self, tab: TabId) {
            self.session
                .desktop()
                .with_policy(|policy| policy.map(window(12, PROBE)))
                .expect("the window maps");
            wait(
                &mut self.session,
                "the new window takes its tab",
                |session| {
                    matches!(
                        tile_of(session, tab),
                        Some(TileContent::Foreign { surface_id: 12, .. })
                    )
                    .then_some(())
                },
            );
        }

        /// The window is still where it was, as it was.
        #[track_caller]
        fn stays(&self) {
            assert_eq!(
                workspace_of(&self.session, self.tab),
                Some(WorkspaceId::from_u128(1)),
                "the window stays where it was"
            );
            assert_eq!(
                tile_of(&self.session, self.tab),
                Some(TileContent::Foreign {
                    surface_id: 11,
                    app_id: PROBE.into()
                }),
                "showing the window it had"
            );
        }

        /// Someone else owns the workspace behind, as this shell shows it: what goes there is
        /// theirs to see.
        fn share_away(&self) {
            let mut layout = self.session.handle().read(Clone::clone);
            if let Some(away) = layout
                .workspaces
                .iter_mut()
                .find(|held| held.id() == self.to)
            {
                away.policy.set_owner("bb".repeat(32));
            }
            self.session.handle().replace_tree(layout);
        }

        /// The sheet the person is shown about the window, once it is up.
        fn sheet(&mut self) -> crate::banners::Banner {
            wait(&mut self.session, "the person is asked", |session| {
                session
                    .notifications()
                    .feed()
                    .banners
                    .into_iter()
                    .find(|banner| banner.actions.iter().any(|(key, _)| key == STAY))
            })
        }
    }

    /// The keys a sheet offers, in its order.
    fn offered(sheet: &crate::banners::Banner) -> Vec<&str> {
        sheet.actions.iter().map(|(key, _)| key.as_str()).collect()
    }

    /// A copy of a window opens its app in the workspace behind on a copy of the record it shows,
    /// made once the app saved it, in a tab of its own; the window and its record stay where they
    /// were, and from then on each has its own edits.
    #[test]
    fn a_copied_window_opens_on_a_copy_there_and_the_window_stays() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.copy();
        let tab = shell.tab;
        wait(
            &mut shell.session,
            "the copy asks the app to save",
            |session| session.shared.moves.checkpoint_asked(tab).then_some(()),
        );
        shell.typed(&showing, ", saved");
        shell.saved();
        let (_, copied) = shell.arrived();
        assert_ne!(copied, showing, "the copy has an id of its own there");
        let opened = shell.copy_tab();
        assert_ne!(opened, shell.tab, "the copy opens in a tab of its own");
        shell.land_in(opened);
        shell.stays();
        assert_eq!(
            shell.note(&shell.to_id, &copied).as_deref(),
            Some("first draft, saved"),
            "the copy holds everything the window had saved"
        );
        shell.typed(&showing, " and more");
        assert_eq!(
            shell.note(&shell.from, &showing).as_deref(),
            Some("first draft, saved and more"),
            "the record stays where it was, and goes on"
        );
        assert_eq!(
            shell.note(&shell.to_id, &copied).as_deref(),
            Some("first draft, saved"),
            "the copy keeps its own edits"
        );
        assert!(
            shell.session.notifications().feed().banners.is_empty(),
            "nobody else is in either workspace, so nobody is asked"
        );
    }

    /// A copy whose app opens no window there takes nothing back from the window: the copy goes,
    /// the tab made for it goes, the window and its record stay, and the person is told why.
    #[test]
    fn a_copy_whose_app_opens_no_window_takes_the_copy_and_its_tab_back() {
        const GIVING_UP: Duration = Duration::from_millis(300);
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set(OPENING_ENV, GIVING_UP.as_millis().to_string());
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.copy();
        shell.saved();
        let _ = shell.arrived();
        let said = shell.told();
        assert!(
            said.contains(&t_args(
                "window-move-unopened-body",
                &[
                    ("workspace", "Home".into()),
                    ("reason", t("window-move-reason-no-window").into()),
                ],
            )),
            "and why: {said:?}"
        );
        shell.stays();
        let to = shell.to;
        wait(&mut shell.session, "the copy's tab goes", |session| {
            (!tabs_of(session)
                .into_iter()
                .any(|tab| workspace_of(session, tab) == Some(to)))
            .then_some(())
        });
        let (workspaces, to_id) = (shell.device.workspaces().clone(), shell.to_id.clone());
        wait(&mut shell.session, "the copy goes", |_| {
            notes_in(&workspaces, &to_id).is_empty().then_some(())
        });
        assert_eq!(
            shell.note(&shell.from, &showing).as_deref(),
            Some("first draft"),
            "the record stays where it was"
        );
    }

    /// A move into a workspace someone else is in asks first, on one sheet saying what goes, what
    /// stays and who sees it, and offers a move, a copy and a fresh window; a fresh window opens
    /// the app there on nothing of the window's, which stays as it is with its record.
    #[test]
    fn a_shared_move_offers_a_copy_and_a_fresh_window_and_a_fresh_window_keeps_everything() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        shell.share_away();
        shell
            .session
            .handle()
            .choose_window_menu(shell.tab, &move_to_workspace_id(shell.to), None)
            .expect("the person moves the window");
        let sheet = shell.sheet();
        assert_eq!(offered(&sheet), [CARRY, COPY, FRESH, STAY]);
        let body = &sheet.notification.body;
        for said in [
            t("window-move-ask-carries"),
            t("window-move-ask-copies"),
            t("window-move-ask-fresh"),
            t_args("window-move-ask-they-see", &[("workspace", "Away".into())]),
        ] {
            assert!(body.contains(&said), "the sheet says {said:?}: {body:?}");
        }
        assert_eq!(
            starts(&shell.started),
            1,
            "nothing starts before they answer"
        );
        shell
            .session
            .notifications()
            .invoke_action(sheet.notification.id, FRESH);
        let opened = shell.copy_tab();
        let (started, arguments) = (shell.started.clone(), shell.arguments.clone());
        wait(&mut shell.session, "the app starts there", |_| {
            (starts(&started) == 2 && handed(&arguments, "--workspace-id").is_some()).then_some(())
        });
        assert_eq!(
            handed(&shell.arguments, "--workspace-id").as_deref(),
            Some(shell.to_id.as_str())
        );
        assert_eq!(
            handed(&shell.arguments, "--open-uri"),
            None,
            "a fresh window opens on nothing of the window's"
        );
        shell.land_in(opened);
        shell.stays();
        assert_eq!(
            shell.note(&shell.from, &showing).as_deref(),
            Some("first draft")
        );
        assert!(
            shell.notes(&shell.to_id).is_empty(),
            "nothing of it went there"
        );
    }

    /// The person may only read the workspace behind, which someone else owns: a move there asks
    /// whether to ask its owner instead, and nothing more. Asking writes the note, as the app saved
    /// it, into that workspace's record of asks, leaves the window and the note where they are,
    /// and tells the person whom it waits for; taking it back there leaves it taken back.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one test's whole flow, from the move to taking the ask back"
    )]
    fn a_move_into_a_workspace_the_person_only_reads_asks_its_owner_and_the_ask_can_be_withdrawn() {
        use tilo_workspace_service::workspaces::record_offers::{
            APP, RecordOffers, WITHDRAWN, record,
        };
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new_elsewhere(Some(WorkspaceId::from_u128(2)));
        shell.grant(&shell.from.clone(), tilo_action_policy::Answer::Allow);
        let showing = shell.showing("first draft");
        // The person as this shell names them, a reader of the workspace behind.
        let person = shell.session.shared.person.clone();
        let mut layout = shell.session.handle().read(Clone::clone);
        if let Some(away) = layout
            .workspaces
            .iter_mut()
            .find(|held| held.id() == shell.to)
        {
            away.policy.set_owner(hex::encode(ANOTHER));
            away.policy.add_member(person, Role::Viewer);
        }
        shell.session.handle().replace_tree(layout);
        let (workspaces, to) = (shell.device.workspaces().clone(), shell.to_id.clone());
        let asks = || {
            let (workspaces, to) = (workspaces.clone(), to.clone());
            tilo_rt::app()
                .block_on(async move {
                    tilo_workspace_service::workspaces::person_workspace::read_on::<RecordOffers>(
                        &workspaces,
                        &to,
                        (APP, &record()),
                    )
                    .await
                })
                .expect("the runtime runs")
                .map(|asks| asks.offers)
                .unwrap_or_default()
        };

        shell
            .session
            .handle()
            .choose_window_menu(shell.tab, &move_to_workspace_id(shell.to), None)
            .expect("the person moves the window");
        let sheet = shell.sheet();
        assert_eq!(offered(&sheet), [ASK, STAY], "only asking and staying");
        let reader = t_args(
            "window-move-offer-reader",
            &[
                ("workspace", "Away".into()),
                ("owner", t("window-move-offer-the-owner").into()),
            ],
        );
        assert!(
            sheet.notification.body.contains(&reader),
            "the sheet says why: {:?}",
            sheet.notification.body
        );
        shell
            .session
            .notifications()
            .invoke_action(sheet.notification.id, ASK);
        let tab = shell.tab;
        wait(
            &mut shell.session,
            "the ask waits for the app to save",
            |session| session.shared.moves.checkpoint_asked(tab).then_some(()),
        );
        shell.typed(&showing, " and more");
        shell.saved();
        let sent = wait(&mut shell.session, "the person is told", |session| {
            session
                .notifications()
                .feed()
                .banners
                .into_iter()
                .find(|banner| banner.actions.iter().any(|(key, _)| key == WITHDRAW))
        });
        let held = asks();
        let (id, ask) = held
            .iter()
            .next()
            .expect("the ask is in the workspace behind");
        assert_eq!(
            (ask.record.0.as_str(), ask.keep, ask.state.0.as_str()),
            (showing.as_str(), false, "asked"),
            "a move of the note, waiting"
        );
        assert!(!ask.content.0.is_empty(), "with what the app saved");
        shell.stays();
        assert_eq!(
            shell.note(&shell.from, &showing).as_deref(),
            Some("first draft and more"),
            "the note stays where it was"
        );
        assert!(
            shell.notes(&shell.to_id).is_empty(),
            "nothing is written there"
        );
        assert_eq!(starts(&shell.started), 1, "no app starts there");

        let id = id.clone();
        shell
            .session
            .notifications()
            .invoke_action(sent.notification.id, WITHDRAW);
        // Taken back, and then taken out by the person's own device once it reads it so.
        wait(&mut shell.session, "the ask is taken back", |_| {
            asks()
                .get(&id)
                .is_none_or(|ask| ask.state.0 == WITHDRAWN)
                .then_some(())
        });
    }

    /// A second window on the same record blocks a move, which would take the record from under
    /// it, and not a copy: the person is asked even between their own workspaces, the move is not
    /// offered, and the copy they choose is made.
    #[test]
    fn a_second_window_on_the_record_blocks_the_move_but_not_the_copy() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        // A second window of the app in the same workspace shows the same note.
        let mut layout = shell.session.handle().read(Clone::clone);
        let second = 9_999;
        layout.workspaces[0].strips[0]
            .window_groups
            .push(tilo_desktop_model::WindowGroup {
                id: 9_998,
                active_tab: second,
                tabs: vec![tilo_desktop_model::Tab {
                    id: second,
                    title: "Probe".into(),
                    tile: TileContent::LocalApp {
                        app_id: PROBE.into(),
                        label: "Probe".into(),
                        note: String::new(),
                    },
                    app_title: None,
                    view: String::new(),
                    pinned: false,
                }],
                width: tilo_desktop_model::WindowWidth::Normal,
                maximized: false,
                focus_history: Vec::new(),
            });
        shell.session.handle().replace_tree(layout);
        shell
            .session
            .shared
            .notes
            .note(second, PROBE, &shell.from, showing.as_str());
        shell
            .session
            .handle()
            .choose_window_menu(shell.tab, &move_to_workspace_id(shell.to), None)
            .expect("the person moves the window");
        let sheet = shell.sheet();
        assert_eq!(offered(&sheet), [COPY, FRESH, STAY], "no move is offered");
        assert!(
            sheet.notification.body.contains(&t_args(
                "window-move-ask-blocked",
                &[("workspace", "Home".into())]
            )),
            "and why: {:?}",
            sheet.notification.body
        );
        shell
            .session
            .notifications()
            .invoke_action(sheet.notification.id, COPY);
        shell.saved();
        let (_, copied) = shell.arrived();
        let opened = shell.copy_tab();
        shell.land_in(opened);
        shell.stays();
        assert_eq!(
            shell.note(&shell.to_id, &copied).as_deref(),
            Some("first draft")
        );
        assert_eq!(
            shell.note(&shell.from, &showing).as_deref(),
            Some("first draft"),
            "the record stays for the window beside it"
        );
    }

    /// The move `shell` made of the window showing `showing` was not made, and the person was told
    /// `why` (a message key); nothing of it was done in either workspace.
    #[track_caller]
    fn refused(shell: &mut Shell, showing: &DocumentId, why: &str) {
        let said = shell.told();
        assert!(said.contains(&t(why)), "the person is told why: {said:?}");
        assert_eq!(
            starts(&shell.started),
            1,
            "no app starts where the tab was going"
        );
        assert_eq!(
            workspace_of(&shell.session, shell.tab),
            Some(WorkspaceId::from_u128(1)),
            "the tab is where it was"
        );
        assert_eq!(
            tile_of(&shell.session, shell.tab),
            Some(TileContent::Foreign {
                surface_id: 11,
                app_id: PROBE.into()
            }),
            "showing the window it had"
        );
        assert_eq!(
            shell.note(&shell.from, showing).as_deref(),
            Some("first draft"),
            "the record is where it was, saying what it said"
        );
        assert!(
            shell.notes(&shell.to_id).is_empty(),
            "nothing of it is written where the tab was going"
        );
    }

    /// A move of a record someone removed while its window was open, which the workspace keeps
    /// no more and so cannot move: the tab stays where it was with the window it had, nothing is
    /// written where the tab was going, and the person is told.
    #[test]
    fn a_move_of_a_record_removed_meanwhile_leaves_the_tab_where_it_was() {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut shell = Shell::new();
        let showing = shell.showing("first draft");
        let removed = shell.command(
            &shell.from,
            Command::Remove {
                kind: NOTE.to_owned(),
                id: showing.as_str().to_owned(),
                stamp: tilo_resource_store::Stamp {
                    verb: "write".to_owned(),
                    invocation: uuid::Uuid::new_v4().to_string(),
                    ..tilo_resource_store::Stamp::default()
                },
            },
        );
        assert!(
            matches!(removed, Ok(Reply::Written)),
            "someone removes the note: {removed:?}"
        );
        shell.carry();
        let said = shell.told();
        assert!(
            said.contains(&t("window-move-reason-record")),
            "the person is told the record could not be moved: {said:?}"
        );
        assert_eq!(
            starts(&shell.started),
            1,
            "no app starts where the tab was going"
        );
        assert_eq!(
            workspace_of(&shell.session, shell.tab),
            Some(WorkspaceId::from_u128(1)),
            "the tab is where it was"
        );
        assert_eq!(
            tile_of(&shell.session, shell.tab),
            Some(TileContent::Foreign {
                surface_id: 11,
                app_id: PROBE.into()
            }),
            "showing the window it had"
        );
        assert!(
            shell.notes(&shell.to_id).is_empty(),
            "nothing of it is written where the tab was going"
        );
    }
}
