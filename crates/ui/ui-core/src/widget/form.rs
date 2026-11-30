//! Form composition that keeps visible and accessible labels in one contract.

use super::{DatePicker, Dropdown, Slider, TimePicker, Toggle, ToggleGroup};
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::{Element, Widget};
use tilo_ui_base::{
    component::Builders, component::Component, component::Described, component::PartViews,
};
use tilo_ui_controls::{
    widget::Autocomplete, widget::Checkbox, widget::Column, widget::Row, widget::Text,
    widget::TextInput,
};

/// A control a view composed of its own parts (a chooser, a field holding parts of its own),
/// named by the caption the view places beside it: a screen reader and an agent reach it by the
/// words the person reads there. A control that names itself keeps its own name.
#[derive(Component, Default, Builders)]
#[component(name = "Labelled", role = "Group", label = "label")]
#[builders(widget = Labelled)]
pub struct LabelledProps {
    /// The caption the view shows beside the control, which names it.
    #[component(positional)]
    pub label: String,
    /// A line that explains the control, read after its name.
    #[builders(keep)]
    pub description: Option<String>,
    /// The control it names.
    #[component(part(default))]
    pub content: Option<Element>,
}

fn nothing() -> Element {
    Box::new(tilo_ui_base::widget::Spacer::token(
        tilo_ui_base::tokens::SpacingStep::S0,
    ))
}

impl Described for Labelled {
    type Props = LabelledProps;

    fn from_props(_key: &str, props: LabelledProps) -> Self {
        let LabelledProps {
            label,
            description,
            content,
        } = props;
        Self {
            props: LabelledProps {
                label,
                description,
                content: Some(content.unwrap_or_else(nothing)),
            },
            fallback: nothing(),
        }
    }

    /// The caption and its line change in place; the control is the part's, which the host
    /// changes through [`Described::part_views`].
    fn set_props(&mut self, props: LabelledProps) -> bool {
        self.props.label = props.label;
        self.props.description = props.description;
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "content").then_some(self as &mut dyn PartViews)
    }
}

/// The one control it names.
impl PartViews for Labelled {
    fn len(&self) -> usize {
        1
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        if index == 0 {
            self.props.content.as_mut()
        } else {
            None
        }
    }

    fn insert(&mut self, _index: usize, view: Element) {
        self.props.content = Some(view);
    }

    fn remove(&mut self, _index: usize) {
        self.props.content = Some(nothing());
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        self.props.content = Some(view);
    }
}

/// `label` names `content`, which is a control composed as plain elements
/// rather than one [`FormControl`] — a chooser, a field holding parts of its
/// own, anything already boxed as an [`Element`](tilo_ui_base::widget::Element). It is the
/// naming a [`Field`](crate::widget::Field)'s label gives its control, for a
/// layout that places the label itself (over the control, in a stack).
///
/// The visible label is the caller's; this stands in for it in the
/// accessibility tree, so a control that carried no name of its own is
/// reached by the words the person reads beside it.
pub struct Labelled {
    props: LabelledProps,
    /// What stands in for a content part the host emptied: the decorator always has an inner
    /// view, even at the instant between a remove and an insert.
    fallback: Element,
}

impl Labelled {
    #[must_use]
    pub fn new(label: impl Into<String>, content: Box<dyn Widget>) -> Self {
        Self {
            props: LabelledProps {
                label: label.into(),
                description: Some(String::new()),
                content: Some(content),
            },
            fallback: nothing(),
        }
    }

    /// A line that explains the control, read after its name.
    #[must_use]
    pub fn described(mut self, description: impl Into<String>) -> Self {
        self.props.description = Some(description.into());
        self
    }
}

impl tilo_ui_base::widget::Decorator for Labelled {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        match self.props.content.as_deref() {
            Some(content) => content,
            None => self.fallback.as_ref(),
        }
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        match self.props.content.as_deref_mut() {
            Some(content) => content,
            None => self.fallback.as_mut(),
        }
    }

    /// The control's own node, named by its label where it had no name (or
    /// only the value or placeholder it shows): the visible label is read
    /// once, as the control's name.
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        let mut node = self.inner().accessibility()?;
        if node.name.is_none() || node.name_found {
            node.name = Some(tilo_ui_base::i18n::widget_text(&self.props.label));
            node.name_found = false;
        }
        let description = self.props.description.as_deref().unwrap_or_default();
        if node.description.is_none() && !description.is_empty() {
            node.description = Some(tilo_ui_base::i18n::widget_text(description));
        }
        Some(node)
    }
}

/// A control that can receive the accessible name of a visible form label.
///
/// Implemented by the toolkit's standard text, choice, numeric, date, time,
/// colour, checkbox, toggle, and slider controls. Application-defined
/// composite controls can implement this trait to participate in
/// [`labeled_field`] without changing their widget tree.
pub trait FormControl: Widget + Sized {
    #[must_use]
    fn with_form_accessible_name(self, name: &str) -> Self;
}

impl FormControl for TextInput {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for Checkbox {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for Toggle {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for Slider {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for Dropdown {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for ToggleGroup {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for Autocomplete {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for DatePicker {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

impl FormControl for TimePicker {
    fn with_form_accessible_name(self, name: &str) -> Self {
        self.with_accessible_name(name)
    }
}

/// A boolean form control conventionally paired with an inline label.
pub trait CheckControl: FormControl {}

impl CheckControl for Checkbox {}
impl CheckControl for Toggle {}

/// Compose a visible semantic label with the control it names.
///
/// `label` is normally a Fluent message key. Both the [`Text`] and control
/// resolve that same key through the live localization catalog, preventing the
/// visible copy and accessibility name from drifting. The returned ordinary
/// [`Column`] hugs the label and control rather than claiming the form's full
/// height; it remains chainable and participates in the standard retained
/// lifecycle.
///
/// ```
/// use tilo_ui::widget::{TextInput, labeled_field};
///
/// let email = labeled_field(
///     "account-email-label",
///     TextInput::local()
///         .with_id("account-email")
///         .with_placeholder("account-email-placeholder"),
/// );
/// ```
pub fn labeled_field<C>(label: impl Into<String>, control: C) -> Column
where
    C: FormControl + 'static,
{
    let label = label.into();
    let control = control.with_form_accessible_name(&label);
    tilo_ui_controls::column![Text::new(&label).with_role(TextRole::Label), control,]
        .with_no_padding()
        .with_intrinsic_height()
}

/// Compose a checkbox or toggle with one inline visible and accessible label.
///
/// The control comes first, matching platform form conventions. `label` is a
/// Fluent message key resolved live by both the semantic [`Text`] and the
/// control's accessibility node.
///
/// ```
/// use tilo_ui::widget::{Checkbox, labeled_check};
///
/// let remember = labeled_check(
///     "account-remember-label",
///     Checkbox::bound("remember", "remember-value"),
/// );
/// ```
pub fn labeled_check<C>(label: impl Into<String>, control: C) -> Row
where
    C: CheckControl + 'static,
{
    let label = label.into();
    let control = control.with_form_accessible_name(&label);
    tilo_ui_controls::row![control, Text::new(&label).with_role(TextRole::Label),].no_wrap()
}
