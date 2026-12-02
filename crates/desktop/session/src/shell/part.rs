//! A part of a tilolang shell, covering one output, drawn under the windows.
//!
//! A shell package's views run in a tilolang instance (`tilolang_tilo::instance`), exactly as
//! an app's do, and draw through the same app window half (`tilo_app_window::AppWindow`, here as
//! a [`AppWindow::part`]: the view as it is, no window shell). The toolkit lays that widget tree
//! out and the CPU rasterizes it, as [`WidgetSurface`] does for every widget tree the session
//! shows; the compositor gets the buffer as a layer. Nothing here renders on its own.
//!
//! What the views read of the session comes in as the person's layout, whose origin is the
//! session (`type Layout (origin: session.layout)`), which [`SessionOrigin`] writes,
//! and as the readings of the device's resources (`device.overlays`). The views call the
//! session's actions as an app's (`use so.tilo.session as session`, then `session.overview()`),
//! each an invocation on its API ([`PlaceInvoker`]). A shell view never reaches the session
//! another way.
//!
//! The part works only when something changed: a press, a reading of the session's that moved,
//! or an API answer. Otherwise a frame asks nothing of the instance, and the toolkit draws
//! nothing.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use serde_json::Value as Json;
use tilo_actions::ActionAddress;
use tilo_session_core::surface::{CursorIcon, KeyClaim, SurfaceKey};
use tilo_session_core::surface::{ShellSurface, SurfaceIme, SurfaceLayer, SurfaceTextInput};

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::local::pair;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode};
use tilolang_tilo::origin::{Origin, OriginCx, Polled};
use tilolang_tilo::platform::platform_packages;
use tilolang_tilo::resources::{ResourceStore, Watch};
use tilolang_tilo::runtime::Delivery;
use tilolang_tilo::tilolang::Compiled;

use crate::platform::session_platform::{Loads, OnSession};
use crate::platform::surfaces::{Placement, WidgetSurface};

/// What a shell reads of the session and the names the session publishes it by: every host's,
/// so the shell's views and the session use the same names.
pub use tilo_session_core::shell::{
    Ask, CHROME_RESOURCE, LAYOUT_RESOURCE, LayoutPersonReading, LayoutPlaceReading,
    LayoutQueryReading, LayoutReading, LayoutRecentReading, LayoutRefReading, LayoutRowReading,
    LayoutStripReading, LayoutWorkspaceReading, ORIGIN, OVERLAYS, SHELL_APP, SHELL_RECORD,
};

mod settings;
mod surface;

use tilolang_tilo::shell::LayoutWriter;

/// An answer the shell handed the session: the workspace the record is in, the record's own
/// action, and its arguments by name ([`SessionLink::take_answers`]).
type Answer = (String, ActionAddress, serde_json::Map<String, Json>);
/// The shell's package, as every host compiles it.
pub use tilolang_tilo::shell::{
    catalogues as shell_catalogues, compile as compile_shell, sources as shell_sources,
};

/// The package id of the session's description.
pub const SESSION_APP: &str = tilolang_tilo::platform::SESSION_APP;

/// The session's package: its resources' types and actions, which the shell's views call as
/// any package's (`session.show_surface(surface: "launcher")`).
///
/// # Errors
/// The description does not read.
pub fn session_package() -> Result<tilolang_tilo::tilolang::PackageMeta, String> {
    tilolang_tilo::platform::session_package()
}

/// The resource each of the session's loose actions is published on, by the action's id.
fn session_addresses() -> BTreeMap<String, String> {
    tilolang_tilo::platform::session_addresses().unwrap_or_else(|error| {
        tracing::error!(%error, "the session's description gives no addresses");
        BTreeMap::new()
    })
}

/// The session's loose actions as its description declares them, by id.
fn session_verbs() -> BTreeMap<String, ui::tilo_actions::surface::VerbSurface> {
    tilolang_tilo::platform::session_verbs().unwrap_or_else(|error| {
        tracing::error!(%error, "the session's description does not read");
        BTreeMap::new()
    })
}

/// The shell's whole screen: the `shell_view` view over the person's layout (the package's
/// `layout` root), which stands the shell's bar, dock and surfaces around the places as the
/// preset the person picked lays them out. Each place an app's window shows in is a well, and
/// the window stands where that well does.
#[must_use]
pub fn screen_layer() -> RootView {
    RootView {
        root: Some("layout".to_owned()),
        view: Some("shell_view".to_owned()),
    }
}

/// What a screen reader calls the shell's surface, and the role it reads as: the name the view it
/// fills declares (`screen "Desktop shell"`), or the shell's own when the view names none. The view
/// fills the whole display, so its surface reads as a screen, never as a window's frame.
fn shell_surface(packages: &[Compiled], app: &str) -> (String, ui::accesskit::Role) {
    let view = packages
        .iter()
        .rev()
        .find(|package| package.meta.app == app)
        .and_then(|package| {
            package
                .meta
                .views
                .iter()
                .find(|view| view.name == "shell_view")
        });
    let name = view
        .and_then(|view| view.surface_name())
        .map_or_else(|| "Desktop shell".to_owned(), str::to_owned);
    let role = if view.is_some_and(tilolang_tilo::tilolang::meta::ViewMeta::is_screen) {
        tilo_ui_base::accesskit_bridge::SCREEN_ROLE
    } else {
        ui::accesskit::Role::Window
    };
    (name, role)
}

/// The shell package, as the session runs it: the installed `so.tilo.shell` when the person's
/// app store holds one, and this build's copy (`compile_shell`) when it does not
/// (shell.md §6, "Where styles come from").
///
/// An installed shell is read the way every tilolang app is ([`seeded_apps`]'s path): its
/// payload from the store row, its module and the modules it uses, each of them compiled by
/// `tilolang build`. The store is the session's own (`$TILO_APPS_DATA_DIR`, else the person's
/// `$XDG_DATA_HOME/tilo-apps`), so a development session installs it as it installs the apps.
///
/// # Errors
/// The installed shell's payload does not read. A store that holds no shell is not an error:
/// the fallback answers.
pub fn installed_shell() -> Result<Option<Vec<Compiled>>, String> {
    let Ok(catalog) = package_store::Catalog::from_env() else {
        return Ok(None);
    };
    let found =
        app_catalogue::apps::read_one(&catalog, SHELL_APP).map_err(|error| error.to_string())?;
    let Some(app) = found else {
        return Ok(None);
    };
    let bundle = tilolang_tilo::bundle::Bundle::read(&app.payload_root)
        .map_err(|error| format!("{SHELL_APP}: {error}"))?;
    tilolang_tilo::shell::installed(&bundle).map(Some)
}

/// How often the instance and its window may answer each other in one frame before the frame
/// is drawn as it is: a press, the action it ran, the change it committed, the effect settled.
const EXCHANGES: usize = 8;

/// How long the turn answering a press may take before it says where it went: past it, the
/// person sees the press wait.
const SLOW_PRESS_TURN: std::time::Duration = std::time::Duration::from_millis(30);

/// The scopes a turn ran, longest first, as `name:ms×calls`: the twelve that took the most.
/// Scopes nest, so their times overlap.
fn slowest_scopes(mut scopes: Vec<tilo_actions::profiling::Sample>) -> String {
    scopes.sort_by_key(|scope| std::cmp::Reverse(scope.elapsed_ns));
    scopes
        .iter()
        .take(12)
        .map(|scope| {
            let tenths = scope.elapsed_ns / 100_000;
            format!(
                "{}:{}.{}x{}",
                scope.phase,
                tenths / 10,
                tenths % 10,
                scope.calls
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Between the session and the shell's origin: the readings the session last published, what the
/// shell asked of the API, and the API's answers. The session serves it every turn
/// of its loop ([`SessionLink::serve`]); the origin reads and writes the rest.
#[derive(Default)]
pub struct SessionLink {
    /// The person's layout the session last published.
    layout: RefCell<Option<LayoutReading>>,
    /// How often the session published the layout. Every part applies each generation once: a
    /// part reads it on its own runtime, so a second display's part never misses one the first
    /// part took.
    layout_generation: Cell<u64>,
    /// The person's layout written into the shell's `Layout` root, once for the whole shell: every
    /// part reads the same reading from the one record they share, so a writer per part would
    /// insert its own item for each strip and the shell would draw one window once per display.
    layout_writer: RefCell<LayoutWriter>,
    /// The layout generation written into that root, whichever part wrote it: the next generation
    /// is one part's to write and every part reads it.
    layout_written: Cell<u64>,
    /// How often the shell's store answered a command it had gone on without: a layout write the
    /// device had not answered is written once more, on the frame its answer comes.
    store_answers: Cell<u64>,
    /// The readings of the resources the places name, by their session id: each with its type
    /// as the shell's runtime names another app's (`<app>#<Type>`) and its JSON.
    readings: RefCell<BTreeMap<String, (String, serde_json::Value)>>,
    /// How often each resource's reading was published, by id: every part applies each
    /// generation once, for the same reason.
    readings_generation: RefCell<BTreeMap<String, u64>>,
    /// The packages of the apps whose resources the places show, by app id: each its compiled
    /// module, which the shell's runtime loads to draw those resources through their app's
    /// own views, and unloads once no place shows that app.
    packages: RefCell<BTreeMap<String, std::sync::Arc<[u8]>>>,
    packages_generation: Cell<u64>,
    /// The verbs the session's resources publish that no loaded package declares, by resource
    /// and verb ([`tilolang_tilo::runtime::published`]): what the shell's runtime sends to the app
    /// publishing them. `None` until the session publishes one.
    published: RefCell<Option<tilolang_tilo::runtime::published::Published>>,
    published_generation: Cell<u64>,
    /// The actions the session's resources publish as unavailable now, by the id the shell's
    /// runtime binds them by ([`tilolang_tilo::runtime::unavailable`]): what a view's control
    /// bound to one draws disabled, with the reason. `None` until the session publishes one.
    unavailable: RefCell<Option<tilolang_tilo::runtime::unavailable::Unavailable>>,
    unavailable_generation: Cell<u64>,
    /// The resources a view composed in a place read before their readings came in, by id,
    /// each with its type: what the session publishes next ([`SessionLink::take_wanted`]).
    wanted: RefCell<BTreeMap<String, String>>,
    /// The apps whose package a view composed in a place read a resource of before it was
    /// loaded, by app id, each with the type it read: what the session publishes next
    /// ([`SessionLink::take_wanted_packages`]).
    wanted_packages: RefCell<BTreeMap<String, String>>,
    /// The views that could not be shown — a package that did not load, a view that failed —
    /// each an app, a view and why: what the session hears so it can say so where the person's
    /// own choice is the one that failed (`shell.md` §6, "Nothing can lock a person out").
    view_failures: RefCell<Vec<tilolang_tilo::runtime::error::ViewFailure>>,
    /// The apps whose view failure ended — its package now loads: what the session hears so a
    /// style the person chose comes back (`shell.md` §6).
    view_recoveries: RefCell<Vec<String>>,
    /// The view calls whose failure ended — the call ran again and succeeded, each an app and a
    /// view: what the session hears so a style the person chose comes back (`shell.md` §6).
    recovered_calls: RefCell<Vec<(String, String)>>,
    /// What the shell asked, each with the person's press it answered, when one did: the
    /// compositor's serial, under which the session runs it ([`Self::serve`]).
    asked: RefCell<VecDeque<(Ask, Option<u32>)>>,
    /// The person's changes of the shell's own records (`Shell`, `Viewing`) a part handed on, in
    /// order: each the address its root publishes the shell's action at and its arguments by
    /// name, which the session runs on the device's dispatch as the person
    /// ([`SessionLink::take_own_calls`]).
    own_calls: RefCell<Vec<(ActionAddress, serde_json::Map<String, serde_json::Value>)>>,
    /// The person's answers to their asked records, in order: each the workspace the record is
    /// in, the record's own action and its arguments by name, which the session runs on the
    /// device's dispatch at that workspace's invocations ([`SessionLink::take_answers`]).
    answers: RefCell<Vec<Answer>>,
    /// How many effects the shell handed the session, and how many the session ran.
    handed: Cell<u64>,
    served: Cell<u64>,
    /// What the API refused of what the shell asked, in its words: each refusal, kept for
    /// whoever asks ([`SessionLink::refused`]), never a quiet drop.
    refused: RefCell<Vec<String>>,
    /// Whether the desktop's focus is the shell's views rather than a window: while no window
    /// has the keyboard, the bar, dock and surfaces answer the person's keys, so the shell is
    /// reached from an empty desktop and left again for a window.
    seat: Rc<Cell<bool>>,
    /// Whether a sheet of the session's stands over the desktop: a question, the guide or a
    /// sheet's own page takes the keys, and the shell's controls stay behind it.
    sheet: Rc<Cell<bool>>,
}

impl SessionLink {
    /// A link whose shell holds the desktop's focus while `seat` says so, and stays behind a
    /// sheet while `sheet` says one stands over it: the same cells the session writes each pass.
    #[must_use]
    pub fn with_focus(seat: Rc<Cell<bool>>, sheet: Rc<Cell<bool>>) -> Self {
        Self {
            seat,
            sheet,
            ..Self::default()
        }
    }

    /// What the place `key` is called, as the layout the session published names it: the words its
    /// frame and its tab carry for a person and for assistive technology, which a gesture that
    /// moves the strip aims at.
    pub fn place_name(&self, key: &str) -> Option<String> {
        let layout = self.layout.borrow();
        let place = layout
            .as_ref()?
            .places
            .iter()
            .find(|place| place.key == key)?;
        (!place.name.is_empty()).then(|| place.name.clone())
    }

    /// The session published `reading`, the person's layout as it stands now: the shell
    /// writes it on its next frame when it differs from the last. Whether it did.
    pub fn publish_layout(&self, reading: LayoutReading) -> bool {
        if self.layout.borrow().as_ref() == Some(&reading) {
            return false;
        }
        *self.layout.borrow_mut() = Some(reading);
        self.layout_generation
            .set(self.layout_generation.get().wrapping_add(1));
        true
    }

    /// The shell's record is kept in another store from now on: the layout written into the last
    /// one's `Layout` root is in none of the new one's, so the first part over it to read the
    /// layout writes the whole of it there. Kept as it was, the next write would carry only what
    /// moved since, and a window opened before the record moved would never reach the views.
    pub(crate) fn record_replaced(&self) {
        *self.layout_writer.borrow_mut() = LayoutWriter::default();
        self.layout_written.set(0);
    }

    /// The shell's store answered a command the shell had gone on without: a write it made is the
    /// workspace's now, and the part that went on with it writes it on this frame.
    pub(crate) fn store_answered(&self) {
        self.store_answers
            .set(self.store_answers.get().wrapping_add(1));
    }

    /// Write the layout the session published into the shell's `Layout` root, once for the whole
    /// shell: the parts share the record that root is in, so the first part to read a generation
    /// writes it and every part reads what it wrote. A writer per part would insert its own item
    /// for each strip into that one root, and the shell would draw each window once per display.
    /// Whether anything was written.
    pub fn write_layout(&self, cx: &OriginCx<'_>) -> bool {
        let generation = self.layout_generation.get();
        if self.layout_written.get() >= generation {
            return false;
        }
        let Some(reading) = self.layout.borrow().clone() else {
            return false;
        };
        let wrote = self.layout_writer.borrow_mut().write(cx, &reading);
        if wrote {
            self.layout_written.set(generation);
        }
        wrote
    }

    /// Run what the shell asked through `invoke` (the session's API), keeping each refusal.
    /// Whether anything ran.
    pub fn serve(&self, mut invoke: impl FnMut(&Ask) -> Result<(), String>) -> bool {
        let asked: Vec<(Ask, Option<u32>)> = self.asked.borrow_mut().drain(..).collect();
        self.served
            .set(self.served.get().wrapping_add(asked.len() as u64));
        for (ask, press) in &asked {
            // What a press of the person's asked runs as that press: an action it calls is their
            // own act, as the same action picked in the palette is.
            let answer = tilo_session_core::surface::handling_press(
                press.or_else(tilo_session_core::surface::handled_press),
                || invoke(ask),
            );
            if let Err(why) = &answer {
                tracing::warn!(?ask, why, "the session refused what the shell asked");
                self.refused
                    .borrow_mut()
                    .push(format!("{} on {}: {why}", ask.action, ask.resource));
            }
        }
        !asked.is_empty()
    }

    /// The cell saying whether the desktop's focus is the shell's views rather than a window:
    /// the session writes it, and what the shell holds it to answer the person's keys.
    #[must_use]
    pub fn seat(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.seat)
    }

    /// Whether the desktop's focus is the shell's views now: no window holds the keyboard, so
    /// the bar, dock and surfaces answer it.
    #[must_use]
    pub fn on_seat(&self) -> bool {
        self.seat.get()
    }

    /// Whether a sheet stands over the desktop now: it takes the keys, and the shell's controls
    /// stay behind it.
    #[must_use]
    pub fn sheet_up(&self) -> bool {
        self.sheet.get()
    }

    /// What the API refused of what the shell asked since the session started, in its words.
    #[must_use]
    pub fn refused(&self) -> Vec<String> {
        self.refused.borrow().clone()
    }

    /// The shell asks `ask` of the session's API: run on the session's next turn
    /// ([`Self::serve`]), as the person's press the part is answering now, when it answers one.
    /// One of the device's settings a view names is this device's.
    pub fn ask(&self, mut ask: Ask) {
        ask.resource = tilolang_tilo::platform::on_device(
            &ask.resource,
            &ui::settings_device::settings_device(),
        );
        self.asked
            .borrow_mut()
            .push_back((ask, tilo_session_core::surface::handled_press()));
        self.handed.set(self.handed.get().wrapping_add(1));
        tilo_startup_metrics::launch_present_phase("the shell asked");
    }

    /// Whether the shell asked something the session has not run yet.
    #[must_use]
    pub fn has_asks(&self) -> bool {
        !self.asked.borrow().is_empty()
            || !self.own_calls.borrow().is_empty()
            || !self.answers.borrow().is_empty()
    }

    /// The person changed the shell's own records through `call`: the session runs it on the
    /// device's dispatch on its next pass.
    pub fn own_call(&self, call: (ActionAddress, serde_json::Map<String, serde_json::Value>)) {
        self.own_calls.borrow_mut().push(call);
        self.handed.set(self.handed.get().wrapping_add(1));
        tilo_startup_metrics::launch_present_phase("the shell's own call");
    }

    /// The person's changes of the shell's own records since the session last took them.
    pub fn take_own_calls(
        &self,
    ) -> Vec<(ActionAddress, serde_json::Map<String, serde_json::Value>)> {
        let calls = std::mem::take(&mut *self.own_calls.borrow_mut());
        self.served
            .set(self.served.get().wrapping_add(calls.len() as u64));
        calls
    }

    /// The person answered their asked record `record` in `workspace` with its own `action`:
    /// the session runs it on the device's dispatch at the workspace's invocations, where the
    /// record is kept, on its next pass. The dispatch admits a yes only from the person's own
    /// connection, which the session's is.
    pub fn answer(
        &self,
        workspace: String,
        record: String,
        action: String,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) {
        self.answers
            .borrow_mut()
            .push((workspace, ActionAddress::new(record, action), arguments));
        self.handed.set(self.handed.get().wrapping_add(1));
    }

    /// The person's answers to their asked records since the session last took them.
    pub fn take_answers(&self) -> Vec<Answer> {
        let answers = std::mem::take(&mut *self.answers.borrow_mut());
        self.served
            .set(self.served.get().wrapping_add(answers.len() as u64));
        answers
    }

    /// What the device's dispatch refused of a change the person made of the shell's records, in
    /// its words: kept with what the API refused, never a quiet drop.
    pub fn refuse(&self, why: String) {
        self.refused.borrow_mut().push(why);
    }

    /// The surface the shell shows now (`none` at rest): what the part covers the outputs for.
    #[must_use]
    pub fn surface(&self) -> String {
        self.readings
            .borrow()
            .get(OVERLAYS)
            .and_then(|(_, reading)| reading.get("here")?.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Where the surface the shell shows stands, when the session placed it, as `(x, y, w, h)` in
    /// the desktop's logical layout: a sheet the shell draws stands there, on one display.
    #[must_use]
    pub fn surface_place(&self) -> Option<(f64, f64, f64, f64)> {
        let readings = self.readings.borrow();
        let place = readings.get(OVERLAYS)?.1.get("place")?;
        let side = |name: &str| place.get(name)?.as_f64();
        Some((side("x")?, side("y")?, side("w")?, side("h")?))
    }

    /// Whether a question stands over the shell (the one a risky display change asks): only its
    /// answers take it down, so the part stands over the outputs and holds the keyboard for it.
    #[must_use]
    pub fn asks(&self) -> bool {
        self.readings
            .borrow()
            .get(OVERLAYS)
            .and_then(|(_, reading)| reading.get("stack")?.as_array().cloned())
            .is_some_and(|stack| {
                stack.iter().any(|surface| {
                    surface.get("role").and_then(|role| role.as_str()) == Some("question")
                })
            })
    }
}

/// The session as the origin of a shell's `session.*` resources. See the module docs.
pub struct SessionOrigin {
    link: Rc<SessionLink>,
    /// The packages of other apps loaded into the shell's runtime, by app id: each the module
    /// the session handed for it.
    loaded: BTreeMap<String, std::sync::Arc<[u8]>>,
    /// The layout generation this part applied last, and each reading's: what a part has read of
    /// what the session published, so a second display's part reads every one too.
    layout_seen: Cell<u64>,
    /// How often the shell's store answered since this part last wrote the layout: what a layout
    /// write the device had not answered is written again by.
    answers_seen: Cell<u64>,
    readings_seen: RefCell<BTreeMap<String, u64>>,
    packages_seen: Cell<u64>,
    published_seen: Cell<u64>,
    unavailable_seen: Cell<u64>,
    /// The display this part draws on, as this part's own reading (`session:screen`), and how
    /// often it was told one: the part's views draw its display's strips and bar, so they read
    /// their own.
    screen: RefCell<Option<serde_json::Value>>,
    screen_generation: Cell<u64>,
    screen_seen: Cell<u64>,
    /// The room this part's display leaves a widget, as its views read it (`session:room`),
    /// measured from what its style laid out, and how often it was told one.
    room: RefCell<Option<serde_json::Value>>,
    room_generation: Cell<u64>,
    room_seen: Cell<u64>,
    /// Whether the shell's record answers: until it does, the origin writes nothing into the
    /// person's workspace — a write it made before the record was read would make roots the
    /// daemon may already hold.
    ready: Cell<bool>,
}

impl SessionOrigin {
    #[must_use]
    pub fn new(link: Rc<SessionLink>) -> Self {
        Self {
            loaded: BTreeMap::new(),
            link,
            layout_seen: Cell::new(0),
            answers_seen: Cell::new(0),
            readings_seen: RefCell::new(BTreeMap::new()),
            packages_seen: Cell::new(0),
            published_seen: Cell::new(0),
            unavailable_seen: Cell::new(0),
            screen: RefCell::new(None),
            screen_generation: Cell::new(0),
            screen_seen: Cell::new(0),
            room: RefCell::new(None),
            room_generation: Cell::new(0),
            room_seen: Cell::new(0),
            ready: Cell::new(true),
        }
    }

    /// Whether the shell's record answered: until it has, the origin writes nothing, and the
    /// part's views draw their waiting state.
    pub fn set_record_ready(&self, ready: bool) {
        self.ready.set(ready);
    }

    /// This part stands on `display`: its views read it as their own (`device.screen`), so what
    /// they draw is that display's strips and bar.
    pub fn set_screen(&mut self, display: Option<serde_json::Value>) {
        if *self.screen.borrow() == display {
            return;
        }
        *self.screen.borrow_mut() = display;
        self.screen_generation
            .set(self.screen_generation.get().wrapping_add(1));
    }

    /// The room this part's display leaves a widget, as its views read it (`device.room`):
    /// measured from the frame its style laid out. Whether it differs from the last.
    pub fn set_room(&mut self, room: Option<serde_json::Value>) -> bool {
        if *self.room.borrow() == room {
            return false;
        }
        *self.room.borrow_mut() = room;
        self.room_generation
            .set(self.room_generation.get().wrapping_add(1));
        true
    }
}

impl SessionOrigin {
    /// Write the person's layout into the shell's `Layout` root, when the session published one
    /// the shell has not written yet. The write is the whole shell's, not this part's: every part
    /// reads the one record, so the part that reads a generation first writes it and the others
    /// find it there. Whether anything was written.
    fn poll_layout(&self, cx: &OriginCx<'_>) -> bool {
        // The layout is a write into the person's workspace: a record whose roots are still on
        // their way writes nothing, and the layout it would write is written once they answer.
        // The session's readings are no store write, and are read whatever the record says.
        if !self.ready.get() {
            return false;
        }
        let generation = self.link.layout_generation.get();
        let answers = self.link.store_answers.get();
        if generation <= self.layout_seen.get() && answers <= self.answers_seen.get() {
            return false;
        }
        let wrote = self.link.write_layout(cx);
        // What was attempted, not what was written: a layout the device has not answered is no
        // layout of the workspace's, and the store wakes the frame its answer comes, which writes
        // it then. A part never waits on the device here, so a slow one costs the desktop no pass.
        self.layout_seen.set(generation);
        self.answers_seen.set(answers);
        wrote
    }
}

impl Origin for SessionOrigin {
    fn name(&self) -> &str {
        ORIGIN
    }

    /// The shell calls the session's actions as an app's (`session.show_surface(...)`), each an
    /// invocation on its API ([`PlaceInvoker`]); no outside effect is the session's.
    fn serves(&self, _capability: &str) -> bool {
        false
    }

    fn due(&self) -> bool {
        self.link.layout_generation.get() > self.layout_seen.get()
            || self.link.store_answers.get() > self.answers_seen.get()
            || self.link.packages_generation.get() > self.packages_seen.get()
            || self.link.published_generation.get() > self.published_seen.get()
            || self.link.unavailable_generation.get() > self.unavailable_seen.get()
            || self.screen_generation.get() > self.screen_seen.get()
            || self.room_generation.get() > self.room_seen.get()
            || self
                .link
                .readings_generation
                .borrow()
                .iter()
                .any(|(id, generation)| {
                    *generation > self.readings_seen.borrow().get(id).copied().unwrap_or(0)
                })
    }

    fn poll(&mut self, cx: &OriginCx<'_>) -> Polled {
        let mut polled = Polled {
            wrote: false,
            settle: false,
        };
        let wrote_layout = self.poll_layout(cx);
        polled.wrote |= wrote_layout;
        // The packages the places need first: a reading of a resource is read as its app's
        // package declares it.
        polled.wrote |= self.poll_packages(cx);
        polled.wrote |= self.poll_readings(cx);
        polled
    }

    fn deliver(&mut self, capability: &str, _payload: &Json) -> Delivery {
        Delivery::Rejected(format!(
            "the session takes no outside effect `{capability}`"
        ))
    }
}

/// What a shell's instance asks of the session's process.
struct ShellPlatform {
    packages: Rc<Vec<Compiled>>,
    /// Where what the composed views change of other apps' resources goes.
    link: Rc<SessionLink>,
}

impl Loads for ShellPlatform {
    fn load(&self, host: &Host) -> u64 {
        // The device's and Settings' packages first: the shell's views read their resources
        // (`device.sound`) from the readings the session publishes, and pressing their actions
        // asks the session, as a place's composed view does.
        match platform_packages() {
            Ok(packages) => {
                for meta in packages {
                    // The session's package is loaded below, from the copy the shell was built
                    // against, which is the only description whose action ids its code calls.
                    if meta.app == SESSION_APP {
                        continue;
                    }
                    let app = meta.app.clone();
                    if let Err(error) = host.runtime().load_foreign(meta) {
                        tracing::error!(%app, %error, "a platform package did not load");
                        // A view that names this package's resources while it is missing draws
                        // a failed state: it says which package failed and why, never a blank
                        // card with no reason.
                        host.runtime().app_failed(&app, error.to_string());
                    }
                }
            }
            Err(why) => tracing::error!(why, "the platform's packages do not read"),
        }
        // Other apps' packages come as places show their resources ([`SessionOrigin`]): their
        // records are the ones their apps keep, read through the session
        // ([`SessionLink::follow_places`]), and what their views change goes to those records'
        // APIs ([`PlaceInvoker`]). The shell's record holds the shell's own records only.
        let Some(shell) = self.packages.last() else {
            return 0;
        };
        // The session's own package is a description: its actions run at the session's API.
        // It is the one the shell was built against — the bundle's own import, whose action ids
        // are the ids the shell's code calls (`Desktop/workspace-menu`). A package read again
        // from the source describes the same resources under the same names, but names its
        // actions as the surface does (`workspace-menu`), which is not what a compiled call names:
        // the runtime would find no action for it and the view would fail. The source's
        // description stands in only for a shell compiled against it, which has no bundle.
        let built_against = self
            .packages
            .iter()
            .find(|package| package.meta.app == SESSION_APP)
            .map(|package| package.meta.clone());
        match built_against.map_or_else(session_package, Ok) {
            Ok(session) => {
                if let Err(error) = host.runtime().load_foreign(session) {
                    tracing::error!(%error, "the session's package did not load");
                    host.runtime().app_failed(SESSION_APP, error.to_string());
                }
            }
            Err(error) => {
                tracing::error!(%error, "the session's description does not read");
                host.runtime().app_failed(SESSION_APP, error);
            }
        }
        if let Err(error) = host.load_compiled(shell) {
            tracing::error!(app = shell.meta.app, %error, "the shell package did not load");
            host.runtime()
                .app_failed(&shell.meta.app, error.to_string());
        }
        // The shell's own record is the shell's: its actions run here, and one shell action
        // calling another is one change of the shell, not a call sent out. Other apps' resources
        // and the session's loose actions are their own, and those go through `PlaceInvoker`.
        host.runtime().set_foreign_invoker(PlaceInvoker {
            link: Rc::clone(&self.link),
            session: session_addresses(),
            verbs: session_verbs(),
        });
        0
    }
}

/// The room a shell's record is decided in: the person's own, on this device.
const SHELL_ROOM: &str = "shell";

/// `person`'s access over their own shell `app`: they own its record, and their shell may
/// hand the session its outside effects (`session.*`) without asking each time, as their
/// chosen shell. The grant is theirs, in the one policy every API decides with.
fn shell_access(
    app: &str,
    person: &str,
) -> impl Fn() -> Option<tilo_action_policy::MemberAccess> + 'static {
    use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, TreePath, WorkspacePolicy};
    use tilo_action_types::KindSet;
    let mut policy = WorkspacePolicy::new(SHELL_ROOM, person);
    policy.grants.push(Grant::new(
        format!("shell:{app}:session"),
        Grantee::person(person),
        TreePath::workspace(SHELL_ROOM).app(app),
        KindSet::OUTSIDE,
        Answer::Allow,
        Grantee::person(person),
    ));
    let access = MemberAccess::person(policy, person);
    move || Some(access.clone())
}

/// How much work the part did: what its idle and its frames cost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShellWork {
    /// Frames in which the instance ran (something had changed).
    pub turns: u64,
    /// Frames the toolkit drew and the CPU rasterized.
    pub drawn: u64,
    /// Times the room the style's chrome leaves was measured: once per frame that drew, and never
    /// on a pass that drew nothing, whose chrome stands where the last frame laid it.
    pub measuring: u64,
    /// Time the instance and the window spent answering each other (the view run, its
    /// patches, the widgets reconciled) and the layout after it.
    pub turning: std::time::Duration,
    /// Time the toolkit spent drawing those frames and the CPU rasterizing them.
    pub drawing: std::time::Duration,
    /// Of [`Self::turning`]: the instance's updates (views run, patches made), the commits
    /// to the shell's record, the window taking the patches in, and the layout after.
    pub updating: std::time::Duration,
    pub committing: std::time::Duration,
    pub receiving: std::time::Duration,
    pub laying_out: std::time::Duration,
    /// Of [`Self::committing`]: the instance reading the record anew after a commit.
    pub syncing: std::time::Duration,
    /// Effects the shell handed the session's API, and those the session ran.
    pub handed: u64,
    pub served: u64,
}

/// One part of a tilolang shell on the desktop. See the module docs.
pub struct ShellPart {
    widgets: WidgetSurface,
    instance: Instance,
    /// What moved in the shell's store since the part last drew it: a write of another part
    /// (every display draws the same store, so a change any part writes is the whole shell's),
    /// or of a connection the session admits (a REPL, an agent).
    moved: Watch,
    origin: Rc<RefCell<SessionOrigin>>,
    /// Whether the shell's own records are kept in the person's workspace, so a change of them is
    /// handed to the session to run there ([`ShellIdentity::kept_elsewhere`]).
    kept_elsewhere: bool,
    /// Input reached the part since its last turn.
    input: bool,
    /// The person's press that input was, as the compositor serialed it: what the next turn
    /// answers, so what its views ask runs as that press ([`SessionLink::ask`]).
    press: Option<u32>,
    /// The last turn changed something: the next looks again, for what that started.
    again: bool,
    work: ShellWork,
    /// What the shell refused, in its words.
    refusals: Vec<String>,
    /// The shell's actions pressed while the root they act on was still on its way: each runs
    /// once the store answers, so a press that came before the record arrived is asked again
    /// rather than refused.
    waiting_actions: Vec<(String, Vec<Json>)>,
    /// The output this part stands on: its connector name, and its logical rectangle
    /// `(x, y, w, h)`. `None` before the outputs are told, when it spans their bounding box.
    output: Option<(String, (i32, i32, u32, u32))>,
    /// The scale the output it stands on draws at: what the part paints at so it is as crisp
    /// as the display allows, rather than drawn at one scale and stretched over another.
    output_scale: f64,
    /// The display the part stood on, which went (unplugged, turned off): while it is gone the
    /// part stands nowhere, draws nothing, takes no pointer and offers nothing on the API,
    /// until it is told a display again.
    gone: Option<String>,
    /// The outputs a fullscreen window covers, by connector name: the part on one of them
    /// steps aside, as the desktop's own bar does there, and leaves the display to the window.
    fullscreen: Vec<String>,
    /// A menu the part opened, or a surface of the shell's (its overview, the switcher, the
    /// launcher, the notifications), is up: the part stands over its output even where a
    /// fullscreen window owns it, so what the person opened shows.
    cover: Cover,
    /// The previews the part's views name ([`tilo_ui_window_widgets::WindowPreview`]), and which of the
    /// compositor's windows each is: the part hands the compositor every window's live picture
    /// where its view would draw it, and none for a window `windows` leaves out (one that may
    /// not be pictured).
    previews: Option<(tilo_ui_window_widgets::Previews, WindowLookup)>,
    /// What the windows the shell draws itself drew last, by key
    /// ([`tilo_ui_window_widgets::DrawnWindow`]): their pictures are rendered from it.
    drawn: tilo_ui_window_widgets::DrawnWindows,
    /// The pictures rendered of the windows the shell draws itself, by key, while a view shows
    /// them ([`DrawnPicture`]).
    drawn_pictures: RefCell<BTreeMap<String, DrawnPicture>>,
    /// Where each window the compositor holds stands on the display, by its id, as the session
    /// last read them: the place a picture of it flies from when a view names it.
    window_places: BTreeMap<u64, ui::kurbo::Rect>,
    /// Each window's picture on its way from where its window stands into the place the views
    /// give it, by the reading's window key: what a surface coming up shows of the windows that
    /// are already on the desktop ([`PictureFlight`]).
    pictures: RefCell<BTreeMap<String, PictureFlight>>,
    /// How far the overview's windows have flown into it, `0` to `1`, which the overlays
    /// reading publishes: one cell, shared by the parts and the reading it is served by.
    flight: Rc<std::cell::Cell<f64>>,
    /// When the part stopped drawing its pictures, while something full-screen stood over it:
    /// the flights are held there, and go on from where they were when it draws again.
    held_at: Cell<Option<std::time::Instant>>,
    /// An instant the session has something of its own to draw at (the switcher's panel
    /// coming up while Alt is held): the part wakes then rather than sleeping over it.
    deadline: Option<std::time::Instant>,
    /// The content its places' pictures are read from: the session's document media, as the
    /// workspace in front's places stand in it. The part draws in the session's own process,
    /// which the launcher handed no capability of its own, so what an app's connector kept for
    /// the records a place shows is read from here (`ui::pictures::lend_content`).
    content: Option<ui::content::ContentStore>,
    /// The workspace the store was opened for, as the session names it: a place of another
    /// workspace reads its pictures from that one's, and the session lends the store of the
    /// workspace in front each pass.
    content_workspace: String,
    /// The wells the shell's views report into, as the session handed them: each part installs
    /// its own view of the one handle, keyed by the display it draws on, so two parts drawing
    /// one strip's well do not race for it.
    wells: Option<ui::widget::Wells>,
    /// The display this part draws on, as its views read it and its wells are keyed.
    screen: Option<tilo_session_core::shell::LayoutDisplayReading>,
    /// The desktop whose floating windows the part draws over the windows beneath them, and
    /// carries when the person lifts one by its bar ([`Self::carry_floats`]).
    floats: Option<tilo_session_core::desktop::state::DesktopHandle>,
    /// Where the pointer is, in the logical layout, and where the last press began: where a
    /// floating window lifted by its bar was taken.
    pointer: (f64, f64),
    pressed_at: (f64, f64),
    /// What a direction its views left over asks of the desktop: the focus moves on to the
    /// window the direction points at, so the shell's bar and the windows are one focus order
    /// under the keyboard and a controller.
    leave: Option<Rc<dyn Fn(FocusStep)>>,
}

/// A direction a key asked of the shell's views and they had no control left for: the host
/// moves the desktop's focus the way it points, to the window beside them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusStep {
    Up,
    Down,
    Left,
    Right,
}

/// What the window a view's window key names is, as its picture goes: `None` for one that may not
/// be pictured.
type WindowLookup = Rc<dyn Fn(&str) -> Option<Pictured>>;

/// The window a view names, as far as where its picture comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pictured {
    /// A client's window, by its id in the compositor: its live buffer.
    Client(u64),
    /// A window no client draws: the shell draws it itself, when it draws it at all
    /// ([`tilo_ui_window_widgets::DrawnWindow`]).
    Drawn,
}

/// The picture of a window the shell draws itself, rendered from what the window drew last at the
/// size a view shows it at, or up to twice that: a picture flying from its window's full size is
/// rendered large once and smaller as it lands, and rendered again only when the window draws
/// again.
pub(super) struct DrawnPicture {
    /// The picture's pixels.
    pub(super) frames: crate::platform::surfaces::Frames,
    /// What the window drew when it was rendered.
    pub(super) generation: u64,
    /// How many of the picture's pixels a pixel the window drew took, 0 to 1.
    pub(super) scale: f64,
    /// The window's own size, logical.
    pub(super) size: (f64, f64),
}

/// A window's picture on its way from where its window stands into the place a view gives it:
/// the window flies into the overview's picture of the workspace rather than appearing in it.
struct PictureFlight {
    /// The rect it draws at, springing from the window's place to its rest on the view's motion
    /// ([`tilo_ui_base::motion::Zoom::OVERVIEW`]).
    rect: tilo_ui_base::motion::MotionValue<ui::kurbo::Rect>,
    /// How much of it shows: nothing where it leaves its window, all of it at rest. Under
    /// reduced motion the rect lands at once and this carries the change.
    reveal: tilo_ui_base::motion::MotionValue<f64>,
    /// Where the view last placed it: a rest that moves (a window focused, a place resized) is
    /// followed without restarting the flight.
    rest: ui::kurbo::Rect,
    /// How far the picture has come, `0` to `1`: the least of these is what the overlays reading
    /// publishes, so a view's own pose arrives with the last window.
    progress: tilo_ui_base::motion::MotionValue<f64>,
}

/// Whether the part stands over its output, so a menu or a surface it shows covers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Cover {
    /// The part stands below the windows on its output.
    #[default]
    Below,
    /// A menu or a surface the part shows stands over the output.
    Over,
}

impl Cover {
    /// How the part stands, over its output for `over`.
    fn of(over: bool) -> Self {
        if over { Self::Over } else { Self::Below }
    }

    /// Whether the part stands over its output.
    fn over(self) -> bool {
        matches!(self, Self::Over)
    }
}

/// A shell part's identity: the package it runs, the person it is for, and the record the
/// shell's parts share.
pub struct ShellIdentity<'a> {
    /// The app id of the compiled shell package.
    pub app: &'a str,
    /// The packages the instance runs, the shell last.
    pub packages: Vec<Compiled>,
    /// The person the shell is arranged by.
    pub person: &'a str,
    /// The link the session publishes its readings on and the shell asks through.
    pub link: Rc<SessionLink>,
    /// The shell's store, shared by every part of the shell.
    pub store: ResourceStore,
    /// The first part of a shell makes its roots and seeds them; every other part finds them
    /// made, so one shell has one seed, however many displays draw it.
    pub seed: bool,
    /// The shell's own records are the person's, kept in their own workspace by the device's
    /// daemon: a press that changes them is the person's call of the shell's action there, handed
    /// to the session ([`SessionLink::take_own_calls`]), never a write of this part's store.
    pub kept_elsewhere: bool,
    /// Whether the shell's record, kept by the device's daemon, has answered: until it has, the
    /// part's views draw their waiting state and nothing is written into the person's workspace.
    pub record_ready: bool,
}

impl ShellPart {
    /// Whether a field of the part's views takes the keys now: the search's field, from the frame
    /// the launcher is drawn, takes the keys typed before it stood.
    #[must_use]
    pub fn takes_typing(&self) -> bool {
        <Self as ShellSurface>::text_input(self).is_some()
    }

    /// The root view of `identity.app` (the last of its packages, which come in load order) for
    /// its person, across the part's output at `scale`, kept in step with the session through
    /// its link; `waker` wakes the session's loop when work the instance waits for is ready.
    ///
    /// The views' wells ([`ui::widget::Wells`]) report to `wells`, the handle the window policy
    /// placing the windows they stand for shares (`crate::platform::surfaces::WellPolicy`).
    ///
    /// The part is the shell's whole screen ([`screen_layer`]): it shows the person's
    /// layout and puts each window in its well.
    #[must_use]
    pub fn new(
        identity: ShellIdentity<'_>,
        scale: f64,
        waker: Waker,
        wells: Option<ui::widget::Wells>,
    ) -> Self {
        let ShellIdentity {
            app,
            packages,
            person,
            link,
            store,
            seed,
            kept_elsewhere,
            record_ready,
        } = identity;
        let placement = Placement {
            origin: (0, 0),
            size: (1, 1),
            scale,
        };
        // What a screen reader calls the shell's surface, and the role it reads as: the name the
        // view it fills declares, and a screen's role rather than a window's.
        let (window_name, root_role) = shell_surface(&packages, app);
        tilo_app_window::i18n::ensure();
        let (app_end, window_end) = pair();
        let mut instance = Instance::new(
            Config {
                app: app.to_owned(),
                me: person.into(),
                mode: Mode::Live,
                device: None,
                store: store.clone(),
                sink: None,
                // The shell's whole screen, not whatever root the package lists first.
                root: screen_layer(),
                link_home: None,
            },
            Rc::new(OnSession {
                loads: ShellPlatform {
                    packages: Rc::new(packages),
                    link: Rc::clone(&link),
                },
                waker,
            }),
            Rc::new(tilolang_tilo::names::Installed),
            Box::new(app_end),
        );
        instance.set_access(Rc::new(shell_access(app, person)));
        if kept_elsewhere {
            instance.run_own_records_elsewhere();
        }
        let origin = Rc::new(RefCell::new(SessionOrigin::new(link)));
        origin.borrow().set_record_ready(record_ready);
        instance.add_origin(Rc::clone(&origin) as tilolang_tilo::origin::SharedOrigin);
        instance.sync();
        let window = AppWindow::part(Box::new(window_end));
        // The whole screen lies under the windows, which stand in its wells; the bar rides over
        // them.
        let mut widgets = WidgetSurface::new(Box::new(window), placement, true)
            .named(window_name)
            .with_root_role(root_role);
        widgets.install_wells(wells.clone());
        let mut part = Self {
            widgets,
            instance,
            moved: store.watch(),
            origin,
            kept_elsewhere,
            input: false,
            press: None,
            again: true,
            work: ShellWork::default(),
            refusals: Vec::new(),
            waiting_actions: Vec::new(),
            output: None,
            output_scale: scale,
            gone: None,
            fullscreen: Vec::new(),
            cover: Cover::Below,
            previews: None,
            drawn: tilo_ui_window_widgets::DrawnWindows::new(),
            drawn_pictures: RefCell::new(BTreeMap::new()),
            window_places: BTreeMap::new(),
            pictures: RefCell::new(BTreeMap::new()),
            flight: Rc::new(std::cell::Cell::new(1.0)),
            held_at: Cell::new(None),
            deadline: None,
            content: None,
            content_workspace: String::new(),
            wells,
            screen: None,
            floats: None,
            pointer: (0.0, 0.0),
            pressed_at: (0.0, 0.0),
            leave: None,
        };
        if seed {
            let _ = part.seed();
        }
        part.turn();
        // The runtime is up after the first turn, when the host is made.
        if let Some(host) = part.instance.host() {
            // The shell's record is kept in the person's own workspace, never the one whose
            // people its bar shows: who is in the workspace in front comes to it as the
            // session's reading of that workspace's members.
            host.let_members_be_read_elsewhere();
        }
        // What a composed view opens is a place on the canvas, never a level of the shell's own
        // window.
        part.instance.place_opens(true);
        part
    }

    /// The shell's record answered: the origin writes what the session publishes into the
    /// person's workspace again, and the views draw what the record holds.
    pub(super) fn record_answered(&self) {
        self.origin.borrow().set_record_ready(true);
    }

    /// Make the shell's own roots (`root shell: Shell`, `root viewing: Viewing`) and let each
    /// type's initial action fill them — the bar's fields and the dock's items, on a shell never
    /// arranged — as a resource starts the first time it is made. Written to the shell's store.
    ///
    /// The session runs it once the shell's record answered: a root made before its reading came
    /// would be one the person's workspace may hold already.
    pub(super) fn seed(&mut self) -> Result<usize, String> {
        let Some(host) = self.instance.host() else {
            return Ok(0);
        };
        let made = tilolang_tilo::shell::make_roots(self.instance.app(), &host)
            .map_err(|error| format!("the shell's roots: {error}"))?;
        if made == 0 {
            return Ok(0);
        }
        // The roots' making first, then the seed that runs once they are had.
        for _ in 0..3 {
            self.instance.sync();
            if !self.commit() {
                break;
            }
        }
        // What the seed wrote is drawn: the part starts from it, not from a move.
        let _ = self.moved.take();
        Ok(made)
    }

    /// Stand on this part's whole output: the shell draws the whole screen, its bar and dock
    /// over the places the windows stand in.
    ///
    /// A part on an output a fullscreen window covers takes no room and draws nothing: the
    /// window owns the display there, as it owns the desktop's own bar's display.
    fn place(&mut self) {
        let Some((name, (x, y, width, output_height))) = self.output.clone() else {
            return;
        };
        let scale = self.output_scale;
        if self.fullscreen.contains(&name) && !self.cover.over() {
            // Nothing of the part stands there: the smallest placement keeps its layout cheap,
            // and `hidden` hands the compositor no layer and takes no pointer, so not a row of
            // it lies over the window.
            self.widgets.set_placement(Placement {
                origin: (x, y),
                size: (width.max(1), 1),
                scale,
            });
            self.widgets.relayout();
            return;
        }
        self.widgets.set_placement(Placement {
            origin: (x, y),
            size: (width.max(1), output_height.max(1)),
            scale,
        });
        self.widgets.relayout();
    }

    /// Follow whether the part stands over the whole outputs: while a menu it opened is up,
    /// while a surface of the shell's is (the overview, the switcher, the launcher, the
    /// notifications, the workspaces, the composer), or while a question stands.
    fn follow_cover(&mut self) {
        // Only an open menu counts, never the closed one a place's frame carries: that would stand
        // the part over every window, so no press or key would reach one.
        let menu = (self.widgets.host_mut().root_widget().modal_capture()).is_some();
        let surface = {
            let origin = self.origin.borrow();
            let shown = !matches!(origin.link.surface().as_str(), "" | "none");
            (shown && self.surface_stands_here(&origin.link)) || origin.link.asks()
        };
        let cover = menu || surface;
        if cover != self.cover.over() {
            self.cover = Cover::of(cover);
            self.place();
        }
    }

    /// Whether the surface up now stands on this part's display. A sheet the shell draws stands
    /// once, where the session placed it: the part on another display neither draws it nor takes
    /// its keys. Every other surface stands on every part.
    fn surface_stands_here(&self, link: &SessionLink) -> bool {
        let drawn_once = tilo_session_core::desktop::overlays::Part::named(&link.surface())
            .is_some_and(tilo_session_core::desktop::overlays::Part::drawn_by_the_shell);
        let (Some((x, y, w, h)), Some((_, (x0, y0, width, height)))) =
            (link.surface_place(), self.output.as_ref())
        else {
            return true;
        };
        if !drawn_once {
            return true;
        }
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        cx >= f64::from(*x0)
            && cx < f64::from(*x0) + f64::from(*width)
            && cy >= f64::from(*y0)
            && cy < f64::from(*y0) + f64::from(*height)
    }

    /// Whether a sheet the shell draws stands on another display than this part's.
    fn sheet_elsewhere(&self) -> bool {
        let origin = self.origin.borrow();
        !matches!(origin.link.surface().as_str(), "" | "none")
            && !self.surface_stands_here(&origin.link)
    }

    /// How much work the part did since it started.
    #[must_use]
    pub fn work(&self) -> ShellWork {
        let origin = self.origin.borrow();
        ShellWork {
            handed: origin.link.handed.get(),
            served: origin.link.served.get(),
            ..self.work
        }
    }

    /// Where the control assistive technology names `name` stands, in the desktop's logical
    /// layout `(x, y, width, height)`: what a test or a tool presses it by.
    pub fn control_bounds(&mut self, name: &str) -> Option<(f64, f64, f64, f64)> {
        self.widgets.control_bounds(name)
    }

    /// Where the bar of the window frame named `name` stands, in the desktop's logical layout
    /// `(x, y, width, height)`: what a gesture carrying the strip under that window aims at,
    /// read from the tree the frame laid out, never the accessibility tree.
    pub fn bar_bounds(&mut self, name: &str) -> Option<(f64, f64, f64, f64)> {
        self.widgets.bar_bounds(name)
    }

    /// The middle of this part's own place, when it takes the pointer there: where a strip carried
    /// by the fingers is handed when the front window's bar has scrolled out of the part, the row
    /// filling it.
    pub fn row_pointer(&mut self) -> Option<(f64, f64)> {
        let (_, (x, y, width, height)) = self.placement()?;
        #[allow(
            clippy::cast_precision_loss,
            reason = "a part's place is small enough for f64's integer range"
        )]
        let centre = (
            f64::from(x) + f64::from(width) / 2.0,
            f64::from(y) + f64::from(height) / 2.0,
        );
        self.accepts_pointer(centre.0, centre.1).then_some(centre)
    }

    /// Where every control assistive technology names `name` stands: a menu item repeats the
    /// name of the row it moves a place to, which a chip of that row elsewhere says too.
    pub fn control_bounds_all(&mut self, name: &str) -> Vec<(f64, f64, f64, f64)> {
        let (ox, oy) = self.widgets.placement().origin;
        let ids: std::collections::HashSet<_> = self
            .widgets
            .host_mut()
            .a11y_nodes_named(name)
            .into_iter()
            .collect();
        self.widgets
            .host_mut()
            .a11y_nodes()
            .into_iter()
            .filter(|(id, _)| ids.contains(id))
            .filter_map(|(_, node)| node.bounds())
            .map(|rect| {
                (
                    f64::from(ox) + rect.x0,
                    f64::from(oy) + rect.y0,
                    rect.width(),
                    rect.height(),
                )
            })
            .collect()
    }

    /// What this part's layout said went wrong since this was last asked, once per failure: a
    /// frame whose layout failed and was skipped, or a part that did not settle and was drawn
    /// as it last stood.
    pub fn take_layout_report(&mut self) -> Option<String> {
        self.widgets.host_mut().take_skip_report()
    }

    /// Whether anything the shell lays out for assistive technology says `text`: a node's
    /// name, description or value holds it. What a test reads a composed view's content by.
    pub fn says(&mut self, text: &str) -> bool {
        self.widgets
            .host_mut()
            .a11y_nodes()
            .into_iter()
            .any(|(_, node)| {
                [node.label(), node.description(), node.value()]
                    .into_iter()
                    .flatten()
                    .any(|said| said.contains(text))
            })
    }

    /// Where the first node that says `text` (its name, description or value holds it) stands,
    /// in the desktop's logical layout `(x, y, width, height)`.
    pub fn text_bounds(&mut self, text: &str) -> Option<(f64, f64, f64, f64)> {
        self.text_bounds_all(text).into_iter().next()
    }

    /// Where the first node that says `text` is *drawn*: its own box, cut to the clip of the
    /// scroll view it stands in, in the desktop's logical layout `(x, y, width, height)`.
    ///
    /// A transcript's rows are laid out whole and drawn through their scroll view's viewport: a
    /// row scrolled above it has a box outside it and no pixels inside it. What this answers is
    /// where the row's pixels can be — the intersection of its box with every clip between it
    /// and the screen — so a test asks what the person sees, never where the layout put a row
    /// that the view cuts off. `None` where the node says `text` but is drawn nowhere.
    pub fn drawn_text_bounds(&mut self, text: &str) -> Option<(f64, f64, f64, f64)> {
        let (ox, oy) = self.widgets.placement().origin;
        let root = self.widgets.host_mut().root_widget_mut();
        let found = drawn_text(root, text)?;
        let rect = match found.clip {
            Some(cut) => found.rect.intersect(cut),
            None => found.rect,
        };
        (rect.width() > 0.0 && rect.height() > 0.0).then(|| {
            (
                f64::from(ox) + rect.x0,
                f64::from(oy) + rect.y0,
                rect.width(),
                rect.height(),
            )
        })
    }

    /// Where every node that says `text` (its name, description or value holds it) stands, in the
    /// desktop's logical layout `(x, y, width, height)`. A name more than one thing on the shell
    /// carries — a strip's name, which the bar's pill and nothing on the shell says — is read by all
    /// of them, so what a test asks of a name is what the whole shell says of it.
    pub fn text_bounds_all(&mut self, text: &str) -> Vec<(f64, f64, f64, f64)> {
        let (ox, oy) = self.widgets.placement().origin;
        self.widgets
            .host_mut()
            .a11y_nodes()
            .into_iter()
            .filter(|(_, node)| {
                [node.label(), node.description(), node.value()]
                    .into_iter()
                    .flatten()
                    .any(|said| said.contains(text))
            })
            .filter_map(|(_, node)| node.bounds())
            .map(|rect| {
                (
                    f64::from(ox) + rect.x0,
                    f64::from(oy) + rect.y0,
                    rect.width(),
                    rect.height(),
                )
            })
            .collect()
    }

    /// The apps whose packages the part's runtime holds loaded, because a place shows them.
    #[must_use]
    pub fn loaded_apps(&self) -> Vec<String> {
        self.origin.borrow().loaded.keys().cloned().collect()
    }

    /// The views that could not be shown since the last call, each an app, a view and why: what
    /// the session hears so it can say so where the person's own choice is the one that failed
    /// (`shell.md` §6, "Nothing can lock a person out").
    #[must_use]
    pub fn take_view_failures(&self) -> Vec<tilolang_tilo::runtime::error::ViewFailure> {
        self.origin.borrow().link.take_view_failures()
    }

    /// The apps whose view failure ended since the last call, and the view calls that ran again
    /// and succeeded: what a style the person chose comes back from (`shell.md` §6, "Nothing
    /// can lock a person out").
    #[must_use]
    pub fn take_view_recoveries(&self) -> (Vec<String>, Vec<(String, String)>) {
        self.origin.borrow().link.take_view_recoveries()
    }
    /// Draw the shell with `theme`, the person's as their appearance settings make it: a
    /// change of mode (dark mode in the quick settings, a theme chosen in Settings) redraws
    /// the bar and every surface over the shell in it.
    pub fn set_theme(&mut self, theme: tilo_ui_base::Theme) {
        self.widgets.set_theme(theme);
        self.again = true;
    }

    /// Draw the floating windows of `desktop` over the windows beneath them, where its layout
    /// has them, and carry one where the person lifts it by its bar: the desktop moves it with the
    /// hand and puts it down where it is let go.
    pub fn carry_floats(&mut self, desktop: tilo_session_core::desktop::state::DesktopHandle) {
        self.floats = Some(desktop);
    }

    /// Show the live pictures of the windows the part's views name
    /// ([`tilo_ui_window_widgets::WindowPreview`]): each preview's rectangle is where the window it names
    /// stands on this display, and `windows` says what window that key is — a client's, or one
    /// the shell draws itself — or `None` for a window that may not be pictured, which shows its
    /// view's own mark instead.
    pub fn show_pictures(
        &mut self,
        previews: tilo_ui_window_widgets::Previews,
        windows: WindowLookup,
    ) {
        self.widgets.install_previews(Some(previews.clone()));
        self.widgets.install_drawn(Some(self.drawn.clone()));
        self.previews = Some((previews, windows));
    }

    /// Where each window the compositor holds stands on its display, by its id: the place the
    /// picture of one flies from when a view names it, so a surface coming up (the overview)
    /// shows the windows that are already on the desktop moving into it, and not appearing.
    pub fn set_window_places(&mut self, places: &[(u64, ui::kurbo::Rect)]) {
        self.window_places = places.iter().copied().collect();
    }

    /// Keep the flight's progress in `flight`, shared with the overlays reading: how far the
    /// overview's windows have flown into it, as this part draws them.
    pub fn share_flight(&mut self, flight: Rc<std::cell::Cell<f64>>) {
        self.flight = flight;
    }

    /// Whether a picture is on its way from where its window stands: the part owes a frame while
    /// one is, so the flight is drawn step by step rather than landing on the next frame.
    pub(crate) fn pictures_moving(&self, now: std::time::Instant) -> bool {
        self.pictures.borrow().values().any(|flight| {
            flight.rect.is_moving(now)
                || flight.reveal.is_moving(now)
                || flight.progress.is_moving(now)
        })
    }

    /// When the last picture lands: the frame the part asks for, past every other deadline.
    pub(crate) fn pictures_settle(&self) -> Option<std::time::Instant> {
        let now = std::time::Instant::now();
        self.pictures
            .borrow()
            .values()
            .filter_map(|flight| {
                [
                    flight.rect.settles_at(),
                    flight.reveal.settles_at(),
                    flight.progress.settles_at(),
                ]
                .into_iter()
                .flatten()
                .max()
            })
            .filter(|at| *at > now)
            .max()
    }

    /// Read its places' pictures from `content`, the session's document media as the workspace
    /// `workspace` in front holds it: a place shows the records an app's connector kept stills
    /// for, and the part draws in the session's own process, which the launcher handed no store
    /// of its own.
    ///
    /// The store keeps every workspace the session draws, so one lending serves a place
    /// whichever workspace it stands in; a part told the same store twice keeps the one it has.
    pub fn lend_content(&mut self, workspace: &str, content: Option<ui::content::ContentStore>) {
        if self.content_workspace == workspace && self.content.is_some() == content.is_some() {
            return;
        }
        workspace.clone_into(&mut self.content_workspace);
        self.content = content;
        // The views asked for their pictures before one answered: the frames after this ask
        // again, now that a store reads them.
        self.again = true;
    }

    /// What the part shows as a host that writes it as semantic HTML reads it
    /// (`ui::composition`): the bar, the strips and their windows as elements,
    /// with the words each shows, for a page that shows the shell instead of
    /// drawing it.
    #[must_use]
    pub fn composition(&self) -> ui::composition::Composition {
        self.widgets.composition()
    }

    /// The scene the part's last drawn frame encoded: what a display with no working GPU
    /// replays on the CPU (`tilo_cpu_raster`).
    #[must_use]
    pub fn scene(&self) -> &vello::Scene {
        self.widgets.scene()
    }

    /// When the session has something of its own to draw, which the part does not know: it
    /// wakes at `deadline` rather than sleeping over it, and draws what the session publishes
    /// by then.
    pub fn set_deadline(&mut self, deadline: Option<std::time::Instant>) {
        self.deadline = deadline;
    }

    /// Tell `leave` what a direction the part's views leave over asks of the desktop: the focus
    /// moves to the window the direction points at, so a controller's d-pad crosses the shell's
    /// bar and dock into the windows and back as one order.
    pub fn on_focus_leave(&mut self, leave: Rc<dyn Fn(FocusStep)>) {
        self.leave = Some(leave);
    }

    /// Give the keyboard up: no control of the part's views holds the focus any more, so the
    /// window the desktop moved it to answers the keys.
    pub fn release_focus(&mut self) {
        self.widgets.clear_focus();
        self.input = true;
    }

    /// Stand the part on `output`, its connector name and logical rectangle `(x, y, w, h)`:
    /// the part is one display's, and follows that display as it is added, moved or turned
    /// off. Every part of one shell is told its own display; none spans them all. `None`: the
    /// display went, and the part stands nowhere until it is told one again.
    pub fn set_display(&mut self, output: Option<(String, (i32, i32, u32, u32))>, scale: f64) {
        if self.output == output && self.output_scale.to_bits() == scale.to_bits() {
            return;
        }
        if output.is_some() {
            self.gone = None;
        } else {
            // What it drew goes with its display: nothing of it stands anywhere now.
            self.gone = self.output.take().map(|(name, _)| name);
            self.cover = Cover::Below;
        }
        self.output = output;
        self.output_scale = scale;
        self.place();
    }

    /// Tell the part the display it draws on, as its views read it (`device.screen`): its id,
    /// name, rectangle, scale and whether it is primary. The part's wells are keyed by the same
    /// id, so a strip two parts draw cannot place its window twice. `None`: the display went.
    pub fn set_screen(&mut self, display: Option<tilo_session_core::shell::LayoutDisplayReading>) {
        if self.screen == display {
            return;
        }
        let id = display.as_ref().map(|display| display.id);
        if display.is_none()
            && let Some(wells) = &self.wells
            && let Some(gone) = &self.screen
        {
            // The display went: what its part laid out stands nowhere now, so the policy places
            // no window there.
            wells.for_part(gone.id.to_string()).clear();
        }
        self.screen.clone_from(&display);
        self.widgets.install_wells(
            self.wells
                .clone()
                .map(|wells| wells.for_part(id.map(|id| id.to_string()).unwrap_or_default())),
        );
        let reading = display.map(|display| {
            serde_json::json!({
                "output": display.id,
                "connector": display.connector,
                "name": display.name,
                "x": display.x,
                "y": display.y,
                "width": display.width,
                "height": display.height,
                "scale": display.scale,
                "primary": display.primary,
                "identify": display.identify,
                "identify_number": display.identify_number,
                "identify_name": display.identify_name,
            })
        });
        self.origin.borrow_mut().set_screen(reading);
        // What it draws is another display's now: the next frame draws it again.
        self.again = true;
    }

    /// Whether the display the part stood on went, and it stands nowhere now.
    fn retired(&self) -> bool {
        self.gone.is_some()
    }

    /// Measure the room the style's own chrome leaves this part's display, from the frame it just
    /// laid out: every bar and dock it drew takes the display's band it rides, and the views read
    /// what is left as `device.room` to keep a widget clear of both. Whether what they read
    /// changed.
    fn measure_room(&mut self) -> bool {
        if self.hidden() {
            return false;
        }
        self.work.measuring = self.work.measuring.wrapping_add(1);
        let (width, height) = self.widgets.placement().size;
        let display = (0.0, 0.0, f64::from(width.max(1)), f64::from(height.max(1)));
        let mut chrome = Vec::new();
        collect_chrome(self.widgets.host().root_widget(), &mut chrome);
        let room = tilo_device_surfaces::room::Room::of(display, &chrome);
        let Ok(reading) = serde_json::to_value(room) else {
            return false;
        };
        self.origin.borrow_mut().set_room(Some(reading))
    }

    /// How far in from this part's display's top and bottom edges the chrome it laid out stands,
    /// in logical pixels: the bar's band and the dock's, as the room it measured leaves them.
    /// `None` until it laid out a frame with chrome on it, and 0 for an edge its style left free.
    #[must_use]
    pub fn bands(&self) -> Option<(f32, f32)> {
        let origin = self.origin.borrow();
        let room = origin.room.borrow();
        let reading = room.as_ref()?;
        let y = reading.get("y")?.as_f64()?;
        let height = reading.get("height")?.as_f64()?;
        let (_, display_height) = self.widgets.placement().size;
        let dock = (f64::from(display_height) - (y + height)).max(0.0);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a band's height, a few dozen pixels"
        )]
        Some((y as f32, dock as f32))
    }

    /// Whether the part shows nothing at all now: its display went, or a fullscreen window
    /// owns it. It has no layers and takes no pointer then.
    fn hidden(&self) -> bool {
        self.retired() || self.aside()
    }

    /// Tell the part which output's or outputs' windows cover the whole display, by connector
    /// name: the part on one of them steps aside and draws nothing, as the desktop's own bar
    /// does where a window owns its display. A change steps it back when they go.
    pub fn set_fullscreen(&mut self, outputs: Vec<String>) {
        if self.fullscreen == outputs {
            return;
        }
        self.fullscreen = outputs;
        self.place();
    }

    /// Where the part stands now, in the desktop's logical layout `(x, y, w, h)`, and the
    /// display it names: `None` until it is told of its output.
    #[must_use]
    pub fn placement(&self) -> Option<(String, (i32, i32, u32, u32))> {
        self.output.clone()
    }

    /// The scale the part draws at: its display's.
    #[must_use]
    pub const fn part_scale(&self) -> f64 {
        self.output_scale
    }

    /// Whether the part draws nothing now: it stands on a display a fullscreen window owns.
    #[must_use]
    pub fn aside(&self) -> bool {
        self.output.as_ref().is_some_and(|(name, _)| {
            !self.cover.over() && self.fullscreen.iter().any(|covered| covered == name)
        })
    }

    /// The package the part shows, as it was compiled: its types and their fields.
    #[must_use]
    pub fn package(&self) -> Option<tilolang_tilo::host::Package> {
        self.instance.host()?.package(self.instance.app())
    }

    /// The toolkit's host of the part's widget tree, to drive it directly.
    pub fn widgets_mut(&mut self) -> &mut WidgetSurface {
        &mut self.widgets
    }

    /// Hand the shell's window to `change`, which says whether it changed what the window shows:
    /// only then does the next frame lay the tree out again, so a turn that brought nothing
    /// does no work. Without a window, nothing changed.
    fn change_window(&mut self, change: impl FnOnce(&mut AppWindow) -> bool) -> bool {
        self.widgets.host_mut().change_root(|root| {
            root.as_any_mut()
                .and_then(|any| any.downcast_mut::<AppWindow>())
                .is_some_and(change)
        })
    }

    fn window_ref(&self) -> Option<&AppWindow> {
        self.widgets
            .host()
            .root_widget()
            .as_any()?
            .downcast_ref::<AppWindow>()
    }

    /// Write what the instance planned to the shell's store, and bring the instance up to date
    /// with it. Whether anything was written.
    fn commit(&mut self) -> bool {
        self.instance.commit_planned();
        if self.moved.peek().is_empty() {
            return false;
        }
        let _ = self.moved.take();
        let at = std::time::Instant::now();
        self.instance.sync();
        self.work.syncing = self.work.syncing.saturating_add(at.elapsed());
        true
    }

    /// Let the window and the instance answer each other until neither has more to say, as the
    /// person's press the part took since its last turn, when it took one. Whether the window
    /// took anything.
    fn turn(&mut self) -> bool {
        let press = self
            .press
            .take()
            .or_else(tilo_session_core::surface::handled_press);
        // The turn that answers a press is what the person waits on: one past the bar says which
        // of the views' scopes it went to.
        let observing = press.is_some() && tilo_actions::profiling::begin_live();
        let began = std::time::Instant::now();
        let shown = tilo_session_core::surface::handling_press(press, || self.turn_once());
        if observing {
            let scopes = tilo_actions::profiling::take_live();
            let took = began.elapsed();
            if took >= SLOW_PRESS_TURN {
                tracing::info!(
                    target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
                    took_us = took.as_micros(),
                    scopes = %slowest_scopes(scopes),
                    "the shell's turn for a press"
                );
            }
        }
        shown
    }

    fn turn_once(&mut self) -> bool {
        let started = std::time::Instant::now();
        self.work.turns = self.work.turns.wrapping_add(1);
        let mut shown = false;
        let mut quiet = false;
        let lap = |since: &mut std::time::Instant| {
            let now = std::time::Instant::now();
            let took = now.saturating_duration_since(*since);
            *since = now;
            took
        };
        for _ in 0..EXCHANGES {
            let mut at = std::time::Instant::now();
            self.change_window(AppWindow::flush);
            tilo_startup_metrics::launch_present_phase("the shell's flush");
            let updated = self.instance.update();
            tilo_startup_metrics::launch_present_phase("the shell's views");
            self.hand_own_calls();
            self.work.updating = self.work.updating.saturating_add(lap(&mut at));
            let committed = self.commit();
            tilo_startup_metrics::launch_present_phase("the shell's commit");
            self.work.committing = self.work.committing.saturating_add(lap(&mut at));
            let received = self.change_window(AppWindow::receive);
            tilo_startup_metrics::launch_present_phase("the shell's patches");
            self.hear_notices();
            self.work.receiving = self.work.receiving.saturating_add(lap(&mut at));
            shown |= received;
            if !(updated || committed || received) {
                quiet = true;
                break;
            }
        }
        if shown {
            let at = std::time::Instant::now();
            self.widgets.draw_changes();
            tilo_startup_metrics::launch_present_phase("the shell's changes");
            self.work.laying_out = self.work.laying_out.saturating_add(at.elapsed());
        }
        // A change another display's part of this shell wrote reaches this one: the store it
        // shares moved, and it draws the shell as it is now. Nothing else changed, so no other
        // frame is owed.
        if self.record_moved() {
            let _ = self.moved.take();
            self.instance.sync();
            // The views that read a bound field run again in this turn, so the part draws the
            // shell's change now rather than a frame late.
            let mut at = std::time::Instant::now();
            self.instance.update();
            self.work.updating = self.work.updating.saturating_add(at.elapsed());
            at = std::time::Instant::now();
            shown |= self.change_window(AppWindow::receive);
            self.work.receiving = self.work.receiving.saturating_add(at.elapsed());
            if shown {
                self.widgets.draw_changes();
                self.work.laying_out = self.work.laying_out.saturating_add(at.elapsed());
            }
        }
        // What the views composed in places read of other apps' resources before their
        // readings came: the session is asked to publish those. What they read of a type no
        // loaded package declared: the session is asked for that app's package.
        if let Some(host) = self.instance.host() {
            let wanted = host.runtime().take_wanted();
            if !wanted.is_empty() {
                self.origin.borrow().link.want(wanted);
            }
            let packages: BTreeMap<String, String> =
                host.runtime().take_wanted_packages().into_iter().collect();
            if !packages.is_empty() {
                self.origin.borrow().link.want_packages(packages);
            }
            // What the views could not show — a package that did not load, a view that failed
            // — so the session says so where it is the person's choice that failed
            // (`shell.md` §6, "Nothing can lock a person out").
            let failed = host.runtime().take_view_failures();
            if !failed.is_empty() {
                self.origin.borrow().link.view_failed(failed);
            }
            // An app whose package failed to load and now loaded: its style draws again.
            let recovered = host.runtime().take_recovered_apps();
            if !recovered.is_empty() {
                self.origin.borrow().link.view_recovered(recovered);
            }
            // A call that failed and now runs: the style it draws is back.
            for failure in host.runtime().take_recovered_views() {
                self.origin
                    .borrow()
                    .link
                    .view_recovered_call((failure.app, failure.view));
            }
        }
        // What a composed view opened (a video row pressed on a channel's page): a place the
        // session arranges on the canvas, one step of the person's, never a detail level of the
        // shell's own window (one-app-model.md §2, shell.md §8).
        self.place_opens();
        // The exchanges ran until neither side had more to say, unless they ran out first:
        // then the next frame goes on.
        self.again = !quiet;
        self.work.turning = self.work.turning.saturating_add(started.elapsed());
        shown
    }

    /// Hand the session what the person pressed of the shell's own records, to run on the
    /// device's dispatch.
    fn hand_own_calls(&mut self) {
        let calls = self.instance.take_own_record_calls();
        if calls.is_empty() {
            return;
        }
        let origin = self.origin.borrow();
        for call in calls {
            origin.link.own_call(call);
        }
    }

    /// What the shell's views said that a part has no window to show: a refusal is the
    /// session's to hear and is kept for whoever asks ([`Self::refusals`]).
    fn hear_notices(&mut self) {
        let mut heard = None;
        // A window that refused what the view sent shows the platform's error state: that
        // is the shell refusing to show itself, heard once.
        self.change_window(|window| {
            heard = Some((window.take_notices(), window.failed().map(str::to_owned)));
            false
        });
        let Some((notices, failed)) = heard else {
            return;
        };
        for (kind, text) in notices {
            match kind {
                tilo_render_protocol::patch::NoticeKind::Error => {
                    tracing::warn!(text, "the shell refused what was asked of it");
                    self.refusals.push(text);
                }
                tilo_render_protocol::patch::NoticeKind::Info
                | tilo_render_protocol::patch::NoticeKind::Success
                | tilo_render_protocol::patch::NoticeKind::Warning => {
                    tracing::info!(text, "the shell says");
                }
            }
        }
        if let Some(why) = failed
            && !self.refusals.contains(&why)
        {
            self.refusals.push(why);
        }
    }

    /// What the shell refused since it started, in its own words.
    #[must_use]
    pub fn refusals(&self) -> &[String] {
        &self.refusals
    }

    /// The person's language or formats moved: the views run again in the words and dates they
    /// read now, on this part's next frame, so a language chosen while the shell runs reaches
    /// what it says without a restart.
    pub fn person_changed(&mut self) {
        self.instance.person_changed();
        self.again = true;
    }

    /// The shell's store answered a command a pass went on without: the views that drew their
    /// waiting state for it run again, and the part draws what the store answered. An action
    /// pressed while its root was on its way runs now, on the record the answer brought.
    pub(crate) fn store_answered(&mut self) {
        self.instance.store_answered();
        self.again = true;
        self.origin.borrow().link.store_answered();
        self.run_waiting_actions();
    }

    /// Run the actions pressed while the root they act on was still on its way: the answer came,
    /// so the root is the workspace's now, and the press runs as its own pass would run it. One
    /// whose root is still on its way waits for the next answer, kept once.
    fn run_waiting_actions(&mut self) {
        let waiting = std::mem::take(&mut self.waiting_actions);
        for (action, arguments) in waiting {
            if let Err(why) = self.run_action(&action, arguments) {
                tracing::warn!(%why, action, "a shell action that waited for the record was refused");
            }
        }
    }

    /// Whether the window holds something for the instance it has not sent: the space a layout
    /// gave a view, or what the person did. The part turns to hand it over, so a view is told
    /// the space it has without anything being touched, rather than at the person's next press.
    fn owes(&self) -> bool {
        self.window_ref().is_some_and(AppWindow::owes)
    }

    fn due(&self) -> bool {
        self.input || self.again || self.owes() || self.origin.borrow().due() || self.record_moved()
    }

    /// Whether the shell's store holds changes this part has not drawn: another part of the
    /// shell wrote them, or a connection the session admits (a REPL, an agent) changed the
    /// resources the shell's own actions are published on, and the part draws them next frame.
    fn record_moved(&self) -> bool {
        !self.moved.peek().is_empty()
    }
}

impl tilo_session_core::surfaces::Published for ShellPart {
    /// A part whose display went offers nothing: the parts still there answer the API.
    fn offered(&self) -> bool {
        !self.retired()
    }

    fn resources(&mut self) -> Vec<ui::tilo_actions::ResourceSpec> {
        tilo_session_core::surfaces::Published::resources(&mut self.widgets)
    }

    fn revision(&self) -> Option<u64> {
        tilo_session_core::surfaces::Published::revision(&self.widgets)
    }

    fn invoke(
        &mut self,
        address: &ui::tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<tilo_ui_base::host_operation::ResourceOperationStart, ui::tilo_actions::ApiError>
    {
        self.input = true;
        tilo_session_core::surfaces::Published::invoke(&mut self.widgets, address, arguments, look)
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        tilo_session_core::surfaces::Published::accessible_labels(&mut self.widgets)
    }

    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        tilo_session_core::surfaces::Published::controls(&mut self.widgets)
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        // A press takes the part into its turn, as a press of the pointer does: a named press
        // (an assistive technology's activation, `tilo-control click`) changes the shell's
        // record, and the change is drawn by the turn that takes it in. The part wakes for
        // input alone, so a press that did not say so waited for the next deadline — the
        // clock — the shell drawing the style the person left until then.
        self.input = true;
        tilo_session_core::surfaces::Published::press(&mut self.widgets, name)
    }

    fn press_identity(
        &mut self,
        identity: &str,
        action: ui::window_targets::TargetAction,
        by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        // The control that does `identity`, never the first one its name also names: an asking
        // card's yes goes by what it does ("Add a device"), which other controls of the shell are
        // called too.
        self.input = true;
        tilo_session_core::surfaces::Published::press_identity(
            &mut self.widgets,
            identity,
            action,
            by,
        )
    }

    fn press_inside(&mut self, name: &str, area: (f64, f64, f64, f64)) -> Result<(), String> {
        // The press takes the part into its turn, as a press of the pointer does.
        self.input = true;
        tilo_session_core::surfaces::Published::press_inside(&mut self.widgets, name, area)
    }

    fn a11y_tree(&mut self) -> Option<ui::accesskit::TreeUpdate> {
        tilo_session_core::surfaces::Published::a11y_tree(&mut self.widgets)
    }

    fn a11y_name(&self) -> Option<String> {
        tilo_session_core::surfaces::Published::a11y_name(&self.widgets)
    }

    fn a11y_action(
        &mut self,
        target: ui::accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        self.input = true;
        tilo_session_core::surfaces::Published::a11y_action(&mut self.widgets, target, action)
    }

    fn wants_keyboard(&self) -> bool {
        ShellSurface::wants_keyboard(self)
    }
}

/// The keysym of Tab, as the layout reports it: Alt+Tab and Alt+Shift+Tab walk the switcher.
const XKB_TAB: u32 = 0xff09;
/// Return, the keypad's Enter and Escape: the keys a surface that keeps typing answers.
const XKB_RETURN: u32 = 0xff0d;
const XKB_KP_ENTER: u32 = 0xff8d;
const XKB_ESCAPE: u32 = 0xff1b;
/// The keysym of `Alt_L`.
const XKB_ALT_L: u32 = 0xffe9;
/// The keysym of the key above Tab: `` ` ``, and `~` with Shift held.
const XKB_GRAVE: [u32; 2] = [0x0060, 0x007e];

/// What a press means to the shell's surfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwitcherKey {
    /// Alt+Tab: open the switcher on the window before the one in front, walking on from
    /// there (back with Shift); the same over the app in front's windows with Alt and the grave
    /// key.
    Walk { back: bool, app_scope: bool },
    /// Enter, or letting Alt go while the switcher is up: go to the window it reached.
    Commit,
    /// Esc: close the surface that is up.
    Close,
}

impl ShellPart {
    /// Whether the surface up asks about the field the person types in, which keeps the keyboard
    /// ([`tilo_session_core::desktop::overlays::Part::keeps_typing`]).
    fn up_keeps_typing(&self) -> bool {
        tilo_session_core::desktop::overlays::Part::named(&self.origin.borrow().link.surface())
            .is_some_and(tilo_session_core::desktop::overlays::Part::keeps_typing)
    }

    /// Whether `key` is one the surface that keeps typing answers: Enter gives its leading answer,
    /// Escape its way out. Every other key is the field's.
    fn answers_typing(&self, key: &SurfaceKey) -> bool {
        self.up_keeps_typing() && matches!(key.keysym, XKB_RETURN | XKB_KP_ENTER | XKB_ESCAPE)
    }

    /// What `key` means to the shell while a surface of the shell's is up, or as a press that
    /// opens one. `None` when it belongs to whatever has the keyboard.
    fn switcher_key(&self, key: &SurfaceKey) -> Option<SwitcherKey> {
        if key.pressed && key.modifiers.alt {
            let app_scope = XKB_GRAVE.contains(&key.keysym);
            if key.keysym == XKB_TAB || app_scope {
                return Some(SwitcherKey::Walk {
                    back: key.modifiers.shift,
                    app_scope,
                });
            }
        }
        let up = self.origin.borrow().link.surface();
        if matches!(up.as_str(), "" | "none") {
            return None;
        }
        if up == "switcher" && matches!(key.keysym, XKB_ALT_L | 0xffea) && !key.pressed {
            return Some(SwitcherKey::Commit);
        }
        // The shortcut guide answers its own Escape: it leaves a key waiting for its new chord
        // (the session's keys), or else closes the guide (its dialog).
        let guide = up == tilo_session_core::desktop::overlays::Part::ShortcutGuide.as_str();
        match key.keysym {
            0xff0d if key.pressed && up == "switcher" => Some(SwitcherKey::Commit),
            0xff1b if key.pressed && !guide => Some(SwitcherKey::Close),
            _ => None,
        }
    }
}

impl ShellPart {
    /// The input the part takes now is the person's press the compositor is answering, when it
    /// is one: the part's next turn answers it.
    fn took_press(&mut self) {
        if let Some(press) = tilo_session_core::surface::handled_press() {
            self.press = Some(press);
            // The press is the shell's own window's, so the window notes the control it answered
            // beside what the views run of it: a popover a press opens stands under that control,
            // not at the window's corner. The views run in this process, where the note is read.
            tilo_ui_base::press::note(press);
        }
    }

    /// Ask the session for the surface action `action` with `arguments`: what a key of the part's
    /// own asks, as a press of the views asks through the session's API.
    fn ask(&self, action: &str, arguments: &[(&str, serde_json::Value)]) {
        let arguments = arguments
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect();
        self.origin.borrow().link.ask(Ask {
            resource: OVERLAYS.to_owned(),
            action: action.to_owned(),
            arguments,
            from: None,
        });
    }

    /// What a composed view opened since the last turn, each placed on the canvas through the
    /// layout's own `place`, one arranging step of the person's: a video row pressed on a
    /// channel's page stands the video beside it (one-app-model.md §2, shell.md §8).
    fn place_opens(&mut self) {
        let opened = self.instance.take_opens_to_place();
        if opened.is_empty() {
            return;
        }
        for (target, view, _front) in opened {
            let mut arguments = BTreeMap::new();
            arguments.insert("resource".to_owned(), target.id_string().into());
            if let Some(view) = view {
                arguments.insert("view".to_owned(), view.into());
            }
            self.origin.borrow().link.ask(Ask {
                resource: LAYOUT_RESOURCE.to_owned(),
                action: "place".to_owned(),
                arguments,
                from: None,
            });
        }
    }

    /// Draw a frame of the part's widget tree when it owes one, and say whether it drew or
    /// changed what it shows. What it owes a frame for is what the views said (a turn that was
    /// shown lays the tree out), input, a motion or a deadline. A field on screen reports
    /// itself dirty every frame, so that alone draws nothing: with the centre or the launcher
    /// up and nothing changing, the part draws no frame.
    #[allow(dead_code, reason = "a test draws a frame between presses")]
    fn draw(&mut self) -> bool {
        // A picture flying from its window into a view is the part's own motion, which no widget
        // tree asks for: the part owes a frame until the last one lands. The tree itself is
        // unchanged — the compositor draws the pictures where they are this frame, read at the
        // frame's instant like every motion.
        if self.pictures_moving(tilo_ui_base::motion::frame_now()) {
            self.work.drawn = self.work.drawn.wrapping_add(1);
            return true;
        }
        if !self.widgets.wants_frame() {
            return false;
        }
        let before = tilo_session_core::surfaces::Published::revision(&self.widgets);
        let started = std::time::Instant::now();
        let drew = self.widgets.prepare_frame();
        let changed = tilo_session_core::surfaces::Published::revision(&self.widgets) != before;
        if changed {
            self.work.drawn = self.work.drawn.wrapping_add(1);
            self.work.drawing = self.work.drawing.saturating_add(started.elapsed());
        }
        drew || changed
    }
}

/// Every body of the shell's chrome `widget` holds — a bar or a dock, as `ui.Chrome` names it —
/// as the rectangle it was laid out at, in the part's logical pixels.
fn collect_chrome(
    widget: &dyn tilo_ui_base::widget::Widget,
    out: &mut Vec<tilo_device_surfaces::room::Chrome>,
) {
    if widget.name() == "Chrome" {
        let rect = widget.get_rect();
        if rect.width() > 0.0 && rect.height() > 0.0 {
            out.push(tilo_device_surfaces::room::Chrome {
                x: rect.x0,
                y: rect.y0,
                width: rect.width(),
                height: rect.height(),
            });
        }
    }
    widget.for_each_child(&mut |child| collect_chrome(child, out));
}

pub mod readings;
use readings::PlaceInvoker;

/// Where a node that says `text` stands in `widget`'s tree, and the clip every enclosing scroll
/// draws it through: the node's own box, and the intersection of each scroll view's content
/// viewport on the way down. What a test asks is what the person sees, so a row the transcript
/// has scrolled out of its room is drawn nowhere, never over the header above it.
struct DrawnText {
    rect: vello::kurbo::Rect,
    clip: Option<vello::kurbo::Rect>,
}

fn drawn_text(widget: &dyn tilo_ui_base::widget::Widget, text: &str) -> Option<DrawnText> {
    fn says(widget: &dyn tilo_ui_base::widget::Widget, text: &str) -> Option<vello::kurbo::Rect> {
        let access = widget.accessibility()?;
        let held = [
            access.name.as_deref(),
            access.description.as_deref(),
            access.value.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|said| said.contains(text));
        held.then(|| {
            access.bounds.map_or_else(
                || widget.get_rect(),
                tilo_ui_base::a11y::AccessBounds::to_rect,
            )
        })
    }
    fn walk(
        widget: &dyn tilo_ui_base::widget::Widget,
        text: &str,
        clip: Option<vello::kurbo::Rect>,
    ) -> Option<DrawnText> {
        // This widget's own clip applies to its children; a node inside it is drawn through it.
        let clip = match widget.child_clip_rect() {
            Some(own) => Some(clip.map_or(own, |outer| outer.intersect(own))),
            None => clip,
        };
        if let Some(rect) = says(widget, text) {
            return Some(DrawnText { rect, clip });
        }
        widget
            .children()
            .into_iter()
            .find_map(|child| walk(child, text, clip))
    }
    walk(widget, text, None)
}
#[cfg(feature = "test-support")]
pub mod bench;

#[cfg(test)]
mod tests_support;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod places_tests;

#[cfg(test)]
mod switcher_keys;
