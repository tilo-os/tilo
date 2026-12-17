//! The pointer over the toolkit's pressable controls, driven through the app's own input path: a
//! pointer that leaves the window leaves no hovered face behind, a click acts on its release over
//! the target it began on, and a drag takes hold on its press and keeps the pointer until it lets go.

#![cfg(not(target_arch = "wasm32"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test fixture: a failure is the assertion"
)]

use std::cell::Cell;
use std::rc::Rc;

use vello::kurbo::{Point, Rect};

use crate::app::driver::Driver;
use crate::state::State;
use crate::widget::{Checkbox, ColorSwatch, ColorSwatchPicker, Column, Slider, Stepper, Toggle};
use crate::widget::{Toolbar, breadcrumb::Breadcrumb, toolbar::Orientation};
use tilo_ui_base::LocalState;
use tilo_ui_base::offscreen::OffscreenRenderer;
use tilo_ui_base::synthetic_input::PointerAction;
use tilo_ui_base::widget::Widget;
use tilo_ui_input_widgets::Link;

const VIEWPORT: (u32, u32) = (320, 240);

/// Below every control here: the controls stand at the top of a column that leaves the rest of
/// the window empty.
const AWAY: f64 = 220.0;

fn driver(control: impl Widget + 'static) -> Driver {
    Driver::for_root(
        State::new(),
        Column::new()
            .with_no_padding()
            .with_intrinsic_height()
            .push(Box::new(control)),
        VIEWPORT,
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    )
}

fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let counted = Rc::clone(&count);
    (count, move || counted.set(counted.get() + 1))
}

fn differ(a: &[u8], b: &[u8]) -> usize {
    OffscreenRenderer::pixels_differing_beyond_aa(a, b)
}

/// The pointer comes onto the control at `at`, then leaves the window with no move across the
/// control after it: nothing of the hovered face remains.
fn leaves_no_hover(driver: &mut Driver, at: Point, control: &str) {
    let at_rest = driver.render_rgba();
    driver.hover_at(at.x, at.y);
    assert!(
        differ(&driver.render_rgba(), &at_rest) > 0,
        "{control}: the pointer over it shows"
    );
    driver.send(&PointerAction::Leave.event(1.0));
    assert_eq!(
        differ(&driver.render_rgba(), &at_rest),
        0,
        "{control}: no pixel still looks hovered once the pointer left the window"
    );
}

/// A press on the control at `at` that slides straight down off it before its release does
/// nothing (straight down, so a switch's knob is not dragged across); the same press released
/// where it began acts once.
fn acts_on_release(driver: &mut Driver, at: Point, acted: &dyn Fn() -> u32, control: &str) {
    driver.press_and_hold_at(at.x, at.y);
    assert_eq!(acted(), 0, "{control}: a press alone does nothing yet");
    driver.hover_at(at.x, AWAY);
    driver.release_here();
    assert_eq!(
        acted(),
        0,
        "{control}: a press slid off before its release does nothing"
    );

    driver.press_and_hold_at(at.x, at.y);
    driver.release_here();
    assert_eq!(acted(), 1, "{control}: a press released on it acts once");
}

fn rect_of<W: Widget + 'static>(driver: &mut Driver, rect: impl Fn(&W) -> Rect) -> Rect {
    rect(
        driver
            .widget_mut::<W>()
            .expect("the control is in the window"),
    )
}

#[test]
fn a_switch_and_a_checkbox_clear_their_hover_and_flip_on_release() {
    let (flips, flip) = counter();
    let switch = Toggle::given("wifi", false).on_choose("wifi", move |_| flip());
    let mut window = driver(switch);
    let at = rect_of::<Toggle>(&mut window, Widget::get_rect).center();
    leaves_no_hover(&mut window, at, "switch");
    acts_on_release(&mut window, at, &|| flips.get(), "switch");

    let (flips, flip) = counter();
    let row = Toggle::given("wifi", false)
        .with_label("Wi-Fi")
        .on_choose("wifi", move |_| flip());
    let mut window = driver(row);
    let rect = rect_of::<Toggle>(&mut window, Widget::get_rect);
    let words = Point::new(rect.x0 + 10.0, rect.center().y);
    leaves_no_hover(&mut window, words, "labelled switch");
    acts_on_release(&mut window, words, &|| flips.get(), "labelled switch");

    let checked = LocalState::new(false);
    let mut window = driver(Checkbox::from_state(&checked));
    let at = rect_of::<Checkbox>(&mut window, Widget::get_rect).center();
    leaves_no_hover(&mut window, at, "checkbox");
    acts_on_release(&mut window, at, &|| u32::from(checked.get()), "checkbox");
}

#[test]
fn a_held_switch_knob_still_drags_and_a_leave_keeps_the_drag() {
    let on = LocalState::new(false);
    let mut window = driver(Toggle::from_state(&on));
    let track = rect_of::<Toggle>(&mut window, Widget::get_rect);
    let knob = Point::new(track.x0 + track.height() / 2.0, track.center().y);
    window.press_and_hold_at(knob.x, knob.y);
    assert!(
        window
            .widget_mut::<Toggle>()
            .unwrap()
            .wants_pointer_capture(),
        "the held knob keeps the pointer"
    );
    window.hover_at(track.x1 + 40.0, knob.y);
    window.send(&PointerAction::Leave.event(1.0));
    window.release_here();
    assert!(
        on.get(),
        "the knob dragged across turns the switch on, a leave notwithstanding"
    );
}

#[test]
fn a_swatch_clears_its_hover_and_is_chosen_on_release() {
    let (chosen, choose) = counter();
    let picker = ColorSwatchPicker::new(
        [
            ColorSwatch::named(vello::peniko::Color::from_rgb8(0xd0, 0x30, 0x30), "Red"),
            ColorSwatch::named(vello::peniko::Color::from_rgb8(0x30, 0x90, 0x30), "Green"),
            ColorSwatch::named(vello::peniko::Color::from_rgb8(0x30, 0x50, 0xd0), "Blue"),
        ],
        3,
    )
    .on_change(move |_| choose());
    let mut window = driver(picker);
    let swatch = |window: &mut Driver, index: usize| {
        rect_of::<ColorSwatchPicker>(window, |picker| {
            picker.synthetic_accessibility_rect(&[index]).unwrap()
        })
        .center()
    };
    let second = swatch(&mut window, 1);
    leaves_no_hover(&mut window, second, "colour swatch");
    acts_on_release(&mut window, second, &|| chosen.get(), "colour swatch");

    // A press slid onto another swatch chooses neither.
    let third = swatch(&mut window, 2);
    window.press_and_hold_at(second.x, second.y);
    window.hover_at(third.x, third.y);
    window.release_here();
    assert_eq!(
        chosen.get(),
        1,
        "a press slid onto another swatch chooses nothing"
    );
}

#[test]
fn a_stepper_station_clears_its_hover_and_goes_on_release() {
    let (went, go) = counter();
    let stepper = Stepper::new(vec!["Pick".into(), "Write".into(), "Check".into()])
        .current(2)
        .on_station(move |_| go());
    let mut window = driver(stepper);
    let first = rect_of::<Stepper>(&mut window, |stepper| stepper.station_rects()[0]).center();
    leaves_no_hover(&mut window, first, "stepper station");
    acts_on_release(&mut window, first, &|| went.get(), "stepper station");
}

#[test]
fn a_breadcrumb_segment_clears_its_hover_and_navigates_on_release() {
    let (went, go) = counter();
    let trail = Breadcrumb::new(vec!["home".into(), "docs".into(), "readme.md".into()])
        .on_navigate(move |_| go());
    let mut window = driver(trail);
    let home = rect_of::<Breadcrumb>(&mut window, |trail| trail.segment_rects()[0].1).center();
    leaves_no_hover(&mut window, home, "breadcrumb segment");
    acts_on_release(&mut window, home, &|| went.get(), "breadcrumb segment");
}

#[test]
fn a_link_clears_its_hover_and_opens_on_release() {
    let (opened, open) = counter();
    let mut window = driver(Link::new("https://example.com").on_click(open));
    let at = rect_of::<Link>(&mut window, Link::target).center();
    leaves_no_hover(&mut window, at, "link");
    acts_on_release(&mut window, at, &|| opened.get(), "link");
}

#[test]
fn a_toolbar_command_clears_its_hover_and_runs_on_release() {
    let (ran, run) = counter();
    let bar = Toolbar::new(Orientation::Horizontal).push_button("Save", run);
    let mut window = driver(bar);
    let save = rect_of::<Toolbar>(&mut window, |bar| bar.item_rect(0).unwrap()).center();
    leaves_no_hover(&mut window, save, "toolbar command");
    acts_on_release(&mut window, save, &|| ran.get(), "toolbar command");

    // A press the leave ended runs nothing when its release comes back over the command.
    window.press_and_hold_at(save.x, save.y);
    window.send(&PointerAction::Leave.event(1.0));
    window.hover_at(save.x, save.y);
    window.release_here();
    assert_eq!(ran.get(), 1, "a press the pointer leave ended runs nothing");
}

#[test]
fn a_slider_clears_its_hover_and_still_takes_hold_on_the_press() {
    let value = LocalState::new(0.5);
    let mut window = driver(Slider::from_state(&value));
    let track = rect_of::<Slider>(&mut window, Slider::track_rect);
    let start = Point::new(track.x0 + track.width() * 0.25, track.center().y);
    leaves_no_hover(&mut window, start, "slider");

    // The press takes hold and moves the value at once, before any release.
    window.press_and_hold_at(start.x, start.y);
    let pressed = value.get();
    assert!(
        pressed < 0.4,
        "the press moves the value there at once: {pressed}"
    );
    assert!(
        window
            .widget_mut::<Slider>()
            .unwrap()
            .wants_pointer_capture(),
        "the held slider keeps the pointer"
    );

    // The held slider follows the pointer well past its own box, and a leave keeps the hold.
    window.hover_at(track.x1 + 60.0, AWAY);
    assert!(
        value.get() > 0.99,
        "the drag follows the pointer past the end: {}",
        value.get()
    );
    window.send(&PointerAction::Leave.event(1.0));
    assert!(
        window.widget_mut::<Slider>().unwrap().is_held(),
        "a pointer that leaves the window does not end the drag"
    );
    window.hover_at(start.x, start.y);
    window.release_here();
    let let_go = value.get();
    assert!(
        !window.widget_mut::<Slider>().unwrap().is_held(),
        "the release lets go"
    );
    window.hover_at(track.x1, track.center().y);
    assert!(
        (value.get() - let_go).abs() < f64::EPSILON,
        "a move after the release drags nothing"
    );
}

#[test]
fn a_button_and_a_chip_clear_their_hover_and_act_on_release() {
    let (clicked, click) = counter();
    let mut window = driver(crate::widget::Button::new("save", "Save").on_click(click));
    let at = rect_of::<crate::widget::Button>(&mut window, Widget::get_rect).center();
    leaves_no_hover(&mut window, at, "button");
    acts_on_release(&mut window, at, &|| clicked.get(), "button");

    let (flipped, flip) = counter();
    let chip = crate::widget::Chip::new("Unread")
        .selectable()
        .on_toggle(move |_| flip());
    let mut window = driver(chip);
    let at = rect_of::<crate::widget::Chip>(&mut window, crate::widget::Chip::hit_rect).center();
    leaves_no_hover(&mut window, at, "chip");
    acts_on_release(&mut window, at, &|| flipped.get(), "chip");

    let (removed, remove) = counter();
    let chip = crate::widget::Chip::new("Ada")
        .removable()
        .on_remove(remove);
    let mut window = driver(chip);
    let cross = rect_of::<crate::widget::Chip>(&mut window, crate::widget::Chip::remove_hit_rect);
    acts_on_release(&mut window, cross.center(), &|| removed.get(), "chip's ×");
}

#[test]
fn a_stepper_that_moves_on_mid_press_goes_nowhere_on_the_release() {
    use tilo_ui_base::component::Described;
    let (went, go) = counter();
    let steps = vec!["Pick".to_owned(), "Write".to_owned(), "Check".to_owned()];
    let stepper = Stepper::new(steps.clone())
        .current(2)
        .on_station(move |_| go());
    let mut window = driver(stepper);
    let first = rect_of::<Stepper>(&mut window, |stepper| stepper.station_rects()[0]).center();
    window.press_and_hold_at(first.x, first.y);
    // Someone else takes the window back a step while the press is held.
    window
        .widget_mut::<Stepper>()
        .unwrap()
        .set_props(crate::widget::StepperProps {
            steps,
            current: Some(1),
            station: tilo_ui_base::component::Event::None,
        });
    window.hover_at(first.x, first.y);
    window.release_here();
    assert_eq!(
        went.get(),
        0,
        "a station pressed before the steps moved on goes nowhere"
    );
}

#[test]
fn space_flips_a_focused_switch_once() {
    let (flips, flip) = counter();
    let mut window = driver(Toggle::given("wifi", false).on_choose("wifi", move |_| flip()));
    window.tab(false).expect("the switch takes focus");
    window.key("Space");
    assert_eq!(flips.get(), 1, "one Space flips the switch once");
}

#[test]
fn a_tap_on_a_checkbox_checks_it_once() {
    let checked = LocalState::new(false);
    let mut window = driver(Checkbox::from_state(&checked));
    let at = rect_of::<Checkbox>(&mut window, Widget::get_rect).center();
    window.tap_at(at.x, at.y);
    assert!(checked.get(), "a tap checks the box");
    window.tap_at(at.x, at.y);
    assert!(
        !checked.get(),
        "a second tap unchecks it: each tap acts once"
    );
}

#[test]
fn a_press_slid_off_a_rows_switch_onto_the_row_runs_neither() {
    let (flips, flip) = counter();
    let (opened, open) = counter();
    let row = crate::widget::ListRow::new("wifi", "Wi-Fi")
        .trailing(Box::new(
            Toggle::given("wifi-on", false).on_choose("wifi-on", move |_| flip()),
        ))
        .on_activate(open);
    let mut window = driver(row);
    let track = rect_of::<Toggle>(&mut window, Widget::get_rect);
    let switch = track.center();
    let row = rect_of::<crate::widget::ListRow>(&mut window, Widget::get_rect);
    // Straight down off the switch, still on the row: the knob is not dragged across.
    let below = Point::new(switch.x, row.y1 - 2.0);
    assert!(!track.contains(below) && row.contains(below));
    window.press_and_hold_at(switch.x, switch.y);
    window.hover_at(below.x, below.y);
    window.release_here();
    assert_eq!(flips.get(), 0, "a press slid off the switch flips nothing");
    assert_eq!(
        opened.get(),
        0,
        "the row never took the press, so its release runs nothing"
    );

    window.press_and_hold_at(switch.x, switch.y);
    window.release_here();
    assert_eq!(flips.get(), 1, "a press and release on the switch flips it");
    assert_eq!(opened.get(), 0, "and leaves the row alone");
}

/// A pad that takes every press and release the pointer makes over it, as a text field or a
/// table's drag does: a control that holds a press never hears a release that lands here.
struct Sink {
    rect: Rect,
    cursor: Point,
    took: u32,
}

impl Sink {
    fn new() -> Self {
        Self {
            rect: Rect::ZERO,
            cursor: Point::ZERO,
            took: 0,
        }
    }
}

impl Widget for Sink {
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &tilo_ui_base::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        use tilo_ui_base::widget::TaffyTreeExt as _;
        let style = taffy::Style {
            size: taffy::Size::from_lengths(200.0, 60.0),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!();

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        match event {
            winit::event::WindowEvent::CursorMoved { position, .. } => {
                self.cursor = ctx.logical(position);
            }
            winit::event::WindowEvent::MouseInput {
                button: winit::event::MouseButton::Left,
                ..
            } if self.rect.contains(self.cursor) => {
                self.took += 1;
                *ctx.handled = true;
            }
            _ => {}
        }
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn name(&self) -> &'static str {
        "Sink"
    }
}

#[test]
fn a_checkbox_whose_release_went_elsewhere_is_not_checked_by_a_later_press() {
    let checked = LocalState::new(false);
    let mut window = Driver::for_root(
        State::new(),
        Column::new()
            .with_no_padding()
            .with_intrinsic_height()
            .push(Box::new(Sink::new()))
            .push(Box::new(Checkbox::from_state(&checked))),
        VIEWPORT,
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    );
    let check = rect_of::<Checkbox>(&mut window, Widget::get_rect).center();
    let pad = rect_of::<Sink>(&mut window, Widget::get_rect).center();
    // The box's press is released over the pad, which takes the release.
    window.press_and_hold_at(check.x, check.y);
    window.hover_at(pad.x, pad.y);
    window.release_here();
    // The next press begins on the pad, which takes it too, and ends over the box.
    window.press_and_hold_at(pad.x, pad.y);
    assert_eq!(
        window.widget_mut::<Sink>().unwrap().took,
        2,
        "the pad took the release and the press after it"
    );
    window.hover_at(check.x, check.y);
    window.release_here();
    assert!(
        !checked.get(),
        "a press begun elsewhere checks nothing, though the box missed its last release"
    );

    window.click_at(check.x, check.y);
    assert!(checked.get(), "a click on the box still checks it");
}

#[test]
fn a_refused_checkbox_sends_its_press_on_the_release() {
    use tilo_ui_base::widget::controls::refresh_control_action_availability;
    let mut window = driver(Checkbox::bound("native", "checked").on_action(
        tilo_ui_controls::widget::test_value_action_binding::<bool>(
            tilo_actions::ParamType::Boolean,
        ),
    ));
    refresh_control_action_availability(
        window.app_mut().root_widget.as_mut(),
        &std::collections::HashSet::new(),
    );
    let at = rect_of::<Checkbox>(&mut window, Widget::get_rect).center();
    window.press_and_hold_at(at.x, at.y);
    let _ = window.poll_frame();
    assert_eq!(window.refusal(), None, "a press alone sends nothing");
    window.hover_at(at.x, AWAY);
    window.release_here();
    let _ = window.poll_frame();
    assert_eq!(window.refusal(), None, "a press slid off sends nothing");
    window.press_and_hold_at(at.x, at.y);
    window.release_here();
    let _ = window.poll_frame();
    assert!(
        window.refusal().is_some(),
        "the release sends the press, and the window says why it was refused"
    );
    assert!(!window.widget_mut::<Checkbox>().unwrap().is_checked());
}

#[test]
fn a_chip_press_slid_between_its_cross_and_its_body_does_neither() {
    let (flipped, flip) = counter();
    let (removed, remove) = counter();
    let chip = crate::widget::Chip::new("Ada")
        .selectable()
        .removable()
        .on_toggle(move |_| flip())
        .on_remove(remove);
    let mut window = driver(chip);
    let cross = rect_of::<crate::widget::Chip>(&mut window, crate::widget::Chip::remove_hit_rect);
    let body = rect_of::<crate::widget::Chip>(&mut window, crate::widget::Chip::hit_rect);
    let words = Point::new(body.x0 + 12.0, body.center().y);
    assert!(!cross.contains(words));

    window.press_and_hold_at(cross.center().x, cross.center().y);
    window.hover_at(words.x, words.y);
    window.release_here();
    window.press_and_hold_at(words.x, words.y);
    window.hover_at(cross.center().x, cross.center().y);
    window.release_here();
    assert_eq!(
        (flipped.get(), removed.get()),
        (0, 0),
        "a press slid from the × to the body, or back, neither removes nor selects"
    );

    window.click_at(words.x, words.y);
    assert_eq!(flipped.get(), 1, "a click on the body selects");
}

#[test]
fn a_toolbar_overflow_opens_on_release_and_a_lost_focus_clears_the_hover() {
    let ran = Rc::new(Cell::new(None));
    let bar = (0..16).fold(Toolbar::new(Orientation::Horizontal), |bar, index| {
        let ran = Rc::clone(&ran);
        bar.push_button(&format!("Command {index}"), move || ran.set(Some(index)))
    });
    let mut window = driver(bar);
    let more = {
        let bar = window.widget_mut::<Toolbar>().unwrap();
        assert!(bar.has_overflow(), "sixteen commands overflow the bar");
        let shown = bar.visible_count();
        Widget::synthetic_accessibility_rect(bar, &[shown])
            .unwrap()
            .center()
    };
    let open = |window: &mut Driver| window.widget_mut::<Toolbar>().unwrap().is_overflow_open();

    window.press_and_hold_at(more.x, more.y);
    assert!(!open(&mut window), "a press alone opens nothing yet");
    window.hover_at(more.x, AWAY);
    window.release_here();
    assert!(!open(&mut window), "a press slid off More opens nothing");

    window.click_at(more.x, more.y);
    assert!(open(&mut window), "a click on More opens its menu");
    window.key("Escape");
    assert!(!open(&mut window), "Escape closes it");
    assert_eq!(ran.get(), None, "opening and closing the menu runs nothing");

    // The window losing the keys with the pointer resting on a command leaves it unhovered.
    let first = rect_of::<Toolbar>(&mut window, |bar| bar.item_rect(0).unwrap()).center();
    window.hover_at(first.x, AWAY);
    let at_rest = window.render_rgba();
    window.hover_at(first.x, first.y);
    assert!(differ(&window.render_rgba(), &at_rest) > 0);
    window.send(&winit::event::WindowEvent::Focused(false));
    assert_eq!(
        differ(&window.render_rgba(), &at_rest),
        0,
        "no command still looks hovered once the window lost the keys"
    );
}

/// The window's tree built again, as an app's view is after its state changed: the controls in it
/// are new ones standing where the old ones stood.
fn rebuild(window: &mut Driver, control: impl Widget + 'static) {
    window.app_mut().root_widget = Box::new(
        Column::new()
            .with_no_padding()
            .with_intrinsic_height()
            .push(Box::new(control)),
    );
    window.app_mut().layout.structure_dirty = true;
    window.poll_frame().expect("the frame lays out");
}

#[test]
fn a_switch_and_a_checkbox_built_again_mid_press_flip_once_on_the_release() {
    let on = LocalState::new(false);
    let mut window = driver(Toggle::from_state(&on));
    let at = rect_of::<Toggle>(&mut window, Widget::get_rect).center();
    window.press_and_hold_at(at.x, at.y);
    rebuild(&mut window, Toggle::from_state(&on));
    window.release_here();
    assert!(
        on.get(),
        "the switch built again under the press flips on its release"
    );

    let checked = LocalState::new(false);
    let mut window = driver(Checkbox::from_state(&checked));
    let at = rect_of::<Checkbox>(&mut window, Widget::get_rect).center();
    window.press_and_hold_at(at.x, at.y);
    rebuild(&mut window, Checkbox::from_state(&checked));
    window.release_here();
    assert!(
        checked.get(),
        "the box built again under the press checks on its release"
    );
    window.click_at(at.x, at.y);
    assert!(
        !checked.get(),
        "and the next click unchecks it: the press acted once"
    );
}

#[test]
fn a_slider_drag_goes_on_across_a_rebuild() {
    let value = LocalState::new(0.5);
    let mut window = driver(Slider::from_state(&value));
    let track = rect_of::<Slider>(&mut window, Slider::track_rect);
    let y = track.center().y;
    window.press_and_hold_at(track.x0 + track.width() * 0.25, y);
    rebuild(&mut window, Slider::from_state(&value));
    assert!(
        window.widget_mut::<Slider>().unwrap().is_held(),
        "the slider built again holds the drag"
    );
    window.hover_at(track.x1 + 40.0, y);
    assert!(
        value.get() > 0.99,
        "the drag follows the pointer after the rebuild: {}",
        value.get()
    );
    window.release_here();
    assert!(
        !window.widget_mut::<Slider>().unwrap().is_held(),
        "the release lets go"
    );
}

#[test]
fn a_disabled_control_takes_no_click() {
    let checked = LocalState::new(false);
    let mut window = driver(Checkbox::from_state(&checked).with_enabled(false));
    let at = rect_of::<Checkbox>(&mut window, Widget::get_rect).center();
    window.click_at(at.x, at.y);
    assert!(!checked.get(), "a disabled box is not checked by a click");

    let (clicked, click) = counter();
    let mut window = driver(
        crate::widget::Button::new("save", "Save")
            .on_click(click)
            .with_enabled(false),
    );
    let at = rect_of::<crate::widget::Button>(&mut window, Widget::get_rect).center();
    window.click_at(at.x, at.y);
    assert_eq!(clicked.get(), 0, "a disabled button runs nothing");
}
