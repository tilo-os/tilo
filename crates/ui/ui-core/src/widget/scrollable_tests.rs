//! The scroll view's own tests: its offsets, its bars, its keys and the
//! frames it asks for.
use super::test_support::*;

use super::*;
use std::cell::Cell;
use std::rc::Rc;
use taffy::{NodeId, Size, Style, TaffyTree};
use tilo_ui_base::synthetic_input::cursor_moved;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::{widget::Element, widget::Widget};
use tilo_ui_controls::testing::TestLeaf;
use tilo_ui_controls::{testing::Dispatch, testing::dispatch};
use vello::kurbo::{Point, Rect};
use winit::event::{ElementState, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::keyboard::NamedKey;
tilo_test_env::scenario! {
    /// The give past an end of the content.
    /// Each phase was a test of its own and builds its own fixture.
    #[allow(clippy::float_cmp, reason = "a give at rest is exactly zero")]
    fn fingers_past_an_end_give_and_spring_back;

    phase fingers_past_the_top_pull_the_content_through_the_band_and_it_springs_back;
    {
        use tilo_process_services::time::testing::with_monotonic_time;
        let start = tilo_process_services::time::now();
        let mut s = vertical(1000.0);
        with_monotonic_time(start, || {
            assert!(s.pan(0.0, -60.0), "the give is a move");
            let (_, y) = s.drawn_offset();
            assert!(
                y < 0.0 && y > -60.0,
                "the content gives, less than the hand: {y}"
            );
            assert_eq!(s.offset_y, 0.0, "the scroll itself stays at the end");
            assert!(s.pan(0.0, 30.0));
            let (_, back) = s.drawn_offset();
            assert!(back < 0.0 && back > y, "{y} then {back}");
            assert_eq!(s.offset_y, 0.0);
            let lift = MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 0.0));
            assert!(s.on_wheel(&lift, TouchPhase::Ended, false, 1.0));
            assert!(s.needs_animation_frame() || s.band.is_moving(start));
        });
        with_monotonic_time(start + Duration::from_secs(1), || {
            assert_eq!(s.drawn_offset(), (0.0, 0.0), "sprung back to the end");
        });
    }


    phase under_reduced_motion_fingers_stop_at_the_end;
    {
        use tilo_process_services::time::testing::with_monotonic_time;
        let mut s = vertical(1000.0);
        s.motion = tilo_ui_base::tokens::EffectiveMotion::new(tilo_ui_base::tokens::Motion::default(), true);
        with_monotonic_time(tilo_process_services::time::now(), || {
            assert!(!s.pan(0.0, -60.0), "nothing moved: the wheel may bubble");
            assert_eq!(s.drawn_offset(), (0.0, 0.0));
        });
    }

    phase a_browsers_swipe_past_the_top_springs_back_once_it_pauses;
    {
        use tilo_process_services::time::testing::with_monotonic_time;
        let mut s = vertical(1000.0);
        let mut wheel = tilo_ui_base::widget::PhaselessWheel::default();
        let start = tilo_process_services::time::now();
        let feed = |s: &mut Scrollable, event: &WindowEvent| {
            if let WindowEvent::MouseWheel { delta, phase, .. } = event {
                s.on_wheel(delta, *phase, false, 1.0);
            }
        };
        with_monotonic_time(start, || {
            let mut up = WindowEvent::MouseWheel {
                device_id: winit::event::DeviceId::dummy(),
                delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 60.0)),
                phase: TouchPhase::Moved,
            };
            wheel.observe(&mut up, start);
            feed(&mut s, &up);
            assert!(s.drawn_offset().1 < 0.0, "pulled past the top");
        });
        let due = wheel.deadline().expect("the swipe runs");
        with_monotonic_time(due, || {
            let end = wheel.end_if_due(due).expect("its pause ends it");
            feed(&mut s, &end);
        });
        with_monotonic_time(due + Duration::from_secs(1), || {
            assert_eq!(s.drawn_offset(), (0.0, 0.0), "sprung back to the top");
        });
    }
}

tilo_test_env::scenario! {
    /// The offset restored, persisted and following a transcript, and the damage a scroll asks for.
    /// Each phase was a test of its own and builds its own fixture.
    fn offsets_persist_follow_and_damage_only_near_rows;

    phase a_restored_offset_is_clamped_before_the_content_is_placed;
    {
        let cell = Rc::new(Cell::new((0.0_f32, 50_000.0_f32)));
        let mut scroll = Scrollable::new_vertical()
            .with_child(tall_child())
            .with_height(300.0)
            .with_persisted_offset(Rc::clone(&cell));
        host_solve(&mut scroll, 400.0, 300.0);
        let content = scroll.children()[0].get_rect();
        assert!(
            content.y1 >= scroll.rect.y1 - 0.5,
            "the end of the content fills the viewport, no blank frame: {content:?}"
        );
        assert!(cell.get().1 <= scroll.max_offset_y() + 0.01);
    }

    phase a_transcript_opens_at_its_end_and_follows_it_until_scrolled_away;
    {
        let mut scroll = Scrollable::new_vertical()
            .following_end()
            .with_child(tall_child())
            .with_height(300.0);
        host_solve(&mut scroll, 400.0, 300.0);
        assert!(scroll.max_offset_y() > 0.0);
        assert!(
            (scroll.offset_y() - scroll.max_offset_y()).abs() < 0.5,
            "it opens on the newest line"
        );
        let mut longer = Column::new().with_intrinsic_height();
        for i in 0..41 {
            longer = longer.push(Box::new(Text::new(&format!("row {i}"))));
        }
        if let Some(child) = scroll.child_mut() {
            *child = Box::new(longer);
        }
        host_solve(&mut scroll, 400.0, 300.0);
        assert!((scroll.offset_y() - scroll.max_offset_y()).abs() < 0.5);
        scroll.set_offset_y(0.0);
        host_solve(&mut scroll, 400.0, 300.0);
        assert!(scroll.offset_y() < 0.5, "reading older lines stays put");
    }

}

tilo_test_env::scenario! {
    /// How a scrollable sizes and places its content.
    /// Each phase was a test of its own and builds its own fixture.
    fn content_is_sized_and_placed_under_the_viewport;

    phase content_insets_keep_the_child_clear_of_footer_gutters_and_the_bar;
    {
        {
            let (spy, seen) = TestLeaf::sized(200.0, 500.0).focusable().boxed();
            let mut scroll = Scrollable::new_vertical()
                .with_child(spy)
                .with_height(100.0)
                .with_bottom_content_inset(20.0);
            let theme = Theme::dark();
            let mut taffy = TaffyTree::<()>::new();
            let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
            let mut tr = TextRenderer::new();
            let node = scroll.build_layout(&mut taffy, &theme, &mut node_map);
            let parent = taffy.parent_node(
                Style {
                    size: Size::from_lengths(200.0, 100.0),
                    ..Default::default()
                },
                &[node],
            );
            taffy
                .compute_layout_with_measure(
                    parent,
                    Size {
                        width: taffy::AvailableSpace::Definite(200.0),
                        height: taffy::AvailableSpace::Definite(100.0),
                    },
                    |known, available, node_id, _, _| {
                        if let Some(&ptr) = node_map.get(&node_id) {
                            unsafe { (*ptr).measure(known, available, &mut tr) }
                        } else {
                            Size::ZERO
                        }
                    },
                )
                .unwrap();
            scroll.apply_layout(&taffy, node, Point::ZERO);

            let mut sender = Dispatch::new().layout(&taffy, node);
            let mut focus_target = None;
            for event in [cursor_moved(40.0, 90.0), mouse(ElementState::Pressed)] {
                focus_target = sender
                    .send(&mut scroll, &event)
                    .focus_target
                    .or(focus_target);
            }
            assert_eq!(
                seen.pointer(),
                0,
                "the clipped child sees no pointer event"
            );
            assert_eq!(
                seen.presses(),
                0,
                "an invisible child action cannot activate"
            );
            assert_eq!(
                focus_target, None,
                "the footer gutter cannot focus the scroll view"
            );

            for event in [cursor_moved(40.0, 70.0), mouse(ElementState::Pressed)] {
                focus_target = sender
                    .send(&mut scroll, &event)
                    .focus_target
                    .or(focus_target);
            }
            assert_eq!(
                seen.pointer(),
                2,
                "visible content still receives pointer input"
            );
            assert_eq!(seen.presses(), 1, "visible child action still activates");
            assert!(focus_target.is_some(), "visible content remains focusable");
        }

        {
            const INSET: f32 = 12.0;
            let mut scroll = Scrollable::new_vertical().with_bottom_content_inset(INSET);
            scroll.set_viewport_rect(Rect::new(20.0, 30.0, 420.0, 330.0));
            scroll.set_content_size(400.0, 500.0);

            let clip = scroll.content_viewport_rect();
            assert_eq!(clip, Rect::new(20.0, 30.0, 420.0, 318.0));
            assert_eq!(scroll.effective_viewport_h(), 288.0);
            assert_eq!(
                scroll.vertical_track().expect("content overflows").y1,
                clip.y1 - BAR_MARGIN,
                "the scrollbar and content clip both stop above the footer gutter",
            );

            scroll.set_offset_y(f32::MAX);
            assert_eq!(scroll.offset_y(), 212.0);
            assert_eq!(
                scroll.offset_y() + scroll.effective_viewport_h(),
                scroll.content_h,
                "reserving the paint-free gutter must not make the final content unreachable",
            );
        }

        {
            let mut scroll = Scrollable::new_vertical().with_bottom_content_inset(12.0);
            scroll.set_viewport_rect(Rect::new(20.0, 30.0, 420.0, 330.0));
            scroll.set_content_size(400.0, 300.0);

            assert_eq!(scroll.content_viewport_rect(), scroll.rect);
            assert_eq!(scroll.effective_viewport_h(), 300.0);
            assert!(!scroll.vertical_overflows());
            assert!(scroll.vertical_track().is_none());
            scroll.set_offset_y(f32::MAX);
            assert_eq!(scroll.offset_y(), 0.0, "fitting content has no max scroll");
        }

        {
            use std::collections::HashMap;
            let theme = Theme::dark();
            let mut taffy = TaffyTree::<()>::new();
            let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
            let mut tr = TextRenderer::new();
            let mut scroll = Scrollable::new_vertical()
                .with_child(tall_child())
                .with_height(300.0);
            let node = scroll.build_layout(&mut taffy, &theme, &mut node_map);
            let parent = taffy.parent_node(
                Style {
                    size: Size::from_lengths(400.0, 300.0),
                    ..Default::default()
                },
                &[node],
            );
            // The solve reserves the gutter once the content overflows, and lays the content
            // out beside it, in the same solve.
            tilo_ui_base::widget::layout::solve_built(
                &mut scroll,
                &mut taffy,
                (parent, node),
                &node_map,
                Size {
                    width: taffy::AvailableSpace::Definite(400.0),
                    height: taffy::AvailableSpace::Definite(300.0),
                },
                &mut tr,
            )
            .unwrap();
            scroll.apply_layout(&taffy, node, Point::ZERO);

            let child = &scroll.children()[0];
            let child_right = child.get_rect().x1;
            let track = scroll.vertical_track().expect("tall content shows the bar");
            assert!(
                child_right <= track.x0 + 0.5,
                "content right edge {child_right} must not reach the bar track {} (gutter reserved)",
                track.x0,
            );
            assert!(
                (scroll.rect.x1 - child_right - f64::from(theme.tokens.metrics.scrollbar_gutter)).abs()
                    < 1.0,
                "child is inset by exactly the gutter: viewport right {}, child right {child_right}",
                scroll.rect.x1,
            );
        }
    }

    phase a_sideways_view_reports_the_width_its_cards_span;
    {
        use tilo_ui_base::component::Described;
        use tilo_ui_base::surface::ContentEdge;
        use tilo_ui_controls::widget::Row;
        // `ui.Scroll(across: true, shows_bar: true)` over a strip of cards, as the overview
        // holds them: an 826-wide column, and cards that run to 1144.
        let mut cards = Row::new().no_wrap();
        for _ in 0..10 {
            cards = cards.push(Box::new(TestLeaf::sized(103.6, 40.0)));
        }
        let mut scroll = Scrollable::from_props(
            "strip",
            super::ScrollProps {
                across: true,
                shows_bar: true,
                content: Some(Box::new(cards)),
                ..super::ScrollProps::default()
            },
        );
        host_solve(&mut scroll, 826.0, 200.0);
        assert!(scroll.horizontal_overflows(), "the cards run past 826");
        assert!(
            (scroll.content_w - 1144.0).abs() < 1.5,
            "its content is the cards' width, not the view's: {}",
            scroll.content_w
        );
        assert!(scroll.horizontal_track().is_some(), "the bar draws");
        assert_eq!(
            scroll.faded_edges(),
            vec![ContentEdge::Trailing],
            "the cut edge says the rest is past it"
        );
    }

    phase a_hugging_body_hugs_through_the_wrappers_carrying_a_view;
    {
        use crate::widget::arrange::{Align, Distribute, Row as ArrangeRow, Stack as ArrangeStack};
        use tilo_ui_base::tokens::Rhythm;
        use tilo_ui_controls::widget::{Container, Row};
        // The dock's chain: four wrappers carrying views (each `fill_width`, a percentage), the
        // sideways view, the pinned run and six running tiles. The body hugging them takes the
        // tiles' width, not a share of the display; where the display is narrower than the
        // tiles it is clamped and the view scrolls.
        let pieces = |tile: f32| -> Element {
            let pinned = crate::widget::DragRun::new("dock-run").push(crate::widget::RunItem {
                key: "launcher".to_owned(),
                item: None,
                label: "Launcher".to_owned(),
                view: Box::new(TestLeaf::sized(tile, 32.0)),
                group: crate::widget::RunGroup::Leading,
                built: true,
            });
            let mut running = Row::new().no_wrap();
            for _ in 0..6 {
                running = running.push(Box::new(TestLeaf::sized(tile, 32.0)));
            }
            let scroll = Scrollable::new_horizontal().with_child(Box::new(
                ArrangeStack::stack().fill_width().push(Box::new(
                    ArrangeRow::row()
                        .fill_width()
                        .gap(Rhythm::Sibling)
                        .push(Box::new(pinned))
                        .push(Box::new(running)),
                )),
            ));
            let mut wrapped = Box::new(scroll) as Element;
            for _ in 0..4 {
                wrapped = Box::new(ArrangeStack::stack().fill_width().push(wrapped));
            }
            wrapped
        };
        let hugging = |_display: f32, tile: f32| -> Element {
            let body = Container::new()
                .hug()
                .with_inset(Rhythm::Related)
                .narrows()
                .with_child(pieces(tile));
            Box::new(
                ArrangeRow::row()
                    .fill_width()
                    .align(Align::Center)
                    .distribute(Distribute::Center)
                    .padding(Rhythm::Related)
                    .push(Box::new(body)),
            )
        };
        fn first_scroll(w: &dyn Widget) -> Option<&Scrollable> {
            if let Some(one) = w.as_any().and_then(|any| any.downcast_ref::<Scrollable>()) {
                return Some(one);
            }
            w.children().into_iter().find_map(first_scroll)
        }
        fn leaves(w: &dyn Widget, out: &mut Vec<Rect>) {
            out.extend((w.name() == "TestLeaf").then(|| w.get_rect()));
            for child in w.children() {
                leaves(child, out);
            }
        }
        let theme = Theme::dark();
        let related = f64::from(theme.tokens.spacing.rhythm.get(Rhythm::Related));
        let sibling = f64::from(theme.tokens.spacing.rhythm.get(Rhythm::Sibling));
        // A 1280 display: the body hugs the whole dock, 406 of content and its 16 of padding.
        let mut wide = hugging(1280.0, 32.0);
        host_solve(wide.as_mut(), 1280.0, 800.0);
        let body = &wide.children()[0];
        let content = 32.0 + sibling + 6.0 * 32.0 + 5.0 * sibling;
        assert!(
            (body.get_rect().width() - (content + 2.0 * related)).abs() < 1.0,
            "the body hugs its dock ({}+{}): {:?}",
            content,
            2.0 * related,
            body.get_rect()
        );
        let scroll = first_scroll(*body).expect("the body holds the sideways view");
        assert!(
            (f64::from(scroll.viewport_w) - content).abs() < 1.0,
            "the view is the dock's width: {} not {content}",
            scroll.viewport_w
        );
        assert!(!scroll.horizontal_overflows(), "nothing runs past the dock");
        let mut shown = Vec::new();
        leaves(*body, &mut shown);
        assert_eq!(shown.len(), 7, "the pinned run and six running tiles");
        for tile in &shown {
            assert!(
                tile.x1 <= body.get_rect().x1 + 0.5,
                "a tile runs past the body: {tile:?} in {:?}",
                body.get_rect()
            );
        }
        // A 320 display: the body clamps at 304, the view at 288, and the tiles run past it
        // far enough that scrolling reaches the last.
        let mut narrow = hugging(320.0, 48.0);
        host_solve(narrow.as_mut(), 320.0, 568.0);
        let body = &narrow.children()[0];
        assert!(
            (body.get_rect().width() - 304.0).abs() < 1.0,
            "a display narrower than the dock clamps the body: {:?}",
            body.get_rect()
        );
        let scroll = first_scroll(*body).expect("the body holds the sideways view");
        let content = 48.0 + sibling + 6.0 * 48.0 + 5.0 * sibling;
        assert!(
            (f64::from(scroll.viewport_w) - 288.0).abs() < 1.0,
            "the view clamps at the body's inside: {}",
            scroll.viewport_w
        );
        assert!(
            (f64::from(scroll.content_w) - content).abs() < 1.0,
            "its content is the tiles' width: {} not {content}",
            scroll.content_w
        );
        let reach = f64::from(scroll.content_w) - f64::from(scroll.viewport_w);
        assert!(
            (reach - (content - 288.0)).abs() < 1.0,
            "the whole dock is reachable, {reach} of {}",
            content - 288.0
        );
        // A parent that gives a width: the same wrappers fill it, rather than hugging.
        let fixed = Container::new()
            .with_no_padding()
            .with_size(600.0, 300.0)
            .with_child(pieces(32.0));
        let mut fixed = Box::new(fixed) as Element;
        host_solve(fixed.as_mut(), 600.0, 300.0);
        let wrappers = fixed.children()[0].get_rect();
        assert!(
            (wrappers.width() - 600.0).abs() < 1.0,
            "a view's wrapper fills the width it is given: {wrappers:?}"
        );
        let scroll = first_scroll(fixed.as_ref()).expect("the fixed parent holds the view");
        assert!(
            (f64::from(scroll.viewport_w) - 600.0).abs() < 1.0,
            "the view fills the width it is given: {}",
            scroll.viewport_w
        );
    }
}

tilo_test_env::scenario! {
    /// Keys, the wheel, focus reveal, and the pointer motion the content receives.
    /// Each phase was a test of its own and builds its own fixture.
    fn input_scrolls_reveals_focus_and_reaches_the_content;

    phase focus_reveal_scrolls_to_new_focus_with_context_but_respects_manual_scroll;
    {
        {
            let mut spy = TestLeaf::sized(200.0, 500.0);
            spy.rect = Rect::new(12.0, 520.0, 188.0, 568.0);
            let mut scroll = vertical(900.0).with_child(Box::new(spy));
            scroll.rect = Rect::new(0.0, 0.0, 200.0, 300.0);
            let target = {
                let child = scroll.child.as_deref_mut().expect("child");
                std::ptr::from_ref::<dyn Widget>(child)
            };

            assert!(scroll.reveal_descendant(target, Rect::new(12.0, 520.0, 188.0, 568.0)));
            assert!(
                scroll.offset_y() <= 484.0,
                "focus reveal should retain at least 36px of label/context above the field; offset={} ",
                scroll.offset_y()
            );
            assert!(
                scroll.offset_y() + 300.0 >= 604.0,
                "the focused field plus context below must remain visible"
            );
        }

        {
            use tilo_ui_controls::widget::TextInput;
            use tilo_ui_base::LocalState;
            let mut input = TextInput::from_state(&LocalState::new(String::new())).with_id("last");
            input.set_focus(true);
            let mut column = Column::new().with_intrinsic_height();
            for _ in 0..15 {
                column = column.push(Box::new(Text::new("Spacer row")));
            }
            column = column.push(Box::new(input));
            let mut scroll = Scrollable::new_vertical()
                .with_height(150.0)
                .with_focus_reveal()
                .with_child(Box::new(column));
            let (tree, node) = crate::test_support::lay_out_measured(
                &mut scroll,
                400.0,
                150.0,
                &Theme::dark(),
            );
            assert!(
                scroll.offset_y() > 0.0,
                "keyboard focus below viewport must be revealed"
            );
            let rect = scroll
                .child
                .as_ref()
                .unwrap()
                .children()
                .last()
                .unwrap()
                .get_rect();
            assert!(
                rect.y0 >= scroll.rect.y0 && rect.y1 <= scroll.rect.y1 + 0.5,
                "focused input must be visible: {rect:?}"
            );
            scroll.set_offset_y(0.0);
            scroll.apply_layout(&tree, node, Point::ZERO);
            assert_eq!(
                scroll.offset_y(),
                0.0,
                "manual scrolling must not snap back to unchanged focus"
            );
        }
    }



    phase crossing_the_clip_ends_hover_once_without_consuming_motion;
    {
        let (child, seen) = TestLeaf::sized(200.0, 500.0).consumes().boxed();
        let mut scroll = Scrollable::new_vertical().with_height(150.0).with_child(child);
        let (tree, node) = crate::test_support::lay_out_measured(
            &mut scroll, 200.0, 150.0, &Theme::dark(),
        );
        let mut sender = Dispatch::new().layout(&tree, node);
        for trip in 1..=2 {
            sender.send(&mut scroll, &cursor_moved(20.0, 20.0));
            for y in [170.0, 180.0] {
                assert!(!sender.send(&mut scroll, &cursor_moved(20.0, y)).handled);
            }
            assert_eq!(seen.pointer(), trip);
            assert_eq!(seen.events(), trip * 2, "each entry needs one leave");
        }
    }

    phase a_section_receives_same_position_motion_after_pointer_reentry;
    {
        use crate::{widget::Section, widget::SectionHeader};
        use tilo_ui_controls::widget::Text;

        let opened = Rc::new(Cell::new(None));
        let seen = Rc::clone(&opened);
        let section = Section::new(vec![Box::new(Text::new("Details"))])
            .with_header(SectionHeader::group("Advanced options"))
            .collapsed()
            .on_expand(move |open| seen.set(Some(open)));
        let mut scroll = Scrollable::new_vertical()
            .with_height(150.0)
            .with_child(Box::new(section));
        let (tree, node) = crate::test_support::lay_out_measured(
            &mut scroll,
            400.0,
            150.0,
            &Theme::dark(),
        );
        let at = scroll.child.as_ref().unwrap().children()[0]
            .get_rect()
            .center();
        assert!(scroll.content_viewport_rect().contains(at));
        let mut sender = Dispatch::new().layout(&tree, node);
        for event in [
            cursor_moved(at.x, at.y),
            WindowEvent::CursorLeft {
                device_id: winit::event::DeviceId::dummy(),
            },
            cursor_moved(at.x, at.y),
            mouse(ElementState::Pressed),
            mouse(ElementState::Released),
        ] {
            sender.send(&mut scroll, &event);
        }
        assert_eq!(opened.get(), Some(true), "the real disclosure must open");
        assert!(scroll.child.as_ref().unwrap().children().len() > 1);
    }

    phase a_scrolled_disclosure_gets_motion_after_leaving_a_text_field;
    {
        use tilo_ui_base::LocalState;
        use tilo_ui_controls::{widget::Column, widget::Text, widget::TextInput};
        use crate::{widget::Section, widget::SectionHeader};
        use tilo_ui_base::widget::Spacer;

        for scale in [1.0, 2.0] {
            let opened = Rc::new(Cell::new(None));
            let seen = Rc::clone(&opened);
            let mut scroll = Scrollable::new_vertical()
                .with_height(150.0)
                .with_child(Box::new(
                    Column::new()
                        .with_intrinsic_height()
                        .push(Box::new(TextInput::from_state(&LocalState::new(
                            String::new(),
                        ))))
                        .push(Box::new(Spacer::fixed(300.0)))
                        .push(Box::new(
                            Section::new(vec![Box::new(Text::new("Details"))])
                                .with_header(SectionHeader::group("Advanced options"))
                                .collapsed()
                                .on_expand(move |open| seen.set(Some(open))),
                        )),
                ));
            let theme = Theme::dark().with_text_scale(scale);
            let (tree, node) =
                crate::test_support::lay_out_measured(&mut scroll, 400.0, 150.0, &theme);
            let field = scroll.child.as_ref().unwrap().children()[0]
                .get_rect()
                .center();
            let mut measured = Dispatch::new().layout(&tree, node);
            measured.send(&mut scroll, &cursor_moved(field.x, field.y));
            scroll.set_offset_y(scroll.max_offset_y());
            scroll.apply_layout(&tree, node, Point::ZERO);
            assert!(
                scroll.offset_y() > 0.0,
                "the disclosure was scrolled into view"
            );
            let at = scroll.child.as_ref().unwrap().children()[2].children()[0]
                .get_rect()
                .center();
            assert!(scroll.content_viewport_rect().contains(at));
            assert!(
                !measured
                    .send(&mut scroll, &cursor_moved(at.x, at.y))
                    .handled,
                "hover transitions do not consume motion intended for a sibling"
            );
            assert!(
                measured
                    .send(&mut scroll, &mouse(ElementState::Pressed))
                    .handled
            );
            assert!(
                measured
                    .send(&mut scroll, &mouse(ElementState::Released))
                    .handled
            );
            assert_eq!(
                opened.get(),
                Some(true),
                "the real scrolled disclosure opens at scale {scale}"
            );
        }
    }

    phase a_scale_in_a_focused_pane_gets_navigation_keys_first;
    {
        let scale = tilo_ui_base::LocalState::new(1.0);
        let mut slider = crate::widget::Slider::from_state(&scale).range(0.8, 2.0);
        slider.set_focus(true);
        let mut column = Column::new().with_intrinsic_height().push(Box::new(slider));
        for _ in 0..15 {
            column = column.push(Box::new(Text::new("More settings")));
        }
        let mut scroll = Scrollable::new_vertical()
            .with_height(150.0)
            .with_child(Box::new(column));
        let (tree, node) = crate::test_support::lay_out_measured(
            &mut scroll,
            400.0,
            150.0,
            &Theme::dark(),
        );
        assert!(scroll.vertical_overflows());
        scroll.set_focus(true);
        let mut sender = Dispatch::new().layout(&tree, node);
        sender.send(&mut scroll, &named_key(NamedKey::End));
        assert_eq!(scale.get(), 2.0);
        assert_eq!(scroll.offset_y(), 0.0);
        sender.send(&mut scroll, &named_key(NamedKey::Home));
        assert_eq!(scale.get(), 0.8);
    }

    phase keyboard_scrolling_and_focusability_require_scrollable_focus;
    {
        {
            use tilo_ui_base::a11y::Role;
            let s = vertical(1200.0);
            let node = Widget::accessibility(&s).expect("scroll container is a region");
            assert_eq!(node.role, Role::Group);
            assert_eq!(
                node.name, None,
                "a scroll container carries no name of its own"
            );
            assert_eq!(node.value, None);
        }

        {
            assert!(
                Widget::is_focusable(&vertical(1200.0)),
                "overflowing is focusable"
            );
            assert!(
                !Widget::is_focusable(&vertical(150.0)),
                "fitting is not focusable"
            );
            let mut hidden = vertical(1200.0);
            hidden.show_scrollbar = false;
            assert!(!Widget::is_focusable(&hidden));
        }

        {
            let mut s = vertical(1200.0); // viewport 300, max_scroll 900
            s.set_focus(true);
            assert!(s.is_focused());

            assert!(
                dispatch(&mut s, &named_key(NamedKey::PageDown)),
                "PageDown handled"
            );
            let page = 300.0 * PAGE_FRACTION;
            assert!(
                (s.offset_y() - page).abs() < 0.5,
                "PageDown ≈ 0.9 viewport, got {}",
                s.offset_y()
            );

            assert!(dispatch(&mut s, &named_key(NamedKey::End)), "End handled");
            assert!(
                (s.offset_y() - 900.0).abs() < 1e-3,
                "End → bottom, got {}",
                s.offset_y()
            );

            assert!(
                dispatch(&mut s, &named_key(NamedKey::PageUp)),
                "PageUp handled"
            );
            assert!(
                (s.offset_y() - (900.0 - page)).abs() < 0.5,
                "PageUp from bottom, got {}",
                s.offset_y()
            );

            assert!(dispatch(&mut s, &named_key(NamedKey::Home)), "Home handled");
            assert_eq!(s.offset_y(), 0.0, "Home → top");

            assert!(
                dispatch(&mut s, &named_key(NamedKey::ArrowDown)),
                "ArrowDown handled"
            );
            assert!(
                (s.offset_y() - LINE_STEP).abs() < 1e-3,
                "ArrowDown = one line, got {}",
                s.offset_y()
            );
        }

        {
            let mut s = vertical(1200.0);
            assert!(!s.is_focused());
            assert!(
                !dispatch(&mut s, &named_key(NamedKey::PageDown)),
                "unfocused key not handled"
            );
            assert_eq!(s.offset_y(), 0.0, "unfocused container does not scroll");
        }
    }

    phase wheel_scrolls_vertically_and_horizontally;
    {
        {
            let mut s = vertical(1200.0);
            let before = s.offset_y();
            let ev = tilo_ui_base::synthetic_input::mouse_wheel(0.0, -1.0);
            assert!(dispatch(&mut s, &ev), "wheel handled");
            assert!(s.offset_y() > before, "wheel down increases offset");
        }

        {
            use winit::keyboard::ModifiersState;
            let mut s = both(1200.0, 1200.0);
            let shift = winit::event::Modifiers::from(ModifiersState::SHIFT);
            let wheel = WindowEvent::MouseWheel {
                device_id: winit::event::DeviceId::dummy(),
                delta: MouseScrollDelta::LineDelta(0.0, -1.0), // a plain vertical wheel
                phase: winit::event::TouchPhase::Moved,
            };
            assert!(
                Dispatch::new()
                    .modifiers(shift)
                    .send(&mut s, &wheel)
                    .handled,
                "shift+wheel handled"
            );
            assert!(
                s.offset_x() > 0.0,
                "shift+wheel scrolls X, got x={}",
                s.offset_x()
            );
            assert_eq!(s.offset_y(), 0.0, "shift+wheel leaves Y untouched");
        }

        {
            let mut s = both(1200.0, 1200.0);
            let tilt = WindowEvent::MouseWheel {
                device_id: winit::event::DeviceId::dummy(),
                delta: MouseScrollDelta::LineDelta(-1.0, 0.0), // horizontal tilt
                phase: winit::event::TouchPhase::Moved,
            };
            assert!(dispatch(&mut s, &tilt), "tilt wheel handled");
            assert!(
                s.offset_x() > 0.0,
                "tilt wheel scrolls X, got x={}",
                s.offset_x()
            );
        }
    }

    // A control below the fold answers once the view is scrolled to it: the press lands on the
    // control where it now stands, translated by the view's offset.
    phase a_press_on_a_control_scrolled_into_view_reaches_it;
    {
        use tilo_ui_controls::widget::Button;
        let clicked = Rc::new(Cell::new(0_u32));
        let seen = Rc::clone(&clicked);
        let mut column = Column::new().with_intrinsic_height();
        for _ in 0..20 {
            column = column.push(Box::new(tilo_ui_controls::widget::Text::new(
                "Spacer row",
            )));
        }
        column = column.push(Box::new(
            Button::new("delete-item", "Delete item")
                .on_click(move || seen.set(seen.get().saturating_add(1))),
        ));
        let mut scroll = Scrollable::new_vertical()
            .with_height(150.0)
            .with_child(Box::new(column));
        let mut tree = TaffyTree::new();
        let mut nodes = HashMap::new();
        let node = scroll.build_layout(&mut tree, &Theme::dark(), &mut nodes);
        tilo_ui_base::widget::solve_test_layout(
            &mut tree,
            node,
            Some((
                taffy::AvailableSpace::Definite(400.0),
                taffy::AvailableSpace::Definite(150.0),
            )),
        )
        .unwrap();
        scroll.apply_layout(&tree, node, Point::ZERO);
        let button = |scroll: &Scrollable| {
            scroll
                .child
                .as_ref()
                .expect("the view holds a column")
                .children()
                .last()
                .expect("the column holds the control")
                .get_rect()
        };
        assert!(
            button(&scroll).y0 >= scroll.rect.y1,
            "the control starts below the view: {:?} in {:?}",
            button(&scroll),
            scroll.rect
        );
        scroll.set_offset_y(scroll.max_offset_y());
        scroll.apply_layout(&tree, node, Point::ZERO);
        let at = button(&scroll);
        assert!(
            at.y0 >= scroll.rect.y0 && at.y1 <= scroll.rect.y1 + 0.5,
            "scrolled into view: {at:?} in {:?}",
            scroll.rect
        );
        let centre = at.center();
        let mut sender = Dispatch::new().layout(&tree, node);
        for event in [
            cursor_moved(centre.x, centre.y),
            mouse(ElementState::Pressed),
            mouse(ElementState::Released),
        ] {
            sender.send(&mut scroll, &event);
        }
        assert_eq!(
            clicked.get(),
            1,
            "the control inside the scrolled view answers a press where it stands"
        );
    }

    phase a_page_key_the_focused_field_leaves_alone_pages_the_view_holding_it;
    {
        let mut scroll =
            Scrollable::new_vertical().with_child(Box::new(FocusedField { rect: Rect::ZERO }));
        let mut taffy = TaffyTree::new();
        let mut nodes = HashMap::new();
        let node = scroll.build_layout(&mut taffy, &Theme::dark(), &mut nodes);
        tilo_ui_base::widget::solve_test_layout(&mut taffy, node, Some((taffy::AvailableSpace::Definite(200.0), taffy::AvailableSpace::Definite(300.0))))
            .unwrap();
        scroll.apply_layout(&taffy, node, Point::ZERO);
        assert!(
            !scroll.is_focused(),
            "the field has the focus, not the view"
        );
        assert!(
            dispatch(&mut scroll, &named_key(NamedKey::PageDown)),
            "PageDown taken"
        );
        let page = scroll.offset_y();
        assert!(page > 200.0, "a page down: {page}");
        assert!(
            dispatch(&mut scroll, &named_key(NamedKey::PageUp)),
            "PageUp taken"
        );
        assert_eq!(scroll.offset_y(), 0.0, "back at the top");
        assert!(
            !dispatch(&mut scroll, &named_key(NamedKey::PageUp)),
            "at the top, PageUp is left to the view around it"
        );
    }
}

tilo_test_env::scenario! {
    /// The bars: thumb geometry and presses, corners, fades and the primary region.
    /// Each phase was a test of its own and builds its own fixture.
    fn bars_thumbs_and_edge_fades;

    phase focus_keeps_bars_legible_but_only_the_approached_axis_grows;
    {
        use tilo_process_services::time::testing::with_monotonic_time;
        let mut scroll = both(1200.0, 1200.0);
        scroll.set_focus(true);
        let theme = Theme::dark().with_reduce_motion(false);
        let paint = |scroll: &Scrollable| {
            scroll.draw_bar_overlay(&mut vello::Scene::new(), Affine::IDENTITY, &theme);
        };
        let start = tilo_process_services::time::now();
        let thumb = scroll.thumb_rect(ScrollAxis::Vertical).unwrap();
        let edge = cursor_moved(thumb.x0 + 0.5, thumb.center().y);
        with_monotonic_time(start, || {
            paint(&scroll);
            assert!(!scroll.needs_animation_frame());
            dispatch(&mut scroll, &edge);
            paint(&scroll);
            assert!(scroll.reveals[0].needs_frame());
            assert!(!scroll.reveals[1].needs_frame());
            assert!(dispatch(&mut scroll, &mouse(ElementState::Pressed)));
            assert!(scroll.wants_pointer_capture());
            dispatch(&mut scroll, &WindowEvent::CursorLeft {
                device_id: winit::event::DeviceId::dummy(),
            });
            assert!(scroll.wants_pointer_capture());
            dispatch(&mut scroll, &WindowEvent::Focused(false));
            assert!(!scroll.wants_pointer_capture());
            paint(&scroll);
        });
        with_monotonic_time(start + Duration::from_secs(2), || {
            paint(&scroll);
            scroll.mark_drawn();
            assert!(!scroll.needs_animation_frame());
            assert_eq!(scroll.thumb_rect(ScrollAxis::Vertical), Some(thumb));
            dispatch(&mut scroll, &edge);
            paint(&scroll);
            assert!(scroll.needs_animation_frame(), "same-position reentry");
            scroll.draw_bar_overlay(&mut vello::Scene::new(), Affine::IDENTITY, &theme.clone().with_reduce_motion(true));
            scroll.mark_drawn();
            assert!(!scroll.needs_animation_frame());
        });
    }

    phase thumb_drags_and_track_presses_scroll_by_offset_and_page;
    {
        {
            let mut s = vertical(1200.0); // max_scroll = 900
            let thumb = s.vertical_thumb().unwrap();
            let bar_x = s.rect.x1 - BAR_MARGIN - BAR_THICKNESS / 2.0;
            let mid_y = f64::midpoint(thumb.y0, thumb.y1);

            dispatch(&mut s, &cursor_moved(bar_x, mid_y));
            assert!(
                dispatch(&mut s, &mouse(ElementState::Pressed)),
                "press on thumb handled"
            );
            assert!(s.vbar.is_dragging(), "press on thumb begins a drag");
            assert!(s.wants_pointer_capture(), "drag requests pointer capture");
            assert_eq!(s.offset_y(), 0.0);

            dispatch(&mut s, &cursor_moved(bar_x, mid_y + 100.0));
            assert!(s.offset_y() > 0.0, "drag down increases offset");
            assert!(s.offset_y() <= 900.0, "offset stays clamped to max");
            let after_down = s.offset_y();

            dispatch(&mut s, &cursor_moved(bar_x, mid_y - 100.0));
            assert!(s.offset_y() < after_down, "drag up decreases offset");

            dispatch(&mut s, &mouse(ElementState::Released));
            assert!(!s.vbar.is_dragging(), "release ends the drag");
        }

        {
            let mut s = vertical(1200.0);
            let thumb = s.vertical_thumb().unwrap();
            let bar_x = s.rect.x1 - BAR_MARGIN - BAR_THICKNESS / 2.0;
            let below_y = thumb.y1 + 5.0;
            dispatch(&mut s, &cursor_moved(bar_x, below_y));
            assert!(
                dispatch(&mut s, &mouse(ElementState::Pressed)),
                "track click handled"
            );
            assert!(!s.vbar.is_dragging(), "track click does not start a drag");
            let paged = s.offset_y();
            assert!(paged > 0.0, "click below thumb pages down: {paged}");
            let page_frac = PAGE_FRACTION;
            assert!(
                (paged - 300.0 * page_frac).abs() < 1.0,
                "page step should be ≈viewport*{page_frac}, got {paged}",
            );
        }

        {
            let mut s = both(1200.0, 1200.0);
            let track = s.horizontal_track().expect("h-bar shown");
            let thumb = s.thumb_rect(ScrollAxis::Horizontal).expect("h-thumb");
            let mid_x = f64::midpoint(thumb.x0, thumb.x1);
            let bar_y = track.y0 + track.height() / 2.0;
            dispatch(&mut s, &cursor_moved(mid_x, bar_y));
            assert!(
                dispatch(&mut s, &mouse(ElementState::Pressed)),
                "press on h-thumb handled"
            );
            assert!(s.hbar.is_dragging(), "h-thumb press begins a drag");
            dispatch(&mut s, &cursor_moved(mid_x + 80.0, bar_y));
            assert!(
                s.offset_x() > 0.0,
                "drag right increases offset_x: {}",
                s.offset_x()
            );
            dispatch(&mut s, &mouse(ElementState::Released));
            assert!(!s.hbar.is_dragging(), "release ends the h-drag");
        }

        {
            let mut s = vertical(3000.0); // viewport 300, max_scroll 2700
            let bar_x = s.rect.x1 - BAR_MARGIN - BAR_THICKNESS / 2.0;
            let thumb = s.vertical_thumb().unwrap();
            let click_y = thumb.y1 + (s.rect.y1 - thumb.y1) * 0.8;
            dispatch(&mut s, &cursor_moved(bar_x, click_y));
            assert!(
                dispatch(&mut s, &mouse(ElementState::Pressed)),
                "track press handled"
            );
            assert!(
                s.hold.is_some(),
                "a track press below the thumb arms a hold"
            );
            assert!(!s.needs_animation_frame(), "a repeat is a wait, not motion");
            assert_eq!(
                s.next_wake_deadline(),
                s.hold.map(|h| h.next_at),
                "a held track pins the bar and wakes for its next page"
            );
            let after_first = s.offset_y();
            assert!(after_first > 0.0, "first page moved down: {after_first}");
            assert!(
                s.wants_pointer_capture(),
                "a live hold captures the pointer"
            );

            let mut prev = after_first;
            let mut steps = 0;
            for _ in 0..40 {
                let due = s.hold.map(|h| h.next_at).unwrap();
                s.advance_hold(due + Duration::from_millis(1));
                if s.offset_y() > prev {
                    steps += 1;
                    prev = s.offset_y();
                } else {
                    break; // thumb reached the click point → paging stopped
                }
            }
            assert!(
                steps >= 2,
                "the hold auto-repeats past the first page ({steps} extra steps)"
            );

            let thumb_now = s.vertical_thumb().unwrap();
            assert!(
                thumb_now.y1 >= click_y - BAR_THICKNESS && thumb_now.y0 <= click_y + 1.0,
                "paging stopped at the click, thumb=({},{}) click_y={click_y}",
                thumb_now.y0,
                thumb_now.y1,
            );

            assert!(
                dispatch(&mut s, &mouse(ElementState::Released)),
                "release handled"
            );
            assert!(s.hold.is_none(), "release ends the hold");
        }
    }

    phase edge_fades_show_only_where_more_content_can_scroll_in;
    {
        use tilo_ui_base::surface::ContentEdge;
        let mut scroll = vertical(900.0).with_edge_fade();
        assert_eq!(scroll.faded_edges(), vec![ContentEdge::Bottom]);
        scroll.set_offset_y(100.0);
        assert_eq!(
            scroll.faded_edges(),
            vec![ContentEdge::Top, ContentEdge::Bottom]
        );
        scroll.set_offset_y(f32::MAX);
        assert_eq!(scroll.faded_edges(), vec![ContentEdge::Top]);
        assert!(vertical(900.0).faded_edges().is_empty(), "off unless asked");
        assert!(
            vertical(100.0).with_edge_fade().faded_edges().is_empty(),
            "fits"
        );
    }

    phase an_overflowing_view_settles_without_a_thumb;
    {
        use tilo_process_services::time::testing::with_monotonic_time;
        use tilo_ui_base::scroll::scrollbar::BAR_HOLD_MS;
        // Content that really overflows, as a dock does on a phone: once the frame has settled
        // and nobody is scrolling or reaching for it, no bar shows.
        let mut s = both(1200.0, 300.0);
        assert!(s.horizontal_overflows(), "the content runs past the view");
        let start = tilo_process_services::time::now();
        with_monotonic_time(start, || {
            assert_eq!(
                s.bar_opacity_at(start, false),
                0.0,
                "nothing has asked for the bar: it is not drawn on the frame the overflow is known"
            );
        });
        // A wheel scroll shows it, and it is gone once the hold and the fade have passed.
        assert!(s.on_wheel(
            &MouseScrollDelta::LineDelta(-1.0, 0.0),
            TouchPhase::Moved,
            false,
            1.0
        ));
        with_monotonic_time(start, || {
            assert!(
                s.bar_opacity_at(start, false) > 0.9,
                "a scroll shows the bar"
            );
        });
        let settled = start + Duration::from_millis(BAR_HOLD_MS + 1_000);
        with_monotonic_time(settled, || {
            assert_eq!(
                s.bar_opacity_at(settled, false),
                0.0,
                "settled, the overflowing view shows no thumb"
            );
        });
    }

    phase a_hugging_body_shows_every_tile_and_keeps_no_gutter;
    {
        use crate::widget::arrange::{Align, Distribute, Row as ArrangeRow, Stack as ArrangeStack};
        use tilo_ui_base::tokens::Rhythm;
        use tilo_ui_controls::widget::{Container, Row};
        fn leaves(w: &dyn Widget, out: &mut Vec<Rect>) {
            out.extend((w.name() == "TestLeaf").then(|| w.get_rect()));
            for child in w.children() {
                leaves(child, out);
            }
        }
        // The floating dock on a 1440 display: a rounded body hugging what it holds, a sideways
        // view inside it, six tiles that fit across the display. The body takes its width from
        // the tiles, so the view is as wide as them and keeps no bar for an overflow its own
        // short box made.
        let tiles = (0..6).fold(Row::new().no_wrap(), |row, _| {
            row.push(Box::new(TestLeaf::sized(44.0, 40.0)))
        });
        let scroll = Scrollable::new_horizontal()
            .with_child(Box::new(ArrangeStack::stack().fill_width().push(Box::new(tiles))));
        let body = Container::new()
            .hug()
            .with_inset(Rhythm::Related)
            .narrows()
            .with_child(Box::new(scroll));
        let mut footer = ArrangeRow::row()
            .fill_width()
            .align(Align::Center)
            .distribute(Distribute::Center)
            .padding(Rhythm::Related)
            .push(Box::new(body));
        host_solve(&mut footer, 1440.0, 400.0);
        let body = &footer.children()[0];
        let view = &body.children()[0];
        let scroll = view
            .as_any()
            .and_then(|any| any.downcast_ref::<Scrollable>())
            .expect("the body shows the sideways view");
        let gap = f64::from(Theme::dark().tokens.spacing.rhythm.get(Rhythm::Related));
        let mut shown = Vec::new();
        leaves(&**view, &mut shown);
        assert_eq!(shown.len(), 6, "the dock holds its six tiles: {shown:?}");
        for tile in &shown {
            assert!(
                tile.x1 <= scroll.rect.x1 + 0.5,
                "a tile runs past the body: {tile:?} in {:?}",
                scroll.rect
            );
        }
        assert!(
            body.get_rect().width() >= 6.0 * 44.0 + 5.0 * gap + 2.0 * gap - 0.5,
            "the body hugs all six tiles: {:?}",
            body.get_rect()
        );
        assert!(
            !scroll.horizontal_overflows() && !scroll.reserve_horizontal,
            "six tiles fit, so no gutter and no thumb: content {} in {}",
            scroll.content_w,
            scroll.viewport_w
        );
        assert!(scroll.horizontal_thumb().is_none(), "no thumb");
    }


}

use std::collections::HashMap;
use tilo_ui_controls::{widget::Column, widget::Text};

use tilo_ui_base::synthetic_input::named_key;

/// A scroll view keeps the descendant that names itself in view when that name changes: the
/// row of strips shows the front one as the person moves between windows, without waiting to be
/// panned there, and a second layout with the same name leaves it where it is.
#[test]
fn a_scroll_keeps_the_named_descendant_in_view() {
    let mut row = tilo_ui_controls::widget::Row::new().no_wrap();
    for index in 0..8 {
        row = row.push(Box::new(Kept {
            rect: Rect::ZERO,
            name: if index == 7 { "front" } else { "" },
        }));
    }
    let mut scroll = Scrollable::new_horizontal().with_child(Box::new(row));
    scroll.keep_in_view("front");
    let mut taffy = TaffyTree::new();
    let mut nodes = HashMap::new();
    let node = scroll.build_layout(&mut taffy, &Theme::dark(), &mut nodes);
    tilo_ui_base::widget::solve_test_layout(
        &mut taffy,
        node,
        Some((
            taffy::AvailableSpace::Definite(400.0),
            taffy::AvailableSpace::Definite(400.0),
        )),
    )
    .unwrap();
    scroll.apply_layout(&taffy, node, Point::ZERO);
    let moved = scroll.offset_x();
    assert!(
        moved > 0.0,
        "the scroll moves to show the one kept in view, not left at {moved}"
    );
    scroll.apply_layout(&taffy, node, Point::ZERO);
    assert_eq!(
        scroll.offset_x(),
        moved,
        "the same one kept in view leaves the content where it is"
    );
}

#[test]
fn the_compact_strip_rail_drags_from_the_first_shortcut_to_the_last_on_both_axes() {
    for axis in [ScrollAxis::Horizontal, ScrollAxis::Vertical] {
        let mut strip = Scrollable::new(axis);
        strip.strip = true;
        strip.bar_margin = 0.0;
        strip.rect = Rect::new(0.0, 0.0, 360.0, 360.0);
        strip.set_viewport_size(360.0, 360.0);
        strip.set_content_size(1440.0, 1440.0);
        let horizontal = matches!(axis, ScrollAxis::Horizontal);
        let start = strip.thumb_rect(axis).expect("overflow marker").center();
        let move_to = |along| {
            if horizontal {
                cursor_moved(along, start.y)
            } else {
                cursor_moved(start.x, along)
            }
        };
        let first = if horizontal { start.x } else { start.y };
        assert!(
            first > 72.0 && first < 180.0,
            "marker clear of the outer shortcuts"
        );
        dispatch(&mut strip, &cursor_moved(start.x, start.y));
        assert!(dispatch(&mut strip, &mouse(ElementState::Pressed)));
        dispatch(&mut strip, &move_to(180.0));
        assert!((strip.offset_along_axis() - 540.0).abs() < 1.0);
        dispatch(&mut strip, &move_to(360.0 - first));
        dispatch(&mut strip, &mouse(ElementState::Released));
        assert!((strip.offset_along_axis() - 1080.0).abs() < 1.0);
        strip.overlay = false;
        let end = strip.thumb_rect(axis).expect("persistent thumb").center();
        assert!(if horizontal { end.x } else { end.y } > 288.0);
    }
}

#[test]
fn a_shorter_strip_reveals_the_selected_shortcut_then_allows_manual_scrolling() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut row = tilo_ui_controls::widget::Row::new().no_wrap();
    for index in 0..8 {
        row = row.push(Box::new(Kept {
            rect: Rect::ZERO,
            name: if index == 7 { "writer" } else { "" },
        }));
    }
    let mut strip = Scrollable::new_horizontal().with_child(Box::new(row));
    strip.strip = true;
    let marker = |strip: &Scrollable| {
        let mut scene = vello::Scene::new();
        strip.draw_bar_overlay(
            &mut scene,
            Affine::IDENTITY,
            &Theme::dark().with_reduce_motion(false),
        );
        !scene.encoding().draw_tags.is_empty()
    };
    host_solve(&mut strip, 1800.0, 120.0);
    assert!(!marker(&strip), "a shelf that fits has no marker");
    host_solve(&mut strip, 400.0, 120.0);
    assert!(
        marker(&strip),
        "more shortcuts are discoverable before input"
    );
    strip.keep_in_view("writer");
    host_solve(&mut strip, 400.0, 120.0);
    let wide = strip.offset_x();
    assert!(wide > 0.0);
    host_solve(&mut strip, 280.0, 120.0);
    assert!(strip.offset_x() >= wide + 119.0);
    assert!(strip.pan(-180.0, 0.0));
    let chosen = strip.offset_x();
    host_solve(&mut strip, 280.0, 120.0);
    assert!((strip.offset_x() - chosen).abs() < 0.5);
    let later = tilo_process_services::time::now() + Duration::from_secs(5);
    tilo_process_services::time::testing::with_monotonic_time(later, || {
        assert!(marker(&strip));
        strip.mark_drawn();
        assert!(!strip.needs_terminal_fade_frame());
        assert!(!strip.needs_animation_frame());
    });
}

/// A section of a page is named, and the page's scroll asked for it shows it: a place of the
/// window that is a section below the fold comes into view, and naming another section of the
/// page moves to that one.
#[test]
fn a_page_scroll_shows_the_section_it_is_asked_for() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let section = |name: &str| {
        let mut section =
            crate::widget::Section::new(vec![Box::new(TestLeaf::sized(300.0, 200.0)) as Element]);
        section.set_named(Some(name.to_owned()));
        Box::new(section) as Element
    };
    let page = Column::new()
        .push(Box::new(
            tilo_ui_controls::widget::Container::new().with_size(300.0, 900.0),
        ))
        .push(section("rules"))
        .push(Box::new(
            tilo_ui_controls::widget::Container::new().with_size(300.0, 900.0),
        ))
        .push(section("services"));
    let mut scroll = Scrollable::new_vertical()
        .with_height(400.0)
        .with_child(Box::new(page));
    host_solve(&mut scroll, 400.0, 400.0);
    assert!(
        scroll.offset_y().abs() < f32::EPSILON,
        "nothing asked, the page stands at its top"
    );
    scroll.keep_in_view("rules");
    host_solve(&mut scroll, 400.0, 400.0);
    let rules = scroll.offset_y();
    assert!(
        rules > 0.0 && rules <= 900.0,
        "the rules section, 900 down, comes into view: {rules}"
    );
    scroll.keep_in_view("services");
    host_solve(&mut scroll, 400.0, 400.0);
    let services = scroll.offset_y();
    assert!(
        services > rules,
        "naming another section moves to it: {services}"
    );
    // The person scrolls back to the top; asking for the same section again shows it again.
    scroll.set_offset_y(0.0);
    scroll.keep_in_view_asked("services", 1);
    host_solve(&mut scroll, 400.0, 400.0);
    assert!(
        (scroll.offset_y() - services).abs() < 1.0,
        "a second ask for the section shows it again: {}",
        scroll.offset_y()
    );
    // A layout that asks nothing new leaves where the person put the page.
    scroll.set_offset_y(0.0);
    scroll.keep_in_view_asked("services", 1);
    host_solve(&mut scroll, 400.0, 400.0);
    assert!(scroll.offset_y().abs() < f32::EPSILON);
}

/// A place a link names inside a titled section comes into view with the section's title: in a
/// 1280×800 window scrolled past it, the link to one agent of the Agents list shows the list's
/// heading above the agent, never the agent with the heading cut off by the view's top edge.
#[test]
fn a_named_place_shows_with_the_title_of_its_section() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let filler =
        || Box::new(tilo_ui_controls::widget::Container::new().with_size(900.0, 2000.0)) as Element;
    let mut agent =
        crate::widget::Section::new(vec![Box::new(TestLeaf::sized(900.0, 240.0)) as Element]);
    agent.set_named(Some("agent/scout".to_owned()));
    let agents = crate::widget::Section::titled(
        "Agents",
        vec![
            Box::new(TestLeaf::sized(900.0, 120.0)) as Element,
            Box::new(agent) as Element,
        ],
    );
    let page = Column::new()
        .push(filler())
        .push(Box::new(agents))
        .push(filler());
    let mut scroll = Scrollable::new_vertical()
        .with_height(800.0)
        .with_child(Box::new(page));
    host_solve(&mut scroll, 1280.0, 800.0);
    // The person is further down the page than the list when the link arrives.
    scroll.set_offset_y(3500.0);
    host_solve(&mut scroll, 1280.0, 800.0);
    scroll.keep_in_view("agent/scout");
    host_solve(&mut scroll, 1280.0, 800.0);
    let shown = scroll.rect;
    let agents = scroll.children()[0].children()[1].get_rect();
    assert!(
        agents.y0 >= shown.y0 - 0.5 && agents.y0 < shown.y1,
        "the Agents section's top edge, its title, is in the visible area: {agents:?} in {shown:?}"
    );
}

/// A page of filler, an Agents section holding the agent a link names, and more filler: the
/// agent stands about 2,100 px down. `collapsed`, the Agents section starts closed.
fn agents_page(collapsed: bool) -> Element {
    let filler =
        || Box::new(tilo_ui_controls::widget::Container::new().with_size(900.0, 2000.0)) as Element;
    let mut agent =
        crate::widget::Section::new(vec![Box::new(TestLeaf::sized(900.0, 240.0)) as Element]);
    agent.set_named(Some("agent/scout".to_owned()));
    let agents = crate::widget::Section::titled(
        "Agents",
        vec![
            Box::new(TestLeaf::sized(900.0, 120.0)) as Element,
            Box::new(agent) as Element,
        ],
    );
    let agents = if collapsed {
        agents.collapsed()
    } else {
        agents
    };
    Box::new(
        Column::new()
            .push(filler())
            .push(Box::new(agents))
            .push(filler()),
    )
}

/// A link's place is shown once, and from there the page is the person's: the view building the
/// place's row again (its data changed) leaves the page where they scrolled it. The view is told
/// the place was shown, once.
#[test]
fn a_link_shows_its_place_once_and_then_lets_go() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let told = tilo_ui_base::Intents::default();
    let mut scroll = Scrollable::new_vertical()
        .with_height(800.0)
        .with_child(agents_page(false));
    scroll.when_shown(tilo_ui_base::component::Event::View(
        tilo_ui_base::component::Intent::new(&told, "page", "shown"),
    ));
    scroll.keep_in_view_once("agent/scout");
    host_solve(&mut scroll, 1280.0, 800.0);
    let place = scroll.offset_y();
    assert!(
        (2000.0..2200.0).contains(&place),
        "the page opens with the place, under its section's title, at the head of the view: {place}"
    );
    assert_eq!(told.take().len(), 1, "the view is told the place was shown");
    // The person scrolls back up; the view builds the page again and still names the place.
    scroll.set_offset_y(0.0);
    scroll.child = Some(agents_page(false));
    scroll.keep_in_view_once("agent/scout");
    host_solve(&mut scroll, 1280.0, 800.0);
    host_solve(&mut scroll, 1280.0, 800.0);
    assert!(
        scroll.offset_y().abs() < f32::EPSILON,
        "a row built again leaves the page where the person put it: {}",
        scroll.offset_y()
    );
    assert!(told.take().is_empty(), "the view is told once");
}

/// A place a link names inside a collapsed section opens that section, then comes into view,
/// with the section's title.
#[test]
fn a_link_to_a_place_in_a_collapsed_section_opens_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut scroll = Scrollable::new_vertical()
        .with_height(800.0)
        .with_child(agents_page(true));
    host_solve(&mut scroll, 1280.0, 800.0);
    let agents = |scroll: &Scrollable| {
        scroll.children()[0].children()[1]
            .as_any()
            .and_then(|any| any.downcast_ref::<crate::widget::Section>())
            .map(|section| (section.is_expanded(), section.get_rect()))
            .unwrap()
    };
    assert!(!agents(&scroll).0, "the Agents section starts closed");
    scroll.keep_in_view_once("agent/scout");
    host_solve(&mut scroll, 1280.0, 800.0);
    host_solve(&mut scroll, 1280.0, 800.0);
    let (open, rect) = agents(&scroll);
    assert!(open, "the link opens the section that holds its place");
    let agent = scroll.children()[0].children()[1].children()[2].get_rect();
    let shown = scroll.rect;
    assert!(
        agent.y0 >= shown.y0 - 0.5 && agent.y1 <= shown.y1 + 0.5 && rect.y0 >= shown.y0 - 0.5,
        "the place and the section's title are in view: {agent:?}, {rect:?} in {shown:?}"
    );
}

/// A wheel goes to the scroller under the pointer, innermost first: one that does not scroll that
/// way, or that the pointer stands outside of, leaves it to the one above, as a row of windows
/// takes the sideways wheel a window's own column is no use for.
#[test]
fn a_wheel_a_scroll_refuses_reaches_the_row_above_it() {
    let block = |width: f32, height: f32| {
        Box::new(tilo_ui_controls::testing::TestLeaf::sized(width, height)) as Element
    };
    let inner = Scrollable::new_vertical()
        .with_cursor(Point::new(50.0, 50.0))
        .with_child(block(200.0, 1600.0));
    let column = tilo_ui_controls::widget::Container::new()
        .with_size(200.0, 300.0)
        .with_child(Box::new(inner));
    let mut strip = tilo_ui_controls::widget::Row::new().no_wrap();
    strip = strip.push(Box::new(column)).push(block(800.0, 300.0));
    let mut row = Scrollable::new_horizontal()
        .with_cursor(Point::new(50.0, 50.0))
        .with_child(Box::new(strip));
    let mut taffy = TaffyTree::new();
    let mut nodes = HashMap::new();
    let node = row.build_layout(&mut taffy, &Theme::dark(), &mut nodes);
    tilo_ui_base::widget::solve_test_layout(
        &mut taffy,
        node,
        Some((
            taffy::AvailableSpace::Definite(400.0),
            taffy::AvailableSpace::Definite(400.0),
        )),
    )
    .unwrap();
    row.apply_layout(&taffy, node, Point::ZERO);
    let inner_offset = |row: &Scrollable| {
        row.children()[0].children()[0].children()[0]
            .as_any()
            .and_then(|any| any.downcast_ref::<Scrollable>())
            .map_or(0.0, Scrollable::offset_y)
    };

    let sideways = WindowEvent::MouseWheel {
        device_id: winit::event::DeviceId::dummy(),
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(-120.0, 0.0)),
        phase: TouchPhase::Moved,
    };
    let taken = Dispatch::new()
        .layout(&taffy, node)
        .send(&mut row, &sideways);
    assert!(taken.handled, "a wheel the column refuses is the row's");
    assert_eq!(row.offset_x(), 120.0, "the row went sideways");
    assert_eq!(inner_offset(&row), 0.0, "the column keeps its place");

    let outside = cursor_moved(50.0, 380.0);
    Dispatch::new()
        .layout(&taffy, node)
        .send(&mut row, &outside);
    let taken = Dispatch::new()
        .layout(&taffy, node)
        .send(&mut row, &sideways);
    assert!(
        taken.handled,
        "the row takes a wheel outside the column's viewport"
    );
    assert_eq!(row.offset_x(), 240.0, "the row went on sideways");
    assert_eq!(inner_offset(&row), 0.0, "the column keeps its place");
}

/// Showing a control whose edge falls between a display's pixels — the focus moving to a row of
/// a sheet below text of a fractional height — lands the content on a whole pixel of the display
/// it was placed on, so the rows it brings to view are drawn sharp; and it still shows the control.
#[test]
fn a_reveal_lands_the_content_on_a_whole_pixel() {
    for scale in [1.0_f32, 1.5, 2.0] {
        let mut spy = TestLeaf::sized(200.0, 500.0);
        spy.rect = Rect::new(12.0, 520.37, 188.0, 568.61);
        let mut scroll = vertical(900.0).with_child(Box::new(spy));
        scroll.rect = Rect::new(0.0, 0.0, 200.0, 300.0);
        scroll.placed_scale = Some(scale);
        let target = {
            let child = scroll.child.as_deref_mut().expect("child");
            std::ptr::from_ref::<dyn Widget>(child)
        };
        assert!(scroll.reveal_descendant(target, Rect::new(12.0, 520.37, 188.0, 568.61)));
        let offset = scroll.offset_y();
        let device = offset * scale;
        assert!(
            (device - device.round()).abs() < 1e-3,
            "at {scale}x the content stands between pixels, at offset {offset}"
        );
        assert!(
            offset <= 520.37 && offset + 300.0 >= 568.61 - 1.0,
            "at {scale}x the control is shown: offset {offset}"
        );
    }
}

/// A region measures what it holds in a copy of the window's tree. The copy answers each
/// proposal it is given: a scroller that filled the window when it was measured tall answers the
/// content it holds when it is measured at its natural size again, so a place that hugs it stands
/// as tall as the card, not as the viewport.
#[test]
fn a_measure_copy_answers_each_proposal_it_is_given() {
    use std::cell::RefCell;
    use tilo_ui_base::component::Described;
    use tilo_ui_base::widget::{Manual, MeasureConstraint};
    let card = crate::widget::arrange::Stack::stack()
        .push(Box::new(Text::new("Two notes changed.")))
        .push(Box::new(Text::new("Looked up Notes and 5 more steps")));
    let body: Element = Box::new(Scrollable::new_vertical().with_child(Box::new(card)));
    let place: Element = Box::new(crate::widget::CanvasPlace::from_props(
        "turn",
        crate::widget::PlaceProps {
            name: Some("what changed?".into()),
            body: Some(body),
            ..crate::widget::PlaceProps::default()
        },
    ));
    let measured = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&measured);
    let mut region = Manual::new(move |cx| {
        let measure = |cx: &mut tilo_ui_base::widget::ManualContext<'_>, height| {
            cx.measure_child(
                0,
                Size {
                    width: MeasureConstraint::Exact(420.0),
                    height,
                },
            )
            .map(|m| m.size.height)
        };
        let tall = measure(cx, MeasureConstraint::Exact(600.0))?;
        let natural = measure(cx, MeasureConstraint::Intrinsic)?;
        let again = measure(cx, MeasureConstraint::Intrinsic)?;
        seen.borrow_mut().extend([tall, natural, again]);
        cx.place(
            0,
            Rect::from_origin_size((0.0, 0.0), (420.0, f64::from(natural))),
        )?;
        Ok(cx.available())
    })
    .filling()
    .child(place);
    host_solve(&mut region, 800.0, 600.0);
    let measured = measured.borrow();
    let count = measured.len();
    assert!(
        count >= 3 && count % 3 == 0,
        "the region measured in threes: {count}"
    );
    let [tall, natural, again] = [
        measured[count - 3],
        measured[count - 2],
        measured[count - 1],
    ];
    assert!(
        natural > 20.0 && natural < 200.0,
        "the body answers the card it holds: {natural}"
    );
    assert!(
        (tall - 600.0).abs() < 1.0,
        "a body measured at a height takes it: {tall}"
    );
    assert!(
        (again - natural).abs() < 0.5,
        "measured at its natural size again, the body answers the card: {natural} then {again}"
    );
}

/// A row whose box ends a pixel past where the layout put it: an edge rounded onto the pixel grid
/// past the content's own end, as the boxes of a long list placed at a fractional offset are.
struct HangingRow {
    leaf: TestLeaf,
    hang: f64,
}

impl Widget for HangingRow {
    tilo_ui_controls::delegate_widget_methods!(leaf: build_layout, apply_layout, draw, handle_event);

    fn get_rect(&self) -> Rect {
        let rect = self.leaf.get_rect();
        Rect::new(rect.x0, rect.y0, rect.x1, rect.y1 + self.hang)
    }

    fn name(&self) -> &'static str {
        "HangingRow"
    }
}

/// A scroll view that hugs what it holds, as a panel's list does, is as tall as its rows: they
/// fit, it keeps no gutter, and it shows no bar, even when a row's box is rounded a pixel past
/// the end. A bar there would stand over the rows' trailing controls (a group's chevron, a
/// notice's dot), since the view kept no gutter for it.
#[test]
fn a_hugging_scroll_that_fits_shows_no_bar_over_its_rows() {
    let theme = Theme::dark();
    let mut taffy = TaffyTree::<()>::new();
    let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let mut text = TextRenderer::new();
    let rows = Column::new()
        .with_no_padding()
        .with_intrinsic_height()
        .push(Box::new(TestLeaf::sized(300.0, 40.0)))
        .push(Box::new(TestLeaf::sized(300.0, 40.0)))
        .push(Box::new(HangingRow {
            leaf: TestLeaf::sized(300.0, 40.0),
            hang: 1.0,
        }));
    let mut scroll = Scrollable::new_vertical()
        .fit_content_height()
        .with_child(Box::new(rows));
    let node = scroll.build_layout(&mut taffy, &theme, &mut node_map);
    let room = taffy.parent_node(
        Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Column,
            size: Size::from_lengths(360.0, 600.0),
            ..Default::default()
        },
        &[node],
    );
    tilo_ui_base::widget::layout::solve_built(
        &mut scroll,
        &mut taffy,
        (room, node),
        &node_map,
        Size {
            width: taffy::AvailableSpace::Definite(360.0),
            height: taffy::AvailableSpace::Definite(600.0),
        },
        &mut text,
    )
    .unwrap();
    scroll.apply_layout(&taffy, node, Point::ZERO);
    let rows = scroll.children()[0].get_rect();
    assert!(
        (scroll.rect.height() - rows.height()).abs() < 0.5 && scroll.rect.height() < 600.0,
        "the view hugs its rows: {rows:?} in {:?}",
        scroll.rect
    );
    assert!(
        !scroll.reserve_vertical,
        "rows that fit keep the full width"
    );
    assert!(
        (rows.x1 - scroll.rect.x1).abs() < 0.5,
        "the rows reach the view's trailing edge: {rows:?} in {:?}",
        scroll.rect
    );
    assert_eq!(
        scroll.vertical_track(),
        None,
        "no bar stands over rows that fit"
    );
    assert!(!scroll.vertical_overflows(), "rows that fit do not scroll");
}

#[test]
fn a_limited_footer_hugs_short_content_and_scrolls_after_a_resize() {
    use tilo_ui_base::component::Described;
    let mut scroll = Scrollable::from_props(
        "places",
        ScrollProps {
            max_height: 240.0,
            content: Some(Box::new(TestLeaf::sized(260.0, 180.0))),
            ..ScrollProps::default()
        },
    );
    let mut tree = TaffyTree::new();
    let mut nodes = HashMap::new();
    let mut text = TextRenderer::new();
    let node = scroll.build_layout(&mut tree, &Theme::dark(), &mut nodes);
    let parent = tree.parent_node(
        Style {
            flex_direction: taffy::FlexDirection::Column,
            size: Size::from_lengths(320.0, 480.0),
            ..Default::default()
        },
        &[node],
    );
    let mut lay_out = |view: &mut Scrollable| {
        tilo_ui_base::widget::layout::solve_built(
            view,
            &mut tree,
            (parent, node),
            &nodes,
            Size {
                width: taffy::AvailableSpace::Definite(320.0),
                height: taffy::AvailableSpace::Definite(480.0),
            },
            &mut text,
        )
        .unwrap();
        view.apply_layout(&tree, node, Point::ZERO);
    };
    lay_out(&mut scroll);
    assert!((scroll.rect.height() - 180.0).abs() < 0.5);
    assert!(!scroll.vertical_overflows());
    assert!(scroll.set_props(ScrollProps {
        max_height: 108.0,
        ..ScrollProps::default()
    }));
    lay_out(&mut scroll);
    assert!((scroll.rect.height() - 108.0).abs() < 0.5);
    scroll.set_offset_y(f32::MAX);
    assert!((scroll.offset_y() - 72.0).abs() < 0.5);
}

#[test]
fn a_control_strip_respects_touch_keyboard_and_the_end_of_the_run() {
    use tilo_ui_base::component::Described;
    use winit::keyboard::Key;
    let mut lane = Scrollable::from_props(
        "shortcuts",
        ScrollProps {
            across: true,
            strip: true,
            ..ScrollProps::default()
        },
    );
    lane.set_viewport_size(240., 60.);
    lane.set_content_size(840., 60.);
    lane.motion = Theme::light().with_reduce_motion(true).motion();
    let wheel = |lane: &mut Scrollable, ticks| {
        lane.on_wheel(
            &MouseScrollDelta::LineDelta(0., ticks),
            TouchPhase::Moved,
            false,
            1.0,
        )
    };
    assert!(
        !wheel(&mut lane, 1.),
        "leave a wheel at the start to the parent"
    );
    assert!(lane.pan(40., 0.));
    assert!((lane.offset_x() - 40.).abs() < 0.1);
    assert!(wheel(&mut lane, -1.));
    assert!(
        lane.offset_x() > 40. && !lane.moving(),
        "reduced motion lands immediately"
    );
    assert!(lane.on_navigation_key(&Key::Named(NamedKey::End)));
    assert!((lane.offset_x() - 600.).abs() < 0.1);
    assert!(!wheel(&mut lane, -1.));
    assert!(lane.on_navigation_key(&Key::Named(NamedKey::Home)));
    assert!(lane.offset_x().abs() < 0.1);
}

/// Focus reaching something the view already shows with the room around it that fits moves
/// nothing: a control in the middle of the view, or a list exactly as tall as the view (no room
/// fits around it), leaves the content where the person is reading. One standing partly out moves
/// to show it.
#[test]
fn a_reveal_of_what_already_shows_with_its_room_moves_nothing() {
    for (shown, label) in [
        (
            Rect::new(12.0, 120.0, 188.0, 160.0),
            "a control in the middle of the view",
        ),
        (
            Rect::new(0.0, 0.0, 200.0, 300.0),
            "a list as tall as the view",
        ),
    ] {
        let mut scroll = revealing(shown);
        assert!(scroll.reveal(shown));
        assert!(
            scroll.offset_y().abs() < f32::EPSILON,
            "{label} already shows, yet the view moved to {}",
            scroll.offset_y()
        );
    }
    let partly = Rect::new(12.0, 280.0, 188.0, 320.0);
    let mut scroll = revealing(partly);
    assert!(scroll.reveal(partly));
    assert!(
        scroll.offset_y() >= 20.0 && 320.0 - scroll.offset_y() <= 300.0,
        "a control standing partly past the foot is brought in: offset {}",
        scroll.offset_y()
    );
}

/// A field that shows whole but stands flush against an edge of the view brings what names it
/// along: Shift-Tab onto a field at the view's top shows its label above it, and Tab onto one at
/// the foot shows the help under it.
#[test]
fn a_field_flush_against_an_edge_brings_its_label_or_help_into_view() {
    // The label at content 0..20, the field at 24..64, the view scrolled to the field's top.
    let mut scroll = revealing(Rect::new(12.0, 0.0, 188.0, 40.0));
    scroll.set_offset_y(24.0);
    assert!(scroll.reveal(Rect::new(12.0, 0.0, 188.0, 40.0)));
    assert!(
        scroll.offset_y() <= 0.0 + f32::EPSILON,
        "the label above a field flush at the top shows: offset {}",
        scroll.offset_y()
    );
    // The field at content 260..300, flush on the foot, its help at 304..324 under it.
    let foot = Rect::new(12.0, 260.0, 188.0, 300.0);
    let mut scroll = revealing(foot);
    assert!(scroll.reveal(foot));
    assert!(
        scroll.offset_y() + 300.0 >= 324.0,
        "the help under a field flush at the foot shows: offset {}",
        scroll.offset_y()
    );
}

/// A scroll view 300 high over 900 of content, holding one leaf at `rect`, revealed through its
/// own [`Widget::reveal_descendant`].
fn revealing(rect: Rect) -> Revealing {
    let mut spy = TestLeaf::sized(200.0, 500.0);
    spy.rect = rect;
    Revealing(vertical(900.0).with_child(Box::new(spy)))
}

struct Revealing(Scrollable);

impl Revealing {
    fn reveal(&mut self, rect: Rect) -> bool {
        let target = {
            let child = self.0.child.as_deref_mut().expect("child");
            std::ptr::from_ref::<dyn Widget>(child)
        };
        self.0.reveal_descendant(target, rect)
    }

    fn offset_y(&self) -> f32 {
        self.0.offset_y()
    }

    fn set_offset_y(&mut self, y: f32) {
        self.0.set_offset_y(y);
    }
}
