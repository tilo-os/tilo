//! [`InputHint`] as a described component.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_ui_base::{component::Component, component::Described, component::Event};
use tilo_ui_base::{
    input::ControllerBinding, input::ControllerButton, input::InputBinding, input::KeyboardBinding,
    input::TouchGesture,
};

use tilo_ui_base::widget::{Decorator, Widget};
use tilo_ui_controls::widget::Container;

use super::InputHint;

/// What answers an action, drawn the way the person's hands meet it: the keys of a shortcut as
/// keycaps in their own keyboard's legends, a controller's buttons in the legends of the
/// controller they hold, or a gesture on the glass. Keys by default; `buttons` or `gesture`
/// instead. A hint the view lets the person
/// press (`on press`) is a button named by `label`: the keycaps of a shortcut pressed to change
/// it.
#[derive(Component)]
#[component(name = "InputHint", role = "StaticText")]
pub struct InputHintProps {
    /// The keys of the chord, modifiers first: `["Ctrl", "Shift", "P"]`.
    #[component(positional)]
    pub keys: Vec<String>,
    /// A controller's buttons pressed together, by their place on the pad rather than their
    /// legend: `south`, `east`, `west`, `north`, `dpad_left`, `dpad_right`, `dpad_up`,
    /// `dpad_down`, `left_bumper`, `right_bumper`, `left_trigger`, `right_trigger`,
    /// `left_stick`, `right_stick`, `start`, `select`, `guide`, `sl` or `sr`. Each is drawn with
    /// the legend of the controller in the person's hands (`A` on one, `✕` on another).
    pub buttons: Vec<String>,
    /// A gesture on a touchscreen: `tap`, `double_tap`, `long_press`, `swipe_left`, `swipe_right`,
    /// `swipe_up`, `swipe_down`, `pinch_in` or `pinch_out`.
    pub gesture: Option<String>,
    /// How many fingers a swipe takes; one when it is not said.
    pub fingers: Option<i64>,
    /// What pressing it does, as assistive technology names the button: the shortcut it changes.
    pub label: Option<String>,
    /// Whether it can be pressed now.
    pub enabled: bool,
    /// Why it cannot be pressed now, where the label does not say (an action whose requirement
    /// does not hold): read as its description beside the name it announces.
    pub description: Option<String>,
    /// It was pressed (a click, Enter or Space, an assistive technology).
    #[component(event(press))]
    pub press: Event,
}

impl Default for InputHintProps {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            buttons: Vec::new(),
            gesture: None,
            fingers: None,
            label: None,
            enabled: true,
            description: None,
            press: Event::None,
        }
    }
}

/// The hint as a view declares it: the keycaps alone, or the keycaps standing in a control the
/// person presses.
pub struct DeclaredInputHint {
    content: Box<dyn Widget>,
    /// What a press fires: the event of the view's latest render, so a render that only moves the
    /// keys keeps the control, and the keyboard with it.
    press: Option<Rc<RefCell<Event>>>,
    /// What assistive technology names the control.
    label: Option<String>,
}

impl DeclaredInputHint {
    fn hint_mut(&mut self) -> Option<&mut InputHint> {
        let widget = match self.press {
            Some(_) => self
                .content
                .as_any_mut()?
                .downcast_mut::<Container>()?
                .child_mut()?
                .as_mut(),
            None => self.content.as_mut(),
        };
        widget.as_any_mut()?.downcast_mut::<InputHint>()
    }
}

impl Decorator for DeclaredInputHint {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        self.content.as_ref()
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        self.content.as_mut()
    }
}

impl Described for DeclaredInputHint {
    type Props = InputHintProps;

    fn from_props(key: &str, props: InputHintProps) -> Self {
        let hint = Box::new(InputHint::new(binding(&props)));
        let InputHintProps {
            label,
            enabled,
            description,
            press,
            ..
        } = props;
        if press.is_none() {
            return Self {
                content: hint,
                press: None,
                label,
            };
        }
        let press = Rc::new(RefCell::new(press));
        let fire = Rc::clone(&press);
        let mut control = Container::new()
            .hug()
            .interactive(key.to_owned(), move || fire.borrow().fire(None))
            .with_enabled(enabled)
            .with_child(hint);
        if let Some(why) = description {
            control = control.with_description(why);
        }
        if let Some(label) = &label {
            control = control.landmark(label.clone(), key.to_owned());
        }
        Self {
            content: Box::new(control),
            press: Some(press),
            label,
        }
    }

    fn set_props(&mut self, props: InputHintProps) -> bool {
        // A hint that becomes pressable, or stops being, or is named anew is another control.
        let pressable = !props.press.is_none();
        if self.press.is_some() != pressable || self.label != props.label {
            return false;
        }
        let binding = binding(&props);
        if let Some(press) = &self.press {
            *press.borrow_mut() = props.press;
        }
        let Some(hint) = self.hint_mut() else {
            return false;
        };
        hint.set_binding(binding);
        if let Some(control) = self.control_mut() {
            control.set_enabled(props.enabled);
            control.set_description(props.description);
        }
        true
    }
}

impl DeclaredInputHint {
    /// The control the hint stands in, when a press makes it one.
    fn control_mut(&mut self) -> Option<&mut Container> {
        self.content.as_any_mut()?.downcast_mut::<Container>()
    }
}

fn binding(props: &InputHintProps) -> InputBinding {
    if let Some(gesture) = props
        .gesture
        .as_deref()
        .and_then(|name| gesture(name, props.fingers.unwrap_or(1)))
    {
        return InputBinding::Touch(gesture);
    }
    if !props.buttons.is_empty() {
        return InputBinding::Controller(ControllerBinding::new(
            props.buttons.iter().filter_map(|name| button(name)),
        ));
    }
    InputBinding::Keyboard(KeyboardBinding::from_keys(
        props.keys.iter().map(String::as_str),
    ))
}

/// The button `name` places on the pad. A name the pad has not is a view's mistake: it says so,
/// and no legend is drawn for a button nobody can press.
fn button(name: &str) -> Option<ControllerButton> {
    let button = serde_json::from_value(serde_json::Value::String(name.to_owned())).ok();
    if button.is_none() {
        tracing::error!(name, "a view's InputHint names no controller button");
    }
    button
}

/// The gesture `name` names, swiped with `fingers`. A name no gesture has, or a count of fingers
/// no hand has, is a view's mistake: it says so, and the hint draws its keys instead.
fn gesture(name: &str, fingers: i64) -> Option<TouchGesture> {
    let Some(fingers) = u8::try_from(fingers)
        .ok()
        .filter(|fingers| (1..=5).contains(fingers))
    else {
        tracing::error!(
            name,
            fingers,
            "a view's InputHint swipes with no hand's fingers"
        );
        return None;
    };
    let gesture = match name {
        "tap" => Some(TouchGesture::Tap),
        "double_tap" => Some(TouchGesture::DoubleTap),
        "long_press" => Some(TouchGesture::LongPress),
        "swipe_left" => Some(TouchGesture::SwipeLeft { fingers }),
        "swipe_right" => Some(TouchGesture::SwipeRight { fingers }),
        "swipe_up" => Some(TouchGesture::SwipeUp { fingers }),
        "swipe_down" => Some(TouchGesture::SwipeDown { fingers }),
        "pinch_in" => Some(TouchGesture::PinchIn),
        "pinch_out" => Some(TouchGesture::PinchOut),
        _ => None,
    };
    if gesture.is_none() {
        tracing::error!(name, "a view's InputHint names no gesture");
    }
    gesture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_draws_keys_buttons_or_a_gesture() {
        let keys = binding(&InputHintProps {
            keys: vec!["Ctrl".into(), "S".into()],
            ..InputHintProps::default()
        });
        assert!(matches!(keys, InputBinding::Keyboard(_)));
        let buttons = binding(&InputHintProps {
            buttons: vec!["guide".into(), "dpad_left".into()],
            ..InputHintProps::default()
        });
        assert_eq!(
            buttons,
            InputBinding::Controller(ControllerBinding::new([
                ControllerButton::Guide,
                ControllerButton::DpadLeft
            ]))
        );
        let swipe = binding(&InputHintProps {
            gesture: Some("swipe_down".into()),
            fingers: Some(4),
            ..InputHintProps::default()
        });
        assert_eq!(
            swipe,
            InputBinding::Touch(TouchGesture::SwipeDown { fingers: 4 })
        );
        let pinch = binding(&InputHintProps {
            gesture: Some("pinch_in".into()),
            ..InputHintProps::default()
        });
        assert_eq!(pinch, InputBinding::Touch(TouchGesture::PinchIn));
    }
}
