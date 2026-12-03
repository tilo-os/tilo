//! Enter on a control that keeps a keyboard cursor over the parts it holds (a list's rows, a
//! grid's cards) runs the part the cursor is on as the person's own press: the invocation the
//! window queues carries the press the key made, and only that part's action is invoked. What
//! the window credits a key with (`App::focused_actions`) is that part's action alone, and
//! nothing for a key that runs no action (one that folds, pages, opens a menu or waits).

use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::widget::{Card, CardGrid, Element, ListRow, Text, Unattached};
use tilo_ui_app::widget::{VecListModel, VirtualList};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::controls::{
    ActivationKey, action_addresses, refresh_control_action_availability, take_control_invocation,
};

/// An action `action` of its own, so each part's press is told apart from the others'.
fn published(action: &str) -> tilo_actions::ActionBinding<()> {
    let spec = tilo_actions::ResourceSpec::new("res-parts", "test.parts", "Parts").with_action(
        tilo_actions::ActionSpec::operation(
            action,
            action,
            tilo_actions::OperationKind::Effect,
            "test.parts.effect",
            &action,
        )
        .expect("a test action"),
    );
    tilo_actions::ActionBinding::unit_for(&spec, action).expect("the parts publish it")
}

/// The window, with `root` in it unattached to a host, taking the person's input as theirs.
fn window<W: tilo_ui_base::widget::Widget + 'static>(root: W) -> Driver {
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        Unattached(root),
        (400, 400),
        Theme::dark(),
    );
    window.relayout_at((400, 400)).expect("layout");
    window.note_person_input(true);
    window
}

/// Every action `root` binds is one the person may run here, as the host says once it is
/// attached.
fn allowed(root: &mut dyn tilo_ui_base::widget::Widget) {
    let allowed = action_addresses(root).into_iter().collect();
    refresh_control_action_availability(root, &allowed);
}

/// The invocations `root` queued, each as its action and whether a press of the person's names
/// it.
fn invoked(root: &mut dyn tilo_ui_base::widget::Widget) -> Vec<(String, bool)> {
    std::iter::from_fn(|| take_control_invocation(&mut *root))
        .map(|invocation| (invocation.address.action, invocation.press.is_some()))
        .collect()
}

/// The actions the window credits `key` with on the control the keyboard is on: what a press of
/// it may run as the person's.
fn reaches(window: &Driver, key: ActivationKey) -> Vec<String> {
    window
        .app()
        .focused_actions(key)
        .into_iter()
        .map(|address| address.action)
        .collect()
}

type Rows = VirtualList<VecListModel<u64, u64>>;

/// A list of `count` rows, each opening through an action of its own (`open_<key>`).
fn rows(count: u64) -> Rows {
    let model = VecListModel::new((1..=count).collect(), |key| *key).expect("distinct keys");
    VirtualList::new(model, 36.0, |_, _, key| {
        Box::new(
            ListRow::new(key.to_string(), format!("Row {key}"))
                .on_action(published(&format!("open_{key}"))),
        ) as Element
    })
    .with_viewport_height(200.0)
}

/// Move the keyboard down the list in `window` until it is on the row `key`.
fn arrow_to<M>(window: &mut Driver, key: &M::Key)
where
    M: tilo_ui_app::widget::ListModel + 'static,
    M::Key: PartialEq + std::fmt::Debug,
{
    window.tab(false);
    for _ in 0..4 {
        if window.root::<Unattached<VirtualList<M>>>().0.focused_key() == Some(key) {
            break;
        }
        window.key("ArrowDown");
    }
    assert_eq!(
        window.root::<Unattached<VirtualList<M>>>().0.focused_key(),
        Some(key),
        "the arrows reach the row"
    );
}

/// A list whose rows each open through an action of their own: Enter on the second runs the
/// second's, as the person's press, and the first's is not invoked.
#[test]
fn enter_on_a_list_runs_the_row_the_keyboard_is_on_as_the_persons_press() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut window = window(rows(2));
    arrow_to::<VecListModel<u64, u64>>(&mut window, &2);
    assert_eq!(
        reaches(&window, ActivationKey::Enter),
        ["open_2"],
        "Enter is credited with the second row's action alone"
    );
    allowed(&mut window.root_mut::<Unattached<Rows>>().0);
    assert_eq!(invoked(&mut window.root_mut::<Unattached<Rows>>().0), []);
    window.key("Enter");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<Rows>>().0),
        [("open_2".to_owned(), true)],
        "Enter runs the row the keyboard is on as the person's press, and no other row"
    );
}

/// A grid whose cards each open through an action of their own: Enter on the second card runs
/// the second's, as the person's press, and the first's is not invoked.
#[test]
fn enter_on_a_grid_runs_the_card_the_keyboard_is_on_as_the_persons_press() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let cards = (1..=2)
        .map(|index| {
            Box::new(
                Card::new(Box::new(Text::new(&format!("Card {index}"))))
                    .with_title(format!("Card {index}"))
                    .on_action(format!("card-{index}"), published(&format!("open_{index}"))),
            ) as Element
        })
        .collect();
    let mut window = window(CardGrid::new(cards));
    window.tab(false);
    for _ in 0..3 {
        if window.root::<Unattached<CardGrid>>().0.cursor() == Some(1) {
            break;
        }
        window.key("ArrowRight");
    }
    assert_eq!(
        window.root::<Unattached<CardGrid>>().0.cursor(),
        Some(1),
        "the arrows reach the second card"
    );
    assert_eq!(
        reaches(&window, ActivationKey::Enter),
        ["open_2"],
        "Enter is credited with the second card's action alone"
    );
    assert!(
        reaches(&window, ActivationKey::Space).is_empty(),
        "Space activates no card"
    );
    window.key("Space");
    allowed(&mut window.root_mut::<Unattached<CardGrid>>().0);
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<CardGrid>>().0),
        []
    );
    window.key("Enter");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<CardGrid>>().0),
        [("open_2".to_owned(), true)],
        "Enter runs the card the keyboard is on as the person's press, and no other card"
    );
}

/// A strip whose segments each run an action of their own: an arrow chooses the segment it moves
/// to, and runs that segment's action as the person's press, and no other segment's.
#[test]
fn an_arrow_on_a_strip_runs_the_segment_it_moves_to_as_the_persons_press() {
    use tilo_ui_app::widget::toggle_group::Press;
    use tilo_ui_app::widget::{Segment, ToggleGroup};
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut strip = ToggleGroup::new(
        vec![
            Segment::new("Day"),
            Segment::new("Week"),
            Segment::new("Month"),
        ],
        0,
    );
    strip.set_presses(
        ["day", "week", "month"]
            .into_iter()
            .map(|action| {
                Press::of(tilo_ui_base::component::Event::Action(
                    tilo_ui_controls::Bind::bound(published(action)),
                ))
            })
            .collect(),
    );
    let mut window = window(strip);
    window.tab(false);
    allowed(&mut window.root_mut::<Unattached<ToggleGroup>>().0);
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<ToggleGroup>>().0),
        []
    );
    window.key("ArrowRight");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<ToggleGroup>>().0),
        [("week".to_owned(), true)],
        "the arrow runs the segment it moves to as the person's press, and no other segment"
    );
}

/// Space on a row with a box checks it, and Enter runs the row's own action: each key is credited
/// with what it does, and Space runs the check as the person's press.
#[test]
fn space_on_a_row_with_a_box_runs_its_check_and_enter_its_own_action() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut row = ListRow::new("milk", "Buy oat milk")
        .checkbox(false, |_| {})
        .on_action(published("open"));
    row.set_check_action_for_tests(Some(tilo_ui_base::widget::ActionEmitter::new(
        tilo_ui_controls::Bind::bound(published("check")),
    )));
    let mut window = window(row);
    window.tab(false);
    assert_eq!(reaches(&window, ActivationKey::Space), ["check"]);
    assert_eq!(reaches(&window, ActivationKey::Enter), ["open"]);
    allowed(&mut window.root_mut::<Unattached<ListRow>>().0);
    window.key("Space");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<ListRow>>().0),
        [("check".to_owned(), true)],
        "Space checks the row as the person's press, and runs nothing else"
    );
}

/// Rows that open where they stand: Space pages the list and runs no row, while Enter runs the
/// row the keyboard is on.
#[test]
fn space_on_a_list_whose_rows_open_in_place_runs_no_row() {
    struct InPlace(Vec<u64>);
    impl tilo_ui_app::widget::ListModel for InPlace {
        type Key = u64;
        fn len(&self) -> usize {
            self.0.len()
        }
        fn key_at(&self, index: usize) -> Option<u64> {
            self.0.get(index).copied()
        }
        fn index_of(&self, key: &u64) -> Option<usize> {
            self.0.iter().position(|row| row == key)
        }
        fn opens_in_place(&self, _index: usize) -> bool {
            true
        }
    }
    let _settled = tilo_ui_base::motion::testing::settled();
    let list = VirtualList::new(InPlace(vec![1, 2]), 36.0, |_, _, key| {
        Box::new(
            ListRow::new(key.to_string(), format!("Row {key}"))
                .on_action(published(&format!("open_{key}"))),
        ) as Element
    })
    .with_viewport_height(200.0);
    let mut window = window(list);
    arrow_to::<InPlace>(&mut window, &2);
    assert!(reaches(&window, ActivationKey::Space).is_empty());
    assert_eq!(reaches(&window, ActivationKey::Enter), ["open_2"]);
    allowed(&mut window.root_mut::<Unattached<VirtualList<InPlace>>>().0);
    window.key("Space");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<VirtualList<InPlace>>>().0),
        [],
        "Space pages the list and runs no row"
    );
}

/// A row still on its way: Enter on it waits for it and runs nothing, and is credited with
/// nothing.
#[test]
fn enter_on_a_row_still_arriving_runs_nothing() {
    struct Arriving;
    impl tilo_ui_app::widget::ListModel for Arriving {
        type Key = u64;
        fn len(&self) -> usize {
            2
        }
        fn key_at(&self, index: usize) -> Option<u64> {
            (index < 2).then(|| u64::try_from(index).ok()).flatten()
        }
        fn index_of(&self, key: &u64) -> Option<usize> {
            usize::try_from(*key).ok().filter(|index| *index < 2)
        }
        fn row_state(&self, index: usize) -> tilo_ui_base::arriving::Arrival<(), &str> {
            if index == 0 {
                tilo_ui_base::arriving::Arrival::Ready(())
            } else {
                tilo_ui_base::arriving::Arrival::Pending {
                    from: tilo_ui_base::arriving::Source::Remote,
                }
            }
        }
    }
    let _settled = tilo_ui_base::motion::testing::settled();
    let list = VirtualList::new(Arriving, 36.0, |_, _, key| {
        Box::new(
            ListRow::new(key.to_string(), format!("Row {key}"))
                .on_action(published(&format!("open_{key}"))),
        ) as Element
    })
    .with_viewport_height(200.0);
    let mut window = window(list);
    arrow_to::<Arriving>(&mut window, &1);
    assert!(reaches(&window, ActivationKey::Enter).is_empty());
    allowed(&mut window.root_mut::<Unattached<VirtualList<Arriving>>>().0);
    window.key("Enter");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<VirtualList<Arriving>>>().0),
        []
    );
}

/// A heading over a group of rows: Enter folds it and runs no row, so it is credited with
/// nothing.
#[test]
fn enter_on_a_heading_folds_it_and_runs_no_row() {
    struct Grouped;
    impl tilo_ui_app::widget::ListModel for Grouped {
        type Key = u64;
        fn len(&self) -> usize {
            3
        }
        fn key_at(&self, index: usize) -> Option<u64> {
            (index < 3).then(|| u64::try_from(index).ok()).flatten()
        }
        fn index_of(&self, key: &u64) -> Option<usize> {
            usize::try_from(*key).ok().filter(|index| *index < 3)
        }
        fn group_at(&self, _index: usize) -> Option<tilo_ui_app::widget::RowGroup> {
            Some(tilo_ui_app::widget::RowGroup::heading("Today".to_owned()))
        }
    }
    let _settled = tilo_ui_base::motion::testing::settled();
    let list = VirtualList::new(Grouped, 36.0, |_, _, key| {
        Box::new(
            ListRow::new(key.to_string(), format!("Row {key}"))
                .on_action(published(&format!("open_{key}"))),
        ) as Element
    })
    .with_viewport_height(300.0);
    let mut window = window(list);
    let heading = window
        .a11y_nodes()
        .into_iter()
        .find(|(_, node)| node.label() == Some("Today"))
        .map(|(id, _)| id)
        .expect("the heading is a control");
    window
        .perform_a11y_action(heading, &tilo_ui_base::a11y::Action::Focus)
        .expect("the heading takes the keyboard");
    assert!(reaches(&window, ActivationKey::Enter).is_empty());
    allowed(&mut window.root_mut::<Unattached<VirtualList<Grouped>>>().0);
    window.key("Enter");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<VirtualList<Grouped>>>().0),
        []
    );
}

/// The way back to the unread rows, while it has the keyboard: Space takes it and runs no row,
/// even with a row the keyboard was on before.
#[test]
fn the_way_back_with_the_keyboard_runs_no_row() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let model = VecListModel::new((0..300_u64).collect(), |key| *key).expect("distinct keys");
    let mut list = VirtualList::new(model, 40.0, |_, _, key| {
        Box::new(
            ListRow::new(key.to_string(), format!("Item {key}"))
                .on_action(published(&format!("open_{key}"))),
        ) as Element
    })
    .with_viewport_height(400.0)
    .following_end()
    .unread_from(Some("250".to_owned()));
    list.set_key_presenting(|id: &str| id.parse::<u64>().ok());
    let mut window = window(list);
    window.tab(false);
    let words = tilo_ui_app::widget::jump::Jump::Unread.label();
    let pill = window
        .a11y_nodes()
        .into_iter()
        .find(|(_, node)| node.label() == Some(words.as_str()))
        .map(|(id, _)| id)
        .expect("the way back is a control");
    window
        .perform_a11y_action(pill, &tilo_ui_base::a11y::Action::Focus)
        .expect("the way back takes the keyboard");
    assert!(reaches(&window, ActivationKey::Space).is_empty());
    assert!(reaches(&window, ActivationKey::Enter).is_empty());
    allowed(&mut window.root_mut::<Unattached<Rows>>().0);
    window.key("Space");
    assert_eq!(invoked(&mut window.root_mut::<Unattached<Rows>>().0), []);
}

/// A dropdown: shut, Enter and Space open it and run nothing; open, Enter chooses and runs its
/// change, and Space types.
#[test]
fn a_dropdown_runs_its_change_on_enter_only_while_open() {
    use tilo_ui_app::widget::Dropdown;
    let _settled = tilo_ui_base::motion::testing::settled();
    let dropdown = Dropdown::new(
        ["UTC", "Europe/Amsterdam"]
            .map(ToString::to_string)
            .to_vec(),
        "tz",
    )
    .on_action(
        tilo_ui_controls::widget::test_value_action_binding::<String>(
            tilo_ui_base::tilo_actions::ParamType::Text,
        ),
    );
    let mut window = window(dropdown);
    window.tab(false);
    assert!(reaches(&window, ActivationKey::Enter).is_empty());
    assert!(reaches(&window, ActivationKey::Space).is_empty());
    window.key("Enter");
    assert!(
        window.root::<Unattached<Dropdown>>().0.is_open(),
        "Enter opens the list"
    );
    let change = action_addresses(&window.root::<Unattached<Dropdown>>().0)
        .into_iter()
        .map(|address| address.action)
        .collect::<Vec<_>>();
    assert_eq!(change.len(), 1, "the dropdown runs one change");
    assert_eq!(reaches(&window, ActivationKey::Enter), change);
    assert!(reaches(&window, ActivationKey::Space).is_empty());
}

/// A toolbar command with a menu only opens it: Enter on it is credited with nothing, and on a
/// plain command beside it with that command's action.
#[test]
fn a_toolbar_command_with_a_menu_only_opens_it() {
    use tilo_ui_app::widget::Toolbar;
    use tilo_ui_app::widget::toolbar::Orientation;
    use tilo_ui_controls::widget::context_menu::MenuItem;
    let _settled = tilo_ui_base::motion::testing::settled();
    let bar = Toolbar::new(Orientation::Horizontal)
        .push_menu("Sort", vec![MenuItem::action("By name", || {})])
        .with_action(tilo_ui_controls::Bind::bound(published("sort")))
        .push_button("Share", || {})
        .with_action(tilo_ui_controls::Bind::bound(published("share")));
    let mut window = window(bar);
    window.tab(false);
    assert!(reaches(&window, ActivationKey::Enter).is_empty());
    window.key("ArrowRight");
    assert_eq!(reaches(&window, ActivationKey::Enter), ["share"]);
}

/// The strip a view describes with a `change` that runs `action`: three choices, the first made,
/// standing where the window reaches the action its change runs.
fn described_strip(action: &str) -> tilo_ui_base::widget::EventActions {
    use tilo_ui_app::widget::{SegmentProps, ToggleGroup, ToggleGroupProps};
    use tilo_ui_base::component::Described as _;
    let bound = tilo_ui_controls::Bind::bound(published(action));
    let strip = ToggleGroup::from_props(
        "strip",
        ToggleGroupProps {
            options: ["Day", "Week", "Month"]
                .into_iter()
                .map(|label| SegmentProps {
                    label: label.to_owned(),
                    ..SegmentProps::default()
                })
                .collect(),
            selected: Some(0),
            change: tilo_ui_base::component::Event::Action(bound.clone()),
            ..ToggleGroupProps::default()
        },
    );
    tilo_ui_base::widget::EventActions::new(
        Box::new(strip),
        "strip",
        vec![tilo_ui_base::widget::EventAction {
            event: "change".to_owned(),
            emitter: tilo_ui_base::widget::ActionEmitter::new(bound),
        }],
    )
}

type Described = Unattached<tilo_ui_base::widget::EventActions>;

/// The centre of segment `index` of the described strip in `window`.
fn segment_centre(window: &Driver, index: usize) -> tilo_ui_app::kurbo::Point {
    use tilo_ui_base::widget::Decorator as _;
    window
        .root::<Described>()
        .0
        .inner()
        .as_any()
        .and_then(|any| any.downcast_ref::<tilo_ui_app::widget::ToggleGroup>())
        .expect("the strip is described")
        .test_segment_rects()[index]
        .center()
}

/// A strip whose choice runs the view's change: a click on another segment and an arrow to it
/// each reach the change, and run it as the person's press.
#[test]
fn a_described_strips_change_is_the_persons_press_by_click_and_by_arrow() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut window = window(described_strip("pick"));
    allowed(&mut window.root_mut::<Described>().0);
    let week = segment_centre(&window, 1);
    let reached = |window: &Driver, at| {
        window
            .app()
            .actions_at(at)
            .unwrap_or_default()
            .into_iter()
            .map(|address| address.action)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        reached(&window, week),
        ["pick"],
        "a click on Week reaches the change"
    );
    assert!(
        reached(&window, segment_centre(&window, 0)).is_empty(),
        "a click on the choice already made changes nothing"
    );
    window.click_at(week.x, week.y);
    assert_eq!(
        invoked(&mut window.root_mut::<Described>().0),
        [("pick".to_owned(), true)],
        "the click runs the change as the person's press"
    );

    let mut window = self::window(described_strip("pick"));
    allowed(&mut window.root_mut::<Described>().0);
    window.tab(false);
    assert_eq!(
        reaches(
            &window,
            ActivationKey::Named(tilo_ui_base::winit::keyboard::NamedKey::ArrowRight)
        ),
        ["pick"]
    );
    assert!(
        reaches(&window, ActivationKey::Enter).is_empty(),
        "Enter on the choice already made changes nothing"
    );
    window.key("ArrowRight");
    assert_eq!(
        invoked(&mut window.root_mut::<Described>().0),
        [("pick".to_owned(), true)],
        "the arrow runs the change as the person's press"
    );
}

/// Keys that are not the person's (a script driving the window) still choose, and the change an
/// arrow runs names no press of theirs.
#[test]
fn an_arrow_that_is_not_the_persons_names_no_press() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut window = window(described_strip("pick"));
    allowed(&mut window.root_mut::<Described>().0);
    window.note_person_input(false);
    window.tab(false);
    window.key("ArrowRight");
    assert_eq!(
        invoked(&mut window.root_mut::<Described>().0),
        [("pick".to_owned(), false)],
        "the change runs, as no press of the person's"
    );
}

/// An arrow on a strip that chooses several only moves the keyboard: it is credited with
/// nothing, and Space on the segment it reached turns that one on.
#[test]
fn an_arrow_on_a_strip_of_several_choices_runs_nothing() {
    use tilo_ui_app::widget::{Segment, ToggleGroup};
    let _settled = tilo_ui_base::motion::testing::settled();
    let strip = ToggleGroup::multiple(
        vec![Segment::new("Bold"), Segment::new("Italic")],
        vec![false, false],
    )
    .on_chosen_action(tilo_ui_app::widget::test_value_action_binding(
        tilo_actions::ParamType::Array,
    ));
    let mut window = window(strip);
    window.tab(false);
    let right = ActivationKey::Named(tilo_ui_base::winit::keyboard::NamedKey::ArrowRight);
    assert!(
        reaches(&window, right).is_empty(),
        "an arrow moves the keyboard only"
    );
    allowed(&mut window.root_mut::<Unattached<ToggleGroup>>().0);
    window.key("ArrowRight");
    assert_eq!(
        invoked(&mut window.root_mut::<Unattached<ToggleGroup>>().0),
        []
    );
    assert_eq!(
        reaches(&window, ActivationKey::Space).len(),
        1,
        "Space turns it on"
    );
}

/// A button a view describes, whose press runs an action: Enter on it reaches that action, as a
/// click does, and an arrow reaches nothing.
#[test]
fn enter_on_a_described_button_reaches_its_press() {
    use tilo_ui_app::widget::Button;
    use tilo_ui_base::component::Described as _;
    let _settled = tilo_ui_base::motion::testing::settled();
    let bound = tilo_ui_controls::Bind::bound(published("send"));
    let button = Button::from_props(
        "send",
        tilo_ui_controls::widget::button::ButtonProps {
            label: "Send".to_owned(),
            press: tilo_ui_base::component::Event::Action(bound.clone()),
            ..Default::default()
        },
    );
    let described = tilo_ui_base::widget::EventActions::new(
        Box::new(button),
        "send",
        vec![tilo_ui_base::widget::EventAction {
            event: "press".to_owned(),
            emitter: tilo_ui_base::widget::ActionEmitter::new(bound),
        }],
    );
    let mut window = window(described);
    window.tab(false);
    assert_eq!(reaches(&window, ActivationKey::Enter), ["send"]);
    assert!(
        reaches(
            &window,
            ActivationKey::Named(tilo_ui_base::winit::keyboard::NamedKey::ArrowRight)
        )
        .is_empty()
    );
    allowed(&mut window.root_mut::<Described>().0);
    window.key("Enter");
    assert_eq!(
        invoked(&mut window.root_mut::<Described>().0),
        [("send".to_owned(), true)]
    );
}
