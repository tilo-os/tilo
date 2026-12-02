use accesskit::Role as AkRole;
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
use tilo_ui_app::widget::internals::virtual_list::test_support::*;
use tilo_ui_app::widget::internals::virtual_list::*;
use tilo_ui_app::widget::*;
use tilo_ui_base::a11y::Action;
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
use winit::event::*;
use winit::keyboard::*;
/// A transcript's way back is a control, not a picture of one: a reader, an agent and a keyboard
/// find it by the words it says, where the pill is drawn, and taking it goes to the
/// first row the person has not seen.
#[test]
fn the_way_back_is_a_control_a_reader_or_an_agent_can_find_and_take() {
    use accesskit::Role as AkRole;
    use tilo_ui_app::widget::ListRow;
    use tilo_ui_app::widget::jump::Jump;
    use tilo_ui_base::a11y::Action;

    fn transcript(unread: &str) -> VirtualList<VecListModel<u32, u32>> {
        let mut list = VirtualList::new(
            VecListModel::new((0..300_u32).collect(), |item| *item).expect("the rows"),
            40.0,
            |_, _, key| Box::new(ListRow::new(key.to_string(), format!("Item {key}"))) as Element,
        )
        .with_viewport_height(400.0)
        .following_end()
        .unread_from(Some(unread.to_owned()));
        list.set_key_presenting(|id: &str| id.parse::<u32>().ok());
        list
    }
    let words = Jump::Unread.label();

    // A screen reader reads the way back where the pill stands, and takes it.
    let mut reading = Driver::for_root(
        tilo_ui_app::State::new(),
        transcript("250"),
        (320, 568),
        Theme::dark(),
    );
    reading.relayout();
    let (pill, node) = named(&reading.a11y_nodes(), AkRole::Button, &words);
    let bounds = node.bounds().expect("the pill stands where it is drawn");
    assert!(
        bounds.x0 >= 0.0 && bounds.x1 <= 320.0 && bounds.y0 > 0.0 && bounds.y1 <= 568.0,
        "the pill stands inside a window 320 px wide: {bounds:?}"
    );
    assert!(
        bounds.x1 - bounds.x0 > 80.0,
        "its words are whole at 320 px: {bounds:?}"
    );
    reading.relayout();
    assert_eq!(
        reading.a11y_node_named(&words),
        Some(pill),
        "the pill is one control across frames, not a new one each time"
    );
    reading
        .perform_a11y_action(pill, &Action::Activate)
        .expect("an agent presses the way back");
    reading.relayout();
    assert!(
        reading.a11y_node_named(&words).is_none(),
        "taken, the way back offers nothing more"
    );
    let (_, row) = named(&reading.a11y_nodes(), AkRole::ListItem, "Item 250");
    let shown = row.bounds().expect("the first unseen row is drawn");
    assert!(
        shown.y0 >= 0.0 && shown.y1 <= 568.0,
        "the way back went to the first unseen row: {shown:?}"
    );

    // The keyboard reaches it the same way: focus, then Space.
    let mut typing = Driver::for_root(
        tilo_ui_app::State::new(),
        transcript("250"),
        (320, 568),
        Theme::dark(),
    );
    typing.relayout();
    let (pill, _) = named(&typing.a11y_nodes(), AkRole::Button, &words);
    typing
        .perform_a11y_action(pill, &Action::Focus)
        .expect("the way back takes focus");
    typing.key("Space");
    typing.relayout();
    let (_, row) = named(&typing.a11y_nodes(), AkRole::ListItem, "Item 250");
    assert!(
        row.bounds().is_some_and(|at| at.y0 >= 0.0),
        "Space on the focused way back goes to the first unseen row"
    );

    // The node stands exactly where the pointer's press takes the way back.
    let mut pointing = Driver::for_root(
        tilo_ui_app::State::new(),
        transcript("250"),
        (320, 568),
        Theme::dark(),
    );
    pointing.relayout();
    let (_, node) = named(&pointing.a11y_nodes(), AkRole::Button, &words);
    let bounds = node.bounds().expect("the pill stands where it is drawn");
    pointing.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    pointing.relayout();
    let (_, row) = named(&pointing.a11y_nodes(), AkRole::ListItem, "Item 250");
    assert!(
        row.bounds().is_some_and(|at| at.y0 >= 0.0),
        "the node is where the pill is pressed"
    );
}

#[test]
fn a_closed_rows_checkbox_is_one_control_under_one_row() {
    let toggled = Rc::new(Cell::new(None::<bool>));
    let heard = Rc::clone(&toggled);
    let model = VecListModel::new(vec![7_u64], |key| *key).unwrap();
    let list = VirtualList::new(model, 36.0, move |_, _, key| {
        Box::new(
            ListRow::new(key.to_string(), "Buy oat milk").checkbox(false, {
                let heard = Rc::clone(&heard);
                move |on| heard.set(Some(on))
            }),
        ) as Element
    })
    .with_viewport_height(200.0);
    let mut harness = Driver::for_root(tilo_ui_app::State::new(), list, (300, 400), Theme::dark());

    let nodes = harness.a11y_nodes();
    let (row_id, row) = named(&nodes, AkRole::ListItem, "Buy oat milk");
    let controls = inside(&nodes, row_id);
    assert!(
        controls
            .iter()
            .all(|(_, node)| !matches!(node.role(), AkRole::ListItem | AkRole::TreeItem)),
        "the row is one node, not a row inside a row"
    );
    let (checkbox, box_node) = controls
        .iter()
        .find(|(_, node)| node.role() == AkRole::CheckBox)
        .cloned()
        .expect("the row hands over its box");
    assert_eq!(box_node.toggled(), Some(accesskit::Toggled::False));
    assert!(row.bounds().is_some());

    harness
        .perform_a11y_action(checkbox, &Action::Activate)
        .expect("the box is operated");
    assert_eq!(toggled.get(), Some(true), "the tick reaches the row's box");
}

#[test]
fn a_closed_rows_own_controls_are_where_the_row_is() {
    use tilo_ui_app::widget::{Checkbox, Column, Text};

    let done = tilo_ui_base::LocalState::new(false);
    let model = VecListModel::new(vec![7_u64], |key| *key).unwrap();
    let state = done.clone();
    let list = VirtualList::new(model, 40.0, move |_, _, _| {
        Box::new(
            Column::new()
                .push(Box::new(Text::new("Buy oat milk")))
                .push(Box::new(
                    Checkbox::from_state(&state).with_accessible_name("Done"),
                )),
        ) as Element
    })
    .with_viewport_height(200.0);
    let mut harness = Driver::for_root(tilo_ui_app::State::new(), list, (300, 400), Theme::dark());

    let nodes = harness.a11y_nodes();
    let (row_id, row) = named(&nodes, AkRole::ListItem, "Buy oat milk");
    let row_bounds = row.bounds().expect("the row stands where it is drawn");
    let controls = inside(&nodes, row_id);
    let (checkbox, _) = named(&controls, AkRole::CheckBox, "Done");
    let bounds = exported(&nodes, checkbox)
        .bounds()
        .expect("the box stands where it is drawn");
    assert!(
        within(row_bounds, bounds),
        "the box stands inside its row: {bounds:?} not in {row_bounds:?}"
    );

    harness
        .perform_a11y_action(checkbox, &Action::Activate)
        .expect("the box is operated");
    assert!(done.with(|checked| *checked), "the tick reaches the box");
}

/// A row whose view wraps a person's row and the line under it is read once: the person's row
/// is the row's node, never a row inside it, and the line under it and the control beside it are
/// each read once, whether or not the row hands over a control.
#[test]
fn a_wrapped_row_and_the_line_under_it_are_each_read_once() {
    use accesskit::Role as AkRole;
    use tilo_ui_app::widget::{Button, Column, ListRow, Text};

    for with_control in [true, false] {
        let model = VecListModel::new(vec![7_u64], |key| *key).unwrap();
        let list = VirtualList::new(model, 80.0, move |_, _, key| {
            let mut person = Column::new().push(Box::new(
                ListRow::new(key.to_string(), "Grace").note("Away"),
            ));
            if with_control {
                person = person.push(Box::new(Button::new("wave", "Wave")));
            }
            Box::new(
                Column::new()
                    .push(Box::new(person))
                    .push(Box::new(Text::new("Keeps their place private"))),
            ) as Element
        })
        .with_viewport_height(200.0);
        let harness = Driver::for_root(tilo_ui_app::State::new(), list, (300, 400), Theme::dark());

        let nodes = harness.a11y_nodes();
        let (row_id, _) = named(&nodes, AkRole::ListItem, "Grace");
        let under = inside(&nodes, row_id);
        assert!(
            under
                .iter()
                .all(|(_, node)| !matches!(node.role(), AkRole::ListItem | AkRole::TreeItem)),
            "the person's row is the row's node, not a row inside it (control: {with_control})"
        );
        let saying = |word: &str| {
            nodes
                .iter()
                .filter(|(_, node)| {
                    [node.label(), node.description(), node.value()]
                        .into_iter()
                        .flatten()
                        .any(|said| said == word)
                })
                .count()
        };
        assert_eq!(
            saying("Keeps their place private"),
            1,
            "the line under the row is read once (control: {with_control})"
        );
        assert!(
            under
                .iter()
                .any(|(_, node)| node.label() == Some("Keeps their place private")),
            "the line is read within its row (control: {with_control})"
        );
        if with_control {
            assert_eq!(
                under
                    .iter()
                    .filter(
                        |(_, node)| node.role() == AkRole::Button && node.label() == Some("Wave")
                    )
                    .count(),
                1,
                "the row hands over its control once"
            );
        }
    }
}

/// A row holding the line under its text as its own part is one row: the line is read once,
/// within the row, and the row hands over the control beside its text once.
#[test]
fn a_rows_part_below_is_read_once_within_it() {
    use accesskit::Role as AkRole;
    use tilo_ui_app::widget::{Button, ListRow, Text};

    for with_control in [true, false] {
        let model = VecListModel::new(vec![7_u64], |key| *key).unwrap();
        let list = VirtualList::new(model, 80.0, move |_, _, key| {
            let row = ListRow::new(key.to_string(), "Grace")
                .note("Away")
                .below(Box::new(Text::new("Keeps their place private")));
            Box::new(if with_control {
                row.trailing(Box::new(Button::new("wave", "Wave")))
            } else {
                row
            }) as Element
        })
        .with_viewport_height(200.0);
        let harness = Driver::for_root(tilo_ui_app::State::new(), list, (300, 400), Theme::dark());

        let nodes = harness.a11y_nodes();
        let (row_id, _) = named(&nodes, AkRole::ListItem, "Grace");
        let under = inside(&nodes, row_id);
        assert!(
            under
                .iter()
                .all(|(_, node)| !matches!(node.role(), AkRole::ListItem | AkRole::TreeItem)),
            "the person's row is one row (control: {with_control})"
        );
        let saying = |word: &str| {
            nodes
                .iter()
                .filter(|(_, node)| {
                    [node.label(), node.description(), node.value()]
                        .into_iter()
                        .flatten()
                        .any(|said| said == word)
                })
                .count()
        };
        assert_eq!(
            saying("Keeps their place private"),
            1,
            "the line under the text is read once (control: {with_control})"
        );
        assert!(
            under
                .iter()
                .any(|(_, node)| node.label() == Some("Keeps their place private")),
            "the line is read within its row (control: {with_control})"
        );
        if with_control {
            assert_eq!(
                under
                    .iter()
                    .filter(
                        |(_, node)| node.role() == AkRole::Button && node.label() == Some("Wave")
                    )
                    .count(),
                1,
                "the row hands over its control once"
            );
        }
    }
}

/// A message under its hover toolbar is a row that layers its parts. Its editor opens in place,
/// the row is built again taller, and the list stands it at the height it comes to: the rows
/// after it move down, the list's end with them, and a press on the editor's Save, below where
/// the row ended before, reaches Save.
#[test]
fn a_row_that_grows_in_place_takes_its_height_and_its_presses() {
    let editing = Rc::new(Cell::new(None::<u32>));
    let saved = Rc::new(Cell::new(0_usize));
    let build = {
        let editing = Rc::clone(&editing);
        let saved = Rc::clone(&saved);
        move |_: &VecListModel<u32, u32>, _: usize, key: &u32| {
            let mut said = tilo_ui_app::widget::arrange::Stack::stack()
                .push(Box::new(Text::new(&format!("Message {key}"))));
            if editing.get() == Some(*key) {
                let saved = Rc::clone(&saved);
                said = said.push(Box::new(
                    Button::new("save", "Save").on_click(move || saved.set(saved.get() + 1)),
                ));
            }
            Box::new(HoverToolbar::new(
                Box::new(said),
                vec![Box::new(Button::new("edit", "Edit")) as Element],
            )) as Element
        }
    };
    let list = VirtualList::new(
        VecListModel::new((0..4_u32).collect(), |item| *item).expect("the rows"),
        40.0,
        build,
    )
    .with_viewport_height(480.0);
    let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (480, 480), Theme::light());
    window.relayout();
    let box_of = |window: &mut Driver, index: usize| {
        window
            .root_widget_mut()
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<VirtualList<VecListModel<u32, u32>>>())
            .expect("the list")
            .test_row_box(index)
            .expect("the row is placed")
    };
    let closed = box_of(&mut window, 1);
    assert!(
        closed.height() >= 17.0,
        "a row under its toolbar is as tall as what it says: {closed:?}"
    );

    editing.set(Some(1));
    window
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<VirtualList<VecListModel<u32, u32>>>())
        .expect("the list")
        .invalidate_rows([1]);
    for _ in 0..4 {
        window.relayout();
    }
    let (_, save) = named(&window.a11y_nodes(), AkRole::Button, "Save");
    let save = save.bounds().expect("Save is drawn");
    let open = box_of(&mut window, 1);
    let next = box_of(&mut window, 2);
    assert!(
        open.y1 >= save.y1 - 0.5 && open.height() > closed.height(),
        "the row grew to hold its editor: {open:?} holds Save at {save:?} (was {closed:?})"
    );
    assert!(
        next.y0 >= save.y1 - 0.5,
        "the row after it stands below the editor: {next:?}, Save at {save:?}"
    );
    window.click_at((save.x0 + save.x1) / 2.0, (save.y0 + save.y1) / 2.0);
    window.relayout();
    assert_eq!(saved.get(), 1, "the press on Save reached Save");
}

#[test]
fn rows_under_a_finger_stand_a_finger_apart_and_settle() {
    // Under a touch pointer the list holds every row at least a finger's reach tall. Rows whose
    // content comes to less stand that far apart too: a list that held them taller than it laid
    // them never found its end where its heights put it, and asked to lay out again on every pass.
    fn boxes(node: &InspectionNode, name: &str, out: &mut Vec<[f64; 4]>) {
        if node.widget == name {
            out.push(node.rect);
        }
        for child in &node.children {
            boxes(child, name, out);
        }
    }
    let build = |_: &VecListModel<u32, u32>, _: usize, key: &u32| {
        Box::new(Text::new(&format!("Row {key}"))) as Element
    };
    let list = VirtualList::new(
        VecListModel::new((0..3_u32).collect(), |item| *item).expect("the rows"),
        20.0,
        build,
    )
    .fitting_rows();
    let column = tilo_ui_app::widget::arrange::Stack::stack().push(Box::new(list));
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        column,
        (390, 480),
        Theme::light(),
    );
    window.set_interaction_environment(InteractionEnvironment::TOUCH);
    for _ in 0..4 {
        window.relayout();
    }
    assert_eq!(window.take_skip_report(), None, "the list settles");
    let root = window.inspection().root;
    let mut texts = Vec::new();
    boxes(&root, "Text", &mut texts);
    let tops: Vec<f64> = texts.iter().map(|[_, y, _, _]| *y).collect();
    assert_eq!(tops.len(), 3, "every row is drawn: {tops:?}");
    for pair in tops.windows(2) {
        assert!(
            pair[1] - pair[0] >= 47.5,
            "rows stand a finger's reach apart: {tops:?}"
        );
    }
    let mut lists = Vec::new();
    boxes(&root, "VirtualList", &mut lists);
    assert!(
        (lists[0][3] - 144.0).abs() < 0.5,
        "the list is as tall as the rows it holds: {lists:?}"
    );
}

/// A grid of cards, each a card under its hover toolbar: a card that layers its parts stands at the
/// height its content comes to, the line under it starts below it, and a press on the card's own
/// control reaches it.
#[test]
fn a_layered_card_in_a_grid_takes_its_height_and_its_presses() {
    let opened = Rc::new(Cell::new(None::<u32>));
    let build = {
        let opened = Rc::clone(&opened);
        move |_: &VecListModel<u32, u32>, _: usize, key: &u32| {
            let opened = Rc::clone(&opened);
            let key = *key;
            let said = tilo_ui_app::widget::arrange::Stack::stack()
                .push(Box::new(Text::new(&format!("Card {key}"))))
                .push(Box::new(
                    Button::new("open", &format!("Open {key}"))
                        .on_click(move || opened.set(Some(key))),
                ));
            Box::new(HoverToolbar::new(
                Box::new(said),
                vec![Box::new(Button::new("edit", "Edit")) as Element],
            )) as Element
        }
    };
    let columns = Rc::new(GridColumns::new());
    columns.set_count(2);
    let list = VirtualList::new(
        VecListModel::new((0..6_u32).collect(), |item| *item).expect("the cards"),
        40.0,
        build,
    )
    .in_grid(Rc::clone(&columns))
    .with_viewport_height(480.0);
    let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (480, 480), Theme::light());
    for _ in 0..4 {
        window.relayout();
    }
    let nodes = window.a11y_nodes();
    let (_, open) = named(&nodes, AkRole::Button, "Open 2");
    let open = open.bounds().expect("the card's control is drawn");
    let (_, below) = named(&nodes, AkRole::Button, "Open 4");
    let below = below.bounds().expect("the next line's control is drawn");
    assert!(
        below.y0 >= open.y1 - 0.5,
        "the line under it stands below it: Open 4 at {below:?}, Open 2 at {open:?}"
    );
    window.click_at((open.x0 + open.x1) / 2.0, (open.y0 + open.y1) / 2.0);
    window.relayout();
    assert_eq!(opened.get(), Some(2), "the press on Open 2 reached it");
}
