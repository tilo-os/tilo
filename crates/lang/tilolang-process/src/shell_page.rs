//! The shell (`so.tilo.shell`) as a view a device shows where no desktop session runs it: a web
//! page of the workspace's desktop (`/w/<workspace>/desktop`).
//!
//! A session runs its shell in its own process and writes it the person's layout, the apps and
//! the windows. Here the shell is an instance like any app's, and what it reads of a session it
//! is handed from what the device's dispatch answers, asked as the person at the page:
//!
//! - **The layout** is the workspace's shared layout as the person at the page reads it, which
//!   the device that shows the page reads in their run and hands the window
//!   (`ToApp::Desktop`), written into the shell's `session.*` resources as a session writes it
//!   ([`LayoutOrigin`]). The device hands it again while the page is open, so a window someone
//!   opened or closed anywhere shows here.
//! - **The apps** the launcher lists (`session:apps`) are those the dispatch's catalogue offers the
//!   person to open, and **the windows** the dock and the switcher walk (`session:windows`) are the
//!   layout's.
//! - **The styles** the person's switch lists (`styles.installed`) are the ones the device
//!   publishes in the person's own workspace, read as the person at the page and followed by
//!   revision, so a style installed while the page is open is offered there too. Picking one is
//!   the shell's own `show_style`, which the dispatch runs over the person's shell record.
//! - **What the views ask of the session** is carried out where its state is: a window's Close
//!   and the launcher's Open are the layout's `close` and `place`, which the window asks the
//!   device to carry out (`ToUi::Desktop`) and the device runs as the person at the page, as
//!   their own session would, never as the shell; the surface over the windows (`desktop:overlays`) is the page's own, as a device's shell
//!   keeps its own, so nobody else's screen moves when this person opens the launcher.
//!
//! What else a view asks of a session goes through the dispatch as any call does, and is
//! answered as it is there.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use collaboration::{CollabEvent, CollabRequest};
use serde_json::{Value, json};
use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, CatalogueQuery, ReadAnswer, RemoteActionMessage, ResourceReadRequest,
};
use tilolang_tilo::instance::Instance;
use tilolang_tilo::runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_tilo::shell::{LayoutOrigin, LayoutReading, LayoutWorkspaceReading};
use ui_core::time::{Duration, Instant};

/// The shell's package id: the app whose instances are shown this way.
pub const SHELL_APP: &str = tilolang_tilo::shell::SHELL_APP;

/// The session's app, whose arranging actions the page carries out on the shared layout.
const SESSION_APP: &str = tilolang_tilo::platform::SESSION_APP;

/// The app the device publishes the styles at, and the platform root the shell reads them by.
const STYLES_APP: &str = tilolang_tilo::platform::STYLES_APP;

/// The device's app, whose `show-surface` the page carries out on its own overlays.
const DEVICE_APP: &str = tilolang_tilo::platform::DEVICE_APP;

/// The surface over the windows, as the session publishes it.
const OVERLAYS: &str = "desktop:overlays";

/// What the session publishes a place as (`shell:place:<key>`), its key being the window's.
const PLACE: &str = "shell:place:";

/// What the session publishes a window as (`desktop:tab:<key>`), its key being its place's.
const TAB: &str = "desktop:tab:";

/// How often the apps are read again while the page is open.
const READ_AGAIN: Duration = Duration::from_millis(1000);

/// How long a read may go unanswered before it is asked again.
const READ_LOST: Duration = Duration::from_secs(10);

/// The most apps the launcher lists.
const MOST_APPS: u32 = 200;

/// How long a follow of the styles waits for them to move before it is answered as they stand:
/// within [`READ_LOST`], so a follow that waits is never taken for one that was lost.
const STYLES_WAIT_MS: u32 = 5_000;

/// The first correlation the shell asks a read of its own under. The window's own reader counts
/// its reads of invocations and jobs up from one on the same connection, so the shell's start
/// well above it keeps the two apart: a reading is taken by the reader whose number it carries.
/// It is a number every reader of the wire holds exactly, as a whole number below 2^53 is.
const FIRST_CORRELATION: u64 = 1 << 32;

/// What the shell's views asked that the page carries out, as they asked it.
type Asked = Rc<RefCell<Vec<Invocation>>>;

/// One read in flight or due: the apps, or the styles.
#[derive(Default)]
struct Read {
    asked_at: Option<Instant>,
    waiting: bool,
    /// Asked for at once, whatever its last read: something it reads just changed.
    now: bool,
}

impl Read {
    fn due(&self, now: Instant) -> bool {
        match self.asked_at {
            None => true,
            Some(at) if self.waiting => now.saturating_duration_since(at) >= READ_LOST,
            Some(_) if self.now => true,
            Some(at) => now.saturating_duration_since(at) >= READ_AGAIN,
        }
    }

    fn wakes_in(&self, now: Instant) -> Duration {
        let after = if self.waiting { READ_LOST } else { READ_AGAIN };
        if self.now && !self.waiting {
            return Duration::ZERO;
        }
        self.asked_at
            .and_then(|at| at.checked_add(after))
            .map_or(Duration::ZERO, |due| due.saturating_duration_since(now))
    }

    fn ask(&mut self, now: Instant) {
        self.asked_at = Some(now);
        self.waiting = true;
        self.now = false;
    }
}

/// An app the person may open, as the catalogue lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Listed {
    id: String,
    title: String,
}

/// The shell of a page: what it read of the device, and what its views asked.
pub struct ShellPage {
    /// The workspace the page shows, by its id: where each workspace's desktop page is.
    workspace: String,
    origin: Rc<RefCell<LayoutOrigin>>,
    asked: Asked,
    /// The surface the page shows over its windows: empty at rest.
    here: String,
    apps_read: Read,
    styles_read: Read,
    /// The person's own workspace, where the device publishes the styles: `None` for a page
    /// whose person names no person key, which lists no styles.
    styles_workspace: Option<String>,
    /// The styles as last read, and the revision they were read at: the next read waits past it.
    styles: Option<Value>,
    styles_after: Option<String>,
    /// The layout as the device last handed it, and the apps as last listed.
    layout: Option<Value>,
    apps: Option<Vec<Listed>>,
    /// Whether the shell's own roots were made in its store: the bar's parts and the dock's
    /// items are what the package's initial action fills them with.
    seeded: bool,
    /// The readings changed since the views were told.
    untold: bool,
    /// The press the window counts the desktop it handed last as, answered once the views drew
    /// it ([`Self::turn`]).
    answering: Option<u64>,
    /// The catalogue read in flight.
    listing: Option<u64>,
    /// The styles read in flight.
    styles_reading: Option<u64>,
    next_correlation: u64,
    queued: Vec<RemoteActionMessage>,
}

impl ShellPage {
    /// The shell of a page of `workspace` shown to `person`, writing the layout into `instance`
    /// from now on.
    pub fn new(workspace: &str, person: &str, instance: &mut Instance) -> Self {
        let origin = Rc::new(RefCell::new(LayoutOrigin::default()));
        instance.add_origin(Rc::clone(&origin) as tilolang_tilo::origin::SharedOrigin);
        Self {
            workspace: workspace.to_owned(),
            origin,
            asked: Rc::default(),
            here: String::new(),
            apps_read: Read::default(),
            styles_read: Read::default(),
            styles_workspace: tilo_action_policy::roles::workspace_of_person(person),
            styles: None,
            styles_after: None,
            layout: None,
            apps: None,
            seeded: false,
            untold: true,
            answering: None,
            listing: None,
            styles_reading: None,
            next_correlation: FIRST_CORRELATION,
            queued: Vec::new(),
        }
    }

    /// Where the runtime sends the calls of the shell's views: what the page carries out is kept
    /// for it, and every other call goes to `others`.
    pub fn invoker(&self, others: impl Invoker + 'static) -> impl Invoker + 'static {
        Taking {
            asked: Rc::clone(&self.asked),
            others,
        }
    }

    /// How long until a read is due again.
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        let now = ui_core::time::now();
        let soonest = self
            .apps_read
            .wakes_in(now)
            .min(self.styles_read.wakes_in(now));
        Some(std::time::Duration::from_millis(
            u64::try_from(soonest.as_millis()).unwrap_or(u64::MAX),
        ))
    }

    /// Take `event` when it answers one of the page's reads or changes. Whether it did.
    pub fn take(&mut self, event: &CollabEvent) -> bool {
        let CollabEvent::RemoteAction { message } = event else {
            return false;
        };
        match message {
            RemoteActionMessage::CatalogueResponse {
                correlation,
                result,
            } if self.listing == Some(*correlation) => {
                self.listing = None;
                self.apps_read.waiting = false;
                match result {
                    Ok(page) => {
                        let listed = listed(page);
                        if self.apps.as_ref() != Some(&listed) {
                            self.apps = Some(listed);
                            self.untold = true;
                        }
                    }
                    Err(error) => {
                        tracing::debug!(?error, "the apps a page's shell lists were not read");
                    }
                }
                true
            }
            RemoteActionMessage::ResourceReading {
                correlation,
                result,
            } if self.styles_reading == Some(*correlation) => {
                self.styles_reading = None;
                self.styles_read.waiting = false;
                self.take_styles(result);
                true
            }
            _ => false,
        }
    }

    /// Take the layout the device handed, carry out what the views asked, read what is due, and
    /// tell `instance`'s views what moved. Whether the views owe the window another frame: a
    /// desktop handed now is answered once they drew it, in the next.
    pub fn turn(&mut self, instance: &mut Instance) -> bool {
        // The desktop handed last turn is drawn now: the window hears the views took it, with
        // what they show of it.
        if let Some(at) = self.answering.take() {
            instance.press_ran(at);
            instance.show_ran();
        }
        self.answering = instance.take_desktop().map(|(at, layout)| {
            match serde_json::from_str::<Value>(&layout) {
                Ok(layout) if self.layout.as_ref() != Some(&layout) => {
                    self.layout = Some(layout);
                    self.untold = true;
                }
                Ok(_) => {}
                Err(error) => tracing::error!(%error, "the layout the device handed is no JSON"),
            }
            at
        });
        let asked = std::mem::take(&mut *self.asked.borrow_mut());
        for invocation in &asked {
            self.carry_out(instance, invocation);
        }
        let now = ui_core::time::now();
        if self.listing.is_none() && self.apps_read.due(now) {
            self.apps_read.ask(now);
            let correlation = self.next_correlation;
            self.next_correlation = self.next_correlation.saturating_add(1);
            self.listing = Some(correlation);
            self.queued.push(RemoteActionMessage::CatalogueRequest {
                correlation,
                // Only the apps' own opens: the rows a launcher lists, never crowded out by
                // the actions the open apps publish.
                query: CatalogueQuery {
                    max_results: MOST_APPS,
                    action: Some(APPLICATION_OPEN_ACTION.to_owned()),
                    ..CatalogueQuery::default()
                },
            });
        }
        if let Some(workspace) = &self.styles_workspace
            && self.styles_reading.is_none()
            && self.styles_read.due(now)
        {
            self.styles_read.ask(now);
            let correlation = self.next_correlation;
            self.next_correlation = self.next_correlation.saturating_add(1);
            self.styles_reading = Some(correlation);
            self.queued.push(RemoteActionMessage::ResourceRead {
                correlation,
                on_behalf_of: None,
                read: ResourceReadRequest {
                    workspace: workspace.clone(),
                    app: STYLES_APP.to_owned(),
                    record: String::new(),
                    joined: false,
                    wait_ms: self.styles_after.is_some().then_some(STYLES_WAIT_MS),
                    after: self.styles_after.clone(),
                    answer: ReadAnswer::Reading,
                },
            });
        }
        // The views were handed a reading that moved: the frame drawing it is a frame owed, as
        // the desktop handed is. A reading nobody draws leaves the page as it was, however right
        // the device's answer.
        let told = self.untold;
        if self.untold {
            self.untold = false;
            if let Err(error) = self.tell(instance) {
                tracing::warn!(%error, "a page's shell was not told what it reads");
            }
        }
        self.answering.is_some() || told
    }

    /// Make the shell's own roots in `instance`'s store, so the package's initial actions fill
    /// them, as a session's part makes them when it runs the shell on a device
    /// ([`tilolang_tilo::shell::make_roots`]). The host calls it before the first frame runs, so
    /// the page opens on the bar and the dock the person arranged rather than on the roots'
    /// starting state. Once.
    pub fn seed(&mut self, instance: &mut Instance) {
        if self.seeded {
            return;
        }
        // The host runs before the roots can be made in it: opening it here runs no frame.
        instance.open_host();
        let Some(host) = instance.host() else {
            return;
        };
        self.seeded = true;
        let app = instance.app().to_owned();
        match tilolang_tilo::shell::make_roots(&app, &host) {
            Ok(made) => {
                if made > 0 {
                    // What the making wrote is the shell's to draw now, not after a move.
                    instance.store_moved();
                }
            }
            Err(error) => tracing::warn!(%error, "a page's shell roots were not made"),
        }
    }

    /// Send what is queued with `send`. A read the connection does not take is asked again when
    /// it is due.
    pub fn say(&mut self, mut send: impl FnMut(CollabRequest) -> bool) {
        for message in std::mem::take(&mut self.queued) {
            let correlation = match &message {
                RemoteActionMessage::CatalogueRequest { correlation, .. }
                | RemoteActionMessage::ResourceRead { correlation, .. } => Some(*correlation),
                _ => None,
            };
            if send(CollabRequest::RemoteAction {
                message,
                press: None,
            }) {
                continue;
            }
            if correlation.is_some() && correlation == self.listing {
                self.listing = None;
                self.apps_read.waiting = false;
            }
            if correlation.is_some() && correlation == self.styles_reading {
                self.styles_reading = None;
                self.styles_read.waiting = false;
            }
        }
    }

    /// Carry out `invocation`, which the views asked of the session or the device: the layout's
    /// actions are the device's to carry out, as the person at the page ([`Instance::ask_desktop`]).
    fn carry_out(&mut self, instance: &mut Instance, invocation: &Invocation) {
        match taken(invocation) {
            Some(Taken::Close(window)) => {
                instance.ask_desktop("close", &json!({ "window": window }));
            }
            Some(Taken::Open(app)) => {
                // What the launcher opened stands on the layout, and the launcher closes over
                // it, as it does on a device.
                self.here.clear();
                self.untold = true;
                instance.ask_desktop("place", &json!({ "app": app }));
            }
            Some(Taken::Surface(surface)) => {
                self.here = if self.here == surface {
                    String::new()
                } else {
                    surface
                };
                self.untold = true;
            }
            Some(Taken::Position(window, x, y)) => {
                instance.ask_desktop("position", &json!({ "window": window, "x": x, "y": y }));
            }
            Some(Taken::Size(window, width, height)) => {
                instance.ask_desktop(
                    "size",
                    &json!({ "window": window, "width": width, "height": height }),
                );
            }
            Some(Taken::Activate(window)) => {
                instance.ask_desktop("activate", &json!({ "window": window }));
            }
            // What the canvas sees of a hugging place is this device's view of it, which the
            // shared layout does not keep for a page: the window a page shows is its app's, and
            // the page lays its own view out.
            Some(Taken::Drawn) | None => {}
        }
    }

    /// Hand `instance`'s views the layout, the apps, the windows and the page's surface.
    fn tell(&self, instance: &Instance) -> Result<(), String> {
        let apps = self.apps.as_deref().unwrap_or_default();
        let reading = self.reading();
        let windows = windows_reading(&reading, self.layout.as_ref());
        self.origin.borrow_mut().read(reading);
        fill(
            instance,
            OVERLAYS,
            &json!({
                "here": if self.here.is_empty() { "none" } else { self.here.as_str() },
                "switcher_revealed": false,
                "switcher_scope": "workspace",
                "spotlight": "",
                "ask": "",
                "ask_detail": "",
                "ask_answer": "",
                "ask_open": false,
                "about": false,
                "emoji": false,
                "peek": Value::Null,
                "about_sheet": Value::Null,
            }),
        )?;
        fill(instance, "session:apps", &apps_reading(apps))?;
        if let Some(styles) = &self.styles {
            fill(instance, STYLES_APP, styles)?;
        }
        fill(instance, "session:windows", &windows)
    }

    /// Take in the styles a read answered: the reading and the revision it is at. A read that was
    /// refused or did not read is asked again when it is due, and the styles last read stand.
    fn take_styles(&mut self, result: &Result<String, tilo_actions::remote::ActionCallError>) {
        let readings = match result
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|text| serde_json::from_str::<Value>(text).map_err(|e| e.to_string()))
        {
            Ok(readings) => readings,
            Err(error) => {
                tracing::debug!(%error, "the styles a page's shell lists were not read");
                return;
            }
        };
        self.styles_after = readings
            .get("revision")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let Some(record) = readings.get("records").and_then(|records| records.get(0)) else {
            return;
        };
        let styles = if record["absent"].as_bool() == Some(true) {
            json!({ "offered": [] })
        } else {
            record["value"].clone()
        };
        if self.styles.as_ref() != Some(&styles) {
            self.styles = Some(styles);
            self.untold = true;
        }
    }

    /// The layout as the shell's views read it: each workspace leading to its own desktop page,
    /// the one shown first.
    fn reading(&self) -> LayoutReading {
        let Some(read) = &self.layout else {
            return LayoutReading::default();
        };
        let mut reading: LayoutReading = serde_json::from_value(read["layout"].clone())
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the layout a page's shell read is not one");
                LayoutReading::default()
            });
        let home = |workspace: &str| {
            tilo_server_protocol::page::PageAddress {
                workspace: workspace.to_owned(),
                app: tilo_server_protocol::page::DESKTOP.to_owned(),
                show: None,
            }
            .path()
        };
        for shown in &mut reading.workspaces {
            shown.home = home(&self.workspace);
        }
        for other in read["workspaces"].as_array().into_iter().flatten() {
            let key = other["key"].as_str().unwrap_or_default();
            if key.is_empty() {
                continue;
            }
            reading.workspaces.push(LayoutWorkspaceReading {
                key: key.to_owned(),
                name: other["name"].as_str().unwrap_or_default().to_owned(),
                current: false,
                home: home(key),
            });
        }
        reading
    }
}

/// Hand `instance`'s views the reading of `published`, a resource a session publishes for its
/// shell.
fn fill(instance: &Instance, published: &str, reading: &Value) -> Result<(), String> {
    let ty = tilolang_tilo::platform::root_type(published)
        .ok_or_else(|| format!("`{published}` is no resource the platform publishes"))?;
    let target = tilolang_tilo::runtime::ResourceRef::parse_id(published, &ty)
        .ok_or_else(|| format!("`{published}` names no resource"))?;
    let host = instance
        .host()
        .ok_or_else(|| "the shell's host is not open".to_owned())?;
    // A root the host reads in its own workspace (its members) reads as it is there.
    if host.reads_in_workspace(&target) {
        return Ok(());
    }
    host.runtime()
        .set_reading(&target, &reading.to_string())
        .map(drop)
        .map_err(|error| error.to_string())
}

/// The apps `page` offers its person to open, each by its id and its name, in name order: the
/// catalogue's own answer ([`tilo_actions::remote::CataloguePage::apps_to_open`]), so the
/// launcher lists every app they may open, with a window or without, and none they may not. The
/// shell is the page itself, never a window its launcher opens.
fn listed(page: &tilo_actions::remote::CataloguePage) -> Vec<Listed> {
    let mut apps: Vec<Listed> = page
        .apps_to_open()
        .into_iter()
        .filter(|(id, _)| id != SHELL_APP)
        .map(|(id, title)| {
            let title = if title.trim().is_empty() {
                named(&id)
            } else {
                title
            };
            Listed { id, title }
        })
        .collect();
    apps.sort_by(|a, b| a.title.cmp(&b.title));
    apps
}

/// An app's name from its id, where nothing names it: the last part, capitalised.
fn named(id: &str) -> String {
    let last = id.rsplit_once('.').map_or(id, |(_, last)| last);
    let words = last.replace(['_', '-'], " ");
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The apps `listed`, as `session:apps` lists them to a launcher. The catalogue names no category
/// for them.
fn apps_reading(listed: &[Listed]) -> Value {
    let installed: Vec<Value> = listed
        .iter()
        .map(|app| {
            json!({
                "key": app.id,
                "name": app.title,
                "icon": tilo_ui_base::icons::app_glyph(&app.id, None).name(),
                "category": "",
                "pending": "",
            })
        })
        .collect();
    json!({ "installed": installed, "refused": "" })
}

/// The windows on `reading`'s layout as `session:windows` lists them to a dock, a launcher and a
/// switcher: every place, with where it stands and the app it runs, named as `read` names it.
fn windows_reading(reading: &LayoutReading, read: Option<&Value>) -> Value {
    let titles: BTreeMap<&str, &str> = read
        .and_then(|read| read["windows"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|window| Some((window["key"].as_str()?, window["app_title"].as_str()?)))
        .collect();
    let mut all = Vec::with_capacity(reading.places.len());
    for (at, place) in reading.places.iter().enumerate() {
        let strip = reading.strips.iter().find(|strip| strip.key == place.strip);
        let row = strip.and_then(|strip| reading.rows.iter().find(|row| row.key == strip.row));
        let workspace = strip.and_then(|strip| {
            reading
                .workspaces
                .iter()
                .find(|workspace| workspace.key == strip.workspace)
        });
        let title = if place.title.trim().is_empty() {
            place.name.clone()
        } else {
            place.title.clone()
        };
        // The share of its row the window keeps, as a fraction of the width the strip names.
        let width = strip.map_or(1000, |strip| strip.width);
        #[allow(
            clippy::cast_precision_loss,
            reason = "a width in per-mille of a row is far below f64's exact range"
        )]
        let share = width as f64 / 1000.0;
        let at = i64::try_from(at.saturating_add(1)).unwrap_or(i64::MAX);
        all.push(json!({
            "key": place.key,
            "title": title,
            "origin_app": titles.get(place.key.as_str()).copied().unwrap_or_default(),
            "app_key": place.shows,
            "icon": tilo_ui_base::icons::app_glyph(&place.shows, None).name(),
            "strip": row.map_or("", |row| row.name.as_str()),
            "strip_key": place.strip,
            "workspace": workspace.map_or("", |workspace| workspace.name.as_str()),
            "workspace_key": strip.map_or("", |strip| strip.workspace.as_str()),
            "group_key": place.strip,
            "tab_index": 0,
            "share": share,
            "elsewhere": false,
            "device": "",
            "device_name": "",
            "place": at,
            "recency": at,
            "focused": strip.is_some_and(|strip| strip.active == place.key),
            "preview": "none",
            // A page draws no window's surface: none is measured, floats or covers a display.
            "width": 0,
            "height": 0,
            "not_responding": false,
            "attention": false,
            "busy": false,
            "modified": false,
            "presence": [],
            "fullscreen": false,
            "floating": false,
            "renameable": false,
            "opens_tabs": true,
            "controls_desktop": false,
            "display_id": "",
            "bar_location": "",
            // The record the place shows, as the layout names it: a view that says what a window
            // shows (the bar's menu among them) reads it.
            "resource": place.resource,
            "bar_field": "",
            "bar_typing": false,
            "find": Value::Null,
            "bar": Value::Null,
            "author": Value::Null,
            "ended": Value::Null,
        }));
    }
    json!({ "all": all, "displays": [] })
}

/// What the page carries out of what a view asked.
enum Taken {
    /// Close the window with this key.
    Close(String),
    /// Open the app with this id.
    Open(String),
    /// Show this surface over the windows, or put it away when it shows.
    Surface(String),
    /// Stand the window with this key at this canvas point.
    Position(String, i64, i64),
    /// Give the window with this key this canvas size.
    Size(String, i64, i64),
    /// Bring the window with this key in front of its strip.
    Activate(String),
    /// What a place's canvas sees of its drawn height: this device's own, kept nowhere.
    Drawn,
}

/// What `invocation` asks the page to carry out; `None` for a call that goes through the dispatch.
fn taken(invocation: &Invocation) -> Option<Taken> {
    let Invocation::Action {
        app,
        name,
        target,
        args,
        ..
    } = invocation
    else {
        return None;
    };
    let text = |name: &str| {
        args.iter()
            .find(|(parameter, _)| parameter == name)
            .and_then(|(_, value)| match value {
                tilolang_tilo::runtime::Value::Text(text) => Some(text.clone()),
                _ => None,
            })
    };
    // The key a place (`shell:place:<key>`) or a window (`desktop:tab:<key>`) names: both the
    // place's key, as a device's shell names a window either way.
    let key = |reference: &tilolang_tilo::runtime::ResourceRef| {
        let id = reference.id_string();
        id.strip_prefix(PLACE)
            .or_else(|| id.strip_prefix(TAB))
            .map(ToOwned::to_owned)
    };
    // The window a call acts on: the place or window it names, or the one it is bound to.
    let window = || {
        args.iter()
            .find_map(|(parameter, value)| match value {
                tilolang_tilo::runtime::Value::Ref(reference)
                    if parameter == "place" || parameter == "window" =>
                {
                    key(&reference.target)
                }
                _ => None,
            })
            .or_else(|| target.as_ref().and_then(key))
    };
    let number = |parameter: &str| {
        args.iter()
            .find(|(named, _)| named == parameter)
            .and_then(|(_, value)| match value {
                tilolang_tilo::runtime::Value::Int(number) => Some(*number),
                _ => None,
            })
    };
    if app.as_str() == SESSION_APP {
        match name.as_str() {
            "close" => return window().map(Taken::Close),
            // A drag let a place go here, and a drag of its edge sized it: the layout's own
            // actions carry them to the shared layout as the person's arranging step.
            "position" => {
                if let (Some(window), Some(x), Some(y)) = (window(), number("x"), number("y")) {
                    return Some(Taken::Position(window, x, y));
                }
            }
            "size" => {
                if let (Some(window), Some(width), Some(height)) =
                    (window(), number("width"), number("height"))
                {
                    return Some(Taken::Size(window, width, height));
                }
            }
            // A window the person brings forward: by its place (a canvas press) or by its tab (a
            // dock tile, a launcher row), which name the one key on the shared layout.
            "activate" | "focus" => return window().map(Taken::Activate),
            // What a canvas sees of a hugging place is this device's view, not a change of the
            // layout a page keeps: it is answered and dropped.
            "drawn" => return Some(Taken::Drawn),
            "open-app" => return text("app").map(Taken::Open),
            _ => {}
        }
    }
    if app.as_str() == DEVICE_APP
        && name == "show-surface"
        && target
            .as_ref()
            .is_some_and(|target| target.id_string() == OVERLAYS)
    {
        return Some(Taken::Surface(text("surface").unwrap_or_default()));
    }
    None
}

/// The shell's calls: what the page carries out is kept for it, and answered as done; every
/// other call goes to `others`.
struct Taking<I> {
    asked: Asked,
    others: I,
}

impl<I: Invoker> Invoker for Taking<I> {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        if taken(invocation).is_some() {
            self.asked.borrow_mut().push(invocation.clone());
            return Invoked::Done(tilolang_tilo::runtime::Value::Unit);
        }
        self.others.invoke(invocation)
    }
}
