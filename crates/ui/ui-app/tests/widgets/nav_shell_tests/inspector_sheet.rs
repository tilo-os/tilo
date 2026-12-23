use super::*;
use tilo_ui_app::widget::SheetDetent;

const W: u32 = 420;
const H: u32 = 800;

#[test]
fn back_to_the_channel_list_removes_the_channels_inspector_button() {
    let shell = NavShell::new()
        .mode(NavMode::Push)
        .sidebar(TestLeaf::fill("channels").boxed().0)
        .content(TestLeaf::fill("channel").boxed().0)
        .inspector(TestLeaf::fill("members").boxed().0)
        .inspector_collapse(InspectorCollapse::Drawer);
    let mut h = harness(shell, 320, 568, Theme::dark());
    settle(&mut h, 320, 568);
    for _ in 0..2 {
        h.root_mut::<NavShell>().show(NavPane::Content);
        settle(&mut h, 320, 568);
        assert!(geometry(&h).inspector_toggle.width() > 0.0);
        assert!(h.root_mut::<NavShell>().back());
        settle(&mut h, 320, 568);
        assert_eq!(h.root::<NavShell>().front_pane(), NavPane::Sidebar);
        assert_eq!(geometry(&h).inspector_toggle, Rect::ZERO);
    }
}

/// A narrow window with its inspector open as a sheet, settled at half
/// height; and the content's input counter.
fn sheet_open() -> (Driver, tilo_ui_app::testing::Seen) {
    let (content, events) = TestLeaf::fill("content").boxed();
    let shell = NavShell::new()
        .content(content)
        .inspector(TestLeaf::fill("inspector").boxed().0);
    let mut h = harness(shell, W, H, Theme::dark());
    settle(&mut h, W, H);
    h.root_mut::<NavShell>().open_inspector();
    settle(&mut h, W, H);
    (h, events)
}

fn detent(h: &Driver) -> Option<SheetDetent> {
    h.root::<NavShell>().inspector_detent()
}

fn grip(h: &Driver) -> Point {
    let panel = geometry(h).inspector_column;
    Point::new(panel.center().x, panel.y0 + 4.0)
}

/// Drag the grip to `y` at a hand's pace, many reports on the way, and let
/// go: it settles where it was put, not where a throw would carry it.
fn drag_grip_to(h: &mut Driver, y: f64) {
    let from = grip(h);
    let moved = |h: &mut Driver, y: f64| {
        h.dispatch_to_root(&tilo_ui_base::synthetic_input::cursor_moved(from.x, y));
        h.relayout_at((W, H)).expect("layout");
    };
    moved(h, from.y);
    h.dispatch_to_root(&tilo_ui_base::synthetic_input::mouse_press());
    let steps = 80;
    for step in 1..=steps {
        let t = f64::from(step) / f64::from(steps);
        moved(h, from.y + (y - from.y) * t);
    }
    h.dispatch_to_root(&tilo_ui_base::synthetic_input::mouse_release());
    settle(h, W, H);
}

fn top_at(h: &Driver, detent: SheetDetent) -> f64 {
    let frame = geometry(h).sheet;
    let [peek, half, full] = [SheetDetent::Peek, SheetDetent::Half, SheetDetent::Full].map(|d| {
        let mut sheet = tilo_ui_app::widget::BottomSheet::new();
        sheet.snap_to(d);
        sheet.geometry(frame, 1.0, true).panel.y0
    });
    match detent {
        SheetDetent::Peek => peek,
        SheetDetent::Half => half,
        SheetDetent::Full => full,
    }
}

#[test]
fn a_collection_keeps_the_selection_beside_it_when_navigation_needs_a_drawer() {
    for kind in [ContentKind::List, ContentKind::Grid] {
        let shell = NavShell::new()
            .content_kind(kind)
            .sidebar_collapse(SidebarCollapse::Drawer)
            .sidebar(TestLeaf::fill("places").boxed().0)
            .content(TestLeaf::fill("files").boxed().0)
            .inspector(TestLeaf::fill("preview").boxed().0);
        let mut h = harness(shell, 1280, 800, Theme::light());
        settle(&mut h, 1280, 800);
        let places = child_rect(&h, "places").expect("locations");
        assert!(places.width() > 0.0);
        settle(&mut h, 960, 800);
        let g = geometry(&h);
        assert_eq!(g.sidebar, SidebarPlacement::Drawer);
        assert_eq!(g.inspector, InspectorPlacement::Docked);
        let files = child_rect(&h, "files").expect("file list");
        let preview = child_rect(&h, "preview").expect("the selected item");
        assert!(files.width() > 400.0 && files.x1 <= preview.x0 && preview.width() > 0.0);
        let toggle = g.toggle.center();
        h.click_at(toggle.x, toggle.y);
        settle(&mut h, 960, 800);
        assert_eq!(geometry(&h).test_open_drawer(), Some(Column::Sidebar));
        assert_eq!(child_rect(&h, "files"), Some(files));
        assert_eq!(child_rect(&h, "preview"), Some(preview));
        h.click_at(600.0, 300.0);
        settle(&mut h, 960, 800);
        assert_eq!(geometry(&h).test_open_drawer(), None);

        h.root_mut::<NavShell>().close_inspector();
        settle(&mut h, 960, 800);
        assert_eq!(child_rect(&h, "files").unwrap().width(), 960.0);
        settle(&mut h, 390, 800);
        assert_eq!(geometry(&h).inspector, InspectorPlacement::Sheet);
        settle(&mut h, 1280, 800);
        assert_eq!(child_rect(&h, "places"), Some(places));
        assert!(!h.root::<NavShell>().is_inspector_open());
    }
}

tilo_test_env::scenario! {
    fn a_narrow_inspector_is_a_sheet_that_steps_between_its_detents;

    // A surface drawn on works as narrow as a grid of tiles: at 640 wide its
    // inspector docks beside it and the surface stays in view, where a
    // document's needs the reading column and rises as a sheet.
    phase a_canvas_keeps_its_inspector_beside_it_where_a_document_takes_a_sheet;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        for (kind, placement) in [
            (ContentKind::Canvas, InspectorPlacement::Docked),
            (ContentKind::Document, InspectorPlacement::Sheet),
        ] {
            let shell = NavShell::new()
                .content_kind(kind)
                .content(TestLeaf::fill("content").boxed().0)
                .inspector(TestLeaf::fill("inspector").boxed().0);
            let mut h = harness(shell, 640, 480, Theme::dark());
            settle(&mut h, 640, 480);
            h.root_mut::<NavShell>().open_inspector();
            settle(&mut h, 640, 480);
            assert_eq!(geometry(&h).inspector, placement, "{kind:?} at 640x480");
            if kind == ContentKind::Canvas {
                let g = geometry(&h);
                let content = child_rect(&h, "content").expect("the content stands");
                assert!(
                    content.width() > 0.0 && content.x1 <= g.inspector_column.x0 + 0.5,
                    "the surface stands beside the inspector: {content:?} {:?}",
                    g.inspector_column
                );
            }
        }
    }


    phase a_narrow_inspector_is_a_sheet_at_half_height_with_the_content_live_above_it;
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let (mut h, events) = sheet_open();
        let g = geometry(&h);
        assert_eq!(g.inspector, InspectorPlacement::Sheet);
        assert_eq!(detent(&h), Some(SheetDetent::Half));
        let panel = g.inspector_column;
        assert!(
            (panel.x0, panel.x1, panel.y1) == (0.0, f64::from(W), f64::from(H)),
            "the sheet spans the window's foot: {panel:?}"
        );
        assert!(
            (panel.height() - f64::from(H) / 2.0).abs() < f64::from(H) / 8.0,
            "about half the window: {panel:?}"
        );
        let content = child_rect(&h, "content").expect("the content stands");
        assert!(
            content.y1 <= panel.y0 + 0.5,
            "the content keeps the foot under the sheet clear: {content:?} {panel:?}"
        );
        let before = events.events();
        h.click_at(f64::from(W) / 2.0, panel.y0 / 2.0);
        settle(&mut h, W, H);
        assert!(
            events.events() > before,
            "a press above the sheet is the content's"
        );
        assert!(
            h.root::<NavShell>().is_inspector_open(),
            "and it puts nothing away"
        );
    }
}

#[test]
fn a_window_opens_with_the_inspector_its_view_asks_for() {
    use tilo_ui_base::component::Described as _;
    // A view that asks for its inspector as the window is made is shown it at rest: the sheet
    // rises with the window, it does not slide in over a window already shown.
    let shell = NavShell::from_props(
        "window",
        NavShellProps {
            content_kind: ContentKind::Page,
            content: Some(TestLeaf::fill("content").boxed().0),
            inspector: Some(TestLeaf::fill("inspector").boxed().0),
            inspector_open: Some(true),
            ..NavShellProps::default()
        },
    );
    let mut h = harness(shell, W, H, Theme::dark());
    assert!(
        h.root::<NavShell>().is_inspector_open(),
        "the inspector is open before a frame of motion is drawn"
    );
    h.relayout_at((W, H)).expect("layout");
    let panel = geometry(&h).inspector_column;
    assert!(
        panel.height() > 0.0,
        "the sheet stands in the first frame: {panel:?}"
    );
    let reveal = h.root::<NavShell>().inspector_frame().reveal;
    assert!(reveal > 0.999, "nothing is left to slide in: {reveal}");
}

#[test]
fn dragging_the_grip_moves_the_sheet_between_its_detents() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut h, _) = sheet_open();
    for (to, expected) in [
        (SheetDetent::Peek, SheetDetent::Peek),
        (SheetDetent::Half, SheetDetent::Half),
        (SheetDetent::Full, SheetDetent::Full),
        (SheetDetent::Half, SheetDetent::Half),
        (SheetDetent::Peek, SheetDetent::Peek),
    ] {
        let y = top_at(&h, to) + 4.0;
        drag_grip_to(&mut h, y);
        assert_eq!(detent(&h), Some(expected), "dragged to {to:?}");
        let top = geometry(&h).inspector_column.y0;
        assert!(
            (top - top_at(&h, expected)).abs() < 0.5,
            "the sheet rests at {expected:?}: {top}"
        );
    }
    let from = grip(&h);
    let to = top_at(&h, SheetDetent::Half) + 4.0;
    h.touch(7, winit::event::TouchPhase::Started, from.x, from.y);
    for step in 1..=80 {
        let y = from.y + (to - from.y) * f64::from(step) / 80.0;
        h.touch(7, winit::event::TouchPhase::Moved, from.x, y);
        h.relayout_at((W, H)).expect("layout");
    }
    h.touch(7, winit::event::TouchPhase::Ended, from.x, to);
    settle(&mut h, W, H);
    assert_eq!(
        detent(&h),
        Some(SheetDetent::Half),
        "a finger drags the grip"
    );
}

fn grip_node(h: &Driver) -> (accesskit::NodeId, accesskit::Node) {
    h.a11y_nodes()
        .into_iter()
        .find(|(_, node)| node.role() == accesskit::Role::Slider)
        .expect("the sheet's grip is a slider")
}

#[test]
fn the_keyboard_steps_the_sheet_between_its_detents() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut h, _) = sheet_open();
    let (grip, _) = grip_node(&h);
    h.perform_a11y_action(grip, &tilo_ui_base::a11y::Action::Focus)
        .expect("the grip takes the keyboard");
    for (key, expected) in [
        ("ArrowDown", SheetDetent::Peek),
        ("ArrowUp", SheetDetent::Half),
        ("ArrowUp", SheetDetent::Full),
        ("ArrowDown", SheetDetent::Half),
        ("ArrowDown", SheetDetent::Peek),
    ] {
        h.key(key);
        settle(&mut h, W, H);
        assert_eq!(detent(&h), Some(expected), "after {key}");
    }
}

#[test]
fn the_sheet_is_a_named_region_whose_grip_steps_its_detent() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut h, _) = sheet_open();
    let region = h
        .a11y_nodes()
        .into_iter()
        .find(|(_, node)| node.label() == Some("Inspector"))
        .expect("the sheet is a region named for the inspector");
    let (grip, node) = grip_node(&h);
    assert!(
        region.1.children().contains(&grip),
        "the grip stands in the region"
    );
    assert_eq!(node.value(), Some("Half height"));
    assert!(node.supports_action(accesskit::Action::Increment));
    assert!(node.supports_action(accesskit::Action::Decrement));
    h.perform_a11y_action(grip, &tilo_ui_base::a11y::Action::Increment)
        .expect("the grip steps up");
    settle(&mut h, W, H);
    assert_eq!(detent(&h), Some(SheetDetent::Full));
    assert_eq!(grip_node(&h).1.value(), Some("Full height"));
    let (grip, _) = grip_node(&h);
    h.perform_a11y_action(grip, &tilo_ui_base::a11y::Action::Decrement)
        .expect("the grip steps down");
    settle(&mut h, W, H);
    assert_eq!(detent(&h), Some(SheetDetent::Half));
}

#[derive(Clone, Copy, Debug)]
enum BackInput {
    Bar,
    Escape,
    Gesture,
}

fn go_back(h: &mut Driver, input: BackInput) {
    match input {
        BackInput::Bar => {
            let event = tilo_ui_app::window_toolbar::ToolbarEvent::Action {
                id: WINDOW_BACK.into(),
            };
            assert!(h.root_mut::<NavShell>().window_toolbar_event(&event));
        }
        BackInput::Escape => h.key("Escape"),
        BackInput::Gesture => assert!(
            h.nav_gesture(tilo_ui_base::gesture::NavDirection::Back),
            "the sheet takes the back gesture"
        ),
    }
    settle(h, W, H);
}

#[test]
fn back_lowers_or_puts_the_sheet_away_before_it_goes_anywhere() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for input in [BackInput::Bar, BackInput::Escape, BackInput::Gesture] {
        for (from, after) in [
            (SheetDetent::Full, Some(SheetDetent::Half)),
            (SheetDetent::Half, None),
            (SheetDetent::Peek, None),
        ] {
            let shell = NavShell::new()
                .sidebar(TestLeaf::fill("sidebar").boxed().0)
                .content(TestLeaf::fill("content").boxed().0)
                .inspector(TestLeaf::fill("inspector").boxed().0)
                .with_window_toolbar();
            let mut h = harness(shell, W, H, Theme::dark());
            settle(&mut h, W, H);
            h.root_mut::<NavShell>().show(NavPane::Content);
            settle(&mut h, W, H);
            h.root_mut::<NavShell>().open_inspector();
            h.root_mut::<NavShell>().set_inspector_detent(from);
            settle(&mut h, W, H);
            assert_eq!(detent(&h), Some(from));
            assert!(
                h.root::<NavShell>()
                    .window_toolbar()
                    .leading
                    .iter()
                    .any(|action| action.id == WINDOW_BACK),
                "the bar offers Back while the sheet shows"
            );
            go_back(&mut h, input);
            let shell = h.root::<NavShell>();
            let shown = shell.is_inspector_open().then(|| detent(&h)).flatten();
            assert_eq!(shown, after, "{input:?} from {from:?}");
            assert_eq!(
                h.root::<NavShell>().front_pane(),
                NavPane::Content,
                "{input:?} from {from:?} takes the sheet's step, not a screen's"
            );
        }
    }
}

/// The sheet's face is a level of its own, and its top edge parts it from the content above it,
/// in the light theme and the dark.
#[test]
fn the_sheet_stands_off_the_content_above_it_in_both_themes() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for theme in [Theme::light(), Theme::dark()] {
        let shell = NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .inspector(TestLeaf::fill("inspector").boxed().0);
        let mut h = harness(shell, W, H, theme.clone());
        settle(&mut h, W, H);
        h.root_mut::<NavShell>().open_inspector();
        settle(&mut h, W, H);
        let mut canvas = tilo_ui_render::cpu_raster::CpuCanvas::new();
        canvas
            .rasterize(&tilo_ui_render::retained_raster::FrameContent {
                scene: h.scene(),
                width: W,
                height: H,
                base_color: theme.tokens.colors.surfaces.content,
                damage_regions: &[],
                scroll_copies: &[],
                full_redraw: true,
                backdrop: &tilo_ui_base::part_paint::backdrop::BackdropFrame::default(),
            })
            .expect("the frame rasterizes");
        let px = canvas.pixels();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "in the frame"
        )]
        let at = |x: f64, y: f64| -> i32 {
            let i = ((y as usize) * W as usize + x as usize) * 4;
            (0..3).map(|c| i32::from(px[i + c])).sum()
        };
        let top = geometry(&h).inspector_column.y0.round();
        let x = f64::from(W) / 4.0;
        let (window, face) = (at(x, top - 120.0), at(x, top + 12.0));
        assert_ne!(
            face, window,
            "{}: the sheet's face is its own level",
            theme.name
        );
        assert!(
            (-3..4).any(|d| {
                let p = at(x, top + f64::from(d));
                (p - face).abs() > 3 && (p - window).abs() > 3
            }),
            "{}: the sheet's top edge parts it from the content",
            theme.name
        );
    }
}

/// The window's own inspector toggle, named by the toolkit's words, opens the inspector the
/// window has: a sheet where the window cannot dock it, the docked panel where it can. A person
/// choosing an entry presses it rather than the details opening by themselves.
#[test]
fn the_shared_inspector_toggle_opens_a_sheet_when_narrow_and_the_panel_when_wide() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let name = tilo_ui_base::i18n::widget_text("window-toolbar-show-inspector");
    for (w, h, docked) in [(W, H, false), (1024, 700, true)] {
        let (content, _) = TestLeaf::fill("content").boxed();
        let (inspector, _) = TestLeaf::fill("inspector").boxed();
        let shell = NavShell::new().content(content).inspector(inspector);
        let mut harness = harness(shell, w, h, Theme::light());
        settle(&mut harness, w, h);
        if docked {
            // A docked inspector opens with the window; the toggle stands for the person who put
            // it away.
            harness.root_mut::<NavShell>().close_inspector();
            settle(&mut harness, w, h);
        }
        let id = harness
            .a11y_node_named(&name)
            .unwrap_or_else(|| panic!("the window offers {name:?}"));
        let bounds = harness
            .a11y_nodes()
            .into_iter()
            .find(|(node, _)| *node == id)
            .and_then(|(_, node)| node.bounds())
            .expect("the toggle is drawn");
        harness.click_at(bounds.x0.midpoint(bounds.x1), bounds.y0.midpoint(bounds.y1));
        settle(&mut harness, w, h);
        assert!(
            harness.root::<NavShell>().is_inspector_open(),
            "pressing {name:?} opens the inspector"
        );
        let placed = geometry(&harness).inspector;
        assert_eq!(
            placed,
            if docked {
                InspectorPlacement::Docked
            } else {
                InspectorPlacement::Sheet
            },
            "the inspector stands where the window has room for it"
        );
        if !docked {
            assert!(
                geometry(&harness).inspector_column.height() > 0.0,
                "the sheet stands on the window"
            );
        }
    }
}

#[test]
fn an_inspector_requested_before_its_body_arrives_can_reopen() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for (w, h) in [(W, H), (1024, 700)] {
        let (content, _) = TestLeaf::fill("content").boxed();
        let mut driver = harness(NavShell::new().content(content), w, h, Theme::dark());
        settle(&mut driver, w, h);
        for _ in 0..2 {
            let mut shell = driver.root_mut::<NavShell>();
            shell.show_inspector_from_view(Some(true));
            shell.set_inspector(Some(TestLeaf::fill("library").boxed().0));
            drop(shell);
            settle(&mut driver, w, h);
            assert!(driver.root::<NavShell>().is_inspector_open());
            assert!(geometry(&driver).inspector_column.width() > 0.0);
            let mut shell = driver.root_mut::<NavShell>();
            shell.show_inspector_from_view(Some(false));
            shell.set_inspector(None);
            drop(shell);
            settle(&mut driver, w, h);
            assert!(!driver.root::<NavShell>().is_inspector_open());
        }
    }
}
