//! Controls of different kinds dropped into one `Row` — the shape of every
//! toolbar and form action row — share a single centre line and meet the
//! fine-pointer minimum target, under every theme the shell ships and at 2×
//! text. Measured through the headless host the shell's inspection tooling
//! uses, so the rects here are the rects a screen reader or `tilo-control`
//! would be handed.
//!
//! A control whose centre drifts from its row-mates by more than half a
//! pixel, or that shrinks below the 32 px target, fails here before it
//! reaches an app.
//!
//! Linked into the `it` umbrella test binary (see `tests/it.rs`), which also
//! carries the test-wide lint allowances.

use std::collections::HashMap;

use tilo_ui_app::State;
use tilo_ui_app::headless::Driver;
use tilo_ui_app::widget::toggle_group::Segment;
use tilo_ui_app::widget::{
    Button, Checkbox, Chip, Container, Dropdown, Row, SearchField, TextInput, Toggle, ToggleGroup,
};
use tilo_ui_base::presence::PathSegment;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_input_widgets::NumberInput;
use vello::kurbo::Rect;

/// Fine-pointer minimum target (HIG §9.6).
const MINIMUM_TARGET: f64 = 32.0;
/// Half a logical pixel: anything larger reads as a visible step.
const CENTRE_TOLERANCE: f64 = 0.5;
/// Slot given to each fluid (percent-width) control so the row measures
/// vertical alignment rather than flex negotiation: `Dropdown` asks for
/// `percent(100%)` and refuses to shrink, which alone would push every later
/// item out of the row.
const FLUID_SLOT_WIDTH: f32 = 220.0;

/// `test_id` of every control in the fixture row, in row order.
const CONTROL_IDS: [&str; 5] = ["save", "toggle", "checkbox", "dropdown", "text_input"];

fn slot(control: Box<dyn Widget>) -> Box<dyn Widget> {
    Box::new(
        Container::new()
            .with_width(FLUID_SLOT_WIDTH)
            .with_child(control),
    )
}

fn fixture_row() -> Box<dyn Widget> {
    Box::new(
        Row::new()
            .no_wrap()
            .push(Box::new(Button::new("save", "Save")))
            .push(Box::new(Toggle::bound("wifi", "wifi")))
            .push(Box::new(Checkbox::bound("agree", "agree")))
            .push(slot(Box::new(Dropdown::new(
                vec!["Low".into(), "High".into()],
                "level",
            ))))
            .push(slot(Box::new(TextInput::new(vec![PathSegment::Field(
                "name".into(),
            )])))),
    )
}

/// The realistic toolbar shape: fixed controls beside one fluid text field
/// laid directly in the row, with no slot around it. This is the row in which
/// the `Toggle` used to be squeezed to zero width (it had the default shrink
/// factor and no measured minimum, so taffy took the whole overflow from it).
const TOOLBAR_IDS: [&str; 4] = ["save", "toggle", "checkbox", "text_input"];

fn toolbar_row() -> Box<dyn Widget> {
    Box::new(
        Row::new()
            .no_wrap()
            .push(Box::new(Button::new("save", "Save")))
            .push(Box::new(Toggle::bound("wifi", "wifi")))
            .push(Box::new(Checkbox::bound("agree", "agree")))
            .push(Box::new(TextInput::new(vec![PathSegment::Field(
                "query".into(),
            )]))),
    )
}

fn control_rects(targets: &HashMap<String, Rect>) -> Vec<(&'static str, Rect)> {
    rects_for(&CONTROL_IDS, targets)
}

fn rects_for(ids: &[&'static str], targets: &HashMap<String, Rect>) -> Vec<(&'static str, Rect)> {
    ids.iter()
        .map(|id| {
            let rect = targets.get(*id).copied().unwrap_or_else(|| {
                let mut keys: Vec<_> = targets.keys().cloned().collect();
                keys.sort();
                panic!("control {id:?} is not addressable; targets: {keys:?}")
            });
            (*id, rect)
        })
        .collect()
}

fn assert_row_is_aligned(label: &str, harness: &Driver) {
    assert_rects_aligned(label, &control_rects(&harness.targets()));
}

fn assert_rects_aligned(label: &str, rects: &[(&'static str, Rect)]) {
    let centre = rects[0].1.center().y;
    for (id, rect) in rects {
        assert!(
            rect.width() > 0.0 && rect.height() > 0.0,
            "{label}: {id} has no geometry: {rect:?}"
        );
        assert!(
            (rect.center().y - centre).abs() <= CENTRE_TOLERANCE,
            "{label}: {id} centre-y {} drifts from the row's {centre} (rect {rect:?})",
            rect.center().y
        );
        assert!(
            rect.height() + 1e-6 >= MINIMUM_TARGET,
            "{label}: {id} is {} px tall, under the {MINIMUM_TARGET} px target",
            rect.height()
        );
        assert!(
            rect.width() + 1e-6 >= MINIMUM_TARGET,
            "{label}: {id} is {} px wide, under the {MINIMUM_TARGET} px target",
            rect.width()
        );
    }
    // Row order is preserved and nothing overlaps its neighbour.
    for pair in rects.windows(2) {
        let (left, right) = (pair[0], pair[1]);
        assert!(
            left.1.x1 <= right.1.x0 + 1e-6,
            "{label}: {} (x1 {}) overlaps {} (x0 {})",
            left.0,
            left.1.x1,
            right.0,
            right.1.x0
        );
    }
}

#[test]
fn mixed_controls_share_one_centre_line_across_themes_scales_and_resize() {
    // Motion reads at its end: this test checks the resting frame.
    let _settled = tilo_ui_base::motion::testing::settled();
    {
        for (name, theme) in [
            ("dark", Theme::dark()),
            ("light", Theme::light()),
            ("high-contrast", Theme::high_contrast()),
        ] {
            let harness = Driver::new_with_theme(State::new(), fixture_row(), (1000, 200), theme);
            assert_row_is_aligned(name, &harness);
        }
    }

    {
        let harness = Driver::new_with_theme(
            State::new(),
            fixture_row(),
            (1200, 240),
            Theme::dark().with_text_scale(2.0),
        );
        assert_row_is_aligned("dark @ 2× text", &harness);
    }

    {
        for (name, theme, viewport) in [
            ("dark", Theme::dark(), (1200, 200)),
            ("light", Theme::light(), (1200, 200)),
            (
                "dark @ 2× text",
                Theme::dark().with_text_scale(2.0),
                (1800, 260),
            ),
        ] {
            let harness = Driver::new_with_theme(State::new(), dense_row(), viewport, theme);
            let rects = rects_for(&DENSE_IDS, &harness.targets());
            let centre = rects[0].1.center().y;
            for (id, rect) in &rects {
                assert!(
                    rect.width() > 0.0 && rect.height() > 0.0,
                    "{name}: {id} has no geometry: {rect:?}"
                );
                assert!(
                    (rect.center().y - centre).abs() <= CENTRE_TOLERANCE,
                    "{name}: {id} centre-y {} drifts from the row's {centre} (rect {rect:?})",
                    rect.center().y
                );
                if *id != "Row[0]/Chip" {
                    assert!(
                        rect.height() + 1e-6 >= MINIMUM_TARGET
                            && rect.width() + 1e-6 >= MINIMUM_TARGET,
                        "{name}: {id} {}×{} is under the {MINIMUM_TARGET} px target",
                        rect.width(),
                        rect.height()
                    );
                }
            }
            for pair in rects.windows(2) {
                let (left, right) = (pair[0], pair[1]);
                assert!(
                    left.1.x1 <= right.1.x0 + 1e-6,
                    "{name}: {} (x1 {}) overlaps {} (x0 {})",
                    left.0,
                    left.1.x1,
                    right.0,
                    right.1.x0
                );
            }
            let (_, field) = rects[6];
            assert!(
                field.x1 <= f64::from(viewport.0) + 1e-6,
                "{name}: the fluid field must end inside the viewport, got x1 {}",
                field.x1
            );
        }
    }

    {
        let mut harness = Driver::new(State::new(), fixture_row(), (1000, 200));
        harness.resize((1400, 320)).expect("resize settles");
        assert_row_is_aligned("dark after resize", &harness);
    }
}

#[test]
fn fixed_controls_keep_their_size_and_labels_beside_fluid_fields() {
    // Motion reads at its end: this test checks the resting frame.
    let _settled = tilo_ui_base::motion::testing::settled();
    // Fixed controls beside a fluid field laid directly in the row: the field
    // takes the remaining width and every fixed control keeps its target size
    // and the shared centre line. Fails before the Toggle pinned `flex_shrink: 0`
    // (its rect came back `x0 == x1`).
    {
        for (name, theme) in [
            ("dark", Theme::dark()),
            ("dark @ 2× text", Theme::dark().with_text_scale(2.0)),
        ] {
            let viewport = (900, 200);
            let harness = Driver::new_with_theme(State::new(), toolbar_row(), viewport, theme);
            let rects = rects_for(&TOOLBAR_IDS, &harness.targets());
            assert_rects_aligned(name, &rects);
            let (_, toggle) = rects[1];
            assert!(
                (toggle.width() - 44.0).abs() < 1e-6,
                "{name}: the toggle must keep its 44 px pill width, got {}",
                toggle.width()
            );
            let (_, field) = rects[3];
            assert!(
                field.x1 <= f64::from(viewport.0) + 1e-6,
                "{name}: the fluid field must end inside the viewport, got x1 {}",
                field.x1
            );
            assert!(
                field.width() > 200.0,
                "{name}: the fluid field should take the remaining width, got {}",
                field.width()
            );
        }
    }

    // A default `Button::new` is a Regular control: 32 px tall at 1×, as wide
    // as its label (at least twice its height). At 2× text the label's line
    // no longer fits, so the face follows the line, and both buttons in the
    // row agree on the new height — measured on the production layout path.
    {
        let at = |scale: f32| {
            let harness = Driver::new_with_theme(
                State::new(),
                dense_row(),
                (1800, 260),
                Theme::dark().with_text_scale(scale),
            );
            let rects = rects_for(&["save", "delete"], &harness.targets());
            (rects[0].1, rects[1].1)
        };
        let (save, delete) = at(1.0);
        assert_eq!(save.height(), 32.0, "1× default: {save:?}");
        assert_eq!(delete.height(), 32.0, "1× destructive: {delete:?}");
        assert!(save.width() >= 64.0 && delete.width() >= 64.0);

        let (save, delete) = at(2.0);
        let scaled_line = 13.0 * 2.0 * 1.3;
        assert!(
            save.height() > scaled_line && save.height() > 32.0,
            "2× default height {} must exceed the {scaled_line} px label line",
            save.height()
        );
        assert_eq!(
            save.height(),
            delete.height(),
            "both default buttons share one height"
        );
    }
}

/// Round two (2026-09-17): the control kinds the first fixture did not hold —
/// an outlined danger button, a chip, a number stepper, a segmented group and
/// a search field — beside the default button and a fluid field. A chip is a
/// 28 px selector by design (HIG §9.6), so this row checks the centre line and
/// overlap for every item and the 32 px target for everything but the chip,
/// whose pointer target is its grown `hit_rect` (covered in `chip::tests`).
const DENSE_IDS: [&str; 7] = [
    "save",
    "delete",
    "Row[0]/Chip",
    "count",
    "view",
    "search",
    "text_input",
];

fn dense_row() -> Box<dyn Widget> {
    Box::new(
        Row::new()
            .no_wrap()
            .push(Box::new(Button::new("save", "Save")))
            .push(Box::new(
                Button::new("delete", "Delete").role(tilo_ui_app::widget::ButtonRole::Destructive),
            ))
            .push(Box::new(Chip::new("Filter").selectable()))
            .push(Box::new(NumberInput::new(3.0).with_id("count")))
            .push(Box::new(
                ToggleGroup::new(vec![Segment::new("List"), Segment::new("Grid")], 0)
                    .with_id("view"),
            ))
            .push(Box::new(SearchField::new().with_id("search")))
            .push(Box::new(TextInput::new(vec![PathSegment::Field(
                "query".into(),
            )]))),
    )
}

/// Under a coarse pointer, a finger's, every control is one rect at least a finger's target
/// square: the face it draws is where it takes a press and the bounds it reports, and the row
/// gives each grown control its room, so no two press areas overlap. A tap at the middle and
/// just inside each edge of a control's reported bounds presses that control and no other, in
/// every shipped theme.
#[test]
fn a_finger_presses_the_control_it_sees_and_no_neighbour() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use tilo_ui_app::widget::ControlSize;
    use tilo_ui_base::interaction::InteractionEnvironment;
    const IDS: [&str; 4] = ["save", "edit", "close", "more"];
    let finger = f64::from(InteractionEnvironment::TOUCH.minimum_target());
    for theme in tilo_ui_base::theme::ALL_PRESETS_FOR_TEST
        .iter()
        .map(|theme| theme())
    {
        let pressed: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let press = |id: &'static str| {
            let pressed = Rc::clone(&pressed);
            move || pressed.borrow_mut().push(id)
        };
        let row = Row::new()
            .no_wrap()
            .push(Box::new(
                Button::new("save", "Save").on_click(press("save")),
            ))
            .push(Box::new(
                Button::new("edit", "Edit")
                    .control_size(ControlSize::Small)
                    .on_click(press("edit")),
            ))
            .push(Box::new(
                Button::icon_only("close", tilo_ui_base::icons::Icon::X, "Close")
                    .on_click(press("close")),
            ))
            .push(Box::new(
                Button::icon_only("more", tilo_ui_base::icons::Icon::MoreHorizontal, "More")
                    .control_size(ControlSize::Small)
                    .on_click(press("more")),
            ))
            .push(Box::new(ToggleGroup::new(
                vec![Segment::new("List"), Segment::new("Grid")],
                0,
            )));
        let mut driver =
            Driver::new_with_theme(State::new(), Box::new(row), (640, 160), theme.clone());
        driver.set_interaction_environment(InteractionEnvironment::TOUCH);
        driver.relayout();
        let targets = driver.targets();
        let faces = rects_for(&IDS, &targets);
        let reported: HashMap<String, Rect> = driver
            .inspection()
            .root
            .nodes()
            .into_iter()
            .filter_map(|node| {
                let id = node.test_id.clone()?;
                let b = node.semantics.as_ref()?.bounds?;
                Some((id, Rect::new(b.x0, b.y0, b.x1, b.y1)))
            })
            .collect();
        let name = &theme.name;
        for (id, face) in &faces {
            assert!(
                face.height() >= finger - 0.01 && face.width() >= finger - 0.01,
                "{name}: {id}'s face {face:?} is under a finger's {finger}"
            );
            let bounds = reported[*id];
            assert!(
                (bounds.x0 - face.x0).abs() < 0.01
                    && (bounds.y0 - face.y0).abs() < 0.01
                    && (bounds.x1 - face.x1).abs() < 0.01
                    && (bounds.y1 - face.y1).abs() < 0.01,
                "{name}: {id} reports {bounds:?} for the face it draws at {face:?}"
            );
        }
        for (i, (a, ra)) in faces.iter().enumerate() {
            for (b, rb) in &faces[i + 1..] {
                assert!(
                    ra.intersect(*rb).area() <= 0.0,
                    "{name}: {a} {ra:?} and {b} {rb:?} overlap"
                );
            }
        }
        let segments = targets
            .iter()
            .find(|(key, _)| key.contains("ToggleGroup") || key.contains("toggle_group"))
            .map(|(_, rect)| *rect);
        if let Some(strip) = segments {
            assert!(
                strip.height() >= finger - 0.01,
                "{name}: the segmented strip {strip:?} is under a finger's {finger}"
            );
        }
        for (id, face) in &faces {
            let inset = 1.0;
            let c = face.center();
            for (x, y) in [
                (c.x, c.y),
                (face.x0 + inset, c.y),
                (face.x1 - inset, c.y),
                (c.x, face.y0 + inset),
                (c.x, face.y1 - inset),
            ] {
                pressed.borrow_mut().clear();
                driver.tap_at(x, y);
                assert_eq!(
                    pressed.borrow().as_slice(),
                    [*id],
                    "{name}: a tap at ({x:.1}, {y:.1}) in {id}'s {face:?}"
                );
            }
        }
    }
}
