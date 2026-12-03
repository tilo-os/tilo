// Accessibility configuration, semantic focus, announcements, and action routing.
#[cfg(feature = "model")]
use crate::state::StateHistory as _;

impl App {
    fn configured_screen_reader() -> tilo_ui_base::screen_reader::ScreenReader {
        let mut reader = tilo_ui_base::screen_reader::ScreenReader::new();
        reader.configure(&tilo_ui_base::screen_reader::settings());
        reader
    }

    /// The screen-reader flag tracks [`Self::screen_reader_enabled`].
    /// Apply a preference change a control asked for (see
    /// [`Widget::take_accessibility_request`]).
    /// Returns whether one was pending.
    pub fn apply_accessibility_request(&mut self) -> bool {
        let Some(request) = self.root_widget.take_accessibility_request() else {
            return false;
        };
        match request {
            tilo_ui_base::a11y::AccessibilityRequest::TextScale(factor) => {
                self.set_text_scale(factor)
            }
            tilo_ui_base::a11y::AccessibilityRequest::HighContrast(on) => {
                self.set_high_contrast(on)
            }
            tilo_ui_base::a11y::AccessibilityRequest::ScreenReader(on) => {
                self.set_screen_reader_enabled(on);
            }
        }
        true
    }

    pub fn text_scale(&self) -> f32 {
        self.accessibility.text_scale
    }

    /// Layout grows to fit so text never clips; the value is clamped to a
    /// sane range by the theme.
    pub fn set_text_scale(&mut self, factor: f32) {
        let _entry = self.enter_wake_scope();
        self.accessibility.text_scale = factor;
        self.rebuild_theme();
        self.layout.layout_dirty = true;
        self.layout.request_rebuild();
    }

    pub fn ui_scale(&self) -> f32 {
        self.accessibility.ui_scale
    }

    pub fn set_ui_scale(&mut self, factor: f32) {
        let _entry = self.enter_wake_scope();
        self.accessibility.ui_scale = factor;
        self.rebuild_theme();
        self.layout.layout_dirty = true;
        self.layout.request_rebuild();
    }

    /// Override the host-detected input environment. Useful for platform
    /// shells and deterministic tests; normal apps do not need to call it.
    pub fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        let _entry = self.enter_wake_scope();
        if self.input.interaction == environment {
            return;
        }
        let built_alike = builds_alike(self.input.interaction, environment);
        let sized_alike = self.input.interaction.sizes_alike(environment);
        self.input.interaction = environment;
        if !sized_alike {
            // A finger and a mouse size controls apart: the theme every control measures by
            // takes the new pointer's target.
            self.rebuild_theme();
            self.layout.layout_dirty = true;
        }
        self.root_widget.set_interaction_environment(environment);
        // A finger never rings what it focuses: the ring is the keyboard's alone until a key
        // brings it back. It is the modality that says a finger was last, not the missing hover:
        // a window with no hover that has just taken a key is still the keyboard's, and the key's
        // ring must stand.
        if environment.modality == tilo_ui_base::interaction::InputModality::Touch {
            tilo_ui_base::focus_visible::hide();
        }
        self.invalidate_widget_resource_cache();
        // A widget takes up the way it is reached when it is built (a finger's target, a hover's
        // fade), and the composites around it pass the environment on at that same build. A
        // person moving between the mouse and the keys changes neither: the widgets are told, and
        // the tree they stand in is kept, with what the key just opened in it.
        if built_alike {
            // A control told of the change can ask to be measured again (a button sizes its face
            // by how it is reached): the kept tree is laid out for it, once.
            self.layout.layout_dirty |=
                self.root_widget.is_layout_dirty() || self.root_widget.layout_needs_measure();
        } else {
            self.layout.request_rebuild();
        }
    }

    pub fn interaction_environment(&self) -> tilo_ui_base::interaction::InteractionEnvironment {
        self.input.interaction
    }

    /// Override platform HIG conventions for a native shell or deterministic
    /// cross-platform test. Ordinary apps use the host default.
    pub fn set_platform_conventions(
        &mut self,
        conventions: tilo_ui_base::platform::PlatformConventions,
    ) {
        let _entry = self.enter_wake_scope();
        if self.input.platform == conventions {
            return;
        }
        self.input.platform = conventions;
        self.root_widget.set_platform_conventions(conventions);
        self.invalidate_widget_resource_cache();
        // A widget takes up the platform's conventions when it is built (its shortcuts, its
        // control order), and the composites around it pass them on at that same build.
        self.layout.request_rebuild();
    }

    pub fn platform_conventions(&self) -> tilo_ui_base::platform::PlatformConventions {
        self.input.platform
    }

    pub fn high_contrast(&self) -> bool {
        self.accessibility.a11y.high_contrast
    }

    /// Off restores the captured base theme, not a hard-coded default.
    pub fn set_high_contrast(&mut self, on: bool) {
        let _entry = self.enter_wake_scope();
        if self.accessibility.a11y.high_contrast == on {
            return;
        }
        self.accessibility.a11y.high_contrast = on;
        self.rebuild_theme();
        self.layout.layout_dirty = true;
        self.layout.request_rebuild();
    }

    pub fn toggle_high_contrast(&mut self) -> bool {
        let _entry = self.enter_wake_scope();
        self.set_high_contrast(!self.accessibility.a11y.high_contrast);
        self.accessibility.a11y.high_contrast
    }

    pub fn reduce_motion(&self) -> bool {
        self.accessibility.a11y.reduce_motion
    }

    pub fn set_reduce_motion(&mut self, on: bool) {
        let _entry = self.enter_wake_scope();
        if self.accessibility.a11y.reduce_motion == on {
            return;
        }
        self.accessibility.a11y.reduce_motion = on;
        self.rebuild_theme();
    }

    /// Low-vision preferences are re-applied on top, so changing the base
    /// theme doesn't discard them.
    pub fn set_theme(&mut self, theme: Theme) {
        let _entry = self.enter_wake_scope();
        self.accessibility.base_theme = theme;
        self.rebuild_theme();
        self.layout.layout_dirty = true;
        self.layout.request_rebuild();
    }

    /// Its frames are drawn on the CPU, where blurring what lies below floating material costs
    /// seconds a frame: the window draws as under Reduce transparency from now on.
    pub fn draw_without_backdrops(&mut self) {
        if std::mem::replace(&mut self.accessibility.without_backdrops, true) {
            return;
        }
        self.set_theme(self.accessibility.base_theme.clone());
    }

    /// Take `theme` as the window's whole appearance: its scales and comforts are the window's
    /// from here on, not ones the person's settings put over another base theme. A host hands a
    /// window the theme it composed, as [`Self::displayless`] does when it opens one.
    pub fn adopt_theme(&mut self, theme: Theme) {
        self.accessibility.text_scale = theme.text_scale;
        self.accessibility.ui_scale = theme.ui_scale;
        self.accessibility.a11y.reduce_motion = theme.reduce_motion;
        self.set_theme(theme);
    }

    /// Disabling stops in-flight speech and returns every narration call
    /// site to a no-op.
    pub fn set_screen_reader_enabled(&mut self, enabled: bool) {
        let _entry = self.enter_wake_scope();
        match (enabled, self.accessibility.screen_reader.is_some()) {
            (true, false) => {
                self.accessibility.parting_screen_reader = None;
                self.accessibility.screen_reader = Some(Self::configured_screen_reader());
                self.announce_current_focus();
            }
            (false, true) => {
                if let Some(sr) = self.accessibility.screen_reader.as_mut() {
                    sr.stop();
                }
                self.accessibility.screen_reader = None;
                self.accessibility.touch_explorer.reset();
                self.accessibility.live_region_last.clear();
            }
            _ => {}
        }
        tilo_ui_base::focus_visible::reader(enabled);
    }

    /// Turn the screen reader on or off at `settings`' rate and voice, for a
    /// host that keeps them itself: the login screen, from the device's
    /// sign-in comforts.
    pub fn apply_screen_reader_settings(
        &mut self,
        settings: &tilo_ui_base::screen_reader::ScreenReaderSettings,
    ) {
        self.set_screen_reader_enabled(settings.enabled);
        if let Some(reader) = self.accessibility.screen_reader.as_mut() {
            reader.configure(settings);
        }
    }

    pub fn screen_reader_enabled(&self) -> bool {
        self.accessibility.screen_reader.is_some()
    }

    /// Let the host keep the screen reader state the chord sets (a login
    /// screen keeps the device's, not a person's). Without one, the chord
    /// writes the person's `accessibility.screen_reader` setting when this
    /// window follows the settings file, so the chord and Settings agree.
    pub fn on_screen_reader_chord(&mut self, observer: impl FnMut(bool) + 'static) {
        self.accessibility.on_screen_reader_chord = Some(Box::new(observer));
    }

    /// Feed a key event to the screen reader chord. `true` when it toggled
    /// the screen reader, which then consumes the event.
    fn handle_screen_reader_chord(&mut self, event: &WindowEvent) -> bool {
        use tilo_ui_base::{
            screen_reader_chord::ChordEvent, screen_reader_chord::ChordKey,
            screen_reader_chord::ChordModifiers,
        };
        match event {
            WindowEvent::Focused(false) => {
                // Releases arrive at whoever has focus next.
                self.accessibility.screen_reader_chord.reset();
                false
            }
            WindowEvent::KeyboardInput { event: key, .. } => {
                let toggled = self.accessibility.screen_reader_chord.key(ChordEvent {
                    key: ChordKey::from_winit(key),
                    modifiers: ChordModifiers::from_winit(self.input.modifiers.state()),
                    pressed: key.state == winit::event::ElementState::Pressed,
                    repeat: key.repeat,
                    at: tilo_process_services::time::now(),
                });
                if toggled {
                    self.toggle_screen_reader_by_chord();
                }
                toggled
            }
            _ => false,
        }
    }

    /// When the screen reader next has something to do with no input to
    /// bring it: the volume-key hold toggles it if both keys stay down, or
    /// a finger resting on the screen is read (`App::explore_by_touch`).
    /// The runner wakes then and calls [`Self::tick_screen_reader`].
    pub fn screen_reader_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let touch = self
            .accessibility
            .screen_reader
            .as_ref()
            .and(self.accessibility.touch_explorer.deadline());
        self.accessibility
            .screen_reader_chord
            .deadline()
            .into_iter()
            .chain(touch)
            .min()
    }

    /// Toggle the screen reader when the volume-key hold is due, and read
    /// what a finger's timing completed by `now`. `true` when either
    /// happened.
    pub fn tick_screen_reader(&mut self, now: tilo_process_services::time::Instant) -> bool {
        let toggled = self.accessibility.screen_reader_chord.tick(now);
        if toggled {
            self.toggle_screen_reader_by_chord();
        }
        let explored = self.tick_touch_exploration(now);
        toggled || explored
    }

    /// Turn the screen reader on or off as the chord does, saying which.
    /// Turning it off is heard too: the narrator that says so is kept, not
    /// stopped, until the reader is turned on again.
    pub fn toggle_screen_reader_by_chord(&mut self) {
        let _entry = self.enter_wake_scope();
        let on = !self.screen_reader_enabled();
        if on {
            // The new state first, then what has focus.
            let mut reader = Self::configured_screen_reader();
            reader.announce(
                tilo_ui_base::screen_reader_chord::state_words(true),
                tts::Priority::Important,
                true,
            );
            self.accessibility.parting_screen_reader = None;
            self.accessibility.screen_reader = Some(reader);
            self.announce_current_focus();
        } else if let Some(mut reader) = self.accessibility.screen_reader.take() {
            reader.announce(
                tilo_ui_base::screen_reader_chord::state_words(false),
                tts::Priority::Important,
                true,
            );
            self.accessibility.parting_screen_reader = Some(reader);
            self.accessibility.touch_explorer.reset();
            self.accessibility.live_region_last.clear();
        }
        self.accessibility.a11y.screen_reader = on;
        if let Some(observer) = self.accessibility.on_screen_reader_chord.as_mut() {
            observer(on);
        } else if self.watch_system_settings {
            let origin =
                tilo_ui_base::settings_source::ChangeOrigin::local(SCREEN_READER_CHORD_ORIGIN);
            let mut leaf = serde_json::Map::new();
            leaf.insert(
                settings_model::accessibility::SCREEN_READER_KEY.to_owned(),
                serde_json::Value::Bool(on),
            );
            let saved = tilo_ui_base::settings_source::source()
                .ok_or_else(|| std::io::Error::other("no settings to keep it in"))
                .and_then(|source| {
                    source.update_section_by(settings_model::accessibility::SECTION, leaf, &origin)
                });
            if let Err(error) = saved {
                tracing::warn!(%error, "the screen reader chord could not save its setting");
            }
        }
    }

    /// Installs a caller-provided reader (e.g. over a test `NullSpeaker` so
    /// headless tests can assert on spoken phrases).
    #[doc(hidden)]
    pub fn set_screen_reader(&mut self, reader: Option<tilo_ui_base::screen_reader::ScreenReader>) {
        let _entry = self.enter_wake_scope();
        tilo_ui_base::focus_visible::reader(reader.is_some());
        self.accessibility.screen_reader = reader;
    }

    #[doc(hidden)]
    pub fn screen_reader(&self) -> Option<&tilo_ui_base::screen_reader::ScreenReader> {
        self.accessibility.screen_reader.as_ref()
    }

    fn announce_current_focus(&mut self) {
        let Some(id) = self.focused_node else { return };
        let node = self
            .inspect_node(id, |widget| widget.accessibility())
            .ok()
            .flatten();
        if let (Some(node), Some(sr)) = (node, self.accessibility.screen_reader.as_mut()) {
            sr.announce_focus(&node);
        }
    }

    /// Bindings deliberately avoid Tab (focus order), Alt+arrows / bare
    /// arrows (directional focus) and Ctrl+keys (undo / app shortcuts):
    ///
    /// | Keys | Action |
    /// |---|---|
    /// | `Insert + Down`  | Read all |
    /// | `Insert + Right` | Read next |
    /// | `Insert + Left`  | Read previous |
    /// | `Insert + Up`    | Where am I |
    /// | `Insert + H`     | Next heading |
    /// | `Insert + Shift + H` | Previous heading |
    /// | `Insert + F`     | Next form field |
    /// | `Insert + Shift + F` | Previous form field |
    /// | `Insert + Escape`| Stop |
    ///
    /// `Insert` itself is swallowed but reported as not-a-command, so it
    /// doesn't suppress the following keypress's normal handling.
    fn handle_screen_reader_key(&mut self, event: &WindowEvent) -> bool {
        use winit::event::ElementState;
        use winit::keyboard::{Key, NamedKey};

        if self.accessibility.screen_reader.is_none() {
            return false;
        }
        let WindowEvent::KeyboardInput { event: ke, .. } = event else {
            return false;
        };

        if ke.logical_key == Key::Named(NamedKey::Insert) {
            self.accessibility.screen_reader_modifier_down = ke.state == ElementState::Pressed;
            return false;
        }

        if ke.state != ElementState::Pressed || !self.accessibility.screen_reader_modifier_down {
            return false;
        }

        // Handled before the named-key arm since winit delivers H/F as
        // character keys, not named keys.
        if let Key::Character(ref c) = ke.logical_key {
            let shift = self.input.modifiers.state().shift_key();
            match c.to_ascii_lowercase().as_str() {
                "h" => {
                    self.with_screen_reader_order(|sr, order| {
                        let is_heading = tilo_ui_base::screen_reader::is_heading;
                        if shift {
                            sr.read_prev_matching_in(order, is_heading);
                        } else {
                            sr.read_next_matching_in(order, is_heading);
                        }
                    });
                    return true;
                }
                "f" => {
                    self.with_screen_reader_order(|sr, order| {
                        let is_field = tilo_ui_base::screen_reader::is_form_field;
                        if shift {
                            sr.read_prev_matching_in(order, is_field);
                        } else {
                            sr.read_next_matching_in(order, is_field);
                        }
                    });
                    return true;
                }
                _ => {}
            }
        }

        let Key::Named(named) = ke.logical_key else {
            return false;
        };
        match named {
            NamedKey::ArrowDown => {
                self.with_screen_reader_order(|sr, order| sr.read_all_in(order));
                true
            }
            NamedKey::ArrowRight => {
                self.with_screen_reader_order(|sr, order| {
                    sr.read_next_in(order);
                });
                true
            }
            NamedKey::ArrowLeft => {
                self.with_screen_reader_order(|sr, order| {
                    sr.read_prev_in(order);
                });
                true
            }
            NamedKey::ArrowUp => {
                self.announce_current_focus();
                true
            }
            NamedKey::Escape => {
                if let Some(sr) = self.accessibility.screen_reader.as_mut() {
                    sr.stop();
                }
                true
            }
            _ => false,
        }
    }
    fn update_focusable_order(&mut self) {
        let _profile = tilo_actions::profiling::Phase::start("ui.focus_order");
        if self.palette_presented() {
            let node = self.tree().action_palette_node();
            self.focusable_order = node.into_iter().collect();
            self.accessibility.focus_trap_active = true;
            self.accessibility.focus_trap_entry = None;
            // The trap takes the keyboard as it appears, so the owner is
            // chosen here rather than by a Tab or a click. Tell it: a control
            // that is not told publishes `focused: false` while the keyboard
            // is on it, and a screen reader, an agent and `tilo-control` read
            // focus from that node.
            self.hand_focus_to(node);
            return;
        }
        self.focusable_order.clear();
        let Some(root) = self.layout.root_node else {
            return;
        };
        // The close dialog stands in for the app while it asks.
        let (order, trap_active) = if let Some(dialog) = self.close_admission.dialog.as_deref() {
            crate::focus_navigation::order(root, dialog, &self.layout.taffy, &self.layout.node_map)
        } else {
            let tree = self.tree();
            tree.focus_order_under(root, &tree.focus_restrictions())
        };
        self.focusable_order = order;
        let entry = self.keyboard_entry(&self.focusable_order);
        let change = crate::focus_navigation::reconcile_trap(
            &mut self.accessibility.focus_trap_active,
            &mut self.accessibility.focus_before_trap,
            self.focused_node,
            &self.focusable_order,
            trap_active,
            entry,
        );
        if let Some(next) = change {
            self.set_focused_node(next);
        }
        // Where the trap itself put the keyboard, and not the person: a rebuild seats it
        // there again from what the modal shows now rather than back onto this answer.
        if !self.accessibility.focus_trap_active {
            self.accessibility.focus_trap_entry = None;
        } else if change.is_some() {
            self.accessibility.focus_trap_entry = self.focused_node;
        } else if self.accessibility.focus_trap_entry != self.focused_node {
            self.accessibility.focus_trap_entry = None;
        }
    }

    #[cfg(feature = "model")]
    /// The decode lives on [`tilo_ui_base::presence::PresenceCtx`] so the
    /// compositor reads presence the same way an app does; what stays here
    /// is what only a document holder can do (follow a peer's viewport,
    /// answer a late joiner with full state).
    fn apply_remote_presence(
        &mut self,
        member: tilo_ui_base::permissions::MemberId,
        key: tilo_ui_base::presence::PresenceKey,
        payload: ::collaboration::PresencePayload,
    ) {
        use tilo_ui_base::presence::RemotePresenceEffect;
        // Keep canonical anchors intact. Resolve against each presented layout,
        // never retain an arrival-time layout id across a rebuild.
        let interaction = match &payload {
            ::collaboration::PresencePayload::Interaction(update) => Some((**update).clone()),
            _ => None,
        };
        match self
            .presence_ctx
            .apply_remote_presence(member, key, payload)
        {
            RemotePresenceEffect::None | RemotePresenceEffect::PeerArrived => {}
            RemotePresenceEffect::PeerViewChanged => self.apply_follow(),
            RemotePresenceEffect::InteractionAdvanced => {
                if let Some(interaction) = interaction {
                    self.announce_interaction(&interaction);
                }
            }
        }
    }

    /// Say a step of someone's action that advanced to the person's screen reader: a failure
    /// at once, the rest when it is quiet.
    #[cfg(feature = "model")]
    pub(super) fn announce_interaction(&mut self, interaction: &tilo_actions::SemanticInteraction) {
        let Some(text) = self.presence_ctx.interaction_announcement(interaction) else {
            return;
        };
        let Some(reader) = self.accessibility.screen_reader.as_mut() else {
            return;
        };
        let assertive = matches!(
            interaction.phase,
            tilo_actions::InteractionPhase::Failed { .. }
        );
        reader.announce(
            text,
            if assertive {
                tts::Priority::Important
            } else {
                tts::Priority::Notification
            },
            assertive,
        );
    }

    #[cfg(feature = "model")]
    pub(super) fn apply_undo_entry(&mut self, entry: crate::state::UndoEntry) {
        if let Some(idx) = entry.focused_node_idx {
            if let Some(&id) = self.focusable_order.get(idx) {
                self.set_focused_node(Some(id));
                if let Some(metadata) = entry.widget_metadata {
                    let _ = self.mutate_node(id, |widget| {
                        tilo_ui_base::widget::undo_points::set_state(widget, &metadata)
                    });
                    self.focus_history.stable_metadata = Some(metadata);
                }
                self.focus_history.stable_focus_idx = Some(idx);
            }
        } else {
            self.set_focused_node(None);
            self.focus_history.stable_focus_idx = None;
            self.focus_history.stable_metadata = None;
        }
        self.layout.layout_dirty = true;
        self.needs_sync = true;
        self.invalidate_widget_resource_cache();
    }

    #[cfg(feature = "model")]
    /// Unique admitted node visits keep child reports and requests off shell history.
    fn service_history(&mut self) -> bool {
        if self.framework_input.get()
            || self
                .history
                .as_ref()
                .is_some_and(|history| history.captures_input())
        {
            return false;
        }
        // The sweep follows every mapped node: forget widgets replaced since
        // the map was admitted first. Survivors keep what they queued for the
        // sweep after the next layout.
        #[cfg(test)]
        let probe = crate::frame_probe::span("history.forget");
        self.forget_replaced_widgets();
        #[cfg(test)]
        drop(probe);
        let sweep = self.history_sweep_nodes();
        #[cfg(test)]
        let probe = crate::frame_probe::span("history.record");
        // SAFETY: App exclusively owns this stable live layout for the sweep.
        let mut changed = unsafe {
            crate::undo::record_dispatched_action_bound(
                &mut self.state,
                std::ptr::from_mut(self.root_widget.as_mut()),
                &self.layout.node_map,
                sweep.nodes.iter().copied(),
                &self.bindings,
                &self.local_author,
            )
        };
        // What the whole view says about history is read once per sweep, not
        // once per node (each read walks the tree, a bound status opens its
        // record): only a request taken in the sweep can change it.
        #[cfg(test)]
        drop(probe);
        #[cfg(test)]
        let _probe = crate::frame_probe::span("history.nodes");
        let mut embedded = crate::history_mode::embedded::has_surfaces(self.root_widget.as_ref());
        let mut local_status =
            tilo_ui_base::widget::undo_access::local_undo_status(self.root_widget.as_ref());
        let mut bound_statuses: Vec<(
            crate::bound_dispatch::CallbackBinding,
            tilo_ui_base::widget::undo_access::UndoStatus,
        )> = Vec::new();
        let mut history_exists: Option<bool> = None;
        // The nodes the sweep skips are outside any bound component: what
        // their status read did to the transaction is done once here.
        if sweep.any_unbound {
            self.keep_history_boundary(embedded, &mut history_exists);
        }
        let mut visited = std::collections::HashSet::new();
        // A row per item: the sweep visits many widgets of the one component the window shows, so
        // its scope is held across them instead of opened and closed for each.
        let mut held = crate::bound_dispatch::HeldScope::default();
        for &node in &sweep.nodes {
            let Some(pointer) = self.layout.node_map.get(&node) else {
                continue;
            };
            // SAFETY: this layout is unchanged, so every node pointer is live.
            if !visited.insert(unsafe { tilo_ui_base::widget::node_sweep_identity(*pointer) }) {
                continue;
            }
            let binding = self
                .bindings
                .binding_for(node)
                .map(|binding| crate::bound_dispatch::callback_binding_of(&*binding).clone());
            // A closed scope is the node's own refusal: the visits below answer nothing for it.
            let _ = held.enter(binding.as_ref());
            // SAFETY: no target reference escapes and this layout is unchanged.
            let control = unsafe {
                tilo_ui_base::widget::bound_nodes::mutate_bound_node(
                    &self.bindings,
                    &self.layout.node_map,
                    node,
                    |widget| {
                        tilo_ui_base::widget::capability::capability_mut::<
                            dyn tilo_ui_base::widget::undo_access::UndoControl,
                        >(widget)
                        .map(tilo_ui_base::widget::undo_access::UndoControl::take_undo_request)
                    },
                )
            }
            .ok()
            .flatten();
            // A node that neither shows nor asks for undo, outside any bound
            // history, has nothing to take or to be told: only the boundary
            // below applies to it.
            if control.is_none() && binding.is_none() {
                self.keep_history_boundary(embedded, &mut history_exists);
                continue;
            }
            let request = control.flatten();
            if let Some(request) = request {
                changed |= if let Some(binding) = &binding {
                    self.move_bound_history(binding, request)
                } else {
                    let author = Some(&self.local_author);
                    match request {
                        tilo_ui_base::widget::undo_access::UndoRequest::Undo => {
                            self.state.undo_as(author, None, None)
                        }
                        tilo_ui_base::widget::undo_access::UndoRequest::Redo => {
                            self.state.redo_as(author, None, None)
                        }
                    }
                    .is_some()
                };
                embedded = crate::history_mode::embedded::has_surfaces(self.root_widget.as_ref());
                local_status =
                    tilo_ui_base::widget::undo_access::local_undo_status(self.root_widget.as_ref());
                bound_statuses.clear();
                history_exists = None;
            }
            // The former eager status read flushed open transactions whenever
            // history existed. Preserve that boundary without deriving labels;
            // whether history exists is read once until a request changes it.
            if binding.is_none() {
                self.keep_history_boundary(embedded, &mut history_exists);
            }
            // Bound histories intentionally keep completed-action labels warm
            // across pending edits and dynamically mounted controls.
            let bound_status = binding.as_ref().map(|binding| {
                if let Some((_, status)) = bound_statuses
                    .iter()
                    .find(|(seen, _)| seen.same_component(binding))
                {
                    return status.clone();
                }
                let status = binding.undo_status(&mut self.state.doc).unwrap_or_default();
                bound_statuses.push((binding.clone(), status.clone()));
                status
            });
            let mut status = || {
                bound_status.clone().unwrap_or_else(|| {
                    if let Some(local) = &local_status {
                        return match local {
                            tilo_ui_base::widget::undo_access::LocalUndoStatus::Ready(status) => {
                                status.clone()
                            }
                            tilo_ui_base::widget::undo_access::LocalUndoStatus::Pending => {
                                Default::default()
                            }
                        };
                    }
                    if embedded {
                        self.state.undo_status_snapshot(Some(&self.local_author))
                    } else {
                        crate::undo::state_status(&self.state, Some(&self.local_author))
                    }
                })
            };
            // SAFETY: the same unique admitted node remains live and exclusive.
            let _ = unsafe {
                tilo_ui_base::widget::bound_nodes::mutate_bound_node(
                    &self.bindings,
                    &self.layout.node_map,
                    node,
                    |widget| {
                        tilo_ui_base::widget::undo_access::set_undo_status(widget, &mut status)
                    },
                )
            };
        }
        // A request taken above may have opened history the skipped nodes'
        // status read would have closed the transaction on.
        if sweep.any_unbound && history_exists.is_none() {
            self.keep_history_boundary(embedded, &mut history_exists);
        }
        self.layout.history_nodes = sweep;
        changed
    }

    #[cfg(feature = "model")]
    /// The mapped nodes the history sweep visits, found again when the map
    /// was built and admitted anew (or emptied) since they were last found.
    /// Taken out of the layout; the sweep puts them back.
    fn history_sweep_nodes(&mut self) -> runtime::HistoryNodes {
        let found_for = Some((self.layout.admissions, self.layout.node_map.len()));
        let mut sweep = std::mem::take(&mut self.layout.history_nodes);
        if sweep.found_for == found_for {
            return sweep;
        }
        sweep.nodes.clear();
        sweep.any_unbound = false;
        // One scope held across the walk: below a window's one component, every node meets the
        // same scope.
        let mut held = crate::bound_dispatch::HeldScope::default();
        for &node in self.layout.node_map.keys() {
            let binding = self
                .bindings
                .binding_ref(node)
                .map(|binding| crate::bound_dispatch::callback_binding_of(&**binding));
            sweep.any_unbound |= binding.is_none();
            let _ = held.enter(binding);
            // SAFETY: the admitted layout is unchanged and nothing escapes.
            let takes_part = self.bindings.has_owner(node)
                || unsafe {
                    tilo_ui_base::widget::bound_nodes::inspect_bound_node(
                        &self.bindings,
                        &self.layout.node_map,
                        node,
                        |widget| {
                            tilo_ui_base::widget::capability::capability::<
                                dyn tilo_ui_base::widget::undo_access::UndoControl,
                            >(widget)
                            .is_some()
                                || tilo_ui_base::widget::capability::capability::<
                                    dyn tilo_ui_base::widget::undo_access::CommittedActions,
                                >(widget)
                                .is_some()
                        },
                    )
                }
                .unwrap_or(false);
            if takes_part {
                sweep.nodes.push(node);
            }
        }
        sweep.found_for = found_for;
        sweep
    }

    #[cfg(feature = "model")]
    /// The transaction boundary a status read made when history exists:
    /// read whether it does once, until a request changes it.
    fn keep_history_boundary(&mut self, embedded: bool, history_exists: &mut Option<bool>) {
        if embedded {
            return;
        }
        let author = Some(&self.local_author);
        if *history_exists
            .get_or_insert_with(|| self.state.can_undo_as(author) || self.state.can_redo_as(author))
        {
            self.state.doc.get_heads();
        }
    }

    /// Finalize the document boundary for a handled native event. Shared host
    /// controls only change presentation and must not close pending app typing.
    fn finalize_handled_native_event(
        &mut self,
        event: &WindowEvent,
        is_undo_redo: bool,
        history_handled: bool,
    ) {
        let character_input = matches!(event, WindowEvent::KeyboardInput { event, .. }
            if matches!(event.logical_key, winit::keyboard::Key::Character(_)));
        if !is_undo_redo && !history_handled && !character_input {
            self.commit_action();
        }
    }

    fn commit_action(&mut self) {
        self.commit_action_with(CommitKind::Action);
    }

    /// Commit after an input that only moved the view (a wheel or touchpad
    /// pan): nothing in it can ask for undo or redo, so the history sweep,
    /// which visits every mapped widget, is left to the next input that can
    /// (what earlier input queued, its own sweep took).
    pub(super) fn commit_view_change(&mut self) {
        self.commit_action_with(CommitKind::ViewOnly);
    }

    fn commit_action_with(&mut self, commit: CommitKind) {
        if self.framework_input.get() || !self.app_live_input() {
            return;
        }
        let invalidate = commit == CommitKind::Action;
        #[cfg(feature = "model")]
        let history_changed = commit == CommitKind::Action && self.service_history();
        #[cfg(not(feature = "model"))]
        let history_changed = false;
        if history_changed {
            self.needs_sync = true;
            self.layout.layout_dirty = true;
        }
        // Called after every handled event, many of which (e.g. a
        // selection-drag `CursorMoved`) mutate only ephemeral widget state,
        // not the CRDT — `changed` lets those skip persisting/syncing.
        #[cfg(feature = "model")]
        let changed = self.state.commit_action_authored_with_context(
            self.focus_history.stable_focus_idx,
            self.focus_history.stable_metadata.clone(),
            Some(self.local_author.clone()),
            None,
        );
        #[cfg(not(feature = "model"))]
        let changed = self.state.doc.commit().is_some();
        #[cfg(feature = "model")]
        {
            self.focus_history.stable_focus_idx = self
                .focused_node
                .and_then(|id| self.focusable_order.iter().position(|&x| x == id));
            self.focus_history.stable_metadata = self.focused_node.and_then(|id| {
                self.inspect_node(id, |widget| {
                    tilo_ui_base::widget::undo_points::get_state(widget)
                })
                .ok()
                .flatten()
            });
        }
        if changed || history_changed || invalidate {
            self.invalidate_widget_resource_cache();
        }
        self.needs_sync |= changed;

        // Incremental delta, not the whole document — serialising per
        // keystroke scales with document size. `UndoLog::apply_inverse`
        // writes the inverse as new changes, so a delta carries undo/redo
        // like any other edit.
        #[cfg(feature = "model")]
        if changed {
            self.broadcast_doc_delta();
        }
    }

    /// Make `node` the owner and make sure its widget knows. The focus order
    /// runs every layout, so this is also where a control that became the
    /// owner without being told is repaired: a widget that answers
    /// `focused: false` while the keyboard is on it leaves a screen reader, an
    /// agent and `tilo-control` believing nothing is focused.
    fn hand_focus_to(&mut self, node: Option<NodeId>) {
        let Some(node) = node else {
            self.set_focused_node(None);
            return;
        };
        if let Some(old) = self.focused_node
            && old != node
        {
            let _ = self.mutate_node(old, |widget| widget.set_focus(false));
        }
        let told = self
            .inspect_node(node, |widget| widget.is_focused())
            .unwrap_or(false);
        if !told {
            let _ = self.mutate_node(node, |widget| widget.set_focus(true));
        }
        if self.focused_node != Some(node) {
            self.focused_node = Some(node);
            self.focus_anchor = self.answer_name(node);
            self.layout.layout_dirty = true;
            self.needs_sync = true;
        }
    }

    /// Give the keyboard to the control a widget asked for
    /// ([`Widget::take_focus_request`]), in the tree the host has just laid out: as a press
    /// focuses it, so no other control keeps drawing or typing as focused. A request is
    /// answered where the tree it names stands, so one a rebuild cannot resolve waits for it.
    /// A dialog holding the keyboard keeps it: while it does, the focus order is the dialog's own,
    /// so a field it shows (the PIN a receiver asks for once it is chosen) takes the keyboard and
    /// one behind it does not. Whether the requested control has the keyboard now.
    pub(super) fn apply_focus_request(&mut self) -> bool {
        // A focus placed on a node the layout had not drawn yet is placed once it stands, through
        // the same path every focus takes: the keyboard lands where the person's press asked. The
        // node is already the focused one, so only its widget is told the keyboard is on it.
        if let Some(node) = self.pending_node_focus
            && self.layout.node_map.contains_key(&node)
        {
            self.pending_node_focus = None;
            if self.focused_node == Some(node) {
                self.focused_node = None;
                self.place_focus(Some(node));
            }
        }
        // The newest request wins; one the tree had not drawn yet waits here for it, so asking
        // before the frame that draws the control loses no focus.
        let id = match self.root_widget.take_focus_request() {
            Some(id) => id,
            None => match self.pending_focus.take() {
                Some(id) => id,
                None => return false,
            },
        };
        // No control: the tree ends the keyboard's place in an editor (a bound editor the view
        // rebuilt for another record, or a view asking for none).
        if id.is_empty() {
            if self.accessibility.focus_trap_active {
                self.pending_focus = Some(id);
                return false;
            }
            self.set_focused_node(None);
            return true;
        }
        let target = self.focusable_order.iter().copied().find(|&node| {
            self.inspect_node(node, |widget| widget.test_id() == Some(id.as_str()))
                .unwrap_or(false)
        });
        if let Some(target) = target {
            self.set_focused_node(Some(target));
        } else {
            self.pending_focus = Some(id);
        }
        target.is_some()
    }

    pub(super) fn set_focused_node(&mut self, new_id: Option<NodeId>) {
        if self.place_focus(new_id) {
            self.reveal_focused();
        }
    }

    /// Give the keyboard to the control `event` asked for: a press focuses what the person is
    /// pointing at, which they already see, so the view holding it stays still under the pointer
    /// or finger (a drag across a field selects in the text the finger came down on); any
    /// other input brings the control into view as [`Self::set_focused_node`] does.
    pub(super) fn focus_for_input(&mut self, id: NodeId, event: &WindowEvent) {
        // A press that names a part holding a control rather than the control (a field's label,
        // pressed for the field it labels) puts the keyboard in the first control under it.
        let id = self.first_focusable_within(id);
        // The control the person's input answers stands where its node lays: a call it makes
        // carries that rect, so their question stands beside it, never over it. A window's own
        // input names its press by the serial its host issued; the session's own surfaces name
        // theirs by the press they are handling.
        if tilo_ui_base::press::current().is_some()
            || tilo_actions::remote::press_points::handled().is_some()
        {
            let rect = tilo_ui_base::widget::layout_rect(
                &self.layout.taffy,
                id,
                vello::kurbo::Point::ZERO,
            );
            if rect.width() > 0.0 && rect.height() > 0.0 {
                if tilo_ui_base::press::current().is_some() {
                    tilo_ui_base::press::note_control(rect);
                } else {
                    tilo_ui_base::press::note_handled_control(rect);
                }
            }
        }
        if matches!(event, WindowEvent::MouseInput { .. }) {
            self.place_focus(Some(id));
        } else {
            self.set_focused_node(Some(id));
        }
    }

    /// The actions a press at `point` reaches in the window: the control there in the last of
    /// its presentations that has one, as they stand over one another in the order it draws
    /// them. A control that runs nothing of its own there (`Some` with none) hides those drawn
    /// before it; `None` where no presentation has a control.
    #[must_use]
    pub fn actions_at(
        &self,
        point: vello::kurbo::Point,
    ) -> Option<Vec<tilo_actions::ActionAddress>> {
        let mut reached = None;
        for root in self.presentation_roots() {
            let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(root) else {
                continue;
            };
            if let Some(actions) = tilo_ui_base::widget::controls::bound_actions_at(root, point) {
                reached = Some(actions);
            }
        }
        reached
    }

    /// The actions `key` reaches when it activates the focused control: those of the part of it
    /// the keyboard is on, never the other parts it holds; none with no focus.
    #[must_use]
    pub fn focused_actions(
        &self,
        key: tilo_ui_base::widget::controls::ActivationKey,
    ) -> Vec<tilo_actions::ActionAddress> {
        self.tree()
            .focused
            .and_then(|node| {
                self.inspect_node(node, |widget| {
                    tilo_ui_base::widget::controls::focused_action_addresses(widget, key)
                })
                .ok()
            })
            .unwrap_or_default()
    }

    /// Name the control the person's `event` reaches to the press the window routes: the widget
    /// under the pointer for a pointer or a finger, the focused control for a named key it acts
    /// on (Enter or Space activating it, an arrow choosing a strip's segment). Only a call of an
    /// action that control is bound to names the press ([`tilo_ui_base::press::reached`]); any
    /// other event, a typed character included, reaches no control, and nothing it queues names
    /// one.
    pub(super) fn note_reached_controls(&self, event: &WindowEvent) {
        let actions = match event {
            WindowEvent::MouseInput { .. } | WindowEvent::Touch(_) => {
                let Some(point) = tilo_ui_base::motion::last_pointer() else {
                    return;
                };
                self.actions_at(point).unwrap_or_default()
            }
            // A chord is the person's press of the actions the window declares on it, wherever
            // the keyboard is; a typed character is no press of any. Any other named key is a
            // press of what the focused control does with it: Enter or Space activates it, and
            // an arrow on a strip chooses the segment it moves to.
            WindowEvent::KeyboardInput { event: key, .. } => {
                let chord = self.chord_actions(key);
                if !chord.is_empty() || key.state != winit::event::ElementState::Pressed {
                    chord
                } else {
                    match tilo_ui_base::widget::controls::ActivationKey::of(&key.logical_key) {
                        Some(pressed) if !pressed.activates() || self.is_activation_key(event) => {
                            self.focused_actions(pressed)
                        }
                        _ => Vec::new(),
                    }
                }
            }
            _ => return,
        };
        tilo_ui_base::press::reached(actions);
    }

    /// The actions the window declares on the chord `key` makes with the modifiers held now: a
    /// press with the command, Alt or Super modifier down. A key pressed alone types, and names
    /// no action.
    fn chord_actions(&self, key: &winit::event::KeyEvent) -> Vec<tilo_actions::ActionAddress> {
        fn declared(
            resources: &[tilo_actions::ResourceSpec],
            pressed: &tilo_ui_base::platform::Shortcut,
            into: &mut Vec<tilo_actions::ActionAddress>,
        ) {
            for resource in resources {
                into.extend(
                    resource
                        .actions
                        .iter()
                        .filter(|spec| {
                            spec.state.shortcut.as_deref().is_some_and(|shortcut| {
                                tilo_ui_base::platform::Shortcut::from(shortcut).same_press(pressed)
                            })
                        })
                        .map(|spec| {
                            tilo_actions::ActionAddress::new(resource.id.as_str(), &spec.id)
                        }),
                );
                declared(&resource.children, pressed, into);
            }
        }
        let modifiers = self.modifiers().state();
        let conventions = tilo_ui_base::platform::PlatformConventions::default();
        if key.state != winit::event::ElementState::Pressed
            || !(conventions.command_modifier_down(modifiers)
                || modifiers.alt_key()
                || modifiers.super_key())
        {
            return Vec::new();
        }
        let Some(pressed) =
            tilo_ui_base::platform::Shortcut::pressed(&key.logical_key, modifiers, conventions)
        else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        declared(&self.collect_declared_resources(), &pressed, &mut actions);
        actions
    }

    /// `id` when its widget takes the keyboard, else the first control in the focus order laid
    /// out under it, else the nearest control it stands in, else `id`. A press on a row of a
    /// focusable list leaves the keyboard in that list: the row is no stop of its own, and the
    /// list holds the keys that move between its rows.
    fn first_focusable_within(&self, id: NodeId) -> NodeId {
        if self
            .inspect_node(id, |widget| widget.is_focusable())
            .unwrap_or(true)
        {
            return id;
        }
        let under = |node: NodeId| {
            let mut at = Some(node);
            while let Some(here) = at {
                if here == id {
                    return true;
                }
                at = self.layout.taffy.parent(here);
            }
            false
        };
        if let Some(&node) = self.focusable_order.iter().find(|&&node| under(node)) {
            return node;
        }
        let mut at = self.layout.taffy.parent(id);
        while let Some(here) = at {
            if self.focusable_order.contains(&here) {
                return here;
            }
            at = self.layout.taffy.parent(here);
        }
        id
    }

    /// Move the keyboard to `new_id`, leaving where the view stands alone. Whether it moved.
    pub(super) fn place_focus(&mut self, new_id: Option<NodeId>) -> bool {
        self.mark_semantic_tree_stale();
        #[cfg(feature = "model")]
        self.suspend_history_focus(new_id);
        self.root_widget.focus_requested(new_id, &self.layout.taffy);
        if self.focused_node != new_id {
            // The keyboard moves on: a place it was held for a node not yet drawn is dropped, so
            // the node's first layout never takes it back from where the person put it.
            self.pending_node_focus = None;
            if let Some(old) = self.focused_node {
                let _ = self.mutate_node(old, |widget| widget.set_focus(false));
            }
            if self.accessibility.focus_trap_entry != new_id {
                self.accessibility.focus_trap_entry = None;
            }
            self.focused_node = new_id;
            self.focus_anchor = new_id.and_then(|node| self.answer_name(node));
            if let Some(node) = new_id {
                let _ = self.mutate_node(node, |widget| widget.set_focus(true));
                // The layout has not drawn this node yet: the widget is focused once the tree
                // stands, so a press that asks for the keyboard is never lost to a stale map.
                if !self.layout.node_map.contains_key(&node) {
                    self.pending_node_focus = Some(node);
                }
                if self.accessibility.screen_reader.is_some() {
                    let access = self
                        .inspect_node(node, |widget| widget.accessibility())
                        .ok()
                        .flatten();
                    if let (Some(access), Some(reader)) =
                        (access, self.accessibility.screen_reader.as_mut())
                    {
                        reader.announce_focus(&access);
                    }
                }
            }
            self.layout.layout_dirty = true;
            self.needs_sync = true;
            self.invalidate_widget_resource_cache();
            return true;
        }
        false
    }

    /// Bring the control that holds the keyboard into view: whatever scrolls around it moves the
    /// least it takes, so a Tab between controls never lands on something the person cannot see.
    fn reveal_focused(&mut self) {
        let Some(node) = self.focused_node else {
            return;
        };
        let Some(&target) = self.layout.node_map.get(&node) else {
            return;
        };
        let Ok(rect) = self.inspect_node(node, |widget| widget.get_rect()) else {
            return;
        };
        if rect.area() > 0.0 {
            tilo_ui_base::widget::reveal(target, rect);
            let _ = self.reveal_asked();
        }
    }

    /// Show what widgets asked to be shown ([`tilo_ui_base::widget::reveal`]) of this window's tree,
    /// laying it out again at the offsets that took. Whether any of it was this window's.
    pub(super) fn reveal_asked(&mut self) -> bool {
        let shown = tilo_ui_base::widget::reveal_asked(self.root_widget.as_mut());
        self.layout.layout_dirty |= shown;
        shown
    }

    /// The platform IME contract for the focused widget. A field opts in via
    /// [`Widget::ime_content`]; buttons and other focusable controls therefore
    /// never activate `text-input-v3` accidentally. A host that draws the app
    /// as a surface of a compositor serves the field the same way.
    pub fn ime_window_state(&self) -> Option<ImeWindowState> {
        self.inspect_node(self.focused_node?, ImeWindowState::from_widget)
            .ok()
            .flatten()
    }

    #[cfg(feature = "native")]
    /// The focused field takes text only through deferred receipts, so
    /// standard text input (and with it the on-screen keyboard) stays closed
    /// until dictation admits it.
    fn focused_ime_refuses_ordinary_commits(&self) -> bool {
        self.focused_node
            .and_then(|node| {
                self.inspect_node(node, |widget| widget.ime_refuses_ordinary_commits())
                    .ok()
            })
            .unwrap_or(false)
    }

    fn focused_state_snapshot(&self) -> Option<(NodeId, String)> {
        self.accessibility.screen_reader.as_ref()?;
        let id = self.focused_node?;
        let node = self
            .inspect_node(id, |widget| widget.accessibility())
            .ok()
            .flatten()?;
        Some((id, tilo_ui_base::screen_reader::describe_state(&node)))
    }

    /// Only fires if focus did NOT move — a move is narrated separately by
    /// [`set_focused_node`].
    fn announce_state_change(&mut self, pre: Option<(NodeId, String)>) {
        let Some((pre_id, pre_state)) = pre else {
            return;
        };
        if self.focused_node != Some(pre_id) {
            return;
        }
        if self.accessibility.screen_reader.is_none() {
            return;
        }
        let Some(node) = self
            .inspect_node(pre_id, |widget| widget.accessibility())
            .ok()
            .flatten()
        else {
            return;
        };
        let now = tilo_ui_base::screen_reader::describe_state(&node);
        if now.is_empty() || now == pre_state {
            return;
        }
        if let Some(sr) = self.accessibility.screen_reader.as_mut() {
            sr.announce_value_change(now);
        }
    }

    fn text_review_snapshot(&self) -> Option<(NodeId, usize, String)> {
        self.accessibility.screen_reader.as_ref()?;
        let id = self.focused_node?;
        let (caret, text) = self
            .inspect_node(id, |widget| widget.text_review())
            .ok()
            .flatten()?;
        Some((id, caret, text))
    }

    /// Typing is left to the widget's own echo so this never double-speaks
    /// an edit.
    fn announce_text_review(&mut self, pre: Option<(NodeId, usize, String)>) {
        let Some((pre_id, pre_caret, pre_text)) = pre else {
            return;
        };
        if self.focused_node != Some(pre_id) {
            return;
        }
        if self.accessibility.screen_reader.is_none() {
            return;
        }
        let Some((now_caret, now_text)) = self
            .inspect_node(pre_id, |widget| widget.text_review())
            .ok()
            .flatten()
        else {
            return;
        };
        if now_text != pre_text || now_caret == pre_caret {
            return;
        }
        let single_step = next_boundary(&now_text, pre_caret) == now_caret
            || prev_boundary(&now_text, pre_caret) == now_caret;
        if single_step {
            // Character to the caret's right; fall back left at end of text.
            let ch = now_text
                .get(now_caret..)
                .and_then(|s| s.chars().next())
                .or_else(|| {
                    now_text
                        .get(..now_caret)
                        .and_then(|s| s.chars().next_back())
                });
            if let (Some(ch), Some(sr)) = (ch, self.accessibility.screen_reader.as_mut()) {
                sr.echo_char(ch);
            }
        } else if let Some(word) = word_at(&now_text, now_caret)
            && let Some(sr) = self.accessibility.screen_reader.as_mut()
        {
            sr.echo_word(&word);
        }
    }

    /// Announces changed [live regions](tilo_ui_base::a11y::AccessNode::live)
    /// without moving focus.
    ///
    /// The regions come from the tree the window publishes — the
    /// [`walk`](crate::a11y_tree::walk) the AccessKit bridge takes — so a
    /// region inside a widget's own synthetic subtree (a card's footer
    /// under its dialog) is a region for this reader as it is for an
    /// external one.
    fn scan_live_regions(&mut self) {
        if self.accessibility.screen_reader.is_none() {
            return;
        }
        // A live region without an accessible name can't be tracked stably
        // across frames, so it's skipped.
        let mut regions = LiveRegionScan(Vec::new());
        tilo_ui_base::a11y_walk::walk::<true, _>(
            &mut regions,
            self.root_widget.as_ref(),
            None,
            &mut (),
        );
        let seen = regions.0;

        let mut current_keys = std::collections::HashSet::new();
        let mut to_announce: Vec<(tilo_ui_base::a11y::Politeness, String)> = Vec::new();
        for LiveRegion {
            name,
            politeness,
            text,
        } in seen
        {
            current_keys.insert(name.clone());
            let changed = self.accessibility.live_region_last.get(&name) != Some(&text);
            self.accessibility
                .live_region_last
                .insert(name, text.clone());
            // Clearing a region to empty updates the snapshot silently.
            if changed && !text.is_empty() {
                to_announce.push((politeness, text));
            }
        }
        // Drop snapshots for regions that left the tree, so a region that
        // reappears with the same text announces afresh.
        self.accessibility
            .live_region_last
            .retain(|k, _| current_keys.contains(k));

        if let Some(sr) = self.accessibility.screen_reader.as_mut() {
            for (politeness, text) in to_announce {
                let (priority, interrupt) = match politeness {
                    // Assertive cuts in; polite is queued at notification
                    // priority and never interrupts in-flight speech.
                    tilo_ui_base::a11y::Politeness::Assertive => (tts::Priority::Important, true),
                    tilo_ui_base::a11y::Politeness::Polite => (tts::Priority::Notification, false),
                };
                sr.announce(text, priority, interrupt);
            }
        }
    }

    /// Depends on the focus-trap signal, not `modal_capture`: that affects only
    /// pointer click-through — guarding Tab on it instead either froze focus
    /// inside a dialog or let it escape with no capture.
    fn keyboard_nav_allowed(&self, modal_rect: Option<vello::kurbo::Rect>) -> bool {
        crate::focus_navigation::keyboard_nav_allowed(
            modal_rect,
            self.accessibility.focus_trap_active,
        )
    }

    /// Tell the export the window's scale, as the window system reports it: the
    /// tree the session publishes carries bounds in physical pixels, as AT-SPI
    /// reads them.
    #[cfg(feature = "native")]
    pub(crate) fn set_a11y_export_scale(&mut self, scale: f64) {
        if scale.is_finite() && scale > 0.0 {
            self.accessibility.export_scale = scale;
        }
    }

    /// `scale` is the window scale factor so bounds land in physical pixels
    /// (what AT-SPI expects).
    pub fn build_a11y_tree_update(&mut self, scale: f64) -> accesskit::TreeUpdate {
        let _entry = self.enter_wake_scope();
        // Bounds of every widget, also those far from any view.
        self.place_all();
        let exported = self.bindings.exported_nodes(&self.layout.node_map);
        if self.palette_presented() {
            return tilo_ui_base::accesskit_bridge::build_presentation_with_resources_bound(
                &self.history_presentation_roots(),
                &exported.nodes,
                exported.focus(self.focused_node),
                scale,
                &[],
            );
        }
        // The box with no menu around it is read over the app, as it is drawn.
        if self.window_box.is_drawn() && !self.presents_history() {
            let roots: [&dyn Widget; 2] = [self.root_widget.as_ref(), &self.window_box];
            return tilo_ui_base::accesskit_bridge::build_presentation_with_resources_bound(
                &roots,
                &exported.nodes,
                exported.focus(self.focused_node),
                scale,
                &[],
            );
        }
        #[cfg(feature = "model")]
        if let Some(history) = &self.history {
            let resources = if history.live_interactive() {
                self.collect_declared_resources()
            } else {
                vec![]
            };
            return tilo_ui_base::accesskit_bridge::build_presentation_with_resources_bound(
                &self.history_presentation_roots(),
                &exported.nodes,
                exported.focus(self.focused_node),
                scale,
                &resources,
            );
        }
        let mut resources = self.collect_declared_resources();
        resources.extend(self.history_local_resources());
        self.with_native_presentation(|root, nodes, focused, _, _| {
            tilo_ui_base::accesskit_bridge::build_tree_update_with_resources_bound(
                root, nodes, focused, scale, &resources,
            )
        })
        .unwrap_or_else(|_| {
            tilo_ui_base::accesskit_bridge::build_tree_update_with_resources_bound(
                self.root_widget.as_ref(),
                &self.layout.node_map,
                self.focused_node,
                scale,
                &self.collect_declared_resources(),
            )
        })
    }
    /// The innermost control the window exports under `at`, in logical pixels: a node it
    /// identifies (what a control does, or the field it edits), named by the words the person
    /// reads on it where it has them. A press there that nothing answers is refused at it
    /// ([`super::App::refuse_unanswered_press`]), so it says which control that was.
    #[cfg(feature = "model")]
    pub(super) fn control_under(
        &mut self,
        at: vello::kurbo::Point,
    ) -> Option<(String, vello::kurbo::Rect)> {
        let mut found: Option<(String, vello::kurbo::Rect, f64)> = None;
        for (_, described) in self.build_a11y_tree_update(1.0).nodes {
            if described.role() == tilo_ui_base::accesskit::Role::Window || described.is_hidden() {
                continue;
            }
            let Some(identity) = described
                .author_id()
                .map(str::trim)
                .filter(|identity| !identity.is_empty())
            else {
                continue;
            };
            let words = described
                .label()
                .map(str::trim)
                .filter(|words| !words.is_empty())
                .unwrap_or(identity);
            let Some(bounds) = described.bounds() else {
                continue;
            };
            if !(bounds.x0.is_finite()
                && bounds.y0.is_finite()
                && bounds.x1.is_finite()
                && bounds.y1.is_finite())
                || bounds.x1 <= bounds.x0
                || bounds.y1 <= bounds.y0
            {
                continue;
            }
            let rect = vello::kurbo::Rect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1);
            if !rect.contains(at) {
                continue;
            }
            let area = rect.width() * rect.height();
            if found.as_ref().is_none_or(|(_, _, held)| area < *held) {
                found = Some((format!("\"{words}\""), rect, area));
            }
        }
        found.map(|(words, rect, _)| (words, rect))
    }
    fn find_resource_action(
        resources: &[tilo_actions::ResourceSpec],
        target: accesskit::NodeId,
    ) -> Option<tilo_actions::ActionAddress> {
        resources.iter().find_map(|resource| {
            resource
                .actions
                .iter()
                .find(|spec| {
                    tilo_ui_base::accesskit_bridge::resource_action_node_id(
                        resource.id.as_str(),
                        &spec.id,
                    ) == target
                })
                .map(|spec| tilo_actions::ActionAddress::new(resource.id.as_str(), &spec.id))
                .or_else(|| Self::find_resource_action(&resource.children, target))
        })
    }

    fn dispatch_resource_a11y_action(
        &mut self,
        target: accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> bool {
        use tilo_ui_base::a11y::Action;

        let argument = match action {
            Action::Activate | Action::ToggleCheck => Some(None),
            Action::SetValue(value) => Some(Some(value.as_str())),
            _ => None,
        };
        let Some(argument) = argument else {
            return false;
        };
        let mut resources = self.collect_declared_resources();
        resources.extend(self.history_local_resources());
        let Some(address) = Self::find_resource_action(&resources, target) else {
            return false;
        };
        // The node the activation reached is this action's: a press it carries is that call's.
        tilo_ui_base::press::reached([address.clone()]);
        self.invoke_local_address(&address, argument);
        true
    }

    /// The local actor's API onto one action: host services first (Edit's undo and redo, zoom),
    /// then, with Tilo's model, an action that asks for confirmation through the palette, then
    /// the app's own. Assistive technology and host chrome both enter here.
    pub(super) fn invoke_local_address(
        &mut self,
        address: &tilo_actions::ActionAddress,
        argument: Option<&str>,
    ) -> bool {
        if let Some(result) = self.invoke_history_address_local(address, argument) {
            return result.is_ok();
        }
        // Without Tilo's model a window publishes no actions of its own: nothing else answers.
        #[cfg(feature = "model")]
        let accepted = self.invoke_published_address(address, argument);
        #[cfg(not(feature = "model"))]
        let accepted = false;
        accepted
    }

    #[cfg(feature = "model")]
    fn invoke_published_address(
        &mut self,
        address: &tilo_actions::ActionAddress,
        argument: Option<&str>,
    ) -> bool {
        let resources = self.collect_declared_resources();
        let confirmation = tilo_actions::api::resolve(&resources, address)
            .map(|spec| spec.confirmation_for_argument(argument))
            .unwrap_or_default();
        if !matches!(confirmation, tilo_actions::ConfirmationPolicy::None) {
            return self.open_action_palette_at(address);
        }
        let actor = tilo_actions::Actor::Member(self.local_author.clone());
        let accepted = self
            .invoke_resource_action(ResourceInvocation::new(address, &actor).argument(argument))
            .is_ok();
        if accepted {
            self.needs_sync = true;
            self.layout.layout_dirty = true;
        }
        accepted
    }

    /// Resolves both retained AccessKit nodes and synthetic semantic children
    /// (virtual rows/cells) to their owning widget. The widget gets first
    /// refusal; synthetic children additionally carry an opaque stable target
    /// produced by that widget. If a retained widget declines, `Action::Focus`
    /// moves keyboard focus and activation returns click coordinates.
    #[allow(
        clippy::too_many_lines,
        reason = "one ordered native accessibility API preserves existing resource, semantic and pointer fallback precedence"
    )]
    pub fn dispatch_a11y_action(
        &mut self,
        target: accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> Option<(f64, f64)> {
        self.dispatch_a11y_action_checked(target, action)
            .ok()
            .flatten()
    }

    /// [`Self::dispatch_a11y_action`], reporting why a widget refused the action.
    ///
    /// # Errors
    /// The widget that owns the node refused it: an assistive technology asking a control to act
    /// hears the refusal, never a success it did not get. A node none of the window's widgets
    /// names is no refusal (`Ok(None)`), as before.
    pub fn dispatch_a11y_action_checked(
        &mut self,
        target: accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> Result<Option<(f64, f64)>, String> {
        self.dispatch_a11y_action_pressed(target, action, None)
    }

    /// [`Self::dispatch_a11y_action_checked`] for the person's press the compositor issued
    /// `press` for, when the shell pressed for them: a call the action makes names it.
    ///
    /// # Errors
    /// As [`Self::dispatch_a11y_action_checked`].
    pub fn dispatch_a11y_action_pressed(
        &mut self,
        target: accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
        press: Option<u32>,
    ) -> Result<Option<(f64, f64)>, String> {
        let result = self.pressing(press, |app| app.dispatch_local_a11y_action(target, action));
        // A widget the action focused — a field a session pressed by name — takes the keyboard
        // now, so the input that follows the press reaches it, never a layout pass later.
        self.apply_focus_request();
        result
    }

    /// Run the assistive activation `act` as the window handling `press`.
    fn pressing<R>(&mut self, press: Option<u32>, act: impl FnOnce(&mut Self) -> R) -> R {
        // An assistive activation carries no input of the window's own: the press this window
        // last handled names another one. It names the press the compositor issued for it as
        // the person's, where there is one, and otherwise none, so a call it makes is the app's.
        // The person's press is the window's only while the action runs.
        let before = press.map(|serial| {
            let before = tilo_ui_base::press::current();
            tilo_ui_base::press::note(serial);
            before
        });
        if press.is_none() {
            tilo_ui_base::press::unhandled();
        }
        // The press is the one the window acts on while the action runs, as the shell's own
        // surfaces name theirs: a control that reports what it did meanwhile reports that press,
        // and nothing reported later inherits it.
        let result = tilo_actions::remote::press_points::handling(press, || {
            // The control the action reaches queues its invocation while the window routes
            // this press to it, as it does for the person's own pointer or key: a call of an
            // action that control is bound to names the press, the first one only, so a
            // sibling or a callback it runs cannot queue a second action under it.
            tilo_ui_base::press::routing(press, || {
                #[cfg(feature = "model")]
                let capture = self.begin_local_input_capture();
                let result = act(self);
                #[cfg(feature = "model")]
                {
                    drop(capture);
                    self.drain_local_input_capture();
                }
                result
            })
        });
        match before {
            Some(Some(before)) => tilo_ui_base::press::note(before),
            Some(None) => tilo_ui_base::press::unhandled(),
            None => {}
        }
        result
    }

    fn dispatch_local_a11y_action(
        &mut self,
        target: accesskit::NodeId,
        action: &tilo_ui_base::a11y::Action,
    ) -> Result<Option<(f64, f64)>, String> {
        use tilo_ui_base::a11y::Action;
        use tilo_ui_base::accesskit_bridge::A11yTarget;

        let _entry = self.enter_wake_scope();
        // The target is resolved through the layout's map: widgets replaced since it was built
        // are forgotten first, and the tree the window shows now is built for the action, as an
        // input event builds it, so the target names the widgets on screen.
        if self.forget_replaced_widgets() {
            let mut damage = crate::app::SurfaceDamage::default();
            self.surface_build_tree(&mut damage);
        }

        self.refresh_control_action_availability();
        // A retained AT id is operable only while the exact target is exported
        // in the current presentation; hidden resources cannot bypass chrome.
        // A node this window does not show is none of its widgets': chrome around the app (the
        // window's own bar) names nodes of its own, and nothing here was refused.
        let Some((_, node)) = self
            .build_a11y_tree_update(1.0)
            .nodes
            .into_iter()
            .find(|(id, _)| *id == target)
        else {
            return Ok(None);
        };
        // A document the person writes in has no click to give: an activation puts the keyboard
        // in it, where the hint it shows is drawn. Pressing at its centre would put the caret in
        // the middle of its text, or on whatever block stands there.
        let action = if matches!(action, Action::Activate)
            && node.role() == tilo_ui_base::accesskit::Role::Document
            && node.supports_action(tilo_ui_base::accesskit::Action::Focus)
            && !node.is_read_only()
        {
            &Action::Focus
        } else {
            action
        };
        // The box with no menu around it is no widget of the layout: what it names is
        // pressed on it, as its own keys and pointer reach it.
        if self.window_box.is_open()
            && let Some(control) = Widget::accessibility(&self.window_box)
                .and_then(|described| box_control(&described, &node))
        {
            if self.window_box.perform_semantic_action(
                &control,
                action,
                &mut tilo_ui_base::widget::Edits::lend(&mut self.state.doc),
                &self.state.root,
            ) {
                self.layout.layout_dirty = true;
            }
            return Ok(None);
        }
        if self.dispatch_resource_a11y_action(target, action) {
            return Ok(None);
        }

        let exported = self.bindings.exported_nodes(&self.layout.node_map);
        let resolved = if self.presents_history() {
            self.history_presentation_roots()
                .into_iter()
                .find_map(|root| exported.resolve(root, target))
        } else {
            self.with_native_presentation(|root, _, _, _, _| exported.resolve(root, target))
                .ok()
                .flatten()
        };
        let Some(resolved) = resolved else {
            return Ok(None);
        };
        let (taffy_id, key_path, ordinal_path, semantic_target) = match resolved {
            A11yTarget::Root => return Ok(None),
            A11yTarget::Widget(id) => (id, Vec::new(), Vec::new(), None),
            A11yTarget::Synthetic {
                owner,
                key_path,
                ordinal_path,
                semantic_target,
            } => (owner, key_path, ordinal_path, semantic_target),
        };
        #[cfg(feature = "model")]
        if let Some(target) = semantic_target
            .as_deref()
            .filter(|t| t.starts_with("ordinary-confirmation:"))
        {
            self.bindings.clear();
            self.layout.node_map.clear();
            self.focused_node = None;
            let handled = self
                .actions
                .action_palette
                .as_deref_mut()
                .is_some_and(|palette| {
                    palette.perform_semantic_action(
                        target,
                        action,
                        &mut tilo_ui_base::widget::Edits::lend(&mut self.state.doc),
                        &self.state.root,
                    )
                });
            self.finish_action_palette_input(handled);
            return Ok(None);
        }
        let framework = self.history_owns_node(taffy_id);
        let history_frame = crate::history_mode::frame::FrameworkInputFrame::new(
            &self.framework_input,
            framework || self.bindings.owns_document(taffy_id),
        );
        #[cfg(feature = "model")]
        if framework {
            self.suspend_history_focus(Some(taffy_id));
        }
        // Who is acted on, as an identity that survives a rebuild the action
        // itself may cause.
        // SAFETY: the action below reaches this node through the same
        // admitted, unchanged maps.
        let mut acted = matches!(action, Action::Focus)
            .then(|| unsafe {
                tilo_ui_base::widget::layout::CompositionFocus::capture(
                    Some(taffy_id),
                    &self.layout.node_map,
                    &self.bindings,
                )
            })
            .flatten();
        // The activation reached the control at this node: a press it carries names a call of
        // the actions that control is bound to, and nothing else it queues.
        tilo_ui_base::press::reached(
            self.inspect_node(taffy_id, tilo_ui_base::widget::controls::action_addresses)
                .unwrap_or_default(),
        );
        let handled =
            self.perform_exported_action(taffy_id, semantic_target.as_deref(), &key_path, action)?;
        drop(history_frame);
        // The action may have replaced widgets: their nodes are forgotten
        // before anything below looks a node up, and the node acted on is
        // focused only while it is still the one the map names.
        let replaced = self.forget_replaced_widgets();
        if handled && replaced {
            self.actions.focus_after_rebuild = acted.take();
        }
        if handled {
            if !replaced
                && (matches!(action, Action::Focus)
                    || (matches!(action, Action::SetSelection { .. })
                        && self
                            .inspect_node(taffy_id, |widget| widget.is_focused())
                            .unwrap_or(false)))
            {
                self.set_focused_node(Some(taffy_id));
            }
            // `Widget::perform_action` is deliberately the same path as a
            // keyboard or pointer activation.  Action-bound controls queue a
            // control intent there; drain it before publishing the next
            // AccessKit update so an AT-SPI DoAction never reports success
            // while leaving the visible state unchanged.
            #[cfg(feature = "model")]
            if framework {
                // The press queued in the control the presentation shows; it
                // is answered while that control still is the one History
                // holds, before a refresh may rebuild the chrome around it.
                self.service_history_own_controls();
                self.refresh_framework_history_at_layout_width();
                self.service_pending_history_commands();
            } else {
                self.dispatch_control_invocations();
            }
            self.invalidate_widget_resource_cache();
            self.needs_sync = true;
            self.layout.layout_dirty = true;
            #[cfg(feature = "model")]
            if framework {
                self.refresh_framework_history_at_layout_width();
            }
            return Ok(None);
        }

        if replaced {
            // The map that named this node is gone with the widgets the
            // action replaced: only focus resumes, once the next layout
            // admits the new composition; nothing is clicked at a guess.
            if matches!(action, Action::Focus) {
                self.actions.focus_after_rebuild = acted.take();
            }
            return Ok(None);
        }
        if matches!(action, Action::Focus) {
            if !ordinal_path.is_empty() {
                let _ = self.mutate_node(taffy_id, |widget| {
                    widget.focus_synthetic_accessibility(&ordinal_path)
                });
            }
            self.set_focused_node(Some(taffy_id));
            return Ok(None);
        }
        // What the widget left to the pointer is pressed where its node is drawn: a control of
        // its own, a row of a menu it opens, a child its painting ancestor routes to.
        let Some((c, button)) = self.pointer_completion(
            action,
            &node,
            taffy_id,
            semantic_target.as_deref(),
            &ordinal_path,
        ) else {
            // The widget did not handle it and left nothing to the pointer: an assistive
            // technology asking a disabled control to act hears that it did not, as a person
            // finds it does nothing. A painted empty state is no control and says nothing.
            if semantic_target
                .as_deref()
                .is_some_and(crate::widget::empty_state::is_painted_target)
            {
                return Ok(None);
            }
            return Err(format!("the current control did not handle {action:?}"));
        };
        // An activation is pressed by the caller, through the window's input path; a menu the
        // node offers but no widget opens itself opens on a secondary click here, as a person's
        // opens it.
        if button == winit::event::MouseButton::Right {
            self.dispatch_semantic_press(c.x, c.y, button);
            return Ok(None);
        }
        Ok(Some((c.x, c.y)))
    }

    #[cfg(feature = "native")]
    /// Activate the control whose test id is `test_id`, as an assistive
    /// technology activates a hand-hit-tested control: the press a person
    /// makes on it, through the window's own input path. Whether the window
    /// shows such a control.
    pub(super) fn activate_test_id(&mut self, test_id: &str) -> bool {
        fn find(widget: &dyn Widget, test_id: &str) -> Option<KurboRect> {
            if widget.test_id() == Some(test_id) {
                return Some(widget.get_rect());
            }
            widget
                .children()
                .into_iter()
                .find_map(|child| find(child, test_id))
        }
        let Some(rect) = find(self.root_widget.as_ref(), test_id)
            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
        else {
            return false;
        };
        let centre = rect.center();
        self.dispatch_semantic_click(centre.x, centre.y);
        true
    }

    /// Complete an accessibility activation for legacy hand-hit-tested
    /// controls that do not implement `perform_action` yet. The semantic
    /// target has already resolved to this exact point; routing the usual
    /// move/press/release sequence through the widget tree preserves the same
    /// behavior as hardware input instead of reporting a false success.
    /// Activate the control at `(x, y)` as assistive technology does: the pointer moves there,
    /// presses and releases. Whether a control took it.
    pub fn dispatch_semantic_click(&mut self, x: f64, y: f64) -> bool {
        self.dispatch_semantic_press(x, y, winit::event::MouseButton::Left)
    }

    /// [`Self::dispatch_semantic_click`] with `button`: a secondary click opens a menu.
    fn dispatch_semantic_press(
        &mut self,
        x: f64,
        y: f64,
        button: winit::event::MouseButton,
    ) -> bool {
        use winit::event::ElementState;
        self.mark_semantic_tree_stale();
        self.refresh_control_action_availability();
        if self.layout.root_node.is_none() {
            return false;
        }
        let events = [
            tilo_ui_base::synthetic_input::cursor_moved(x, y),
            tilo_ui_base::synthetic_input::mouse_input(ElementState::Pressed, button),
            tilo_ui_base::synthetic_input::mouse_input(ElementState::Released, button),
        ];
        let mut handled_any = false;
        for event in events {
            #[cfg(feature = "model")]
            if self.history_controls_event(&event, 1.0) {
                handled_any |= self.dispatch_framework_history_event(&event, 1.0);
                continue;
            }
            let mut handled = false;
            let mut focus_target = None;
            self.presentation_handle_event(&event, 1.0, &mut handled, &mut focus_target);
            // A target named by the map the event saw is gone once the
            // event replaced widgets.
            if self.forget_replaced_widgets() {
                focus_target = None;
            }
            if let Some(id) = focus_target {
                self.focus_for_input(id, &event);
            }
            handled_any |= handled;
        }
        if handled_any {
            #[cfg(feature = "model")]
            {
                self.dispatch_control_invocations();
            }
            self.needs_sync = true;
            self.layout.layout_dirty = true;
        }
        handled_any
    }

    /// Node identity is preserved for everything that recurred, so a
    /// consumer reacts to just the diff.
    ///
    /// A refresh after nothing the tree is read from changed (no input, no
    /// document or widget change, no layout, no focus move since the last
    /// refresh: `Self::mark_semantic_tree_stale`) is that empty diff
    /// without walking the widgets, so a frame that changed nothing costs
    /// the host's accessibility walk nothing. Any such change publishes on
    /// the refresh that follows it.
    pub fn refresh_semantic_tree(&mut self) -> crate::a11y_tree::TreeDelta {
        if self.semantic_tree_current() {
            return self.unchanged_semantic_tree();
        }
        self.accessibility.semantic_tree_builds =
            self.accessibility.semantic_tree_builds.wrapping_add(1);
        self.rebuild_semantic_tree()
    }

    /// The refreshes that walked the widgets and rebuilt the semantic tree,
    /// rather than finding that nothing it is read from had changed: what a
    /// caller measuring a frame's accessibility cost reads.
    pub fn semantic_tree_builds(&self) -> u64 {
        self.accessibility.semantic_tree_builds
    }

    /// Something the semantic tree is read from may have changed: the next
    /// [`Self::refresh_semantic_tree`] walks the widgets again.
    pub(super) fn mark_semantic_tree_stale(&mut self) {
        self.accessibility.semantic_tree_stale = true;
        self.accessibility.semantic_tree_marks =
            self.accessibility.semantic_tree_marks.wrapping_add(1);
    }

    /// Whether the tree already says what a walk would find: nothing it is
    /// read from changed since it was built, no sync or layout is pending
    /// that would change it, nothing moves (a control's bounds follow its
    /// motion), nothing a component's published resources were read from
    /// outside it moved, and no presentation the change tracking does not follow (the
    /// palette, the close dialog, a History review) is up.
    pub(super) fn semantic_tree_current(&self) -> bool {
        !self.accessibility.semantic_tree_stale
            && self.accessibility.semantic_tree_presentation
                == tilo_ui_base::widget::resource_presentation_epoch()
            && !self.root_widget.needs_animation_frame()
            && !self.needs_sync
            && !self.layout.layout_dirty
            && !self.layout.structure_dirty
            && !self.semantic_tree_untracked()
            && !self.bound_outside_reads_moved()
    }

    /// Whether a hosted component's resources read something outside its record that moved
    /// since. Only Tilo's model hosts one.
    fn bound_outside_reads_moved(&self) -> bool {
        #[cfg(feature = "model")]
        let moved = self.actions.bound_resource_cache.outside_reads_moved();
        #[cfg(not(feature = "model"))]
        let moved = false;
        moved
    }

    /// Presentations the tree is read from without the widget, document and
    /// layout changes [`Self::mark_semantic_tree_stale`] follows: each
    /// refresh while one is up walks again, and so does the first after it.
    /// A framework History at rest is tracked: what changes it refreshes it
    /// (`refresh_framework_history`), and that invalidates the widgets.
    /// A send-to box with no menu around it is one.
    fn semantic_tree_untracked(&self) -> bool {
        self.window_box.is_drawn()
            || self.close_admission.dialog.is_some()
            || self.history_review_open()
            || self.palette_presented()
    }

    /// The refresh of a tree nothing changed under: an empty diff.
    ///
    /// Debug builds prove it by walking the widgets anyway. A walk that
    /// finds a change the tracking missed fails a test outright, and is
    /// published (and logged) in any other debug build, so a missed change
    /// is never stale where it can be seen.
    fn unchanged_semantic_tree(&mut self) -> crate::a11y_tree::TreeDelta {
        if !cfg!(debug_assertions) {
            return crate::a11y_tree::TreeDelta::default();
        }
        let delta = self.rebuild_semantic_tree();
        assert!(
            delta.is_empty() || !cfg!(any(test, feature = "test-support")),
            "the semantic tree changed with nothing marking it stale: {delta:?}"
        );
        if !delta.is_empty() {
            tracing::error!(
                ?delta,
                "the semantic tree changed with nothing marking it stale"
            );
        }
        delta
    }

    /// Walk the widgets and diff what they declare against the tree.
    fn rebuild_semantic_tree(&mut self) -> crate::a11y_tree::TreeDelta {
        let _entry = self.enter_wake_scope();
        self.place_all();
        // Built from what is there now; a presentation the tracking does
        // not follow leaves it stale, so leaving it walks again, and so does
        // a motion: the frame it lands on moves what this walk read.
        self.accessibility.semantic_tree_stale =
            self.semantic_tree_untracked() || self.root_widget.needs_animation_frame();
        self.accessibility.semantic_tree_presentation =
            tilo_ui_base::widget::resource_presentation_epoch();
        #[cfg(feature = "model")]
        if let Some(palette) = self
            .actions
            .action_palette
            .as_deref()
            .filter(|p| p.is_presented())
        {
            return self.accessibility.semantic_tree.refresh_bound(
                palette,
                &self.layout.node_map,
                &self.bindings.semantic_node_names(&self.layout.node_map),
                self.focused_node,
                &[],
            );
        }
        // The box with no menu around it has the pointer and the keys: while it stands,
        // it is what the window offers, as the palette is.
        if self.window_box.is_drawn() {
            let delta = self.accessibility.semantic_tree.refresh_bound(
                &self.window_box,
                &self.layout.node_map,
                &self.bindings.semantic_node_names(&self.layout.node_map),
                self.focused_node,
                &[],
            );
            if !delta.is_empty() {
                self.accessibility.semantic_tree_revision =
                    self.accessibility.semantic_tree_revision.wrapping_add(1);
            }
            return delta;
        }
        let mut resources = self.collect_declared_resources();
        resources.extend(self.history_local_resources());
        #[cfg(not(feature = "model"))]
        let delta = self.refresh_semantic_tree_unhosted(&resources);
        #[cfg(feature = "model")]
        let delta = self.refresh_semantic_tree_hosted(&resources);
        if !delta.is_empty() {
            self.accessibility.semantic_tree_revision =
                self.accessibility.semantic_tree_revision.wrapping_add(1);
        }
        delta
    }

    /// The semantic tree of a window that hosts no component: its widgets and the host's own
    /// resources.
    #[cfg(not(feature = "model"))]
    fn refresh_semantic_tree_unhosted(
        &mut self,
        resources: &[tilo_actions::ResourceSpec],
    ) -> crate::a11y_tree::TreeDelta {
        let mut tree = std::mem::take(&mut self.accessibility.semantic_tree);
        let delta = self
            .with_native_presentation(|root, nodes, focused, _, names| {
                tree.refresh_bound(root, nodes, names, focused, resources)
            })
            .unwrap_or_else(|_| {
                tree.refresh_bound(
                    self.root_widget.as_ref(),
                    &self.layout.node_map,
                    &self.bindings.semantic_node_names(&self.layout.node_map),
                    self.focused_node,
                    resources,
                )
            });
        self.accessibility.semantic_tree = tree;
        delta
    }

    /// The semantic tree with what each hosted component publishes.
    #[cfg(feature = "model")]
    fn refresh_semantic_tree_hosted(
        &mut self,
        resources: &[tilo_actions::ResourceSpec],
    ) -> crate::a11y_tree::TreeDelta {
        let components = crate::bound_dispatch::discover_cached_bound_resources(
            self.root_widget.as_ref(),
            &self.state.doc,
            &self.actions.bound_resource_cache,
            self.actions.resource_generation.get(),
        )
        .unwrap_or_default();
        let mut tree = std::mem::take(&mut self.accessibility.semantic_tree);
        let delta = self
            .with_native_presentation(|root, nodes, focused, _, names| {
                tree.refresh_components(root, nodes, names, focused, resources, &components)
            })
            .unwrap_or_else(|_| {
                tree.refresh_components(
                    self.root_widget.as_ref(),
                    &self.layout.node_map,
                    &self.bindings.semantic_node_names(&self.layout.node_map),
                    self.focused_node,
                    &self.collect_declared_resources(),
                    &components,
                )
            });
        self.accessibility.semantic_tree = tree;
        delta
    }

    pub fn semantic_tree(&self) -> &crate::a11y_tree::SemanticTree {
        &self.accessibility.semantic_tree
    }

    #[cfg(feature = "model")]
    fn invoke_bound_semantic_action(
        &mut self,
        target: &crate::bound_dispatch::BoundActionTarget,
        arg: Option<&str>,
    ) -> Result<bool, String> {
        let actor = tilo_actions::Actor::Member(self.local_author.clone());
        let invocation = ResourceInvocation::new(&target.address.address, &actor).argument(arg);
        match self.invoke_bound_target(target, &invocation) {
            Ok(_) => Ok(true),
            // The press waits for the person's yes: the device keeps it as its ask, and the
            // window shows it.
            Err(tilo_actions::ApiError::ConfirmationRequired) => {
                let arguments = match arg {
                    Some(value) => match value.strip_prefix(tilo_actions::ARGUMENTS_JSON_PREFIX) {
                        Some(json) => crate::bound_dispatch::ControlContinuationArguments::Json(
                            serde_json::from_str(json).map_err(|error| error.to_string())?,
                        ),
                        None => crate::bound_dispatch::ControlContinuationArguments::Text(
                            value.to_owned(),
                        ),
                    },
                    None => crate::bound_dispatch::ControlContinuationArguments::Immediate,
                };
                self.ask_through_device(
                    &crate::bound_dispatch::local_target::LocalResourceTarget::Component(
                        target.clone(),
                    ),
                    &target.address.address,
                    &arguments,
                    true,
                )
                .map(|_| true)
                .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// A [`Verb`](crate::a11y_tree::SemanticActionKind::Verb) routes through
    /// the same [`dispatch_a11y_action`](Self::dispatch_a11y_action) path an
    /// AccessKit `ActionRequest` takes; an
    /// [`App`](crate::a11y_tree::SemanticActionKind::App) affordance
    /// dispatches through [`tilo_actions::dispatch`], the same audited path
    /// the Ctrl+K palette uses. Call
    /// [`refresh_semantic_tree`](Self::refresh_semantic_tree) first so the
    /// ids are current.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the underlying app action fails to decode or
    /// dispatch (see `Self::dispatch_encoded_semantic`).
    pub fn invoke_semantic_action(
        &mut self,
        id: &tilo_ui_base::a11y::SemanticId,
        name: &str,
        arg: Option<&str>,
    ) -> Result<bool, String> {
        self.invoke_semantic_action_pressed(id, name, arg, None)
    }

    /// [`Self::invoke_semantic_action`] for the person's press the compositor issued `press`
    /// for: a verb on the node names it, as [`Self::dispatch_a11y_action_pressed`] says.
    pub(super) fn invoke_semantic_action_pressed(
        &mut self,
        id: &tilo_ui_base::a11y::SemanticId,
        name: &str,
        arg: Option<&str>,
        press: Option<u32>,
    ) -> Result<bool, String> {
        use crate::a11y_tree::SemanticActionKind;

        let _entry = self.enter_wake_scope();
        // Cloned so the mutation below is free to borrow doc/registry/transport.
        let Some(action) = self.accessibility.semantic_tree.action(id, name).cloned() else {
            return Ok(false);
        };
        #[cfg(feature = "model")]
        if let Some(target) = self.accessibility.semantic_tree.bound_target(id, name) {
            return self.invoke_bound_semantic_action(&target, arg);
        }
        match action.kind {
            SemanticActionKind::App(encoded) => {
                if self.is_history_encoded_local(&encoded) {
                    self.execute_history_encoded_local(&encoded)?;
                    Ok(true)
                } else {
                    self.dispatch_encoded_semantic(encoded)
                }
            }
            #[cfg(feature = "model")]
            SemanticActionKind::AppDeferred { address } => {
                if arg.is_some() {
                    return Err("Deferred action accepts no argument".into());
                }
                let actor = tilo_actions::Actor::Member(self.local_author.clone());
                match self.invoke_resource_action(ResourceInvocation::new(&address, &actor)) {
                    Ok(_) => {
                        self.needs_sync = true;
                        self.layout.layout_dirty = true;
                        Ok(true)
                    }
                    Err(tilo_actions::ApiError::ConfirmationRequired) => {
                        Ok(self.open_action_palette_at(&address))
                    }
                    Err(error) => Err(error.to_string()),
                }
            }
            // A deferred action runs where the workspace admits it; a standalone window has none.
            #[cfg(not(feature = "model"))]
            SemanticActionKind::AppDeferred { .. } => {
                Err("This action runs in a workspace, and this window has none".into())
            }
            SemanticActionKind::AppPrompted { .. } => {
                let arg = arg.unwrap_or("");
                let Some(encoded) = self
                    .accessibility
                    .semantic_tree
                    .build_prompted(id, name, arg)
                else {
                    return Ok(false);
                };
                if self.is_history_encoded_local(&encoded) {
                    self.execute_history_encoded_local(&encoded)?;
                    return Ok(true);
                }
                self.dispatch_encoded_semantic(encoded)
            }
            SemanticActionKind::Verb(verb) => {
                let verb = match verb {
                    tilo_ui_base::a11y::Action::SetValue(_) => {
                        tilo_ui_base::a11y::Action::SetValue(arg.unwrap_or_default().to_string())
                    }
                    other => other,
                };
                self.perform_semantic_verb(id, verb, true, press)
            }
        }
    }

    /// Perform `verb` on the semantic node `id`, whether or not the node
    /// offers it as one of its actions: the verb goes to the widget that owns
    /// the node, as an assistive technology's request does. A verb the
    /// widget does not take on a node it paints itself is pressed where the
    /// node stands only with `press_unhandled`. The verb names `press` as
    /// [`Self::dispatch_a11y_action_pressed`] says.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the owning widget's component refuses dispatch.
    pub(crate) fn perform_semantic_verb(
        &mut self,
        id: &tilo_ui_base::a11y::SemanticId,
        verb: tilo_ui_base::a11y::Action,
        press_unhandled: bool,
        press: Option<u32>,
    ) -> Result<bool, String> {
        if self.window_box.is_open()
            && let Some(target) = self
                .accessibility
                .semantic_tree
                .node(id)
                .and_then(|node| node.semantic_target.clone())
        {
            let handled = self.window_box.perform_semantic_action(
                &target,
                &verb,
                &mut tilo_ui_base::widget::Edits::lend(&mut self.state.doc),
                &self.state.root,
            );
            self.layout.layout_dirty |= handled;
            return Ok(handled);
        }
        let Some((taffy_raw, semantic_target, bounds)) =
            self.accessibility.semantic_tree.node(id).and_then(|n| {
                n.widget_taffy_id
                    .map(|taffy| (taffy, n.semantic_target.clone(), n.bounds))
            })
        else {
            return Ok(false);
        };
        if let Some(semantic_target) = semantic_target {
            #[cfg(feature = "model")]
            if semantic_target.starts_with("ordinary-confirmation:") {
                self.bindings.clear();
                self.layout.node_map.clear();
                self.focused_node = None;
                let handled = self
                    .actions
                    .action_palette
                    .as_deref_mut()
                    .is_some_and(|palette| {
                        palette.perform_semantic_action(
                            &semantic_target,
                            &verb,
                            &mut tilo_ui_base::widget::Edits::lend(&mut self.state.doc),
                            &self.state.root,
                        )
                    });
                self.finish_action_palette_input(handled);
                return Ok(handled);
            }
            // Semantic owners use the same lifetime-scoped aliases as
            // native accessibility. Resolve only current admissions;
            // an expired alias must never fall back to a raw layout id.
            let exported = self.bindings.exported_nodes(&self.layout.node_map);
            let Some(tilo_ui_base::accesskit_bridge::A11yTarget::Widget(taffy_id)) = exported
                .resolve(
                    self.root_widget.as_ref(),
                    tilo_ui_base::accesskit_bridge::layout_node_id(NodeId::from(taffy_raw)),
                )
            else {
                return Ok(false);
            };
            // A target the control publishes for itself is its own action: one it declines is
            // refused, never pressed at a point on the control (a chooser that will not take the
            // value must not open its list instead).
            let own_target = self
                .inspect_node(taffy_id, |widget| {
                    crate::app_core::names_the_widget(widget, &semantic_target)
                })
                .unwrap_or(false);
            let handled = if press.is_some() {
                self.pressing(press, |app| {
                    // The child's own control, as a pointer at its place reaches it.
                    let at = bounds.map(|bounds| bounds.center());
                    tilo_ui_base::press::reached(
                        at.and_then(|at| app.actions_at(at)).unwrap_or_default(),
                    );
                    app.perform_semantic_target(taffy_id, &semantic_target, &verb)
                })?
            } else {
                self.perform_semantic_target(taffy_id, &semantic_target, &verb)?
            };
            if handled {
                if matches!(verb, tilo_ui_base::a11y::Action::Focus) {
                    self.set_focused_node(Some(taffy_id));
                }
                // An action-bound control queues what the verb asked for;
                // run it now, as the accessible route does, so the node the
                // caller acted on reports the change it made.
                #[cfg(feature = "model")]
                {
                    self.dispatch_control_invocations();
                }
                self.invalidate_widget_resource_cache();
                self.needs_sync = true;
                self.layout.layout_dirty = true;
                return Ok(true);
            }
            // A Focus no control of the node's own implements still means the keyboard goes
            // there: an assistive technology asks it of the node it read, and the control needs
            // no verb of its own to take the keyboard.
            if matches!(verb, tilo_ui_base::a11y::Action::Focus) && self.takes_keyboard(taffy_id) {
                self.set_focused_node(Some(taffy_id));
                return Ok(true);
            }
            // A custom-painted widget may expose stable semantic
            // targets and geometry while intentionally reusing its
            // production pointer hit-testing instead of duplicating a
            // `perform_semantic_action` switch. Route the action back
            // through that exact event path.
            if let Some(bounds) = bounds.filter(|_| press_unhandled && !own_target) {
                let center = bounds.center();
                return Ok(self.dispatch_semantic_click(center.x, center.y));
            }
            return Ok(false);
        }
        let widget = NodeId::from(taffy_raw);
        let ak = tilo_ui_base::accesskit_bridge::layout_node_id(widget);
        if let Some((x, y)) = self
            .dispatch_a11y_action_pressed(ak, &verb, press)
            .ok()
            .flatten()
        {
            return Ok(self.dispatch_semantic_click(x, y));
        }
        // The action may have run without the widget's own verb; the keyboard still goes where
        // the person asked it to.
        if matches!(verb, tilo_ui_base::a11y::Action::Focus)
            && self.takes_keyboard(widget)
            && self.focused_node != Some(widget)
        {
            self.set_focused_node(Some(widget));
        }
        Ok(true)
    }

    /// Whether the widget at `node` takes the keyboard: a control laid out and enabled.
    fn takes_keyboard(&self, node: NodeId) -> bool {
        self.inspect_node(node, |widget| {
            widget.is_focusable() && widget.is_enabled() && widget.get_rect().area() > 0.0
        })
        .unwrap_or(false)
    }

    /// Byte-for-byte the same path as a Ctrl+K palette selection
    /// ([`Self::action_palette_handle_key`]).
    fn dispatch_encoded_semantic(
        &mut self,
        encoded: tilo_actions::EncodedAction,
    ) -> Result<bool, String> {
        #[cfg(feature = "model")]
        let before = self.state.doc.get_heads();
        let action = self
            .actions
            .action_registry
            .decode(&encoded)
            .map_err(|e| e.to_string())?;
        let dispatched = tilo_actions::dispatch(
            &mut self.state.doc,
            action.as_ref(),
            encoded,
            self.actions.action_transport.as_mut(),
        )
        .map_err(|e| e.to_string())?;
        if dispatched.mutated_local() {
            #[cfg(feature = "model")]
            {
                self.state.record_committed_action(before, None, None);
            }
            self.needs_sync = true;
            self.layout.layout_dirty = true;
            self.invalidate_widget_resource_cache();
        }
        Ok(true)
    }
}

/// The change origin the screen reader chord records in the settings file.
const SCREEN_READER_CHORD_ORIGIN: &str = "screen-reader-chord";

/// A [live region](tilo_ui_base::a11y::AccessNode::live) of the tree a window
/// publishes: the name that tracks it across frames, how urgently it speaks,
/// and what the reader says for it now.
struct LiveRegion {
    name: String,
    politeness: tilo_ui_base::a11y::Politeness,
    text: String,
}

/// Collects every live region of the tree a window publishes: the
/// [`walk`](crate::a11y_tree::walk) the AccessKit bridge exports, so a
/// widget's synthetic children are reached as the bridge reaches them.
struct LiveRegionScan(Vec<LiveRegion>);

impl LiveRegionScan {
    fn note(&mut self, node: &tilo_ui_base::a11y::AccessNode) {
        if let (Some(politeness), Some(name)) = (node.live, node.name.clone()) {
            self.0.push(LiveRegion {
                name,
                politeness,
                text: tilo_ui_base::screen_reader::describe(node),
            });
        }
    }
}

impl tilo_ui_base::a11y_walk::A11yVisitor for LiveRegionScan {
    type Scope = ();
    type Pending = tilo_ui_base::a11y::AccessNode;
    type SyntheticPending = ();

    fn open(
        &mut self,
        w: &dyn Widget,
        _slot: Option<(&dyn Widget, usize)>,
        (): &mut (),
    ) -> tilo_ui_base::a11y_walk::Visit<tilo_ui_base::a11y::AccessNode, ()> {
        let Some(node) = w.accessibility() else {
            return tilo_ui_base::a11y_walk::Visit::Collapse;
        };
        self.note(&node);
        tilo_ui_base::a11y_walk::Visit::Node(node, ())
    }

    fn close<'w>(
        &mut self,
        owner: &'w dyn Widget,
        node: tilo_ui_base::a11y::AccessNode,
        (): (),
        hosted: tilo_ui_base::a11y_walk::HostedByIndex<'w>,
        _represented: Vec<&'w dyn Widget>,
        (): &mut (),
    ) {
        tilo_ui_base::a11y_walk::walk_synthetic_children::<true, Self, _>(
            self,
            owner,
            &node.children,
            hosted,
            &mut (),
        );
    }

    fn open_synthetic(
        &mut self,
        _owner: &dyn Widget,
        _path: &[usize],
        node: &tilo_ui_base::a11y::AccessNode,
        (): &mut (),
    ) -> ((), ()) {
        self.note(node);
        ((), ())
    }

    fn close_synthetic(
        &mut self,
        _owner: &dyn Widget,
        _path: &[usize],
        _node: &tilo_ui_base::a11y::AccessNode,
        (): (),
        (): (),
        (): &mut (),
    ) {
    }
}

/// What a handled input asks [`App::commit_action_with`] to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommitKind {
    /// Any input: sweep the widgets for history requests, commit, and
    /// invalidate what the input may have changed.
    Action,
    /// An input that only moved the view.
    ViewOnly,
}

#[cfg(test)]
#[path = "history_sweep_tests.rs"]
mod history_sweep_tests;

/// What the box with no menu around it calls the control `node` describes: the target of
/// its own control of the same name, which its keys and pointer reach as well.
fn box_control(
    described: &tilo_ui_base::a11y::AccessNode,
    node: &accesskit::Node,
) -> Option<String> {
    described.children.iter().find_map(|child| {
        child
            .action_target
            .clone()
            .filter(|_| child.name.is_some() && child.name.as_deref() == node.label())
            .or_else(|| box_control(child, node))
    })
}

/// Whether a tree built for `after` is the tree built for `before`: they differ at most in whether
/// the person last used the mouse or the keys, which no widget builds from (a finger's target, a
/// hover and the devices at hand stay as they were).
fn builds_alike(
    before: tilo_ui_base::interaction::InteractionEnvironment,
    after: tilo_ui_base::interaction::InteractionEnvironment,
) -> bool {
    use tilo_ui_base::{interaction::InputModality::Keyboard, interaction::InputModality::Pointer};
    matches!(before.modality, Keyboard | Pointer)
        && matches!(after.modality, Keyboard | Pointer)
        && tilo_ui_base::interaction::InteractionEnvironment {
            modality: before.modality,
            ..after
        } == before
}
