//! The shell's own buttons on a touchscreen: as large as an app's buttons are there.

use super::*;
use tilo_ui_app::headless::InspectionNode;
use tilo_ui_app::widget::Button;
use tilo_ui_base::a11y::{AccessNode, Role};
use tilo_ui_base::interaction::InteractionEnvironment;

fn actions() -> Vec<Element> {
    (0..10)
        .map(|i| {
            Box::new(Button::icon_only(
                &format!("act-{i}"),
                tilo_ui_base::icons::Icon::Star,
                "Act",
            )) as Element
        })
        .collect()
}

fn shell() -> NavShell {
    NavShell::new()
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .content(TestLeaf::fill("content").boxed().0)
        .sidebar_header("Notes", Vec::new())
        .content_header("Q3 plan", actions())
}

fn rect_of(node: &InspectionNode, id: &str) -> Option<Rect> {
    if node.test_id.as_deref() == Some(id) && node.rect[2] > 0.0 && node.rect[3] > 0.0 {
        let [x, y, w, h] = node.rect;
        return Some(Rect::new(x, y, x + w, y + h));
    }
    node.children.iter().find_map(|child| rect_of(child, id))
}

#[test]
fn growing_counts_leave_phone_commands_in_place_and_remain_accessible() {
    for width in [320, 390, 450] {
        let shelf = NavShell::new()
            .sidebar(TestLeaf::fill("drawer").boxed().0)
            .content(TestLeaf::fill("shelf").boxed().0)
            .content_header("All books", actions())
            .content_kind(ContentKind::Grid)
            .sidebar_collapse(SidebarCollapse::Drawer);
        let mut h = harness(shelf, width, 800, Theme::light());
        h.set_interaction_environment(InteractionEnvironment::TOUCH);
        h.present_in_window_bar();
        h.resize((width, 800)).expect("phone window");
        settle(&mut h, width, 800);
        let commands = |h: &Driver| {
            let tree = h.inspection();
            (0..10)
                .map(|i| rect_of(&tree.root, &format!("act-{i}")))
                .collect::<Vec<_>>()
        };
        let before = commands(&h);
        assert!(before[0].is_some(), "first action at {width}");
        h.root_mut::<NavShell>().set_content_count(Some(10_000));
        settle(&mut h, width, 800);
        assert_eq!(commands(&h), before, "commands at {width}");
        let heading = h
            .root::<NavShell>()
            .test_part(Part::Title(Column::Content))
            .and_then(Widget::accessibility)
            .expect("content heading");
        assert_eq!(heading.name.as_deref(), Some("All books"));
        assert_eq!(heading.value.as_deref(), Some("10000"));
    }
}

tilo_test_env::scenario! {
    fn on_touch_the_shell_keeps_bar_heights_and_keeps_drawer_access;



    // Actions an app hands the shell after the window told it a finger reaches it (the header
    // of a page a press opened) draw at a finger's target, as the first ones did: the face it
    // draws is the square it is pressed in.
    phase a_touchscreen_sizes_the_shells_controls_and_names_their_commands;
    {
        let theme = Theme::light();
        let side = f64::from(
            theme
                .clone()
                .for_pointer(InteractionEnvironment::TOUCH)
                .tokens
                .metrics
                .min_pointer_target,
        );
        let mut harness = harness(shell(), 1024, 768, theme.clone());
        harness.set_interaction_environment(InteractionEnvironment::TOUCH);
        settle(&mut harness, 1024, 768);
        let discard = Box::new(Button::icon_only(
            "discard",
            tilo_ui_base::icons::Icon::Trash,
            "Discard",
        )) as Element;
        harness
            .root_mut::<NavShell>()
            .set_content_header("New message", vec![discard]);
        settle(&mut harness, 1024, 768);
        let rect = rect_of(&harness.inspection().root, "discard").expect("the new action shows");
        assert!(
            (rect.width() - side).abs() < 0.5 && (rect.height() - side).abs() < 0.5,
            "the new action draws {side}×{side}: {rect:?}"
        );
        harness.root_mut::<NavShell>().set_overview(Some(TestLeaf::fill("overview").boxed().0));
        harness.root_mut::<NavShell>().set_overview_header("Inbox", actions());
        settle(&mut harness, 1024, 768);
        let window = |h: &Driver| h.root::<NavShell>().accessibility().expect("window").children;
        let name = |node: &AccessNode| node.role == Role::MenuItem;
        let square = rect_of(&harness.inspection().root, "nav-shell-more-overview").expect("the More");
        assert!(square.width() >= 48.0, "the More draws a finger's square: {square:?}");
        assert!(window(&harness).into_iter().any(|node| name(&node)), "the row names its commands");
        harness.click_at(square.x1 - 1.0, square.center().y);
        let header = at(harness.root::<NavShell>().test_headers(), Column::Overview);
        assert!(!header.more.menu_labels().is_empty(), "a press in the square opens it");
        harness.root_mut::<NavShell>().set_overview(None);
        settle(&mut harness, 1024, 768);
        assert!(window(&harness).into_iter().all(|node| !name(&node)));
    }

    // Back leaves the document. The drawer still opens its navigation.
    phase a_pushed_phone_screen_keeps_back_and_drawer_separate;
    {
        let theme = Theme::light();
        let gutter = tilo_ui_base::chrome::column_gutter(&theme);
        let page = || {
            let can = SharedRc::new(Cell::new(false));
            let read = SharedRc::clone(&can);
            let write = SharedRc::clone(&can);
            let shell = NavShell::new()
                .content_kind(ContentKind::Document)
                .sidebar(TestLeaf::fill("sidebar").boxed().0)
                .content(TestLeaf::fill("content").boxed().0)
                .content_header("Call the landlord", Vec::new())
                .on_back(move || read.get(), move || write.set(false));
            (shell, can)
        };
        let (shell, can) = page();
        let mut harness = harness(shell, 390, 844, theme.clone());
        settle(&mut harness, 390, 844);
        let first = harness.inspection();
        let toggle = rect_of(&first.root, "nav-shell-sidebar")
            .expect("the first screen offers the sidebar's toggle");
        assert!(
            toggle.x0 < gutter,
            "the toggle leads the first screen, in the bar's corner: {toggle:?}"
        );
        assert!(
            rect_of(&first.root, "nav-shell-back").is_none(),
            "there is nowhere to go back to"
        );

        can.set(true);
        settle(&mut harness, 390, 844);
        let pushed = harness.inspection();
        let back = rect_of(&pushed.root, "nav-shell-back").expect("the pushed screen's way back");
        assert!(
            (back.x0 - toggle.x0).abs() < 0.5 && (back.y0 - toggle.y0).abs() < 0.5,
            "back takes the leading corner the toggle held on the first screen: {back:?} \
         against {toggle:?}"
        );
        let drawer = rect_of(&pushed.root, "nav-shell-sidebar").expect("the drawer remains accessible");
        assert!(drawer.x0 >= back.x1 && drawer.x1 <= 390.0, "{drawer:?}");
    }

}

#[test]
fn reading_taps_and_holds_reach_the_page_while_the_controls_are_hidden() {
    use tilo_rich_edit::{Reading, ReadingProps};
    use tilo_ui_base::component::{Described, Event, Fired, Intent, Value};
    use tilo_ui_graph::rich::{Block, RichText};

    let events = tilo_ui_base::Intents::<Fired>::default();
    let reader = Reading::from_props(
        "page",
        ReadingProps {
            value: Some(RichText {
                blocks: vec![Block {
                    kind: "paragraph".to_owned(),
                    text: "Lighthouse".to_owned(),
                    ..Block::default()
                }],
                ..RichText::default()
            }),
            paper: Some("#f5ead6".to_owned()),
            immersive: true,
            flush: true,
            selected: Event::View(Intent::new(&events, "page", "selected")),
            boundary: Event::View(Intent::new(&events, "page", "boundary")),
            ..ReadingProps::default()
        },
    );
    let shell = NavShell::new()
        .content_kind(ContentKind::Reading)
        .content_header("Chapter", vec![])
        .content(Box::new(reader));
    let mut h = harness(shell, 390, 600, Theme::light().with_reduce_motion(true));
    settle(&mut h, 390, 600);
    let (page, word) = {
        let shell = h.root::<NavShell>();
        let surface = shell.test_part(Part::Body(Column::Content)).unwrap();
        let text = surface.accessibility().unwrap();
        (
            surface.get_rect(),
            text.children[0].bounds.unwrap().to_rect().center(),
        )
    };
    let centre = page.center();
    assert!(h.root::<NavShell>().next_wake_deadline().is_some());
    h.tap_at(centre.x, centre.y);
    assert!(h.root::<NavShell>().next_wake_deadline().is_none());
    assert!(events.take().is_empty());
    h.tap_at(word.x, word.y);
    let turn = events.take();
    assert_eq!(turn.len(), 1);
    assert_eq!(turn[0].event, "boundary");
    assert_eq!(turn[0].value, Some(Value::Int(-1)));
    assert!(h.root::<NavShell>().next_wake_deadline().is_none());
    h.touch_hold_at(word.x, word.y);
    let selection = events.take();
    assert_eq!(selection.len(), 1);
    assert_eq!(selection[0].event, "selected");
    h.right_click_at(word.x, word.y);
    let secondary = events.take();
    assert_eq!(secondary.len(), 1);
    assert_eq!(secondary[0].event, "selected");
    h.tap_at(centre.x, centre.y);
    assert!(h.root::<NavShell>().next_wake_deadline().is_some());
    assert!(events.take().is_empty());
}

#[test]
fn phone_inbox_keeps_compose_in_reach_on_the_first_line() {
    let shell = NavShell::new()
        .content_kind(ContentKind::List)
        .sidebar_collapse(SidebarCollapse::Drawer)
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .content(TestLeaf::fill("content").boxed().0)
        .content_header(
            "Inbox",
            vec![
                Box::new(
                    Button::new("compose", "New message")
                        .with_icon(Icon::Plus)
                        .role(ButtonRole::Primary)
                        .on_open(|| {}),
                ),
                Box::new(Button::icon_only("find", Icon::Search, "Search")),
                Box::new(Button::icon_only("sort-inbox", Icon::ArrowUpDown, "Sort").on_open(|| {})),
            ],
        );
    let mut h = harness(shell, 320, 568, Theme::dark());
    h.set_interaction_environment(InteractionEnvironment::TOUCH);
    let side = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    h.present_in_window_bar();
    h.resize((320, 568)).expect("phone window");
    settle(&mut h, 320, 568);
    let g = geometry(&h);
    let compose = rect_named(&h, "compose").unwrap_or_else(|| panic!("compose visible: {g:?}"));
    let mut actions: Vec<_> = [
        Part::Action(Column::Content, 0),
        Part::Action(Column::Content, 1),
        Part::Action(Column::Content, 2),
        Part::More(Column::Content),
    ]
    .into_iter()
    .filter_map(|part| h.root::<NavShell>().test_part(part).map(Widget::get_rect))
    .filter(|r| r.width() > 0.0)
    .collect();
    actions.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    assert_eq!(actions.len(), 3, "{actions:?}, {g:?}");
    assert!(actions.contains(&compose));
    let mut end = g.toggle.x1;
    for r in actions {
        assert!(r.width() >= side && r.height() >= side, "{r:?}");
        assert!(r.x0 >= end && r.y1 <= g.window_controls.y1, "{r:?}, {g:?}");
        end = r.x1;
    }
    assert!(end <= g.window_controls.x0);
    h.resize((768, 568)).expect("wide window");
    settle(&mut h, 768, 568);
    assert!(rect_named(&h, "compose").unwrap().width() > side);
}

#[test]
fn phone_calendar_keeps_new_event_beside_the_title_and_moves_sync_to_more() {
    let opened = SharedRc::new(Cell::new(false));
    let record = SharedRc::clone(&opened);
    let shell = NavShell::new()
        .sidebar_collapse(SidebarCollapse::Drawer)
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .content(TestLeaf::fill("content").boxed().0)
        .content_header(
            "Jun 1 – Jun 30",
            vec![
                Box::new(
                    Button::icon_only("new-event", Icon::Plus, "New event")
                        .role(ButtonRole::Primary)
                        .on_open(move || record.set(true)),
                ),
                Box::new(Button::icon_only("help", Icon::Star, "Help").on_open(|| {})),
                Box::new(Button::icon_only("sync", Icon::ArrowUpDown, "Sync").on_open(|| {})),
            ],
        );
    let mut h = harness(shell, 320, 568, Theme::light());
    h.set_interaction_environment(InteractionEnvironment::TOUCH);
    h.present_in_window_bar();
    h.resize((320, 568)).expect("phone window");
    settle(&mut h, 320, 568);
    let event = rect_named(&h, "new-event").expect("new event visible");
    let side = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    let rect = |part| h.root::<NavShell>().test_part(part).unwrap().get_rect();
    let title = rect(Part::Title(Column::Content));
    let more = rect(Part::More(Column::Content));
    assert!(title.width() > 0.0 && title.x1 <= event.x0 && event.x1 <= more.x0);
    assert!(
        event.width() >= side
            && event.height() >= side
            && (event.center().y - title.center().y).abs() < 1.0
    );
    h.tap_at(event.center().x, event.center().y);
    assert!(opened.get());
    h.tap_at(more.center().x, more.center().y);
    settle(&mut h, 320, 568);
    let doc = automerge::AutoCommit::new();
    h.root_mut::<NavShell>().sync(&doc, &automerge::ROOT);
    let labels = at(h.root::<NavShell>().test_headers(), Column::Content)
        .more
        .menu_labels();
    assert!(labels.iter().any(|label| label == "Sync"), "{labels:?}");
    assert!(!labels.iter().any(|label| label == "New event"));
}
