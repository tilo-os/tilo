//! Cards: a selected card's edge, the actions scrolling reaches, a card's
//! parts in their places, and a pressable card's own actions.

use std::cell::*;
use std::collections::*;
use std::path::*;
use std::rc::*;
use std::sync::atomic::*;
use std::sync::*;
use std::time::*;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::headless::*;
use tilo_ui_app::kurbo::*;
use tilo_ui_app::testing::*;
use tilo_ui_app::vello::*;
use tilo_ui_app::widget::*;
use tilo_ui_base::a11y::*;
use tilo_ui_base::component::*;
use tilo_ui_base::i18n::*;
use tilo_ui_base::icons::*;
use tilo_ui_base::interaction::*;
use tilo_ui_base::motion::*;
use tilo_ui_base::offscreen::*;
use tilo_ui_base::paint::*;
use tilo_ui_base::peniko::*;
use tilo_ui_base::presence::*;
use tilo_ui_base::synthetic_input::*;
use tilo_ui_base::text_render::*;
use tilo_ui_base::text_selection::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::*;
use tilo_ui_base::widget::*;
use winit::event::*;
use winit::keyboard::*;

fn rect(node: &InspectionNode) -> Rect {
    let [x, y, w, h] = node.rect;
    Rect::new(x, y, x + w, y + h)
}

fn find<'a>(node: &'a InspectionNode, id: &str) -> &'a InspectionNode {
    find_optional(node, id).unwrap_or_else(|| panic!("missing inspection node {id:?}"))
}

fn find_optional<'a>(node: &'a InspectionNode, id: &str) -> Option<&'a InspectionNode> {
    (node.test_id.as_deref() == Some(id))
        .then_some(node)
        .or_else(|| {
            node.children
                .iter()
                .find_map(|child| find_optional(child, id))
        })
}

fn long_fixture() -> Element {
    Box::new(CardGrid::new(
        (0_usize..3)
            .map(|index| {
                Box::new(
                    Card::new(Box::new(Text::new(
                        &"Manage your documents and shared workspace. "
                            .repeat(index.checked_add(1).unwrap()),
                    )))
                    .with_title("Workspace connections and documents")
                    .with_footer(
                        Actions::new(
                            Button::new(
                                &format!("primary-{index}"),
                                "Refresh all remote connections",
                            )
                            .with_icon(tilo_ui_base::icons::Icon::Search)
                            .role(ButtonRole::Primary),
                        )
                        .secondary(Button::new(&format!("secondary-{index}"), "View details")),
                    ),
                ) as Element
            })
            .collect(),
    ))
}

fn collect_named<'a>(node: &'a InspectionNode, name: &str, out: &mut Vec<&'a InspectionNode>) {
    if node.widget == name {
        out.push(node);
    }
    for child in &node.children {
        collect_named(child, name, out);
    }
}

#[test]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel coordinates inside the rendered frame"
)]
fn a_selected_card_replaces_its_edge_with_one_accent_outline() {
    for theme in [Theme::dark(), Theme::light()] {
        let grid = CardGrid::new(vec![
            Box::new(Card::new(Box::new(Text::new("Chosen"))).selected(true)),
            Box::new(Card::new(Box::new(Text::new("Other")))),
        ]);
        let harness = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(Container::new().with_child(Box::new(grid))),
            (600, 300),
            theme.clone(),
        );
        let inspection = harness.inspection();
        let mut cards = Vec::new();
        collect_named(&inspection.root, "Card", &mut cards);
        assert_eq!(cards.len(), 2);
        let rgba = harness.render_rgba();
        let pixel = |x: f64, y: f64| {
            let (x, y) = (x.floor() as usize, y.floor() as usize);
            let at = (y * 600 + x) * 4;
            [rgba[at], rgba[at + 1], rgba[at + 2]]
        };
        let accent = theme.tokens.colors.intent.accent.to_rgba8();
        let accent = [accent.r, accent.g, accent.b];
        let ground = theme.tokens.colors.surfaces.content.to_rgba8();
        let ground = [ground.r, ground.g, ground.b];
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 12);
        let width = tilo_ui_base::surface::selected_edge_width(&theme);
        let (chosen, other) = (rect(cards[0]), rect(cards[1]));
        let mid = chosen.center().y;
        assert!(
            near(pixel(chosen.x0 + width / 2.0, mid), accent),
            "{}: the edge is in the accent",
            theme.name
        );
        assert!(
            near(pixel(chosen.x0 - 2.0, mid), ground),
            "{}: nothing is drawn outside the card",
            theme.name
        );
        assert!(
            !near(pixel(chosen.x0 + width + 2.0, mid), accent),
            "{}: one outline, not two",
            theme.name
        );
        assert!(
            !near(pixel(other.x0 + width / 2.0, other.center().y), accent),
            "{}: an unselected card keeps its rest edge",
            theme.name
        );
    }
}

#[test]
fn a_card_leads_with_its_icon_and_its_title_and_detail_follow_it() {
    for theme in [Theme::dark(), Theme::light()] {
        let padding = f64::from(theme.tokens.spacing.rhythm.section);
        let gap = f64::from(theme.tokens.spacing.rhythm.related);
        let icon_edge = f64::from(theme.tokens.metrics.icon_md);
        let build = |icon: bool| {
            let card = Card::new(Box::new(Text::new("detail"))).with_title("Report");
            let card = if icon {
                card.with_icon(Icon::FileText)
            } else {
                card
            };
            let harness = Driver::new_with_theme(
                tilo_ui_app::State::new(),
                Box::new(Container::new().with_child(Box::new(card))),
                (400, 300),
                theme.clone(),
            );
            harness.inspection().root
        };
        let parts = |root: &InspectionNode| {
            let mut cards = Vec::new();
            collect_named(root, "Card", &mut cards);
            let mut icons = Vec::new();
            collect_named(root, "IconWidget", &mut icons);
            let mut texts = Vec::new();
            collect_named(root, "Text", &mut texts);
            (
                rect(cards[0]),
                icons.first().copied().map(rect),
                rect(texts[0]),
                rect(texts[1]),
            )
        };

        let (card, icon, title, detail) = parts(&build(true));
        let icon = icon.expect("the icon leads the card");
        assert!(
            (icon.x0 - (card.x0 + padding)).abs() < 0.5,
            "{}: the icon starts at the card's padding: {icon:?} in {card:?}",
            theme.name
        );
        assert!(
            (icon.width() - icon_edge).abs() < 0.5,
            "{}: the icon takes its own edge: {icon:?}",
            theme.name
        );
        assert!(
            (title.x0 - (icon.x1 + gap)).abs() < 0.5,
            "{}: the title follows the icon and its gap: {title:?} after {icon:?}",
            theme.name
        );
        assert!(
            (detail.x0 - title.x0).abs() < 0.5,
            "{}: the detail stands on the title's edge: {detail:?} {title:?}",
            theme.name
        );
        assert!(
            (icon.center().y - title.center().y).abs() <= 1.0,
            "{}: the icon sits on the title's line: {icon:?} {title:?}",
            theme.name
        );
        assert!(
            title.y1 <= detail.y0 + 0.5,
            "{}: the title stands above the detail: {title:?} {detail:?}",
            theme.name
        );

        let (card, icon, title, detail) = parts(&build(false));
        assert!(icon.is_none(), "{}: no icon means no glyph", theme.name);
        assert!(
            (title.x0 - (card.x0 + padding)).abs() < 0.5,
            "{}: an iconless title keeps the card's padding: {title:?} in {card:?}",
            theme.name
        );
        assert!(
            (detail.x0 - (card.x0 + padding)).abs() < 0.5,
            "{}: an iconless detail keeps the card's padding: {detail:?} in {card:?}",
            theme.name
        );
        assert!(
            (detail.width() - (card.width() - 2.0 * padding)).abs() < 0.5,
            "{}: an iconless body keeps the full inner width: {detail:?} in {card:?}",
            theme.name
        );
    }
}

#[test]
fn a_card_with_long_names_fills_a_narrow_line_and_the_names_elide() {
    let name = "Release planning for the next quarter and everything after it";
    let card = Card::new(Box::new(
        Column::new().with_no_padding().push(Box::new(
            Row::new()
                .push(Box::new(
                    Container::new()
                        .with_width(120.0)
                        .with_child(Box::new(Text::new("Notes"))),
                ))
                .push(Box::new(
                    Column::new()
                        .with_no_padding()
                        .with_gap(4.0)
                        .push(Box::new(
                            Text::new(name)
                                .with_role(TextRole::Label)
                                .with_lines(Some(1))
                                .with_truncate(true),
                        ))
                        .push(Box::new(
                            Text::new("Notes")
                                .with_role(TextRole::Caption)
                                .with_lines(Some(1))
                                .with_truncate(true),
                        )),
                )),
        )),
    ));
    // The card a row holds gives way to the row's room down to the least it asks for, as the
    // shell's switcher gives its cards: the line is 240 wide and the face keeps its 120.
    let line = Row::new().push(Box::new(
        Container::new()
            .with_no_padding()
            .with_min_width(120.0)
            .with_child(Box::new(card)),
    ));
    let harness = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(
            Container::new()
                .with_no_padding()
                .with_width(240.0)
                .with_child(Box::new(line)),
        ),
        (240, 300),
        Theme::dark(),
    );
    let root = harness.inspection().root;
    let mut cards = Vec::new();
    collect_named(&root, "Card", &mut cards);
    let card = rect(cards[0]);
    let mut rows = Vec::new();
    collect_named(&root, "Row", &mut rows);
    fn holds_a_card(node: &InspectionNode) -> bool {
        node.widget == "Card" || node.children.iter().any(holds_a_card)
    }
    let slot = rows[0]
        .children
        .iter()
        .find(|child| holds_a_card(child))
        .expect("the line holds the card");
    let slot = rect(slot);
    assert!(
        (card.width() - slot.width()).abs() < 0.5,
        "the card fills the line: {card:?} in {slot:?}"
    );
    let mut texts = Vec::new();
    collect_named(&root, "Text", &mut texts);
    let title = rect(texts[0]);
    assert!(
        title.width() < card.width() - 120.0,
        "the long name elides inside the line rather than widening it: {title:?} in {card:?}"
    );
    assert!(
        title.x1 <= card.x1 + 0.5,
        "the name ends inside the card: {title:?} in {card:?}"
    );
}

#[test]
fn scrolling_reaches_the_last_scaled_action() {
    let root = Scrollable::new_vertical().with_child(long_fixture());
    let mut harness = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(root),
        (240, 400),
        Theme::dark().with_text_scale(2.0),
    );
    let before = harness.inspection();
    assert!(rect(&before.root.children[0]).height() > 400.0);
    harness.click_at(5.0, 5.0);
    harness.scroll(0.0, -1000.0);
    let after = harness.inspection();
    let last = after.root.children[0].children.last().unwrap();
    let action = last.children[2].children.last().unwrap();
    assert!(
        rect(action).y0 >= 0.0 && rect(action).y1 <= 400.0,
        "last action {:?}",
        rect(action)
    );
}

tilo_test_env::scenario! {
    /// Card titles, faces, actions and presses.
    /// Each phase was a test of its own and builds its own fixture.
    fn a_cards_title_face_and_actions_stand_where_they_should;

    phase actions_trail_and_keep_manual_order;
    {
        let root = Column::new()
            .with_no_padding()
            .with_intrinsic_height()
            .push(Box::new(Actions::new(Button::new("save", "Save changes"))));
        let harness = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(root),
            (600, 300),
            Theme::dark(),
        );
        let snapshot = harness.inspection();
        let action = &snapshot.root.children[0].children[0];
        assert!((rect(action).x1 - 600.0).abs() < 1.0);

        let actions = Actions::new(Button::new("primary", "Primary"))
            .secondary(Button::new("secondary", "Secondary"));
        let harness = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(actions),
            (600, 80),
            Theme::dark().with_text_scale(2.0),
        );
        let snapshot = harness.inspection();
        assert_eq!(
            snapshot.root.children[0].test_id.as_deref(),
            Some("secondary")
        );
        assert_eq!(
            snapshot.root.children[1].test_id.as_deref(),
            Some("primary")
        );
    }

    phase a_card_headed_by_a_section_header_shows_its_title_above_the_body;
    {
        let harness = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(
                Card::new(Box::new(Text::new("body")))
                    .with_section_header(tilo_ui_app::widget::SectionHeader::group("Saturday").count(10)),
            ),
            (400, 300),
            Theme::dark(),
        );
        let root = harness.inspection().root;
        fn named<'a>(node: &'a InspectionNode, widget: &str) -> Option<&'a InspectionNode> {
            if node.widget == widget {
                return Some(node);
            }
            node.children.iter().find_map(|child| named(child, widget))
        }
        fn texts<'a>(node: &'a InspectionNode, out: &mut Vec<&'a InspectionNode>) {
            if node.widget == "Text" {
                out.push(node);
            }
            for child in &node.children {
                texts(child, out);
            }
        }
        let header =
            rect(named(&root, "SectionHeader").expect("the card is headed by a section header"));
        let mut all = Vec::new();
        texts(&root, &mut all);
        let body = rect(all.last().expect("the body"));
        assert!(
            header.y1 <= body.y0 + 0.5,
            "the header stands above the body: {header:?} {body:?}"
        );
    }


}

#[test]
fn a_pressable_card_activates_but_its_own_actions_do_not_open_it() {
    let opened = Rc::new(Cell::new(0));
    let counter = opened.clone();
    let card = Card::new(Box::new(Text::new("Quarterly report")))
        .with_title("Report.pdf")
        .with_footer(Actions::new(
            Button::new("share", "Share").on_click(tilo_ui_app::testing::record_click("shared")),
        ))
        .on_activate("open-report", move || counter.set(counter.get() + 1));
    let mut harness = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(Column::new().with_no_padding().push(Box::new(card))),
        (400, 300),
        Theme::dark(),
    );
    let inspection = harness.inspection();
    let card = find(&inspection.root, "open-report");
    let body = rect(&card.children[1]);
    let share = rect(&card.children[2].children[0]);
    harness.click_at(body.center().x, body.center().y);
    assert_eq!(opened.get(), 1);
    harness.click_at(share.center().x, share.center().y);
    assert_eq!(opened.get(), 1, "the footer's action is its own");
    harness
        .perform_named("open-report", &tilo_ui_base::a11y::Action::Activate)
        .unwrap();
    assert_eq!(opened.get(), 2);
}

#[test]
fn selecting_a_card_without_hover_fades_in_place_and_can_reverse() {
    for row in [false, true] {
        let item: Element = if row {
            Box::new(
                ListRow::new("open", "Release notes")
                    .card()
                    .on_activate(|| {}),
            )
        } else {
            Box::new(Card::new(Box::new(Text::new("Workshop"))).on_activate("open", || {}))
        };
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(Column::new().with_no_padding().push(item)),
            (400, 300),
            Theme::light().with_reduce_motion(false),
        );
        let start = rect(find(&driver.inspection().root, "open"));
        let moving = |driver: &mut Driver| {
            if row {
                driver.with_widget_mut(|item: &mut ListRow| item.needs_animation_frame())
            } else {
                driver.with_widget_mut(|item: &mut Card| item.needs_animation_frame())
            }
        };
        assert_eq!(moving(&mut driver), Some(false));
        for selected in [true, false, true] {
            if row {
                driver
                    .with_widget_mut(|item: &mut ListRow| item.set_selected(selected))
                    .unwrap();
            } else {
                driver
                    .with_widget_mut(|item: &mut Card| item.set_selected(selected))
                    .unwrap();
            }
            driver.relayout();
            if selected {
                assert_eq!(moving(&mut driver), Some(true));
            }
            assert_eq!(rect(find(&driver.inspection().root, "open")), start);
        }
        assert!(driver.wait_until(Duration::from_secs(3), |driver| {
            driver.next_frame().is_none()
        }));
        assert_eq!(moving(&mut driver), Some(false));
    }
}

#[test]
fn card_hover_settles_without_moving_the_target() {
    for reduced in [false, true] {
        let card = Card::new(Box::new(Text::new("Workshop"))).on_activate("open", || {});
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(Column::new().with_no_padding().push(Box::new(card))),
            (400, 300),
            Theme::light().with_reduce_motion(reduced),
        );
        let start = rect(find(&driver.inspection().root, "open"));
        driver.hover_at(start.center().x, start.center().y);
        driver.relayout();
        assert_eq!(
            driver.with_widget_mut(|card: &mut Card| Widget::needs_animation_frame(card)),
            Some(!reduced)
        );
        assert!(driver.wait_until(Duration::from_secs(3), |driver| {
            driver.next_frame().is_none()
        }));
        assert_eq!(rect(find(&driver.inspection().root, "open")), start);
    }
}

#[test]
fn a_row_with_tools_frames_its_content_and_keeps_keyboard_focus_visible() {
    for theme in [Theme::light(), Theme::dark(), Theme::high_contrast()] {
        let task = ListRow::new("task", "Book the van")
            .card()
            .action(Icon::Check, "Complete", || {})
            .on_activate(|| {});
        let open = ListRow::new("open", "Open project")
            .card()
            .on_activate(|| {});
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(Container::new().with_child(Box::new(
                Column::new().push(Box::new(task)).push(Box::new(open)),
            ))),
            (400, 300),
            theme.clone(),
        );
        let tree = driver.inspection();
        let task = rect(find(&tree.root, "task"));
        let open = rect(find(&tree.root, "open"));
        let pixels = driver.render_rgba();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "pixel coordinates inside the rendered frame"
        )]
        let offset = |r: Rect| (r.center().y as usize * 400 + r.x0.round() as usize) * 4;
        let edge = |r| &pixels[offset(r)..offset(r) + 3];
        assert_eq!(
            edge(task) == edge(open),
            theme.colors_are_forced(),
            "{}",
            theme.name
        );
        assert!(driver.tab(false).is_some());
        driver.relayout();
        assert_eq!(rect(find(&driver.inspection().root, "task")), task);
        // The ring sits just outside the row, away from its revealed action.
        let ring = offset(task) - 8..offset(task);
        assert_ne!(
            driver.render_rgba()[ring.clone()],
            pixels[ring],
            "{}",
            theme.name
        );
    }
}

#[test]
fn row_card_hover_enters_and_leaves_without_moving_content() {
    for reduced in [false, true] {
        let row = ListRow::new("open", "Release notes")
            .card()
            .on_activate(|| {});
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(Column::new().with_no_padding().push(Box::new(row))),
            (400, 300),
            Theme::dark().with_reduce_motion(reduced),
        );
        let start = rect(find(&driver.inspection().root, "open"));
        for point in [start.center(), Point::new(200.0, 295.0)] {
            driver.hover_at(point.x, point.y);
            driver.relayout();
            assert_eq!(
                driver.with_widget_mut(|row: &mut ListRow| Widget::needs_animation_frame(row)),
                Some(!reduced)
            );
            assert!(driver.wait_until(Duration::from_secs(3), |driver| {
                driver.next_frame().is_none()
            }));
            assert_eq!(rect(find(&driver.inspection().root, "open")), start);
        }
    }
}

#[test]
fn card_tools_reveal_in_place_and_take_their_own_clicks() {
    let chosen = Rc::new(Cell::new(false));
    let changed = Rc::clone(&chosen);
    let opened = Rc::new(Cell::new(false));
    let pressed = Rc::clone(&opened);
    let mut card = Card::from_props(
        "file",
        CardProps {
            body: vec![Box::new(Text::new(
                "An illustrated field guide to the coast",
            ))],
            tools: vec![Box::new(
                Button::new("select", "Select").on_click(move || changed.set(true)),
            )],
            ..Default::default()
        },
    )
    .on_activate("open", move || pressed.set(true));
    assert!(card.part_views("tools").is_some());
    assert!(card.part_views("body").is_some());
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        card,
        (320, 140),
        Theme::light().with_reduce_motion(true),
    );
    driver.relayout();
    let bounds = driver.targets()["open"];
    driver.hover_at(bounds.center().x, bounds.center().y);
    assert!(driver.wait_until(Duration::from_secs(3), |d| d.next_frame().is_none()));
    let action = driver.targets()["select"];
    assert_eq!(bounds.intersect(action), action);
    driver.click_named("select").unwrap();
    assert!(chosen.get() && !opened.get());
    driver.click_at(bounds.x0 + 4., bounds.center().y);
    assert!(opened.get());
    assert_eq!(driver.targets()["open"], bounds);
}

#[test]
fn a_file_card_exposes_selection_before_the_first_tap() {
    for theme in [Theme::light(), Theme::dark()] {
        let chosen = Rc::new(Cell::new(false));
        let opened = Rc::new(Cell::new(false));
        let changed = Rc::clone(&chosen);
        let pressed = Rc::clone(&opened);
        let card = Card::from_props(
            "file",
            CardProps {
                body: vec![Box::new(Spacer::fixed(80.0))],
                tools: vec![Box::new(
                    Button::icon_only("select", Icon::Check, "Select Draft.pdf")
                        .on_click(move || changed.set(true)),
                )],
                ..Default::default()
            },
        )
        .on_activate("open", move || pressed.set(true));
        let mut driver = Driver::for_root(tilo_ui_app::State::new(), card, (132, 140), theme);
        driver.set_interaction_environment(InteractionEnvironment::TOUCH);
        driver.relayout();
        let bounds = driver.targets()["open"];
        let select = driver.targets()["select"];
        assert_eq!(bounds.intersect(select), select);
        let minimum = f64::from(InteractionEnvironment::TOUCH.minimum_target());
        assert!(
            select.width() >= minimum && select.height() >= minimum,
            "{select:?}"
        );
        assert!(
            bounds.x1 - select.x1 <= 1. && select.y0 - bounds.y0 <= 1.,
            "{bounds:?} {select:?}"
        );
        assert!(
            driver
                .with_widget_mut(|bar: &mut HoverToolbar| bar.is_shown())
                .unwrap()
        );
        let tap = select.center();
        driver.tap_at(tap.x, tap.y);
        assert!(chosen.get() && !opened.get());
        driver.tap_at(bounds.center().x, bounds.center().y);
        assert!(opened.get());
        assert_eq!(driver.targets()["open"], bounds);
    }
}

#[test]
fn hovering_a_file_lifts_its_artwork_without_moving_the_selection_control() {
    for reduced in [false, true] {
        let card = Card::from_props(
            "file",
            CardProps {
                body: vec![Box::new(
                    IconWidget::new(Icon::Folder).sized(IconSize::Thumbnail),
                )],
                tools: vec![Box::new(
                    Button::icon_only("select", Icon::Check, "Select Workshop").on_click(|| {}),
                )],
                ..Default::default()
            },
        )
        .on_activate("open", || {});
        let mut driver = Driver::for_root(
            tilo_ui_app::State::new(),
            card,
            (240, 156),
            Theme::light().with_reduce_motion(reduced),
        );
        let capture = |driver: &mut Driver, point: Point| {
            driver.hover_at(point.x, point.y);
            assert!(driver.settle_for_capture(Duration::from_secs(3)));
            // Find the top of the blue folder, clear of the corner button.
            driver
                .render_rgba()
                .chunks_exact(240 * 4)
                .position(|row| {
                    row[..160 * 4]
                        .chunks_exact(4)
                        .any(|px| px[2].saturating_sub(px[0]) > 80)
                })
                .expect("folder artwork")
        };
        let rest = capture(&mut driver, Point::new(260., 180.));
        let start = driver.targets();
        let raised = capture(&mut driver, start["open"].center());
        assert_eq!(raised + if reduced { 0 } else { 3 }, rest);
        assert_eq!(driver.targets()["open"], start["open"]);
        assert_eq!(driver.targets()["select"], start["select"]);
        assert_eq!(capture(&mut driver, start["select"].center()), rest);
    }
}
