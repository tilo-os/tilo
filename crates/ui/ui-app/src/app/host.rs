// Frame layout and drawing shared by every host of App, and App's host-facing
// behaviour. The native event-loop runner is `app/native_runner.rs`.

// Only the frame's own draw passes draw widgets as children; the portable
// toolkit has no window to draw.
use tilo_ui_base::widget::DrawChild;

/// Snapshot widget damage while its draw-updated geometry still describes the
/// scene being submitted. Callers deliberately clear dirty flags afterwards.
fn collect_submitted_widget_damage(widget: &dyn Widget, regions: &mut Vec<KurboRect>) {
    widget.collect_damage(regions);
}

/// Split out of `AppHandler::handle_redraw_requested` (`clippy::too_many_lines`).
/// Draws the root widget, its overlay, the action palette, and any visible
/// tooltip into `scene`. Returns the transform and logical window rect the
/// rest of the frame (remote presence, debug outlines, HUD)
/// draws with, the draw-pass duration for the perf log line, and what was
/// painted outside the widgets' layout boxes (an overlay, history chrome, a
/// dialog, the palette; the tooltip's bounds), which their damage does not
/// cover. Tests draw through it; hosts through [`draw_frame_content_with`].
#[cfg(all(feature = "native", any(test, feature = "test-support")))]
fn draw_frame_content(
    app: &mut App,
    scene: &mut Scene,
    width: u32,
    height: u32,
    scale_factor: f32,
    t_draw_start: Option<tilo_process_services::time::Instant>,
) -> DrawnFrame {
    draw_frame_content_with(
        app,
        scene,
        (width, height),
        scale_factor,
        t_draw_start,
        None,
    )
}

/// [`draw_frame_content`], for a host that culls the frame
/// ([`tilo_ui_base::draw_cull`]) when `culled` is given: the widgets then draw
/// into its scene of their own and what is painted over them into its
/// layers', leaving `scene` untouched, for the host to compose once it
/// knows whether the widgets must be drawn again in full
/// ([`redraw_culled_widgets`]).
fn draw_frame_content_with(
    app: &mut App,
    scene: &mut Scene,
    size: (u32, u32),
    scale_factor: f32,
    t_draw_start: Option<tilo_process_services::time::Instant>,
    culled: Option<&mut tilo_ui_base::draw_cull::Scenes>,
) -> DrawnFrame {
    // The motions and the wishes for frames this pass makes are this app's:
    // whichever surface it shares the thread with, its frame is its own.
    // What a widget places again as it paints (a floating panel measured
    // against its labels) lands on this display's pixels as layout does.
    let _grid = tilo_ui_base::widget::layout::enter_device_scale(f64::from(scale_factor));
    // A window that does not hold the keyboard paints no caret: what is typed next lands in the
    // surface that took it.
    let _carets = tilo_ui_base::caret_owner::holding(app.input.keyboard_held);
    let owner = app.motion_owner();
    tilo_ui_base::motion::own(owner, || {
        draw_frame_content_owning(app, scene, size, scale_factor, t_draw_start, culled)
    })
}

#[allow(
    clippy::too_many_lines,
    reason = "frame drawing is one ordered composition pass whose sequencing must remain explicit"
)]
fn draw_frame_content_owning(
    app: &mut App,
    scene: &mut Scene,
    (width, height): (u32, u32),
    scale_factor: f32,
    t_draw_start: Option<tilo_process_services::time::Instant>,
    mut culled: Option<&mut tilo_ui_base::draw_cull::Scenes>,
) -> DrawnFrame {
    // What the tree holds was drawn from the permissions of that frame. A
    // change since moves what guarded widgets paint with nothing in the tree
    // marking it: the retained drawings go, and this frame draws them again.
    if app.permissions_moved() {
        app.root_widget.release_scene_cache();
        #[cfg(feature = "model")]
        {
            app.painted_permissions = tilo_actions::verdicts::shared_revision();
        }
    }
    // Every motion this frame reads is read at this instant or later.
    let motions_at = tilo_ui_base::motion::frame_now();
    app.restore_physical_configuration();
    let __prof_resources = app
        .profiler
        .as_ref()
        .map(|_| tilo_process_services::time::now());
    #[cfg(test)]
    let availability_probe = crate::frame_probe::span("draw.availability");
    app.refresh_control_action_availability();
    #[cfg(test)]
    drop(availability_probe);
    if let Some(p) = app.profiler.as_mut() {
        p.record_since(
            crate::profiling::Pass::ResourceAvailability,
            __prof_resources,
        );
    }
    let _phase = tilo_actions::profiling::Phase::start("ui.draw");
    // Widget rects are logical; this transform rasterises at the physical
    // resolution, so the frame stays crisp at any fractional scale.
    let transform = tilo_ui_base::scale::composite_transform(f64::from(scale_factor));
    let (vp_w, vp_h) = tilo_ui_base::scale::logical_size((width, height), f64::from(scale_factor));
    let window_rect = KurboRect::new(0.0, 0.0, vp_w, vp_h);
    // The window's own shape, where this scene draws it: what runs along
    // its edges (a scroll bar) keeps out of its rounded corners.
    app.theme.surface = app.window_surface(window_rect, transform);
    let prev_vp = app.presence_ctx.push_viewport(window_rect);
    // No GPU damage clip: vello allocates a fresh `target_texture` per
    // frame, so clipping out a static region would just paint background
    // instead of preserving the last frame.
    let __prof_draw = app
        .profiler
        .as_ref()
        .map(|_| tilo_process_services::time::now());
    let secrets = tilo_ui_base::secret_paint::SecretPaint::begin();
    // A host that splits this scene into damage parts (an app in a tile)
    // compares what is painted around the widgets itself: the window's
    // chrome and layers are parts the size of the window, which repaint it
    // only when they change.
    let tracked = tilo_ui_base::scene_parts::is_tracked(scene);
    let window_bounds = vec![transform.transform_rect_bbox(window_rect)];
    if tracked {
        tilo_ui_base::scene_parts::begin(
            scene,
            tilo_ui_base::scene_parts::PartKey::new("ui.history", ()),
        );
    }
    // Untracked, History's paint is compared with the last presented
    // frame's: an unchanged toolbar under the live app is no layer.
    #[cfg_attr(not(feature = "model"), allow(unused_mut))]
    let mut history_changed = false;
    #[cfg(feature = "model")]
    if let Some(history) = &mut app.history {
        if tracked {
            history.draw_child(
                scene,
                transform,
                &mut app.text_renderer,
                &app.theme,
                &app.presence_ctx.draw_env(),
            );
        } else {
            history_changed = history.draw_compared(
                scene,
                transform,
                &mut app.text_renderer,
                (&app.theme, &app.presence_ctx),
            );
        }
    }
    if tracked {
        tilo_ui_base::scene_parts::end(scene, window_bounds.clone());
    }
    let app_live = app.app_visible();
    // History mode that hides the live app is a layer over all of it; one
    // that shows it and paints nothing of its own (or paints in a part)
    // leaves the widgets' damage the whole change.
    let history_shown = history_changed || (app.presents_history() && !app_live);
    // The carets and tags this frame draws are the ones its widgets note now: kept from an
    // earlier frame, a write's caret long gone still stood on its row, and the agent's next
    // step there was taken for wearing its tag already and drew none.
    app.presence_ctx.clear_caret_tags();
    app.presence_ctx.clear_presence_marks();
    app.presence_ctx.clear_presence_paint();
    if app_live {
        // What stands over the widgets and takes the keys (an open menu, a
        // dialog, the send box) holds the keyboard: the field under it keeps
        // its place in the text, and only the field the keys go to paints a
        // caret.
        let carets = tilo_ui_base::caret_owner::shown()
            && app.root_widget.modal_capture().is_none()
            && !app.window_box.is_open();
        if carets != app.input.widget_carets {
            app.input.widget_carets = carets;
            app.root_widget.release_scene_cache();
        }
        let _carets = tilo_ui_base::caret_owner::holding(carets);
        tilo_ui_base::widget::native_view_frame_start(app.root_widget.as_mut());
        let widgets: &mut Scene = match culled.as_deref_mut() {
            Some(culled) => {
                tilo_ui_base::part_paint::backdrop::nest_scene(&culled.widgets);
                tilo_ui_base::draw_cull::bind(&culled.widgets);
                &mut culled.widgets
            }
            None => &mut *scene,
        };
        app.root_widget.draw_child(
            widgets,
            transform,
            &mut app.text_renderer,
            &app.theme,
            &app.presence_ctx.draw_env(),
        );
        tilo_ui_base::draw_cull::unbind();
    }
    // Culled, what is painted over the widgets is drawn apart from them.
    let scene: &mut Scene = match culled {
        Some(culled) => {
            tilo_ui_base::part_paint::backdrop::nest_scene(&culled.layers);
            &mut culled.layers
        }
        None => scene,
    };
    // Everything from here on paints outside the widgets' layout boxes, where
    // their damage cannot describe it.
    let layer_start = scene.encoding().draw_tags.len();
    // The overlay pass sees the whole window: what escapes a scrolled list's
    // box (a menu opened in it) may go anywhere in the window, and a menu
    // flips and shifts to stay inside it. A scrolled list's clip is not the
    // window, so this replaces the viewport rather than keeping it.
    app.presence_ctx.push_viewport(window_rect);
    // The first of the layers below that painted anything.
    let mut top_layer = history_shown.then_some("history mode");
    let mut painted = |scene: &Scene, layer: &'static str, before: &mut usize| {
        let now = scene.encoding().draw_tags.len();
        if now != *before && !tracked {
            top_layer = top_layer.or(Some(layer));
        }
        *before = now;
    };
    let mut drawn = layer_start;
    if tracked {
        tilo_ui_base::scene_parts::begin(
            scene,
            tilo_ui_base::scene_parts::PartKey::new("ui.layers", ()),
        );
    }
    // The window's top layer, after the app and the window's own chrome:
    // open menus, popovers and modals composite above everything drawn so
    // far, so a modal's scrim covers the History bar and every region. The
    // window stays the presence viewport: a modal covers all of it.
    if app.app_visible() {
        app.root_widget
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                &mut app.text_renderer,
                &app.theme,
                app.presence_ctx.draw_env(),
            ));
        // The box the window was asked for stands over all of it.
        app.window_box
            .draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                &mut app.text_renderer,
                &app.theme,
                app.presence_ctx.draw_env(),
            ));
    }
    painted(scene, "an overlay of the app's widgets", &mut drawn);
    #[cfg(feature = "model")]
    if let Some(history) = &mut app.history {
        history.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            &mut app.text_renderer,
            &app.theme,
            app.presence_ctx.draw_env(),
        ));
    }
    painted(scene, "a history overlay", &mut drawn);
    if let Some(dialog) = app.close_admission.dialog.as_mut() {
        dialog.draw_overlay(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            &mut app.text_renderer,
            &app.theme,
            app.presence_ctx.draw_env(),
        ));
    }
    painted(scene, "the close dialog", &mut drawn);
    // Pointing at what a report is about covers the whole window, over every
    // layer: it is what the pointer and the keys reach until it is done.
    #[cfg(feature = "model")]
    if let Some(pointing) = app.report_pointing.as_ref() {
        pointing.draw(
            scene,
            transform,
            &mut app.text_renderer,
            &app.theme,
            window_rect,
        );
        painted(scene, "pointing at what a report is about", &mut drawn);
    }
    app.presence_ctx.pop_viewport(prev_vp);
    #[cfg(feature = "model")]
    if let Some(ap) = app.actions.action_palette.as_deref_mut() {
        ap.follow_presence(app.theme.motion());
    }
    #[cfg(feature = "model")]
    if let Some(ap) = app
        .actions
        .action_palette
        .as_deref_mut()
        .filter(|p| p.is_presented())
    {
        // The window under its bar: the palette and its scrim leave the
        // bar (the host's chrome, or outside a session the row of the
        // window's parts) clear and live.
        let surface = KurboRect::new(
            0.0,
            app.layout.safe_area.top + app.layout.part_bar_inset,
            f64::from(width) / f64::from(scale_factor),
            f64::from(height) / f64::from(scale_factor),
        );
        let window = app
            .actions
            .palette_window
            .map(|window| window.intersect(surface))
            .filter(|window| window.width() > 0.0 && window.height() > 0.0)
            .unwrap_or(surface);
        let (Point { x: x0, y: y0 }, card_w) = ap.place_in(window, &app.theme);
        match app.palette_source {
            PaletteSource::Owned { .. } => ap.layout(&app.theme, Point::new(x0, y0), card_w),
            #[cfg(feature = "model")]
            PaletteSource::Host => ap.layout_with_text(
                &app.theme,
                Point::new(x0, y0),
                card_w,
                &mut app.text_renderer,
            ),
        }
        ap.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            &mut app.text_renderer,
            &app.theme,
            app.presence_ctx.draw_env(),
        ));
    }
    painted(scene, "the action palette", &mut drawn);
    if let Some(notice) = &app.actions.control_notice {
        let viewport = KurboRect::new(
            0.0,
            0.0,
            f64::from(width) / f64::from(scale_factor),
            f64::from(height) / f64::from(scale_factor),
        );
        notice.draw(
            scene,
            transform,
            &mut app.text_renderer,
            &app.theme,
            viewport,
        );
    }
    painted(scene, "what a control says about its refusal", &mut drawn);
    // The content zoom's level, in the window's bar after it changed.
    app.accessibility.zoom.publish();
    if tracked {
        tilo_ui_base::scene_parts::end(scene, window_bounds);
    }
    let tooltip = draw_visible_tooltip(app, scene, transform, width, height, scale_factor);
    app.set_secret_on_screen(secrets.finish());

    if let Some(p) = app.profiler.as_mut() {
        p.record_since(crate::profiling::Pass::Draw, __prof_draw);
    }
    let t_draw_us = t_draw_start.map_or(0, |t| t.elapsed().as_micros());
    tilo_ui_base::motion::frame_drawn(motions_at);
    DrawnFrame {
        transform,
        window_rect,
        draw_us: t_draw_us,
        top_layer,
        tooltip,
        painted_over: scene.encoding().draw_tags.len() != layer_start,
    }
}

/// What [`draw_frame_content`] drew a frame with, and what it painted over
/// the widgets, where their damage cannot describe it.
struct DrawnFrame {
    /// The transform the rest of the frame draws with.
    transform: Affine,
    /// The window, in logical pixels.
    window_rect: KurboRect,
    /// How long the draw pass took, for the perf log line.
    #[cfg_attr(
        not(feature = "native"),
        expect(
            dead_code,
            reason = "only the native runner's frame log reads it; the start it is measured from is \
                      the draw call's parameter, which every headless caller passes too"
        )
    )]
    draw_us: u128,
    /// What was painted over the widgets (an overlay, history chrome, a
    /// dialog, the palette), the first of them if several.
    top_layer: Option<&'static str>,
    /// Every pixel the tooltip painted over everything else, shadow
    /// included, in scene (physical) coordinates.
    tooltip: Option<KurboRect>,
    /// Whether anything at all was painted over the widgets (an overlay,
    /// a history overlay, a dialog, the palette, the tooltip), tracked in a
    /// damage part or not: a scroll copy would move it with the content.
    painted_over: bool,
}

/// Draw the widgets of a culled frame ([`draw_frame_content_with`]) again
/// in full into `culled`'s scene of theirs, as that draw drew them with
/// `drawn`'s transform: what the frame left out turned out to be repainted.
fn redraw_culled_widgets(
    app: &mut App,
    culled: &mut tilo_ui_base::draw_cull::Scenes,
    drawn: &DrawnFrame,
) {
    // Drawn again on the display's pixels, as the frame's own pass drew them (its transform's scale).
    let _grid = tilo_ui_base::widget::layout::enter_device_scale(drawn.transform.as_coeffs()[0]);
    let widgets = &mut culled.widgets;
    tilo_ui_base::part_paint::backdrop::forget_nested(widgets);
    widgets.reset();
    tilo_ui_base::part_paint::backdrop::nest_scene(widgets);
    let prev_vp = app.presence_ctx.push_viewport(drawn.window_rect);
    let secrets = tilo_ui_base::secret_paint::SecretPaint::begin();
    app.root_widget.draw_child(
        widgets,
        drawn.transform,
        &mut app.text_renderer,
        &app.theme,
        &app.presence_ctx.draw_env(),
    );
    app.presence_ctx.pop_viewport(prev_vp);
    if secrets.finish() {
        app.set_secret_on_screen(true);
    }
}

/// Compose a culled frame's widgets and layers into `scene`, carrying
/// any floating surface drawn into them.
fn compose_culled(scene: &mut Scene, culled: &tilo_ui_base::draw_cull::Scenes) {
    tilo_ui_base::part_paint::backdrop::append_nested(scene, &culled.widgets, Affine::IDENTITY);
    tilo_ui_base::part_paint::backdrop::append_nested(scene, &culled.layers, Affine::IDENTITY);
}

/// Paint the tooltip on screen, if any, and return every pixel it painted
/// in scene coordinates.
fn draw_visible_tooltip(
    app: &mut App,
    scene: &mut Scene,
    transform: Affine,
    width: u32,
    height: u32,
    scale_factor: f32,
) -> Option<KurboRect> {
    app.input.tooltips.tick();
    let current = app
        .input
        .tooltips
        .visible()
        .and_then(|(_, anchor)| app.tooltip_target_at(anchor.center()));
    let viewport = KurboRect::new(
        0.0,
        0.0,
        f64::from(width) / f64::from(scale_factor),
        f64::from(height) / f64::from(scale_factor),
    );
    let (scene, text, theme) = (scene, &mut app.text_renderer, &app.theme);
    let (_, _, bounds, _) = app
        .input
        .tooltips
        .paint(current, text, theme, scene, transform, viewport)?;
    Some(transform.transform_rect_bbox(bounds))
}

/// Paint the presence a window shows over its widgets (peer pointers with
/// their names and edge mist, semantic action activity) into `layer`, each
/// draw site one [`tilo_ui_base::scene_parts`] part bounded by what it painted, so
/// the frame damages only the marks that changed.
///
/// Returns the frame's presence damage in scene (physical) coordinates
/// against the last [`tilo_ui_base::presence::PresenceLayer::presented`] frame, or
/// `None` when the window must repaint: the presence widgets paint from
/// changed, or the layer's damage cannot be proven.
///
/// A pointer that arrived on a desktop scope is the compositor's to draw,
/// and the helper skips it (see `presence::PointerOwner`). Only the
/// *painting* has one owner; the shell threads this same context into its
/// own overlay too.
fn draw_presence_layer(
    app: &mut App,
    layer: &mut tilo_ui_base::presence::PresenceLayer,
    transform: Affine,
    window_rect: KurboRect,
    now: tilo_process_services::time::Instant,
) -> Option<Vec<KurboRect>> {
    use tilo_ui_base::{scene_parts::PartKey, scene_parts::part_drawn};
    // The presence the widgets were just drawn from.
    let widgets_changed = layer.widgets_need_full_repaint(&app.presence_ctx, now);
    app.presence_ctx.prune_interactions(now);
    // Resolve canonical actions against this layout; never match resource
    // labels or retain an arrival-time control id through a rebuild.
    let bindings = if app.presence_ctx.visible_interactions(now).is_empty() {
        Vec::new()
    } else {
        app.refresh_semantic_tree();
        app.with_native_presentation(|root, _, _, _, _| {
            tilo_ui_base::widget::controls::control_action_bindings(root)
        })
        .unwrap_or_default()
    };
    // An agent that said where its caret or selection is in text is there.
    let text_loci = app
        .with_native_presentation(|root, _, _, _, _| {
            tilo_ui_base::presence::capability::agent_text_loci(
                root,
                &app.theme,
                &app.presence_ctx,
                &app.presence_ctx.visible_interactions(now),
            )
        })
        .unwrap_or_default();
    layer.record(|scene| {
        part_drawn(scene, PartKey::new("ui.remote-presence", ()), |scene| {
            tilo_ui_base::presence::draw_remote_presence(
                window_rect,
                &mut tilo_ui_base::draw::DrawCtx::new(
                    scene,
                    transform,
                    &mut app.text_renderer,
                    &app.theme,
                    app.presence_ctx.draw_env(),
                ),
            )
        });
        part_drawn(scene, PartKey::new("ui.action-presence", ()), |scene| {
            let before = scene.encoding().draw_tags.len();
            app.floating.drawn_action_markers = crate::action_locus::draw_action_presence(
                &mut tilo_ui_base::paint::PaintCtx::new(
                    scene,
                    transform,
                    &mut app.text_renderer,
                    &app.theme,
                ),
                &mut app.presence_ctx,
                &app.accessibility.semantic_tree,
                &bindings,
                &text_loci,
                window_rect,
                (
                    app.window.app_id.as_deref().unwrap_or("native-primary"),
                    &|id| {
                        crate::bound_dispatch::find_resource(
                            app.root_widget.as_ref(),
                            &app.state.doc,
                            id,
                        )
                        .map(|resource| resource.label)
                    },
                ),
                now,
            );
            // Outlines, labels and markers share no
            // bounds; activity is rare and brief, so it damages the window
            // while it paints and on the frame it stops.
            if scene.encoding().draw_tags.len() == before {
                Vec::new()
            } else {
                vec![transform.transform_rect_bbox(window_rect)]
            }
        });
    });
    let damage = layer.damage();
    if widgets_changed { None } else { damage }
}

/// Where members' marks painted over the widgets (`layer`, with this
/// frame recorded) are on screen and this frame, in whole device pixels of
/// the `physical_viewport`: what a scroll copy beneath them repaints
/// ([`tilo_ui_base::scroll_copy::marks_over_copies`]). `None` when the marks
/// cannot be bounded, and scrolls beneath them repaint instead of copying.
fn peer_marks(
    layer: &tilo_ui_base::presence::PresenceLayer,
    bounds: &mut tilo_ui_base::scene_parts::DrawBounds,
    physical_viewport: KurboRect,
) -> Option<tilo_ui_base::presence::LayerMarks> {
    if !layer.paints() {
        return Some(tilo_ui_base::presence::LayerMarks::default());
    }
    let marks = layer.marks(bounds)?;
    // As the layer's damage is submitted: bounds already cover
    // antialiasing; whole pixels plus one absorb rounding.
    let device = |rects: Vec<KurboRect>| -> Vec<KurboRect> {
        rects
            .into_iter()
            .map(|rect| rect.expand().inflate(1.0, 1.0).intersect(physical_viewport))
            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
            .collect()
    };
    Some(tilo_ui_base::presence::LayerMarks {
        shown: device(marks.shown),
        painted: device(marks.painted),
    })
}

#[cfg(any(feature = "native", test))]
/// Turn a frame's widget damage (`regions`, logical, as collected) into the
/// regions it submits (physical), with the presence layer's damage
/// (`presence`, physical, from [`draw_presence_layer`]) added. Returns
/// `false` when damage cannot describe the frame and it must repaint the
/// window instead.
///
/// `content_marks`: widgets paint members' carets, selections or
/// activity, placed from their own content and labelled with name chips
/// that hang outside the widget. A widget that changes can move those marks
/// without reporting where they were, so a frame with widget damage
/// repaints the window. A frame where only the presence layer changed (a
/// peer's pointer moving) keeps to its marks.
fn submit_presence_damage(
    regions: &mut Vec<KurboRect>,
    presence: &[KurboRect],
    content_marks: bool,
    scale: f64,
    physical_viewport: KurboRect,
) -> bool {
    if content_marks && !regions.is_empty() {
        return false;
    }
    for rect in regions.iter_mut() {
        *rect = KurboRect::new(
            rect.x0 * scale,
            rect.y0 * scale,
            rect.x1 * scale,
            rect.y1 * scale,
        )
        .inflate(16.0 * scale, 16.0 * scale)
        .intersect(physical_viewport);
    }
    // Presence bounds already cover antialiasing; whole pixels plus one
    // absorb rounding.
    regions.extend(
        presence
            .iter()
            .map(|rect| rect.expand().inflate(1.0, 1.0).intersect(physical_viewport)),
    );
    regions.retain(|rect| !rect.is_zero_area());
    true
}

/// Complete a native CPU frame only after drawing and damage collection.
/// Deferred or aborted frames retain return ownership for the next completed
/// frame, so dirty state and accessibility publication stay tied to pixels.
fn complete_native_frame_content(app: &mut App, publish_accessibility: impl FnOnce(&mut App)) {
    app.root_widget.mark_drawn();
    #[cfg(feature = "model")]
    if let Some(history) = &mut app.history {
        // History's own chrome is drawn from this window's frame as the app is:
        // a control it keeps dirty after being drawn would ask for every frame
        // to come.
        history.mark_drawn();
        history.paint_presented();
    }
    // The tree as this frame drew it: a rebuild or a theme made again after
    // now repaints whole on its own account.
    app.note_frame_drawn();
    publish_accessibility(app);
    // The controls the frame just drew are the ones the person sees: kept here, before the shell
    // is told what it drew, so the one walk of the tree serves both the listing and the shell.
    #[cfg(feature = "native")]
    app.keep_drawn_frame_targets();
    // A press made before the next frame is aimed at what this one shows.
    #[cfg(feature = "native")]
    app.keep_drawn_pointables();
    // What the shell lists and presses of this window is what the frame it just presented shows:
    // the pass that sends between frames runs before the next paint, so a window that told the
    // shell only then was a page behind the one on screen.
    #[cfg(feature = "native")]
    app.tell_shell_the_drawn_frame();
    // A surface app has no shell connection: its drawn frame is told over the surface's own
    // socket, for the same reason and at the same point.
    #[cfg(all(feature = "native", feature = "model", feature = "local-daemons"))]
    app.tell_surface_the_drawn_frame();
    #[cfg(feature = "model")]
    {
        app.finish_history_return_frame();
    }
}

/// Split out of `AppHandler::handle_redraw_requested` (`clippy::too_many_lines`).
/// `None` means taffy layout computation failed and the caller must abandon
/// the frame; otherwise `(relayout_branch, compute_us, apply_us)` for the
/// perf log line.
fn run_layout_pass(
    app: &mut App,
    root_node: NodeId,
    width: u32,
    height: u32,
    scale_factor: f32,
    structure_rebuilt: bool,
    native_host: Option<&tilo_ui_base::widget::NativeViewHost<'_>>,
) -> Option<(bool, u128, u128)> {
    // What a motion noted as it was laid out (one that advances in its
    // layout) is laid out in the next frame: it is this window's, not a
    // host's around it (an app hosted in a tile is laid out as its host
    // paints), whose own notes stand.
    let outer = tilo_ui_base::widget::take_layout_moved();
    // What a widget asked to show since the last pass (the row a key reached in a list
    // that does not scroll itself) is laid out where it shows.
    let _ = app.reveal_asked();
    // Every edge laid out in this pass lands on one of this display's pixels.
    let _grid = tilo_ui_base::widget::layout::enter_device_scale(f64::from(scale_factor));
    let _room = enter_window_room(width, height, scale_factor);
    let result = lay_out_window(
        app,
        root_node,
        (width, height),
        scale_factor,
        structure_rebuilt,
        native_host,
    );
    app.layout.layout_dirty |= tilo_ui_base::widget::take_layout_moved();
    if outer {
        tilo_ui_base::widget::note_layout_moved();
    }
    result
}

/// Build and lay out in the window's room ([`tilo_ui_base::widget::layout::layout_room`]): its
/// size in logical pixels, from its `width` and `height` in device pixels at `scale_factor`.
pub(crate) fn enter_window_room(
    width: u32,
    height: u32,
    scale_factor: f32,
) -> tilo_ui_base::widget::layout::LayoutRoomGuard {
    let (width, height) =
        tilo_ui_base::scale::logical_size((width, height), f64::from(scale_factor));
    tilo_ui_base::widget::layout::enter_layout_room(vello::kurbo::Size::new(width, height))
}

/// [`run_layout_pass`] of the window's own widgets.
#[allow(
    clippy::too_many_lines,
    reason = "one bounded solve/recompose/focus/mount lifecycle keeps ownership and final-frame ordering explicit"
)]
fn lay_out_window(
    app: &mut App,
    root_node: NodeId,
    (width, height): (u32, u32),
    scale_factor: f32,
    structure_rebuilt: bool,
    native_host: Option<&tilo_ui_base::widget::NativeViewHost<'_>>,
) -> Option<(bool, u128, u128)> {
    use tilo_ui_base::{
        widget::layout::CompositionFocus, widget::layout::composition_geometry,
        widget::layout::settle_widget_composition,
    };
    let _phase = tilo_actions::profiling::Phase::start("ui.layout");
    // The app's frame starts under the host's chrome and, outside a Tilo
    // session, under the row of its window-bar parts.
    let area = tilo_ui_base::scale::SafeArea {
        top: app.layout.safe_area.top + app.layout.part_bar_inset,
        ..app.layout.safe_area
    };
    let (content_origin, logical) = area.content(tilo_ui_base::scale::logical_size(
        (width, height),
        f64::from(scale_factor),
    ));
    app.layout.content_origin = content_origin;
    if app.close_admission.dialog.is_some() {
        app.layout_close_dialog(logical);
        app.layout.layouts = app.layout.layouts.wrapping_add(1);
        app.layout.last_pass = runtime::LayoutPass {
            measured: true,
            ..runtime::LayoutPass::default()
        };
        return Some((true, 0, 0));
    }
    #[cfg(feature = "model")]
    {
        #[cfg(test)]
        let history_probe = crate::frame_probe::span("layout.history");
        app.refresh_framework_history(logical.0);
        #[cfg(test)]
        drop(history_probe);
    }
    let viewport_changed = app.layout.last_layout_logical != Some(logical);
    // Another display scale is another pixel grid to round the edges onto: the
    // tree is solved again, though nothing that composes from its size changed.
    let grid_changed = app.layout.last_layout_scale != Some(scale_factor);
    if !app.layout.layout_dirty && !viewport_changed && !grid_changed {
        // A sync that moved nothing (a worker's answer, a timer) can still
        // have changed what the app publishes.
        #[cfg(feature = "model")]
        {
            owe_changed_action_surface(app, false);
        }
        // Nothing moved: the pass placed nothing, and kept the tree.
        app.layout.last_pass = runtime::LayoutPass {
            placed_partly: true,
            ..runtime::LayoutPass::default()
        };
        return Some((false, 0, 0));
    }
    let counted = tilo_ui_base::widget::counts::read();
    // Bounds, and what the widgets lay out, may move.
    app.mark_semantic_tree_stale();
    // A relayout that moves nothing leaves every pixel outside the dirty
    // widgets as it was, so their damage is the whole change. Typing into a
    // fixed-size field relayouts on every key; repainting the whole window
    // for it made per-key work scale with the display instead of the field.
    let geometry_before =
        (!structure_rebuilt && !app.layout.structure_dirty && !app.presents_history())
            .then(|| crate::pointer_replay::widget_geometry(app.root_widget.as_ref()));
    let mut t_compute_us = 0u128;
    let mut t_apply_us = 0u128;
    let mut current_root = root_node;
    let mut recomposed = false;
    let view = crate::view::capability::view_state(app.root_widget.as_ref());
    // A pending structural rebuild means the old map may already contain
    // removed controls. Capture only from an admitted, unchanged topology.
    app.layout.structure_dirty |= app.take_composition_dirty();
    let pending = app
        .actions
        .focus_after_rebuild
        .take()
        .filter(|_| app.layout.structure_dirty);
    let refocus = pending.is_some();
    let focus = if let Some(pending) = pending {
        Some(pending)
    } else if app.layout.structure_dirty {
        CompositionFocus::capture_live(app.root_widget.as_ref())
    } else {
        // SAFETY: the admitted maps belong to App's unchanged exclusive tree.
        unsafe { CompositionFocus::capture(app.focused_node, &app.layout.node_map, &app.bindings) }
    };
    let must_compute = structure_rebuilt
        || app.layout.unsolved
        || app.layout.structure_dirty
        || app.layout.remount
        || viewport_changed
        || grid_changed
        || scroll_opt_disabled()
        || app.root_widget.layout_needs_measure();
    // A resize re-solves the retained tree; only a tree that composes from
    // its allocation is composed again for it.
    let recompose_for_viewport = viewport_changed
        && tilo_ui_base::widget::layout::tree_composition_follows_allocation(
            app.root_widget.as_ref(),
        );
    // What arrives in the window's first frame shows at rest.
    let _window = tilo_ui_base::motion::laying_out_window(app.layout.root_node.is_some());
    // Whether the last pass asked for another only to remount in place.
    let mut remount_next = false;
    let mut remounted = false;
    let mut solved = false;
    let result = settle_widget_composition(recompose_for_viewport, |rebuild| {
        let remount_only = rebuild && std::mem::take(&mut remount_next);
        let in_place =
            app.layout.remount && !app.layout.structure_dirty && (!rebuild || remount_only);
        #[cfg(test)]
        let remount_probe = crate::frame_probe::span("layout.remount");
        let remounted_now = in_place && {
            let _phase = tilo_actions::profiling::Phase::start("ui.remount");
            let _entry = app.enter_wake_scope();
            app.remount_in_place()
        };
        #[cfg(test)]
        drop(remount_probe);
        remounted |= remounted_now;
        if (rebuild && !remount_only) || app.layout.structure_dirty || (in_place && !remounted_now)
        {
            recomposed = true;
            // Capture before build replaces controls. Shared view hooks carry
            // root-owned scroll/mode; persisted Scrollable offsets also survive.
            let autofocus = app.autofocus_on_structure_change;
            app.autofocus_on_structure_change = false;
            app.rebuild_structure_placing_focus();
            app.autofocus_on_structure_change = autofocus;
            if let Some(view) = &view {
                crate::view::capability::restore_view_state(app.root_widget.as_mut(), view);
            }
            // Sync may legitimately replace newly mounted delegates. Never
            // inspect or measure stale raw pointers from that build.
            if app.layout.structure_dirty {
                return Ok((None, true));
            }
            if let Some(focus) = &focus {
                // A trap's keyboard is the App's own to place: the rebuild above seated it from
                // what the modal shows now, and remembers the person's place inside it. Restoring
                // the answer captured before the build here would undo that choice. A focus an
                // action asked for while the widgets were replaced still wins.
                if !app.accessibility.focus_trap_active || refocus {
                    // SAFETY: rebuild completed, and sync retained this topology.
                    app.focused_node = unsafe {
                        focus.restore(
                            &app.layout.node_map,
                            &app.bindings,
                            Some(&app.focusable_order),
                        )
                    };
                    if app.accessibility.focus_trap_active && app.focused_node.is_none() {
                        app.set_focused_node(app.focusable_order.first().copied());
                    }
                } else if app.focused_node.is_some()
                    // SAFETY: rebuild completed, and sync retained this topology.
                    && unsafe {
                        focus.resolve(
                            &app.layout.node_map,
                            &app.bindings,
                            Some(&app.focusable_order),
                        )
                    } == app.focused_node
                {
                    // The trap seated the keyboard on the control it was on before the build: the
                    // person's place inside it (a selection, a caret) comes back with it.
                    // SAFETY: as above.
                    unsafe {
                        focus.restore(
                            &app.layout.node_map,
                            &app.bindings,
                            Some(&app.focusable_order),
                        )
                    };
                }
                if refocus {
                    // An action focused this control while replacing
                    // widgets: it takes focus now that it is laid out.
                    let node = app.focused_node.take();
                    app.set_focused_node(node);
                }
            } else {
                // Anonymous retained widgets keep their own state. Resolve a
                // current admitted focus path; the old NodeId is invalid here.
                app.focused_node = unsafe {
                    CompositionFocus::current(
                        &app.layout.node_map,
                        &app.bindings,
                        Some(&app.focusable_order),
                    )
                };
            }
            current_root = app
                .layout
                .root_node
                .ok_or(tilo_ui_base::widget::WidgetLayoutError::CompositionDidNotSettle)?;
        }
        if must_compute || rebuild || remounted_now {
            #[cfg(test)]
            let _compute = crate::frame_probe::span("layout.compute");
            let _phase = tilo_actions::profiling::Phase::start("ui.solve");
            let start = tilo_process_services::time::now();
            // The app's root is laid out in a host node the window's size, as a window gives its
            // app the size it shows: a root that sizes itself to its content grows past the
            // window (a board's long lists, a page's rows) instead of scrolling or clipping inside
            // it. A rebuild replaces the root and its tree, so the host holds the node this pass
            // solves. A host that names a style lays the root out in that style, and at the root's
            // own content height when it asks for one.
            let host = app.layout.host_node.filter(|_| {
                app.layout.host_child == Some(current_root)
                    && app.layout.taffy.style(current_root).is_ok()
            });
            let host = if let Some(host) = host {
                host
            } else {
                let host = match app
                    .layout
                    .host_node
                    .filter(|host| app.layout.taffy.style(*host).is_ok())
                {
                    Some(host) => host,
                    None => app.layout.taffy.new_leaf(taffy::Style::default())?,
                };
                app.layout.host_node = Some(host);
                app.layout.host_child = Some(current_root);
                app.layout.taffy.set_children(host, &[current_root])?;
                host
            };
            #[allow(
                clippy::cast_possible_truncation,
                reason = "Taffy uses f32 logical pixels"
            )]
            {
                let current = app.layout.taffy.style(host).cloned().unwrap_or_default();
                let mut style = app
                    .layout
                    .host_root_style
                    .clone()
                    .unwrap_or_else(|| current.clone());
                style.size = taffy::Size {
                    width: taffy::Dimension::length(logical.0 as f32),
                    height: if app.layout.content_height {
                        taffy::Dimension::auto()
                    } else {
                        taffy::Dimension::length(logical.1 as f32)
                    },
                };
                if style != current {
                    let _ = app.layout.taffy.set_style(host, style);
                }
            }
            #[allow(
                clippy::cast_possible_truncation,
                reason = "Taffy uses f32 logical pixels"
            )]
            let available = taffy::Size {
                width: AvailableSpace::Definite(logical.0 as f32),
                height: if app.layout.content_height {
                    AvailableSpace::MaxContent
                } else {
                    AvailableSpace::Definite(logical.1 as f32)
                },
            };
            // SAFETY: App exclusively owns this exact stable tree and maps.
            unsafe {
                tilo_ui_base::widget::compute_widget_layout(
                    &mut app.layout.taffy,
                    host,
                    available,
                    &app.layout.node_map,
                    &app.bindings,
                    &mut app.text_renderer,
                )?;
            }
            app.layout.unsolved = false;
            solved = true;
            // A part that did not settle is drawn as it last stood, said once.
            if let Some(line) = tilo_ui_base::widget::take_unsettled_report() {
                tracing::error!("{line}");
            }
            t_compute_us = t_compute_us.saturating_add(start.elapsed().as_micros());
        }
        let start = tilo_process_services::time::now();
        #[cfg(test)]
        let place_probe = crate::frame_probe::span("layout.place");
        // Nothing was solved, built or remounted since the widgets were
        // last placed, and focus stayed where it was: only views moved, and
        // long collections place only what they show.
        let again = !(must_compute || rebuild || remounted_now)
            && app.layout.placed_all
                == Some(runtime::PlacedAll {
                    focus: app.focused_node,
                })
            && !app.presents_history();
        if again {
            let tree = tilo_ui_base::widget::layout::TreeId::of(&app.layout.taffy);
            tilo_ui_base::widget::layout::placing_again_in(tree, || {
                app.apply_history_presentation(current_root);
            });
        } else {
            app.apply_history_presentation(current_root);
            app.layout.placed_all = Some(runtime::PlacedAll {
                focus: app.focused_node,
            });
        }
        app.layout.placed_partly = again;
        app.layout.placed_scale = f64::from(tilo_ui_base::widget::layout::device_scale());
        t_apply_us = t_apply_us.saturating_add(start.elapsed().as_micros());
        #[cfg(test)]
        drop(place_probe);
        let dirty = app.take_composition_dirty();
        // Rows a layout brought into view are remounted by another pass.
        remount_next = !dirty && app.layout.remount;
        // Translation-only frames avoid both composition and a tree snapshot.
        let geometry = if viewport_changed {
            composition_geometry(&app.layout.taffy, current_root)?
        } else {
            vec![]
        };
        Ok((Some(geometry), dirty || remount_next))
    });
    if let Err(error) = result {
        if let Some(line) = app.layout.skipped_frames.skip(&error) {
            tracing::error!("{line}");
        }
        // A composition still waiting for what it asked for (rows a host renders as they are
        // shown) is skipped, and the next frame takes them in: only a tree that cannot settle
        // across frames becomes the window's error state, which offers to build it again.
        app.layout.unsettled_frames = app.layout.unsettled_frames.saturating_add(1);
        // A composition that keeps rebuilding names what it could not settle, so the fault can
        // be found without reading every widget of the window.
        if matches!(
            error,
            tilo_ui_base::widget::WidgetLayoutError::CompositionDidNotSettle
        ) {
            let mut changing = Vec::new();
            unsettled_widgets(app.root_widget.as_mut(), &mut changing);
            if !changing.is_empty() {
                tracing::error!("widgets still changing: {}", changing.join(", "));
            }
        }
        if app.layout.unsettled_frames >= 3 && app.root_widget.layout_failed(&error.to_string()) {
            app.layout.structure_dirty = true;
        }
        app.layout.layout_dirty = true;
        app.layout.last_layout_logical = None;
        return None;
    }
    app.layout.unsettled_frames = 0;
    // The default controls the tree shows now are the ones a later tree is compared against: a
    // default this pass brought in is new only once, however many passes settled it.
    if must_compute || recomposed || remounted {
        app.layout.defaults_shown = app
            .tree()
            .default_focus_controls(&app.focusable_order)
            .into_iter()
            .map(|(identity, _)| identity)
            .collect();
    }
    let marked = tilo_ui_base::widget::counts::read();
    let pass = runtime::LayoutPass {
        rebuilt: structure_rebuilt || recomposed,
        remounted: remounted && !(structure_rebuilt || recomposed),
        measured: solved,
        marked: (
            marked.marked.saturating_sub(counted.marked),
            marked.marked_leaves.saturating_sub(counted.marked_leaves),
        ),
        placed_partly: app.layout.placed_partly,
    };
    if pass.rebuilt || pass.remounted || pass.measured {
        app.layout.layouts = app.layout.layouts.wrapping_add(1);
    }
    app.layout.last_pass = pass;
    if recomposed && viewport_changed {
        // Composition settled against a new allocation: what moved is not
        // a change any widget described.
        app.layout.frame_rebuilds_described = false;
    }
    #[cfg(feature = "model")]
    if app.settle_history_presentation() {
        app.layout.frame_rebuilds_described = false;
        let root = app.layout.root_node?;
        return run_layout_pass(app, root, width, height, scale_factor, true, native_host);
    }
    // NativeView measurement is independent of platform attachment. Mount only
    // the successfully settled tree; mount publishes its retained geometry.
    if (structure_rebuilt || recomposed || remounted)
        && app.app_live()
        && let Some(host) = native_host
    {
        tilo_ui_base::widget::mount_native_views(app.root_widget.as_mut(), host);
    }
    if !app.app_live() {
        tilo_ui_base::widget::unmount_native_views(app.root_widget.as_mut());
    }
    app.layout.last_layout_logical = Some(logical);
    app.layout.last_layout_scale = Some(scale_factor);
    app.layout.layout_dirty = false;
    // The size the window wants follows what was laid out in it: a panel whose height follows its
    // page measures that page here.
    app.window.preferred_size =
        tilo_ui_base::widget::preferred_window_size(app.root_widget.as_ref());
    if must_compute || recomposed || remounted {
        app.update_focusable_order();
        // The tree this pass built may already hold the keyboard: a form that re-creates the field
        // the person is in puts it back there, and a page that moves the keyboard to the field it
        // asks for moves it. That is the app's own act and it stands over the answer carried
        // across the build, which the rebuild seated before this tree stood.
        // SAFETY: the solve above built this exact tree, exclusively owned.
        let built = unsafe {
            tilo_ui_base::widget::layout::CompositionFocus::current(
                &app.layout.node_map,
                &app.bindings,
                Some(&app.focusable_order),
            )
        };
        // A tree that seated no keyboard of its own still gets the person's place back, by the
        // name the focused control answered to before it was built.
        let fallback = if built.is_none() && app.focused_node.is_none() {
            app.focus_anchor
                .clone()
                .and_then(|name| app.unique_answering(&name))
        } else {
            None
        };
        // Seated as any other move of the keyboard is: the control is told it holds it, so a
        // field rebuilt under the person's typing takes their next letter.
        let seated = built.or(fallback);
        if let Some(node) = seated
            && app.focused_node != Some(node)
        {
            app.place_focus(Some(node));
        }
        // A tree that brings in a control marked its default keyboard target takes the keyboard
        // when nothing in the window held it: the keyboard was on the window itself, or on a
        // control this pass replaced. A control the person is still in that survived the pass
        // kept the keyboard above, and a default the window already showed is no new place to
        // put it.
        let arrived = if seated.is_none()
            && app.input.keyboard_held
            && !app.presents_history()
            && !app.embeds_history()
        {
            app.tree()
                .default_focus_controls(&app.focusable_order)
                .into_iter()
                .find(|(identity, _)| !app.layout.defaults_shown.contains(identity))
                .map(|(_, node)| node)
        } else {
            None
        };
        if let Some(target) = arrived {
            app.set_focused_node(Some(target));
        }
    }
    // The keyboard follows the tree this pass built: a control that no longer takes it gives it
    // up, while a widget that takes no focus of its own — the grip a reader puts the keyboard on,
    // a split's edge, a window that hosts — keeps it and its own hold of the keyboard.
    let gave_up = app.focused_node.is_some_and(|node| {
        !app.focusable_order.contains(&node)
            && app
                .inspect_node(node, |widget| widget.is_focusable())
                .unwrap_or(true)
    });
    if gave_up {
        // The control the person was typing in left with the rebuild: the keyboard goes to the
        // app's entry, the control they would type in next, and only to the first control of the
        // window's order when the app names no entry at all.
        app.set_focused_node(None);
        app.hand_keyboard_to_app();
        if app.focused_node.is_none() {
            app.set_focused_node(app.focusable_order.first().copied());
        }
    }
    // A widget asked for the keyboard in the tree this pass built — a field a page shows, or
    // one a press put the keyboard in. It takes it now that the tree stands: the request names
    // the tree that was just laid out, and the frame that follows paints it with the keyboard
    // in it, as the same request before a rebuild did.
    app.apply_focus_request();
    app.hand_owed_keyboard();
    if let Some(profiler) = app.profiler.as_mut() {
        for (pass, micros) in [
            (crate::profiling::Pass::BuildLayout, t_compute_us),
            (crate::profiling::Pass::ApplyLayout, t_apply_us),
        ] {
            profiler.record(
                pass,
                tilo_process_services::time::Duration::from_micros(
                    u64::try_from(micros).unwrap_or(u64::MAX),
                ),
            );
        }
    }
    // Initial redraws and programmatic changes need the same semantic API
    // as input. Published once the retained control tree has settled, and
    // after the frame is handed to the render thread
    // (`App::publish_owed_action_surface`): no frame waits on it.
    #[cfg(feature = "model")]
    {
        owe_changed_action_surface(app, structure_rebuilt || recomposed || remounted);
    }
    let geometry_changed = recomposed
        || remounted
        || viewport_changed
        || grid_changed
        || geometry_before.is_none_or(|before| {
            before != crate::pointer_replay::widget_geometry(app.root_widget.as_ref())
        });
    Some((geometry_changed, t_compute_us, t_apply_us))
}

/// Owe a publication of what the app offers when it may have changed since
/// it was last published: the widget tree was `rebuilt`, or the model,
/// permissions or route it is derived from moved on
/// ([`App::publication_current`]). A frame that only moved, resized or
/// repainted the widgets it had (a glide, a pane gliding open, a spinner)
/// owes nothing. The frame pays it once it is handed to the render thread
/// (`App::publish_owed_action_surface`); the publisher diffs the surface and
/// checks broker connectivity.
#[cfg(feature = "model")]
fn owe_changed_action_surface(app: &mut App, rebuilt: bool) {
    if rebuilt || (!app.publication_current() && app.collaboration.manager.is_connected()) {
        app.actions.action_surface_owed = true;
    }
}

impl App {
    /// Place every widget where the current layout puts it, after a frame
    /// that placed only what long collections show
    /// ([`tilo_ui_base::widget::placing_again`]): for what reads the bounds of
    /// widgets far from any view (accessibility, the semantic tree).
    pub(crate) fn place_all(&mut self) {
        if !self.layout.placed_partly {
            return;
        }
        if let Some(root) = self.layout.root_node {
            let _grid = tilo_ui_base::widget::layout::enter_device_scale(self.layout.placed_scale);
            self.apply_history_presentation(root);
        }
        self.layout.placed_partly = false;
    }
}

#[cfg(test)]
#[path = "window_title_tests.rs"]
mod window_title_tests;

#[cfg(test)]
#[path = "place_all_tests.rs"]
mod place_all_tests;

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    reason = "tests assert exact assigned values without floating-point computation"
)]
#[path = "pointer_broadcast_tests.rs"]
mod pointer_broadcast_tests;

#[cfg(test)]
#[path = "caret_presence_tests.rs"]
mod caret_presence_tests;

#[cfg(test)]
#[path = "rebuild_focus_tests.rs"]
mod rebuild_focus_tests;

/// The focus-narration path (`set_focused_node`) is private, so these tests
/// drive it through the public `init_layout` (autofocus) + the a11y action
/// dispatch / setter API.
#[cfg(test)]
#[path = "screen_reader_tests.rs"]
mod screen_reader_tests;

/// The modal's open flag is a state change (no structural rebuild), so node
/// ids stay stable and `refresh_focus_order` re-evaluates the trap.
#[cfg(test)]
#[path = "focus_trap_tests.rs"]
mod focus_trap_tests;

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    reason = "exact preference values are part of the test contract"
)]
#[path = "low_vision_tests.rs"]
mod low_vision_tests;

#[cfg(test)]
#[path = "fullscreen_tests.rs"]
mod fullscreen_tests;

#[cfg(test)]
#[path = "action_palette_tests.rs"]
mod action_palette_tests;

#[cfg(test)]
#[path = "search_open_tests.rs"]
mod search_open_tests;

#[cfg(test)]
#[path = "select_type_tests.rs"]
mod select_type_tests;

// See `crate::view` for the (de)serialize-as-a-whole design this implements.
impl crate::view::FreezeThaw for App {
    /// `AutoCommit::save` takes `&mut self` to flush its open transaction;
    /// freeze is `&self` on a cold path, so save a clone rather than widen
    /// the signature.
    fn serialize_state(&self) -> Vec<u8> {
        self.state.doc.clone().save()
    }

    /// Also resets the undo history — the old stacks name changes this
    /// document has never seen.
    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), crate::view::ThawError> {
        let doc = automerge::AutoCommit::load(bytes)
            .map_err(|e| crate::view::ThawError::State(e.to_string()))?;
        self.state.adopt_doc(doc);
        Ok(())
    }

    fn capture_view(&self) -> crate::view::View {
        let _entry = self.enter_wake_scope();
        let ordinal = self
            .focused_node
            .and_then(|id| self.focusable_order.iter().position(|&x| x == id));
        let focus = crate::view::capture_focus(ordinal, || {
            self.focused_node.and_then(|id| {
                self.inspect_node(id, |widget| {
                    tilo_ui_base::widget::undo_points::get_state(widget)
                })
                .ok()
                .flatten()
            })
        });
        let viewport = self
            .layout
            .last_frame_size
            .map(|s| crate::view::ViewRect {
                x: 0.0,
                y: 0.0,
                width: f64::from(s.width),
                height: f64::from(s.height),
            })
            .unwrap_or_default();
        crate::view::capture_widget_view_bound(&*self.root_widget, focus, viewport)
    }

    /// `open_resource` is carried for presence/reboot to reopen the record;
    /// record-navigation itself is the host's and is not driven here.
    fn restore_view(&mut self, view: &crate::view::View) {
        let _entry = self.enter_wake_scope();
        crate::view::restore_widget_view_bound(&mut *self.root_widget, view);

        if let Some(f) = &view.focus
            && let Some(&id) = self.focusable_order.get(f.ordinal)
        {
            self.set_focused_node(Some(id));
            let _ = self.mutate_node(id, |widget| {
                crate::view::restore_focus_state_bound(widget, f);
            });
        }

        self.layout.layout_dirty = true;
        self.needs_sync = true;
    }
}

// View presence: exercised on the real broadcast/receive path —
// `broadcast_view_presence` through the presence sink, and
// `apply_collab_event` through `apply_remote_presence`.
#[cfg(test)]
#[allow(
    clippy::float_cmp,
    reason = "serialized presence fields must round-trip exactly"
)]
#[path = "view_presence_tests.rs"]
mod view_presence_tests;

#[cfg(test)]
#[path = "semantic_tree_app_tests.rs"]
mod semantic_tree_app_tests;

#[cfg(test)]
#[path = "damage_lifecycle_tests.rs"]
mod damage_lifecycle_tests;

#[cfg(test)]
#[path = "wake_integration_tests.rs"]
mod wake_integration_tests;

#[cfg(test)]
#[path = "bound_component_tests.rs"]
mod bound_component_tests;

#[cfg(all(feature = "native", any(test, feature = "test-support")))]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a prepared frame is the fixture the test reads; a missing root is the failure"
)]
pub(crate) fn draw_prepared_component_test_frame(app: &mut App) {
    app.init_layout();
    let root = app.layout.root_node.unwrap();
    app.layout.layout_dirty = true;
    run_layout_pass(app, root, 800, 600, 1.0, true, None).unwrap();
    let mut scene = Scene::new();
    draw_frame_content(app, &mut scene, 800, 600, 1.0, None);
    // As the window does once it handed the frame to its render thread.
    app.publish_owed_action_surface();
}

#[cfg(test)]
#[path = "prepared_runner_tests.rs"]
mod prepared_runner_tests;

#[cfg(test)]
#[path = "secret_capture_tests.rs"]
mod secret_capture_tests;

/// The widgets under `widget` that still ask for their structure to be built again, by name: a
/// composition that never settles names what it kept rebuilding.
fn unsettled_widgets(widget: &mut dyn tilo_ui_base::widget::Widget, out: &mut Vec<String>) {
    unsettled_widgets_below(widget, "", out);
}

fn unsettled_widgets_below(
    widget: &mut dyn tilo_ui_base::widget::Widget,
    path: &str,
    out: &mut Vec<String>,
) {
    let here = if path.is_empty() {
        widget.name().to_owned()
    } else {
        format!("{path} > {}", widget.name())
    };
    if !matches!(
        widget.take_structure_change(),
        tilo_ui_base::widget::StructureChange::None
    ) {
        out.push(here.clone());
    }
    for child in widget.children_mut() {
        unsettled_widgets_below(child, &here, out);
    }
}

#[cfg(test)]
#[cfg(unix)]
#[path = "page_share_tests.rs"]
mod page_share_tests;

#[cfg(test)]
#[path = "card_grid_host_tests.rs"]
mod card_grid_host_tests;

#[cfg(test)]
#[path = "viewport_composition_tests.rs"]
mod viewport_composition_tests;

#[cfg(test)]
#[path = "card_composition_tests.rs"]
mod card_composition_tests;

#[cfg(test)]
#[path = "form_composition_tests.rs"]
mod form_composition_tests;
