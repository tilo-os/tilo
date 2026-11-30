//! [`Rule`] as a described component.

use tilo_ui_base::{component::Builders, component::Component, component::Described};

use super::Rule;

/// A horizontal rule of a size the view gives it, its ends ticked: what a view measures (a map's
/// scale bar) rather than a divider that fills its row.
#[derive(Component, Default, Builders)]
#[component(name = "Rule", role = "Separator", label = "label")]
#[builders(widget = Rule, touch = "self.rect = ::vello::kurbo::Rect::ZERO")]
pub struct RuleProps {
    /// How long it draws, in logical pixels. Without one it fills the row it stands in.
    pub length: Option<f64>,
    /// A tick stands at each end, as a measurement's ends do.
    pub ticks: bool,
    /// What it is, for assistive technology.
    pub label: Option<String>,
}

impl Described for Rule {
    type Props = RuleProps;

    fn from_props(_key: &str, props: RuleProps) -> Self {
        let mut rule = match props.length {
            Some(length) if length > 0.0 => Self::sized(length),
            _ => Self::filling(),
        };
        rule.props.ticks = props.ticks;
        rule.props.label = props.label.filter(|label| !label.trim().is_empty());
        rule
    }

    /// The size, ticks and name are taken where the rule stands: a change to them keeps the
    /// room the row gives it and the person's place.
    fn set_props(&mut self, props: RuleProps) -> bool {
        self.take((props.length, props.ticks, props.label));
        true
    }
}
