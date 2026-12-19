//! [`DatePicker`] as a described component.

use tilo_ui_base::{
    component::Bound, component::Builders, component::Component, component::Described,
    component::Event,
};

use super::DatePicker;

/// A month's calendar: the day chosen is ringed, today marked, and the arrows go between months.
#[derive(Component, Builders)]
#[component(name = "DatePicker", role = "Group", label = "label")]
#[builders(widget = DatePicker)]
pub struct DatePickerProps {
    /// The day chosen, as the moment a component binds (its ISO text), and where choosing one goes.
    #[component(bind(ty = tilo_ui_base::component::Moment))]
    #[builders(keep)]
    pub value: Bound<String>,
    /// Days that hold something (an event, a note): a dot under the number.
    #[component(data)]
    #[builders(keep)]
    pub marked: Vec<String>,
    /// An inline month for navigation. It fits the available column and uses its surface.
    #[builders(keep)]
    pub navigator: bool,
    /// Its spoken name.
    pub label: Option<String>,
    /// A day was chosen: carries the moment.
    #[component(event(value = tilo_ui_base::component::Moment))]
    pub change: Event,
}

impl Default for DatePickerProps {
    fn default() -> Self {
        Self {
            value: Bound::default(),
            marked: Vec::new(),
            navigator: false,
            label: None,
            change: Event::None,
        }
    }
}

impl Described for DatePicker {
    type Props = DatePickerProps;

    fn from_props(key: &str, props: DatePickerProps) -> Self {
        let value = props.value.clone();
        let shown = value.clone();
        let mut picker = Self::from_text_state(&value.state)
            .on_choose(key, move |day| {
                shown.edited(tilo_ui_base::component::Value::Text(day.to_string()));
            })
            .marked(
                props
                    .marked
                    .iter()
                    .filter_map(|day| tilo_ui_base::component::moment_day(day)),
            );
        if props.navigator {
            picker = picker.navigator();
        }
        picker.props = props;
        picker
    }

    fn set_props(&mut self, props: DatePickerProps) -> bool {
        // A day set elsewhere shows in place through the binding; its spoken name changes
        // where it stands. Days that hold something are the calendar's own marks, which only
        // building it again lays out.
        if props.navigator != self.props.navigator || !props.marked.is_empty() || self.has_marked()
        {
            return false;
        }
        self.props = props;
        true
    }
}
