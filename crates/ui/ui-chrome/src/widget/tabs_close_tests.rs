//! A strip laid out the first time shows what a tab says about itself at once.

#![allow(
    clippy::unwrap_used,
    reason = "test fixture: failures are the assertion"
)]

use super::*;

#[test]
fn a_narrow_strip_keeps_the_front_title_and_close_together() {
    let mut b = TabBar::new(
        "notes",
        vec![
            TabDescriptor::new(1, "Q3 plan"),
            TabDescriptor::new(2, "Standups"),
            TabDescriptor::new(3, "Monday"),
        ],
        1,
    )
    .without_new_tab();
    b.set_show_maximize(false);
    b.set_closable(true);
    b.set_group_focused(true);
    let theme = Theme::light();
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    // As a window does: the first draw measures the titles, the next layout and draw follow.
    tests::lay_out_at_width_with(&mut b, 266.0, &theme);
    Widget::draw(
        &mut b,
        &mut tilo_ui_base::draw::DrawCtx::new(
            &mut vello::Scene::new(),
            vello::kurbo::Affine::IDENTITY,
            &mut text,
            &theme,
            tilo_ui_base::presence::PresenceCtx::default().draw_env(),
        ),
    );
    tests::lay_out_at_width_with(&mut b, 266.0, &theme);
    assert_eq!(
        b.visible_title(0, &mut text, &theme).as_deref(),
        Some("Q3 plan")
    );
    assert!(b.close_rects[0].area() > 0.0);
    for i in 1..3 {
        assert!(
            b.visible_title(i, &mut text, &theme)
                .unwrap()
                .chars()
                .count()
                >= 3
        );
    }

    let pointer_end = b.tab_rects[2].x1;
    let close = b.close_hit_rects[0].width();
    b.set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    tests::lay_out_at_width_with(&mut b, 266.0, &theme);
    assert!(b.tab_rects[2].x1 > pointer_end);
    assert!(b.close_hit_rects[0].width() >= close);
    for (i, title) in ["Q3 plan", "Standups", "Monday"].iter().enumerate() {
        assert_eq!(
            b.visible_title(i, &mut text, &theme).as_deref(),
            Some(*title)
        );
    }

    b.tabs_mut()[0].title = "quarterly plan".into();
    tests::lay_out_at_width_with(&mut b, 254.0, &theme);
    assert!(b.close_hit_rects[0].width() >= close);
    assert!(chip_alpha_at(b.reveal_px[0], CLOSE_HIT_PX) > 0.99);
}

/// A view's strip (no new-tab button, no maximize) laid out the first time, before any
/// pill has moved: the tab in front holds its ×, a changed one its dot, both at full strength.
#[test]
fn a_views_strip_shows_the_front_tabs_close_and_a_changed_tabs_dot_at_once() {
    let tab = |id: u64, title: &str, icon: icons::Icon| {
        let mut tab = TabDescriptor::new(id, title);
        tab.app_kind = Some(crate::widget::AppKind::App(icon));
        tab
    };
    let mut b = TabBar::new(
        "g1",
        vec![
            tab(1, "Notes", icons::Icon::FileText),
            tab(2, "Tasks", icons::Icon::ListChecks),
            tab(3, "Mail", icons::Icon::Mail),
        ],
        1,
    )
    .without_new_tab();
    b.set_show_maximize(false);
    b.set_closable(true);
    b.set_group_focused(true);
    b.set_modified(2, true);
    tests::lay_out_at_width(&mut b, 900.0);
    for (id, what) in [(1, "the tab in front"), (2, "the changed tab")] {
        let idx = b.tabs().iter().position(|t| t.id == id).unwrap();
        assert_ne!(
            b.close_rects[idx],
            Rect::ZERO,
            "{what} keeps its close part"
        );
        let zone = b.reveal_px[idx];
        assert!(
            chip_alpha_at(zone, CLOSE_HIT_PX) > 0.99,
            "{what} shows it at full strength at rest: zone {zone}"
        );
    }
    let theme = Theme::light();
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    // As a window does: the first draw measures the titles, the next layout and draw follow.
    tests::lay_out_at_width_with(&mut b, 900.0, &theme);
    Widget::draw(
        &mut b,
        &mut tilo_ui_base::draw::DrawCtx::new(
            &mut vello::Scene::new(),
            vello::kurbo::Affine::IDENTITY,
            &mut text,
            &theme,
            tilo_ui_base::presence::PresenceCtx::default().draw_env(),
        ),
    );
    tests::lay_out_at_width_with(&mut b, 900.0, &theme);
    let mut scene = vello::Scene::new();
    Widget::draw(
        &mut b,
        &mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            &mut text,
            &theme,
            tilo_ui_base::presence::PresenceCtx::default().draw_env(),
        ),
    );
    let rgba = tilo_ui_base::offscreen::OffscreenRenderer::new(900, 60)
        .render(&scene, vello::peniko::Color::WHITE);
    for (id, what) in [(1, "the tab in front's ×"), (2, "the changed tab's dot")] {
        let idx = b.tabs().iter().position(|t| t.id == id).unwrap();
        let at = b.close_rects[idx].center();
        let pill = b.tab_rects[idx];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "test pixels"
        )]
        let (x, y, ground_x) = (at.x as u32, at.y as u32, (pill.x0 + 3.0) as u32);
        let (r, ..) = tilo_ui_base::offscreen::OffscreenRenderer::sample(&rgba, 900, x, y);
        let (ground, ..) =
            tilo_ui_base::offscreen::OffscreenRenderer::sample(&rgba, 900, ground_x, y);
        assert!(
            i32::from(ground) - i32::from(r) > 40,
            "{what} is drawn at {at:?}: {r} on a ground of {ground}"
        );
    }
    // A close chip's rect stands only where its glyph is drawn: the reserve ends at the fade's end.
    let r = Rect::new(0.0, 0.0, 120.0, 32.0);
    let zone = CLOSE_HIT_PX + CHIP_FADE_PX - 0.01;
    assert_eq!(
        chip_rects(r, zone, false, CLOSE_W, CLOSE_INSET, ACTION_W, ACTION_W).0,
        Rect::ZERO,
        "a close chip still inside its fade reports no rect"
    );
}

/// No tab-cluster pixel lands past the bar's pill cap: at 1280 px a strip's tabs fill its row and
/// its "+" stands at the row's end, an edge inset before the bar's trailing cap.
#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test pixels"
)]
fn no_tab_cluster_pixel_lands_past_the_bar_pill_cap_at_1280() {
    const WIDTH: u32 = 1280;
    let theme = Theme::light();
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    let mut b = TabBar::new(
        "g1",
        (1..=12u64)
            .map(|i| TabDescriptor::new(i, format!("Window with a long enough name {i}")))
            .collect(),
        1,
    );
    b.set_show_maximize(false);
    tests::lay_out_at_width_with(&mut b, f64::from(WIDTH), &theme);
    let mut scene = vello::Scene::new();
    Widget::draw(
        &mut b,
        &mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            &mut text,
            &theme,
            tilo_ui_base::presence::PresenceCtx::default().draw_env(),
        ),
    );
    let cap = (f64::from(WIDTH) - crate::widget::window_controls::EDGE_INSET) as u32;
    let rgba = tilo_ui_base::offscreen::OffscreenRenderer::new(WIDTH, 60)
        .render(&scene, vello::peniko::Color::WHITE);
    for (x, y) in (cap..WIDTH).flat_map(|x| (0..44).map(move |y| (x, y))) {
        let (value, ..) = tilo_ui_base::offscreen::OffscreenRenderer::sample(&rgba, WIDTH, x, y);
        assert_eq!(
            value, 255,
            "a tab-cluster pixel at ({x}, {y}) lies past the pill cap at {cap}"
        );
    }
}

#[test]
fn choosing_a_tab_keeps_its_whole_title_while_the_close_appears() {
    let mut bar = TabBar::new(
        "notes",
        vec![
            TabDescriptor::new(1, "quarterly plan"),
            TabDescriptor::new(2, "standups"),
        ],
        2,
    )
    .without_new_tab();
    bar.set_show_maximize(false);
    bar.set_closable(true);
    let theme = Theme::light();
    let mut text = tilo_ui_base::font_catalog::fixture_renderer();
    tests::lay_out_at_width_with(&mut bar, 630.0, &theme);
    assert_eq!(
        bar.visible_title(0, &mut text, &theme).as_deref(),
        Some("quarterly plan")
    );
    tests::lay_out_at_width_with(&mut bar, 630.0, &theme);
    let before = bar.tab_rects[0];
    bar.set_active(1);
    tests::lay_out_at_width_with(&mut bar, 630.0, &theme);
    let after = bar.tab_rects[0];
    assert!(after.width() > before.width());
    let midway = Rect::new(
        before.x0,
        before.y0,
        before.x1.midpoint(after.x1),
        before.y1,
    );
    for rect in [before, midway, after] {
        assert_eq!(
            bar.visible_title_in(0, &mut text, &theme, rect).as_deref(),
            Some("quarterly plan")
        );
    }
}
