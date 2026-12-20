//! [`DateField`] as a described component.

use tilo_ui_base::{
    component::Bound, component::Component, component::Described, component::Event,
    component::PartViews,
};

use super::DateField;

/// A day and optional time, picked from a calendar that opens over the field.
#[derive(Component)]
#[component(name = "DateField", role = "ComboBox", label = "label")]
pub struct DateFieldProps {
    /// The day, as the moment a component binds (its ISO text), and where a picked day goes.
    #[component(bind(ty = tilo_ui_base::component::Moment))]
    pub value: Bound<String>,
    /// The time of day shown after the date.
    pub at: Option<String>,
    /// A due date. A past day reads as overdue in the warning colour.
    pub deadline: bool,
    /// Its spoken name: what the date is for.
    pub label: Option<String>,
    /// The date may be cleared: the calendar offers "Clear date".
    pub optional: bool,
    /// The field stands beside the entry that tells its day (a moment's field, whose hour the entry types):
    /// the chip shows the calendar icon alone, opening the calendar and the time.
    pub compact: bool,
    /// The control that picks the time of day: `ui.TimeField(bind: t.at)`.
    #[component(part)]
    pub time: Vec<tilo_ui_base::widget::Element>,
    /// A day was picked, or the date was cleared: carries the moment, or nothing for a cleared one.
    #[component(event(value = tilo_ui_base::component::Moment))]
    pub change: Event,
}

impl Default for DateFieldProps {
    fn default() -> Self {
        Self {
            value: Bound::default(),
            at: None,
            deadline: false,
            label: None,
            optional: false,
            compact: false,
            time: Vec::new(),
            change: Event::None,
        }
    }
}

impl Described for DateField {
    type Props = DateFieldProps;

    fn from_props(key: &str, props: DateFieldProps) -> Self {
        let DateFieldProps {
            value,
            at,
            deadline,
            label,
            optional,
            compact,
            time,
            ..
        } = props;
        let shown = value.clone();
        let held = value.state.clone();
        Self::from_state(
            key,
            &value.state,
            optional,
            at.as_deref(),
            time,
            label.as_deref(),
            compact,
        )
        .deadline(deadline)
        .on_change(move |day| {
            let moment = super::with_day(&held.get(), day);
            shown.edited(tilo_ui_base::component::Value::Text(moment));
        })
    }

    /// A day or time set elsewhere shows in place through the binding; whether it may be cleared builds
    /// it again.
    fn set_props(&mut self, props: DateFieldProps) -> bool {
        if props.optional != self.is_optional() {
            return false;
        }
        self.set_deadline(props.deadline);
        self.set_at(super::time_in(props.at.as_deref()));
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "time").then(|| self.popover_content_mut() as &mut dyn PartViews)
    }
}
