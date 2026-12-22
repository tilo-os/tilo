//! The part as a shell surface: the layers it lays out, the pixels it shows of
//! the windows over it, and the material it records for the compositor to fill in below.

use tilo_session_core::surface::Scroll;

use super::{
    CursorIcon, KeyClaim, Origin, ShellPart, ShellSurface, SurfaceIme, SurfaceKey, SurfaceLayer,
    SurfaceTextInput, SwitcherKey,
};

impl ShellSurface for ShellPart {
    fn layers(&self) -> Vec<SurfaceLayer> {
        // Aside for a fullscreen window, the window has the whole display: not a row of the
        // bar's pixels stands over it.
        if self.hidden() {
            return Vec::new();
        }
        self.host.widgets.layers()
    }

    /// Shell menus lift their own ink over the clients in the wells. A shell surface
    /// (the overview, switcher or launcher) or question raises the entire part.
    fn below_windows(&self) -> bool {
        self.host.widgets.below_windows() && self.cover != super::Cover::Surface
    }

    /// The live pictures the part's views name: each window's own pixels, where the view would
    /// draw it, for the compositor to draw over the part ([`ShellPart::posed_pictures`]). A
    /// client's window is its live buffer; a window the shell draws itself is the picture the
    /// part rendered of it ([`ShellPart::render_drawn_pictures`]), and none until it has one.
    fn window_pictures(&self) -> Vec<tilo_session_core::surface::WindowPicture> {
        use tilo_session_core::surface::{PictureSource, WindowPicture};
        let posed = self.posed_pictures();
        let drawn = self.drawn_pictures.borrow();
        posed
            .into_iter()
            .filter_map(|posed| {
                let source = match posed.source {
                    super::Pictured::Client(window) => PictureSource::Client(window),
                    super::Pictured::Drawn => {
                        let picture = drawn.get(&posed.key)?;
                        PictureSource::Drawn {
                            frame: picture.frames.frame(),
                            size: picture.size,
                        }
                    }
                };
                Some(WindowPicture {
                    source,
                    rect: posed.rect,
                    opacity: posed.opacity,
                    clip: posed.clip,
                })
            })
            .collect()
    }

    fn claim_key(&mut self, key: &SurfaceKey, locked: bool, _inhibited: bool) -> KeyClaim {
        // A shell's overlays answer the keyboard: Alt+Tab walks the switcher, Enter goes there,
        // and Esc closes whatever surface is up. A locked session is not the shell's to answer.
        // A surface that asks about the field the person types in takes its own two keys, and the
        // field keeps every other.
        if !locked && self.answers_typing(key) {
            self.input = true;
            return KeyClaim::Take;
        }
        // A menu of the part's own view stands over the windows, its first row on the keyboard:
        // Escape is its way out, and the part takes it so the key reaches the menu rather than
        // the window behind it. The menu closes itself and lets the keyboard go back.
        if !locked && key.pressed && key.keysym == super::XKB_ESCAPE && self.menu_up() {
            self.input = true;
            return KeyClaim::Take;
        }
        if locked || self.up_keeps_typing() || self.switcher_key(key).is_none() {
            return KeyClaim::Pass;
        }
        self.input = true;
        KeyClaim::Take
    }

    fn accepts_pointer(&self, x: f64, y: f64) -> bool {
        if self.hidden() {
            return false;
        }
        // While a menu of the part's is up, a press anywhere over it is the part's: outside
        // the menu it closes it, as a press outside any menu does. The held Super's keys are a
        // picture over the windows, not one: a press there is the window's, so the shell takes
        // none of its display.
        if self.cover.captures()
            && !self.up_keeps_typing()
            && self.origin.borrow().link.surface() != tilo_session_core::shell::PEEK_SURFACE
            && let Some((_, (ox, oy, width, height))) = self.output
        {
            let (x, y) = (x - f64::from(ox), y - f64::from(oy));
            return x >= 0.0 && y >= 0.0 && x < f64::from(width) && y < f64::from(height);
        }
        self.host.widgets.accepts_pointer(x, y)
    }

    fn accepts_over_windows(&self, x: f64, y: f64) -> bool {
        if self.cover == super::Cover::Menu {
            return self.accepts_pointer(x, y);
        }
        !self.hidden() && self.host.widgets.banner_at(x, y)
    }

    fn pointer_motion(&mut self, x: f64, y: f64) {
        self.pointer = (x, y);
        self.host.widgets.pointer_motion(x, y);
        self.follow_lifted_float();
        if self.owes() {
            self.input = true;
        }
    }

    fn pointer_leave(&mut self) {
        self.host.widgets.pointer_leave();
        if self.owes() {
            self.input = true;
        }
    }

    fn pointer_button(&mut self, button: u32, pressed: bool) {
        self.input = true;
        self.took_press();
        if pressed {
            self.pressed_at = self.pointer;
            tilo_startup_metrics::pressed(std::time::Instant::now());
        }
        self.host.widgets.pointer_button(button, pressed);
    }

    /// The floating windows' cards, bar and body, which the part draws over the windows beneath
    /// them: those windows are drawn around a card and under its shadows, and a press on it is the
    /// part's.
    fn drawn_over_windows(&self) -> Vec<tilo_session_core::surface::WindowCover> {
        let (Some(desktop), Some((_, (ox, oy, width, height)))) = (&self.floats, &self.output)
        else {
            return Vec::new();
        };
        if self.hidden() {
            return Vec::new();
        }
        let display = ui::kurbo::Rect::new(
            f64::from(*ox),
            f64::from(*oy),
            f64::from(*ox) + f64::from(*width),
            f64::from(*oy) + f64::from(*height),
        );
        let theme = self.host.widgets.theme();
        desktop
            .float_covers()
            .into_iter()
            .filter(|(_, card)| display.contains(card.center()))
            .filter_map(|(tab, card)| {
                let radius = ui::widget::SurfaceLevel::Window
                    .radius(theme)
                    .min(card.height() / 2.0);
                Some(tilo_session_core::surface::WindowCover {
                    window: desktop.window_of_tab(tab)?,
                    rect: (
                        tilo_ui_base::num::i32_of_f64(card.x0.round()),
                        tilo_ui_base::num::i32_of_f64(card.y0.round()),
                        tilo_ui_base::num::i32_of_f64(card.width().round()).max(1),
                        tilo_ui_base::num::i32_of_f64(card.height().round()).max(1),
                    ),
                    shadows: tilo_ui_base::surface::floating_lift(theme)
                        .iter()
                        .map(|shadow| frame_of(shadow, radius))
                        .collect(),
                })
            })
            .collect()
    }

    /// A press landed somewhere else — a window over the shell, or another surface of the
    /// session's: the field the person left gives the keyboard up, so what they type next
    /// reaches whatever they pressed on. The shell keeps its record (what was typed stands);
    /// only the caret goes.
    fn pressed_elsewhere(&mut self, _x: f64, _y: f64) {
        self.input = true;
        self.host.widgets.clear_focus();
    }

    fn pointer_axis(&mut self, scroll: Scroll) {
        self.input = true;
        self.host.widgets.pointer_axis(scroll);
    }

    fn pointer_modifiers(&mut self, held: tilo_session_core::surface::KeyModifiers) {
        self.host.widgets.pointer_modifiers(held);
    }

    fn outputs_changed(&mut self, outputs: &[tilo_session_core::surface::SurfaceOutput]) {
        // A part not yet told which output it stands on covers all of them, the tightest
        // bounding box there is.
        if self.output.is_some() || self.retired() {
            return;
        }
        let Some((rect, scale)) = super::outputs_bounds(outputs) else {
            return;
        };
        self.output_scale = scale;
        self.output = Some((String::new(), rect));
        self.place();
    }

    fn wants_keyboard(&self) -> bool {
        // Setup over the desktop takes the keys that are its own: the shell's controls stay
        // behind it.
        if self.origin.borrow().link.sheet_up() {
            return false;
        }
        // A part that shows nothing (its display went, or a fullscreen window owns it) takes no
        // key: the part on a display still lit has the question or the field.
        if self.hidden() {
            return false;
        }
        // A sheet the shell draws on another display has the keys there: this part shows nothing
        // of it.
        if self.sheet_elsewhere() {
            return false;
        }
        // The held Super's keys are a picture the shell draws over the windows: they take no key,
        // so the window in front keeps the keyboard while they show and every chord it is holding
        // Super for still runs.
        if self.origin.borrow().link.surface() == tilo_session_core::shell::PEEK_SURFACE {
            return false;
        }
        // A surface that asks about the field the person types in leaves them the keyboard: it
        // claims its own two keys alone (`claim_key`).
        if self.up_keeps_typing() {
            return false;
        }
        // The shell under the windows takes the keys when one of its own controls put the caret
        // somewhere it answers: a field of the bar's, or a canvas's place, which pans with the
        // arrow keys (`ui.Map`). A shell with none leaves the keys to the window in front.
        //
        // It also takes them while the desktop's focus is its own (no window holds the
        // keyboard): an empty desktop's bar, dock and surfaces answer the person's keys, and a
        // direction they leave over hands the focus to a window.
        self.cover.captures()
            || self.text_input().is_some()
            || self.host.widgets.takes_keys()
            || (!self.hidden() && self.origin.borrow().link.on_seat())
    }

    /// A secret the shell shows (the PIN a receiver asks for, a password typed into a sheet)
    /// never reaches a screenshot, a recording or a share: every copy draws the part as the
    /// placeholder while it stands, and the person's own display keeps showing it.
    fn withholds_captures(&self) -> bool {
        ShellSurface::withholds_captures(&self.host.widgets)
    }

    /// The regions the shell's translucent material records: the compositor blurs what lies
    /// below the part there and hands it back ([`Self::set_backdrops`]), so a glass bar shows
    /// the wallpaper it stands on rather than its own ground.
    fn backdrops(&self) -> Vec<tilo_session_core::surface::BackdropRequest> {
        ShellSurface::backdrops(&self.host.widgets)
    }

    fn set_backdrops(&mut self, images: Vec<Option<tilo_session_core::surface::BackdropImage>>) {
        ShellSurface::set_backdrops(&mut self.host.widgets, images);
    }

    /// A field of the shell has the focus (the bar's search, a settings
    /// field): the input method composes into it.
    fn text_input(&self) -> Option<SurfaceTextInput> {
        (!self.hidden())
            .then(|| self.host.widgets.text_input())
            .flatten()
    }

    fn ime(&mut self, event: SurfaceIme) {
        self.input = true;
        self.host.widgets.ime(event);
    }

    fn key(&mut self, key: &SurfaceKey) {
        self.input = true;
        self.took_press();
        if key.pressed && !key.repeat {
            tilo_startup_metrics::pressed(key.at);
        }
        // Enter and Escape on a surface that keeps typing are its view's to answer.
        if self.answers_typing(key) {
            self.host.widgets.key(key);
            return;
        }
        let Some(action) = self.switcher_key(key) else {
            // A direction its views have no control left for is the desktop's: the focus leaves
            // the bar or dock for the window it points at. The desktop takes the ring away when
            // a window takes the focus; with none there, the shell keeps it.
            let handled = self.host.widgets.key_input(key);
            if !handled
                && let Some(step) = step_of(key)
                && let Some(leave) = &self.leave
            {
                leave(step);
            }
            return;
        };
        match action {
            SwitcherKey::Walk { back, app_scope } => {
                // Holding Alt opens it; a further Tab walks it on (and back with Shift).
                let steps = if back { -1 } else { 1 };
                let scope = if app_scope { "app" } else { "workspace" };
                self.ask(
                    "walk-switcher",
                    &[("steps", steps.into()), ("scope", scope.into())],
                );
            }
            SwitcherKey::Commit => self.ask("commit-switcher", &[]),
            SwitcherKey::Close => {
                let up = self.origin.borrow().link.surface();
                // On a notice, Escape is the view's Back to notifications.
                // Only an Escape it leaves over puts the centre away.
                if up == "centre" && self.host.widgets.key_input(key) {
                    return;
                }
                self.ask("close-surface", &[("part", up.into())]);
            }
        }
    }

    fn cursor(&self) -> CursorIcon {
        self.host.widgets.cursor()
    }

    fn next_deadline(&self) -> Option<std::time::Instant> {
        // What the window owes the app goes over before the part settles: it asks for the
        // frame that hands it over rather than sleeping on it.
        if self.owes() {
            return Some(std::time::Instant::now());
        }
        // A reading the session published that the part has not taken, or one the views wait
        // on that the session has not been asked for: the next frame takes it, or asks.
        if self.origin.borrow().due() || self.origin.borrow().link.wants() {
            return Some(std::time::Instant::now());
        }
        // A package a view read a type of and the session has not been asked for yet.
        if self.origin.borrow().link.wants_packages() {
            return Some(std::time::Instant::now());
        }
        // The session's own deadline (the switcher's panel coming up) is due as soon as it is.
        self.host
            .widgets
            .next_deadline()
            .into_iter()
            .chain(self.deadline)
            .chain(self.pictures_settle())
            .min()
    }

    fn set_frame_interval(&mut self, interval: std::time::Duration) {
        self.host.widgets.set_frame_interval(interval);
    }

    fn phase(&self) -> &'static str {
        "the shell part"
    }

    fn prepare_frame(&mut self) -> bool {
        // A full-screen presenter stands where the part would draw: the pictures it names hold
        // where they were, and go on from there once it leaves.
        if self.hidden() && self.held_at.get().is_none() {
            self.held_at.set(Some(tilo_ui_base::motion::frame_now()));
        }
        // What the views draw reads its pictures from the content the session lent, and the
        // pictures load on the toolkit's own threads: it is lent for the process, not this call.
        ui::lend_content(self.content.clone());
        let input = std::mem::take(&mut self.input);
        // A surface the shell shows, or a menu it opened, makes the part cover the outputs:
        // over them is what lets a press outside it close it.
        self.follow_cover();
        if input || self.due() {
            self.turn();
            tilo_startup_metrics::launch_present_phase("the shell's turn");
        }
        let mut drew = self.draw();
        tilo_startup_metrics::launch_present_phase("the shell's draw");
        // The frame's layout gave the views their space: the app hears of it now, so the next
        // frame shows what a view makes of the space it has, and a part nobody touches is told
        // it rather than waiting for the person's first press.
        if self.owes() && self.turn() {
            tilo_startup_metrics::launch_present_phase("the shell's turn for its space");
            drew |= self.draw();
            tilo_startup_metrics::launch_present_phase("the shell's draw of its space");
        }
        // The toolkit takes input in at its frame: what the person pressed reports there, and
        // the instance hears of it now rather than at the next input.
        if input {
            if self.owes() && self.turn() {
                drew |= self.draw();
            }
            // The toolkit took the input in: a menu the part opened, or a surface of the
            // shell's, may have opened or closed with it.
            self.follow_cover();
            if self.host.widgets.wants_frame() && self.draw() {
                drew = true;
            }
        }
        // The frame laid the style's own chrome out: the room it leaves the person's widgets is
        // measured from it and the views run once more with it, so a widget never stands under
        // the bar or the dock — not on a first frame, and not while either changes size. Only a
        // frame that drew can have moved the chrome: a pass that drew nothing reads no tree.
        if drew && self.measure_room() && self.turn() {
            tilo_startup_metrics::launch_present_phase("the shell's turn for its room");
            drew |= self.draw();
            tilo_startup_metrics::launch_present_phase("the shell's draw of its room");
        }
        // What the person's wheel or fingers asked of the row in front is the pan the desktop
        // keeps for it: the row they see and the pan beside the tree are one state.
        self.present_pan_asks();
        // The pictures of the windows the shell draws itself, as the views name them for this
        // frame: rendered before the compositor draws them.
        drew |= self.render_drawn_pictures();
        drew
    }
}

/// A picture a view names, posed for this frame: what it is of and where it is drawn.
pub(super) struct Posed {
    /// The window's key in the reading.
    pub(super) key: String,
    /// What draws its pixels.
    pub(super) source: super::Pictured,
    /// Where it is drawn, logical `(x, y, width, height)`.
    pub(super) rect: (f64, f64, f64, f64),
    /// How much of it shows, 0 to 1.
    pub(super) opacity: f32,
    /// What it may cover, logical `(x, y, width, height)`.
    pub(super) clip: Option<(f64, f64, f64, f64)>,
}

impl super::ShellPart {
    /// Whether a menu the part's own view shows is open over the windows.
    fn menu_up(&mut self) -> bool {
        self.host
            .widgets
            .host_mut()
            .root_widget()
            .modal_capture()
            .is_some()
    }

    /// The pictures the part's views name, each where the view would draw it this frame and what
    /// it is of. A part that draws nothing pictures nothing, and a picture never reaches past the
    /// part's own display.
    ///
    /// A window already standing on the desktop flies into the place a view gives it
    /// ([`PictureFlight`] on the view's motion, `Zoom::OVERVIEW`): the surface coming up shows
    /// the windows moving into it, as the desktop's own overview does, rather than them
    /// appearing in it.
    #[expect(
        clippy::too_many_lines,
        reason = "the pictures and the flight that carries them are read in one pass, so a frame \
                  never sees one without the other"
    )]
    pub(super) fn posed_pictures(&self) -> Vec<Posed> {
        use tilo_ui_base::motion::{Direction, MotionValue, Zoom};
        use tilo_ui_base::tokens::MotionSource;
        use ui::kurbo::Rect;

        let Some((previews, windows)) = self.previews.as_ref() else {
            // No view names a picture: the surface is gone, and the flight is over.
            self.pictures.borrow_mut().clear();
            self.drawn_pictures.borrow_mut().clear();
            self.flight.set(1.0);
            self.held_at.set(None);
            return Vec::new();
        };
        if self.hidden() {
            // A full-screen presenter stands where the part would draw: nothing of the flight
            // moves meanwhile, and it goes on from where it was once the presenter leaves.
            if self.held_at.get().is_none() {
                self.held_at.set(Some(tilo_ui_base::motion::frame_now()));
            }
            return Vec::new();
        }
        let placement = self.host.widgets.placement();
        let (ox, oy) = placement.origin;
        let display = (
            f64::from(ox),
            f64::from(oy),
            f64::from(placement.size.0),
            f64::from(placement.size.1),
        );
        let motion = self.host.widgets.theme().motion();
        let now = tilo_ui_base::motion::frame_now();
        let input = tilo_ui_base::motion::recent_input(now).unwrap_or(MotionSource::Action);
        let named = previews.pictures();
        let mut flights = self.pictures.borrow_mut();
        // What was held while a presenter stood over the part starts from where it stopped.
        if let Some(held) = self.held_at.take() {
            let by = now.saturating_duration_since(held);
            for flight in flights.values_mut() {
                flight.rect.defer(by);
                flight.reveal.defer(by);
                flight.progress.defer(by);
            }
        }
        // A picture no view names any more goes: it has left the surface that showed it.
        flights.retain(|key, _| named.contains_key(key));
        let mut out = Vec::with_capacity(named.len());
        for (key, rect) in named {
            let Some(source) = self.source_of(&key, windows(&key)) else {
                continue;
            };
            let rest = Rect::new(
                f64::from(ox) + rect.x0,
                f64::from(oy) + rect.y0,
                f64::from(ox) + rect.x1,
                f64::from(oy) + rect.y1,
            );
            if rest.width() <= 0.0 || rest.height() <= 0.0 {
                continue;
            }
            if previews.follows_tile(&key) {
                // WindowFrame owns the departure. The dock is already moving
                // each frame and the compositor must follow its exact bounds.
                flights.remove(&key);
                out.push(Posed {
                    key,
                    source,
                    rect: (rest.x0, rest.y0, rest.width(), rest.height()),
                    opacity: 1.0,
                    clip: Some(display),
                });
                continue;
            }
            let flight = flights.entry(key.clone()).or_insert_with(|| {
                // It comes from where its window stands on the display, in the compositor's own
                // coordinates, as the place it rests at is too. A window with no place on screen
                // (another strip, another display), and every window under reduced motion, stays
                // where its card rests and comes in there.
                let place = match source {
                    super::Pictured::Client(window) => self.window_places.get(&window).copied(),
                    super::Pictured::Drawn => self.drawn.standing(&key).map(|stood| {
                        ui::kurbo::Affine::translate((f64::from(ox), f64::from(oy)))
                            .transform_rect_bbox(stood)
                    }),
                };
                let flies = place.is_some() && !motion.reduced();
                let from = if flies { place.unwrap_or(rest) } else { rest };
                let timing = if flies {
                    Zoom::timing(from, rest, Direction::Enter, motion, input)
                } else {
                    tilo_ui_base::motion::Timing::Instant
                };
                let mut carrying = MotionValue::new(from);
                carrying.set(rest, timing, now);
                let mut reveal = MotionValue::new(if flies { 1.0 } else { 0.0 });
                // What comes in where it rests fades: its change is opacity alone.
                let fade = Zoom::timing(rest, rest, Direction::Enter, motion, input);
                reveal.set(1.0, fade, now);
                let mut progress = MotionValue::new(0.0);
                progress.set(1.0, if flies { timing } else { fade }, now);
                super::PictureFlight {
                    rect: carrying,
                    reveal,
                    rest,
                    progress,
                }
            });
            if flight.rest != rest {
                let timing = if motion.reduced() {
                    tilo_ui_base::motion::Timing::Instant
                } else {
                    Zoom::timing(flight.rest, rest, Direction::Enter, motion, input)
                };
                flight.rect.set(rest, timing, now);
                flight.rest = rest;
            }
            let drawn = flight.rect.get(now);
            // A picture's opacity is a share of it, 0 to 1: the narrowing loses nothing.
            #[allow(
                clippy::cast_possible_truncation,
                reason = "an opacity is clamped to 0..=1 before it narrows"
            )]
            let opacity = flight.reveal.get(now).clamp(0.0, 1.0) as f32;
            out.push(Posed {
                key,
                source,
                rect: (drawn.x0, drawn.y0, drawn.width(), drawn.height()),
                opacity,
                clip: Some(display),
            });
        }
        // How far the pictures have come: the least of them, so the reading is 1 once the last
        // window rests, and not before. Nothing flying is a finished flight.
        let progress = flights
            .values()
            .map(|flight| flight.progress.get(now))
            .fold(f64::INFINITY, f64::min);
        self.flight.set(if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            1.0
        });
        out
    }

    /// Where the picture of window `key` comes from, as the session found it (`found`): a
    /// window the shell drew itself is pictured from that drawing, even where a client's window
    /// waits for its place offstage, as long as the shell still draws it there; one it never drew
    /// has no picture.
    fn source_of(&self, key: &str, found: Option<super::Pictured>) -> Option<super::Pictured> {
        match found? {
            super::Pictured::Client(window) if self.drawn.standing(key).is_none() => {
                Some(super::Pictured::Client(window))
            }
            _ if self.drawn.drawing(key).is_some() => Some(super::Pictured::Drawn),
            super::Pictured::Client(window) => Some(super::Pictured::Client(window)),
            super::Pictured::Drawn => None,
        }
    }

    /// Render the picture of every window the shell draws itself that a view shows, where what
    /// the window drew changed since its picture was rendered, or the picture is drawn larger
    /// than it was rendered (or less than half as large). Windows that closed, or may no longer
    /// be pictured, are forgotten. Whether a picture was rendered.
    ///
    /// The picture is rendered from what the window drew in the shell's own frame (its scene),
    /// scaled: nothing of it is laid out or drawn a second time, and nothing is read back from
    /// a frame on screen.
    pub(super) fn render_drawn_pictures(&self) -> bool {
        let Some((_, windows)) = self.previews.as_ref() else {
            return false;
        };
        if !self.drawn.is_empty() {
            self.drawn.retain(|key| windows(key).is_some());
        }
        let posed = self.posed_pictures();
        let mut pictures = self.drawn_pictures.borrow_mut();
        // Poses keep the BTreeMap order of Previews::pictures. Release stale
        // pixels without rescanning the overview for each cached window.
        debug_assert!(posed.is_sorted_by(|a, b| a.key < b.key));
        pictures.retain(|key, _| {
            posed
                .binary_search_by(|picture| picture.key.cmp(key))
                .ok()
                .and_then(|index| posed.get(index))
                .is_some_and(|picture| picture.source == super::Pictured::Drawn)
        });
        let mut rendered = false;
        for posed in posed
            .iter()
            .filter(|posed| posed.source == super::Pictured::Drawn)
        {
            let Some(drawing) = self.drawn.drawing(&posed.key) else {
                continue;
            };
            let size = drawing.rect.size();
            if size.width <= 0.0 || size.height <= 0.0 {
                continue;
            }
            let (_, _, width, height) = posed.rect;
            let shown = (width / size.width).min(height / size.height);
            let wanted = picture_scale(shown, drawing.scale, self.output_scale);
            if let Some(picture) = pictures.get(&posed.key)
                && picture.generation == drawing.generation
                && wanted <= picture.scale
                && wanted * 2.0 > picture.scale
            {
                continue;
            }
            let bounds = drawing.bounds();
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a picture's side on a screen, at most a window's"
            )]
            let pixels = (
                (bounds.width() * wanted).ceil().max(1.0) as u32,
                (bounds.height() * wanted).ceil().max(1.0) as u32,
            );
            let mut scene = vello::Scene::new();
            // The window stands on its surface as a client's window stands on the background it
            // draws itself: the frame around it paints that surface, so its body is drawn over
            // it here. Its corners are the compositor's, as every picture's are.
            scene.fill(
                vello::peniko::Fill::NonZero,
                vello::kurbo::Affine::IDENTITY,
                ui::widget::SurfaceLevel::Window.color(self.host.widgets.theme()),
                None,
                &vello::kurbo::Rect::new(0.0, 0.0, f64::from(pixels.0), f64::from(pixels.1)),
            );
            scene.append(
                &drawing.scene,
                Some(vello::kurbo::Affine::translate((-bounds.x0, -bounds.y0)).then_scale(wanted)),
            );
            let picture =
                pictures
                    .entry(posed.key.clone())
                    .or_insert_with(|| super::DrawnPicture {
                        frames: crate::platform::surfaces::Frames::new(pixels),
                        generation: drawing.generation,
                        scale: wanted,
                        size: (size.width, size.height),
                    });
            picture.frames.resize(pixels);
            picture.frames.present(&scene, None);
            picture.generation = drawing.generation;
            picture.scale = wanted;
            picture.size = (size.width, size.height);
            rendered = true;
        }
        rendered
    }

    /// Present what the person's wheel or fingers asked of the row in front: a bound scroll
    /// reports the offset it was taken to, and that is the pan the desktop keeps for the strip, so
    /// the row the person sees and the pan beside the tree are one state.
    fn present_pan_asks(&mut self) {
        let Some(desktop) = &self.floats else {
            return;
        };
        // The row's own pixels: the pan beside the tree measures each window of the row at least
        // `44rem` and the gap between two at `1.5rem`, and a rem is what the shell draws text at.
        desktop.set_pan_rem(ui::widget::arrange::rem_of(self.host.widgets.theme()));
        let asked = self.host.widgets.take_pan_asks();
        if asked.is_empty() {
            return;
        }
        let Some(pan) = desktop.presentation().pan else {
            return;
        };
        for offset in asked {
            let offset = offset.clamp(0.0, pan.max);
            // A strip that went since the person's hand moved refuses the pan: the next report
            // names the one in front then.
            let _ = desktop.dispatch(tilo_session_core::desktop::navigation::ChromeEffect::Pan {
                strip: pan.strip.clone(),
                offset,
            });
        }
    }

    /// A floating window's bar the person lifted, as its frame carries it on the toolkit's drag
    /// bus: the desktop carries that window from where the press took it, and it follows the hand
    /// until it is let go.
    fn follow_lifted_float(&self) {
        let Some(desktop) = &self.floats else {
            return;
        };
        let Some(flight) = ui::widget::drag_bus::current() else {
            return;
        };
        let (x, y) = self.pointer;
        if desktop.carried_tab().is_none() {
            let tilo_ui_base::dnd::DragPayload::Custom { kind, blob } = &flight.payload else {
                return;
            };
            // What any other lift carries (a file, a message, a place of another app) is no
            // floating window's bar: only the shell's own place names a tab it draws.
            if kind != ui::widget::RESOURCE_PAYLOAD {
                return;
            }
            let Some(Ok(Ok(tab))) = blob
                .strip_prefix(b"shell:place:")
                .map(|tab| std::str::from_utf8(tab).map(str::parse::<u64>))
            else {
                return;
            };
            let (px, py) = self.pressed_at;
            if !desktop.carry_float_by_bar(tab, ui::kurbo::Point::new(px, py)) {
                return;
            }
        }
        desktop.carry_to(ui::kurbo::Point::new(x, y));
    }
}

/// The scale a picture shown at `shown` of its window's size is rendered at: never past the
/// window's own pixels, and up from `shown` to the next half octave, so a picture that grows or
/// shrinks a little (a card's hover, a flight's last frames) is not rendered again for it.
fn picture_scale(shown: f64, recorded: f64, output: f64) -> f64 {
    // A minimized window can keep its scene across a display scale change.
    // Size its texture in output pixels relative to the recorded scene pixels.
    let shown = shown * (output / recorded);
    if !shown.is_finite() || shown >= 1.0 {
        return 1.0;
    }
    let steps = (shown.max(1.0 / 64.0).log2() * 2.0).ceil();
    2f64.powf(steps / 2.0).min(1.0)
}

/// The direction `key` asks for, when it is an arrow pressed (or repeating): the step the
/// shell's views move the focus by, and the one they leave over when they have no control left
/// that way.
fn step_of(key: &SurfaceKey) -> Option<super::FocusStep> {
    use winit::keyboard::{Key, NamedKey};
    if !key.pressed {
        return None;
    }
    let (name, _) = tilo_ui_base::keys::from_keysym(key.keysym, None);
    match name {
        Key::Named(NamedKey::ArrowUp) => Some(super::FocusStep::Up),
        Key::Named(NamedKey::ArrowDown) => Some(super::FocusStep::Down),
        Key::Named(NamedKey::ArrowLeft) => Some(super::FocusStep::Left),
        Key::Named(NamedKey::ArrowRight) => Some(super::FocusStep::Right),
        _ => None,
    }
}

/// A shadow a floating window's card casts on the windows under it, as the compositor draws it
/// round the card.
fn frame_of(
    shadow: &tilo_ui_base::tokens::Shadow,
    radius: f64,
) -> tilo_session_core::surface::WindowFrame {
    let colour = |color: vello::peniko::Color| color.to_rgba8().to_u8_array();
    tilo_session_core::surface::WindowFrame {
        radius,
        shadow: (shadow.blur > 0.0).then(|| tilo_session_core::surface::Shadow {
            offset_y: f64::from(shadow.offset_y),
            blur: f64::from(shadow.blur),
            rgba: colour(shadow.color),
        }),
        edge: shadow.outline.map(|line| tilo_session_core::surface::Edge {
            width: f64::from(line.width),
            rgba: colour(line.color),
        }),
    }
}

#[test]
fn a_minimized_picture_tracks_display_density_without_redrawing_for_every_pixel() {
    // A 1024 logical pixel window was last recorded on a 1.25x screen.
    // Its 64 logical pixel dock preview moves to a denser display, then
    // grows under the pointer. The source scene remains at 1280 pixels.
    let texture = |width, output| 1280.0 * picture_scale(width / 1024.0, 1.25, output);
    let standard = texture(64., 1.0);
    let dense = texture(64., 2.0);
    assert!((64.0..96.0).contains(&standard));
    assert!((128.0..192.0).contains(&dense));
    assert_eq!(dense.to_bits(), texture(65., 2.0).to_bits());
    assert!(texture(96., 2.0) >= 192.);
    assert!(texture(1024., 2.0) <= 1280.);
}
