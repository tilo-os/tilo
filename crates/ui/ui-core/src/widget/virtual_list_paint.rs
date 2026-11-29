//! The list's frame, painted: the rows the viewport holds, the bar beside them, a row's
//! menu and the way back to what is new, drawn where they stand.

use vello::kurbo::{Affine, Rect, RoundedRect};

use tilo_ui_base::paint::PaintCtx;

use super::RowSelection;
use super::VirtualRows;
use super::remount::row_kept;
use super::shown::ListShown;
use tilo_ui_base::widget::DrawChild;

impl VirtualRows {
    pub(super) fn paint(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        self.painted_lifts.clear();
        self.painted_chevrons.clear();
        self.corners = tilo_ui_controls::widget::scrollbar::SurfaceCorners::seen(theme, transform);
        self.reduce_motion = theme.reduce_motion;
        if self.reduce_motion {
            self.scroll.momentum.stop();
        }
        let now = tilo_ui_base::motion::frame_now();
        self.arrivals.mark_drawn(now);
        self.start_row_motion(self.feel.over(theme.motion()));
        self.motion = self.feel.over(theme.motion());
        self.scroll.momentum.set_view(
            self.viewport.viewport(),
            self.scroll_metrics().overflows(),
            self.motion,
        );
        let opacity = self.scroll.to.opacity(tilo_ui_base::motion::frame_now());
        let moved = self.moved_since_presented();
        let presented = self.shown.presented().map(|shown| shown.position);
        self.shown.note(ListShown {
            offset: self.viewport.offset(),
            give: self.give(),
            position: presented
                .zip(moved)
                .map_or(self.viewport.offset(), |(position, moved)| position - moved),
            moved_known: moved.is_some(),
            rect: self.rect,
            transform: tilo_ui_base::scroll_copy::on_screen(transform),
            beside_bar: self.rows_beside_bar,
            chrome: self.chrome_fingerprint(),
            in_motion: !self.row_motion.is_empty() || opacity < 1.0,
            first_shown: self.first_shown_row(),
            overlay: self.scrollbar_track(),
            places: self.places_near(),
            headings: self.headings_drawn(),
        });
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            vello::peniko::BlendMode::default(),
            opacity,
            transform,
            &self.drawn(),
        );
        let accent = theme.tokens.colors.intent.accent_ink;
        let frame_transform = transform;
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "kurbo Affine composition is floating-point matrix math"
        )]
        let transform = transform * Affine::translate((0.0, -self.give()));
        self.push_row_selection();
        let near = self.placed_near();
        let boxes: Vec<(Option<Rect>, bool)> = self
            .mounted
            .iter()
            .enumerate()
            .map(|(at, row)| {
                if !near.contains(&at) {
                    return (None, false);
                }
                let growing = self.growth.iter().any(|(key, _)| key == &row.key);
                (self.row_box(row.index), growing)
            })
            .collect();
        let selections: Vec<RowSelection> = self
            .mounted
            .iter()
            .map(|row| self.row_selection(row.index))
            .collect();
        let now = tilo_ui_base::motion::frame_now();
        let poses: Vec<(f64, f32)> = self
            .mounted
            .iter()
            .map(|row| self.row_motion.pose(&row.key, now))
            .collect();
        let pending_shape = self.pending_shape();
        let tree = self.tree.clone();
        let chevrons = self.chevrons();
        // The row that grew into its item keeps its chevron on its own line, where it starts.
        let open = self.open.clone();
        let line_height = self.row_line;
        let guide_color = tilo_ui_base::surface::edge_on(theme.tokens.colors.surfaces.content);
        let _kept = tilo_ui_base::draw_cull::keep_scope(
            scene,
            self.draw_keep(
                tilo_ui_base::scroll_copy::on_screen(frame_transform),
                opacity,
                now,
            ),
        );
        let focused = self.focused_key.as_ref().filter(|_| self.is_focused);
        for (((row, (row_rect, growing)), selection), (dy, alpha)) in self
            .mounted
            .iter_mut()
            .zip(boxes)
            .zip(selections)
            .zip(poses)
        {
            let Some(row_rect) = row_rect else {
                continue;
            };
            // A list row paints its chosen state itself, in the box the list would lift it in:
            // its hover and its selection are then one box in one state, never the row's hover
            // as a second, smaller box inside the list's lift, nor a hover hiding the choice.
            // The box stands around the row, the lift's bleed past it on each side, so it keeps
            // the column's gutter and its rounded corners clear of the pane's edges.
            let lift_bleed = self.lift;
            let mut content = crate::widget::row_content_box(row.widget.as_ref());
            let handed = !self.delegate_selection
                && row
                    .widget
                    .as_any_mut()
                    .and_then(|any| any.downcast_mut::<crate::widget::ListRow>())
                    .is_some_and(|list_row| {
                        let around = content.get_or_insert_with(|| {
                            tilo_ui_base::widget::Widget::get_rect(list_row)
                        });
                        let lift_box = super::lift::selection_around(row_rect, *around, lift_bleed);
                        list_row.set_lift_box(Some(lift_box));
                        crate::widget::RowSelectionSink::take_selection(list_row, selection);
                        true
                    });
            let lift = (selection.selected && !self.delegate_selection).then(|| {
                let content = content.unwrap_or(row_rect);
                let painted = super::lift::selection_around(row_rect, content, self.lift);
                self.painted_lifts.push(crate::widget::RowLift {
                    rect: painted,
                    content,
                    bleed: self.lift,
                });
                painted
            });
            let lift = lift.filter(|_| !handed);
            // A row the frame keeps on screen, unchanged, is not drawn
            // again: its selection, its ring and its widget are as they were.
            if focused != Some(&row.key)
                && !growing
                && row_kept(scene, transform, row.widget.as_ref(), lift)
            {
                continue;
            }
            let row_rect = row_rect + vello::kurbo::Vec2::new(0.0, dy);
            let row_transform = transform * Affine::translate((0.0, dy));
            let row_key = tilo_ui_base::scene_parts::begin_item(
                scene,
                tilo_ui_base::scene_parts::item_key("ui.list-row", &row.key),
                transform * Affine::translate((row_rect.x0, row_rect.y0)),
            );
            let faded = alpha < 1.0;
            if faded {
                scene.push_layer(
                    vello::peniko::Fill::NonZero,
                    vello::peniko::BlendMode::default(),
                    alpha,
                    transform,
                    &row_rect.inflate(4.0, 4.0),
                );
            }
            if let Some(lift) = lift {
                let lift = lift + vello::kurbo::Vec2::new(0.0, dy);
                tilo_ui_base::chrome::paint_row_selection_joined(
                    scene,
                    transform,
                    lift,
                    tilo_ui_base::chrome::SelectionState::active(selection.selected),
                    theme.tokens.colors.surfaces.content,
                    theme,
                    selection.join(),
                );
            }
            if self.is_focused
                && !self.rows_paint_focus
                && self.focused_key.as_ref() == Some(&row.key)
            {
                let radius = f64::from(theme.tokens.radii.item);
                tilo_ui_controls::widget::paint_focus_ring(
                    scene,
                    transform,
                    row_rect.inset(-2.0),
                    (radius - 2.0).max(0.0),
                    theme,
                );
            }
            if let Some(place) = self
                .row_presence
                .as_ref()
                .and_then(|place| place(&*self.model, row.index, &row.key))
            {
                let device = transform.transform_rect_bbox(row_rect);
                if let Some(faces) = env.sites.get(&place) {
                    for face in faces {
                        tilo_ui_base::presence::render::paint_mist(
                            scene,
                            theme.tokens.colors.presence.of_rgb(face.colour),
                            device,
                        );
                    }
                }
            }
            let slot = row.widget.get_rect() + vello::kurbo::Vec2::new(0.0, dy);
            let clipped = growing.then(|| {
                let shown = self
                    .viewport
                    .item_height(row.index)
                    .unwrap_or(slot.height());
                Rect::from_points(
                    slot.origin(),
                    vello::kurbo::Point::new(slot.x1, slot.y0 + shown.min(slot.height())),
                )
            });
            if let Some(clip) = clipped {
                scene.push_layer(
                    vello::peniko::Fill::NonZero,
                    vello::peniko::BlendMode::default(),
                    1.0,
                    transform,
                    &clip,
                );
            }
            self.arrivals.paint(
                &row.key,
                pending_shape,
                &mut PaintCtx::new(scene, transform, text_renderer, theme),
                slot,
                now,
                &mut |ctx| {
                    row.widget
                        .draw_child(ctx.scene, row_transform, ctx.text, theme, &env);
                },
            );
            if let Some(marks) = tree.as_ref() {
                let shown = row.widget.get_rect();
                let shown = if shown.height() > 0.0 {
                    shown
                } else {
                    row_rect
                };
                let line = Rect::new(row_rect.x0, shown.y0, row_rect.x1, shown.y1);
                let line = if open.as_ref() == Some(&row.key) && line.height() > line_height {
                    Rect::new(line.x0, line.y0, line.x1, line.y0 + line_height)
                } else {
                    line
                };
                if self.indent_guides {
                    chevrons.paint_guides(
                        scene,
                        transform,
                        theme,
                        marks.depth(&row.key),
                        line,
                        crate::ColorCompat::with_alpha_factor(guide_color, alpha),
                    );
                }
                let folded = marks.is_folded(&row.key) || open.as_ref() == Some(&row.key);
                // A row on its way shows its placeholder alone: nothing to open or fold yet.
                let arrived = row.state == super::MountedRowState::Ready;
                if arrived {
                    chevrons.paint(marks, scene, transform, theme, &row.key, line, folded);
                }
                if arrived && let Some(rect) = chevrons.rect(marks, theme, &row.key, line, folded) {
                    self.painted_chevrons
                        .push(crate::widget::virtual_list::RowChevron { rect: rect.0, line });
                }
            }
            if clipped.is_some() {
                scene.pop_layer();
            }
            if faded {
                scene.pop_layer();
            }
            tilo_ui_base::scene_parts::end_widget(scene, row_key);
        }
        self.draw_bands(scene, transform, text_renderer, theme);
        self.place_rename();
        if let Some(field) = self.rename.as_mut() {
            field
                .input
                .draw_child(scene, transform, text_renderer, theme, &env);
        }
        if let Some(preview) = self.reorder.preview() {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                accent,
                None,
                &preview,
            );
        }
        scene.pop_layer();
        let transform = frame_transform;

        if let Some(bar) = &self.overlay_bar {
            bar.note_offset(self.viewport.offset());
            bar.paint(scene, transform, self.rect, self.scroll_metrics(), theme);
        } else if let Some(track) = self.scrollbar_track() {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                tilo_ui_controls::widget::scrollbar::track_color(theme),
                None,
                &RoundedRect::from_rect(track, track.width() / 2.0),
            );
            self.vbar
                .draw(scene, transform, track, self.scroll_metrics(), theme, false);
        }
        if let Some(pill) = self.jump_face() {
            pill.paint(&mut PaintCtx::new(scene, transform, text_renderer, theme));
        }
    }
}
