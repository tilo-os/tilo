use super::*;
use taffy::{Size, Style};
use tilo_ui_app::widget::{FilterCount, Filterable};
use tilo_ui_base::component::Described;

fn labelled(id: &'static str, label: &str, icon: Icon) -> Element {
    Box::new(Button::new(id, label).with_icon(icon).on_open(|| {}))
}

fn icon(id: &'static str, icon: Icon, name: &str) -> Element {
    Box::new(Button::icon_only(id, icon, name).on_open(|| {}))
}

fn part_rect(h: &Driver, part: Part) -> Rect {
    h.root::<NavShell>()
        .test_part(part)
        .map_or(Rect::ZERO, Widget::get_rect)
}

fn exposed_ids(h: &Driver) -> Vec<String> {
    h.root::<NavShell>()
        .children()
        .iter()
        .filter_map(|child| child.test_id().map(str::to_owned))
        .collect()
}

fn titled_content(actions: Vec<Element>) -> NavShell {
    NavShell::new()
        .content(TestLeaf::fill("content").boxed().0)
        .content_header("Quarterly planning: first draft", actions)
}

tilo_test_env::scenario! {
    fn a_header_row_gives_its_title_and_actions_the_area_they_need;


    // The bar follows the actions it is given in place: a window that shows something else shows
    // its actions from the first layout that sees them, each placed, never the ones before.
    phase a_header_takes_new_actions_in_place;
    {
        let shell = NavShell::new()
            .overview(TestLeaf::fill("overview").boxed().0)
            .overview_header(
                "Inbox",
                vec![
                    labelled("one", "One", Icon::Plus),
                    icon("two", Icon::Send, "Two"),
                ],
            );
        let mut h = harness(shell, 1024, 700, Theme::dark());
        settle(&mut h, 1024, 700);
        assert!(
            (0..2).all(|i| part_rect(&h, Part::Action(Column::Overview, i)).width() > 0.0),
            "the window's own actions stand in its bar"
        );
        let next = vec![
            icon("three", Icon::Send, "Three"),
            labelled("four", "Four", Icon::Plus),
            Box::new(Button::new("five", "Five").in_menu().on_open(|| {})) as Element,
            Box::new(Button::new("six", "Six").in_menu().on_open(|| {})) as Element,
        ];
        {
            let mut shell = h.root_mut::<NavShell>();
            let views = shell
                .part_views("overview_actions")
                .expect("the shell changes its header's actions in place");
            for index in (0..views.len()).rev() {
                views.remove(index);
            }
            for (index, view) in next.into_iter().enumerate() {
                views.insert(index, view);
            }
        }
        settle(&mut h, 1024, 700);
        for i in 0..2 {
            assert!(
                part_rect(&h, Part::Action(Column::Overview, i)).width() > 0.0,
                "action {i} of the new set stands in the bar"
            );
        }
        assert_eq!(
            h.root::<NavShell>()
                .test_part(Part::Action(Column::Overview, 0))
                .and_then(Widget::accessibility)
                .and_then(|node| node.name)
                .as_deref(),
            Some("Three"),
            "the bar shows what arrived, not what it showed"
        );
        // What the bar keeps in its closed More menu is named by that button's tree, so a
        // reader, an agent and a press by name reach a control the row gave no room: the
        // window bar's own item says what the row could not fit, wherever the row is.
        let names: Vec<_> = h
            .controls()
            .into_iter()
            .filter_map(|control| control.name)
            .collect();
        assert!(
            names.iter().any(|name| name == "Three")
                && names.iter().any(|name| name == "Five" || name == "Six"),
            "the closed menu's actions are named behind the bar's More: {names:?}"
        );
        // The "…" itself is one of the window's controls: a reader, a walk and an agent press it
        // to open the menu, wherever its composition draws the button. A walk presses it by its
        // stable key, never by its name, since a page draws "…" buttons of its own inside.
        let more = tilo_ui_base::i18n::widget_text("window-toolbar-more");
        assert!(
            h.controls()
                .iter()
                .any(|control| control.name.as_deref() == Some(more.as_str())),
            "the bar's More is named \"More actions\": {:?}",
            h.controls()
                .iter()
                .map(|control| &control.name)
                .collect::<Vec<_>>()
        );
        let tree = h.a11y_nodes();
        assert!(
            tree.iter()
                .any(|(_, node)| node.author_id() == Some("nav-more-open:overview")),
            "the bar's More keeps its stable key: {:?}",
            tree.iter()
                .filter_map(|(_, node)| node.author_id())
                .collect::<Vec<_>>()
        );
    }

    phase every_column_title_changes_in_place_and_a_bound_title_follows_its_state;
    {
        let title = LocalState::new("Inbox".to_owned());
        let shell = NavShell::new()
            .sidebar(TestLeaf::fill("sidebar").boxed().0)
            .content(TestLeaf::fill("content").boxed().0)
            .inspector(TestLeaf::fill("inspector").boxed().0)
            .content_header_bound(&title, Vec::new())
            .overview_count(3);
        let mut h = harness(shell, 1400, 800, Theme::dark());
        settle(&mut h, 1400, 800);
        let heading = |h: &Driver, column: Column| {
            h.root::<NavShell>()
                .test_part(Part::Title(column))
                .and_then(Widget::accessibility)
                .filter(|_| {
                    h.root::<NavShell>()
                        .test_laid_out_parts()
                        .contains(&Part::Title(column))
                })
                .and_then(|node| node.name)
        };
        assert_eq!(heading(&h, Column::Content).as_deref(), Some("Inbox"));
        h.root_mut::<NavShell>().set_sidebar_title("Mail");
        h.root_mut::<NavShell>().set_inspector_title("Details");
        h.root_mut::<NavShell>().set_content_count(Some(12));
        title.set("Archive".to_owned());
        let doc = automerge::AutoCommit::new();
        h.root_mut::<NavShell>().sync(&doc, &automerge::ROOT);
        settle(&mut h, 1400, 800);
        assert_eq!(heading(&h, Column::Sidebar).as_deref(), Some("Mail"));
        assert_eq!(heading(&h, Column::Inspector).as_deref(), Some("Details"));
        assert_eq!(heading(&h, Column::Content).as_deref(), Some("Archive"));
        let count = h
            .root::<NavShell>()
            .test_part(Part::Title(Column::Content))
            .and_then(Widget::accessibility)
            .and_then(|node| node.value);
        assert_eq!(
            count.as_deref(),
            Some("12"),
            "the count reads after the title"
        );
    }



    // The row's order of giving way: a secondary action's label gives way for its icon, then what
    // else stands in the row for the menu's API, and only then is the title cut. The app's primary
    // action keeps its words and never leaves the row, so the title makes room for them; a
    // secondary label standing while the title is cut is the fault.
    phase a_title_is_cut_only_once_its_actions_have_given_what_they_can;
    {
        let theme = Theme::dark();
        let title = "Launch plan for the autumn release";
        let needs = |title: &str| {
            let (w, _) =
                test_measure_title(&mut TextRenderer::new(), &theme, title, None);
            w
        };
        let actions = || {
            vec![
                icon("sort", Icon::ArrowUpDown, "Sort"),
                Box::new(
                    Button::new("new", "New note")
                        .with_icon(Icon::Plus)
                        .role(tilo_ui_app::widget::ButtonRole::Primary)
                        .on_open(|| {}),
                ) as Element,
                labelled("pin", "Pin", Icon::Pin),
                Box::new(
                    Button::new("delete", "Delete note")
                        .with_icon(Icon::Trash2)
                        .in_menu()
                        .on_open(|| {}),
                ) as Element,
            ]
        };
        // Every row width, in the words of two languages: the title is never cut while a label
        // stands in the row that could be an icon, and the primary action is never missing.
        for width in [1024, 700, 560, 460, 380, 300, 240, 200] {
            for title in [
                title,
                "Sammelplan für die Herbstausgabe und alles, was er trägt",
            ] {
                let mut h = harness(
                    NavShell::new()
                        .content(TestLeaf::fill("content").boxed().0)
                        .content_header(title, actions()),
                    width,
                    700,
                    theme.clone(),
                );
                settle(&mut h, width, 700);
                let shown = part_rect(&h, Part::Title(Column::Content));
                let primary = part_rect(&h, Part::Action(Column::Content, 1));
                assert!(
                    primary.width() > 0.0,
                    "at {width} the primary action left the row ({primary:?})"
                );
                let edge = h.root::<NavShell>().get_rect().x1;
                for part in (0..4)
                    .map(|i| Part::Action(Column::Content, i))
                    .chain([Part::More(Column::Content)])
                {
                    let placed = part_rect(&h, part);
                    assert!(
                        placed.x1 <= edge + 0.5,
                        "at {width} {part:?} runs past the row: {placed:?} beside {edge:.0}"
                    );
                }
                let cut = shown.width() + 1.0 < needs(title);
                if cut {
                    let shell = h.root::<NavShell>();
                    let labelled = (0..shell.test_shown_actions(Column::Content)).any(|i| {
                        shell
                            .test_part(Part::Action(Column::Content, i))
                            .and_then(|action| button_of(action))
                            .is_some_and(|button| {
                                button.shrinks_to_icon()
                                    && !button.is_shown_compact()
                                    && !button.is_primary()
                            })
                    });
                    assert!(
                        !labelled,
                        "at {width} {title:?} is cut to {:.0} of {:.0} while a label stands in the row",
                        shown.width(),
                        needs(title)
                    );
                }
            }
        }
    }





    // A list offers its actions again as what it shows changes: the row takes the ones it is
    // handed now. The app's primary action is no label the row may drop for its icon, even when
    // it arrives with one: it keeps its words, and the title keeps the room it had.
    phase a_row_keeps_the_primarys_words_when_its_actions_are_offered_again;
    {
        let theme = Theme::dark();
        let title = "Quarterly planning for the autumn release, and the review after it";
        let primary = |icon: Option<Icon>| {
            let button = Button::new("new", "New note")
                .role(tilo_ui_app::widget::ButtonRole::Primary)
                .on_open(|| {});
            Box::new(match icon {
                Some(icon) => button.with_icon(icon),
                None => button,
            }) as Element
        };
        let shell = NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .content_header(
                title,
                vec![labelled("pin", "Pin to the top", Icon::Pin), primary(None)],
            );
        let mut h = harness(shell, 560, 700, theme);
        settle(&mut h, 560, 700);
        let stood = part_rect(&h, Part::Action(Column::Content, 1));
        assert!(
            stood.width() > stood.height() * 1.5,
            "an action with no icon to give up stands labelled ({stood:?})"
        );

        h.root_mut::<NavShell>().set_content_header(
            title,
            vec![
                labelled("pin", "Pin to the top", Icon::Pin),
                primary(Some(Icon::Plus)),
            ],
        );
        settle(&mut h, 560, 700);
        let action = part_rect(&h, Part::Action(Column::Content, 1));
        assert!(
            action.width() > action.height() * 1.5,
            "the primary keeps its words when its actions are offered again ({action:?})"
        );
    }

    // Labelled buttons collapse to their icons when the row is short; then
    // the rest move into the More menu, and choosing one there runs it.
    phase actions_collapse_to_icons_then_overflow_into_more;
    {
        let deleted = SharedRc::new(Cell::new(false));
        let actions = || {
            let deleted = SharedRc::clone(&deleted);
            vec![
                labelled("reply", "Reply to everyone", Icon::Reply),
                labelled("forward", "Forward", Icon::Send),
                labelled("archive", "Archive", Icon::Archive),
                Box::new(
                    Button::new("delete", "Delete message")
                        .with_icon(Icon::Trash2)
                        .on_open(move || deleted.set(true)),
                ) as Element,
            ]
        };
        let mut h = harness(titled_content(actions()), 1400, 700, Theme::dark());
        settle(&mut h, 1400, 700);
        let wide = part_rect(&h, Part::Action(Column::Content, 0));
        assert!(wide.width() > wide.height() * 1.5, "a labelled button");
        assert!(part_rect(&h, Part::More(Column::Content)).width() <= 0.0);

        let mut h = harness(titled_content(actions()), 640, 700, Theme::dark());
        settle(&mut h, 640, 700);
        let compact = part_rect(&h, Part::Action(Column::Content, 0));
        assert!(
            (compact.width() - compact.height()).abs() < 1.0,
            "an icon-only square ({compact:?})"
        );
        let reply = h
            .root::<NavShell>()
            .test_part(Part::Action(Column::Content, 0))
            .and_then(Widget::accessibility)
            .and_then(|node| node.name);
        assert_eq!(
            reply.as_deref(),
            Some("Reply to everyone"),
            "the label stays its name"
        );

        let mut h = harness(titled_content(actions()), 220, 700, Theme::dark());
        settle(&mut h, 220, 700);
        let shown = h.root::<NavShell>().test_shown_actions(Column::Content);
        assert!(shown < 4, "{shown}");
        let more = part_rect(&h, Part::More(Column::Content));
        assert!(more.width() > 0.0 && more.x1 <= 220.0);
        assert!(
            h.root::<NavShell>()
                .test_part_hidden(Part::Action(Column::Content, 3)),
            "an action in the menu is not in the row"
        );
        assert!(
            h.root::<NavShell>()
                .test_exposed_parts()
                .contains(&Part::More(Column::Content))
        );
        h.click_at(more.center().x, more.center().y);
        settle(&mut h, 220, 700);
        let doc = automerge::AutoCommit::new();
        h.root_mut::<NavShell>().sync(&doc, &automerge::ROOT);
        let labels = at(h.root::<NavShell>().test_headers(), Column::Content)
            .more
            .menu_labels();
        assert_eq!(labels.last().map(String::as_str), Some("Delete message"));
        let row = labels.len() - 1;
        at_mut(h.root_mut::<NavShell>().test_headers_mut(), Column::Content)
            .more
            .choose(row);
        h.send(&tilo_ui_base::synthetic_input::cursor_moved(10.0, 300.0));
        assert!(deleted.get(), "the chosen action ran through its api");
    }

    // A view switcher the app hosts in its row stands at its choices' whole width: the buttons
    // beside it give way first, shrinking to their icons; then the switcher takes the line under
    // the row; and where that line cannot hold it either, its choices wait in the row's menu.
    phase a_control_in_the_row_keeps_its_place_as_the_buttons_give_way;
    {
        let chosen = SharedRc::new(Cell::new(None));
        let sorted = SharedRc::new(Cell::new(false));
        let actions = || {
            let chosen = SharedRc::clone(&chosen);
            let sorted = SharedRc::clone(&sorted);
            vec![
                labelled("add", "Add a book", Icon::FilePlus),
                Box::new(
                    Button::new("sort", "Sort")
                        .with_icon(Icon::ArrowDownWideNarrow)
                        .with_menu(vec![MenuItem::action("By title", move || sorted.set(true))]),
                ) as Element,
                labelled("hide", "Hide finished", Icon::EyeOff),
                Box::new(
                    ToggleGroup::new(
                        vec![
                            Segment::new("Shelf"),
                            Segment::new("Settings"),
                            Segment::new("Found online"),
                        ],
                        usize::MAX,
                    )
                    .with_accessible_name("What the library shows")
                    .on_choose("showing", move |index| chosen.set(Some(index))),
                ) as Element,
            ]
        };
        let switcher_of = |h: &Driver| {
            part_rect(h, Part::Action(Column::Content, 3))
        };
        let mut h = harness(titled_content(actions()), 1280, 700, Theme::dark());
        settle(&mut h, 1280, 700);
        assert!(
            switcher_of(&h).width() > switcher_of(&h).height() * 3.0,
            "the switcher stands in the row as its choices"
        );
        assert!(
            part_rect(&h, Part::More(Column::Content)).width() <= 0.0,
            "nothing is behind the row's menu"
        );

        let mut h = harness(titled_content(actions()), 660, 700, Theme::dark());
        settle(&mut h, 660, 700);
        let switcher = switcher_of(&h);
        assert!(
            switcher.width() > switcher.height(),
            "the switcher keeps its place in a narrow row ({switcher:?})"
        );
        let shown = h.root::<NavShell>().test_shown_actions(Column::Content);
        assert_eq!(
            shown, 4,
            "the row gave its buttons' labels up before it gave up the switcher"
        );
        let add = part_rect(&h, Part::Action(Column::Content, 0));
        assert!(
            (add.width() - add.height()).abs() < 1.0,
            "a button gave its label up instead ({add:?})"
        );

        // A phone's row has no room for the switcher's whole choices beside its title: the
        // switcher stands on the line under the row at their whole width, never folded into a
        // picker that shows only the choice it has, and the row keeps its title and its buttons.
        let folded = |h: &Driver| {
            h.root::<NavShell>()
                .test_part(Part::Action(Column::Content, 3))
                .and_then(Widget::as_any)
                .and_then(|any| any.downcast_ref::<ToggleGroup>())
                .map(ToggleGroup::is_folded)
        };
        let mut h = harness(titled_content(actions()), 420, 700, Theme::dark());
        settle(&mut h, 420, 700);
        let on_line = switcher_of(&h);
        let add = part_rect(&h, Part::Action(Column::Content, 0));
        assert!(
            on_line.y0 >= add.y1 - 0.5,
            "the switcher stands on the line under the row: {on_line:?} under {add:?}"
        );
        assert_eq!(folded(&h), Some(false), "the switcher shows every choice");
        assert!(
            on_line.width() >= switcher.width() - 0.5,
            "the switcher stands at its choices' whole width ({on_line:?})"
        );
        assert_eq!(
            h.root::<NavShell>().test_shown_actions(Column::Content),
            4,
            "the row keeps its buttons at their icons"
        );
        h.perform_semantic_named("Settings", None, &tilo_ui_base::a11y::Action::Activate)
            .expect("the switcher offers its choice");
        assert_eq!(
            chosen.get(),
            Some(1),
            "the switcher's choice switches what the window shows"
        );

        // Narrower still, the line cannot hold the switcher's whole choices: they wait in the
        // row's menu, which stands for them, with the buttons the row cannot hold beside its
        // title. Nothing stands cut, and the title keeps its words.
        let shelf = |actions: Vec<Element>| {
            NavShell::new()
                .content(TestLeaf::fill("content").boxed().0)
                .content_header("Books", actions)
        };
        let mut h = harness(shelf(actions()), 260, 700, Theme::dark());
        settle(&mut h, 260, 700);
        assert_eq!(
            switcher_of(&h),
            Rect::ZERO,
            "the switcher stands nowhere but in the menu"
        );
        assert!(
            part_rect(&h, Part::Title(Column::Content)).width() > 0.0,
            "the title keeps its words"
        );
        let more = part_rect(&h, Part::More(Column::Content));
        assert!(
            more.width() > 0.0 && more.x1 <= 260.0,
            "the row's menu stands for the switcher's choices: {more:?}"
        );
        let menu = h
            .a11y_node_named("More actions")
            .expect("the row keeps its one menu");
        h.perform_a11y_action(menu, &tilo_ui_base::a11y::Action::Activate)
            .expect("the row's menu opens");
        settle(&mut h, 260, 700);
        let found = h
            .a11y_node_named("Found online")
            .expect("the menu names every choice of the switcher");
        h.perform_a11y_action(found, &tilo_ui_base::a11y::Action::Activate)
            .expect("choosing the view shows it");
        settle(&mut h, 260, 700);
        assert_eq!(
            chosen.get(),
            Some(2),
            "the menu's choice switches what the window shows"
        );

        // A button that opens a menu folds into the row's menu as a row that opens the same
        // rows, and choosing one there runs what it runs under the button. A row too narrow for
        // it beside the title and the menu folds it.
        let mut h = harness(shelf(actions()), 200, 700, Theme::dark());
        settle(&mut h, 200, 700);
        assert!(
            h.root::<NavShell>()
                .test_part_hidden(Part::Action(Column::Content, 1)),
            "the sort button waits in the row's menu"
        );
        let menu = h
            .a11y_node_named("More actions")
            .expect("the row keeps its one menu");
        h.perform_a11y_action(menu, &tilo_ui_base::a11y::Action::Activate)
            .expect("the row's menu opens");
        settle(&mut h, 200, 700);
        let sort = h
            .a11y_node_named("Sort")
            .expect("the menu names the sort button");
        h.perform_a11y_action(sort, &tilo_ui_base::a11y::Action::Activate)
            .expect("the sort row opens its rows");
        settle(&mut h, 200, 700);
        let by_title = h
            .a11y_node_named("By title")
            .expect("the sort row opens the button's own rows");
        h.perform_a11y_action(by_title, &tilo_ui_base::a11y::Action::Activate)
            .expect("the row runs");
        settle(&mut h, 200, 700);
        assert!(sorted.get(), "the folded row ran what the button's row runs");
    }

    // The window's view switch and its primary action: the primary keeps its words and the switch
    // keeps its whole width. Where the row cannot hold everything, the primary takes the line
    // under the row first, and the switch joins it there; where that line cannot hold the
    // switch's whole choices beside the primary, the switch keeps the line and the primary goes
    // back to the row at its icon. The switch is never folded.
    phase a_view_switch_stands_under_the_row_the_primary_action_needs;
    {
        let actions = |words: &str| {
            vec![
                Box::new(
                    Button::new("add", words)
                        .with_icon(Icon::FilePlus)
                        .role(ButtonRole::Primary)
                        .on_open(|| {}),
                ) as Element,
                Box::new(ViewTabs::new(
                    vec![Segment::new("List"), Segment::new("Board")],
                    0,
                )) as Element,
            ]
        };
        let mut h = harness(titled_content(actions("Add a book")), 390, 700, Theme::dark());
        settle(&mut h, 390, 700);
        let title = part_rect(&h, Part::Title(Column::Content));
        let primary = part_rect(&h, Part::Action(Column::Content, 0));
        let tabs = part_rect(&h, Part::Action(Column::Content, 1));
        assert!(title.width() > 0.0, "the title keeps its words");
        assert!(
            primary.width() > primary.height() * 1.5,
            "the primary action keeps its words: {primary:?}"
        );
        assert!(
            primary.y0 >= title.y1 - 0.5 && tabs.y0 >= title.y1 - 0.5,
            "the primary and the switch stand on the line under the row: {primary:?}, {tabs:?}"
        );
        assert!(
            tabs.x1 <= primary.x0 + 0.5,
            "the view switch and the primary never cover each other: {primary:?}, {tabs:?}"
        );
        assert!(
            tabs.width() > tabs.height(),
            "the view switch keeps its whole width: {tabs:?}"
        );

        // A primary whose words leave the line no room for the switch's choices: the switch
        // keeps the line to itself, whole, and the primary stands in the row at its icon, still
        // named by its words.
        let long = "Add a book to this library of books";
        let mut h = harness(titled_content(actions(long)), 390, 700, Theme::dark());
        settle(&mut h, 390, 700);
        let primary = part_rect(&h, Part::Action(Column::Content, 0));
        let tabs = part_rect(&h, Part::Action(Column::Content, 1));
        assert!(
            (primary.width() - primary.height()).abs() < 1.0,
            "the primary stands at its icon: {primary:?}"
        );
        assert!(
            tabs.y0 >= primary.y1 - 0.5 && tabs.width() > tabs.height(),
            "the switch stands whole on the line under the row: {primary:?}, {tabs:?}"
        );
        let name = h
            .root::<NavShell>()
            .test_part(Part::Action(Column::Content, 0))
            .and_then(Widget::accessibility)
            .and_then(|node| node.name);
        assert_eq!(name.as_deref(), Some(long), "the primary's words stay its name");

        // A row with the room holds both on its one line: the switch is not sent below it.
        let mut wide = harness(titled_content(actions(long)), 1280, 800, Theme::dark());
        settle(&mut wide, 1280, 800);
        let primary = part_rect(&wide, Part::Action(Column::Content, 0));
        let tabs = part_rect(&wide, Part::Action(Column::Content, 1));
        assert!(
            tabs.center().y >= primary.y0 - 0.5 && tabs.center().y <= primary.y1 + 0.5,
            "a row with the room stands the view switch beside the primary: {primary:?}, {tabs:?}"
        );
        assert!(
            tabs.width() > tabs.height(),
            "the view switch keeps its whole width beside the primary: {tabs:?}"
        );
    }

    // A row that cannot hold its switch beside the primary, but holds the primary's words with
    // its title: the switch keeps the line under the row to itself, and the primary stays in the
    // row with its words rather than folding to its icon where the row has room for them.
    phase a_rows_switch_takes_the_line_and_the_primary_keeps_its_words;
    {
        let actions = || {
            vec![
                Box::new(
                    Button::new("add", "Add a book")
                        .with_icon(Icon::FilePlus)
                        .role(ButtonRole::Primary)
                        .on_open(|| {}),
                ) as Element,
                Box::new(ViewTabs::new(
                    vec![
                        Segment::new("Shelf"),
                        Segment::new("Settings"),
                        Segment::new("Found online"),
                        Segment::new("Sort"),
                        Segment::new("Unread"),
                    ],
                    0,
                )) as Element,
            ]
        };
        let mut h = harness(
            NavShell::new()
                .sidebar(TestLeaf::fill("sidebar").boxed().0)
                .content(TestLeaf::fill("content").boxed().0)
                .content_header("Books", actions()),
            629,
            636,
            Theme::light(),
        );
        settle(&mut h, 629, 636);
        let primary = part_rect(&h, Part::Action(Column::Content, 0));
        let tabs = part_rect(&h, Part::Action(Column::Content, 1));
        assert!(
            tabs.y0 >= primary.y1 - 0.5,
            "the switch takes the line under the row: {tabs:?} under {primary:?}"
        );
        assert!(
            primary.width() > primary.height() * 1.5,
            "the primary keeps its words where the row holds them: {primary:?}"
        );
        assert!(
            primary.y0 < tabs.y0 - 0.5,
            "the primary stands in the row, above the switch's line: {primary:?}, {tabs:?}"
        );
    }

    // Where the row's menu stands on the view switch's line, there is one overflow: the menu
    // names the views the switch could not hold whole at its top, and choosing one shows it.
    phase a_rows_menu_and_the_switch_name_their_overflow_once;
    {
        let shell = NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .content_header(
                "Launch plan",
                vec![
                    Box::new(
                        Button::new("add", "Add a new task")
                            .role(ButtonRole::Primary)
                            .on_open(|| {}),
                    ) as Element,
                    labelled("pin", "Pin to the top", Icon::Pin),
                    labelled("sort", "Sort", Icon::ArrowUpDown),
                    Box::new(Spacer::fixed(60.0)) as Element,
                    Box::new(ViewTabs::new(
                        vec![
                            Segment::new("List"),
                            Segment::new("Board"),
                            Segment::new("Threads"),
                        ],
                        0,
                    )) as Element,
                ],
            );
        let mut h = harness(shell, 240, 600, Theme::dark());
        settle(&mut h, 240, 600);
        let more = part_rect(&h, Part::More(Column::Content));
        assert!(
            more.width() > 0.0,
            "the row keeps its menu for the actions it cannot hold: {more:?}"
        );
        let menu = h
            .a11y_node_named("More actions")
            .expect("the row keeps its one menu");
        h.perform_a11y_action(
            menu,
            &tilo_ui_base::a11y::Action::Activate,
        )
        .expect("the row's menu opens");
        settle(&mut h, 240, 600);
        // The menu names the views the switch could not hold whole, and choosing one shows it.
        let board = h
            .a11y_node_named("Board")
            .expect("the row's menu names the views its line could not hold whole");
        h.perform_a11y_action(board, &tilo_ui_base::a11y::Action::Activate)
            .expect("choosing the view shows it");
        settle(&mut h, 240, 600);
        fn switch_in(widget: &dyn Widget) -> Option<usize> {
            if let Some(tabs) = widget
                .as_any()
                .and_then(|any| any.downcast_ref::<ViewTabs>())
            {
                return Some(tilo_ui_base::widget::Decorator::inner(tabs).selected());
            }
            widget.children().into_iter().find_map(switch_in)
        }
        assert_eq!(
            switch_in(h.root_widget()),
            Some(1),
            "the view the menu chose is the one the switch shows"
        );
    }
}

tilo_test_env::scenario! {
    fn drawers_bindings_and_typed_access_serve_the_app;

    // A bound Back and a bound title ask for an idle sync only once what they
    // follow moved, and the sync that shows it settles them again: a shell
    // with nothing to change keeps its window's event loop asleep.
    // The content's Back follows the app's page stack; the shell draws the
    // chip, and a press pops the stack.
    phase back_follows_the_apps_page_stack;
    {
        let pages = LocalState::new(tilo_ui_base::NavStack::new("dashboard"));
        let shell = NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .content_header("Dashboard", Vec::new())
            .with_back(&pages);
        let mut h = harness(shell, 1024, 700, Theme::dark());
        settle(&mut h, 1024, 700);
        assert_eq!(geometry(&h).back, Rect::ZERO, "the root has no Back");

        pages.update(|stack| stack.push("queue"));
        let doc = automerge::AutoCommit::new();
        h.root_mut::<NavShell>().sync(&doc, &automerge::ROOT);
        settle(&mut h, 1024, 700);
        let g = geometry(&h);
        assert!(g.back.width() > 0.0, "a page pushed: Back shows");
        assert_eq!(g.test_back_column(), Some(Column::Content));
        assert!(part_rect(&h, Part::Title(Column::Content)).x0 >= g.back.x1);

        assert!(h.root_mut::<NavShell>().back());
        assert_eq!(pages.with(|stack| *stack.current()), "dashboard");
        settle(&mut h, 1024, 700);
        assert_eq!(geometry(&h).back, Rect::ZERO);

        let pages = LocalState::new(tilo_ui_base::NavStack::new("watch"));
        pages.update(|stack| stack.push("creator"));
        let shell = NavShell::new()
            .sidebar(TestLeaf::fill("sidebar").boxed().0)
            .content(TestLeaf::fill("content").boxed().0)
            .with_back(&pages)
            .with_sidebar_hidden();
        let mut h = harness(shell, 1280, 800, Theme::dark());
        settle(&mut h, 1280, 800);
        let g = geometry(&h);
        assert!(g.back.width() > 0.0, "Back leads: {g:?}");
        assert!(g.toggle.width() > 0.0 && g.toggle.x0 >= g.back.x1, "the sidebar remains available beside Back");
        assert!(h.root_mut::<NavShell>().back());
        settle(&mut h, 1280, 800);
        let g = geometry(&h);
        assert!(
            g.toggle.width() > 0.0 && g.back == Rect::ZERO,
            "the first page keeps only the toggle"
        );
    }

    // Beside an open drawer the other columns stay laid out, painted and live:
    // a drawer is not modal. It opens under the header row, which stays live.
    phase an_open_drawer_leaves_the_window_live_beside_it;
    {
        let mut h = harness(
            mail_shell().content_kind(ContentKind::Document),
            800,
            600,
            Theme::dark(),
        );
        h.root_mut::<NavShell>()
            .set_history_control(Some(HistoryControl::Closed));
        settle(&mut h, 800, 600);
        let before = child_rect(&h, "content").expect("content laid out");
        h.root_mut::<NavShell>().open_sidebar();
        settle(&mut h, 800, 600);
        let g = geometry(&h);
        assert_eq!(g.sidebar, SidebarPlacement::Drawer);
        assert!(
            g.sidebar_column.y0 >= g.header_height,
            "under the header row"
        );
        let shell = h.root::<NavShell>();
        assert!(shell.test_laid_out_parts().contains(&Part::Body(Column::Content)));
        assert_eq!(
            shell
                .test_part(Part::Body(Column::Content))
                .map(Widget::get_rect),
            Some(before),
            "the content keeps its place beside the drawer"
        );
        let ids = exposed_ids(&h);
        assert!(ids.contains(&"content".to_owned()), "not inert: {ids:?}");
        assert!(
            ids.contains(&"nav-shell-history".to_owned()),
            "History stays reachable"
        );
        assert!(ids.contains(&"sidebar".to_owned()));
    }

    // The inspector keeps the choice made for its size class while the app
    // takes it away and gives it back.
    phase the_inspector_remembers_its_choice_across_removal;
    {
        let shell = NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .inspector(TestLeaf::fill("inspector").boxed().0);
        let mut h = harness(shell, 1280, 800, Theme::dark());
        settle(&mut h, 1280, 800);
        h.root_mut::<NavShell>().close_inspector();
        settle(&mut h, 1280, 800);
        h.root_mut::<NavShell>().set_inspector(None);
        settle(&mut h, 1280, 800);
        h.root_mut::<NavShell>()
            .set_inspector(Some(TestLeaf::fill("inspector").boxed().0));
        settle(&mut h, 1280, 800);
        assert!(!h.root::<NavShell>().is_inspector_open());
    }

    phase typed_access_controls_and_the_filter_reach_the_apps_widgets;
    {
        let query = SharedRc::new(RefCell::new(String::new()));
        let list = Filtered {
            query: SharedRc::clone(&query),
            inner: TestLeaf::fill("overview"),
        };
        let shell = NavShell::new()
            .overview(Box::new(list))
            .content(TestLeaf::fill("content").boxed().0)
            .overview_header("Contacts", Vec::new())
            .overview_controls(Box::new(Button::new("sort", "Sort by name").on_open(|| {})))
            .with_filter(SearchField::filter());
        let mut h = harness(shell, 1280, 800, Theme::dark());
        settle(&mut h, 1280, 800);
        let g = geometry(&h);
        assert!(g.filter.width() > 0.0 && g.controls.width() > 0.0);
        assert!(
            g.controls.y0 >= g.filter.y1,
            "the controls stand under the filter"
        );
        let sort = part_rect(&h, Part::Controls);
        assert!(
            (sort.x0 - (g.overview_column.x0 + Metrics::resolve(&Theme::dark()).inset)).abs() < 0.5
        );
        let overview = child_rect(&h, "overview").expect("overview laid out");
        assert!(overview.y0 >= g.controls.y1);

        let order = LocalState::new("Name".to_owned());
        let shell = NavShell::new()
            .overview(TestLeaf::fill("list").boxed().0)
            .content(TestLeaf::fill("detail").boxed().0)
            .overview_header("Contacts", Vec::new())
            .overview_controls(Box::new(
                tilo_ui_app::widget::Dropdown::from_state(vec!["Name".into(), "Organization".into()], &order)
                    .with_accessible_name("Sort contacts"),
            ));
        let mut d = harness(shell, 1280, 800, Theme::dark());
        settle(&mut d, 1280, 800);
        let sort = part_rect(&d, Part::Controls);
        assert!(sort.width() > 0.0 && sort.height() > 0.0, "{sort:?}");

        assert!(
            h.root_mut::<NavShell>()
                .overview_mut::<Filtered>()
                .is_some()
        );
        assert!(h.root_mut::<NavShell>().content_mut::<TestLeaf>().is_some());
        assert!(h.root_mut::<NavShell>().sidebar_mut::<TestLeaf>().is_none());

        h.root_mut::<NavShell>()
            .filter_mut()
            .expect("the filter")
            .set_query("kai");
        let doc = automerge::AutoCommit::new();
        h.root_mut::<NavShell>().sync(&doc, &automerge::ROOT);
        assert_eq!(query.borrow().as_str(), "kai");
        assert_eq!(
            h.root::<NavShell>().filter().and_then(SearchField::count),
            Some(FilterCount::new(2, 9))
        );
    }


    phase a_shell_with_overflowing_actions_passes_the_native_audits;
    {
        let shell = titled_content(vec![
            labelled("reply", "Reply to everyone", Icon::Reply),
            labelled("forward", "Forward", Icon::Send),
            labelled("archive", "Archive", Icon::Archive),
            labelled("delete", "Delete message", Icon::Trash2),
        ])
        .with_id("audit.shell");
        let mut h = harness(shell, 220, 700, Theme::dark());
        settle(&mut h, 220, 700);
        let audit = h.accessibility_audit();
        assert!(audit.issues.is_empty(), "{:?}", audit.issues);
        let native = h.native_app_audit();
        assert!(native.issues.is_empty(), "{:?}", native.issues);
    }

    // A shell that searches its sidebar hands the window's search the
    // sidebar's list, also while a narrow window shows the content screen and
    // the list is off screen; another shell leaves its sidebar alone.
    phase a_shell_that_searches_its_sidebar_hands_the_search_its_list;
    {
        let filtered = |query: &SharedRc<RefCell<String>>| Filtered {
            query: SharedRc::clone(query),
            inner: TestLeaf::fill("sidebar"),
        };
        let query = SharedRc::new(RefCell::new(String::new()));
        let shell = NavShell::new()
            .mode(NavMode::Push)
            .sidebar(Box::new(filtered(&query)))
            .content(TestLeaf::fill("content").boxed().0)
            .content_header("Found", Vec::new())
            .search_sidebar();
        let mut h = harness(shell, 400, 800, Theme::dark());
        settle(&mut h, 400, 800);
        h.root_mut::<NavShell>().show(NavPane::Content);
        settle(&mut h, 400, 800);
        assert!(
            !h.root::<NavShell>().is_sidebar_open(),
            "the narrow window shows its content"
        );
        let found = tilo_ui_app::widget::search_field::apply_filter(&mut *h.root_mut::<NavShell>(), "kai");
        assert_eq!(
            query.borrow().as_str(),
            "kai",
            "the search narrows the list"
        );
        assert_eq!(found, Some(FilterCount::new(2, 9)));

        let other = SharedRc::new(RefCell::new(String::new()));
        let mut plain = NavShell::new()
            .sidebar(Box::new(filtered(&other)))
            .content(TestLeaf::fill("content").boxed().0);
        assert!(
            tilo_ui_base::widget::capability::capability_mut::<dyn Filterable>(&mut plain).is_none(),
            "a shell answers for its sidebar's list only when it searches it"
        );
    }

}

#[test]
fn an_enlarged_inspector_sheet_leaves_the_content_above_it_in_reach() {
    let _settled = tilo_ui_base::motion::testing::settled();
    for theme in [Theme::light(), Theme::dark().with_text_scale(2.0)] {
        let band = f64::from(theme.tokens.metrics.min_pointer_target + theme.tokens.spacing.s4);
        let (content, events) = TestLeaf::fill("content").boxed();
        let shell = NavShell::new()
            .content_kind(ContentKind::Document)
            .sidebar(TestLeaf::fill("sidebar").boxed().0)
            .content(content)
            .inspector(TestLeaf::fill("inspector").boxed().0);
        let mut h = harness(shell, 480, 800, theme.clone());
        h.root_mut::<NavShell>().open_inspector();
        settle(&mut h, 480, 800);
        let g = geometry(&h);
        assert_eq!(g.test_open_drawer(), Some(Column::Inspector));
        let content = child_rect(&h, "content").expect("the content stands");
        assert!(
            g.inspector_column.y0 - content.y0 >= band - 0.5,
            "a pointer target of content above the sheet: {content:?} {:?}",
            g.inspector_column
        );
        let before = events.events();
        h.click_at(
            content.center().x,
            (content.y0 + g.inspector_column.y0) / 2.0,
        );
        settle(&mut h, 480, 800);
        assert!(events.events() > before, "the press reaches the content");
        assert_eq!(
            geometry(&h).test_open_drawer(),
            Some(Column::Inspector),
            "the sheet stays up while the content above is used"
        );
    }
}

struct Capturing {
    rect: Rect,
    capture: Rect,
    events: SharedRc<Cell<usize>>,
}

impl Widget for Capturing {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let style = Style {
            size: Size::from_lengths(32.0, 32.0),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!();

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if matches!(event, WindowEvent::MouseInput { .. }) {
            self.events.set(self.events.get().saturating_add(1));
            *ctx.handled = true;
        }
    }

    fn modal_capture(&self) -> Option<Rect> {
        Some(self.capture)
    }

    fn name(&self) -> &'static str {
        "Capturing"
    }
}

#[test]
fn a_popover_owned_by_a_header_button_hears_the_pointer_first() {
    let events = SharedRc::new(Cell::new(0));
    let (content, content_events) = TestLeaf::fill("content").boxed();
    let shell = NavShell::new().content(content).content_header(
        "Forecast",
        vec![Box::new(Capturing {
            rect: Rect::ZERO,
            capture: Rect::new(600.0, 60.0, 900.0, 400.0),
            events: SharedRc::clone(&events),
        })],
    );
    let mut h = harness(shell, 1024, 700, Theme::dark());
    settle(&mut h, 1024, 700);
    let device = winit::event::DeviceId::dummy();
    h.dispatch_to_root(&WindowEvent::CursorMoved {
        device_id: device,
        position: winit::dpi::PhysicalPosition::new(700.0, 200.0),
    });
    let before = content_events.events();
    h.dispatch_to_root(&WindowEvent::MouseInput {
        device_id: device,
        state: ElementState::Pressed,
        button: MouseButton::Left,
    });
    assert_eq!(events.get(), 1, "the popover's owner heard the press");
    assert_eq!(
        content_events.events(),
        before,
        "the column under it did not"
    );
}

struct Filtered {
    query: SharedRc<RefCell<String>>,
    inner: TestLeaf,
}

impl Filterable for Filtered {
    fn set_filter(&mut self, query: &str) {
        self.query.replace(query.to_owned());
    }

    fn filter_count(&self) -> Option<FilterCount> {
        Some(FilterCount::new(2, 9))
    }
}

impl Widget for Filtered {
    tilo_ui_base::provides!(dyn Filterable);

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.inner.build_layout(taffy, theme, node_map)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.inner.apply_layout(taffy, node, origin);
    }

    fn name(&self) -> &'static str {
        "Filtered"
    }

    fn test_id(&self) -> Option<&str> {
        Some(self.inner.id)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn get_rect(&self) -> Rect {
        self.inner.rect
    }
}

#[test]
fn a_path_keeps_its_room_beside_the_activity_review() {
    I18nManager::register_widget_messages();
    let activity = ChangeMark::from_props(
        "activity",
        ChangeMarkProps {
            window: true,
            by: Some(Person::named("Marina")),
            said: Some("updated the field guide for the northern inlet".to_owned()),
            content: vec![TestLeaf::fill("review").boxed().0],
            ..Default::default()
        },
    );
    let shell = NavShell::new()
        .content(TestLeaf::fill("content").boxed().0)
        .content_header(
            "",
            vec![Box::new(activity), icon("new", Icon::Plus, "New folder")],
        );
    let mut h = harness(shell, 840, 600, Theme::light());
    let review = Part::Action(Column::Content, 0);
    let leading = Part::Leading(Column::Content);
    settle(&mut h, 840, 600);
    let expanded = part_rect(&h, review).width();
    let path = Box::new(Breadcrumb::new(vec![
        "Home".into(),
        "Documents".into(),
        "Taxes".into(),
    ]));
    h.root_mut::<NavShell>()
        .set_content_header_leading(Some(path));
    for width in [840, 480, 1080] {
        settle(&mut h, width, 600);
        let face = part_rect(&h, review);
        let path = part_rect(&h, leading);
        let new = part_rect(&h, Part::Action(Column::Content, 1));
        assert!(
            path.width() > f64::from(width) - 180.0,
            "{path:?} at {width}"
        );
        assert!(path.x1 <= face.x0 && face.x1 <= new.x0 && face.width() > 0.0);
        assert!(face.width() < expanded && face.width() <= new.width() + 1.0);
        let button = h
            .root::<NavShell>()
            .test_part(review)
            .and_then(button_of)
            .unwrap();
        let description = Widget::tooltip(button).unwrap();
        assert!(description.contains("Marina") && description.contains("northern inlet"));
        assert_eq!(
            button.accessibility().unwrap().name.as_deref(),
            Some(description.as_ref())
        );
    }
    h.root_mut::<NavShell>().set_content_header_leading(None);
    settle(&mut h, 840, 600);
    assert_eq!(part_rect(&h, review).width(), expanded);
}

/// Where a header's parts land against each other: a leading fill (a path) stands in the
/// content's row before its actions; a list's action stands at its own column's trailing edge
/// and keeps its place while an item is selected beside it; and a short column title is never
/// cut by the action after it.
#[test]
fn a_headers_parts_keep_their_places_beside_each_other() {
    let shell = NavShell::new()
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .content(TestLeaf::fill("content").boxed().0)
        .content_header("", vec![icon("new", Icon::Plus, "New folder")])
        .content_header_leading(Box::new(Button::new("path", "Home › Documents › Taxes")));
    let mut h = harness(shell, 1280, 800, Theme::dark());
    settle(&mut h, 1280, 800);
    let g = geometry(&h);
    let leading = part_rect(&h, Part::Leading(Column::Content));
    let action = part_rect(&h, Part::Action(Column::Content, 0));
    assert!(leading.width() > 0.0 && leading.x0 >= g.content_column.x0);
    assert!(leading.x1 <= action.x0, "{leading:?} before {action:?}");
    assert!(leading.y1 <= g.header_height);

    let theme = Theme::dark();
    let gutter = tilo_ui_base::chrome::column_gutter(&theme);
    let shell = NavShell::new()
        .overview(TestLeaf::fill("overview").boxed().0)
        .content(TestLeaf::fill("content").boxed().0)
        .overview_header("Inbox", vec![icon("search", Icon::Send, "Search")]);
    let mut h = harness(shell, 1024, 700, theme.clone());
    settle(&mut h, 1024, 700);
    let edge = geometry(&h).overview_column.x1;
    let ends_at =
        |rect: Rect, edge: f64| rect.width() > 0.0 && (rect.x1 - (edge - gutter)).abs() < 0.5;
    let quiet = part_rect(&h, Part::Action(Column::Overview, 0));
    assert!(
        ends_at(quiet, edge),
        "the list's action ends at its edge {edge}: {quiet:?}"
    );
    h.root_mut::<NavShell>()
        .set_content_header("Move flat", vec![icon("board", Icon::Send, "Board")]);
    settle(&mut h, 1024, 700);
    let selected = part_rect(&h, Part::Action(Column::Overview, 0));
    assert!(
        (selected.x0 - quiet.x0).abs() < 0.5 && (selected.x1 - quiet.x1).abs() < 0.5,
        "it keeps its place when an item is selected beside it: {quiet:?} then {selected:?}"
    );
    let own = part_rect(&h, Part::Action(Column::Content, 0));
    assert!(
        ends_at(own, geometry(&h).content_column.x1),
        "the detail's at the detail's edge"
    );

    let shell = NavShell::new()
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .content(TestLeaf::fill("content").boxed().0)
        .sidebar_header("Notes", vec![icon("new", Icon::Plus, "New note")]);
    let mut h = harness(shell, 280, 700, theme.clone());
    settle(&mut h, 280, 700);
    let title = part_rect(&h, Part::Title(Column::Sidebar));
    let action = part_rect(&h, Part::Action(Column::Sidebar, 0));
    assert!(title.x1 <= action.x0, "{title:?} before {action:?}");
    let style = test_title_style(&theme);
    assert_eq!(
        TextRenderer::new().elide_to_width_style(
            "Notes",
            tilo_ui_base::num::f32_of_f64(title.width()),
            &style
        ),
        "Notes",
        "the whole name fits the title's box: {title:?}"
    );
}

#[test]
fn a_narrow_sidebar_keeps_its_name_and_both_icon_targets() {
    for theme in [Theme::light(), Theme::dark()] {
        let shell = NavShell::new()
            .sidebar(TestLeaf::fill("sidebar").boxed().0)
            .content(TestLeaf::fill("content").boxed().0)
            .sidebar_header(
                "Locations",
                vec![
                    icon("open", Icon::Folder, "Open folder"),
                    icon("favorite", Icon::Star, "Add favorite"),
                ],
            );
        let mut h = harness(shell, 1000, 700, theme.clone());
        for width in [280.0, 210.0, 280.0] {
            h.root_mut::<NavShell>().stage_sidebar_width(width);
            settle(&mut h, 1000, 700);
            let title = part_rect(&h, Part::Title(Column::Sidebar));
            let open = part_rect(&h, Part::Action(Column::Sidebar, 0));
            let favorite = part_rect(&h, Part::Action(Column::Sidebar, 1));
            let chip = Metrics::resolve(&theme).chip;
            assert!(
                open.width() >= chip && favorite.width() >= chip,
                "{title:?} {open:?} {favorite:?}"
            );
            assert!(title.x1 < open.x0 && open.x1 < favorite.x0);
            assert!(favorite.x1 <= geometry(&h).sidebar_column.x1);
            assert_eq!(
                TextRenderer::new().elide_to_width_style(
                    "Locations",
                    tilo_ui_base::num::f32_of_f64(title.width()),
                    &test_title_style(&theme)
                ),
                "Locations",
                "{title:?} {open:?} {favorite:?}"
            );
        }
    }
}

/// A toolbar the app hosts in a header row stands in the row with the room the row's buttons
/// leave it: the commands that fit stand drawn in priority order, and the rest wait in the strip's
/// own overflow menu, never dropped, so a wide row draws them all.
#[test]
fn a_hosted_toolbar_stands_in_the_row_and_folds_only_what_does_not_fit() {
    for theme in [Theme::light(), Theme::dark()] {
        for (width, all) in [(1280u32, true), (320, false)] {
            let strip = Box::new(
                tilo_ui_app::widget::toolbar::Toolbar::new(
                    tilo_ui_app::widget::toolbar::Orientation::Horizontal,
                )
                .push_icon(Icon::Plus, "Bold", || {})
                .with_priority(6)
                .push_icon(Icon::Send, "Italic", || {})
                .with_priority(5)
                .push_button("Heading 1", || {})
                .with_priority(4)
                .push_icon(Icon::Eye, "Underline", || {})
                .with_priority(3)
                .push_icon(Icon::Eye, "Strikethrough", || {})
                .with_priority(2)
                .push_icon(Icon::Eye, "Bulleted list", || {})
                .with_priority(1),
            ) as Element;
            let shell = NavShell::new()
                .content(TestLeaf::fill("content").boxed().0)
                .content_header(
                    "A document",
                    vec![
                        strip,
                        Box::new(Spacer::new()) as Element,
                        labelled("file", "File", Icon::FileText),
                    ],
                );
            let mut h = harness(shell, width, 700, theme.clone());
            settle(&mut h, width, 700);
            let part = part_rect(&h, Part::Action(Column::Content, 0));
            assert!(
                part.width() > 40.0,
                "at {width} the strip takes the room its buttons leave: {part:?}"
            );
            // A row that moves on every pass never settles a window: the strip's place is a
            // fixed point of the layout.
            h.relayout_at((width, 700)).expect("layout settles");
            assert_eq!(
                part_rect(&h, Part::Action(Column::Content, 0)),
                part,
                "at {width} the row settles: a second layout moves nothing"
            );
            let strip = h
                .root::<NavShell>()
                .test_part(Part::Action(Column::Content, 0))
                .expect("the strip is a part of the row");
            let toolbar = strip
                .as_any()
                .and_then(|any| any.downcast_ref::<tilo_ui_app::widget::toolbar::Toolbar>())
                .expect("the row hosts the app's toolbar");
            let drawn: Vec<usize> = (0..6).filter(|i| toolbar.item_rect(*i).is_some()).collect();
            assert!(
                !drawn.is_empty(),
                "at {width} the strip keeps the commands that fit drawn"
            );
            if all {
                assert_eq!(
                    drawn,
                    vec![0, 1, 2, 3, 4, 5],
                    "a wide row draws every command"
                );
                assert!(
                    !toolbar.has_overflow(),
                    "a wide row has nothing in its menu"
                );
            } else {
                assert!(
                    drawn.len() < 6,
                    "a narrow row folds what does not fit: {drawn:?}"
                );
                assert!(
                    drawn.contains(&0),
                    "the most important command stays: {drawn:?}"
                );
                assert!(
                    toolbar.has_overflow(),
                    "what folded waits in the strip's own menu"
                );
            }
            assert!(
                !h.root::<NavShell>()
                    .test_part_hidden(Part::Action(Column::Content, 0)),
                "at {width} the strip is in the row, not in the row's menu"
            );
        }
    }
}

#[test]
fn a_narrow_editor_keeps_its_first_tool_beside_the_new_document_button() {
    use tilo_ui_app::widget::toolbar::{Orientation, Toolbar};

    let tools = Toolbar::new(Orientation::Horizontal)
        .push_icon(Icon::Eye, "Preview", || {})
        .with_priority(3)
        .push_icon(Icon::Pin, "Pin", || {})
        .with_priority(2)
        .push_icon(Icon::Send, "Send", || {});
    let new = Button::new("new", "Create new document")
        .role(tilo_ui_app::widget::ButtonRole::Primary)
        .with_icon(Icon::Plus)
        .on_open(|| {});
    let shell = NavShell::new()
        .content(TestLeaf::fill("content").boxed().0)
        .content_header("", vec![Box::new(new)])
        .content_header_leading(Box::new(tools));
    let mut h = harness(shell, 230, 600, Theme::light());
    for width in [230, 800, 230] {
        settle(&mut h, width, 600);
        let primary = part_rect(&h, Part::Action(Column::Content, 0));
        let strip = h
            .root::<NavShell>()
            .test_part(Part::Leading(Column::Content))
            .and_then(Widget::as_any)
            .and_then(|any| any.downcast_ref::<Toolbar>())
            .expect("editor toolbar");
        let first = strip
            .item_rect(0)
            .expect("Preview stays directly reachable");
        assert!(first.width() > 0.0 && first.x1 <= primary.x0);
        assert!(primary.width() > 0.0);
        assert_eq!(
            primary.width() > primary.height() * 1.5,
            width == 800,
            "{primary:?}"
        );
    }
}

/// A hosted toolbar longer than the whole row (a word processor's formatting) gives way, not the
/// row's own menu beside it: the File menu stands, and the strip folds what does not fit into its
/// own menu in the room the File menu leaves.
#[test]
fn a_hosted_toolbar_longer_than_the_row_leaves_the_row_its_own_menus() {
    for theme in [Theme::light(), Theme::dark()] {
        let mut toolbar = tilo_ui_app::widget::toolbar::Toolbar::new(
            tilo_ui_app::widget::toolbar::Orientation::Horizontal,
        );
        for index in 0..60 {
            toolbar = toolbar
                .push_button(&format!("Command {index}"), || {})
                .with_priority(60 - index);
        }
        let shell = NavShell::new()
            .content(TestLeaf::fill("content").boxed().0)
            .content_header(
                "A document",
                vec![
                    Box::new(toolbar) as Element,
                    Box::new(Spacer::new()) as Element,
                    labelled("file", "File", Icon::FileText),
                ],
            );
        let mut h = harness(shell, 1280, 700, theme.clone());
        settle(&mut h, 1280, 700);
        let shell = h.root::<NavShell>();
        assert!(
            !shell.test_part_hidden(Part::Action(Column::Content, 2)),
            "the File menu stands in the row beside the strip"
        );
        let file = part_rect(&h, Part::Action(Column::Content, 2));
        let strip = part_rect(&h, Part::Action(Column::Content, 0));
        assert!(
            file.width() > 0.0 && strip.x1 <= file.x0 + 0.5,
            "the strip ends before the File menu: {strip:?} {file:?}"
        );
        let toolbar = shell
            .test_part(Part::Action(Column::Content, 0))
            .and_then(Widget::as_any)
            .and_then(|any| any.downcast_ref::<tilo_ui_app::widget::toolbar::Toolbar>())
            .expect("the row hosts the toolbar");
        let drawn = (0..60).filter(|i| toolbar.item_rect(*i).is_some()).count();
        assert!(
            drawn > 1 && toolbar.has_overflow(),
            "the strip draws what fits in the room left and folds the rest: {drawn}"
        );
        h.relayout_at((1280, 700)).expect("layout settles");
        assert_eq!(
            part_rect(&h, Part::Action(Column::Content, 0)),
            strip,
            "the row settles: a second layout moves nothing"
        );
    }
}

/// Wherever the row keeps its File menu beside a hosted toolbar, the toolbar still draws a
/// command: the row reserves the strip's least length with what a wrapper around it takes (its
/// padding), so the strip it places never gets less than it needs to draw one.
#[test]
fn a_row_that_keeps_its_menu_leaves_a_padded_strip_a_command() {
    let theme = Theme::light();
    for padding in [0.0_f32, 24.0] {
        let mut last = None;
        for width in (240u32..=720).step_by(4) {
            let mut toolbar = tilo_ui_app::widget::toolbar::Toolbar::new(
                tilo_ui_app::widget::toolbar::Orientation::Horizontal,
            );
            for index in 0..12 {
                toolbar = toolbar
                    .push_button(&format!("Command {index}"), || {})
                    .with_priority(12 - index);
            }
            let strip: Element = Box::new(
                tilo_ui_app::widget::Container::new()
                    .hug()
                    .with_padding(padding)
                    .with_child(Box::new(toolbar)),
            );
            let shell = NavShell::new()
                .content(TestLeaf::fill("content").boxed().0)
                .content_header(
                    "A document",
                    vec![strip, labelled("file", "File", Icon::FileText)],
                );
            let mut h = harness(shell, width, 700, theme.clone());
            settle(&mut h, width, 700);
            let shell = h.root::<NavShell>();
            let file_stands = !shell.test_part_hidden(Part::Action(Column::Content, 1))
                && part_rect(&h, Part::Action(Column::Content, 1)).width() > 0.0;
            if !file_stands {
                continue;
            }
            let mut toolbar = None;
            let part = shell
                .test_part(Part::Action(Column::Content, 0))
                .expect("the strip is a part of the row");
            let mut find = |widget: &dyn Widget| {
                if let Some(found) = widget
                    .as_any()
                    .and_then(|any| any.downcast_ref::<tilo_ui_app::widget::toolbar::Toolbar>())
                {
                    toolbar = Some((0..12).filter(|i| found.item_rect(*i).is_some()).count());
                }
            };
            find(part);
            for child in part.children() {
                find(child);
            }
            let drawn = toolbar.expect("the row hosts the toolbar");
            assert!(
                drawn > 0,
                "at {width} with {padding} of padding the File menu stands and the strip draws no command"
            );
            last = Some(width);
        }
        assert!(
            last.is_some(),
            "with {padding} of padding some width stands the File menu"
        );
    }
}

// The row's menu keeps its room beside the primary action: where the two cannot stand
// together the primary takes the line under the row. Nothing the row stands is covered by
// the menu's own button, which is what a press by name would land on instead.
#[test]
fn the_rows_menu_never_stands_over_its_primary() {
    let theme = Theme::dark();
    let actions = || {
        vec![
            icon("sort", Icon::ArrowUpDown, "Sort"),
            Box::new(
                Button::new("new", "New note")
                    .with_icon(Icon::Plus)
                    .role(tilo_ui_app::widget::ButtonRole::Primary)
                    .shortcut_hint(tilo_ui_base::platform::Shortcut::from("Ctrl+N"))
                    .on_open(|| {}),
            ) as Element,
            labelled("pin", "Pin", Icon::Pin),
            Box::new(
                Button::new("delete", "Delete note")
                    .with_icon(Icon::Trash2)
                    .in_menu()
                    .on_open(|| {}),
            ) as Element,
        ]
    };
    let covers = |a: Rect, b: Rect| a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1;
    for width in [1024, 700, 560, 460, 380, 320, 300, 240, 200] {
        let mut h = harness(
            NavShell::new()
                .content(TestLeaf::fill("content").boxed().0)
                .content_header("All items", actions()),
            width,
            700,
            theme.clone(),
        );
        settle(&mut h, width, 700);
        let more = part_rect(&h, Part::More(Column::Content));
        if more.width() <= 0.0 {
            continue;
        }
        for i in 0..4 {
            let placed = part_rect(&h, Part::Action(Column::Content, i));
            if placed.width() <= 0.0 {
                continue;
            }
            assert!(
                !covers(placed, more),
                "at {width} action {i} {placed:?} is covered by the row's menu {more:?}"
            );
        }
    }
}

/// A phone can fit the primary below its window controls. It must be
/// painted there, reachable by touch, and absent from the overflow menu.
#[test]
fn a_wrapped_primary_runs_where_it_is_drawn() {
    let opened = SharedRc::new(Cell::new(false));
    let record = SharedRc::clone(&opened);
    let actions = vec![
        icon("search", Icon::Search, "Search"),
        Box::new(
            Button::new("open", "Open a picture")
                .with_icon(Icon::Plus)
                .role(tilo_ui_app::widget::ButtonRole::Primary)
                .on_open(move || record.set(true)),
        ) as Element,
        labelled("albums", "Albums", Icon::Folder),
        labelled("select", "Select", Icon::Check),
        labelled("archive", "Archive", Icon::Archive),
    ];
    let shell = NavShell::new()
        .content(TestLeaf::fill("content").boxed().0)
        .content_header("Library", actions);
    let mut h = harness(shell, 320, 568, Theme::light());
    h.root_mut::<NavShell>()
        .set_window_bar(Some(tilo_ui_app::widget::WindowBar {
            controls_leading: false,
            controls_width: 120.0,
            lists_actions: false,
        }));
    settle(&mut h, 320, 568);
    let primary = Part::Action(Column::Content, 1);
    let button = part_rect(&h, primary);
    let more = part_rect(&h, Part::More(Column::Content));
    assert!(
        button.width() > 0. && button.y0 >= more.y1,
        "{button:?} {more:?}"
    );
    let body = part_rect(&h, Part::Body(Column::Content));
    assert!(
        body.y0 >= button.y1 && (body.y1 - 568.0).abs() <= 1.0,
        "the body below {button:?} must still end at the window edge: {body:?}"
    );
    assert!(!h.root::<NavShell>().test_part_hidden(primary));
    h.click_at(button.center().x, button.center().y);
    assert!(opened.get());
    h.click_at(more.center().x, more.center().y);
    settle(&mut h, 320, 568);
    let doc = automerge::AutoCommit::new();
    h.root_mut::<NavShell>().sync(&doc, &automerge::ROOT);
    let labels = at(h.root::<NavShell>().test_headers(), Column::Content)
        .more
        .menu_labels();
    assert!(
        !labels.is_empty() && !labels.iter().any(|label| label == "Open a picture"),
        "{labels:?}"
    );
}

// A wider row never shows less than a narrower one: where the primary action and the column's
// whole title do not fit beside each other, the primary takes the line under the row and the
// title keeps the row. The title goes only where the row cannot hold it whole even alone.
#[test]
fn a_wider_row_never_loses_its_title_before_its_primary_gives_way() {
    let theme = Theme::dark();
    let title = "All items in the vault";
    let needs = test_measure_title(&mut TextRenderer::new(), &theme, title, None).0;
    let actions = || {
        vec![
            Box::new(
                Button::new("new", "New item")
                    .with_icon(Icon::Plus)
                    .role(tilo_ui_app::widget::ButtonRole::Primary)
                    .shortcut_hint(tilo_ui_base::platform::Shortcut::from("Ctrl+N"))
                    .on_open(|| {}),
            ) as Element,
            Box::new(Button::new("more", "More").in_menu().on_open(|| {})) as Element,
        ]
    };
    for width in [320, 390] {
        let mut h = harness(
            NavShell::new()
                .content(TestLeaf::fill("content").boxed().0)
                .content_header(title, actions()),
            width,
            700,
            theme.clone(),
        );
        settle(&mut h, width, 700);
        let shown = part_rect(&h, Part::Title(Column::Content));
        assert!(
            shown.width() + 1.0 >= needs,
            "at {width} the title is gone or cut: {shown:?}"
        );
        let primary = part_rect(&h, Part::Action(Column::Content, 0));
        assert!(primary.width() > 0.0, "the primary stands at {width}");
    }
}
