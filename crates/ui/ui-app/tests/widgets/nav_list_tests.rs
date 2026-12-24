use std::cell::RefCell as Cell2;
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
use tilo_ui_app::state::State;
use tilo_ui_app::testing::*;
use tilo_ui_app::vello::*;
use tilo_ui_app::widget::internals::nav_list::*;
use tilo_ui_app::widget::*;
use tilo_ui_base::a11y::*;
use tilo_ui_base::component::*;
use tilo_ui_base::i18n::*;
use tilo_ui_base::icons::*;
use tilo_ui_base::interaction::*;
use tilo_ui_base::paint::*;
use tilo_ui_base::presence::*;
use tilo_ui_base::synthetic_input::*;
use tilo_ui_base::text_selection::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::*;
use tilo_ui_base::widget::*;
use vello::kurbo::Rect;
use vello::peniko::Color;
use winit::event::ElementState;
use winit::event::*;
use winit::keyboard::*;
use winit::keyboard::{Key, NamedKey};

fn mailboxes() -> Vec<NavSection> {
    vec![
        NavSection::untitled(
            "top",
            vec![
                NavItem::new("inbox", "Inbox")
                    .icon(Icon::Inbox)
                    .live_count(3),
                NavItem::new("sent", "Sent").icon(Icon::Send),
            ],
        ),
        NavSection::new(
            "folders",
            "Folders",
            vec![
                NavItem::new("work", "Work")
                    .icon(Icon::Folder)
                    .count(12)
                    .children(vec![NavItem::new("design", "Design").icon(Icon::Folder)])
                    .expanded(),
                NavItem::new("travel", "Travel").icon(Icon::Folder),
            ],
        )
        .collapsible()
        .trailing_action(NavAction::new("new-folder", Icon::Plus, "New folder")),
    ]
}

tilo_test_env::scenario! {
    fn the_selection_follows_choices_bindings_and_the_keyboard;

    // The place of a resource stands chosen while a window shows that resource, whatever the app
    // calls the place: a channel's place is named after its category and its name, and shows the
    // channel all the same.
    phase the_place_of_the_resource_a_window_shows_stands_chosen;
    {
        let list = NavList::new(vec![NavSection::untitled(
            "channels",
            vec![
                NavItem::new("/general", "general").resource("doc/general"),
                NavItem::new("Team/design", "design").resource("doc/design"),
            ],
        )]);
        let mut widget = list.into_widget();
        let list = widget
            .as_any_mut()
            .unwrap()
            .downcast_mut::<NavList>()
            .unwrap();
        assert!(list.select_naming("doc/design"));
        assert_eq!(list.selected_id().as_deref(), Some("Team/design"));
        assert!(list.select_naming("/general"));
        assert_eq!(list.selected_id().as_deref(), Some("/general"));
        assert!(!list.select_naming("doc/weekend"));
        assert_eq!(list.selected_id().as_deref(), Some("/general"));
    }

    phase a_followed_list_shows_the_state_it_follows;
    {
        let state = std::rc::Rc::new(Cell2::new((mailboxes(), Some("sent".to_owned()))));
        let source = std::rc::Rc::clone(&state);
        let mut h = harness(
            NavList::new(Vec::new()).follow(move || source.try_borrow().ok().map(|s| s.clone())),
            Theme::dark(),
        );
        assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("sent"));
        assert!(h.root::<NavList>().row_rect("travel").is_some());

        {
            let mut next = state.borrow_mut();
            next.0[0].items.push(NavItem::new("drafts", "Drafts"));
            next.1 = Some("drafts".to_owned());
        }
        h.relayout_at((280, 360)).expect("layout");
        assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("drafts"));

        // A state that cannot be read leaves the list as it was.
        let held = state.borrow_mut();
        h.relayout_at((280, 360)).expect("layout");
        assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("drafts"));
        drop(held);
    }

    phase mounted_pages_past_the_sidebar_are_not_visible_targets;
    {
        let items = (0..40)
            .map(|i| NavItem::new(format!("p{i}"), format!("Page {i}")))
            .collect();
        let mut h = harness(NavList::new(vec![NavSection::untitled("pages", items)]), Theme::dark());
        h.relayout_at((280, 155)).expect("short sidebar");
        let pages: Vec<_> = h.a11y_nodes().into_iter()
            .filter(|(_, node)| node.label().is_some_and(|s| s.starts_with("Page ")))
            .map(|(_, node)| node.bounds())
            .collect();
        assert!(pages.iter().any(Option::is_none), "overscan stays searchable");
        assert!(pages.iter().flatten().any(|r| r.y1 >= 154.5), "the partial row remains visible");
        assert!(pages.iter().flatten().all(|r| r.y0 >= 0.0 && r.y1 <= 155.0), "{pages:?}");
    }

    phase choosing_a_row_brings_it_into_view;
    {
        let items: Vec<NavItem> = (0..40)
            .map(|i| NavItem::new(format!("p{i}"), format!("Page {i}")))
            .collect();
        let list = NavList::new(vec![NavSection::untitled("pages", items)]).selected("p39");
        let h = harness(list, Theme::dark());
        let row = h
            .root::<NavList>()
            .row_rect("p39")
            .expect("the chosen row is in view");
        assert!(row.y1 <= 360.0 + 0.5);
    }

    phase the_keyboard_moves_the_selection_and_skips_headers;
    {
        let chosen = Rc::new(Cell2::new(Vec::<String>::new()));
        let seen = Rc::clone(&chosen);
        let list = NavList::new(mailboxes())
            .selected("sent")
            .on_choose("places", move |id| seen.borrow_mut().push(id));
        let mut h = harness(list, Theme::dark());
        focus(&mut h);
        assert!(key(&mut h, Key::Named(NamedKey::ArrowDown)));
        // The header takes focus but is never chosen.
        assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("sent"));
        assert!(key(&mut h, Key::Named(NamedKey::ArrowDown)));
        assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("work"));
        assert_eq!(chosen.borrow().as_slice(), ["work"]);
        assert!(key(&mut h, Key::Named(NamedKey::ArrowLeft)));
        h.relayout_at((280, 360)).expect("layout");
        assert!(h.root::<NavList>().row_rect("design").is_none());
    }

    phase the_keyboard_passes_a_row_a_press_chooses;
    // A call's row joins the call when chosen: walking the list by key
    // passes it, and Enter on it chooses it.
    {
        let chosen = Rc::new(Cell2::new(Vec::<String>::new()));
        let seen = Rc::clone(&chosen);
        let list = NavList::new(vec![NavSection::untitled(
            "places",
            vec![
                NavItem::new("general", "general"),
                NavItem::new("voice", "voice").chosen_by_press(),
                NavItem::new("ada", "Ada"),
            ],
        )])
        .selected("general")
        .on_choose("places", move |id| seen.borrow_mut().push(id));
        let mut h = harness(list, Theme::dark());
        focus(&mut h);
        assert!(key(&mut h, Key::Named(NamedKey::ArrowDown)));
        assert!(chosen.borrow().is_empty(), "passing it chooses nothing");
        assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("general"));
        assert!(key(&mut h, Key::Named(NamedKey::ArrowDown)));
        assert_eq!(chosen.borrow().as_slice(), ["ada"], "the row beyond it is chosen");
        assert!(key(&mut h, Key::Named(NamedKey::ArrowUp)));
        key(&mut h, Key::Named(NamedKey::Enter));
        assert_eq!(chosen.borrow().last().map(String::as_str), Some("voice"), "Enter chooses it");
    }
}

fn harness(list: NavList, theme: Theme) -> Driver {
    let mut h = Driver::for_root(State::new(), list, (280, 360), theme);
    h.relayout_at((280, 360)).expect("layout");
    h
}

fn key(h: &mut Driver, key: Key) -> bool {
    h.dispatch_to_root(&tilo_ui_base::synthetic_input::key_input(
        &key,
        ElementState::Pressed,
    ))
}

fn focus(h: &mut Driver) {
    h.root_mut::<NavList>().test_inner_focus();
    h.relayout_at((280, 360)).expect("layout");
}

fn shown_labels(list: &NavList) -> Vec<String> {
    let model = list.test_list().model();
    (0..model.len())
        .filter_map(|index| model.label(index))
        .collect()
}

fn spec_of(list: &NavList, id: &str) -> model::NavItemSpec {
    match list
        .test_list()
        .model()
        .row_of(&format!("item:{id}"))
        .map(|row| &row.kind)
    {
        Some(NavRowKind::Item { spec, .. }) => (**spec).clone(),
        _ => panic!("{id} is an item"),
    }
}

/// The face `spec` paints with at `row`, labelled `label`, without state.
fn spec_face<'a>(
    spec: &'a model::NavItemSpec,
    row: Rect,
    label: &'a str,
) -> tilo_ui_app::widget::internals::nav_list::nav_row::NavRowFace<'a> {
    NavPaint::default().item_face(spec, row, label)
}

fn still_moving(list: &NavList) -> bool {
    tilo_ui_base::widget::Widget::needs_animation_frame(list)
}

tilo_test_env::scenario! {
    fn sections_fold_filter_expand_and_wait_for_their_rows;

    phase rows_follow_the_sections_and_headers_are_not_destinations;
    {
        let h = harness(NavList::new(mailboxes()), Theme::dark());
        let list = h.root::<NavList>();
        let rows = shown_labels(list);
        assert_eq!(
            rows,
            ["Inbox", "Sent", "Folders", "Work", "Design", "Travel"],
            "untitled items stand at the top level; a titled section heads its items"
        );
        let theme = Theme::dark();
        let row = tilo_ui_app::widget::internals::nav_list::nav_row::nav_row_height(&theme);
        let inbox = list.row_rect("inbox").expect("inbox shown");
        assert!((inbox.height() - row).abs() < 0.5);
        let work = list.row_rect("work").expect("work shown");
        let section = work.y0 - list.row_rect("sent").expect("sent").y1;
        assert!(
            (section - tilo_ui_app::widget::internals::nav_list::nav_row::nav_section_height(&theme, false)).abs() < 0.5,
            "a section after the first leads with s3 of space ({section})"
        );
    }

    phase a_bound_filter_flows_both_ways;
    {
        let sections = || {
            vec![
                NavSection::new(
                    "places",
                    "Places",
                    vec![
                        NavItem::new("users", "users"),
                        NavItem::new("orders", "orders"),
                    ],
                )
                .filterable(),
            ]
        };
        let state = tilo_ui_base::LocalState::new("user".to_owned());
        let mut h = harness(NavList::new(sections()).bind_filter(&state), Theme::dark());
        assert_eq!(h.root::<NavList>().visible_item_ids(), ["users"]);
        // Written from outside the list's app, which wakes it as the owner of the state would.
        state.set("ord".to_owned());
        h.wake_handle().wake();
        h.relayout_at((280, 360)).expect("layout");
        assert_eq!(
            h.root::<NavList>().visible_item_ids(),
            ["orders"],
            "the list narrows to what the state holds"
        );
        Filterable::set_filter(&mut *h.root_mut::<NavList>(), "");
        assert_eq!(
            state.with(Clone::clone),
            "",
            "the window's search is written back"
        );
        h.relayout_at((280, 360)).expect("layout");
        assert_eq!(h.root::<NavList>().visible_item_ids(), ["users", "orders"]);
    }

    phase sections_start_folded_say_when_empty_and_name_elided_titles;
    {
        let list = NavList::new(vec![
            NavSection::new("drafts", "Drafts", Vec::new()).empty_caption("No drafts"),
            NavSection::new("archive", "Archive", vec![NavItem::new("old", "Old mail")]).collapsed(),
            NavSection::new(
                "long",
                "A section title far too long for any sidebar to show whole",
                vec![NavItem::new("x", "X")],
            ),
        ]);
        let h = harness(list, Theme::dark());
        let list = h.root::<NavList>();
        let rows = shown_labels(list);
        assert!(rows.contains(&"No drafts".to_owned()), "{rows:?}");
        assert!(list.row_rect("old").is_none(), "Archive starts folded");
        assert!(!list.is_expanded("archive"));
        let row = list.row_rect("long").expect("header");
        let (_, tip) = list
            .tooltip_target_at(row.center())
            .expect("elided title tooltip");
        assert_eq!(
            tip,
            "A section title far too long for any sidebar to show whole"
        );
    }

    phase the_filter_narrows_only_the_sections_that_opt_in;
    {
        let mut list = NavList::new(vec![
            NavSection::new(
                "connections",
                "Connections",
                vec![
                    NavItem::new("prod", "Production"),
                    NavItem::new("dev", "Development"),
                ],
            ),
            NavSection::new(
                "tables",
                "Tables",
                vec![
                    NavItem::new("users", "users"),
                    NavItem::new("orders", "orders"),
                    NavItem::new("schema", "public")
                        .children(vec![NavItem::new("user_roles", "user_roles")]),
                ],
            )
            .filterable(),
        ]);
        list.set_filter("user");
        let mut h = harness(list, Theme::dark());
        {
            let list = h.root::<NavList>();
            assert!(list.row_rect("prod").is_some() && list.row_rect("dev").is_some());
            assert!(list.row_rect("users").is_some());
            assert!(list.row_rect("orders").is_none());
            assert!(
                list.row_rect("user_roles").is_some(),
                "a match inside a folded parent shows"
            );
            assert_eq!(
                Filterable::filter_count(list),
                Some(FilterCount::new(3, 4)),
                "users, public and user_roles of four"
            );
        }
        h.root_mut::<NavList>().set_filter("");
        h.relayout_at((280, 360)).expect("layout");
        let list = h.root::<NavList>();
        assert!(list.row_rect("orders").is_some());
        assert!(
            list.row_rect("user_roles").is_none(),
            "the parent folds again"
        );
    }


    // A row that starts expanded but has nothing under it yet (Photos'
    // Albums before the library loads) opens as asked when its first children
    // arrive: the person never had a chance to fold it.
    phase a_row_asked_open_opens_when_its_first_children_arrive;
    {
        let parent = |children: Vec<NavItem>| {
            vec![NavSection::untitled(
                "places",
                vec![
                    NavItem::new("albums", "Albums")
                        .icon(Icon::Folder)
                        .children(children)
                        .expanded(),
                ],
            )]
        };
        let mut list = NavList::new(parent(Vec::new()));
        assert!(!list.is_expanded("albums"), "nothing to open yet");
        list.set_sections(parent(vec![NavItem::new("trip", "Trip")]));
        assert!(list.is_expanded("albums"), "the albums show as they arrive");
        list.set_expanded("albums", false);
        list.set_sections(parent(vec![
            NavItem::new("trip", "Trip"),
            NavItem::new("home", "Home"),
        ]));
        assert!(
            !list.is_expanded("albums"),
            "what the person folded stays folded"
        );
    }

    phase a_pending_section_holds_its_rows_place_until_the_items_arrive;
    {
        let list = NavList::new(vec![
            NavSection::untitled("drives", Vec::new())
                .pending(1)
                .empty_caption("No drives"),
        ]);
        let h = harness(list, Theme::dark());
        let list = h.root::<NavList>();
        let rows = shown_labels(list);
        assert_eq!(rows, ["Loading"], "one row stands in, and no caption");
        let model = list.test_list().model();
        let pending = model.key_at(0).expect("the pending row");
        assert!(
            !model.is_stop(&pending),
            "a pending row is not a destination"
        );
        let stand_in = list.test_list().row_rect(&pending).expect("the pending row");

        let arrived = NavList::new(vec![
            NavSection::untitled("drives", vec![NavItem::new("disk", "Disk").meta("1 TB")]).pending(1),
        ]);
        let h = harness(arrived, Theme::dark());
        let row = h.root::<NavList>().row_rect("disk").expect("the item");
        assert_eq!(row, stand_in, "the item takes the pending row's place");
    }

    phase a_section_that_does_not_fold_stays_open;
    {
        let list = NavList::new(vec![NavSection::new(
            "library",
            "Library",
            vec![NavItem::new("songs", "Songs")],
        )]);
        let mut h = harness(list, Theme::dark());
        focus(&mut h);
        key(&mut h, Key::Named(NamedKey::Home));
        key(&mut h, Key::Named(NamedKey::ArrowLeft));
        key(&mut h, Key::Named(NamedKey::Enter));
        h.relayout_at((280, 360)).expect("layout");
        assert!(h.root::<NavList>().row_rect("songs").is_some());
    }
}

tilo_test_env::scenario! {
    fn the_list_publishes_its_tree_and_builds_only_what_changed;

    phase the_list_publishes_a_tree_with_selection_state;
    {
        let h = harness(
            NavList::new(mailboxes())
                .with_semantic_key("mail.places")
                .selected("inbox"),
            Theme::dark(),
        );
        let node = h.root::<NavList>().accessibility().expect("semantics");
        assert_eq!(node.role, tilo_ui_base::a11y::Role::Tree);
        assert_eq!(node.semantic_key.as_deref(), Some("mail.places"));
        let inbox = node
            .children
            .iter()
            .find(|child| child.name.as_deref() == Some("Inbox"))
            .expect("inbox row");
        assert!(inbox.state.selected);
        let folders = node
            .children
            .iter()
            .find(|child| child.name.as_deref() == Some("Folders"))
            .expect("section row");
        assert!(!folders.state.selected);
        assert_eq!(folders.state.expanded, Some(true));
    }

    phase a_row_is_found_by_its_search_terms_and_says_which;
    {
        let items = vec![
            NavItem::new("pointing", "Mouse & touchpad").search_terms([
                NavSearchTerm::named("Tap to click"),
                NavSearchTerm::named("Natural scrolling").also(["reverse scrolling"]),
                NavSearchTerm::words(["trackpad"]),
            ]),
            NavItem::new("network", "Network")
                .search_terms([NavSearchTerm::named("Airplane mode").also(["flight mode"])]),
            NavItem::new("displays", "Displays").search_terms([NavSearchTerm::named("Night light")]),
        ];
        let tap = model::narrow(&items, "tap");
        assert_eq!(tap.len(), 1, "only the page holding it");
        assert_eq!(tap[0].secondary.as_deref(), Some("Tap to click"));
        let reverse = model::narrow(&items, "reverse");
        assert_eq!(
            reverse[0].secondary.as_deref(),
            Some("Natural scrolling"),
            "a word finds the thing and the row names it"
        );
        let trackpad = model::narrow(&items, "trackpad");
        assert_eq!(trackpad[0].id, "pointing");
        assert_eq!(
            trackpad[0].secondary, None,
            "words for the page itself add nothing"
        );
        let light = model::narrow(&items, "light");
        assert_eq!(
            light
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["displays"],
            "a word start, not the middle of \"flight\""
        );
        assert!(model::narrow(&items, "zzz").is_empty());
    }

    // A walk that finds the list as it was (a keystroke in the pane beside it) builds none of its
    // rows and hands each over as the very node of the last walk, however many destinations it
    // lists, and publishes what a walk keeping nothing publishes.
    // A destination whose selection action is unavailable is published
    // disabled on every walk, however its row is kept; the rows of other
    // destinations are still handed over as they were.
    phase an_unavailable_destination_is_published_disabled_and_the_rest_kept;
    {
        let resource = tilo_actions::ResourceSpec::new("navigation", "test", "Navigation").with_action(
            tilo_actions::ActionSpec::operation(
                "open",
                "Open destination",
                tilo_actions::OperationKind::View,
                "test.open",
                &(),
            )
            .expect("an action"),
        );
        let binding = tilo_actions::ActionBinding::unit_for(&resource, "open").expect("a binding");
        let list = NavList::new(destinations(8))
            .selection_actions((0..4).map(|index| (format!("item-{index}"), binding.clone())));
        let mut h = tall(list);
        tilo_ui_base::widget::controls::ActionControls::refresh_control_action_availability(
            &mut *h.root_mut::<NavList>(),
            &HashSet::new(),
        );
        let list = h.root::<NavList>();
        let first = rows_of(list);
        let again = rows_of(list);
        for (before, after) in first.iter().zip(&again) {
            let name = before.name.as_deref().unwrap_or_default();
            let guarded = (0..4).any(|index| name == format!("Folder {index}"));
            assert_eq!(
                after.state.disabled, guarded,
                "{name} is disabled exactly when its action is unavailable"
            );
            assert_eq!(
                std::sync::Arc::ptr_eq(before, after),
                !guarded,
                "{name}: only the rows the list disables are copied"
            );
        }
        assert_eq!(Widget::accessibility(list), published_afresh(list));
    }

    // Whether a list holds an action binding, which the host asks on every
    // frame, is what its full binding inventory says, answered without
    // building a row: the visible destinations' selection actions, and nothing
    // for a list without them.
    phase a_described_list_holds_places_and_sections_under_their_headings_in_order;
    {
        use tilo_ui_base::component::Described as _;
        let place = |key: &str, label: &str| NavItemProps {
            key: key.into(),
            label: label.into(),
            icon: Some(Icon::Hash),
            ..NavItemProps::default()
        };
        let queue = tilo_ui_base::Intents::default();
        let add = tilo_ui_base::component::OfferedAction {
            label: "New channel".into(),
            icon: Some(Icon::Plus),
            run: tilo_ui_base::component::Event::View(tilo_ui_base::component::Intent::new(
                &queue, "channels", "add",
            )),
            ..tilo_ui_base::component::OfferedAction::default()
        };
        let list = NavList::from_props(
            "channels",
            NavListProps {
                items: vec![
                    NavEntry::Item(NavItemProps {
                        count: Some(3),
                        ..place("/general", "general")
                    }),
                    NavEntry::Section(NavSectionProps {
                        title: "Team".into(),
                        collapsible: true,
                        add: Some(add),
                        menu: Vec::new(),
                        items: vec![
                            place("Team/design", "design"),
                            place("Team/release", "release"),
                        ],
                        ..NavSectionProps::default()
                    }),
                    NavEntry::Item(place("/random", "random")),
                ],
                ..NavListProps::default()
            },
        );
        let shown: Vec<(&str, bool, Vec<&str>)> = list
            .test_sections()
            .iter()
            .map(|s| {
                (
                    s.title.as_str(),
                    s.collapsible,
                    s.items.iter().map(|i| i.label.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("", false, vec!["general"]),
                ("Team", true, vec!["design", "release"]),
                ("", false, vec!["random"]),
            ]
        );
        assert_eq!(
            list.test_sections()[0].items[0].count,
            Some(tilo_ui_app::widget::internals::nav_list::nav_row::NavCount::Neutral(3)),
            "a place shows what it holds"
        );
        let trailing = list.test_sections()[1]
            .trailing_action
            .as_ref()
            .expect("the section heads an add");
        assert_eq!(trailing.label, "New channel");
        assert_eq!(trailing.icon, Icon::Plus);
    }

    phase a_group_folded_by_the_person_stays_folded_when_it_is_renamed_and_moved;
    {
        use tilo_ui_base::{component::Described as _, component::ResourceId};
        let group = |title: &str, id: &str| {
            NavEntry::Section(NavSectionProps {
                title: title.into(),
                collapsible: true,
                item: Some(ResourceId(id.into())),
                items: vec![NavItemProps {
                    key: format!("{id}/general"),
                    label: "general".into(),
                    ..NavItemProps::default()
                }],
                ..NavSectionProps::default()
            })
        };
        let mut list = NavList::from_props(
            "channels",
            NavListProps {
                items: vec![group("Team", "cat-team"), group("Ops", "cat-ops")],
                ..NavListProps::default()
            },
        );
        let team = list.test_sections()[0].id.clone();
        list.set_expanded(&team, false);
        assert!(!list.is_expanded(&team), "the person folded the group");
        // Renamed, and moved below the group that stood after it.
        list.set_props(NavListProps {
            items: vec![group("Ops", "cat-ops"), group("Product", "cat-team")],
            ..NavListProps::default()
        });
        let product = list
            .test_sections()
            .iter()
            .find(|section| section.title == "Product")
            .expect("the renamed group")
            .id
            .clone();
        assert!(
            !list.is_expanded(&product),
            "the fold stays with the group it was made on"
        );
        let ops = list
            .test_sections()
            .iter()
            .find(|section| section.title == "Ops")
            .expect("the other group")
            .id
            .clone();
        assert!(list.is_expanded(&ops), "the group now in its place stays open");
    }

    phase a_place_that_names_another_stands_under_it_with_the_places_that_name_it;
    {
        use tilo_ui_base::component::Described as _;
        let place = |key: &str, label: &str, parent: Option<&str>| NavItemProps {
            key: key.into(),
            label: label.into(),
            parent: parent.map(str::to_owned),
            ..NavItemProps::default()
        };
        let list = NavList::from_props(
            "outline",
            NavListProps {
                title: Some("Outline".into()),
                items: vec![
                    NavEntry::Item(place("0", "Ship it", None)),
                    NavEntry::Item(place("1", "Then", Some("0"))),
                    NavEntry::Item(place("2", "Yet deeper", Some("1"))),
                    NavEntry::Item(place("3", "Grow it", None)),
                    // A place whose parent is not one of the list stands at its own level.
                    NavEntry::Item(place("4", "Elsewhere", Some("gone"))),
                ],
                ..NavListProps::default()
            },
        );
        let shown: Vec<(&str, Vec<&str>)> = list.test_sections()[0]
            .items
            .iter()
            .map(|item| {
                (
                    item.label.as_str(),
                    item.children.iter().map(|kid| kid.label.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("Ship it", vec!["Then"]),
                ("Grow it", vec![]),
                ("Elsewhere", vec![]),
            ],
            "a place stands under the one its parent names, and the rest at their own level"
        );
        assert_eq!(
            list.test_sections()[0].items[0].children[0].children[0].label,
            "Yet deeper",
            "a place under a place under a place keeps its own level"
        );
        assert!(
            list.test_sections()[0].items[0].expanded,
            "a place that holds places stands open"
        );
    }

    // What changes a row builds it again, and every walk publishes what a walk
    // keeping nothing publishes: a selection moved, a check toggled before the
    // app confirms it, a destination renamed, the theme changed.
}

#[test]
fn a_bound_selection_flows_both_ways() {
    let state = tilo_ui_base::LocalState::new(Some("sent".to_owned()));
    let mut h = harness(
        NavList::new(mailboxes()).bind_selection(&state),
        Theme::dark(),
    );
    assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("sent"));
    // Written from outside the list's app, which wakes it as the owner of the state would.
    state.set(Some("travel".to_owned()));
    h.wake_handle().wake();
    h.relayout_at((280, 360)).expect("layout");
    assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("travel"));
    focus(&mut h);
    key(&mut h, Key::Named(NamedKey::ArrowUp));
    assert_eq!(state.with(Clone::clone).as_deref(), Some("design"));
}

#[test]
fn new_sections_keep_the_selection_and_what_was_folded() {
    let mut h = harness(NavList::new(mailboxes()).selected("travel"), Theme::dark());
    focus(&mut h);
    h.root_mut::<NavList>().set_selected(Some("work"));
    h.relayout_at((280, 360)).expect("layout");
    key(&mut h, Key::Named(NamedKey::ArrowLeft));
    let mut next = mailboxes();
    if let Some(section) = next.get_mut(0) {
        section.items.push(NavItem::new("drafts", "Drafts"));
    }
    h.root_mut::<NavList>().set_sections(next);
    h.relayout_at((280, 360)).expect("layout");
    let list = h.root::<NavList>();
    assert_eq!(list.selected_id().as_deref(), Some("work"));
    assert!(list.row_rect("drafts").is_some());
    assert!(list.row_rect("design").is_none(), "Work stays folded");
}

tilo_test_env::scenario! {
    fn a_row_shows_its_parts_at_the_nav_metrics;










    // An unread conversation's row stands out, and a person's row carries
    // their avatar in their colour, ringed while they speak.
    phase an_unread_row_stands_out_and_a_persons_row_shows_them;
    {
        let colour = Color::from_rgb8(0x40, 0x80, 0xc0);
        let list = NavList::new(vec![NavSection::untitled(
            "rows",
            vec![
                NavItem::new("talk", "talk").unread(true),
                NavItem::new("dana", "Dana").person(tilo_actions::MemberId::person("u_dana"), Some(colour), true),
            ],
        )]);
        let h = harness(list, Theme::dark());
        let list = h.root::<NavList>();
        let face_of = |id: &str| spec_of(list, id);

        let talk = face_of("talk");
        let face = spec_face(&talk, Rect::new(0.0, 0.0, 200.0, 32.0), "talk");
        assert!(face.unread);
        assert!(face.avatar.is_none());
        let dana = face_of("dana");
        let face = spec_face(&dana, Rect::new(0.0, 0.0, 200.0, 32.0), "Dana");
        assert!(!face.unread);
        assert!(face.avatar.is_some(), "a person's row shows them");
        assert_eq!(
            dana.person
                .as_ref()
                .map(|person| (person.colour, person.speaking)),
            Some((Some(colour), true))
        );
    }

}

tilo_test_env::scenario! {
    fn row_and_section_actions_run_where_they_are_pressed;

    // Choosing a place the view bound to an action runs that action once, through the list's
    // control API: the place is a part of the list, and its press is the action's own route.
    phase a_place_bound_to_an_action_runs_it_once_as_the_person_presses_it;
    {
        let bound = published("res-inbox", "open");
        let address = bound.address().clone();
        let mut list = places(tilo_ui_base::component::Event::Action(tilo_ui_controls::Bind::bound(bound)), None);
        list.test_choose("item:inbox");
        let taken = tilo_ui_base::widget::controls::take_control_invocation(&mut list);
        assert_eq!(
            taken.as_ref().map(|taken| taken.address.clone()),
            Some(address),
            "one press runs the place's action once"
        );
        assert!(
            tilo_ui_base::widget::controls::take_control_invocation(&mut list).is_none(),
            "the press is taken once"
        );
    }

    phase a_sections_add_bound_to_an_action_runs_it_once_as_the_person_presses_it;
    {
        let bound = published("res-project", "new_project");
        let address = bound.address().clone();
        let mut list = places(
            tilo_ui_base::component::Event::None,
            Some(tilo_ui_base::component::OfferedAction {
                label: "New project".into(),
                run: tilo_ui_base::component::Event::Action(tilo_ui_controls::Bind::bound(bound)),
                ..tilo_ui_base::component::OfferedAction::default()
            }),
        );
        let model = list.test_list().model();
        let section = (0..model.len())
            .filter_map(|index| model.key_at(index))
            .find(|key| key.starts_with("section:"))
            .expect("a section row");
        assert!(
            list.test_run_section_action(&section),
            "the add answers a press"
        );
        let taken = tilo_ui_base::widget::controls::take_control_invocation(&mut list);
        assert_eq!(
            taken.as_ref().map(|taken| taken.address.clone()),
            Some(address),
            "one press runs the add once"
        );
        assert!(
            tilo_ui_base::widget::controls::take_control_invocation(&mut list).is_none(),
            "the add is taken once"
        );
    }

}

fn device() -> winit::event::DeviceId {
    winit::event::DeviceId::dummy()
}

fn point(h: &mut Driver, x: f64, y: f64) {
    h.dispatch_to_root(&winit::event::WindowEvent::CursorMoved {
        device_id: device(),
        position: winit::dpi::PhysicalPosition::new(x, y),
    });
}

fn press(h: &mut Driver, button: winit::event::MouseButton) {
    for state in [ElementState::Pressed, ElementState::Released] {
        h.dispatch_to_root(&winit::event::WindowEvent::MouseInput {
            device_id: device(),
            state,
            button,
        });
    }
}

fn click_at(h: &mut Driver, x: f64, y: f64) {
    point(h, x, y);
    h.relayout_at((280, 360)).expect("layout");
    press(h, winit::event::MouseButton::Left);
}

fn published(resource: &str, action: &str) -> tilo_actions::ActionBinding<()> {
    let mut spec = tilo_actions::ResourceSpec::new(resource, "test.nav", "Places");
    spec = spec.with_action(
        tilo_actions::ActionSpec::operation(
            action,
            action,
            tilo_actions::OperationKind::Effect,
            "test.nav.effect",
            &action,
        )
        .expect("a test action"),
    );
    tilo_actions::ActionBinding::unit_for(&spec, action).expect("the places publish it")
}

fn places(
    select: tilo_ui_base::component::Event,
    add: Option<tilo_ui_base::component::OfferedAction>,
) -> NavList {
    use tilo_ui_app::widget::{NavEntry, NavItemProps, NavListProps, NavSectionProps};
    use tilo_ui_base::component::Described;
    let inbox = NavItemProps {
        key: "inbox".into(),
        label: "Inbox".into(),
        select,
        ..NavItemProps::default()
    };
    NavList::from_props(
        "places",
        NavListProps {
            items: vec![
                NavEntry::Item(inbox.clone()),
                NavEntry::Item(NavItemProps {
                    key: "sent".into(),
                    label: "Sent".into(),
                    ..NavItemProps::default()
                }),
                NavEntry::Section(NavSectionProps {
                    title: "Projects".into(),
                    add,
                    items: vec![NavItemProps {
                        key: "project".into(),
                        label: "Launch".into(),
                        ..NavItemProps::default()
                    }],
                    ..NavSectionProps::default()
                }),
            ],
            ..NavListProps::default()
        },
    )
}

#[test]
fn a_checked_row_toggles_as_a_whole_and_is_never_chosen() {
    let list = NavList::new(vec![NavSection::new(
        "calendars",
        "Calendars",
        vec![
            NavItem::new("home", "Home").checked(true),
            NavItem::new("work", "Work").checked(false),
        ],
    )])
    .on_check_action(bound());
    let mut h = unowned(list);
    let work = list_of(&h).row_rect("work").expect("work");
    click_at(&mut h, work.center().x, work.center().y);
    assert_eq!(take(&mut h), Some(serde_json::json!(["work", true])));
    assert_eq!(list_of(&h).selected_id(), None);
    tilo_ui_base::widget::Widget::set_focus(
        &mut *h
            .root_mut::<tilo_ui_app::widget::Unattached<NavList>>()
            .0
            .test_list_mut(),
        true,
    );
    h.relayout_at((280, 360)).expect("layout");
    key(&mut h, Key::Character(" ".into()));
    assert_eq!(take(&mut h), Some(serde_json::json!(["work", false])));
    let node = list_of(&h).accessibility().expect("semantics");
    let home = node
        .children
        .iter()
        .find(|child| child.name.as_deref() == Some("Home"))
        .expect("home row");
    assert_eq!(home.state.checked, Some(true));
}

#[test]
fn expansion_is_set_reported_and_ensured() {
    let reported = Rc::new(Cell2::new(Vec::<(String, bool)>::new()));
    let seen = Rc::clone(&reported);
    let mut list = NavList::new(mailboxes()).on_expand(move |id, open| {
        seen.borrow_mut().push((id.to_owned(), open));
    });
    list.set_expanded("work", false);
    let mut h = harness(list, Theme::dark());
    assert!(h.root::<NavList>().row_rect("design").is_none());
    assert!(
        reported.borrow().is_empty(),
        "the app's own change is not reported"
    );
    h.root_mut::<NavList>().set_selected(Some("work"));
    focus(&mut h);
    key(&mut h, Key::Named(NamedKey::ArrowRight));
    assert_eq!(reported.borrow().as_slice(), [("work".to_owned(), true)]);
    key(&mut h, Key::Named(NamedKey::ArrowLeft));
    h.relayout_at((280, 360)).expect("layout");
    assert!(h.root::<NavList>().row_rect("design").is_none());
    let mut next = mailboxes();
    next[1].items[0] = next[1].items[0].clone().ensure_expanded().count(13);
    h.root_mut::<NavList>().set_sections(next);
    h.relayout_at((280, 360)).expect("layout");
    assert!(h.root::<NavList>().row_rect("design").is_some());
}

#[test]
fn a_section_summary_folds_with_its_places_and_refreshes_without_reopening() {
    let accounts = |summary: &str| {
        vec![
            NavSection::new("work", "Work", vec![NavItem::new("team", "Team")])
                .collapsible()
                .summary(summary),
        ]
    };
    let mut h = harness(NavList::new(accounts("12 events")), Theme::dark());
    let list = h.root::<NavList>();
    assert_eq!(shown_labels(list), ["Work", "12 events", "Team"]);
    let at = list.row_rect("work").expect("heading").center();
    click_at(&mut h, at.x, at.y);
    h.root_mut::<NavList>().set_sections(accounts("15 events"));
    h.relayout_at((280, 360)).expect("refresh");
    assert_eq!(shown_labels(h.root::<NavList>()), ["Work"]);
    click_at(&mut h, at.x, at.y);
    h.relayout_at((280, 360)).expect("open");
    assert_eq!(
        shown_labels(h.root::<NavList>()),
        ["Work", "15 events", "Team"]
    );
}

#[test]
fn a_group_with_no_places_says_its_caption() {
    use tilo_ui_app::widget::{NavEntry, NavItemProps, NavListProps, NavSectionProps};
    use tilo_ui_base::component::Described;
    let placed = |caption: Option<String>, projects: Vec<NavItemProps>| {
        let list = NavList::from_props(
            "places",
            NavListProps {
                items: vec![
                    NavEntry::Item(NavItemProps {
                        key: "inbox".into(),
                        label: "Inbox".into(),
                        ..NavItemProps::default()
                    }),
                    NavEntry::Section(NavSectionProps {
                        title: "Projects".into(),
                        caption,
                        items: projects,
                        ..NavSectionProps::default()
                    }),
                ],
                ..NavListProps::default()
            },
        );
        let h = harness(list, Theme::dark());
        let names: Vec<String> = rows_of(h.root::<NavList>())
            .iter()
            .filter_map(|row| row.name.clone())
            .collect();
        names
    };
    let empty = placed(Some("No projects or areas yet.".into()), Vec::new());
    assert!(
        empty.iter().any(|name| name == "No projects or areas yet."),
        "a group that holds no place says so under its heading: {empty:?}"
    );
    let held = placed(
        Some("No projects or areas yet.".into()),
        vec![NavItemProps {
            key: "project".into(),
            label: "Launch".into(),
            ..NavItemProps::default()
        }],
    );
    assert!(
        !held.iter().any(|name| name == "No projects or areas yet."),
        "a group holding a place says nothing more: {held:?}"
    );
}

#[test]
fn a_row_menu_is_asked_for_with_its_lift() {
    let asked = Rc::new(Cell2::new(Vec::<(String, Rect, vello::kurbo::Point)>::new()));
    let seen = Rc::clone(&asked);
    let list = NavList::new(mailboxes())
        .item_actions(
            vec![NavAction::new("more", Icon::MoreHorizontal, "More").opens_context_menu()],
            |_, _| panic!("a menu action is not reported as an action"),
        )
        .on_context_menu(move |id, lift, at| seen.borrow_mut().push((id.to_owned(), lift, at)));
    let mut h = harness(list, Theme::dark());
    let travel = h.root::<NavList>().row_rect("travel").expect("travel");
    let lift = h.root::<NavList>().row_lift_rect("travel").expect("lift");
    assert!(travel.contains(lift.center()) && lift.width() < travel.width());
    point(&mut h, travel.center().x, travel.center().y);
    press(&mut h, winit::event::MouseButton::Right);
    assert_eq!(asked.borrow().len(), 1);
    assert_eq!(asked.borrow()[0].0, "travel");
    assert_eq!(asked.borrow()[0].1, lift);
    assert!((asked.borrow()[0].2.y - travel.center().y).abs() < 1e-9);
    assert_ne!(
        h.root::<NavList>().selected_id().as_deref(),
        Some("travel"),
        "asking for a menu does not navigate"
    );
    focus(&mut h);
    key(&mut h, Key::Named(NamedKey::ContextMenu));
    assert_eq!(asked.borrow().len(), 2);
    let more = h
        .root::<NavList>()
        .item_action_rect("travel", "more")
        .expect("more rect");
    click_at(&mut h, more.center().x, more.center().y);
    let last = asked.borrow().last().cloned().expect("menu from More");
    assert_eq!(last.0, "travel");
    assert!((last.2.x - more.x0).abs() < 1e-9 && (last.2.y - more.y1).abs() < 1e-9);
}

#[test]
fn delete_and_semantic_keys_address_items() {
    let deleted = Rc::new(Cell2::new(Vec::<String>::new()));
    let seen = Rc::clone(&deleted);
    let list = NavList::new(vec![NavSection::untitled(
        "pages",
        vec![
            NavItem::new("a", "Alpha").semantic_key("page:alpha"),
            NavItem::new("b", "Beta"),
        ],
    )])
    .selected("a")
    .on_delete(move |id| seen.borrow_mut().push(id));
    let mut h = harness(list, Theme::dark());
    focus(&mut h);
    assert!(key(&mut h, Key::Named(NamedKey::Delete)));
    assert_eq!(deleted.borrow().as_slice(), ["a"]);
    let node = h.root::<NavList>().accessibility().expect("semantics");
    let keys: Vec<Option<String>> = node
        .children
        .iter()
        .map(|child| child.semantic_key.clone())
        .collect();
    assert!(keys.contains(&Some("page:alpha".to_owned())), "{keys:?}");
    assert!(keys.contains(&Some("nav:item:b".to_owned())), "{keys:?}");
}

#[test]
fn the_arrow_keys_pass_over_an_empty_sections_caption() {
    let list = NavList::new(vec![
        NavSection::untitled("top", vec![NavItem::new("overview", "Overview")]),
        NavSection::new("drafts", "Drafts", Vec::new()).empty_caption("No drafts"),
        NavSection::new("saved", "Saved", vec![NavItem::new("note", "Quick note")]),
    ])
    .selected("overview");
    let mut h = harness(list, Theme::dark());
    focus(&mut h);
    for _ in 0..3 {
        key(&mut h, Key::Named(NamedKey::ArrowDown));
    }
    assert_eq!(h.root::<NavList>().selected_id().as_deref(), Some("note"));
}

fn api_sections(populated: bool) -> Vec<NavSection> {
    ["Auth", "Webhooks", "History"]
        .into_iter()
        .map(|name| {
            let items = if populated {
                vec![
                    NavItem::new(format!("{name}:first"), format!("{name} first request")),
                    NavItem::new(format!("{name}:second"), format!("{name} second request")),
                ]
            } else {
                Vec::new()
            };
            NavSection::new(name, name, items).empty_caption("No requests yet")
        })
        .collect()
}

#[test]
fn focused_navigation_target_stays_at_its_painted_row_after_population() {
    fn is_focused(node: &tilo_ui_base::a11y::AccessNode, label: &str) -> bool {
        (node.name.as_deref() == Some(label) && node.state.focused)
            || node.children.iter().any(|child| is_focused(child, label))
    }
    let mut frame = Driver::for_root(
        State::new(),
        NavList::new(api_sections(true)),
        (320, 1200),
        Theme::dark().with_text_scale(2.0),
    );
    let target = frame
        .a11y_node_named("Auth first request")
        .expect("published row");
    frame
        .perform_a11y_action(target, &tilo_ui_base::a11y::Action::Focus)
        .expect("focus real row");
    let mut sections = api_sections(true);
    sections[0]
        .items
        .insert(1, NavItem::new("Auth:new", "New request"));
    frame.root_mut::<NavList>().set_sections(sections);
    frame
        .relayout_at((320, 1200))
        .expect("update live navigation");
    let list = frame.root::<NavList>();
    assert!(is_focused(
        &list.accessibility().expect("navigation tree"),
        "Auth first request"
    ));
    assert!(
        !still_moving(list),
        "focused semantics and paint use one geometry"
    );
    let rect = list.row_rect("Auth:first").expect("focused row geometry");
    frame.click_at(rect.center().x, rect.center().y);
    assert_eq!(
        frame.root::<NavList>().selected_id().as_deref(),
        Some("Auth:first")
    );
}

/// `count` destinations as a mail sidebar lists them: icons, counts,
/// account badges and secondary lines, in two sections, the second with a
/// "New folder" action, and a calendar section of checkable rows.
fn destinations(count: usize) -> Vec<NavSection> {
    let items = |range: std::ops::Range<usize>| -> Vec<NavItem> {
        range
            .map(|index| {
                let item = NavItem::new(format!("item-{index}"), format!("Folder {index}"))
                    .icon(Icon::Folder);
                match index % 4 {
                    0 => item.count(u32::try_from(index).unwrap_or(u32::MAX)),
                    1 => item.badge(if index % 8 == 1 { "W" } else { "HOME" }),
                    2 => item.secondary(format!("{index} unread")),
                    _ => item,
                }
            })
            .collect()
    };
    let half = count / 2;
    vec![
        NavSection::untitled("top", items(0..half)),
        NavSection::new("folders", "Folders", items(half..count)).trailing_action(NavAction::new(
            "new-folder",
            Icon::Plus,
            "New folder",
        )),
        NavSection::new(
            "calendars",
            "Calendars",
            vec![
                NavItem::new("home", "Home").checked(true),
                NavItem::new("work", "Work").checked(false),
            ],
        ),
    ]
}

const TALL: (u32, u32) = (280, 2800);

fn tall(list: NavList) -> Driver {
    let mut h = Driver::for_root(State::new(), list, TALL, Theme::dark());
    h.relayout_at(TALL).expect("layout");
    h
}

fn published_afresh(list: &NavList) -> Option<tilo_ui_base::a11y::AccessNode> {
    list.test_list()
        .walk_keeping_nothing(|| Widget::accessibility(list))
}

fn rows_of(list: &NavList) -> Vec<std::sync::Arc<tilo_ui_base::a11y::AccessNode>> {
    Widget::accessibility_shared(list)
        .expect("the list's node")
        .children
}

#[test]
fn the_first_tap_after_pointer_use_chooses_the_row_it_landed_on() {
    let chosen = Rc::new(Cell2::new(Vec::<String>::new()));
    let seen = Rc::clone(&chosen);
    let items = (0..8)
        .map(|row| NavItem::new(format!("row-{row}"), format!("Row {row}")))
        .collect();
    let list = NavList::new(vec![NavSection::untitled("all", items)])
        .on_choose("places", move |id| seen.borrow_mut().push(id));
    let mut h = harness(list, Theme::dark());
    let seen_row = h.root::<NavList>().row_rect("row-5").expect("row 5 shown");

    h.tap_at(seen_row.center().x, seen_row.center().y);

    assert_eq!(
        chosen.borrow().as_slice(),
        ["row-5"],
        "the tap chooses the row the person saw under their finger, not the one \
         the touch-sized rows put there"
    );
    let touch_row = h.root::<NavList>().row_rect("row-5").expect("row 5 shown");
    assert!(
        touch_row.height() > seen_row.height()
            && touch_row.height() + 0.5
                >= f64::from(tilo_ui_base::InteractionEnvironment::TOUCH.minimum_collection_row()),
        "once the tap has landed the rows are touch-sized: {seen_row:?} then {touch_row:?}"
    );
}

/// A test action taking the gesture's input as its one `value`.
fn bound<I: serde::Serialize + 'static>() -> tilo_actions::ActionBinding<I> {
    tilo_ui_app::widget::test_value_action_binding(tilo_actions::ParamType::Array)
}

/// `list` laid out in a harness that leaves its control intents to the
/// test ([`take`]).
fn unowned(list: NavList) -> Driver {
    let mut h = Driver::for_root(
        State::new(),
        tilo_ui_app::widget::Unattached(list),
        (280, 360),
        Theme::dark(),
    );
    h.relayout_at((280, 360)).expect("layout");
    h
}

fn list_of(h: &Driver) -> &NavList {
    &h.root::<tilo_ui_app::widget::Unattached<NavList>>().0
}

fn take(h: &mut Driver) -> Option<serde_json::Value> {
    use tilo_ui_base::widget::controls::ActionControls;
    h.root_mut::<tilo_ui_app::widget::Unattached<NavList>>()
        .0
        .take_control_invocation()
        .and_then(|invocation| invocation.arguments.get("value").cloned())
}

#[test]
fn bound_row_and_section_buttons_run_their_actions_with_the_row() {
    let list = NavList::new(mailboxes())
        .item_action(
            NavAction::new("archive", Icon::Archive, "Archive"),
            tilo_ui_controls::widget::test_value_action_binding::<String>(
                tilo_actions::ParamType::Text,
            ),
        )
        .section_action(
            "new-folder",
            tilo_ui_controls::widget::test_value_action_binding::<String>(
                tilo_actions::ParamType::Text,
            ),
        );
    let mut h = unowned(list);
    let work = list_of(&h).row_rect("work").expect("work");
    let s2 = f64::from(Theme::dark().tokens.spacing.s2);
    click_at(&mut h, work.x1 - s2 - 10.0, work.center().y);
    assert_eq!(take(&mut h), Some(serde_json::json!("work")));
    let bindings = tilo_ui_base::widget::controls::control_action_bindings(list_of(&h));
    let bound: Vec<&str> = bindings
        .iter()
        .filter(|binding| {
            matches!(
                binding.kind,
                tilo_ui_base::widget::ControlBindingKind::Action(_)
            )
        })
        .map(|binding| binding.control_id.as_str())
        .collect();
    assert!(
        bound.iter().any(|id| id.starts_with("section-action:")),
        "{bound:?}"
    );
    assert!(
        bound.iter().any(|id| id.starts_with("row-action:0:")),
        "{bound:?}"
    );
    assert!(tilo_ui_base::widget::controls::has_action_control_bindings(
        list_of(&h)
    ));
    let header_y = work.y0
        - tilo_ui_app::widget::internals::nav_list::nav_row::nav_row_height(&Theme::dark()) / 2.0;
    click_at(&mut h, work.x1 - s2 - 10.0, header_y);
    assert_eq!(take(&mut h), Some(serde_json::json!("folders")));
    assert_eq!(take(&mut h), None);

    tilo_ui_base::widget::controls::refresh_control_action_availability(
        &mut h.root_mut::<tilo_ui_app::widget::Unattached<NavList>>().0,
        &HashSet::new(),
    );
    let node = Widget::accessibility(list_of(&h)).expect("semantics");
    fn find<'a>(
        node: &'a tilo_ui_base::a11y::AccessNode,
        prefix: &str,
    ) -> Option<&'a tilo_ui_base::a11y::AccessNode> {
        if node
            .action_target
            .as_deref()
            .is_some_and(|target| target.starts_with(prefix))
        {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, prefix))
    }
    assert!(
        find(&node, "section-action:")
            .expect("header button")
            .state
            .disabled
    );
    click_at(&mut h, work.x1 - s2 - 10.0, header_y);
    assert_eq!(take(&mut h), None);
}

#[test]
fn a_row_menu_button_opens_the_menu_and_runs_no_action() {
    let asked = Rc::new(Cell2::new(Vec::<String>::new()));
    let seen = Rc::clone(&asked);
    let list = NavList::new(mailboxes())
        .item_menu(NavAction::new("more", Icon::MoreHorizontal, "More"))
        .on_context_menu(move |id, _, _| seen.borrow_mut().push(id.to_owned()));
    let mut h = unowned(list);
    let work = list_of(&h).row_rect("work").expect("work");
    let s2 = f64::from(Theme::dark().tokens.spacing.s2);
    click_at(&mut h, work.x1 - s2 - 10.0, work.center().y);
    assert_eq!(asked.borrow().as_slice(), ["work"]);
    assert_eq!(take(&mut h), None);
}

#[test]
fn bound_check_rename_and_delete_run_their_actions() {
    let list = NavList::new(vec![NavSection::new(
        "calendars",
        "Calendars",
        vec![
            NavItem::new("home", "Home").editable_label(),
            NavItem::new("work", "Work").checked(false),
        ],
    )])
    .on_check_action(bound())
    .on_rename_action(bound())
    .on_delete_action(
        tilo_ui_controls::widget::test_value_action_binding::<String>(
            tilo_actions::ParamType::Text,
        ),
    );
    let mut h = unowned(list);
    let work = list_of(&h).row_rect("work").expect("work");
    click_at(&mut h, work.center().x, work.center().y);
    assert_eq!(take(&mut h), Some(serde_json::json!(["work", true])));
    tilo_ui_base::widget::Widget::set_focus(
        &mut *h
            .root_mut::<tilo_ui_app::widget::Unattached<NavList>>()
            .0
            .test_list_mut(),
        true,
    );
    h.relayout_at((280, 360)).expect("layout");
    assert!(key(&mut h, Key::Named(NamedKey::Delete)));
    assert_eq!(take(&mut h), Some(serde_json::json!("work")));
    let bindings = tilo_ui_base::widget::controls::control_action_bindings(list_of(&h));
    assert!(
        bindings
            .iter()
            .any(|binding| binding.control_id.starts_with("key:")
                && matches!(
                    binding.kind,
                    tilo_ui_base::widget::ControlBindingKind::Action(_)
                )),
        "a bound check is the checkable row's control: {bindings:?}"
    );
}

/// A count means something wants attention: zero is no count, at both APIs a
/// destination takes one, and the chosen place reports only what it draws.
#[test]
fn a_zero_count_is_no_count() {
    assert!(NavItem::new("empty", "Empty").count(0).count.is_none());
    assert!(NavItem::new("empty", "Empty").live_count(0).count.is_none());

    let chosen = |item: NavItem| {
        NavList::new(vec![NavSection::untitled("top", vec![item])]).selected("inbox")
    };
    assert_eq!(
        chosen(NavItem::new("inbox", "Inbox").count(6)).selected_count(),
        Some(tilo_ui_app::widget::internals::nav_list::nav_row::NavCount::Neutral(6))
    );
    assert_eq!(
        chosen(NavItem::new("inbox", "Inbox").count(0)).selected_count(),
        None,
        "nothing wants attention, so the place draws no count"
    );
    assert_eq!(
        NavList::new(vec![NavSection::untitled(
            "top",
            vec![NavItem::new("inbox", "Inbox")]
        )])
        .selected("inbox")
        .selected_count(),
        None
    );
}

// USER REQUIREMENT: a place's own commands stand on the place (`ui.NavItem(menu: …)`, a
// category's `ui.NavSection(menu: …)`): a right click opens them where the row stands, and
// choosing one runs what the view bound, without the host's menu.
#[test]
fn a_rows_own_menu_opens_where_it_stands_and_runs_its_command() {
    use tilo_ui_app::widget::MenuItemProps;
    use tilo_ui_app::widget::attached::MenuPart;
    use tilo_ui_base::{component::Event, component::Fired, component::Intent};
    use winit::event::MouseButton;

    let queue = tilo_ui_base::Intents::<Fired>::default();
    let mut menus = std::collections::HashMap::new();
    menus.insert(
        "item:travel".to_owned(),
        vec![
            MenuPart::Item(MenuItemProps {
                label: "Rename".into(),
                choose: Event::View(Intent::new(&queue, "travel", "rename")),
                ..MenuItemProps::default()
            }),
            MenuPart::Separator,
            MenuPart::Item(MenuItemProps {
                label: "Delete".into(),
                destructive: true,
                choose: Event::View(Intent::new(&queue, "travel", "delete")),
                ..MenuItemProps::default()
            }),
        ],
    );
    let mut list = NavList::new(mailboxes());
    list.set_row_menus(&menus);
    let mut h = harness(list, Theme::dark());
    let travel = h.root::<NavList>().row_rect("travel").expect("travel");
    point(&mut h, travel.center().x, travel.center().y);
    press(&mut h, MouseButton::Right);

    let labels: Vec<String> = h
        .root::<NavList>()
        .test_list()
        .menu_owned()
        .expect("the row's menu opened")
        .items()
        .iter()
        .filter_map(|item| item.label().map(str::to_owned))
        .collect();
    assert_eq!(labels, ["Rename", "Delete"], "the parts the view placed");

    // Choosing a command runs what the view bound to it, and closes the menu.
    {
        let deleted = h
            .root_mut::<NavList>()
            .test_list_mut()
            .menu_owned_mut()
            .expect("the menu")
            .items()
            .len()
            - 1;
        h.root_mut::<NavList>()
            .test_list_mut()
            .menu_owned_mut()
            .expect("the menu")
            .click_item(deleted);
    }
    let ran: Vec<(String, String)> = queue
        .take()
        .into_iter()
        .map(|fired| (fired.key, fired.event))
        .collect();
    assert_eq!(
        ran,
        [("travel".to_owned(), "delete".to_owned())],
        "the command the view bound ran"
    );

    // A row the view gave no menu opens none, and the host is asked instead, as before.
    let asked = Rc::new(Cell2::new(Vec::new()));
    let seen = Rc::clone(&asked);
    let mut list = NavList::new(mailboxes())
        .on_context_menu(move |id, _, _| seen.borrow_mut().push(id.to_owned()));
    list.set_row_menus(&menus);
    let mut h = harness(list, Theme::dark());
    let inbox = h.root::<NavList>().row_rect("inbox").expect("inbox");
    point(&mut h, inbox.center().x, inbox.center().y);
    press(&mut h, MouseButton::Right);
    assert_eq!(
        asked.borrow().as_slice(),
        ["inbox"],
        "the host opens the menu of a row that places none"
    );
}

#[test]
fn a_section_action_is_pressed_at_the_input_s_target() {
    let seen = Rc::new(Cell2::new(Vec::<(String, String)>::new()));
    let log = Rc::clone(&seen);
    let list = NavList::new(mailboxes()).on_section_action(move |section, action| {
        log.borrow_mut()
            .push((section.to_owned(), action.to_owned()));
    });
    let mut h = harness(list, Theme::dark());
    h.set_interaction_environment(tilo_ui_base::InteractionEnvironment::TOUCH);
    let header = h
        .root::<NavList>()
        .row_rect("folders")
        .expect("folders header");
    let (target, painted) = {
        let nav = h.root::<NavList>();
        (
            nav.test_section_action_rect("section:folders", header)
                .expect("the header's action"),
            tilo_ui_app::widget::internals::nav_list::nav_row::nav_section_layout(
                &Theme::dark(),
                &tilo_ui_app::widget::internals::nav_list::nav_row::NavSectionFace::new(header, "")
                    .action(Icon::Plus),
            )
            .action
            .expect("the painted square"),
        )
    };
    let finger = f64::from(tilo_ui_base::InteractionEnvironment::TOUCH.minimum_target());
    assert!(
        painted.width() < finger && painted.height() < finger,
        "the square keeps its size: {painted:?}"
    );
    assert!(
        target.width() + 0.5 >= finger && target.height() + 0.5 >= finger,
        "a finger's target: {target:?}"
    );
    fn button(node: &tilo_ui_base::a11y::AccessNode) -> Option<&tilo_ui_base::a11y::AccessNode> {
        if node
            .action_target
            .as_deref()
            .is_some_and(|target| target.starts_with("section-action:"))
        {
            return Some(node);
        }
        node.children.iter().find_map(button)
    }
    let published = Widget::accessibility(h.root::<NavList>()).expect("published navigation");
    let bounds = button(&published)
        .expect("the header's button")
        .bounds
        .expect("the button publishes its target")
        .to_rect();
    assert!(
        bounds.width() + 0.5 >= finger && bounds.height() + 0.5 >= finger,
        "the button says where it is pressed: {bounds:?}"
    );
    // A finger presses it: a mouse's press would say the person took up a fine pointer, whose
    // targets are the squares they paint.
    h.tap_at(target.x0 + 2.0, target.center().y);
    assert_eq!(
        seen.borrow().as_slice(),
        [("folders".to_owned(), "new-folder".to_owned())]
    );
}

/// A pointer's hover tints the row over the theme's motion, then rests.
#[test]
fn a_hover_comes_in_over_the_theme_motion_and_then_rests() {
    use tilo_process_services::time::testing::with_monotonic_time;
    let items = (0..6)
        .map(|row| NavItem::new(format!("row-{row}"), format!("Row {row}")))
        .collect();
    let list = NavList::new(vec![NavSection::untitled("all", items)]);
    let mut h = harness(list, Theme::dark());
    let at = h
        .root::<NavList>()
        .row_rect("row-2")
        .expect("row 2 shown")
        .center();
    let t0 = tilo_process_services::time::now();
    with_monotonic_time(t0, || {
        tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
        h.dispatch_to_root(&tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y));
        h.poll_frame().expect("the frame paints");
        assert!(
            h.frame_schedule().needs_animation_frame,
            "the tint is part way in: the row asks the host for the next frame"
        );
    });
    let settled = t0 + tilo_process_services::time::Duration::from_millis(1_000);
    with_monotonic_time(settled, || {
        h.poll_frame().expect("the frame paints");
        assert!(
            !h.frame_schedule().needs_animation_frame,
            "the tint has arrived: the row rests and asks for no more frames"
        );
    });
}

/// A selected place is a visible lift on every ground a list stands on, in every theme.
#[test]
fn a_selected_row_lifts_visibly_on_every_ground() {
    use tilo_ui_base::{
        chrome::SELECTION_MIN_STEP, chrome::lightness_step, chrome::selection_tier_on,
    };
    for theme in [Theme::dark(), Theme::light(), Theme::high_contrast()] {
        let colors = &theme.tokens.colors;
        for (name, ground) in [
            ("content", colors.surfaces.content),
            ("sidebar", colors.surfaces.sidebar),
            ("raised", colors.surfaces.raised),
        ] {
            let local = theme.on_ground(ground);
            let lift = selection_tier_on(
                &local,
                tilo_ui_base::chrome::SelectionState::active(true),
                ground,
            )
            .fill;
            assert!(
                lightness_step(lift, ground) >= SELECTION_MIN_STEP,
                "{} {name}",
                theme.name
            );
        }
    }
}

/// A text action `name` of its own, so each control's press is told apart from the others'.
fn named(name: &str) -> tilo_actions::ActionBinding<String> {
    use tilo_actions::{
        ActionParam, ActionSpec, EncodedAction, OperationKind, ParamType, ResourceSpec,
    };
    let spec = ActionSpec::typed_operation(
        name,
        name,
        "value",
        OperationKind::Effect,
        "test.nav.value",
        vec![ActionParam::required("value", ParamType::Text, "Value")],
        |_| EncodedAction::encode_operation("test.nav.value", &()).unwrap(),
    );
    let resource = ResourceSpec::new("test:nav", "test", "Places").with_action(spec.clone());
    tilo_actions::ActionBinding::new(&resource, &spec, |value: String| {
        serde_json::Map::from_iter([("value".to_owned(), serde_json::json!(value))])
    })
    .unwrap()
}

/// A press reaches the one control of the row it lands on: the row's button, or its section
/// header's; never both, and neither from the row's body or the header's title.
#[test]
fn a_press_reaches_only_the_row_control_it_lands_on() {
    let list = NavList::new(mailboxes())
        .item_action(
            NavAction::new("archive", Icon::Archive, "Archive"),
            named("archive"),
        )
        .section_action("new-folder", named("new_folder"));
    let mut h = unowned(list);
    let reached = |h: &Driver, x: f64, y: f64| {
        tilo_ui_base::widget::controls::bound_actions_at(list_of(h), Point::new(x, y)).map(
            |actions| {
                actions
                    .iter()
                    .map(|address| address.action.clone())
                    .collect::<Vec<_>>()
            },
        )
    };
    let work = list_of(&h).row_rect("work").expect("work");
    let s2 = f64::from(Theme::dark().tokens.spacing.s2);
    let header_y = work.y0
        - tilo_ui_app::widget::internals::nav_list::nav_row::nav_row_height(&Theme::dark()) / 2.0;
    // The row's button shows under the pointer.
    point(&mut h, work.x1 - s2 - 10.0, work.center().y);
    h.relayout_at((280, 360)).expect("layout");
    assert_eq!(
        reached(&h, work.x1 - s2 - 10.0, work.center().y),
        Some(vec!["archive".to_owned()])
    );
    assert_eq!(
        reached(&h, work.x1 - s2 - 10.0, header_y),
        Some(vec!["new_folder".to_owned()])
    );
    // The row's body chooses no bound place and the header only folds: neither reaches a button.
    assert_eq!(reached(&h, work.x0 + 40.0, work.center().y), None);
    assert_eq!(reached(&h, work.x0 + 40.0, header_y), None);
    // A real click on the button runs the one action it reached.
    click_at(&mut h, work.x1 - s2 - 10.0, work.center().y);
    assert_eq!(take(&mut h), Some(serde_json::json!("work")));
    assert_eq!(take(&mut h), None);
}

/// Enter on the list runs the place the keyboard is on: the chosen place's action, never the
/// section's add beside it nor another place's; a place bound to nothing runs none.
#[test]
fn enter_reaches_only_the_place_the_keyboard_is_on() {
    let open = published("res-inbox", "open");
    let list = places(
        tilo_ui_base::component::Event::Action(tilo_ui_controls::Bind::bound(open)),
        Some(tilo_ui_base::component::OfferedAction {
            label: "New project".into(),
            run: tilo_ui_base::component::Event::Action(tilo_ui_controls::Bind::bound(published(
                "res-project",
                "new_project",
            ))),
            ..tilo_ui_base::component::OfferedAction::default()
        }),
    );
    let mut h = unowned(list);
    h.root_mut::<tilo_ui_app::widget::Unattached<NavList>>()
        .0
        .test_inner_focus();
    h.relayout_at((280, 360)).expect("layout");
    let focused = |h: &Driver| {
        tilo_ui_base::widget::controls::focused_action_addresses(
            list_of(h),
            tilo_ui_base::widget::controls::ActivationKey::Enter,
        )
        .into_iter()
        .map(|address| address.action)
        .collect::<Vec<_>>()
    };
    let at = |h: &Driver| list_of(h).test_list().focused_key().cloned();
    for _ in 0..4 {
        if at(&h).as_deref() == Some("item:inbox") {
            break;
        }
        key(&mut h, Key::Named(NamedKey::ArrowDown));
    }
    assert_eq!(
        at(&h).as_deref(),
        Some("item:inbox"),
        "the arrows reach the inbox"
    );
    assert_eq!(focused(&h), ["open"]);
    key(&mut h, Key::Named(NamedKey::ArrowDown));
    assert_eq!(at(&h).as_deref(), Some("item:sent"));
    assert_eq!(focused(&h), Vec::<String>::new());
}
