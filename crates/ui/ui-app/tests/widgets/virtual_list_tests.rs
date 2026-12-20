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
    let (_, last) = named(&reading.a11y_nodes(), AkRole::ListItem, "Item 299");
    let last = last.bounds().expect("the latest message is visible");
    assert!(
        last.y1 <= bounds.y0,
        "the unread control {bounds:?} covers the last message {last:?}"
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

#[test]
fn inline_actions_preserve_the_height_of_a_wrapped_message_and_its_attachment() {
    let build = |_: &VecListModel<u32, u32>, _: usize, key: &u32| -> Element {
        let body = tilo_ui_app::widget::arrange::Stack::stack()
            .push(Box::new(Text::new(
                "Here are the measurements from the north inlet. Please check the final reading before sending the report.",
            )))
            .push(Box::new(Button::new(&format!("file{key}"), "Measurements.txt")));
        if *key == 0 {
            Box::new(body)
        } else {
            Box::new(HoverToolbar::inline_trailing(
                Box::new(body),
                vec![Box::new(Button::new("reply", "Reply"))],
            ))
        }
    };
    let list = VirtualList::new(
        VecListModel::new(vec![0_u32, 1], |item| *item).expect("the rows"),
        40.0,
        build,
    )
    .with_viewport_height(568.0);
    let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (256, 568), Theme::light());
    window.relayout();
    let list = window
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<VirtualList<VecListModel<u32, u32>>>())
        .expect("the list");
    let plain = list.test_row_box(0).expect("plain message");
    let decorated = list.test_row_box(1).expect("message with actions");
    assert!(plain.height() > 80.0, "the message wraps: {plain:?}");
    assert!(
        (plain.height() - decorated.height()).abs() <= 1.0,
        "the whole attachment must fit with actions: {plain:?}, {decorated:?}"
    );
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

/// The boxes of every widget called `name` in the window, in the order the tree holds them.
fn boxes_of(window: &Driver, name: &str) -> Vec<[f64; 4]> {
    fn walk(node: &InspectionNode, name: &str, out: &mut Vec<[f64; 4]>) {
        if node.widget == name {
            out.push(node.rect);
        }
        for child in &node.children {
            walk(child, name, out);
        }
    }
    let mut out = Vec::new();
    walk(&window.inspection().root, name, &mut out);
    out
}

/// Rows of a fixed 20 px, under a heading for each three of them when `grouped`.
struct Spaced {
    count: usize,
    grouped: bool,
}

impl ListModel for Spaced {
    type Key = usize;

    fn len(&self) -> usize {
        self.count
    }

    fn key_at(&self, index: usize) -> Option<usize> {
        (index < self.count).then_some(index)
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.count).then_some(*key)
    }

    fn group_at(&self, index: usize) -> Option<RowGroup> {
        self.grouped
            .then(|| RowGroup::heading(format!("Group {}", index / 3)))
    }
}

/// A list as tall as its `count` rows of 20 px, in a column at the top of a window, reached
/// by `environment` at `scale`, run until it rests.
fn spaced_column(
    count: usize,
    grouped: bool,
    environment: InteractionEnvironment,
    scale: f64,
) -> Driver {
    let list = VirtualList::new(
        Spaced { count, grouped },
        20.0,
        |_: &Spaced, _, _: &usize| Box::new(Spacer::fixed(20.0)) as Element,
    )
    .fitting_rows();
    let column = tilo_ui_app::widget::arrange::Stack::stack()
        .fill_width()
        .push(Box::new(list));
    let mut window = Driver::for_root(
        tilo_ui_app::State::new(),
        column,
        (390, 480),
        Theme::light(),
    );
    window.set_input_scale(scale).expect("a scale");
    window.set_interaction_environment(environment);
    for _ in 0..4 {
        window.relayout();
    }
    window
}

/// A list of ten thousand rows of 20 px, each naming itself, as tall as its rows.
fn named_list() -> VirtualList<Spaced> {
    VirtualList::new(
        Spaced {
            count: 10_000,
            grouped: false,
        },
        20.0,
        |_, _, key| Box::new(Spacer::fixed(20.0).with_id(format!("row-{key}"))) as Element,
    )
    .fitting_rows()
}

/// The window a list test drives, 480 px high with its content at the top.
fn list_window(root: Box<dyn Widget>) -> Driver {
    Driver::new_with_theme(tilo_ui_app::State::new(), root, (390, 480), Theme::light())
}

/// Assert `window`'s list mounts exactly the rows of a view `height` px tall.
fn assert_rows(window: &Driver, height: f64, what: &str) {
    let top = -boxes_of(window, "VirtualList")[0][1];
    crate::support::assert_band_rows(window, top, top + height, what);
}

#[test]
fn a_list_nothing_clips_holds_the_rows_the_view_shows() {
    // A list as tall as its rows mounts the rows the view that clips it shows: the window or a view's band.
    let _settled = tilo_ui_base::motion::testing::settled();
    let column = tilo_ui_app::widget::arrange::Stack::stack()
        .fill_width()
        .push(Box::new(Spacer::fixed(100.0)))
        .push(Box::new(named_list()));
    let mut window = list_window(Box::new(column));
    assert!(
        crate::support::settle_within(&mut window, 8),
        "the list rests"
    );
    assert_rows(&window, 480.0, "the window's rows are mounted");

    // A taller window mounts the rows it newly shows, in the frame that resizes it.
    window.resize((390, 3000)).expect("the window grows taller");
    let mut frames = 0;
    while window.frame_owed() && frames < 8 {
        let _ = window.poll_frame();
        frames += 1;
    }
    assert_rows(&window, 3000.0, "the taller window's rows are mounted");
    assert!(frames <= 1, "a taller window fills in {frames} frames");

    // In a scroll view the band is the view's, and it moves with the scroll.
    let scroll = Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(named_list()));
    let mut window = list_window(Box::new(scroll));
    assert!(
        crate::support::settle_within(&mut window, 8),
        "the view rests"
    );
    assert_rows(&window, 480.0, "the view's rows are mounted");
    window.hover_at(195.0, 240.0);
    window.scroll(0.0, -1.0);
    let top = boxes_of(&window, "VirtualList")[0][1];
    assert!((top + 60.0).abs() < 0.5, "the list stands 60 px up");
    assert!(
        crate::support::settle_within(&mut window, 8),
        "the scrolled view rests"
    );
    assert_rows(&window, 480.0, "the scrolled view's rows are mounted");
}

/// Rests with the band mid-line and with its edges on line boundaries, at scales 1 and 1.5: the remount check compares whole lines, not the band.
#[test]
fn a_grid_that_fits_its_rows_rests_at_any_band() {
    let columns = Rc::new(GridColumns::new());
    columns.set_count(3);
    let scroll = Scrollable::new_vertical()
        .fill_parent_height()
        .with_child(Box::new(named_list().in_grid(Rc::clone(&columns))));
    let mut window = list_window(Box::new(scroll));
    for (scale, turn) in [(1.0, 40.0), (1.5, 20.0), (1.0, 30.0)] {
        window.set_input_scale(scale).expect("a display scale");
        window.scroll(0.0, -turn);
        assert!(
            crate::support::settle_within(&mut window, 8),
            "the grid rests"
        );
    }
    let cards = boxes_of(&window, "Spacer");
    assert!(
        cards.len() >= 3 && (cards[0][1] - cards[2][1]).abs() < 0.5,
        "whole line"
    );
}

#[test]
fn rows_under_a_finger_stand_a_finger_apart_and_settle() {
    // Under a touch pointer the list holds every row at least a finger's reach tall. Rows whose
    // content comes to less stand that far apart too: a list that held them taller than it laid
    // them never found its end where its heights put it, and asked to lay out again on every pass.
    // The reach stands on whole device pixels: at 1.1x it is 53 of them.
    for (scale, pitch) in [(1.0, 48.0), (1.25, 60.0 / 1.25), (1.1, 53.0 / 1.1)] {
        let mut window = spaced_column(3, false, InteractionEnvironment::TOUCH, scale);
        assert_eq!(
            window.take_skip_report(),
            None,
            "the list settles at {scale}x"
        );
        let tops: Vec<f64> = boxes_of(&window, "Spacer")
            .iter()
            .map(|row| row[1])
            .collect();
        assert_eq!(tops.len(), 3, "every row is drawn at {scale}x: {tops:?}");
        for pair in tops.windows(2) {
            assert!(
                (pair[1] - pair[0] - pitch).abs() < 0.05,
                "rows stand {pitch} apart at {scale}x: {tops:?}"
            );
        }
        let list = boxes_of(&window, "VirtualList")[0];
        let end = list[1] + list[3];
        assert!(
            (end - tops[2] - pitch).abs() < 0.05,
            "the list ends {pitch} under its last row at {scale}x: {list:?} holds {tops:?}"
        );
    }
}

#[test]
fn rows_under_a_mouse_stand_at_their_own_height() {
    // A fine pointer reaches a short row: the rows stand at what they hold.
    let mut window = spaced_column(3, false, InteractionEnvironment::POINTER, 1.0);
    assert_eq!(window.take_skip_report(), None, "the list settles");
    let tops: Vec<f64> = boxes_of(&window, "Spacer")
        .iter()
        .map(|row| row[1])
        .collect();
    assert_eq!(tops.len(), 3, "every row is drawn: {tops:?}");
    assert_eq!(
        tops,
        vec![tops[0], tops[0] + 20.0, tops[0] + 40.0],
        "the rows stand 20 px apart"
    );
}

/// The heading over the group `group` of a [`Spaced`] list: the control its band is.
fn heading_of(window: &Driver, group: usize) -> accesskit::Rect {
    let name = format!("Group {group}");
    window
        .a11y_nodes()
        .into_iter()
        .find(|(_, node)| {
            node.role() == AkRole::Button
                && node.label().is_some_and(|label| label.starts_with(&name))
        })
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("the heading {name} is drawn"))
}

/// A list of `count` rows `row` px tall that scrolls itself in a 480 px window, estimated at
/// `estimate` a row, reached by a finger.
fn spaced_scroller(count: usize, grouped: bool, row: f32, estimate: f32) -> Driver {
    let list = VirtualList::new(
        Spaced { count, grouped },
        estimate,
        move |_: &Spaced, _, _: &usize| Box::new(Spacer::fixed(row)) as Element,
    )
    .with_viewport_height(480.0);
    let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (390, 480), Theme::light());
    window.set_interaction_environment(InteractionEnvironment::TOUCH);
    window.relayout();
    window
}

/// The row at the top of a [`spaced_scroller`], how far into it the view reads, and its height.
fn read_top(window: &mut Driver) -> (usize, f64, f64) {
    let view = spaced_list(window).test_viewport();
    let top = view.hit_test(0.0).expect("a row at the top");
    let into = -view.item_view_top(top).expect("its place");
    (top, into, view.item_height(top).expect("its height"))
}

/// Scroll a [`spaced_scroller`] so its view reads `into` px into the row `index`, and lay it out.
fn read_into(window: &mut Driver, index: usize, into: f64) {
    for _ in 0..4 {
        let top = spaced_list(window)
            .test_viewport()
            .item_top(index)
            .expect("the row");
        spaced_list(window).set_scroll_offset(top + into);
        window.relayout();
    }
    let (top, read, _) = read_top(window);
    assert!(
        top == index && (read - into).abs() < 0.5,
        "the view reads {into} into {index}, not {read} into {top}"
    );
}

/// Take up a mouse and let the list lay out what it measures again.
fn take_up_a_mouse(window: &mut Driver) {
    window.set_interaction_environment(InteractionEnvironment::POINTER);
    for _ in 0..4 {
        window.relayout();
    }
    assert_eq!(window.take_skip_report(), None, "the list settles");
}

fn spaced_list(window: &mut Driver) -> &mut VirtualList<Spaced> {
    window
        .root_widget_mut()
        .as_any_mut()
        .and_then(|any| any.downcast_mut::<VirtualList<Spaced>>())
        .expect("the list")
}

#[test]
fn a_finger_reaches_the_row_under_a_heading_whole() {
    // The band of a heading is the heading's: a press there opens no row. The row under it is a
    // finger's reach tall itself, and the next group's heading stands right under the reach of
    // the row above it.
    let list = VirtualList::new(
        Spaced {
            count: 6,
            grouped: true,
        },
        20.0,
        |_: &Spaced, _, _: &usize| Box::new(Spacer::fixed(20.0)) as Element,
    )
    .with_viewport_height(480.0);
    let mut window = Driver::for_root(tilo_ui_app::State::new(), list, (390, 480), Theme::light());
    window.set_interaction_environment(InteractionEnvironment::TOUCH);
    for _ in 0..4 {
        window.relayout();
    }
    assert_eq!(window.take_skip_report(), None, "the list settles");
    let tops: Vec<f64> = boxes_of(&window, "Spacer")
        .iter()
        .map(|row| row[1])
        .collect();
    assert_eq!(tops.len(), 6, "every row is drawn: {tops:?}");
    let heading = heading_of(&window, 1);
    for (at, pair) in tops.windows(2).enumerate() {
        let apart = pair[1] - pair[0];
        let band = if at == 2 {
            heading.y1 - heading.y0
        } else {
            0.0
        };
        assert!(
            (apart - 48.0 - band).abs() < 0.5,
            "row {at} is a finger's reach, then its heading's band of {band}: {tops:?}"
        );
    }
    assert!(
        (heading.y0 - (tops[2] + 48.0)).abs() < 0.5,
        "the heading stands under the reach of the row above it: {heading:?} after {tops:?}"
    );

    window.tap_at(100.0, (heading.y0 + heading.y1) / 2.0);
    window.relayout();
    assert!(
        spaced_list(&mut window)
            .selection()
            .stored_keys()
            .next()
            .is_none(),
        "a press on the band opens no row"
    );
    window.tap_at(100.0, tops[0] + 10.0);
    window.relayout();
    assert!(
        spaced_list(&mut window).selection().is_selected(&0_usize),
        "a press on a row reaches it"
    );
}

#[test]
fn a_heading_responds_to_hover_and_cancels_a_press_outside() {
    let mut window = spaced_scroller(6, true, 20.0, 20.0);
    take_up_a_mouse(&mut window);
    let second = heading_of(&window, 1);
    let heading = heading_of(&window, 0);
    let y = f64::midpoint(heading.y0, heading.y1);
    let idle = window.render_rgba();
    window.hover_at(120.0, y);
    let hover = window.render_rgba();
    let sample = |image: &[u8]| {
        tilo_ui_base::offscreen::OffscreenRenderer::sample(
            image,
            390,
            120,
            tilo_ui_base::num::u32_of_f64(y),
        )
    };
    assert_ne!(
        sample(&idle),
        sample(&hover),
        "the whole heading answers a pointer"
    );
    window.press_and_hold_at(120.0, y);
    assert_ne!(
        sample(&hover),
        sample(&window.render_rgba()),
        "press feedback"
    );
    window.hover_at(120.0, heading.y1 + 10.0);
    window.release_here();
    window.relayout();
    assert_eq!(heading_of(&window, 1), second);
    assert!(
        spaced_list(&mut window)
            .selection()
            .stored_keys()
            .next()
            .is_none()
    );
    window.tap_at(120.0, y);
    window.relayout();
    assert!(heading_of(&window, 1).y0 < second.y0);
}

#[test]
fn a_closed_group_keeps_its_band_when_the_finger_goes() {
    // A closed group's rows fold under its heading, measured as the band alone: a mouse taken up
    // after keeps that band, and the list still ends where the closed heading does.
    let mut window = spaced_column(6, true, InteractionEnvironment::TOUCH, 1.0);
    let heading = heading_of(&window, 1);
    window.tap_at(100.0, (heading.y0 + heading.y1) / 2.0);
    for _ in 0..4 {
        window.relayout();
    }
    window.set_interaction_environment(InteractionEnvironment::POINTER);
    for _ in 0..4 {
        window.relayout();
    }
    assert_eq!(window.take_skip_report(), None, "the list settles");
    let heading = heading_of(&window, 1);
    let list = boxes_of(&window, "VirtualList")[0];
    assert!(
        (list[1] + list[3] - heading.y1).abs() < 0.5,
        "the list ends where its closed group's heading does: {list:?}, {heading:?}"
    );
}

#[test]
fn rows_measured_under_a_finger_come_back_to_their_height_under_a_mouse() {
    // Every row of a long list is laid under a finger, at a finger's reach, and the list is
    // reached by a mouse after: no row keeps the reach. Each comes back to what it holds where
    // the list lays it out again, and to the estimate until then: the 24 px a row holds is not
    // known for a row last laid at the reach.
    let count = 2_000;
    let mut window = spaced_scroller(count, false, 24.0, 20.0);
    for key in (0..count).step_by(8) {
        spaced_list(&mut window).reveal(&key);
        window.relayout();
    }
    let view = spaced_list(&mut window).test_viewport();
    assert_eq!(
        view.item_height(1_000),
        Some(48.0),
        "under a finger a row is a finger's reach"
    );
    take_up_a_mouse(&mut window);
    let view = spaced_list(&mut window).test_viewport();
    let heights: Vec<f64> = (0..count)
        .map(|index| view.item_height(index).expect("a row"))
        .collect();
    let off = heights
        .iter()
        .position(|height| *height != 20.0 && *height != 24.0);
    assert_eq!(
        off,
        None,
        "every row stands at what it holds or at the estimate, none at the reach: {:?}",
        off.map(|index| heights[index])
    );
    let (top, _, height) = read_top(&mut window);
    assert_eq!(
        height, 24.0,
        "the rows the list shows are measured again: row {top}"
    );
}

#[test]
fn rows_measured_under_a_finger_at_a_fractional_scale_come_back_under_a_mouse() {
    // At 1.25x and 1.1x the reach stands on whole device pixels, 60 and 53 of them: the rows a
    // finger held there come back to what they hold under a mouse, as at 1x.
    for (scale, reach) in [(1.25, 60.0 / 1.25), (1.1, 53.0 / 1.1)] {
        let mut window = spaced_scroller(200, false, 24.0, 20.0);
        window.set_input_scale(scale).expect("a scale");
        window.relayout();
        for key in (0..200).step_by(8) {
            spaced_list(&mut window).reveal(&key);
            window.relayout();
        }
        let view = spaced_list(&mut window).test_viewport();
        let held = view.item_height(100).expect("a row");
        assert!(
            (held - reach).abs() < 0.05,
            "under a finger a row is the reach at {scale}x: {held}"
        );
        take_up_a_mouse(&mut window);
        let view = spaced_list(&mut window).test_viewport();
        let off = (0..200)
            .map(|index| view.item_height(index).expect("a row"))
            .find(|height| *height > 24.5);
        // A row stands at the estimate or at what it holds on the device pixels, 26 of them
        // (23.6 px) at 1.1x.
        assert_eq!(off, None, "no row keeps the reach at {scale}x");
    }
}

#[test]
fn the_row_read_at_the_top_stays_there_when_the_finger_goes() {
    // Deep in a long list, part way into a row: when the person takes up a mouse the rows come to
    // what they hold, and the row at the top stays there, as far into it as it was read. The
    // rows hold 36 px, the list estimates them at 56 and a finger holds them at 48: the share
    // read is the row's own, not the estimate's.
    let mut window = spaced_scroller(2_000, false, 36.0, 56.0);
    read_into(&mut window, 1_000, 40.0);
    take_up_a_mouse(&mut window);
    let (top, into, height) = read_top(&mut window);
    assert_eq!(
        (top, height),
        (1_000, 36.0),
        "the same row is at the top, at what it holds"
    );
    assert!(
        (into - 40.0 * 36.0 / 48.0).abs() < 0.5,
        "as far into it as it was read, 40 of 48: {into}"
    );
}

#[test]
fn a_group_s_first_row_read_at_the_top_stays_there_when_the_finger_goes() {
    // The row read at the top starts a group: it holds the heading's band over it, and the view
    // stays as far into the whole of it as it was read.
    let mut window = spaced_scroller(2_001, true, 36.0, 56.0);
    read_into(&mut window, 999, 4.0);
    let before = read_top(&mut window).2;
    assert!(before > 48.5, "the row starts a group: {before}");
    // The same row under a mouse alone: its band and what it holds.
    let mut mouse = spaced_scroller(2_001, true, 36.0, 56.0);
    mouse.set_interaction_environment(InteractionEnvironment::POINTER);
    read_into(&mut mouse, 999, 4.0);
    let at_rest = read_top(&mut mouse).2;
    assert!(
        at_rest > 36.5 && at_rest < before,
        "a band over 36 px: {at_rest}"
    );
    read_into(&mut window, 999, before - 18.0);
    take_up_a_mouse(&mut window);
    let (top, into, height) = read_top(&mut window);
    assert_eq!(
        (top, height),
        (999, at_rest),
        "the same row is at the top, at rest"
    );
    assert!(
        (into - (before - 18.0) * at_rest / before).abs() < 0.5,
        "as far into it as it was read: {into} of {height}"
    );
}

#[test]
fn a_closed_group_off_screen_keeps_its_band_when_the_finger_goes() {
    // A group closed further down the list folds its rows under its heading, the first measured
    // as the band alone. A mouse taken up while it is off screen keeps that band.
    let mut window = spaced_scroller(60, true, 24.0, 20.0);
    read_into(&mut window, 45, 0.0);
    let heading = heading_of(&window, 15);
    window.tap_at(100.0, (heading.y0 + heading.y1) / 2.0);
    for _ in 0..4 {
        window.relayout();
    }
    let folded = |window: &mut Driver| {
        let view = spaced_list(window).test_viewport();
        [45, 46, 47].map(|index| view.item_height(index).expect("the row"))
    };
    let closed = folded(&mut window);
    assert!(
        closed[0] > 0.5 && closed[1] == 0.0 && closed[2] == 0.0,
        "the group closed under its band: {closed:?}"
    );
    spaced_list(&mut window).set_scroll_offset(0.0);
    for _ in 0..4 {
        window.relayout();
    }
    take_up_a_mouse(&mut window);
    assert_eq!(
        folded(&mut window),
        closed,
        "the closed group keeps its band off screen"
    );
}

#[test]
fn a_table_measured_under_a_finger_comes_back_to_its_height_under_a_mouse() {
    // A table's rows are measured at least a finger's reach tall under touch; a mouse taken up
    // after brings the table back to the height a table only ever reached by a mouse has.
    use tilo_ui_app::widget::data_table::{ColumnDef, ColumnWidth, DataTable};
    struct Table(DataTable<usize>);
    impl tilo_ui_base::widget::Decorator for Table {
        type Inner = DataTable<usize>;
        fn inner(&self) -> &Self::Inner {
            &self.0
        }
        fn inner_mut(&mut self) -> &mut Self::Inner {
            &mut self.0
        }
        fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
            Some(self)
        }
    }
    let table = || {
        let mut table = DataTable::new(vec![
            ColumnDef::new("mark", "Mark", ColumnWidth::Flex(1.0))
                .with_widget(|_: &usize, _| Box::new(Spacer::fixed(40.0)) as Element),
        ]);
        table.set_rows((0..10_000).collect());
        Driver::new(
            tilo_ui_app::State::new(),
            Box::new(Table(table)),
            (400, 480),
        )
    };
    let height = |window: &mut Driver| {
        window
            .with_widget_mut::<Table, _>(|table| table.0.content_height())
            .expect("the table")
    };
    // Rows holding a control are measured where the table shows them: it is read a screen at a
    // time from the top to deep into it, and back.
    let read_down = |window: &mut Driver| {
        for screen in (0..20_u16).chain([0]) {
            window
                .with_widget_mut::<Table, _>(|table| {
                    table.0.set_scroll_y(f32::from(screen) * 400.0)
                })
                .expect("the table");
            window.relayout();
        }
    };
    let mut mouse = table();
    mouse.set_interaction_environment(InteractionEnvironment::POINTER);
    read_down(&mut mouse);
    let only_mouse = height(&mut mouse);
    let mut window = table();
    window.set_interaction_environment(InteractionEnvironment::TOUCH);
    read_down(&mut window);
    let touched = height(&mut window);
    assert!(
        touched > only_mouse,
        "under a finger the rows are taller: {touched}"
    );
    // Taken up by a mouse, and read the same way again, it comes to the table only a mouse read:
    // no row the finger held at its reach keeps it.
    window.set_interaction_environment(InteractionEnvironment::POINTER);
    read_down(&mut window);
    read_down(&mut mouse);
    let only_mouse = height(&mut mouse);
    let back = height(&mut window);
    assert!(
        (back - only_mouse).abs() < 0.5 && back < touched,
        "the table comes back to {only_mouse}, not {back}"
    )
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
