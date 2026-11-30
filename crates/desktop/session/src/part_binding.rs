//! The session puts up what draws the shell's window menu part: the view the
//! person bound to it, a tilolang package run here or a program of its own,
//! and serves what that view asks through the session's API.

use tilo_actions::ActionAddress;

use crate::Error;
use crate::{Session, parts, surfaces};

impl Session {
    /// Put up the view that draws the shell's window menu, and show it while
    /// the reading says a menu is up: the view the person bound to the part,
    /// or the one the session ships with. Many a machine has no such view
    /// installed, or another one bound in its place: the menu is a reading
    /// either way, and this only puts it on the screen.
    ///
    /// The view runs for the session's life, placement hidden over the shell
    /// between openings: an app takes a moment to start and connect, and a
    /// menu that waits for that is a menu the person pressed for and did not
    /// see. Showing the surface it already stands on costs no start.
    ///
    /// A binding whose app is a tilolang package runs here, over the reading
    /// the session publishes for the part; any other is a program of its own.
    ///
    /// Rebinding the part starts the view bound to it now, on the next pass,
    /// hidden or over the reading it already drew.
    pub(crate) fn follow_window_menu(&mut self) {
        use parts::{Mount, View};

        /// The view's surface name, whatever view draws it.
        const VIEW: &str = crate::shell::state::WINDOW_MENU_PART;
        /// The app whose view the session shows the menu through until the person binds another:
        /// the shell's own `window_menu`, over the reading `desktop:window-menu` publishes.
        const SHIPPED: (&str, &str) = ("so.tilo.shell", "window_menu");
        // What the catalogue says cannot run now, to every view the session runs here: a part's
        // Delete stands disabled with its reason, as the same control does in the shell.
        self.part_views
            .follow_availability(&self.shared.services.borrow());
        // Nothing to draw or to watch until the session publishes the menu.
        let Some(reading) = self.read(crate::shell::state::WINDOW_MENU) else {
            return;
        };
        let for_a_window = reading.get("tab").is_some_and(|tab| !tab.is_null());
        let has_rows = reading
            .get("rows")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|rows| !rows.is_empty());
        // A menu belongs to its window: one the reading holds for a window that is gone — closed
        // under it, or offering nothing any more — closes, as it does when its row is chosen,
        // rather than placement over the shell with nothing to say and holding the keyboard.
        if for_a_window && !has_rows {
            self.close_window_menu();
        }
        let up = for_a_window && has_rows;
        // The view drawing the part is a program of its own, and one can end: a record of it that
        // outlives the process would leave the next menu up with nobody to draw it.
        if self.parts.running(VIEW).is_some() && !self.part_view_runs(VIEW) {
            self.parts.forget(VIEW);
        }
        // The view is put up once, with the session, and shown or hidden as the reading opens and
        // closes the menu. One that ended is started again when a menu next opens, rather than on
        // every pass of a menu that is down: an app that will not stay up then costs one start an
        // opening, and not the session.
        if up || !self.parts.stood(VIEW) {
            let settings = self.read(parts::BINDINGS);
            match self.parts.follow(VIEW, SHIPPED, settings.as_ref()) {
                Mount::Nothing => {}
                Mount::Stop => self.stop_part_view(VIEW),
                Mount::Start { view, restart } => {
                    if restart {
                        // The person bound another view: the one that drew the part goes before the
                        // new one takes it.
                        self.stop_part_view(VIEW);
                    }
                    match view {
                        View::Program(program) => self.start_program_part(VIEW, program, restart),
                        View::Package { dir, app, view } => {
                            self.start_package_part(VIEW, dir, app, view, Some(&reading));
                        }
                    }
                }
            }
        }
        // What the view reads is what the session publishes for the part now.
        if self.part_views.running(VIEW) {
            self.part_views.publish(VIEW, &reading);
        }
        // The view stands over the shell only while the reading says a menu is up: hidden, its
        // surface draws nothing, takes no input and keeps no room, and the opening that shows it
        // costs nothing.
        let namespace = surfaces::namespace(VIEW);
        // It covers the display the menu was opened on, and the reading's anchor is on that display.
        if up
            && let Some(placement) = self
                .shared
                .overlays
                .place(tilo_session_core::desktop::overlays::Part::WindowMenu)
        {
            self.stand_layer(&namespace, &placement);
        }
        if self.compositor.layer_shown(&namespace) != Some(up) {
            if !up {
                // The keys go back to where the person was typing as the menu goes.
                self.compositor.return_layer_keyboard(&namespace);
            }
            self.compositor.show_layer(&namespace, up);
        }
        // An open menu takes the keys: typing narrows its rows and Enter chooses one, and none of
        // it reaches the window under the menu. A view still starting takes them once it stands.
        if up {
            self.compositor.lend_layer_keyboard(&namespace);
        }
    }

    /// Start the program `program` that draws `part` , over what lies under it.
    fn start_program_part(&mut self, part: &str, program: std::path::PathBuf, restart: bool) {
        if restart {
            self.surfaces.stop(part);
        }
        let surface = surfaces::Surface::new(part, program)
            .layer(surfaces::Layer::Overlay)
            .anchor(
                surfaces::Anchor::TOP
                    | surfaces::Anchor::BOTTOM
                    | surfaces::Anchor::LEFT
                    | surfaces::Anchor::RIGHT,
            )
            .keyboard(surfaces::Keyboard::OnDemand);
        if let Err(error) = self.start_surface(&surface) {
            tracing::warn!(%error, "the window menu view did not start");
            if let Some(tried) = self.parts.running(part).cloned() {
                self.parts.failed(part, tried);
            }
        }
    }

    /// Whether something draws `part` now: the program the session started for it, or the package
    /// view running here.
    fn part_view_runs(&self, part: &str) -> bool {
        self.surfaces.running(part) || self.part_views.running(part)
    }

    /// Close the window menu through the verb it publishes: the same path a press outside the menu
    /// and the person's own Escape take.
    fn close_window_menu(&mut self) {
        if let Err(error) = self.invoke(
            crate::shell::state::WINDOW_MENU,
            "close",
            &serde_json::Map::new(),
        ) {
            tracing::warn!(%error, "a menu left up for a window that is gone was not closed");
        }
    }

    /// Run the view `view` of the tilolang package in `dir` for `part` , over the reading the
    /// session publishes for it now. A package that is no view for the part leaves it to the view
    /// the session ships with.
    pub(crate) fn start_package_part(
        &mut self,
        part: &'static str,
        dir: std::path::PathBuf,
        app: String,
        view: String,
        reading: Option<&serde_json::Value>,
    ) {
        let (Some(state), Some(reading)) = (parts::surface(part), reading) else {
            tracing::warn!(part, "the part has no state for a view of it to read");
            return;
        };
        let spec = crate::platform::surfaces::part_view::Spec {
            app,
            view,
            dir,
            root: None,
            surface: state,
        };
        let waker = std::sync::Arc::new({
            let wake = self.compositor.waker_named("part view");
            move || wake.wake_by_ref()
        });
        let person = self.shared.person.clone();
        let result = self.part_views.start(
            part,
            &spec,
            &person,
            &reading.to_string(),
            waker,
            &mut self.compositor,
        );
        match result {
            Ok(()) => {
                tracing::info!(part, app = %spec.app, "a tilolang view draws the part");
            }
            Err(why) => {
                tracing::warn!(part, app = %spec.app, %why, "the view bound to the part did not start");
                if let Some(tried) = self.parts.running(part).cloned() {
                    self.parts.failed(part, tried);
                }
            }
        }
    }

    /// Stop what draws `part` , whichever kind of view it is.
    pub(crate) fn stop_part_view(&mut self, part: &str) {
        self.part_views.stop(part);
        self.surfaces.stop(part);
    }

    /// A press away from what a part's tilolang view drew closes the part, as a press outside a
    /// menu does, and what else the view asked runs through the session's API.
    pub(crate) fn follow_part_views(&mut self) -> Result<(), Error> {
        /// The one part a person can bind a view to today.
        const VIEW: &str = crate::shell::state::WINDOW_MENU_PART;
        let Some(state) = parts::surface(VIEW) else {
            return Ok(());
        };
        if self.part_views.take_pressed_outside(VIEW) {
            // The part's own verb, through the same API the view's presses go through.
            if let Err(error) = self.invoke(&state.id, "close", &serde_json::Map::new()) {
                tracing::warn!(%error, "a press outside the part's view did not close it");
            }
            return Ok(());
        }
        if !self.part_views.has_asks(VIEW) {
            return Ok(());
        }
        let published = &self.shared.published;
        self.part_views.serve(VIEW, |ask| {
            let arguments: serde_json::Map<String, serde_json::Value> = ask
                .arguments
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            published
                .invoke(
                    &ActionAddress::new(&ask.resource, &ask.action),
                    &arguments,
                    &mut tilo_session_core::surfaces::Look::none(),
                )
                .map(drop)
                .map_err(|error| error.to_string())
        });
        // What the view asked may have asked the session in turn.
        self.settle()?;
        Ok(())
    }

    /// Where the control the part's view shows as `name` stands, logical `(x, y, w, h)` : what a
    /// test presses it by, and where the person's press on it lands.
    #[must_use]
    pub fn part_control(&self, part: &str, name: &str) -> Option<(f64, f64, f64, f64)> {
        self.part_views.control(part, name)
    }

    /// What the part's view says, as assistive technology hears it: the labels of what it draws.
    #[must_use]
    pub fn part_labels(&self, part: &str) -> Vec<String> {
        self.part_views.labels(part)
    }
}
