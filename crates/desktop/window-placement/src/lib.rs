//! The desktop's window policy: a compositor's windows as tabs of the desktop's strips.
//! A compositor knows windows as toplevels; where they go, which has focus and which
//! the person closed is the desktop's answer. [`DesktopPolicy`] gives each window a
//! tab of the desktop's strips ([`TileContent::Foreign`], keyed by the window's id), so
//! windows open beside the focused one, group into tabs, and move between strips and
//! workspaces through the same model the browser desktop runs. After each layout pass the compositor
//! reads [`DesktopPolicy::layout`]: the windows to show and where, and those to hide.
//! Dialogs float over the window they belong to ([`floating`]), and across several
//! displays each display holds its own windows. Nothing here knows Wayland.
pub mod cards;
pub mod displays;
pub mod floating;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use tilo_desktop_model::apps::{app_ids_match, shows_a_view};
use tilo_desktop_model::commands::{copy_tab_to_workspace, move_tab_to_workspace};
use tilo_desktop_model::width::{WIDTH_MAX_PERMILLE, permille_for_px};
use tilo_desktop_model::{
    Display, GroupId, IdMinter, Layout, Tab, TabId, TileContent, WindowWidth, Workspace,
    WorkspaceId,
};
use tilo_session_core::desktop::navigation::{ChromeEffect, LayoutEffect, RouteIds, active_route};
use tilo_session_core::desktop::outcome::{Closed, Outcome};
use tilo_session_core::desktop::seed_tree;
use tilo_session_core::desktop::state::{DesktopHandle, DesktopPass, TileSource};
use tilo_ui_base::kurbo::Rect;
use tilo_ui_model::widget::TileHost;

/// The launch id a window's tab is opened under.
const LAUNCH_PREFIX: &str = "window:";

/// The launch id a crashed app's notice tab is opened under.
const CRASHED_PREFIX: &str = "crashed:";

/// The launch id a tab held for a window an app asked its session for is opened under: the session
/// planned that window and starts it in the tab when the shell asks back, the tab being what the
/// window is known by ([`DesktopPolicy::hold`]).
pub const HELD_PREFIX: &str = "held:";

/// The name of a launch whose place the shell holds for a window the session
/// starts itself.
fn held_name(app: &str) -> String {
    format!("{HELD_PREFIX}{app}")
}

/// What the policy learns about a window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// The window's identity, never reused while the compositor runs.
    pub id: u64,
    /// The app it belongs to, when the client named it.
    pub app_id: Option<String>,
    /// Its title, when the client set one.
    pub title: Option<String>,
    /// The window it is a dialog of, when the client named one.
    pub parent: Option<u64>,
    /// The smallest size the client accepts, when it set one.
    pub min_size: Option<(i32, i32)>,
    /// The largest size the client accepts, when it set one.
    pub max_size: Option<(i32, i32)>,
    /// The process that made the window, when the compositor knows it: what tells the workspace
    /// it was launched into ([`DesktopPolicy::reads_launch_workspaces`]).
    pub pid: Option<u32>,
    /// The tag the window's app keeper gave it, as the compositor trusts it: only from a connection
    /// the session handed over itself.
    pub tag: Option<String>,
    /// What the session made the window's connection for, when it made it for a spare window
    /// process: the window is the bound app's, and [`Self::tag`] names the instance it asks to
    /// stand in, which it takes only when the session holds that instance for that app.
    pub made_for: Option<MadeFor>,
}

/// What the session made a spare window process's connection for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MadeFor {
    /// Nothing yet: its windows are no app's, and get no place.
    Spare,
    /// The windows of `app` in `workspace`.
    App { app: String, workspace: String },
}

/// The apps whose windows the session names by the connection it made for them alone
/// ([`MadeFor`]): a place held for one of their windows is taken by no other window, whatever
/// it calls its app or whichever process made it.
pub type ByConnection = Rc<dyn Fn(&str) -> bool>;

/// A window an app keeper shows, by what names it across a restart of the desktop: the keeper's
/// process and the window's tag, unique within that keeper.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeptWindow {
    pub keeper: u32,
    pub tag: String,
}

impl KeptWindow {
    /// The kept window `window` is, when an app keeper shows it.
    #[must_use]
    pub fn of(window: &Window) -> Option<Self> {
        // A spare window process's tag names its instance, never a kept window.
        if window.made_for.is_some() {
            return None;
        }
        Some(Self {
            keeper: window.pid?,
            tag: window.tag.clone()?,
        })
    }
}

/// The workspace the process `pid` of `app` was launched into, by its id, as the session that
/// launched it knows.
pub type LaunchWorkspaces = Rc<dyn Fn(u32, &str) -> Option<String>>;

/// The tab the shell held for the launch the process `pid` belongs to, as the session that
/// launched it knows: a window of that process takes it whatever it calls its app.
pub type LaunchTabs = Rc<dyn Fn(u32) -> Option<TabId>>;

/// A window that mapped after the tab held for its launch had left the layout
/// ([`DesktopPolicy::take_missed_holds`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissedHold {
    /// The window.
    pub window: u64,
    /// The tab held for its launch, which its app names it by.
    pub held: TabId,
}

/// A window the desktop gave a place since the session last read them: what a launch learns a
/// window of its own arrived from, rather than from what the shell shows of its app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapped {
    /// The window the compositor mapped.
    pub window: u64,
    /// The process that made it, when the compositor knew one: how the launch it belongs to is
    /// found. `None` for a window of a connection the session made, which names its launch by
    /// [`Self::instance`].
    pub pid: Option<u32>,
    /// The instance the window took the held place of, for a window of a connection the session
    /// made for its app ([`MadeFor::App`]).
    pub instance: Option<TabId>,
}

/// Where the windows are as of the surface's last layout pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    /// Each window shown, front tab of its group on the shown strip, and the
    /// rect its content fills, in surface coordinates.
    pub shown: Vec<(u64, Rect)>,
    /// Every other window the desktop holds: a background tab, on a strip
    /// or workspace not shown, or a dialog of a window not shown.
    pub hidden: Vec<u64>,
    /// Each dialog shown, and the area it floats centred over: its
    /// parent's, or the display the person works on for one without.
    pub floating: Vec<(u64, Rect)>,
    /// The window covering the display the person works on, if one is: it
    /// fills that display's whole area, the bar's room included, and the
    /// bar steps aside while it does.
    pub fullscreen: Option<u64>,
    /// Each shown window of a strip spread over several displays, and the display it shows on, in
    /// surface coordinates: it is cut to that display and never drawn on its neighbour.
    pub clips: Vec<(u64, Rect)>,
}

/// Windows waiting for their tab, shared with the surface's tile source.
type Arriving = Rc<RefCell<BTreeMap<u64, Window>>>;

/// One launch the shell asks this session to make: the command naming the app,
/// and the tab the shell holds for the window it opens, when it made one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchAsk {
    /// The launch command, as the shell was asked for it. A window an app asked
    /// its session for is named by [`HELD_PREFIX`] and its app: the session
    /// starts the window it planned in the tab, whatever else the command names.
    pub app: String,
    /// The tab the window takes when it maps. It is the window's instance:
    /// what the app's own continuation reports are addressed by.
    pub tab: Option<TabId>,
    /// Whether the tab was made for a window of its own — beside one the app
    /// shows, or put back after it was closed: the launch opens a new window
    /// there, as the app's own ask for another window does, rather than coming
    /// forward in the one the app has. A launch in a place of its own opens the
    /// window the shell named and raises the app's window where it already shows
    /// one.
    pub beside: bool,
    /// The tab whose New Tab control was pressed, for a window that starts a related
    /// document. Restoring a closed tab or starting the app itself has no source.
    pub source: Option<TabId>,
}

/// The launches the desktop asked for and no window is behind: the session
/// starts each one ([`DesktopPolicy::take_launches`]).
type Launches = Rc<RefCell<Vec<LaunchAsk>>>;

/// What each window on this shell shows, as its app holds the record: the
/// record it is on and the kind of resource that record keeps.
pub trait WindowNotes {
    /// The record `tab`'s window shows and the kind of resource it keeps,
    /// when its app holds one.
    fn window_record(&self, tab: TabId) -> Option<(String, String)>;
}

/// The session's notes, shared with the surface this policy places windows on:
/// in place once the session that keeps them runs.
type Notes = Rc<RefCell<Option<Rc<dyn WindowNotes>>>>;

/// The item each window was opened on, by tab: a conversation a send landed in, a
/// record a search hit opened. It is not the tab's view, which is what a place
/// shows: a window is reopened on its item, and a place is not a window.
type Items = Rc<RefCell<BTreeMap<TabId, WindowItem>>>;

/// A page served by a device's engine lives only as long as the window. Other document
/// items are library records that the workspace layout can open again.
struct WindowItem {
    id: String,
    local: bool,
}

/// The app each notice tab is about, by tab: the launch its Reopen asks for
/// again. What the tile source draws in place of a window that is not
/// coming.
type Crashed = Rc<RefCell<BTreeMap<TabId, String>>>;

/// What each app that left an answer is told of it, by the app: that it did
/// not start, that it stopped working, or that the session closed it for
/// memory.
type Answers = Rc<RefCell<BTreeMap<String, Outcome>>>;

/// What the card in `tab` says, as the desktop keeps it beside the window it stands in.
fn ended(answer: &Outcome) -> tilo_session_core::desktop::state::EndedAnswer {
    tilo_session_core::desktop::state::EndedAnswer {
        what: answer.what.clone(),
        why: answer.why.clone(),
        said: answer.said.clone(),
        retry: answer.retry.clone(),
        details: answer.technical_details.clone(),
        badge: answer.badge.clone(),
        next_label: answer.next_label.clone(),
        next_link: answer.next_link.clone(),
    }
}

/// The name each app is known by, for the notice it leaves when it stops.
/// A launch id carries the app id alone, so its tab is named from here.
type Titles = Rc<RefCell<BTreeMap<String, String>>>;

/// What the session calls each app, shared with the surface's tile source:
/// the installed package's localised name, else the machine's desktop entry,
/// else the registry's. A shell told no names uses the ones every desktop
/// carries ([`tilo_desktop_search::names::app_name`]).
type AppNames = Rc<RefCell<Option<Rc<dyn Fn(&str) -> String>>>>;

/// A tab held for a window of an app that is on its way: the tab it takes
/// when it maps (`None` until the desktop makes it), whether it takes focus
/// there, the one window it is held for, when that is known (a kept app's
/// window after a restart of the desktop) rather than any next window of the
/// app, the item that window opens on, and the launch it is held for.
#[derive(Clone, Debug)]
struct HeldTab {
    tab: Option<TabId>,
    background: bool,
    window: Option<KeptWindow>,
    shows: String,
    launch: LaunchId,
}

/// One launch, told from every other this process started, the same app's included: what the
/// person's keys wait for while its window is on its way ([`DesktopPolicy::awaited_launch`]).
type LaunchId = u64;

impl HeldTab {
    /// A place held for a launch started now, with an id of its own.
    fn for_new_launch() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            tab: None,
            background: false,
            window: None,
            shows: String::new(),
            launch: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

/// The tabs held for each app's coming windows, oldest first: an app's next
/// window lands in the one its own open asked for.
type Held = Rc<RefCell<BTreeMap<String, Vec<HeldTab>>>>;

/// A tab the person carried to another workspace whose window an app this
/// device started fills: the session starts that app again where the person
/// put it, and the tab takes the window that comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CarriedTab {
    /// The tab the person carried.
    pub tab: TabId,
    /// The workspace they carried it to.
    pub to: WorkspaceId,
    /// They asked for a copy: the tab stays where it is, and the app opens there in a tab of its
    /// own ([`copy_tab_to_workspace`]).
    pub copy: bool,
}

/// The tabs the person carried to another workspace, waiting for the session.
type Carried = Rc<RefCell<Vec<CarriedTab>>>;

/// Where a window of an app that asked to open beside one of its own lands:
/// the tab it lands after, and whether it takes focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Beside {
    beside: RouteIds,
    background: bool,
}

/// The tile source behind the policy's surface: a window's tab is opened from the
/// window waiting under its launch id, and its tile is the arriving placeholder the
/// window's own buffer covers. Every other launch is the session's to start, so it
/// opens no tab here. A clone reads and writes the same windows.
#[derive(Clone)]
struct Windows {
    arriving: Arriving,
    launches: Launches,
    /// The app each notice tab is about, which Reopen asks for again.
    crashed: Crashed,
    /// What each of those apps is told of its not being here.
    answers: Answers,
    /// The name each app is known by, for its notice.
    titles: Titles,
    /// What the session calls the apps, for the name a tab opens with.
    names: AppNames,
    /// The tabs held for the apps' coming windows.
    held: Held,
    /// The tabs the person carried to another workspace, which only the
    /// session can move.
    carried: Carried,
    /// What each window shows, as its app reports it.
    notes: Notes,
    /// The item each window was opened on, by tab.
    items: Items,
}

impl Windows {
    /// `tab` no longer answers for an app that ended: its window came back, or is asked for again.
    /// What the app's answer said goes once no other tab says it.
    fn forget_crash(&self, tab: TabId) {
        let app = self.crashed.borrow_mut().remove(&tab);
        let Some(app) = app else {
            return;
        };
        let still_shown = self.crashed.borrow().values().any(|known| *known == app);
        if !still_shown {
            self.answers.borrow_mut().remove(&app);
            self.titles.borrow_mut().remove(&app);
        }
    }

    /// The app `tab` answers for, and what it says in place of the window: the app is gone but
    /// its tab stays until the person decides what to do, saying why with the name it had, and
    /// Reopen to try again. `None` for a tab that answers for nothing.
    fn answer_in(&self, tab: TabId) -> Option<(String, Outcome)> {
        let app = self.crashed.borrow().get(&tab).cloned()?;
        let title = self
            .titles
            .borrow()
            .get(&app)
            .cloned()
            .unwrap_or_else(|| app_name(&self.names, &app));
        let answer = self.answers.borrow().get(&app).cloned().unwrap_or_else(|| {
            Closed::default().outcome(&title, tilo_session_core::desktop::i18n::t("answer-reopen"))
        });
        Some((app, answer))
    }
}

impl TileSource for Windows {
    fn tile(&mut self, _: &Workspace, tab: &Tab) -> TileHost {
        // A window this device left open whose app did not come back says so
        // where the window would be, in the tab the person left it in: the
        // name they know it by, and why it is not here. Closing the tab is
        // the end of it.
        if let TileContent::LocalApp { note, .. } = &tab.tile
            && !note.is_empty()
        {
            return TileHost::new(tilo_ui_model::widget::TileContent::Notice {
                title: tab.title.clone(),
                detail: note.clone(),
            });
        }
        let Some((app, answer)) = self.answer_in(tab.id) else {
            return TileHost::new(tilo_ui_model::widget::TileContent::Arriving);
        };
        let launches = Rc::clone(&self.launches);
        let held = Rc::clone(&self.held);
        let reopened = app;
        let answered_tab = tab.id;
        TileHost::new(tilo_ui_model::widget::TileContent::App(Box::new(
            tilo_session_core::desktop::outcome::OutcomeCard::new(&answer, move || {
                // The answer keeps its tab: the window that comes takes it
                // when the app is back, so the launch names no other.
                ask_again(&held, &launches, &reopened, answered_tab);
            }),
        )))
    }

    fn launch(
        &mut self,
        workspace: &Workspace,
        id: TabId,
        app: &str,
        beside: Option<TabId>,
    ) -> Option<Tab> {
        // Remember whether the person asked for another tab *of this app* while the
        // source still stands. Even if it closes before launch, that remains their ask.
        let source_of = |app: &str| {
            beside.filter(|source| {
                workspace.tabs().any(|tab| {
                    tab.id == *source
                        && tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                            .is_some_and(|id| app_ids_match(&id, app))
                })
            })
        };
        if let Some(app) = app.strip_prefix(HELD_PREFIX) {
            // A window of the app is on its way and may take a while: its
            // tab holds the place it lands in from this frame, showing the
            // app's name, and the window fills it when it maps.
            //
            // A place of the app already standing in this workspace is where it lands instead: a
            // place made before the app was started waits for exactly this window, and a second
            // tab beside it would leave that place waiting for good.
            let waiting = self.waiting_place(workspace, app);
            let mut held = self.held.borrow_mut();
            // The session gave the place up before the desktop made it:
            // nothing comes to fill it.
            let record = held
                .entry(app.to_owned())
                .or_default()
                .iter_mut()
                .find(|record| record.tab.is_none())?;
            let tab = waiting.as_ref().map_or(id, |waiting| waiting.id);
            record.tab = Some(tab);
            let shows = record.shows.clone();
            drop(held);
            // The tab is the window's instance: the session starts the window it planned for it
            // now that the shell holds the place it takes.
            self.launches.borrow_mut().push(LaunchAsk {
                app: held_name(app),
                tab: Some(tab),
                beside: true,
                source: source_of(app),
            });
            // The item the window opens on is kept beside the tab, not in its view: a view is
            // what a place shows, and this tab is a window's.
            if !shows.is_empty() {
                self.items.borrow_mut().insert(
                    tab,
                    WindowItem {
                        id: shows,
                        local: false,
                    },
                );
            }
            if let Some(waiting) = waiting {
                return Some(waiting);
            }
            let tab = self.place(id, app);
            self.titles
                .borrow_mut()
                .entry(app.to_owned())
                .or_insert_with(|| tab.title.clone());
            return Some(tab);
        }
        if let Some(app) = app.strip_prefix(CRASHED_PREFIX) {
            self.crashed.borrow_mut().insert(id, app.to_owned());
            return Some(self.place(id, app));
        }
        if let Some(window_id) = app.strip_prefix(LAUNCH_PREFIX) {
            let window = self
                .arriving
                .borrow_mut()
                .remove(&window_id.parse().ok()?)?;
            let app_id = window.app_id.unwrap_or_default();
            Some(Tab {
                id,
                title: tab_title(&self.names, &app_id, window.title.as_deref()),
                tile: TileContent::Foreign {
                    app_id,
                    surface_id: window.id,
                },
                app_title: None,
                view: String::new(),
                pinned: false,
            })
        } else {
            // A Tilo package or one of the machine's apps: this session starts it, and its
            // window takes the tab the shell holds for it. The tab is what the window is known
            // by — an app's continuation reports are addressed by its id — so the launch names
            // it. A launch that opens a record or content of an app is a window of that app: its
            // tab is the app's, and the window takes it as every window of the app does.
            let asked = app;
            let app = launch_app(asked);
            // A place of the app standing in this workspace waits for the window this launch
            // starts: the window fills it where the person sees it, rather than a second tab
            // standing beside a place that would wait for good.
            let waiting = self.waiting_place(workspace, app);
            let tab = waiting.as_ref().map_or(id, |waiting| waiting.id);
            self.held
                .borrow_mut()
                .entry(app.to_owned())
                .or_default()
                .push(HeldTab {
                    tab: Some(tab),
                    ..HeldTab::for_new_launch()
                });
            self.launches.borrow_mut().push(LaunchAsk {
                app: asked.to_owned(),
                tab: Some(tab),
                beside: beside.is_some(),
                source: source_of(app),
            });
            if let Some(waiting) = waiting {
                return Some(waiting);
            }
            Some(self.place(id, app))
        }
    }

    /// The window was closed for good and the person asked for it back: the
    /// tab keeps its place for the next window of the app it holds, and the
    /// app is asked for a window of its own by the name its windows announce —
    /// the session's launch record knows which of this machine's apps that is.
    /// An app that still shows another window opens a new one there, rather
    /// than raising that one and leaving the restored tab empty.
    fn reopened(&mut self, _: &Workspace, tab: &Tab, launch: Option<&str>) {
        // A window an app's end took: the card that said so goes with the window coming back,
        // and the app is asked for it on what it showed, as the launch it came from asked.
        if let Some(launch) = launch {
            self.forget_crash(tab.id);
            ask_again(&self.held, &self.launches, launch, tab.id);
            return;
        }
        // The card a launch that never made a window left: no close holds the tab, and its button
        // asks for the app the card names in the same place.
        if let Some(asked) = self.crashed.borrow().get(&tab.id).cloned() {
            ask_again(&self.held, &self.launches, &asked, tab.id);
            return;
        }
        let TileContent::LocalApp { app_id, note, .. } = &tab.tile else {
            return;
        };
        if app_id.trim().is_empty() || !note.is_empty() || shows_a_view(tab) {
            return;
        }
        self.held
            .borrow_mut()
            .entry(app_id.clone())
            .or_default()
            .push(HeldTab {
                tab: Some(tab.id),
                ..HeldTab::for_new_launch()
            });
        self.launches.borrow_mut().push(LaunchAsk {
            app: app_id.clone(),
            tab: Some(tab.id),
            beside: true,
            source: None,
        });
    }

    fn window_resource(&self, tab: TabId) -> Option<(String, String)> {
        let notes = self.notes.borrow().clone()?;
        notes.window_record(tab)
    }

    fn carry(&self, tab: TabId, to: WorkspaceId) -> bool {
        self.carried.borrow_mut().push(CarriedTab {
            tab,
            to,
            copy: false,
        });
        true
    }

    fn copy(&self, tab: TabId, to: WorkspaceId) -> bool {
        self.carried.borrow_mut().push(CarriedTab {
            tab,
            to,
            copy: true,
        });
        true
    }
}

impl Windows {
    /// The tab of `app` in `workspace` that waits for the window a launch starts: a place made
    /// before the app was started, whose tile is the window's to fill. A place showing one of the
    /// app's things is the person's, never a window's, and one a launch already holds waits for
    /// that window.
    fn waiting_place(&self, workspace: &Workspace, app: &str) -> Option<Tab> {
        let held = self.held.borrow();
        // Another launch of the app holds a tab already: this one is a second window, and the
        // place is the first window's to wait in.
        if held.iter().any(|(asked, queue)| {
            app_ids_match(asked, app) && queue.iter().any(|held| held.tab.is_some())
        }) {
            return None;
        }
        // A window of the app shows here: a launch raises it, and the place keeps waiting for a
        // window of its own.
        let shown = workspace.tabs().any(|tab| {
            matches!(tab.tile, TileContent::Foreign { .. })
                && tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                    .is_some_and(|id| app_ids_match(&id, app))
        });
        if shown {
            return None;
        }
        let answered = self.crashed.borrow();
        let on_its_way = |tab: TabId| held.values().flatten().any(|held| held.tab == Some(tab));
        workspace
            .tabs()
            .find(|tab| {
                matches!(&tab.tile, TileContent::LocalApp { note, .. } if note.is_empty())
                    && !shows_a_view(tab)
                    && !answered.contains_key(&tab.id)
                    && !on_its_way(tab.id)
                    && tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                        .is_some_and(|id| app_ids_match(&id, app))
            })
            .cloned()
    }

    /// The tab an app's place holds while its window comes: named as the app,
    /// showing the app's own name until the window fills it.
    fn place(&self, id: TabId, app: &str) -> Tab {
        let title = self
            .titles
            .borrow()
            .get(app)
            .cloned()
            .unwrap_or_else(|| app_name(&self.names, app));
        Tab {
            id,
            title,
            tile: TileContent::AppPlaceholder {
                kind: tilo_desktop_model::AppKind::Other(app.to_owned()),
                label: app.to_owned(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }
    }
}

/// The desktop's answer to where windows go and which has focus.
pub struct DesktopPolicy {
    handle: DesktopHandle,
    /// The windows' tiles, which the desktop's pass launches through.
    tiles: Windows,
    /// The desktop's own pass over its tree, while the session runs it rather than a widget
    /// drawing the desktop ([`Self::step`]).
    pass: DesktopPass,
    arriving: Arriving,
    /// Launches the session has to start, oldest first.
    launches: Launches,
    /// The apps whose notice tabs are open, by tab.
    crashed: Crashed,
    /// What each of those apps is told of its not being here.
    answers: Answers,
    /// The name each app is known by, for its notice.
    titles: Titles,
    /// What the session calls the apps, for the name a tab opens with.
    names: AppNames,
    /// The tabs held for the apps' coming windows.
    held: Held,
    /// The held tabs whose launch the session set aside until the workspace it opens into arrives
    /// on this device: nothing is starting there, so no key waits for them.
    set_aside: BTreeSet<TabId>,
    /// The tabs the person carried to another workspace, waiting for the
    /// session.
    carried: Carried,
    /// What each window shows, as its app reports it.
    notes: Notes,
    /// The item each window was opened on, by tab.
    items: Items,
    /// The places the apps asked for, oldest first, by the app that asked:
    /// its next window lands at the one its open asked for.
    places: BTreeMap<String, Vec<Beside>>,
    /// Windows the desktop has given a tab, so a tab gone without
    /// [`Self::unmap`] is one the person closed.
    placed: BTreeSet<u64>,
    /// The windows given a place since the session last took them ([`Self::take_mapped`]): the one
    /// place a launch's window arriving is recorded.
    mapped: Vec<Mapped>,
    /// The dialogs, oldest first, each with the window it belongs to.
    floating: BTreeMap<u64, Option<u64>>,
    /// The displays, primary first, a mirror set as one.
    displays: Vec<Display>,
    /// The app-drawn cards floating over the shell, as the session placed
    /// them.
    cards: cards::Placements,
    /// The workspace each launched window belongs to, as the session that launched it knows:
    /// a window launched into a workspace that is not in front opens there, never in front.
    launched_into: Option<LaunchWorkspaces>,
    /// The tab held for each launched window's launch ([`Self::reads_launch_tabs`]).
    launch_tabs: Option<LaunchTabs>,
    /// The apps whose windows only a connection the session made names ([`ByConnection`]).
    by_connection: Option<ByConnection>,
    /// The window that took a tab of its own because the tab held for its launch was gone when
    /// it mapped, by that held tab: the window's app still names its window by the held tab
    /// ([`Self::tab_of_instance`]).
    stood_in: BTreeMap<TabId, u64>,
    /// The windows that missed the tab held for their launch since this was last taken
    /// ([`Self::take_missed_holds`]).
    missed: Vec<MissedHold>,
    /// The windows launched into a workspace not in front whose tab the shell has not made yet,
    /// each with where it goes ([`Self::carry_launched`]).
    to_carry: Vec<(u64, WorkspaceId)>,
    /// The windows app keepers show, by window: each is told the tab it stands in
    /// ([`Self::kept_placements`]).
    kept: BTreeMap<u64, KeptWindow>,
    /// Whether this session starts the windows a launch asks for ([`Self::set_starts_windows`]):
    /// without a launcher behind it, a held tab is the app's own and no window comes for it.
    starts_windows: bool,
}

impl DesktopPolicy {
    /// A policy over a desktop of `workspace`, the person's own which their devices found with
    /// their root, with one empty strip. What nobody named keeps no name: the person's list names
    /// each workspace it carries, and the shell names the rest in the language of whoever reads it.
    #[must_use]
    pub fn new(workspace: WorkspaceId, salt: u16) -> Self {
        let mut minter = IdMinter::new(salt);
        Self::with_tree(seed_tree(&mut minter, workspace, "", Vec::new()), salt)
    }

    /// A policy over a desktop with no workspace yet: what a session starts with, which shows the
    /// workspaces its device's daemon says it holds and none of its own making.
    #[must_use]
    pub fn empty(salt: u16) -> Self {
        Self::with_tree(Layout::default(), salt)
    }

    /// A policy over `tree`, the desktop as last kept, minting under `salt`:
    /// a kept tree carries no range of its own (it is not written to the
    /// file), so the device whose session builds the shell says which it is.
    #[must_use]
    pub fn with_tree(tree: Layout, salt: u16) -> Self {
        let mut tree = tree;
        tree.salt = salt;
        let arriving = Arriving::default();
        let launches = Launches::default();
        let crashed = Crashed::default();
        let answers = Answers::default();
        let titles = Titles::default();
        let names = AppNames::default();
        let held = Held::default();
        let carried = Carried::default();
        let notes = Notes::default();
        let items = Items::default();
        let windows = Windows {
            arriving: Rc::clone(&arriving),
            launches: Rc::clone(&launches),
            crashed: Rc::clone(&crashed),
            answers: Rc::clone(&answers),
            titles: Rc::clone(&titles),
            names: Rc::clone(&names),
            held: Rc::clone(&held),
            carried: Rc::clone(&carried),
            notes: Rc::clone(&notes),
            items: Rc::clone(&items),
        };
        let handle = DesktopHandle::new(tree, salt);
        Self {
            pass: DesktopPass::new(handle.clone()),
            tiles: windows,
            handle,
            arriving,
            launches,
            crashed,
            answers,
            titles,
            names,
            held,
            carried,
            notes,
            items,
            places: BTreeMap::new(),
            placed: BTreeSet::new(),
            mapped: Vec::new(),
            floating: BTreeMap::new(),
            set_aside: BTreeSet::new(),
            displays: Vec::new(),
            cards: cards::Placements::new(),
            launched_into: None,
            launch_tabs: None,
            by_connection: None,
            stood_in: BTreeMap::new(),
            missed: Vec::new(),
            to_carry: Vec::new(),
            kept: BTreeMap::new(),
            starts_windows: true,
        }
    }

    /// One pass of the desktop over its tree ([`DesktopPass::step`]): the verbs queued since the
    /// last, search, the activity the windows are served and the notifications, and the tree saved
    /// and shared. Whether anything the shell shows changed.
    pub fn step(&mut self) -> bool {
        let stepped = self.pass.step(&mut self.tiles);
        // A notice's tab is a window while it says what became of its app: the shell draws the
        // card where the window would have been, and the person acts on it there. Its answer
        // reaches the desktop after the pass made the tab, where the desktop's own state is not
        // borrowed.
        let notices: Vec<(TabId, Outcome)> = {
            let crashed = self.tiles.crashed.borrow();
            let answers = self.tiles.answers.borrow();
            crashed
                .iter()
                .filter(|(tab, _)| self.handle.ended_answer(**tab).is_none())
                .filter_map(|(tab, app)| answers.get(app).cloned().map(|answer| (*tab, answer)))
                .collect()
        };
        let mut answered = false;
        for (tab, answer) in notices {
            answered |= self.handle.set_ended_answer(tab, Some(ended(&answer)));
        }
        stepped || answered
    }

    /// Apply the verbs queued on the desktop since its last pass, and nothing else
    /// ([`DesktopPass::step`] runs the same first): the place the shell holds for a launch in the
    /// turn it served the person's press stands before this turn's frame.
    pub fn apply_queued(&mut self) {
        self.pass.apply_queued(&mut self.tiles);
    }

    /// The desktop's pass, to give it the history, the activity requests and the notifications it
    /// serves.
    pub fn pass_mut(&mut self) -> &mut DesktopPass {
        &mut self.pass
    }

    /// Tell the policy whether this session starts the windows a launch asks for. A session with no
    /// launcher behind it makes a held tab and nothing ever fills it, so the place it holds is the
    /// app's own and never a window the person's keys are for.
    pub fn set_starts_windows(&mut self, starts: bool) {
        self.starts_windows = starts;
    }

    /// The launches the person asked for that no window of theirs is behind,
    /// oldest first: the session starts each. A window that already arrived
    /// is not here ([`TileSource::launch`] takes it instead), and neither is
    /// a repeated notice tab.
    pub fn take_launches(&mut self) -> Vec<LaunchAsk> {
        std::mem::take(&mut *self.launches.borrow_mut())
    }

    /// Read what each window shows from `notes`, the session's: the shell asks
    /// it for the windows a person may share, and a window whose app reports
    /// no record shows none.
    pub fn reads_window_records(&mut self, notes: Rc<dyn WindowNotes>) {
        *self.notes.borrow_mut() = Some(notes);
    }

    /// Name apps with `names`, the session's: the installed package's
    /// localised name, else the machine's desktop entry, else the registry's.
    /// A tab opens with the name of its app, never with the app's id.
    pub fn reads_app_names(&mut self, names: Rc<dyn Fn(&str) -> String>) {
        *self.names.borrow_mut() = Some(names);
    }

    /// Tell which workspace a window's process was launched into with `workspaces`, the
    /// session's: an app an agent or a service opened in a workspace other than the one in front
    /// opens its window there.
    pub fn reads_launch_workspaces(&mut self, workspaces: LaunchWorkspaces) {
        self.launched_into = Some(workspaces);
    }

    /// Read the tab held for each window's launch from `tabs`, the session's: a window takes the
    /// tab its own launch waits in, also when it names its app otherwise than the launch did.
    pub fn reads_launch_tabs(&mut self, tabs: LaunchTabs) {
        self.launch_tabs = Some(tabs);
    }

    /// Read which apps' windows only a connection the session made names from `apps`, the
    /// session's: a place held for one of their windows waits for that connection's window.
    pub fn reads_by_connection(&mut self, apps: ByConnection) {
        self.by_connection = Some(apps);
    }

    /// Whether only a connection the session made names `app`'s windows.
    fn by_connection(&self, app: &str) -> bool {
        self.by_connection.as_ref().is_some_and(|by| by(app))
    }

    /// The workspace `window` was launched into, when it is not the one in front: where its tab
    /// goes instead of the front one's strip.
    fn launched_elsewhere(&self, window: &Window) -> Option<WorkspaceId> {
        let launched = match &window.made_for {
            Some(MadeFor::App { workspace, .. }) => workspace.clone(),
            Some(MadeFor::Spare) => return None,
            None => {
                let workspaces = self.launched_into.as_ref()?;
                workspaces(window.pid?, window.app_id.as_deref()?)?
            }
        };
        self.handle.read(|tree| {
            let front = tree.active_workspace()?.id().to_string();
            (front != launched)
                .then(|| {
                    tree.workspaces
                        .iter()
                        .find(|held| held.id().to_string() == launched)
                        .map(tilo_desktop_model::Workspace::id)
                })
                .flatten()
        })
    }

    /// Show that the app `asked` names stopped, in a tab of its own with its button
    /// asking for `asked` again: the window it had is gone, and this is what the person
    /// finds in its place. An app whose window `tab` the person closed ended as theirs,
    /// whatever its end: nothing comes back to say so, and the window stays closed.
    /// # Errors
    /// The desktop has no workspace or strip to open it in.
    pub fn stopped(
        &mut self,
        asked: &str,
        title: &str,
        closed: Closed,
        tab: Option<TabId>,
    ) -> Result<(), String> {
        if tab.is_some_and(|id| self.handle.read(|tree| tree.excluded_from_reopen(id))) {
            return Ok(());
        }
        let answer = closed.outcome(title, tilo_session_core::desktop::i18n::t("answer-reopen"));
        if let Some(tab) = tab {
            if self.card_where_it_was(tab, asked, title, answer.clone()) {
                return Ok(());
            }
            if self.handle.read(|tree| {
                tree.workspaces
                    .iter()
                    .any(|workspace| workspace.closed_tabs().closed_by_person(tab))
            }) {
                return Ok(());
            }
        }
        self.notice(asked, title, answer)
    }

    /// Make `tab`, the last window of the app `asked` names, the place that says what became of
    /// it: still on the desktop, or put back where it was when the window went away by itself
    /// (never a window the person closed). Its close stays remembered with `asked`, so the card's
    /// Reopen, the person's reopen of exactly this window, brings it back on what it showed.
    /// False when it is neither.
    fn answer_where_it_was(&self, tab: TabId, asked: &str, title: &str) -> bool {
        let mut tree = self.handle.read(Clone::clone);
        let placed = tree
            .workspaces
            .iter_mut()
            .any(|workspace| workspace.hold_ended(tab, asked));
        if !placed {
            return false;
        }
        // The tile a notice's own tab opens with (`Windows::place`), named by the app the window
        // announced where it announced one: the tab is that app's window, and the next start opens
        // it by the name the app is known by, not by the launch that was asked.
        let app =
            match tabs_mut(&mut tree)
                .find(|held| held.id == tab)
                .map(|held| &held.tile)
            {
                Some(
                    TileContent::Foreign { app_id, .. } | TileContent::LocalApp { app_id, .. },
                ) if !app_id.trim().is_empty() => app_id.clone(),
                _ => asked.to_owned(),
            };
        let place = Tab {
            id: tab,
            title: title.to_owned(),
            tile: TileContent::AppPlaceholder {
                kind: tilo_desktop_model::AppKind::Other(app.clone()),
                label: app,
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        };
        if let Some(held) = tabs_mut(&mut tree).find(|held| held.id == tab) {
            *held = place;
        }
        self.titles
            .borrow_mut()
            .insert(asked.to_owned(), title.to_owned());
        self.handle.replace_tree(tree);
        true
    }

    /// Say `answer` in `tab`, the place the window of the app `asked` names had: the tab keeps the
    /// window's place as the card that says so, and the window's close stays remembered, so the
    /// button the card offers asks for the app again there ([`Self::stopped`]). The app need not
    /// have ended: one still running from before an update holds the window's work where it stands.
    /// False when no window of this device stood in `tab`.
    pub fn card_where_it_was(
        &mut self,
        tab: TabId,
        asked: &str,
        title: &str,
        answer: Outcome,
    ) -> bool {
        if !self.answer_where_it_was(tab, asked, title) {
            return false;
        }
        self.failed_at(tab, asked, answer);
        true
    }

    /// Show that the app `asked` names could not open, in a tab of its own that says `answer`,
    /// with its button asking for `asked` again: the person asked for it with no tab held for its
    /// window, and this is where they find why nothing came.
    /// # Errors
    /// The desktop has no workspace or strip to open it in.
    pub fn not_opened(&mut self, asked: &str, title: &str, answer: Outcome) -> Result<(), String> {
        self.notice(asked, title, answer)
    }

    /// A tab of its own for `asked` that shows `answer`, its button asking for `asked` again.
    fn notice(&self, asked: &str, title: &str, answer: Outcome) -> Result<(), String> {
        self.titles
            .borrow_mut()
            .insert(asked.to_owned(), title.to_owned());
        self.answers.borrow_mut().insert(asked.to_owned(), answer);
        // The tab this opens is named by its launch id; the title it shows
        // and the launch its button asks for come from the maps the tile
        // source reads.
        let launch = ChromeEffect::OpenApp {
            app: format!("{CRASHED_PREFIX}{asked}"),
            beside: None,
            background: None,
            float: None,
        };
        self.handle.dispatch(launch)
    }

    /// What the person asked for in `tab` did not happen, and `answer` says what and
    /// why: the tab keeps its place, shows the answer instead of a window that is not
    /// coming, and trying again opens the window in that same tab. The tab may not be on
    /// the shell yet: the answer waits in the maps the tile source reads.
    pub fn failed_at(&mut self, tab: TabId, asked: &str, answer: Outcome) {
        self.crashed.borrow_mut().insert(tab, asked.to_owned());
        self.handle.set_ended_answer(tab, Some(ended(&answer)));
        self.answers.borrow_mut().insert(asked.to_owned(), answer);
        // The tab's content stood from the frame it was opened in: the
        // answer takes its place on the shell's next pass.
        self.handle.rebuild(tab);
    }

    /// Say `answer` in every tab that answers for `asked`, as a [`Self::failed_at`] left them.
    pub fn answer_again(&mut self, asked: &str, answer: Outcome) {
        self.answers.borrow_mut().insert(asked.to_owned(), answer);
        for tab in self.answering(asked) {
            self.handle.rebuild(tab);
        }
    }

    /// Close every tab that answers for `asked`: what it said is over, and nothing comes into it.
    pub fn close_answers(&mut self, asked: &str) {
        for tab in self.answering(asked) {
            let Some(route) = self.handle.read(|tree| route_of(tree, tab)) else {
                continue;
            };
            let _ = self.handle.dispatch(LayoutEffect::CloseTab {
                tab: route.tab.to_string(),
            });
        }
    }

    /// The tabs that answer for `asked`.
    fn answering(&self, asked: &str) -> Vec<TabId> {
        self.crashed
            .borrow()
            .iter()
            .filter(|(_, known)| known.as_str() == asked)
            .map(|(tab, _)| *tab)
            .collect()
    }

    /// What each tab on the desktop says in place of a window that did not come or went away,
    /// in tree order: the app's could-not-open or stopped-working answer, with its Reopen. Tabs
    /// whose window is there, or on its way, say nothing.
    #[must_use]
    pub fn said_in_tabs(&self) -> Vec<(TabId, Outcome)> {
        let tree = self.handle.read(Clone::clone);
        tabs(&tree)
            .filter_map(|tab| Some((tab.id, self.tiles.answer_in(tab.id)?.1)))
            .collect()
    }

    /// The name the person knows `asked` by, for the words its answer uses:
    /// what the shell showed in the app's tab, else the app's own id.
    #[must_use]
    pub fn name_of(&self, asked: &str) -> String {
        self.titles
            .borrow()
            .get(asked)
            .cloned()
            .unwrap_or_else(|| app_name(&self.names, asked))
    }

    /// The answer `app` left on the shell goes, `tab` having shown its window
    /// again.
    fn keep_answer_gone(&self, tab: TabId) {
        self.handle.set_ended_answer(tab, None);
        self.tiles.forget_crash(tab);
    }

    /// The host's side of the surface, for everything else it shows.
    #[must_use]
    pub fn handle(&self) -> &DesktopHandle {
        &self.handle
    }

    /// The logical width the strips lay out against; the host calls it on
    /// every resize.
    pub fn set_viewport_width(&self, width: f64) {
        self.handle.set_viewport_width(width);
    }

    /// The outputs the desktop spreads over, primary first: a mirror set is one display
    /// ([`displays::distinct`]), and with several each display holds its own windows.
    /// Whether anything changed.
    pub fn set_displays(&mut self, outputs: &[displays::Output]) -> bool {
        let displays = displays::distinct(outputs);
        let changed = self.displays != displays;
        let moved = self.handle.set_displays(&displays);
        self.displays = displays;
        changed || moved
    }

    /// The display the person works on: the focused one across several,
    /// else the primary. The partition answers both: focus falls back to
    /// the display the person made primary in Settings, else the first.
    fn working_display(&self) -> Option<&Display> {
        let focused = self.handle.focused_display();
        self.displays
            .iter()
            .find(|display| Some(display.id) == focused)
            .or_else(|| self.displays.first())
    }

    /// The displays in reading order, left to right: empty on one.
    #[must_use]
    pub fn displays(&self) -> Vec<u32> {
        self.handle.displays()
    }

    /// The display the window shows on, across several displays.
    #[must_use]
    pub fn display_of(&self, window: u64) -> Option<u32> {
        let group = self.handle.read(|tree| {
            tree.workspaces
                .iter()
                .flat_map(|workspace| &workspace.strips)
                .flat_map(|strip| &strip.window_groups)
                .find(|group| group.tabs.iter().any(|tab| foreign(tab) == Some(window)))
                .map(|group| group.id)
        })?;
        self.handle.display_of(group)
    }

    /// Place the cards the session authorises: where the floating layer puts
    /// each one is the session's to say, and this shell's to lay out.
    pub fn use_cards(&mut self, cards: cards::Placements) {
        self.cards = cards;
    }

    /// The cards, as the session places them.
    #[must_use]
    pub fn cards(&self) -> cards::Placements {
        self.cards.clone()
    }

    /// Whether `window` is a card an app draws, drawn or suspended.
    #[must_use]
    pub fn draws_card(&self, window: u64) -> bool {
        self.cards.draws(window)
    }

    /// Where the layer puts the card `window`, while it shows it.
    #[must_use]
    pub fn card_place(&self, window: u64) -> Option<Rect> {
        self.cards.card_of(window).map(|(_, at)| at)
    }

    /// The size the app asked for the card `window`.
    #[must_use]
    pub fn card_size(&self, window: u64) -> Option<(i32, i32)> {
        self.cards.size_of(window)
    }

    /// Whether `window` is a dialog: it floats over the window it belongs to, in a tab of no
    /// strip, and keeps the size it chose.
    #[must_use]
    pub fn floats(&self, window: u64) -> bool {
        self.floating.contains_key(&window)
    }

    /// The window the dialog `window` floats over: the one it belongs to, or the one the dialog it
    /// is a dialog of belongs to. `None` for a window that is no dialog, or one that belongs to no
    /// window the desktop holds.
    #[must_use]
    pub fn dialog_root(&self, window: u64) -> Option<u64> {
        let mut root = window;
        for _ in 0..=self.floating.len() {
            match self.floating.get(&root) {
                Some(Some(parent)) => root = *parent,
                Some(None) => return None,
                None => return (root != window).then_some(root),
            }
        }
        None
    }

    /// Whether `app` has a window shown on the shell now: the activity it
    /// runs draws there, and its floating card is suspended until it does
    /// not.
    #[must_use]
    pub fn shows(&self, app: &str) -> bool {
        let shown: BTreeSet<u64> = self
            .placement()
            .shown
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        self.handle.read(|tree| {
            tabs(tree)
                .filter(|tab| foreign(tab).is_some_and(|window| shown.contains(&window)))
                .filter_map(|tab| match &tab.tile {
                    TileContent::Foreign { app_id, .. } => {
                        Some(tilo_desktop_model::AppId::new(app_id))
                    }
                    _ => tilo_desktop_model::apps::canonical_app_id(&tab.tile),
                })
                .any(|shown| app_ids_match(&shown, app))
        })
    }

    /// Give `window` its place: a dialog ([`floating::floats`]) floats over the window it
    /// belongs to; any other gets a tab beside the focused window of the shown strip,
    /// where it takes focus. One whose app asked to open beside a tab of its own takes
    /// its place right after that tab instead.
    /// # Errors
    /// The desktop has no workspace or strip to open it in.
    pub fn map(&mut self, mut window: Window) -> Result<(), String> {
        // A window of a connection the session made for a spare window process is the app the
        // session bound that connection to, whatever it calls itself; one of a connection bound
        // to no app yet is no app's, and gets no place.
        match &window.made_for {
            Some(MadeFor::Spare) => return Ok(()),
            Some(MadeFor::App { app, .. }) => window.app_id = Some(app.clone()),
            None => {}
        }
        // A window carrying a card's token is the app's card: it floats where
        // the layer puts it and never takes a tab. One carrying a token this
        // session granted to nobody is no card and gets no place at all.
        if let Some(token) = cards::Placements::token_of(window.app_id.as_deref()) {
            if self.cards.draws_token(token) {
                self.cards.mapped(token, window.id);
                self.floating.insert(window.id, None);
            }
            return Ok(());
        }
        // A window naming the window it belongs to is a dialog of it, whatever its size; a
        // program's own top-level window takes a tab whatever size it keeps.
        if floating::floats(&window) {
            let parent = window.parent.filter(|parent| self.holds(*parent));
            self.floating.insert(window.id, parent);
            self.note_mapped(Mapped {
                window: window.id,
                pid: window.pid.filter(|_| window.made_for.is_none()),
                instance: None,
            });
            return Ok(());
        }
        let id = window.id;
        let mapped = Mapped {
            window: id,
            pid: window.pid.filter(|_| window.made_for.is_none()),
            instance: None,
        };
        if let Some(kept) = KeptWindow::of(&window) {
            self.kept.insert(id, kept);
        }
        let elsewhere = self.launched_elsewhere(&window);
        let launch_tab = window
            .pid
            .filter(|_| window.made_for.is_none())
            .and_then(|pid| self.launch_tabs.as_ref().and_then(|tabs| tabs(pid)));
        // A window of an app that asked for another one right after a tab of
        // its own takes the tab held for it there, from the moment it maps.
        if let Some(held) = self.take_held(&window)
            && self.bind_held(&window, &held)
        {
            self.note_mapped(Mapped {
                window: window.id,
                pid: mapped.pid,
                instance: window.made_for.is_some().then_some(held.tab).flatten(),
            });
            return Ok(());
        }
        let launch = format!("{LAUNCH_PREFIX}{id}");
        let beside = self
            .take_place(window.app_id.as_deref().unwrap_or_default())
            .map(|place| ChromeEffect::OpenApp {
                app: launch.clone(),
                beside: Some(place.beside.tab.to_string()),
                background: Some(place.background),
                float: None,
            });
        self.arriving.borrow_mut().insert(id, window);
        let placed = match beside {
            // The tab it was asked to open beside may be gone by now: it
            // lands as any launch does then.
            Some(verb) => self.handle.dispatch(verb).or_else(|_| {
                self.handle.dispatch(ChromeEffect::OpenApp {
                    app: launch,
                    beside: None,
                    background: None,
                    float: None,
                })
            }),
            None => self.handle.dispatch(ChromeEffect::OpenApp {
                app: launch,
                beside: None,
                background: None,
                float: None,
            }),
        };
        placed.inspect_err(|_| {
            self.arriving.borrow_mut().remove(&id);
        })?;
        // The tab held for this window's launch is gone from the layout: the window has a tab of
        // its own now, and its app, which names its window by the held tab, is answered for it.
        if let Some(held) = launch_tab
            && self.handle.read(|tree| route_of(tree, held).is_none())
        {
            self.stood_in.insert(held, id);
            self.missed.push(MissedHold { window: id, held });
        }
        self.note_mapped(mapped);
        // Launched into a workspace that is not in front (an agent's, a service's): its tab goes
        // there, so the workspace in front shows only its own windows and the other holds its own.
        if let Some(slot) = elsewhere {
            self.to_carry.push((id, slot));
            self.carry_launched();
        }
        Ok(())
    }

    /// Give the tab of each window at least the width its client asks for: a window is never
    /// cut off by a tab narrower than the smallest size it keeps, so a fixed-size window — a
    /// setup wizard's, or one kept through a restart — shows whole. The strip scrolls to reach
    /// it, as it already does for a window wider than a display. `windows` are the windows the
    /// compositor lists, with the smallest size each client accepts. Answers whether a width
    /// changed.
    pub fn honour_minimum_widths(
        &mut self,
        windows: impl Iterator<Item = (u64, Option<(i32, i32)>)>,
    ) -> bool {
        // What each group's tab has to be at least, by group: the widest smallest width among
        // the windows in it. Read without copying the desktop, which every layout pass asks.
        let wanted: Vec<(GroupId, f64, f64)> = self.handle.read(|tree| {
            let mut wanted: Vec<(GroupId, f64, f64)> = Vec::new();
            for (window, min) in windows {
                let Some(min_width) = min.map(|(width, _)| width).filter(|width| *width > 0) else {
                    continue;
                };
                let Some(group) = tab_of(tree, window)
                    .and_then(|tab| route_of(tree, tab))
                    .map(|ids| ids.group)
                else {
                    continue;
                };
                let display = if tree.is_partitioned() {
                    tree.outputs
                        .display_of(group)
                        .and_then(|id| self.displays.iter().find(|display| display.id == id))
                } else {
                    self.displays.first()
                };
                let Some(display) = display else {
                    continue;
                };
                // The width a group's share is resolved against: the display less the strip's
                // edge gutters, as the surface lays it out.
                let usable = (display.width - 2.0 * ui::widget::STRIP_EDGE_GUTTER_PX).max(1.0);
                let width = f64::from(min_width);
                match wanted.iter_mut().find(|(other, ..)| *other == group) {
                    Some((_, least, _)) if *least >= width => {}
                    Some((_, least, _)) => *least = width,
                    None => wanted.push((group, width, usable)),
                }
            }
            wanted
        });
        if wanted.is_empty() {
            return false;
        }
        let mut tree = self.handle.read(Clone::clone);
        let mut changed = false;
        for (group_id, wanted, usable) in wanted {
            let Some(group) = tree
                .workspaces
                .iter_mut()
                .flat_map(|workspace| &mut workspace.strips)
                .flat_map(|strip| &mut strip.window_groups)
                .find(|group| group.id == group_id)
            else {
                continue;
            };
            let current = group.width.resolve(usable);
            if current >= wanted {
                continue;
            }
            // Round the share up, never down: the tab is at least the width the client keeps,
            // or it is a pixel short and the window is cut again. A strip narrower than the
            // window (a phone's) gives every window the whole strip and no more, so a share it
            // no longer widens is left as it is rather than asked again every pass.
            let mut permille = permille_for_px(wanted, usable);
            let mut width = WindowWidth::Fraction(permille);
            let mut resolved = width.resolve(usable);
            while resolved < wanted && permille < WIDTH_MAX_PERMILLE {
                permille = permille.saturating_add(1);
                width = WindowWidth::Fraction(permille);
                let next = width.resolve(usable);
                if next <= resolved {
                    break;
                }
                resolved = next;
            }
            if resolved <= current {
                continue;
            }
            group.width = width;
            changed = true;
        }
        if changed {
            self.handle.replace_tree(tree);
        }
        changed
    }

    /// Write down that `window` got a place, once: the session reads these to tell each launch
    /// whose window appeared from whose never did ([`Self::take_mapped`]).
    fn note_mapped(&mut self, window: Mapped) {
        if self.mapped.contains(&window) {
            return;
        }
        self.mapped.push(window);
    }

    /// The windows given a place since this was last taken, oldest first: a launch reads whether
    /// its own window arrived from here, keyed by the process that made it.
    #[must_use]
    pub fn take_mapped(&mut self) -> Vec<Mapped> {
        std::mem::take(&mut self.mapped)
    }

    /// Move each window launched into a workspace that is not in front into that workspace, once
    /// the shell made its tab: what a host calls after it lays the shell out for a mapped window.
    pub fn carry_launched(&mut self) {
        let pending = std::mem::take(&mut self.to_carry);
        for (window, slot) in pending {
            let Some(tab) = self.tab_of(window) else {
                // Its tab comes with the shell's next layout.
                self.to_carry.push((window, slot));
                continue;
            };
            let _ = tilo_failure::ignored!(
                "a workspace removed since the launch leaves the window where it opened, in front",
                self.carry(tab, slot)
            );
        }
    }

    /// The tab of `app` a request from it answers to, with its group and its
    /// place in it: the focused tab when it shows `app`, else the app's
    /// first tab, in the workspace in front. Only `app`'s own tabs are
    /// candidates, so a request never anchors on another app's tab.
    #[must_use]
    pub fn anchor_for(&self, app: &str) -> Option<(TabId, GroupId, usize)> {
        self.handle.read(|tree| anchor_for(tree, app))
    }

    /// The tab of `app` whose window shows `item`: one window per item, so a second
    /// send into a conversation raises the window it stands in.
    #[must_use]
    pub fn tab_showing(&self, app: &str, item: &str) -> Option<TabId> {
        let items = self.items.borrow();
        self.app_tab(app, |tab| {
            items.get(&tab.id).is_some_and(|shown| shown.id == item)
        })
    }

    /// Remember the page an engine opened, including a new page it made on launch.
    /// A second open can raise the right window, and its id never enters the saved layout.
    pub fn set_device_item(&self, tab: TabId, item: String) {
        self.items.borrow_mut().entry(tab).or_insert(WindowItem {
            id: item,
            local: true,
        });
    }

    /// The engine's current item for an explicit new tab of this app. Saved desktop
    /// items never establish a live page, even when their ids name the same package.
    #[must_use]
    pub fn device_item(&self, app: &str, tab: TabId) -> Option<String> {
        let tab = self.app_tab(app, |held| held.id == tab)?;
        let items = self.items.borrow();
        let item = items.get(&tab)?;
        item.local.then(|| item.id.clone())
    }

    /// Take up the item each window was opened on, as the workspaces' layouts hold it: what
    /// another device wrote, and what a window this session opened already knows (its own comes
    /// first, and an item never changes).
    pub fn set_window_items(&self, items: impl IntoIterator<Item = (TabId, String)>) {
        let mut held = self.items.borrow_mut();
        for (tab, item) in items {
            held.entry(tab).or_insert(WindowItem {
                id: item,
                local: false,
            });
        }
    }

    /// The item each window can be reopened on from the workspace layout, by tab.
    #[must_use]
    pub fn window_items(&self) -> BTreeMap<TabId, String> {
        self.items
            .borrow()
            .iter()
            .filter(|(_, item)| !item.local)
            .map(|(tab, item)| (*tab, item.id.clone()))
            .collect()
    }

    /// The tab of `app` the window `instance` runs in, when the shell shows it:
    /// the tab a window is given is the window's instance ([`LaunchAsk::tab`]).
    #[must_use]
    pub fn tab_of_instance(&self, app: &str, instance: u64) -> Option<TabId> {
        self.app_tab(app, |tab| tab.id == instance).or_else(|| {
            let window = *self.stood_in.get(&instance)?;
            self.tab_of(window)
        })
    }

    /// The windows that mapped after the tab held for their launch was gone, since this was
    /// last taken: what the host says, since such a window lands in a tab its app does not know.
    #[must_use]
    pub fn take_missed_holds(&mut self) -> Vec<MissedHold> {
        std::mem::take(&mut self.missed)
    }

    /// The first tab of `app` on the shell that `pick` takes.
    fn app_tab(&self, app: &str, pick: impl Fn(&Tab) -> bool) -> Option<TabId> {
        self.handle.read(|tree| {
            tabs(tree)
                .find(|tab| {
                    pick(tab)
                        && tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                            .is_some_and(|id| app_ids_match(&id, app))
                })
                .map(|tab| tab.id)
        })
    }

    /// Where the window of `tab` shows its content, in the shell's own
    /// pixels, as of the surface's last layout: where a box a window drew
    /// stands on the shell.
    #[must_use]
    pub fn content_rect(&self, tab: TabId) -> Option<Rect> {
        self.handle
            .shown_tabs()
            .into_iter()
            .find_map(|(shown, rect)| (shown == tab).then_some(rect))
    }

    /// Close the tab of `app` a request from it answers to, as the app's own
    /// close asks: its window goes with it, and the tab comes back on a
    /// reopen.
    pub fn close_tab_of(&mut self, app: &str) -> bool {
        let Some(tab) = self.anchor_for(app).map(|(tab, ..)| tab) else {
            return false;
        };
        self.close_app_tab(app, tab)
    }

    /// Close the exact window that asked. Focus may already be on its sibling by the
    /// time the session handles a request, and a closed tab must never select a fallback.
    pub fn close_app_tab(&mut self, app: &str, tab: TabId) -> bool {
        if self.app_tab(app, |held| held.id == tab).is_none() {
            return false;
        }
        let Some(beside) = self.handle.read(|tree| route_of(tree, tab)) else {
            return false;
        };
        let command = LayoutEffect::CloseTab {
            tab: beside.tab.to_string(),
        };
        let closed = self.handle.dispatch(command).is_ok();
        if closed {
            self.items.borrow_mut().remove(&tab);
        }
        closed
    }

    /// Put `app`'s most recently closed tab in the shown workspace back where
    /// it was, as the app's reopen asks: an app reopens only its own windows.
    pub fn reopen_closed_of(&mut self, app: &str) -> bool {
        self.handle
            .dispatch(ChromeEffect::ReopenClosed {
                app: Some(app.to_owned()),
                window: None,
            })
            .is_ok()
    }

    /// Step the group in front on by one tab, as an app's own tab chord asks
    /// when its tab is the one in front: no app steps a group it is not
    /// showing in.
    pub fn cycle_tab(&mut self, app: &str, forward: bool) -> bool {
        let Some(anchor) = self.anchor_for(app).map(|(tab, ..)| tab) else {
            return false;
        };
        let target = self.handle.read(|tree| {
            let ids = active_route(tree)?;
            if ids.tab != anchor {
                return None;
            }
            let group = tree
                .workspaces
                .iter()
                .find(|workspace| workspace.id() == ids.workspace)?
                .strips
                .iter()
                .find(|strip| strip.id == ids.strip)?
                .window_groups
                .iter()
                .find(|group| group.id == ids.group)?;
            let count = isize::try_from(group.tabs.len()).ok()?;
            if count == 0 {
                return None;
            }
            let current = group
                .tabs
                .iter()
                .position(|tab| tab.id == group.active_tab)?;
            let step = if forward { 1 } else { -1 };
            let next = (isize::try_from(current).ok()?.saturating_add(step)).rem_euclid(count);
            Some(RouteIds {
                tab: group.tabs.get(usize::try_from(next).ok()?)?.id,
                ..ids
            })
        });
        let Some(target) = target else {
            return false;
        };
        let command = LayoutEffect::Focus {
            tab: target.tab.to_string(),
        };
        self.handle.dispatch(command).is_ok()
    }

    /// Hold a tab for the next window of `app`, in a window of its own, taking focus there unless
    /// `background`. It lands right after `anchor` (the tab [`Self::anchor_for`] finds when none is
    /// named), and — `floated` — stands over the shell beside it instead: the window a send landed
    /// in, which the shell gives the strip's room to so the card it draws at stands beside the window
    /// that sent rather than over it. The tab is noted as opened on `shows`, the item the window
    /// opens on (the conversation a send landed in), so every device's window of it opens there too.
    /// The session starts that window when the shell asks back for the
    /// tab ([`Self::take_launches`]). False when the desktop holds no tab of `app` to open beside.
    pub fn hold(
        &mut self,
        app: &str,
        anchor: Option<TabId>,
        (background, floated): (bool, bool),
        shows: Option<&str>,
    ) -> bool {
        let beside = if floated {
            None
        } else {
            let Some(tab) = anchor.or_else(|| self.anchor_for(app).map(|(tab, ..)| tab)) else {
                return false;
            };
            let Some(beside) = self.handle.read(|tree| route_of(tree, tab)) else {
                return false;
            };
            Some(beside.tab.to_string())
        };
        let command = ChromeEffect::OpenApp {
            app: held_name(app),
            beside,
            background: Some(background),
            float: floated.then_some(true),
        };
        self.hold_launch(app, command, background, shows.unwrap_or_default())
    }

    /// Hold a tab for the next window of `app` where a launch lands, taking focus unless
    /// `background`, noted as opened on `shows` as [`Self::hold`] notes it: a window that opens
    /// beside no tab of its app.
    pub fn hold_open(&mut self, app: &str, background: bool, shows: Option<&str>) -> bool {
        let command = ChromeEffect::OpenApp {
            app: held_name(app),
            beside: None,
            background: Some(background),
            float: None,
        };
        self.hold_launch(app, command, background, shows.unwrap_or_default())
    }

    /// Ask the shell for `command`'s window and keep the place it makes for
    /// `app`. The desktop makes the tab on its next pass: the place is asked
    /// for here, so one that never comes can be given up before then.
    fn hold_launch(&self, app: &str, command: ChromeEffect, background: bool, shows: &str) -> bool {
        // The place is held before the shell is asked: the shell makes the tab on a pass of its
        // own, and a launch asked from another thread — the person's open arrives on the session's
        // control thread — can have that pass happen before this returns. A launch the shell
        // carries out with no place held makes no tab, and no window ever comes for it.
        let held = HeldTab {
            background,
            shows: shows.to_owned(),
            ..HeldTab::for_new_launch()
        };
        self.held
            .borrow_mut()
            .entry(app.to_owned())
            .or_default()
            .push(held);
        if self.handle.dispatch(command).is_err() {
            // The shell took no launch: the place it would have made goes with it.
            let mut places = self.held.borrow_mut();
            if let Some(queue) = places.get_mut(app) {
                queue.pop();
                if queue.is_empty() {
                    places.remove(app);
                }
            }
            return false;
        }
        true
    }

    /// The launch behind the place held for `app`'s next window started
    /// nothing: the place it held goes, whether the desktop made it yet or
    /// not.
    pub fn release_held(&mut self, app: &str) {
        let Some(HeldTab { tab: Some(tab), .. }) = self.forget_held(app) else {
            return;
        };
        self.close_held(tab);
    }

    /// Let go of the place held for `app`'s next window, leaving the tab it
    /// was held for where it is: the launch it was held for started nothing,
    /// and a tab a person left a window in is theirs to close, not the
    /// launch's.
    pub fn give_up_held(&mut self, app: &str) {
        self.forget_held(app);
    }

    /// The launch the shell held `tab` for opens no window in it: the place
    /// held for the app's next window and the tab go.
    pub fn release_tab(&mut self, tab: TabId) {
        self.held.borrow_mut().retain(|_, queue| {
            queue.retain(|held| held.tab != Some(tab));
            !queue.is_empty()
        });
        self.close_held(tab);
    }

    /// Close `tab`, one the shell held for a window that never came.
    fn close_held(&self, tab: TabId) {
        let mut tree = self.handle.read(Clone::clone);
        if tree.close_tab(tab).is_some() {
            self.handle.replace_tree(tree);
            self.items.borrow_mut().remove(&tab);
        }
    }

    /// The place held for `app`'s next window, taken back without touching a
    /// tab: the desktop may not have made it yet.
    fn forget_held(&self, app: &str) -> Option<HeldTab> {
        let mut held = self.held.borrow_mut();
        let key = held
            .keys()
            .find(|asked| app_ids_match(app, asked))
            .cloned()?;
        let queue = held.get_mut(&key)?;
        let released = (!queue.is_empty()).then(|| queue.remove(0));
        if queue.is_empty() {
            held.remove(&key);
        }
        released
    }

    /// Hold `tab`, in the background, for `window` when it is known, else for the next window
    /// `app` opens: the window takes the tab the person left it in — its place, its width, the
    /// strip it was in — and does not take focus. False when `tab` is not on the shell any more.
    pub fn adopt(&mut self, app: &str, tab: TabId, window: Option<KeptWindow>) -> bool {
        self.hold_tab(app.to_owned(), tab, true, window)
    }

    /// Hold `tab` for the window a launch of `app` is on its way to:
    /// [`Self::adopt`], with the focus a launch the person asked for takes.
    fn hold_tab(
        &self,
        app: String,
        tab: TabId,
        background: bool,
        window: Option<KeptWindow>,
    ) -> bool {
        let Some(ids) = self.handle.read(|tree| route_of(tree, tab)) else {
            return false;
        };
        // A tab that shows one thing of the app is the person's place of that thing: a window of
        // the app is never bound into it, and the tab is not reused for one.
        if self.handle.read(|tree| {
            tabs(tree)
                .find(|found| found.id == ids.tab)
                .is_some_and(shows_a_view)
        }) {
            return false;
        }
        self.held
            .borrow_mut()
            .entry(app)
            .or_default()
            .push(HeldTab {
                tab: Some(tab),
                background,
                window,
                ..HeldTab::for_new_launch()
            });
        true
    }

    /// `tab` stands in for the app whose window did not come, saying why:
    /// what the person sees where the window would be, and closes when they
    /// are done with it. False when the tab is gone or holds no app.
    pub fn note_in_tab(&mut self, tab: TabId, note: &str) -> bool {
        self.handle.note_in_tab(tab, note)
    }

    /// The tabs the person carried to another workspace whose window an app
    /// this device started fills, oldest first: the session starts each app
    /// again where the person put it, and the tab takes the window that comes.
    pub fn take_carried(&self) -> Vec<CarriedTab> {
        std::mem::take(&mut *self.carried.borrow_mut())
    }

    /// Carry tab `tab` into the workspace at `to`, with a window of its own.
    /// # Errors
    /// The tab is not on the shell, it is already in that workspace, or there is no such
    /// workspace.
    pub fn carry(&mut self, tab: TabId, to: WorkspaceId) -> Result<(), String> {
        let mut tree = self.handle.read(Clone::clone);
        let mut mint = || Ok(self.handle.mint_id());
        move_tab_to_workspace(&mut tree, tab, to, &mut mint)?;
        self.handle.replace_tree(tree);
        Ok(())
    }

    /// A tab of its own in the workspace at `to` for the window of `tab`'s app that opens there,
    /// named as `tab` is, with `tab` left where it is: what a copy or a fresh window takes. The
    /// tab waits for the app's window ([`Self::adopt`]).
    /// # Errors
    /// The tab is not on the shell or shows no app, it is already in that workspace, or there is
    /// no such workspace.
    pub fn open_copy(&mut self, tab: TabId, to: WorkspaceId) -> Result<TabId, String> {
        let mut tree = self.handle.read(Clone::clone);
        let mut mint = || Ok(self.handle.mint_id());
        let copy = copy_tab_to_workspace(&mut tree, tab, to, &mut mint)?;
        self.handle.replace_tree(tree);
        Ok(copy)
    }

    /// Whether `tab` still waits for the window of a saved app: what the
    /// restore asks before it opens the next one.
    pub fn waits_for_window(&self, tab: TabId) -> bool {
        self.handle.read(|tree| {
            tabs(tree)
                .find(|found| found.id == tab)
                .is_some_and(|found| {
                    matches!(found.tile, TileContent::LocalApp { .. }) && !shows_a_view(found)
                })
        })
    }

    /// Whether `tab` still shows the place an app's launch held, no window
    /// having come to fill it: the launch ended in front of the person as a
    /// window that did not arrive.
    #[must_use]
    pub fn holds_a_place(&self, tab: TabId) -> bool {
        self.handle.read(|tree| {
            tabs(tree)
                .find(|found| found.id == tab)
                .is_some_and(|found| matches!(found.tile, TileContent::AppPlaceholder { .. }))
        })
    }

    /// The tab held for `window`: the one held for exactly that window first, else the
    /// oldest held for the next window of the app it announces that is not held for
    /// another one. Taken once, by the one window it was held for.
    fn take_held(&self, window: &Window) -> Option<HeldTab> {
        if let Some(MadeFor::App { app, .. }) = &window.made_for {
            return self.take_held_instance(app, window.tag.as_deref()?);
        }
        let mut held = self.held.borrow_mut();
        let exact = KeptWindow::of(window).and_then(|kept| {
            held.iter().find_map(|(key, queue)| {
                let index = queue.iter().position(|record| {
                    record.tab.is_some() && record.window.as_ref() == Some(&kept)
                })?;
                Some((key.clone(), index))
            })
        });
        // The tab held for the window's own launch, which the session knows by the process; the
        // app's name is the link only for a window whose launch it does not know.
        let launched = || {
            let tab = self.launch_tabs.as_ref()?(window.pid?)?;
            held.iter()
                .filter(|(key, _)| !self.by_connection(key))
                .find_map(|(key, queue)| {
                    let index = queue
                        .iter()
                        .position(|waiting| waiting.tab == Some(tab) && waiting.window.is_none())?;
                    Some((key.clone(), index))
                })
        };
        let app = window.app_id.as_deref().unwrap_or_default();
        let (key, index) = if let Some(found) = exact.or_else(launched) {
            found
        } else {
            // A place held for a window only a connection the session made names waits for that
            // window: no other one takes it by calling itself that app.
            let key = held
                .keys()
                .filter(|asked| !self.by_connection(asked))
                .find(|asked| app_ids_match(app, asked))
                .cloned()?;
            let index = held
                .get(&key)?
                .iter()
                .position(|record| record.tab.is_some() && record.window.is_none())?;
            (key, index)
        };
        let queue = held.get_mut(&key)?;
        let taken = queue.remove(index);
        if queue.is_empty() {
            held.remove(&key);
        }
        Some(taken)
    }

    /// The place held for the instance `tag` names of `app`, for a window of a connection the
    /// session made for that app: only when the session holds that very instance for that app.
    fn take_held_instance(&self, app: &str, tag: &str) -> Option<HeldTab> {
        let instance: TabId = tag.parse().ok()?;
        let mut held = self.held.borrow_mut();
        let (key, index) = held.iter().find_map(|(key, queue)| {
            if !app_ids_match(app, key) {
                return None;
            }
            let index = queue
                .iter()
                .position(|record| record.tab == Some(instance) && record.window.is_none())?;
            Some((key.clone(), index))
        })?;
        let queue = held.get_mut(&key)?;
        let taken = queue.remove(index);
        if queue.is_empty() {
            held.remove(&key);
        }
        Some(taken)
    }

    /// `window` takes the place of the tab held for it. False when the tab is
    /// gone (the person closed it while the window was on its way), and the
    /// window lands wherever a launch lands.
    fn bind_held(&self, window: &Window, held: &HeldTab) -> bool {
        let Some(held_tab) = held.tab else {
            return false;
        };
        let mut tree = self.handle.read(Clone::clone);
        let Some(ids) = route_of(&tree, held_tab) else {
            return false;
        };
        // The person's place of a view is not a window's: a hold left on it by mistake lets the
        // window land where a launch lands.
        if tabs(&tree)
            .find(|tab| tab.id == held_tab)
            .is_some_and(shows_a_view)
        {
            return false;
        }
        let app_id = window.app_id.clone().unwrap_or_default();
        let title = tab_title(&self.names, &app_id, window.title.as_deref());
        let Some(tab) = tabs_mut(&mut tree).find(|tab| tab.id == held_tab) else {
            return false;
        };
        tab.tile = TileContent::Foreign {
            app_id,
            surface_id: window.id,
        };
        tab.set_window_title(&title);
        if !held.background {
            if let Some(group) = tree
                .workspaces
                .iter_mut()
                .find(|workspace| workspace.id() == ids.workspace)
                .and_then(|workspace| {
                    workspace
                        .strips
                        .iter_mut()
                        .find(|strip| strip.id == ids.strip)
                })
                .and_then(|strip| {
                    strip
                        .window_groups
                        .iter_mut()
                        .find(|group| group.id == ids.group)
                })
            {
                group.activate_tab(held_tab);
            }
            tree.set_active_group(ids.strip, ids.group);
        }
        self.handle.replace_tree(tree);
        self.keep_answer_gone(held_tab);
        if !held.background {
            self.handle.focus_tab(held_tab);
        }
        true
    }

    /// The next window `app` maps lands right after `anchor` (`None`: the tab
    /// [`Self::anchor_for`] finds), in front unless `background`. Queued per app, oldest
    /// first, so a burst of opens keeps each window's place.
    pub fn place_next_beside(
        &mut self,
        app: &str,
        anchor: Option<TabId>,
        background: bool,
    ) -> bool {
        let Some(tab) = anchor.or_else(|| self.anchor_for(app).map(|(tab, ..)| tab)) else {
            return false;
        };
        let Some(beside) = self.handle.read(|tree| route_of(tree, tab)) else {
            return false;
        };
        self.places
            .entry(app.to_owned())
            .or_default()
            .push(Beside { beside, background });
        true
    }

    /// The place the app of an arriving window asked for, oldest first:
    /// taken once, by the window it was asked for.
    fn take_place(&mut self, app: &str) -> Option<Beside> {
        let key = self
            .places
            .keys()
            .find(|asked| app_ids_match(app, asked))?
            .clone();
        let mut asked = self.places.remove(&key)?;
        let place = (!asked.is_empty()).then(|| asked.remove(0));
        if !asked.is_empty() {
            self.places.insert(key, asked);
        }
        place
    }

    /// `window` went away: its tab closes, remembered as a window that went by
    /// itself (where its app says so if it stopped working), and focus goes
    /// back to the window the person had in front before it.
    pub fn unmap(&mut self, window: u64) {
        self.to_carry.retain(|(pending, _)| *pending != window);
        self.cards.gone(window);
        // Its dialogs float on, over the display.
        for parent in self.floating.values_mut() {
            if *parent == Some(window) {
                *parent = None;
            }
        }
        if self.floating.remove(&window).is_some() {
            return;
        }
        self.arriving.borrow_mut().remove(&window);
        self.placed.remove(&window);
        self.kept.remove(&window);
        self.stood_in.retain(|_, stood| *stood != window);
        let mut tree = self.handle.read(Clone::clone);
        let Some(tab) = tab_of(&tree, window) else {
            return;
        };
        if tree.window_went(tab).is_some() {
            self.handle.replace_tree(tree);
            self.items.borrow_mut().remove(&tab);
        }
    }

    /// A window's title changed. A window is named by what it shows: while its app names
    /// that, that name stands and the window's own title shows once it names nothing. A
    /// window's own title that is only its app's name under another spelling shows the
    /// app's name as this shell says it. The person's own name for the tab stands in front
    /// of both.
    pub fn retitle(&mut self, window: u64, title: &str) {
        let mut tree = self.handle.read(Clone::clone);
        let Some(tab) = tab_mut(&mut tree, window) else {
            return;
        };
        let app_id = match &tab.tile {
            TileContent::Foreign { app_id, .. } => app_id.clone(),
            _ => String::new(),
        };
        let name = self
            .handle
            .window_name(tab.id)
            .unwrap_or_else(|| tab_title(&self.names, &app_id, Some(title)));
        if tab.set_window_title(&name) {
            self.handle.replace_tree(tree);
        }
    }

    /// The app `window` says it belongs to changed. Its tab is that app's from here on,
    /// so the shell names the window by the program its client claims; an id the client
    /// clears leaves the tab as it is.
    pub fn set_app_id(&mut self, window: u64, app_id: &str) {
        if app_id.trim().is_empty() {
            return;
        }
        let mut tree = self.handle.read(Clone::clone);
        let Some(tab) = tab_mut(&mut tree, window) else {
            return;
        };
        if tab.set_window_app_id(app_id) {
            self.handle.replace_tree(tree);
        }
    }

    /// The tab in front of the focused group of the shown strip: the window the person works
    /// in, told apart from another window of the same app.
    #[must_use]
    pub fn focused_tab(&self) -> Option<u64> {
        self.handle.read(|tree| {
            tilo_session_core::desktop::navigation::active_route(tree).map(|route| route.tab)
        })
    }

    /// The window in front of the focused group of the shown strip, or
    /// its newest dialog: a window with a dialog open answers it first.
    #[must_use]
    pub fn focused(&self) -> Option<u64> {
        let mut window = self.handle.read(|tree| {
            let route = tilo_session_core::desktop::navigation::active_route(tree)?;
            window_of(tree, route.tab)
        })?;
        while let Some(dialog) = self.newest_dialog_of(window) {
            window = dialog;
        }
        Some(window)
    }

    /// The session set the launch held in `tab` aside (`true`) until the workspace it opens into
    /// arrives on this device, or took it up again (`false`): while it is set aside nothing starts
    /// there, so the person's keys do not wait for it.
    pub fn set_launch_aside(&mut self, tab: TabId, aside: bool) {
        if aside {
            self.set_aside.insert(tab);
        } else {
            self.set_aside.remove(&tab);
        }
    }

    /// Whether the place the person is at waits for the window a launch brings, none having come:
    /// the tab a launch holds is in front of them, or the shell is still making the tab of one they
    /// started in front of them. Their keys are for that window. A session that starts no windows
    /// holds no place for one, so nothing waits.
    #[must_use]
    pub fn awaits_launched_window(&self) -> bool {
        self.awaited_launch().is_some()
    }

    /// The launch the keys wait for ([`Self::awaits_launched_window`]): the one whose place is in
    /// front of the person, else the oldest whose place the desktop has not made yet. A launch
    /// keeps its id as its place is made, and another launch starting meanwhile doesn't take
    /// over from it: a newer launch's keys don't wait while an older one the keys gave up on
    /// still has no place, until the desktop makes the newer one's place (its next pass).
    #[must_use]
    pub fn awaited_launch(&self) -> Option<u64> {
        if !self.starts_windows {
            return None;
        }
        let active = self.handle.read(|tree| {
            let route = tilo_session_core::desktop::navigation::active_route(tree)?;
            Some((route.tab, window_of(tree, route.tab).is_some()))
        });
        if active.is_some_and(|(_, shows_window)| shows_window) {
            return None;
        }
        // A launch that failed in its tab brings no window: the tab says why instead, and the
        // keys typed there go on to whatever the person does next.
        let crashed = self.crashed.borrow();
        let held = self.held.borrow();
        let mut in_front = None;
        let mut oldest: Option<LaunchId> = None;
        for held in held.values().flatten().filter(|held| {
            !held.background
                && !held
                    .tab
                    .is_some_and(|tab| crashed.contains_key(&tab) || self.set_aside.contains(&tab))
                && match (held.tab, active) {
                    (Some(tab), Some((front, _))) => tab == front,
                    (Some(_), None) => false,
                    (None, _) => true,
                }
        }) {
            if held.tab.is_some() {
                in_front =
                    Some(in_front.map_or(held.launch, |front: LaunchId| front.min(held.launch)));
            } else {
                oldest = Some(oldest.map_or(held.launch, |oldest| oldest.min(held.launch)));
            }
        }
        in_front.or(oldest)
    }

    fn newest_dialog_of(&self, window: u64) -> Option<u64> {
        self.floating
            .iter()
            .rev()
            .find(|(_, parent)| **parent == Some(window))
            .map(|(dialog, _)| *dialog)
    }

    /// Whether the desktop holds `window`, as a tab or a dialog.
    fn holds(&self, window: u64) -> bool {
        self.floating.contains_key(&window)
            || self.arriving.borrow().contains_key(&window)
            || self.handle.read(|tree| tab_of(tree, window)).is_some()
    }

    /// Bring `window` forward and focus it, on the next update pass, as
    /// clicking it does; a dialog brings the window it belongs to. False
    /// when the desktop holds no such window.
    pub fn focus(&mut self, window: u64) -> bool {
        let mut window = window;
        while let Some(parent) = self.floating.get(&window) {
            match parent {
                Some(parent) => window = *parent,
                None => return true,
            }
        }
        self.handle
            .read(|tree| tab_of(tree, window))
            .is_some_and(|tab| self.handle.focus_tab(tab))
    }

    /// Fill the strip with `window`, or give it its width back: what a
    /// client asks for itself, and what the window menu asks of it. False
    /// when the desktop holds no such window (a dialog floats over one).
    pub fn set_maximized(&mut self, window: u64, maximized: bool) -> bool {
        if self.floating.contains_key(&window) {
            return false;
        }
        self.handle
            .read(|tree| tab_of(tree, window))
            .is_some_and(|tab| self.handle.maximize_tab(tab, maximized))
    }

    /// Cover the display with `window`, or give it back: what a client asks
    /// for itself, and what the window menu asks of it. False when the
    /// desktop holds no such window (a dialog floats over one).
    pub fn set_fullscreen(&mut self, window: u64, fullscreen: bool) -> bool {
        if self.floating.contains_key(&window) {
            return false;
        }
        self.handle
            .read(|tree| tab_of(tree, window))
            .is_some_and(|tab| self.handle.fullscreen_tab(tab, fullscreen))
    }

    /// `window` is waiting for the person: its tab says so until they
    /// look at it. False when the desktop holds no such window or it is
    /// the one in front.
    pub fn ask_attention(&mut self, window: u64) -> bool {
        self.handle
            .read(|tree| tab_of(tree, window))
            .is_some_and(|tab| self.handle.ask_attention(tab))
    }

    /// Whether `window` is waiting for the person.
    #[must_use]
    pub fn asks_attention(&self, window: u64) -> bool {
        self.handle
            .read(|tree| tab_of(tree, window))
            .is_some_and(|tab| self.handle.asks_attention(tab))
    }

    /// The tab the desktop gave `window`, once it mapped: the key a shell's well names it by
    /// (shell.md §8). A dialog has no tab; it floats over the window it belongs to.
    #[must_use]
    pub fn tab_of(&self, window: u64) -> Option<TabId> {
        self.handle.read(|tree| tab_of(tree, window))
    }

    /// The window drawing `tab`'s content, once it mapped: what the input sent to that window
    /// is read by, and so what a control the shell presses in it comes after.
    #[must_use]
    pub fn window_of_tab(&self, tab: TabId) -> Option<u64> {
        self.handle.read(|tree| window_of(tree, tab))
    }

    /// The tab each window an app keeper shows stands in: what its keeper is told, so the window
    /// takes that tab again after the desktop restarts in place. A tab keeps its id wherever it
    /// moves in its workspace, and the workspace's layout keeps it across restarts.
    #[must_use]
    pub fn kept_placements(&self) -> Vec<(KeptWindow, TabId)> {
        self.handle.read(|tree| {
            self.kept
                .iter()
                .filter_map(|(window, kept)| Some((kept.clone(), tab_of(tree, *window)?)))
                .collect()
        })
    }

    /// The tabs the shell has for apps on the workspace in front whose window is there or
    /// on its way, each with the id its app announces itself by: what a launch of an app
    /// that may already be running is decided against. A window that mapped is here, and
    /// so is the tab a launch holds until its window fills it, so a launch of an app that
    /// is starting raises the window it will have. A tab a saved window waits in, that
    /// nothing has asked for again, is not ([`Self::waiting_tab`] is what a launch starts
    /// into).
    #[must_use]
    pub fn app_tabs_in_front(&self) -> Vec<(TabId, String)> {
        let held = self.held.borrow();
        self.handle.read(|tree| {
            let Some(workspace) = tree.active_workspace() else {
                return Vec::new();
            };
            let answered = self.crashed.borrow();
            workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .flat_map(|group| &group.tabs)
                .filter(|tab| !answered.contains_key(&tab.id))
                .filter(|tab| comes(tab, &held))
                .filter_map(|tab| {
                    let app = tilo_desktop_model::apps::canonical_app_id(&tab.tile)?;
                    Some((tab.id, String::from(app)))
                })
                .collect()
        })
    }

    /// The tab a saved window of `app` waits in, nothing having asked for it again: what
    /// a launch of the app starts into, so the window the person left open takes its own
    /// tab instead of a second one beside it.
    #[must_use]
    pub fn waiting_tab(&self, app: &str) -> Option<TabId> {
        let held = self.held.borrow();
        self.handle.read(|tree| {
            let workspace = tree.active_workspace()?;
            let answered = self.crashed.borrow();
            workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .flat_map(|group| &group.tabs)
                .find(|tab| {
                    matches!(&tab.tile, TileContent::LocalApp { note, .. } if note.is_empty())
                        && !shows_a_view(tab)
                        && !answered.contains_key(&tab.id)
                        && !comes(tab, &held)
                        && tilo_desktop_model::apps::canonical_app_id(&tab.tile)
                            .is_some_and(|id| app_ids_match(&id, app))
                })
                .map(|tab| tab.id)
        })
    }

    /// Hold `tab`, the tab a saved window of an app waits in, for the window a
    /// launch asks for now: the window takes that exact tab, and with
    /// `background` it does so without taking focus, as the restore asks it.
    /// False when the tab is gone or holds no saved window.
    pub fn adopt_tab(&mut self, tab: TabId, background: bool) -> bool {
        let Some(app) = self.handle.read(|tree| {
            tabs(tree).find(|found| found.id == tab).and_then(|found| {
                tilo_desktop_model::apps::canonical_app_id(&found.tile).map(String::from)
            })
        }) else {
            return false;
        };
        self.hold_tab(app, tab, background, None)
    }

    /// Whether a launch holds the place of `tab`: a window was asked for it
    /// and has not come yet, so nothing else asks for the same window again.
    #[must_use]
    pub fn on_its_way(&self, tab: TabId) -> bool {
        let held = self.held.borrow();
        held.values().flatten().any(|held| held.tab == Some(tab))
    }

    /// The tab a launch of `app` holds whose window has not come yet: the place the window it
    /// started takes, when the tab its window was left in arrived after the launch.
    #[must_use]
    pub fn launch_tab_of(&self, app: &str) -> Option<TabId> {
        let held = self.held.borrow();
        held.iter()
            .filter(|(asked, _)| app_ids_match(asked, app))
            .find_map(|(_, queue)| queue.iter().find_map(|held| held.tab))
    }

    /// Whether a launch of `app` holds a place for a window that has not come, its tab made or
    /// not: one the shell has not made yet takes a while to show where the window lands.
    #[must_use]
    pub fn holds_launch_of(&self, app: &str) -> bool {
        let held = self.held.borrow();
        held.keys().any(|asked| app_ids_match(asked, app))
    }

    /// Bring the tab `tab` forward and focus it, on the next update pass: what
    /// a launch of an app whose window is there, or on its way in this tab,
    /// does instead of starting it again. False when the shell holds no such
    /// tab.
    pub fn focus_tab(&mut self, tab: TabId) -> bool {
        self.handle.focus_tab(tab)
    }

    /// Where the windows are as of the surface's last layout pass.
    #[must_use]
    pub fn placement(&self) -> Placement {
        // Each shown window, where it stands, and the display it is cut to across several.
        let placed: Vec<(u64, Rect, Option<Rect>)> = self.handle.read(|tree| {
            self.handle
                .shown_tabs()
                .into_iter()
                .filter_map(|(tab, rect)| {
                    let display = tree.is_partitioned().then(|| {
                        let group = tree
                            .workspaces
                            .iter()
                            .flat_map(|workspace| &workspace.strips)
                            .flat_map(|strip| &strip.window_groups)
                            .find(|group| group.tabs.iter().any(|t| t.id == tab))?
                            .id;
                        let id = tree.outputs.display_of(group)?;
                        tree.outputs.displays.iter().find(|d| d.id == id)
                    });
                    let clip = display
                        .flatten()
                        .map(tilo_session_core::desktop::display_rect);
                    Some((window_of(tree, tab)?, rect, clip))
                })
                .collect()
        });
        let shown: Vec<(u64, Rect)> = placed.iter().map(|(id, rect, _)| (*id, *rect)).collect();
        // Every window is cut to its tab, and to its own display when a strip is spread over
        // several: a window that ignores the size it was configured to — as a program drawing its
        // own frame does — is cut at its tab's edge rather than drawn over its neighbour.
        let clips: Vec<(u64, Rect)> = placed
            .iter()
            .map(|(id, rect, display)| {
                let clip = display.map_or(*rect, |display| rect.intersect(display));
                (*id, clip)
            })
            .collect();
        let mut hidden: Vec<u64> = self
            .handle
            .read(windows)
            .into_iter()
            .filter(|window| !shown.iter().any(|(id, _)| id == window))
            .collect();
        let display = self
            .working_display()
            .map_or(Rect::ZERO, tilo_session_core::desktop::display_rect);
        let mut floating = Vec::new();
        for &dialog in self.floating.keys() {
            // Up to the window the dialog (or the dialog it is a dialog of)
            // belongs to.
            let mut root = dialog;
            let mut depth = 0usize;
            while let Some(Some(parent)) = self.floating.get(&root) {
                root = *parent;
                depth = depth.saturating_add(1);
                if depth > self.floating.len() {
                    break;
                }
            }
            let area = if self.floating.contains_key(&root) {
                Some(display)
            } else {
                shown
                    .iter()
                    .find(|(id, _)| *id == root)
                    .map(|(_, rect)| *rect)
            };
            match area {
                Some(area) => floating.push((dialog, area)),
                None => hidden.push(dialog),
            }
        }
        Placement {
            fullscreen: self.covering_window(),
            shown,
            hidden,
            floating,
            clips,
        }
    }

    /// The windows the person can see: each shown window that stands at least partly on a display,
    /// and each dialog floating over one. A strip lays out every window group on it, so the ones
    /// scrolled past are shown windows that stand off every display; they are not in view. With
    /// no display known yet, every shown window is.
    #[must_use]
    pub fn in_view(&self) -> Vec<u64> {
        let placement = self.placement();
        let views: Vec<Rect> = self
            .displays
            .iter()
            .map(tilo_session_core::desktop::display_rect)
            .collect();
        placement
            .shown
            .into_iter()
            .chain(placement.floating)
            .filter(|(_, rect)| {
                views.is_empty()
                    || views.iter().any(|view| {
                        let on = view.intersect(*rect);
                        on.width() > 0.0 && on.height() > 0.0
                    })
            })
            .map(|(window, _)| window)
            .collect()
    }

    /// The window covering the display the person works on, if one is.
    #[must_use]
    pub fn covering_window(&self) -> Option<u64> {
        self.handle.read(covering_window)
    }

    /// The windows whose tabs the person closed since the last call: the
    /// compositor asks each to close. A window stays placed until it is
    /// unmapped, so one that refuses to close keeps its place in the
    /// compositor until it goes.
    pub fn take_closed(&mut self) -> Vec<u64> {
        let tree = self.handle.read(Clone::clone);
        let present: BTreeSet<u64> = windows(&tree).into_iter().collect();
        let closed: Vec<u64> = self.placed.difference(&present).copied().collect();
        for window in &closed {
            self.placed.remove(window);
        }
        self.placed.extend(present);
        // A notice tab the person closed keeps no app behind it, and the
        // name it showed goes with it.
        let open: BTreeSet<TabId> = tabs(&tree).map(|tab| tab.id).collect();
        // A close from the shell removes the tab before the compositor unmaps
        // its window. That unmap can no longer look up the page to forget it.
        self.items
            .borrow_mut()
            .retain(|tab, item| !item.local || open.contains(tab));
        self.held.borrow_mut().retain(|_, held| {
            held.retain(|candidate| candidate.tab.is_none_or(|tab| open.contains(&tab)));
            !held.is_empty()
        });
        let mut crashed = self.crashed.borrow_mut();
        let mut answers = self.answers.borrow_mut();
        let mut titles = self.titles.borrow_mut();
        crashed.retain(|tab, app| {
            let kept = open.contains(tab);
            if !kept {
                titles.remove(app);
            }
            kept
        });
        let shown: BTreeSet<String> = crashed.values().cloned().collect();
        answers.retain(|app, _| shown.contains(app));
        closed
    }
}

/// Every window the tree holds a tab of, in tree order.
fn windows(tree: &Layout) -> Vec<u64> {
    tabs(tree).filter_map(foreign).collect()
}

/// Ask for `app` again, its window taking `tab`: where the answer in the tab
/// stands, the place it holds is asked for once, so a second press does not
/// leave a place behind for a window nobody asked for.
fn ask_again(
    held: &RefCell<BTreeMap<String, Vec<HeldTab>>>,
    launches: &RefCell<Vec<LaunchAsk>>,
    app: &str,
    tab: TabId,
) {
    // The place is held under the app the launch opens a window of, as every launch's is: a
    // window a session-made connection brings is matched to it by that app and its tab.
    let mut held = held.borrow_mut();
    let queue = held.entry(launch_app(app).to_owned()).or_default();
    if !queue.iter().any(|record| record.tab == Some(tab)) {
        queue.push(HeldTab {
            tab: Some(tab),
            ..HeldTab::for_new_launch()
        });
    }
    drop(held);
    launches.borrow_mut().push(LaunchAsk {
        app: app.to_owned(),
        tab: Some(tab),
        beside: false,
        source: None,
    });
}

/// The app a launch string opens a window of: a launch that opens a record or content of an app
/// names that app first, and every other launch names the app itself.
fn launch_app(launch: &str) -> &str {
    if let Some((app, _)) = tilo_desktop_search::launched_record(launch)
        .or_else(|| tilo_session_core::desktop::session::launched_content(launch))
    {
        return app;
    }
    launch
}

/// What the app `app_id` is called to the person. Never the id: an app no
/// list names is written as words ([`tilo_desktop_search::names::app_name`]).
fn app_name(names: &AppNames, app_id: &str) -> String {
    let said = names.borrow().clone();
    said.map_or_else(
        || tilo_desktop_search::names::app_name(app_id),
        |name| name(app_id),
    )
}

/// What a tab showing a window of `app_id` is titled: the window's own
/// title, unless that is only the app's name under another spelling — the
/// toolkit labels a window with the app's unlocalised name — in which case
/// it is the app's name as this shell says it.
fn tab_title(names: &AppNames, app_id: &str, title: Option<&str>) -> String {
    match title.map(str::trim).filter(|title| !title.is_empty()) {
        Some(title) if !tilo_desktop_search::names::is_apps_own_name(app_id, title) => {
            title.to_owned()
        }
        _ => app_name(names, app_id),
    }
}

fn tabs(tree: &Layout) -> impl Iterator<Item = &Tab> {
    tree.workspaces
        .iter()
        .flat_map(|workspace| &workspace.strips)
        .flat_map(|strip| &strip.window_groups)
        .flat_map(|group| &group.tabs)
}

fn tabs_mut(tree: &mut Layout) -> impl Iterator<Item = &mut Tab> {
    tree.workspaces
        .iter_mut()
        .flat_map(|workspace| &mut workspace.strips)
        .flat_map(|strip| &mut strip.window_groups)
        .flat_map(|group| &mut group.tabs)
}

fn foreign(tab: &Tab) -> Option<u64> {
    match tab.tile {
        TileContent::Foreign { surface_id, .. } => Some(surface_id),
        _ => None,
    }
}

fn window_of(tree: &Layout, tab: TabId) -> Option<u64> {
    tabs(tree).find(|t| t.id == tab).and_then(foreign)
}

/// The window covering the display the person works on, if one is: the tab
/// in front of the group the shell took full screen there.
fn covering_window(tree: &Layout) -> Option<u64> {
    let group = tree.fullscreen_group()?;
    tree.workspaces
        .iter()
        .flat_map(|workspace| &workspace.strips)
        .flat_map(|strip| &strip.window_groups)
        .find(|candidate| candidate.id == group)
        .and_then(|group| window_of(tree, group.active_tab))
}

fn tab_of(tree: &Layout, window: u64) -> Option<TabId> {
    tabs(tree)
        .find(|tab| foreign(tab) == Some(window))
        .map(|tab| tab.id)
}

fn tab_mut(tree: &mut Layout, window: u64) -> Option<&mut Tab> {
    tree.workspaces
        .iter_mut()
        .flat_map(|workspace| &mut workspace.strips)
        .flat_map(|strip| &mut strip.window_groups)
        .flat_map(|group| &mut group.tabs)
        .find(|tab| foreign(tab) == Some(window))
}

/// Whether a window of `tab`'s app is showing in it, or a launch holds its
/// place until one comes: the tab a window of the app is, or is on its way
/// to.
fn comes(tab: &Tab, held: &BTreeMap<String, Vec<HeldTab>>) -> bool {
    matches!(tab.tile, TileContent::Foreign { .. })
        || held.values().flatten().any(|held| held.tab == Some(tab.id))
}

/// Where `tab` sits, for the command naming it.
fn route_of(tree: &Layout, tab: TabId) -> Option<RouteIds> {
    tree.workspaces.iter().find_map(|workspace| {
        workspace.strips.iter().find_map(|strip| {
            let group = strip
                .window_groups
                .iter()
                .find(|group| group.tabs.iter().any(|candidate| candidate.id == tab))?;
            Some(RouteIds {
                workspace: workspace.id(),
                strip: strip.id,
                group: group.id,
                tab,
            })
        })
    })
}

/// The tab of `app` a request from it answers to, with its group and place:
/// the focused tab when it shows `app`, else the app's first tab in the
/// workspace in front.
fn anchor_for(tree: &Layout, app: &str) -> Option<(TabId, GroupId, usize)> {
    let workspace = tree.active_workspace()?;
    let focused = tilo_session_core::desktop::navigation::active_route(tree).map(|ids| ids.tab);
    let tabs: Vec<(TabId, GroupId, usize)> = workspace
        .strips
        .iter()
        .flat_map(|strip| &strip.window_groups)
        .flat_map(|group| {
            group
                .tabs
                .iter()
                .enumerate()
                .map(move |(index, tab)| (tab, group.id, index))
        })
        .filter_map(|(tab, group, index)| {
            if shows_a_view(tab) {
                return None;
            }
            let id = tilo_desktop_model::apps::canonical_app_id(&tab.tile)?;
            app_ids_match(&id, app).then_some((tab.id, group, index))
        })
        .collect();
    tabs.iter()
        .copied()
        .find(|(tab, ..)| Some(*tab) == focused)
        .or_else(|| tabs.first().copied())
}
