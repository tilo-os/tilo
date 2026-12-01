//! [`TimeField`] as a described component.

use tilo_ui::widget::date_field::time_in;
use tilo_ui_base::widget::binding::derived;
use tilo_ui_base::{
    component::Bound, component::Component, component::Described, component::Event,
};

use super::TimeField;

/// The time of day a day is due at: the hour and the minute it is due at, with "Remove time"
/// beside them, or a quiet "Add time" while it has none. It stands in the `time` part of a
/// [`DateField`](tilo_ui::widget::DateField), so the day and its time read as one fact.
#[derive(Component)]
#[component(name = "TimeField", role = "Group")]
pub struct TimeFieldProps {
    /// The moment, as a bound field holds it (`09:00`, or the ISO text of an instant), and
    /// where a picked time of day goes.
    #[component(bind(ty = tilo_ui_base::component::Moment))]
    pub value: Bound<String>,
    /// A time was picked or removed: carries the time of day, or nothing for a removed one.
    #[component(event(value = tilo_ui_base::component::Moment))]
    pub change: Event,
}

impl Default for TimeFieldProps {
    fn default() -> Self {
        Self {
            value: Bound::default(),
            change: Event::None,
        }
    }
}

/// What a picked time does: writes it into the bound moment, and reports it as the field's
/// `change` event.
fn reports(
    value: &Bound<String>,
    change: &Event,
) -> impl FnMut(Option<jiff::civil::Time>) + 'static {
    let bound = value.clone();
    let held = value.state.clone();
    let change = change.clone();
    move |time| {
        let said = tilo_ui_base::component::Value::Text(tilo_ui::widget::date_field::with_time(
            &held.get(),
            time,
        ));
        bound.edited(said.clone());
        change.fire(Some(said));
    }
}

impl Described for TimeField {
    type Props = TimeFieldProps;

    fn from_props(key: &str, props: TimeFieldProps) -> Self {
        let TimeFieldProps { value, change } = props;
        Self::from_state(key, &value.state).on_change(reports(&value, &change))
    }

    /// The moment it shows, and what a picked one does, change where the field stands: the row
    /// it shows the time in stays the row it was.
    fn set_props(&mut self, props: TimeFieldProps) -> bool {
        let TimeFieldProps { value, change } = props;
        let follows = self
            .source
            .as_ref()
            .is_some_and(|state| state.same_state(&value.state));
        if !follows {
            let (shown, binding) = derived(&value.state, |text: &String| time_in(Some(text)));
            self.source = Some(value.state.clone());
            self.bound = Some(binding);
            self.set_value(shown);
        }
        self.on_change = Some(Box::new(reports(&value, &change)));
        true
    }
}

#[cfg(test)]
mod tests {
    use tilo_ui_base::component::{BoundValue, Event, Registry, Source, Value};
    use tilo_ui_base::widget::{Element, controls};

    use super::TimeField;

    /// A time field as a Rust caller declares it: its `change` runs the app's own action.
    struct Declared {
        change: Event,
    }

    impl Source for Declared {
        fn key(&self) -> &str {
            "due"
        }

        fn prop(&mut self, _name: &str) -> Option<Value> {
            None
        }

        fn event(&mut self, name: &str) -> Event {
            if name == "change" {
                self.change.clone()
            } else {
                Event::None
            }
        }

        fn binding(&mut self, _name: &str) -> Option<BoundValue> {
            None
        }

        fn children(&mut self, _part: &str) -> Vec<Element> {
            Vec::new()
        }

        fn components(
            &mut self,
            _part: &str,
            _read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
        ) -> Result<usize, String> {
            Ok(0)
        }
    }

    fn reschedule() -> tilo_actions::ActionBinding<()> {
        let spec = tilo_actions::ResourceSpec::new("task-1", "test.task", "Task").with_action(
            tilo_actions::ActionSpec::operation(
                "reschedule",
                "Reschedule",
                tilo_actions::OperationKind::Effect,
                "test.task.effect",
                &(),
            )
            .expect("a test action"),
        );
        tilo_actions::ActionBinding::unit_for(&spec, "reschedule").expect("published")
    }

    /// An action a Rust caller binds to the field's value event runs when a time is picked, as
    /// the host drains every control's: the field has no action of its own to hold it.
    #[test]
    fn an_action_bound_to_a_picked_time_runs_once() {
        let binding = reschedule();
        let address = binding.address().clone();
        let registry = Registry::of(&[&crate::COMPONENTS]);
        let mut field = registry
            .build(
                "TimeField",
                &mut Declared {
                    change: Event::Action(tilo_ui_controls::Bind::bound(binding)),
                },
            )
            .expect("a time field builds");
        let shown = field
            .as_any_mut()
            .and_then(|any| any.downcast_mut::<TimeField>())
            .expect("the time field");
        shown.picked.set(Some(Some(super::super::morning())));
        assert!(shown.take_pick(), "the pick is taken");
        assert!(
            controls::has_pending_control_invocation(field.as_ref()),
            "the pick waits for its host, which no host has taken yet"
        );
        assert_eq!(
            controls::take_control_invocation(field.as_mut()).map(|taken| taken.address),
            Some(address),
            "the picked time runs the action"
        );
        assert!(
            controls::take_control_invocation(field.as_mut()).is_none(),
            "once"
        );
        assert!(
            !controls::has_pending_control_invocation(field.as_ref()),
            "nothing waits once it is taken"
        );
    }
}
