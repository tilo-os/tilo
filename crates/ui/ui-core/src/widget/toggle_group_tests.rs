use super::test_support::*;
use super::*;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::testing::dispatch;

use tilo_ui_base::synthetic_input::cursor_moved;

use tilo_ui_base::synthetic_input::mouse_press;

#[test]
fn a_disabled_strip_takes_no_input() {
    let mut g = group_at(
        vec![Segment::new("A"), Segment::new("B")],
        0,
        Rect::new(0.0, 0.0, 200.0, 32.0),
    )
    .with_enabled(false);
    dispatch(&mut g, &cursor_moved(150.0, 16.0));
    dispatch(&mut g, &mouse_press());
    assert_eq!(g.selected(), 0);
    assert!(!g.is_focusable());
}

#[test]
fn the_thumb_slides_to_a_clicked_segment_and_lands_on_a_key() {
    use tilo_process_services::time::testing::with_monotonic_time;
    use tilo_ui_base::tokens::MotionSource;
    let theme = Theme::dark();
    let mut g = ToggleGroup::new(
        vec![
            Segment::new("Day"),
            Segment::new("Week"),
            Segment::new("Month"),
        ],
        0,
    )
    // The strip fits its labels through `measure`, which a plain taffy
    // pass never calls: let it take the row's width instead.
    .fill();
    let mut taffy = TaffyTree::<()>::new();
    let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = g.build_layout(&mut taffy, &theme, &mut node_map);
    let root = taffy.parent_node(
        Style {
            size: Size::from_lengths(300.0, 40.0),
            ..Style::default()
        },
        &[node],
    );
    tilo_ui_base::widget::solve_test_layout(&mut taffy, root, None).unwrap();
    g.apply_layout(&taffy, node, Point::ZERO);
    let mut tr = TextRenderer::new();
    let presence = tilo_ui_base::presence::PresenceCtx::default();
    let mut paint = |g: &mut ToggleGroup| {
        let mut scene = Scene::new();
        g.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut tr,
            &theme,
            presence.draw_env(),
        ));
    };
    let t0 = tilo_process_services::time::now();
    let at = |ms: u64| t0 + tilo_process_services::time::Duration::from_millis(ms);
    with_monotonic_time(t0, || paint(&mut g));
    assert!(!g.needs_animation_frame(), "the first paint rests");
    let (first, last) = (g.segment_rects[0], g.segment_rects[2]);
    with_monotonic_time(t0, || {
        tilo_ui_base::motion::note_source(MotionSource::Pointer);
        g.set_selected(2);
        paint(&mut g);
        assert!(
            g.needs_animation_frame(),
            "the thumb slides: segments {:?}, thumb target {:?}, thumb for {}, selected {}, chosen {:?}, settles {:?}, source {:?}, reduced {}",
            g.segment_rects,
            g.thumb.target(),
            g.thumb_for,
            g.selected,
            g.chosen,
            g.thumb.settles_at(),
            tilo_ui_base::motion::input_source(),
            theme.motion().reduced()
        );
    });
    with_monotonic_time(at(60), || {
        paint(&mut g);
        let drawn = g.last_thumb.expect("on its way");
        assert!(
            drawn.x0 > first.x0 && drawn.x0 < last.x0,
            "between the segments: {drawn:?}, first {first:?}, last {last:?}, value now {:?}, target {:?}",
            g.thumb.get(tilo_process_services::time::now()),
            g.thumb.target()
        );
    });
    with_monotonic_time(at(600), || {
        paint(&mut g);
        assert!(!g.needs_animation_frame());
        assert_eq!(g.last_thumb, None, "landed on its segment");
        tilo_ui_base::motion::note_source(MotionSource::Keyboard);
        g.set_selected(0);
        paint(&mut g);
        assert!(!g.needs_animation_frame(), "a key's choice lands at once");
    });
}

#[test]
fn icon_segments_are_named_and_square() {
    let segments = vec![
        Segment::icon(tilo_ui_base::icons::Icon::List, "List"),
        Segment::icon(tilo_ui_base::icons::Icon::LayoutGrid, "Grid"),
    ];
    let mut g = ToggleGroup::new(segments, 0);
    let mut text = TextRenderer::new();
    g.measure_naturals(&mut text);
    assert!((g.naturals[0].0 - g.metrics.height.ceil()).abs() < 1e-9);
    let node = g.accessibility().expect("semantics");
    assert_eq!(node.children[1].name.as_deref(), Some("Grid"));
}

/// The chosen segment is found by its boundary against the track (3:1, WCAG 1.4.11), in one
/// choice and many, while its fill stays a light step off the track. The ratio is one of
/// lightness, so the choice shows in greyscale and on a strip of icons with no bold label.
#[test]
fn the_chosen_pill_is_bounded_against_its_track_in_every_theme() {
    use tilo_ui_base::a11y::contrast_ratio;
    let mut failures = Vec::new();
    for theme in tilo_ui_base::theme::ALL_PRESETS_FOR_TEST
        .iter()
        .map(|theme| theme())
    {
        let track = segment_ground(&theme, SegmentedStyle::Segmented);
        let tier = segment_tier(
            &theme,
            SegmentedStyle::Segmented,
            SelectionState::active(true),
        );
        let edge = tier.border.expect("the chosen pill draws its boundary");
        let ratio = contrast_ratio(edge, track);
        if ratio < NON_TEXT_MIN_CONTRAST {
            failures.push(format!(
                "{}: boundary {ratio:.2}:1 on its track",
                theme.name
            ));
        }
        let rest = segment_tier(&theme, SegmentedStyle::Segmented, SelectionState::default());
        if rest.border.is_some() {
            failures.push(format!(
                "{}: an unchosen segment draws a boundary",
                theme.name
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A strip shows the pointer over each of its segments and nothing outside them: what a person
/// presses says it can be pressed.
#[test]
fn a_strip_shows_the_pointer_over_its_segments() {
    let g = group_at(
        vec![Segment::new("A"), Segment::new("B")],
        0,
        Rect::new(0.0, 0.0, 200.0, 32.0),
    );
    assert_eq!(
        Widget::cursor_shape(&g, Point::new(50.0, 16.0)),
        Some(winit::window::CursorIcon::Pointer),
        "the hand over a segment"
    );
    assert_eq!(
        Widget::cursor_shape(&g, Point::new(150.0, 16.0)),
        Some(winit::window::CursorIcon::Pointer)
    );
    assert_eq!(
        Widget::cursor_shape(&g, Point::new(250.0, 16.0)),
        None,
        "nothing over the strip's end"
    );
}

/// A strip with no room for its words folds into its picker, and stands at the picker's own
/// width — never in the few pixels a crowded row offers it — so its press stays a press the
/// person can hit.
#[test]
fn a_folded_strip_keeps_its_picker_width_in_a_crowded_row() {
    let theme = Theme::dark();
    let minimum = f32_of_f64(f64::from(theme.tokens.metrics.min_pointer_target));
    let mut g = ToggleGroup::new(
        vec![
            Segment::new("Shelf"),
            Segment::new("Settings"),
            Segment::new("Found online"),
        ],
        0,
    );
    let mut text = TextRenderer::new();
    let measured = g.measure(
        taffy::Size {
            width: None,
            height: None,
        },
        taffy::Size {
            width: taffy::AvailableSpace::Definite(20.0),
            height: taffy::AvailableSpace::Definite(48.0),
        },
        &mut text,
    );
    assert!(
        g.can_fold(),
        "a strip of three words folds when they do not fit"
    );
    assert!(
        measured.width >= minimum,
        "the folded picker stands {} wide, under the {minimum} point target",
        measured.width
    );
    assert!(
        measured.width > 20.5,
        "the folded picker took the crowded row's room instead of its own width"
    );
}

/// The picker a crowded row lays out is the press a person meets: a strip whose measure asks for
/// its picker's width is placed at it, never clamped down to the few pixels the row offered, and
/// the ComboBox a reader meets carries the same width.
#[test]
fn a_folding_strip_is_placed_at_its_picker_s_width() {
    let theme = Theme::dark();
    let minimum = f64::from(theme.tokens.metrics.min_pointer_target);
    let mut g = ToggleGroup::new(
        vec![
            Segment::new("Shelf"),
            Segment::new("Settings"),
            Segment::new("Found online"),
        ],
        0,
    );
    let mut taffy = TaffyTree::<()>::new();
    let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = g.build_layout(&mut taffy, &theme, &mut node_map);
    let root = taffy.parent_node(
        Style {
            size: Size::from_lengths(20.0, 48.0),
            ..Style::default()
        },
        &[node],
    );
    let mut tr = TextRenderer::new();
    taffy
        .compute_layout_with_measure(
            root,
            Size {
                width: taffy::AvailableSpace::Definite(20.0),
                height: taffy::AvailableSpace::Definite(48.0),
            },
            |known, available, id, _, _| {
                node_map.get(&id).map_or(
                    taffy::Size::ZERO,
                    // SAFETY: the tree owns each widget once, and the map is alive for the pass.
                    |ptr| unsafe { (**ptr).measure(known, available, &mut tr) },
                )
            },
        )
        .unwrap();
    g.apply_layout(&taffy, node, Point::ZERO);
    assert!(g.is_folded(), "a strip of three words folds in a row of 20");
    let bounds = g
        .accessibility()
        .expect("the folded strip is one picker")
        .bounds
        .expect("the picker has bounds")
        .to_rect();
    assert!(
        bounds.width() + 0.5 >= minimum,
        "the picker laid out is {} wide, under the {minimum} point target",
        bounds.width()
    );
    assert!(
        (bounds.width() - g.rect.width()).abs() < 0.5,
        "the picker a reader meets is the one laid out"
    );
}

/// A choice the strip's own overflow could not hold stands nowhere: its node says its words, and
/// no zero-width box reads as a target the row gave no room — a page behind it would be pressed
/// by a press on nothing.
#[test]
fn a_choice_waiting_in_the_strips_menu_carries_no_bounds() {
    let theme = Theme::dark();
    let mut g = ToggleGroup::new(
        vec![
            Segment::new("Volume"),
            Segment::new("Length"),
            Segment::new("Weight"),
            Segment::new("Temperature"),
            Segment::new("Currency"),
        ],
        0,
    )
    .with_style(SegmentedStyle::Tabs);
    let mut taffy = TaffyTree::<()>::new();
    let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = g.build_layout(&mut taffy, &theme, &mut node_map);
    let root = taffy.parent_node(
        Style {
            size: Size::from_lengths(200.0, 48.0),
            ..Style::default()
        },
        &[node],
    );
    let mut tr = TextRenderer::new();
    taffy
        .compute_layout_with_measure(
            root,
            Size {
                width: taffy::AvailableSpace::Definite(200.0),
                height: taffy::AvailableSpace::Definite(48.0),
            },
            |known, available, id, _, _| {
                node_map.get(&id).map_or(
                    taffy::Size::ZERO,
                    // SAFETY: the tree owns each widget once, and the map is alive for the pass.
                    |ptr| unsafe { (**ptr).measure(known, available, &mut tr) },
                )
            },
        )
        .unwrap();
    g.apply_layout(&taffy, node, Point::ZERO);
    let shown = g.accessibility().expect("the strip is a control").children;
    assert!(
        shown.len() == g.segments.len(),
        "every choice is named, held or not"
    );
    assert!(
        shown.iter().any(|choice| choice.bounds.is_none()),
        "a choice the strip could not hold carries no place to press"
    );
    for choice in shown.iter().filter(|choice| choice.bounds.is_some()) {
        let bounds = choice.bounds.expect("a shown choice has bounds").to_rect();
        assert!(
            bounds.width() > 0.5 && bounds.height() > 0.5,
            "a shown choice stands where a press reaches it: {bounds:?}"
        );
    }
}

/// A folded strip's press reaches its action on a row a person can choose, and nothing on an
/// off row, beside the rows or on the picker.
#[test]
fn a_folded_strips_press_reaches_only_a_row_that_can_be_chosen() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut g = group_at(
        vec![
            Segment::new("Day"),
            Segment::new("Week").with_enabled(false),
            Segment::new("Month"),
        ],
        0,
        Rect::new(0.0, 0.0, 120.0, 32.0),
    )
    .on_action(
        tilo_ui_controls::widget::test_value_action_binding::<usize>(
            crate::tilo_actions::ParamType::Integer,
        ),
    );
    g.folded = true;
    g.viewport = Some(Rect::new(0.0, 0.0, 800.0, 600.0));
    let reached = |g: &ToggleGroup, point: Point| {
        tilo_ui_base::widget::controls::bound_actions_at(g, point)
            .map(|actions| actions.into_iter().map(|a| a.action).collect::<Vec<_>>())
    };
    let picker = g.rect.center();
    assert_eq!(reached(&g, picker), Some(vec![]));

    g.open_fold_menu();
    g.menu
        .layout_within(&mut TextRenderer::new(), &Theme::dark());
    let rows: Vec<Rect> = (0..3)
        .map(|row| g.menu.item_rect(row).expect("the row is drawn"))
        .collect();
    let set = Some(vec!["set".to_owned()]);
    assert_eq!(reached(&g, rows[0].center()), set);
    assert_eq!(reached(&g, rows[1].center()), Some(vec![]));
    assert_eq!(reached(&g, rows[2].center()), set);
    assert_eq!(
        reached(&g, Point::new(rows[0].x1 + 300.0, rows[0].center().y)),
        None
    );

    g.menu.close();
    for row in rows {
        assert_eq!(reached(&g, row.center()), None);
    }
}

/// A press on a segment of the strip reaches that segment's choice and none of the others'; an
/// off segment runs nothing.
#[test]
fn a_segments_press_reaches_only_its_own_choice() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let press = |action: &'static str| {
        use crate::tilo_actions::{ActionBinding, ActionSpec, OperationKind, ResourceSpec};
        let spec = ResourceSpec::new("test:strip", "test.strip", "Strip").with_action(
            ActionSpec::operation(action, action, OperationKind::Effect, "test.strip", &action)
                .expect("a test action"),
        );
        let binding = ActionBinding::unit_for(&spec, action).expect("the strip publishes it");
        Press::of(tilo_ui_base::component::Event::Action(
            tilo_ui_controls::Bind::bound(binding),
        ))
    };
    let mut g = group_at(
        vec![
            Segment::new("Day"),
            Segment::new("Week"),
            Segment::new("Month").with_enabled(false),
        ],
        0,
        Rect::new(0.0, 0.0, 300.0, 32.0),
    );
    g.set_presses(vec![press("day"), press("week"), press("month")]);
    let reached = |g: &ToggleGroup, point: Point| {
        tilo_ui_base::widget::controls::bound_actions_at(g, point)
            .map(|actions| actions.into_iter().map(|a| a.action).collect::<Vec<_>>())
    };
    let centre = |segment: usize| g.segment_rects[segment].center();
    assert_eq!(reached(&g, centre(0)), Some(vec!["day".to_owned()]));
    assert_eq!(reached(&g, centre(1)), Some(vec!["week".to_owned()]));
    assert_eq!(reached(&g, centre(2)), Some(vec![]));
    assert_eq!(reached(&g, Point::new(150.0, 300.0)), None);

    // Enter on the strip chooses the segment chosen now again: it runs that choice, and no other
    // segment's.
    Widget::set_focus(&mut g, true);
    assert_eq!(
        tilo_ui_base::widget::controls::focused_action_addresses(
            &g,
            tilo_ui_base::widget::controls::ActivationKey::Enter
        )
        .into_iter()
        .map(|address| address.action)
        .collect::<Vec<_>>(),
        ["day"]
    );
}
