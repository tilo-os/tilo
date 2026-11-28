//! Drawing a window's tab bar only when it changed: a bar at rest shows
//! its last drawing again, and a busy arc turning in it repaints only its
//! square.

#[allow(
    clippy::wildcard_imports,
    reason = "the bar's drawing reads the bar module's own types and curves"
)]
use super::*;

/// A bar's drawing at rest and what it was drawn from ([`TabBar::replays`]).
pub(super) struct PaintedBar {
    epoch: u64,
    transform: Affine,
    theme: Theme,
    seen: Vec<PersonSeen>,
    scene: Scene,
    parts: Option<tilo_ui_base::scene_parts::SectionParts>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PersonSeen {
    tab: u64,
    colour: (u8, u8, u8),
    dims: bool,
    agent: bool,
    name: String,
}

impl TabBar {
    /// Remember that `widget` painted `text` as its ink stands at `rect`
    /// ([`TabBar::painted_labels`]).
    pub(super) fn resource_label(&self, widget: &'static str, text: &str, rect: Rect) {
        if text.is_empty() || rect.area() <= 0.0 {
            return;
        }
        self.painted_labels
            .borrow_mut()
            .push(tilo_ui::window_toolbar::BarLabel::new(widget, text, rect));
    }

    /// The words the bar painted in its last drawing, each at the place its ink stands: the
    /// window's name in its tab, its location, a notice, the words its row's pickers show.
    #[must_use]
    pub fn painted_labels(&self) -> Vec<tilo_ui::window_toolbar::BarLabel> {
        let mut labels = self.painted_labels.borrow().clone();
        labels.extend_from_slice(self.toolbar_row.painted_labels());
        let mut seen = std::collections::HashSet::new();
        labels.retain(|label| {
            seen.insert((
                label.widget,
                label.text.clone(),
                label.rect.map(f64::to_bits),
            ))
        });
        labels
    }

    /// [`Widget::draw`] of everything the bar shows, at `transform`.
    pub(super) fn draw_fresh(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, tr, theme, mut env) = ctx.parts();
        self.drag_lift_duration = theme.tokens.motion.durations.fast();
        self.painted_labels.borrow_mut().clear();
        self.busy_drawn = (!self.busy_since.is_empty())
            .then(|| self.busy_pose_at(tilo_ui_base::motion::frame_now()));
        if self.tab_rects.len() != self.tabs.len() {
            return;
        }
        self.face_metrics = FaceMetrics::of(theme);
        self.record_face_demand(&env);
        self.pill_faces = (0..self.tabs.len())
            .map(|i| self.fit_pill_faces(i, &env))
            .collect();
        let layout_t = self.layout_progress_at(tilo_process_services::time::now());
        // A title elides to the pill as it is drawn, so a pill on its way to another width never
        // cuts its name at the width it will take.
        let mut titles = Vec::with_capacity(self.tabs.len());
        for i in 0..self.tabs.len() {
            let r = self
                .drawn_tab_rect(i, layout_t)
                .or_else(|| self.tab_rects.get(i).copied());
            titles.push(match r {
                Some(r) => self.visible_title_in(i, tr, theme, r),
                None => self.visible_title(i, tr, theme),
            });
        }
        self.visible_titles = titles;

        let fade_window = insert_fade();
        self.inserted_at.retain(|_, started| {
            tilo_process_services::time::now().saturating_duration_since(*started) < fade_window
        });
        if self.selection_move.is_some_and(|(_, _, started)| {
            tilo_process_services::time::now().saturating_duration_since(started) >= fade_window
                || !theme.motion().moves()
        }) {
            self.selection_move = None;
        }

        self.draw_pills(
            &mut tilo_ui_base::draw::DrawCtx::new(scene, transform, tr, theme, env.clone()),
            layout_t,
            fade_window,
        );
        self.draw_rename(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            tr,
            theme,
            env.clone(),
        ));
        // The tab list's focus ring comes and goes with keyboard focus: a
        // damage part around the active pill, not a repaint of the bar.
        let focus = tilo_ui_base::scene_parts::PartKey::new("ui.tab-focus", ());
        tilo_ui_base::scene_parts::part_drawn(scene, focus, |scene| {
            self.draw_keyboard_focus(scene, transform, theme)
        });
        self.draw_new_tab_chip(scene, transform, tr, theme);
        self.draw_opened_by_chip(scene, transform, tr, theme);
        if self.window_controls {
            let now = tilo_ui_base::motion::frame_now();
            let motion = self.motion;
            for (control, _) in self.controls.iter() {
                let on =
                    self.hover_control == Some(control) || self.pressed_control == Some(control);
                self.control_lifts[control.index()].set(on, motion, now);
            }
            self.controls.paint(
                scene,
                transform,
                theme,
                crate::widget::window_controls::ControlsState {
                    hovered: self.hover_control,
                    pressed: self.pressed_control,
                    resize: self.resize,
                    lifts: [
                        self.control_lifts[0].level(now),
                        self.control_lifts[1].level(now),
                        self.control_lifts[2].level(now),
                    ],
                },
            );
            self.draw_history_action(scene, transform, tr, theme);
        }
        if self.window_controls {
            // A frame of a tab switch or of the 1↔2 tabs motion moves the
            // slots: follow them here, where every frame passes.
            if self.tabbed_in_flight() {
                let rect = self.toolbar_row_rect();
                self.toolbar_row.lay_out(rect);
            }
            let area = self.rect.union(self.toolbar_row.row()).inflate(2.0, 2.0);
            let key = tilo_ui_base::scene_parts::PartKey::new(
                "ui.window-toolbar-row",
                &self.group_id_tag,
            );
            let row = &mut self.toolbar_row;
            tilo_ui_base::scene_parts::part(
                scene,
                key,
                vec![transform.transform_rect_bbox(area)],
                |scene| {
                    scene.push_clip_layer(vello::peniko::Fill::NonZero, transform, &area);
                    row.paint(&mut tilo_ui_base::draw::DrawCtx::new(
                        scene,
                        transform,
                        tr,
                        theme,
                        env.clone(),
                    ));
                    scene.pop_layer();
                },
            );
        }
        self.draw_closing_tabs(scene, transform, tr, theme);
        self.draw_drop_indicator(scene, transform, theme);
        self.draw_drag_ghost(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            tr,
            theme,
            env.clone(),
        ));
    }

    /// The window's History toggle: the app's action, so it wears the app's
    /// face on the window's ground — the pill beside it is the window's.
    fn draw_history_action(
        &self,
        scene: &mut Scene,
        transform: Affine,
        tr: &mut TextRenderer,
        theme: &Theme,
    ) {
        if self.history_action.area() <= 0.0 {
            return;
        }
        let open = self
            .history
            .get(&self.active_id)
            .is_some_and(|control| control.is_open());
        crate::widget::window_controls::paint_icon_button(
            scene,
            transform,
            tr,
            theme,
            (self.history_action, icons::Icon::History),
            crate::widget::window_controls::ButtonFace {
                hovered: self.history_action_hover,
                pressed: self.history_action_pressed,
                on: open,
                enabled: true,
                destructive: false,
                primary: false,
            },
        );
    }

    pub(super) fn touch(&mut self) {
        self.paint_epoch = self.paint_epoch.wrapping_add(1);
    }

    /// Whether the bar draws the same at any moment: nothing of it moves on
    /// its own (curves, a turning busy arc), and no field with a caret is
    /// edited in it.
    pub(super) fn at_rest(&self) -> bool {
        !self.needs_animation_frame()
            && self.rename.is_none()
            && !self.toolbar_row.is_editing()
            && !self.toolbar_row.popup_open()
    }

    /// Whether the bar's held drawing is the drawing it would make now: the
    /// bar is at rest, and nothing it draws from changed since it was made.
    /// Answers without building the list of people again.
    pub(super) fn replays(
        &self,
        transform: Affine,
        theme: &Theme,
        env: &tilo_ui_base::draw::DrawEnv<'_>,
    ) -> bool {
        self.painted.as_ref().is_some_and(|painted| {
            painted.epoch == self.paint_epoch
                && painted.transform == transform
                && painted.theme == *theme
                && self.at_rest()
                && self.same_people(&painted.seen, env)
        })
    }

    pub(super) fn people_seen(&self, env: &tilo_ui_base::draw::DrawEnv<'_>) -> Vec<PersonSeen> {
        let mut seen = Vec::new();
        for tab in &self.tabs {
            for face in env
                .sites
                .get(&tab_presence_key(tab.id))
                .map_or(&[][..], Vec::as_slice)
            {
                seen.push(PersonSeen {
                    tab: tab.id,
                    colour: face.colour,
                    dims: face.dimmed,
                    agent: face.agent,
                    name: face.name.clone(),
                });
            }
        }
        seen
    }

    /// [`Widget::needs_redraw`] — the bar is clean only while the drawing it
    /// holds is the drawing it would make now — its own state unmoved
    /// ([`TabBar::touch`]), still at rest, and the same people on its tabs.
    pub(super) fn painted_bar_needs_redraw(&self) -> bool {
        self.painted.as_ref().is_none_or(|painted| {
            painted.epoch != self.paint_epoch
                || !self.at_rest()
                || tilo_ui_base::presence::frame::frame(|presence| {
                    !self.same_people(&painted.seen, &presence.draw_env())
                })
                .unwrap_or(false)
        })
    }

    /// Whether `seen` — the people a drawing was made of — are the people on
    /// the bar's tabs now. Walks the same order [`TabBar::people_seen`]
    /// builds, so it answers without building that list.
    fn same_people(&self, seen: &[PersonSeen], env: &tilo_ui_base::draw::DrawEnv<'_>) -> bool {
        *seen == self.people_seen(env)
    }

    /// [`Widget::draw`] — a bar at rest whose own state, theme, placement
    /// and the people on its tabs are as when it was last drawn shows that
    /// drawing again ([`TabBar::replays`]); anything else draws it afresh.
    pub(super) fn paint_or_replay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, tr, theme, mut env) = ctx.parts();
        if self.replays(transform, theme, &env) {
            if let Some(painted) = self.painted.as_ref() {
                tilo_ui_base::scene_parts::append(
                    scene,
                    &painted.scene,
                    painted.parts.as_ref(),
                    None,
                );
            }
            return;
        }
        let _drawn = tilo_actions::profiling::Phase::start("ui.tab_bar.draw");
        let mut own = Scene::new();
        let ((), parts) = tilo_ui_base::scene_parts::record(&mut own, |own| {
            self.draw_fresh(&mut tilo_ui_base::draw::DrawCtx::new(
                own,
                transform,
                tr,
                theme,
                env.clone(),
            ));
        });
        let drawn = self.paint_epoch;
        if self.toolbar_row.take_measured() && self.strip_squeezes_parts() {
            self.lay_out_toolbar_row();
        }
        tilo_ui_base::scene_parts::append(scene, &own, parts.as_ref(), None);
        #[cfg(test)]
        {
            self.fresh_draws = self.fresh_draws.saturating_add(1);
        }
        let seen = self.people_seen(&env);
        self.painted = self.at_rest().then(|| PaintedBar {
            epoch: drawn,
            transform,
            theme: theme.clone(),
            seen,
            scene: own,
            parts,
        });
    }

    /// A tab's content mark in its leading slot: a turning arc while busy
    /// (a still three-quarter ring under reduced motion), a speaker while it
    /// plays or is muted, lifted under the pointer since a click on it
    /// mutes or unmutes.
    pub(super) fn draw_pill_mark(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        rect: Rect,
        (id, mark): (u64, TabMark),
        ink: vello::peniko::Color,
    ) {
        match mark {
            TabMark::Busy => {
                let now = tilo_process_services::time::now();
                let turn = if self.busy_turns(id, now) {
                    // In indicator steps: the arc turns 30 times a second.
                    let t =
                        tilo_ui_base::animation::indicator_elapsed(busy_epoch(), now).as_secs_f64();
                    t.fract() * std::f64::consts::TAU
                } else {
                    0.0
                };
                let radius = rect.width().min(rect.height()) / 2.0 - 1.5;
                let arc = vello::kurbo::Arc::new(
                    rect.center(),
                    (radius, radius),
                    turn,
                    std::f64::consts::TAU * 0.75,
                    0.0,
                );
                let key = tilo_ui_base::scene_parts::PartKey::new("ui.tab-busy", id);
                let bounds = vec![transform.transform_rect_bbox(rect.inflate(2.0, 2.0))];
                tilo_ui_base::scene_parts::part(scene, key, bounds, |scene| {
                    scene.stroke(
                        &vello::kurbo::Stroke::new(1.5).with_caps(vello::kurbo::Cap::Round),
                        transform,
                        ink,
                        None,
                        &arc,
                    );
                });
            }
            TabMark::Playing | TabMark::Muted => {
                if rect.inflate(2.0, 2.0).contains(self.last_cursor) {
                    scene.fill(
                        vello::peniko::Fill::NonZero,
                        transform,
                        theme
                            .tokens
                            .colors
                            .lift_on(theme.tokens.colors.surfaces.content, 1.0),
                        None,
                        &RoundedRect::from_rect(
                            rect.inflate(2.0, 2.0),
                            f64::from(theme.tokens.radii.item),
                        ),
                    );
                }
                let icon = if mark == TabMark::Muted {
                    icons::Icon::VolumeX
                } else {
                    icons::Icon::Volume2
                };
                icons::draw_icon(
                    scene,
                    transform,
                    rect,
                    icon,
                    ink,
                    icons::LUCIDE_DEFAULT_STROKE_PX,
                );
            }
        }
    }
}
