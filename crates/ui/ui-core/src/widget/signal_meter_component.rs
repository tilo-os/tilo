//! [`SignalMeter`] as a described component.

use crate::widget::SignalLevel;
use tilo_ui_base::{component::Builders, component::Component, component::Described};

use super::SignalMeter;

tilo_ui_base::choice!(SignalLevel, "SignalLevel", {
    Unknown => "unknown",
    Weak => "weak",
    Fair => "fair",
    Good => "good",
    Strong => "strong",
});

/// How strong a radio signal is (a Wi-Fi network, a mobile network), as four bars one icon
/// square in size, naming itself by its level: "Strong signal".
#[derive(Component, Default, Builders)]
#[component(name = "SignalMeter", role = "Image")]
#[builders(widget = SignalMeter, touch = "self.dirty = true")]
pub struct SignalMeterProps {
    /// How strong the signal is: `unknown` fills no bar.
    #[component(required, positional)]
    #[builders(no_builder)]
    pub level: SignalLevel,
}

impl Described for SignalMeter {
    type Props = SignalMeterProps;

    fn from_props(_key: &str, props: SignalMeterProps) -> Self {
        Self::new(props.level)
    }

    fn set_props(&mut self, props: SignalMeterProps) -> bool {
        self.set_level(props.level);
        true
    }
}
