//! An app's window with nothing on screen: its instance over a workspace of its own, staged with
//! one of its scenarios, sending its views over the patch protocol to the app window's half of the
//! window ([`tilo_app_window::AppWindow`]), which the toolkit's frame pipeline lays out
//! ([`ui::headless::Driver`]). Nothing is rasterised and no GPU is opened.
//!
//! `tilo-layout-check` lays these windows out to check them, and a browser page
//! (`tilolang-web`) writes them as HTML: one way to open a window, one exchange between it and its
//! instance, one platform ([`Packages`]) under both.

use std::rc::Rc;

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::local::pair;
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::runtime::ids::MemberId;
use tilolang_tilo::runtime::{Actor, InvokeOutcome, Value};
use ui::headless::Driver;

/// Where the files a package ships (`pkg:media/…`) are installed, and how a window plays one: a
/// host of these windows calls it when it loads a package, as [`Packages::new`]'s hosts do.
pub use tilo_app_window::media_source;

mod platform;
mod services;

pub use platform::Packages;
pub use services::{MakeService, Service};

/// How often the window and its instance may answer each other before a frame is taken as it is:
/// the rows a list shows, then the rows those rows show.
pub const EXCHANGES: usize = 8;

/// A file a window opens with, as a page hands one over: its name, the media type it declares,
/// and bytes this host keeps as the content the app's action reads.
#[derive(Clone, Copy)]
pub struct OpenedFile<'a> {
    pub name: &'a str,
    pub media: &'a str,
    pub bytes: &'a [u8],
}

/// How a window opens, beyond its app and its packages.
pub struct Opening<'a> {
    /// The layer a package with more than one root shows (`Shell`, `Layout`), and its view.
    pub root: tilolang_tilo::host::RootView,
    /// The scenario that fills its workspace first; `None` opens it empty, as a first launch does.
    pub scenario: Option<&'a str>,
    /// The person it opens as: their member id and the name they go by.
    pub me: (&'a str, &'a str),
    /// The size it is laid out at, in logical pixels, and its theme.
    pub viewport: (u32, u32),
    pub theme: tilo_ui_base::Theme,
    /// Where the workspace's resources open on the web, when a page stands behind the window:
    /// what a resource's `share-link` mints under ([`tilolang_tilo::share`]).
    pub link_home: Option<tilolang_tilo::share::LinkHome>,
    /// How many items the workspace holds when the window opens ([`tilolang_tilo::seed`]).
    pub seed: usize,
    /// Whether what the app's units run is counted ([`tilolang_tilo::runtime::cost`]).
    pub costs: bool,
    /// The view states it stands in before anyone picks, as the app's own code names them
    /// (`place=Task.today`).
    pub states: &'a [String],
    /// The file the app is opened with, which its package's action for that kind reads as the
    /// same `File` a chooser gives it. What the action made opens in the window.
    pub open: Option<OpenedFile<'a>>,
    /// The link the app is opened with, which its `open-link` opens as a shell hands one over.
    pub link: Option<&'a str>,
    /// What `now` reads in the app it runs, as ISO-8601 UTC text: a capture holds it at the time
    /// it shows, so a staged window never reads the machine's date.
    pub clock: Option<&'a str>,
}

/// Hold the clock the app the window runs reads `now` from at `clock`, when the opening names
/// one: what a capture holds it at, so a scenario that names a week stands on that week and never
/// on the machine's date.
fn hold_the_clock(instance: &mut Instance, clock: Option<&str>) {
    let Some(clock) = clock else { return };
    // The first sync would create the host and run the opening action on the system clock.
    // Load it first so the opening action and the views share the capture time.
    instance.open_host();
    if let Some(host) = instance.host() {
        let clock = clock.to_owned();
        host.set_clock(move || clock.clone());
    }
}

impl Opening<'_> {
    /// A window of the package's first root, opened as Ada, empty, at `viewport` in `theme`.
    #[must_use]
    pub fn new(viewport: (u32, u32), theme: tilo_ui_base::Theme) -> Self {
        Self {
            root: tilolang_tilo::host::RootView {
                root: None,
                view: None,
            },
            scenario: None,
            me: ("ada", "Ada"),
            viewport,
            theme,
            link_home: None,
            seed: 0,
            costs: false,
            states: &[],
            open: None,
            link: None,
            clock: None,
        }
    }
}

/// One window of an app and the instance that runs it.
pub struct Window {
    pub instance: Instance,
    pub harness: Driver,
    /// The in-memory store port backing `instance`, so a browser host can hydrate and merge live
    /// workspace CRDT documents into the running app.
    pub port: Rc<tilolang_tilo::resources::LocalPort>,
    /// The app's view fills a whole screen (`screen "Lock screen"`): it is laid at the display's
    /// full size, with no app-window frame and no window bar, as the session draws the shell.
    screen: bool,
    /// The providers it runs beside its app, whose changed readings it takes in as it exchanges.
    providers: Option<services::Providers>,
}

impl Window {
    /// The app `app` of `packages` (the app last), opened as `opening` says.
    ///
    /// # Errors
    /// The app declares no root to open a window on, a root the package declares could not be
    /// made, the workspace could not be seeded, a view state names nothing, the scenario failed,
    /// or the window refused what the app sent.
    #[allow(
        clippy::too_many_lines,
        reason = "wires package instance, local port, seed data, and window driver"
    )]
    pub fn open(app: &str, packages: &Rc<Packages>, opening: Opening<'_>) -> Result<Self, String> {
        let part = part_to_open(app, packages)?;
        let Opening {
            root,
            scenario,
            me,
            viewport,
            mut theme,
            link_home,
            seed,
            costs,
            states,
            open,
            link,
            clock,
        } = opening;
        theme.reduce_motion = true;
        let (app_end, window_end) = pair();
        // The person the window opens as is called by their name, and everyone else as a window
        // calls them when nobody told it their names: a scenario's sample person (`person("Leo")`)
        // by that name, never by their id.
        let names = Rc::new(Me {
            id: me.0.to_owned(),
            name: me.1.to_owned(),
        });
        let local_port = Rc::new(tilolang_tilo::resources::LocalPort::in_memory().named(app));
        let store = tilolang_tilo::resources::ResourceStore::new(
            Rc::clone(&local_port) as Rc<dyn tilolang_tilo::resources::Port>
        );
        let mut instance = Instance::new(
            Config {
                app: app.to_owned(),
                me: me.0.into(),
                mode: Mode::Live,
                device: None,
                store,
                root,
                sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                link_home,
            },
            Rc::clone(packages) as Rc<dyn Platform>,
            names,
            Box::new(app_end),
        );
        // The view states the window opens with are seeded before its root view is made: the
        // window stands in them from its first frame, as a view opens where its state puts it.
        instance.open_with_states(states.to_vec());
        if part.is_some() {
            instance.without_root();
        }
        // A scenario fills the workspace before the window opens on it: what opening the root
        // does (a Files' first session, a Terminal's shell) reads the scenario's state, so a
        // state it writes is the state the window stands in. A part has no root of its own to
        // hold back; its scenario writes what it can without one.
        let staged_first = scenario.is_some() && part.is_none();
        if staged_first {
            instance.without_window();
        }
        hold_the_clock(&mut instance, clock);
        instance.sync();
        // The providers the app uses that run here take its calls to them, so what its scenario
        // and its controls change of theirs is changed by their own actions.
        let providers = packages.served(app)?;
        if let (Some(providers), Some(host)) = (&providers, instance.host()) {
            host.runtime().set_foreign_invoker(providers.clone());
        }
        // No frame comes to take in the indexes its load builds off the frame, so they are waited
        // for, as a host without frames waits for them.
        instance.settle_pending();
        if let Some((view, target)) = &part {
            open_part(&mut instance, app, view, target)?;
        }
        // A window opens on the app's root view: one that did not run leaves the window empty, so
        // the host that laid it out is told why rather than showing nothing.
        if let Some(why) = instance.take_open_failure() {
            return Err(format!("the app's window did not open: {why}"));
        }
        if !staged_first
            && costs
            && let Some(host) = instance.host()
        {
            // Counted from the first frame: a workspace's opening is what it costs to open.
            host.runtime().record_costs(true);
        }
        fill_and_open(
            &mut instance,
            app,
            packages,
            providers.as_ref(),
            scenario,
            seed,
            (part.is_none(), costs),
            staged_first,
        )?;
        // What the page opened the app with, run as a shell launches the app on it: the app's
        // own action for the file's kind, or its `open-link`, and what either made opens.
        if let Some(opened) = open {
            opened_file(&mut instance, app, packages, me.0, opened)?;
        }
        if let Some(link) = link {
            opened_link(&mut instance, app, me.0, link)?;
        }
        instance.update();
        // A view that declares `screen` fills the whole area the window is given, with no
        // app-window frame around it, exactly as the session draws the shell and the lock
        // screen. A part is already laid that way; a screen root is laid as one too.
        let screen = match &part {
            Some((view, _)) => view_is_a_screen(packages, app, view),
            None => instance.opens_a_screen(),
        };
        // A view drawn over another app's state stands as the session's part does: the view's tree
        // over the whole area, with no window around it.
        let mut window = if part.is_some() || screen {
            AppWindow::part(Box::new(window_end))
        } else {
            AppWindow::new(Box::new(window_end), Vec::new())
        };
        window.receive();
        if let Some(why) = window.failed() {
            return Err(format!("the window refused what the app sent: {why}"));
        }
        let harness = Driver::new_with_theme(ui::State::new(), Box::new(window), viewport, theme);
        Ok(Self {
            instance,
            harness,
            port: local_port,
            screen,
            providers,
        })
    }

    /// Load whole workspace CRDT documents `(doc_id, automerge_bytes)` into this window's store,
    /// sync the instance, and exchange frames so the view reflects the live workspace state.
    ///
    /// # Errors
    /// A document does not decode as Automerge.
    pub fn hydrate_documents(&mut self, documents: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        self.hydrate_and_forget(documents, &[])
    }

    /// Load workspace CRDT documents `(doc_id, automerge_bytes)` and forget any previously
    /// hydrated document ids withdrawn by an authoritative refresh (such as access revocation).
    ///
    /// # Errors
    /// A document does not decode as Automerge.
    pub fn hydrate_and_forget(
        &mut self,
        documents: Vec<(String, Vec<u8>)>,
        forget: &[String],
    ) -> Result<(), String> {
        let mut gone_ids = Vec::new();
        for doc in forget {
            if let Some(held) = tilolang_tilo::resources::Port::held(&*self.port, doc) {
                gone_ids.extend(held.into_iter().map(|(_, id)| id));
            }
        }
        let doc_ids: Vec<String> = documents.iter().map(|(id, _)| id.clone()).collect();
        self.port.forget_documents(forget);
        self.port.take_documents(documents)?;
        let mut present_ids = Vec::new();
        for doc in &doc_ids {
            if let Some(held) = tilolang_tilo::resources::Port::held(&*self.port, doc) {
                present_ids.extend(held.into_iter().map(|(_, id)| id));
            }
        }
        if !present_ids.is_empty() {
            let present_set: std::collections::BTreeSet<&str> =
                present_ids.iter().map(String::as_str).collect();
            gone_ids.retain(|id| !present_set.contains(id.as_str()));
        }
        self.instance.store_moved();
        self.instance.mark_resources_gone(&gone_ids, &present_ids);
        self.instance.sync();
        self.exchange();
        Ok(())
    }

    /// Stage a live platform-service reading (e.g. `tilo.models`, `device.apps`,
    /// `device.devices`, `device.overlays`, `device.search`, `device.live`) into this window's
    /// runtime and re-exchange frames so views that read it update immediately.
    ///
    /// # Errors
    /// `resource` is not a declared platform root or `reading_json` does not decode for it.
    pub fn set_reading(&mut self, resource: &str, reading_json: &str) -> Result<(), String> {
        let target = services::reading_target(resource)
            .ok_or_else(|| format!("`{resource}` is not a declared platform root"))?;
        let Some(host) = self.instance.host() else {
            return Err("window has no tilolang host".into());
        };
        host.runtime()
            .set_reading(&target, reading_json)
            .map_err(|error| format!("`{resource}` reading rejected: {error}"))?;
        self.instance.sync();
        self.exchange();
        Ok(())
    }

    /// The view states the window was staged at (`--state`) and never read: what a check asked
    /// the window to stand on and the window did not, so the picture it took is not the one it
    /// asked for.
    #[must_use]
    pub fn unread_states(&self) -> Vec<String> {
        self.instance.unread_states()
    }

    /// Whether the app's view fills a whole screen (`screen "Lock screen"`): the window was laid
    /// at the display's full size, with no app-window frame and no window bar.
    #[must_use]
    pub fn is_screen(&self) -> bool {
        self.screen
    }

    /// The app window's half of the window.
    pub fn app_window(&mut self) -> Option<&mut AppWindow> {
        self.harness
            .root_widget_mut()
            .as_any_mut()?
            .downcast_mut::<AppWindow>()
    }

    /// The app window's half of the window, to read what it holds without changing it.
    #[must_use]
    pub fn app_window_ref(&self) -> Option<&AppWindow> {
        self.harness
            .root_widget()
            .as_any()?
            .downcast_ref::<AppWindow>()
    }

    /// Hand the app window to `change`, which says whether it changed what the window shows:
    /// only then is the tree laid out again, so an exchange that brought nothing does no work.
    pub fn change_app_window(&mut self, change: impl FnOnce(&mut AppWindow) -> bool) -> bool {
        self.harness.change_root(|root| {
            root.as_any_mut()
                .and_then(|any| any.downcast_mut::<AppWindow>())
                .is_some_and(change)
        })
    }

    /// Let the window and its instance answer each other until neither has more to say, laying the
    /// window out after each answer.
    pub fn exchange(&mut self) {
        for _ in 0..EXCHANGES {
            // What a provider published since a control changed it is what the window reads.
            if let Err(why) = take_in(self.providers.as_ref(), &self.instance) {
                eprintln!("tilolang: a provider beside the window: {why}");
            }
            self.instance.settle_pending();
            self.change_app_window(AppWindow::flush);
            let moved = self.instance.update();
            let received = self.change_app_window(AppWindow::receive);
            let owing =
                self.app_window_ref().is_some_and(AppWindow::owes) || self.instance.pending();
            if !moved && !received && !owing {
                break;
            }
            self.harness.relayout();
        }
    }
}

/// An app's `Instance` connected directly to the transport-agnostic `tilo_render_protocol::patch`
/// endpoint (`window_end`), with NO native `AppWindow`, NO `Driver`, NO Taffy, and NO Vello.
///
/// Platform-native UI renderers (such as `tilolang-web`'s direct HTML/CSS renderer, or a future
/// Android Compose renderer) read `ToUi` component trees and patches directly from `window_end`
/// and send `ToApp` events back.
pub struct ProtocolWindow {
    pub instance: Instance,
    pub window_end: tilo_render_protocol::patch::local::End,
    pub port: Rc<tilolang_tilo::resources::LocalPort>,
    pub screen: bool,
    providers: Option<services::Providers>,
}

impl ProtocolWindow {
    /// Open `app` of `packages` directly over the component patch protocol.
    ///
    /// # Errors
    /// Same failure cases as [`Window::open`], without native widget/layout validation.
    pub fn open(app: &str, packages: &Rc<Packages>, opening: Opening<'_>) -> Result<Self, String> {
        let part = part_to_open(app, packages)?;
        let Opening {
            root,
            scenario,
            me,
            link_home,
            seed,
            costs,
            states,
            open,
            link,
            clock,
            ..
        } = opening;
        let (app_end, window_end) = pair();
        let names = Rc::new(Me {
            id: me.0.to_owned(),
            name: me.1.to_owned(),
        });
        let local_port = Rc::new(tilolang_tilo::resources::LocalPort::in_memory().named(app));
        let store = tilolang_tilo::resources::ResourceStore::new(
            Rc::clone(&local_port) as Rc<dyn tilolang_tilo::resources::Port>
        );
        let mut instance = Instance::new(
            Config {
                app: app.to_owned(),
                me: me.0.into(),
                mode: Mode::Live,
                device: None,
                store,
                root,
                sink: Some(Box::new(tilolang_tilo::runtime::MemorySink::new())),
                link_home,
            },
            Rc::clone(packages) as Rc<dyn Platform>,
            names,
            Box::new(app_end),
        );
        instance.open_with_states(states.to_vec());
        if part.is_some() {
            instance.without_root();
        }
        let staged_first = scenario.is_some() && part.is_none();
        if staged_first {
            instance.without_window();
        }
        hold_the_clock(&mut instance, clock);
        instance.sync();
        let providers = packages.served(app)?;
        if let (Some(providers), Some(host)) = (&providers, instance.host()) {
            host.runtime().set_foreign_invoker(providers.clone());
        }
        instance.settle_pending();
        if let Some((view, target)) = &part {
            open_part(&mut instance, app, view, target)?;
        }
        if let Some(why) = instance.take_open_failure() {
            return Err(format!("the app's window did not open: {why}"));
        }
        if !staged_first
            && costs
            && let Some(host) = instance.host()
        {
            host.runtime().record_costs(true);
        }
        fill_and_open(
            &mut instance,
            app,
            packages,
            providers.as_ref(),
            scenario,
            seed,
            (part.is_none(), costs),
            staged_first,
        )?;
        if let Some(opened) = open {
            opened_file(&mut instance, app, packages, me.0, opened)?;
        }
        if let Some(link) = link {
            opened_link(&mut instance, app, me.0, link)?;
        }
        instance.update();
        let screen = match &part {
            Some((view, _)) => view_is_a_screen(packages, app, view),
            None => instance.opens_a_screen(),
        };
        Ok(Self {
            instance,
            window_end,
            port: local_port,
            screen,
            providers,
        })
    }

    /// Take in any updated provider readings and settle/update the instance.
    pub fn step(&mut self) -> bool {
        if let Err(why) = take_in(self.providers.as_ref(), &self.instance) {
            eprintln!("tilolang: a provider beside the window: {why}");
        }
        self.instance.settle_pending();
        self.instance.update()
    }

    /// Load whole workspace CRDT documents `(doc_id, automerge_bytes)` into this window's store.
    pub fn hydrate_documents(&mut self, documents: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        self.hydrate_and_forget(documents, &[])
    }

    /// Load whole workspace CRDT documents `(doc_id, automerge_bytes)` and forget any previously
    /// hydrated document ids withdrawn by an authoritative refresh (preserving local drafts and
    /// personal roots that were never in `forget`).
    pub fn hydrate_and_forget(
        &mut self,
        documents: Vec<(String, Vec<u8>)>,
        forget: &[String],
    ) -> Result<(), String> {
        let mut gone_ids = Vec::new();
        for doc in forget {
            if let Some(held) = tilolang_tilo::resources::Port::held(&*self.port, doc) {
                gone_ids.extend(held.into_iter().map(|(_, id)| id));
            }
        }
        let doc_ids: Vec<String> = documents.iter().map(|(id, _)| id.clone()).collect();
        self.port.forget_documents(forget);
        self.port.take_documents(documents)?;
        let mut present_ids = Vec::new();
        for doc in &doc_ids {
            if let Some(held) = tilolang_tilo::resources::Port::held(&*self.port, doc) {
                present_ids.extend(held.into_iter().map(|(_, id)| id));
            }
        }
        if !present_ids.is_empty() {
            let present_set: std::collections::BTreeSet<&str> =
                present_ids.iter().map(String::as_str).collect();
            gone_ids.retain(|id| !present_set.contains(id.as_str()));
        }
        self.instance.store_moved();
        self.instance.mark_resources_gone(&gone_ids, &present_ids);
        self.instance.sync();
        let _ = self.step();
        Ok(())
    }

    /// Stage a live platform-service reading into this window's runtime.
    /// Passing `"null"` or empty JSON clears an invalid/absent/refused reading so stale state
    /// never persists across failed reloads.
    pub fn set_reading(&mut self, resource: &str, reading_json: &str) -> Result<(), String> {
        let Some(host) = self.instance.host() else {
            return Err("window has no tilolang host".into());
        };
        let trimmed = reading_json.trim();
        let clear = trimmed.is_empty() || trimmed == "null";
        if resource == "workspace/members" {
            if clear {
                host.clear_member_reading();
            } else {
                let content: serde_json::Value = serde_json::from_str(trimmed)
                    .map_err(|error| format!("`{resource}` reading rejected: {error}"))?;
                if content.is_null()
                    || content.get("absent").and_then(serde_json::Value::as_bool) == Some(true)
                {
                    host.clear_member_reading();
                } else {
                    host.serve_member_reading(&content);
                }
            }
            self.instance.sync();
            let _ = self.step();
            return Ok(());
        }
        let target = services::reading_target(resource)
            .ok_or_else(|| format!("`{resource}` is not a declared platform root"))?;
        if clear {
            let _ = host.runtime().set_absent(&target);
        } else {
            host.runtime()
                .set_reading(&target, trimmed)
                .map_err(|error| format!("`{resource}` reading rejected: {error}"))?;
        }
        self.instance.sync();
        let _ = self.step();
        Ok(())
    }
}

/// Fill `instance`'s workspace — its roots, its seed and its scenario — and open its root on what
/// they wrote. A scenario that writes the window's own state (the folder it stands in, what is
/// chosen there) is staged before the root opens, so what opening the root does reads it; the
/// root then opens where the scenario put it, never on the empty state its opening made first.
/// `roots` makes the package's roots, `costs` counts the opening from the frame it opens on, and
/// `staged_first` held the root back until the scenario ran.
fn fill_and_open(
    instance: &mut Instance,
    app: &str,
    packages: &Packages,
    providers: Option<&services::Providers>,
    scenario: Option<&str>,
    seed: usize,
    (roots, costs): (bool, bool),
    staged_first: bool,
) -> Result<(), String> {
    if roots {
        make_roots(instance, app)?;
    }
    if seed > 0
        && let Some(host) = instance.host()
    {
        tilolang_tilo::seed::seed(&host, app, seed, &packages.now())?;
    }
    instance.commit_planned();
    // Its sample data is what the scenario writes without a time of its own, and what it dates is
    // the story it tells.
    if let Some(scenario) = scenario {
        instance.stage_story(scenario)?;
    }
    take_in(providers, instance)?;
    if staged_first {
        // Counted from the first frame: a workspace's opening is what it costs to open.
        if costs && let Some(host) = instance.host() {
            host.runtime().record_costs(true);
        }
        instance.open_to_read();
        if let Some(why) = instance.take_open_failure() {
            return Err(format!("the app's window did not open: {why}"));
        }
    }
    Ok(())
}

/// Hand `instance` what its providers published since their last calls.
fn take_in(providers: Option<&services::Providers>, instance: &Instance) -> Result<(), String> {
    match (providers, instance.host()) {
        (Some(providers), Some(host)) => providers.take_in(&host),
        _ => Ok(()),
    }
}

/// Run the action `app`'s package declares for `opened`'s kind, on the root it opens into, with
/// the same `File` a chooser gives it: the page keeps the bytes in its own content store, and
/// what the action made opens in the window. One path for a page and a device, which the native
/// host runs from the launch it was started with.
fn opened_file(
    instance: &mut Instance,
    app: &str,
    packages: &Packages,
    person: &str,
    opened: OpenedFile<'_>,
) -> Result<(), String> {
    let file = packages.keep_content(opened.name, opened.media, opened.bytes)?;
    let (action, root) = {
        let host = instance
            .host()
            .ok_or_else(|| "the app has not started".to_owned())?;
        let package = host
            .package(app)
            .ok_or_else(|| format!("`{app}` is not loaded"))?;
        let action =
            tilolang_tilo::meta::action_opening(&package.meta, Some(opened.name), opened.media)
                .cloned()
                .ok_or_else(|| format!("`{app}` does not open `{}`", opened.name))?;
        let target = tilolang_tilo::meta::opening_root(&package.meta, &action)
            .ok_or_else(|| format!("`{app}` opens files into no root"))?;
        let root = host
            .root_resource(app, &target.id)
            .map_err(|error| error.to_string())?;
        (action.id, root)
    };
    invoke_opened(instance, app, person, &action, &root, Opened::File(file))
}

/// Run `app`'s `open-link` with `link`: the video, page or package a link names opens, as a
/// shell hands the link to the app.
fn opened_link(instance: &mut Instance, app: &str, person: &str, link: &str) -> Result<(), String> {
    let (action, root) = {
        let host = instance
            .host()
            .ok_or_else(|| "the app has not started".to_owned())?;
        let package = host
            .package(app)
            .ok_or_else(|| format!("`{app}` is not loaded"))?;
        let (target, action) = tilolang_tilo::meta::open_link(&package.meta)
            .ok_or_else(|| format!("`{app}` does not open links"))?;
        let root = host
            .root_resource(app, &target.id)
            .map_err(|error| error.to_string())?;
        (action.id.clone(), root)
    };
    invoke_opened(instance, app, person, &action, &root, Opened::Link(link))
}

/// What an app is opened with.
enum Opened<'a> {
    File(tilolang_tilo::runtime::blob::FileValue),
    Link(&'a str),
}

/// Invoke `action` on `root` with what the app is opened with, and open what it made in the
/// window.
fn invoke_opened(
    instance: &mut Instance,
    app: &str,
    person: &str,
    action: &str,
    root: &tilolang_tilo::runtime::ResourceRef,
    opened: Opened<'_>,
) -> Result<(), String> {
    let host = instance
        .host()
        .ok_or_else(|| "the app has not started".to_owned())?;
    let actor = Actor::Member(MemberId::person(person));
    let argument = match opened {
        Opened::File(file) => Value::file(file),
        Opened::Link(link) => Value::text(link),
    };
    match host
        .runtime()
        .invoke_action(&actor, (action, vec![Value::resource(root), argument]))
    {
        Ok(InvokeOutcome::Done(Value::Ref(made))) => {
            let made = Rc::unwrap_or_clone(made.target);
            instance.opens_what_it_made(
                0,
                tilolang_tilo::naming::resource_id(app, &made.id_string()),
            );
            Ok(())
        }
        // An action that made no resource, and one that waits on another app or a person, which
        // answers nobody here.
        Ok(InvokeOutcome::Done(_) | InvokeOutcome::Asked(_)) => Ok(()),
        Ok(other) => Err(format!("the app was not opened: {other:?}")),
        Err(error) => Err(error.to_string()),
    }
}

/// The package's own root resources — every layer it has (the shell's `Shell` beside its layout)
/// and a person's record kept beside them (`root shell: Shell`) — made with what each starts
/// with, as the live session does when it loads the package: a scenario that seeds another layer
/// than the one laid out shows them.
fn make_roots(instance: &Instance, app: &str) -> Result<(), String> {
    let Some(host) = instance.host() else {
        return Ok(());
    };
    let meta = host.package(app).map(|package| package.meta);
    let roots = meta.iter().flat_map(|meta| {
        meta.roots
            .iter()
            .cloned()
            .chain(meta.named_roots.iter().map(|root| root.ty.clone()))
    });
    for ty in roots {
        host.root_resource(app, &ty)
            .map_err(|error| format!("a root could not be made: {error}"))?;
    }
    Ok(())
}

/// The names a window shows people by before its host reads the workspace's members: the person
/// it opens as by the name they go by, everyone else as the installed catalogue names them.
struct Me {
    id: String,
    name: String,
}

impl tilolang_tilo::runtime::NameHost for Me {
    fn name(&self, who: &Actor) -> Option<String> {
        if who.person_id() == Some(self.id.as_str()) {
            return Some(self.name.clone());
        }
        tilolang_tilo::names::installed(who)
    }
}

/// Whether the view `view` (an id or a declared name) of `app` fills a whole screen (`screen
/// "Lock screen"`): a host lays it at the display's full size, with no app-window frame.
fn view_is_a_screen(packages: &Packages, app: &str, view: &str) -> bool {
    packages
        .compiled
        .iter()
        .map(|package| &package.meta)
        .find(|meta| meta.app == app)
        .and_then(|meta| {
            meta.views
                .iter()
                .find(|declared| declared.id == view || declared.name == view)
        })
        .is_some_and(tilolang_tilo::tilolang::meta::ViewMeta::is_screen)
}

/// What a window of `app` opens on when the package declares no root: a package with none
/// publishes views a host draws over another app's state, as the session draws the on-screen
/// keyboard over its `keyboard` resource. The page is that host, and draws the package's first
/// such view over the same resource, which reads here as its type starts. `None` for an app with
/// a root.
fn part_to_open(
    app: &str,
    packages: &Packages,
) -> Result<Option<(String, tilolang_tilo::runtime::ResourceRef)>, String> {
    match packages
        .compiled
        .iter()
        .map(|package| &package.meta)
        .find(|meta| meta.app == app)
    {
        Some(meta) if meta.roots.is_empty() => part_of(meta).map(Some).ok_or_else(|| {
            format!(
                "{app} declares no root, and no view over another app's state a host could draw"
            )
        }),
        _ => Ok(None),
    }
}

/// Open `view` of `app` over `target`, as the session opens a part, over what the session hands
/// the part when it shows it: the keyboard shown over a text field, setup at its first run.
fn open_part(
    instance: &mut Instance,
    app: &str,
    view: &str,
    target: &tilolang_tilo::runtime::ResourceRef,
) -> Result<(), String> {
    let shown = if app == tilolang_tilo::keyboard::KEYBOARD_APP {
        Some(tilolang_tilo::keyboard::SHOWN_OVER_TEXT)
    } else if app == tilolang_tilo::onboarding::SETUP_APP {
        Some(tilolang_tilo::onboarding::FIRST_RUN)
    } else {
        None
    };
    if let Some(reading) = shown
        && let Some(host) = instance.host()
    {
        host.runtime()
            .set_reading(target, reading)
            .map_err(|error| format!("{app}'s part reads nothing: {error}"))?;
    }
    instance.open_with(&tilolang_tilo::instance::wire::resource(target), view);
    if instance.detail_target().is_none() {
        return Err(format!("{app}'s view over `{}` did not run", target.doc));
    }
    Ok(())
}

/// The view a host draws of a package with no root, and the resource it draws it over: the first
/// view the package declares over one resource of another app (`view keyboard(k:
/// session.Keyboard)`), over the resource that app publishes of that type, as the session
/// publishes its `keyboard` and its `setup`. The id is the platform root's where the type is one,
/// else the type's kind, which is the id the session publishes a part's resource under.
fn part_of(
    meta: &tilolang_tilo::tilolang::PackageMeta,
) -> Option<(String, tilolang_tilo::runtime::ResourceRef)> {
    use tilolang_tilo::runtime::meta::{Ty, parse_ty};
    meta.views
        .iter()
        .filter(|view| view.presents.is_none() && view.row_of.is_none())
        .find_map(|view| {
            let [param] = view.params.as_slice() else {
                return None;
            };
            let Ok(Ty::Record(key)) = parse_ty(&param.ty, &meta.app) else {
                return None;
            };
            if key.app == meta.app {
                return None;
            }
            let ty = format!("{}#{}", key.app, key.name);
            let id = tilolang_tilo::platform::platform_roots()
                .into_iter()
                .find(|(_, root)| *root == ty)
                .map_or_else(|| kind_of(&key.name), |(published, _)| published);
            let target = tilolang_tilo::runtime::ResourceRef::parse_id(&id, ty)?;
            Some((view.id.clone(), target))
        })
}

/// The kind a published type's name is read from (`Setup` from `setup`, `TapOffset` from
/// `tap-offset`): [`tilolang_tilo::catalogue::kind_type_name`] the other way.
fn kind_of(name: &str) -> String {
    let mut kind = String::new();
    for (at, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if at > 0 {
                kind.push('-');
            }
            kind.extend(c.to_lowercase());
        } else {
            kind.push(c);
        }
    }
    kind
}
