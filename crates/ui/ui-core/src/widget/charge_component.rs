//! [`Charge`] as a described component: a battery's charge as a gauge.

use crate::widget::IconSize;
use tilo_ui_base::{component::Component, component::Described};

use super::{Charge, ChargeFace};

/// A battery's charge, drawn as a gauge at its level: the body, the fill and the bolt while it
/// charges.
#[derive(Component)]
#[component(name = "Charge", role = "Image")]
pub struct ChargeProps {
    /// How full it is, from 0 to 100.
    #[component(required, positional)]
    pub percent: i64,
    /// It is charging: the gauge wears a bolt.
    pub charging: bool,
    /// How large it is: `regular` unless said, `small` beside a caption.
    pub size: Option<IconSize>,
    /// What the reading is, where it stands without words beside it.
    pub description: Option<String>,
}

impl Default for ChargeProps {
    fn default() -> Self {
        Self {
            percent: 0,
            charging: false,
            size: None,
            description: None,
        }
    }
}

fn charge_of(percent: i64) -> u8 {
    u8::try_from(percent.clamp(0, 100)).unwrap_or(0)
}

impl Described for Charge {
    type Props = ChargeProps;

    fn from_props(_key: &str, props: ChargeProps) -> Self {
        let ChargeProps {
            percent,
            charging,
            size,
            description,
        } = props;
        let widget = Self::new(charge_of(percent), charging).sized(size.unwrap_or_default());
        match description.filter(|it| !it.trim().is_empty()) {
            Some(it) => widget.describing(it),
            None => widget,
        }
    }

    fn set_props(&mut self, props: ChargeProps) -> bool {
        let ChargeProps {
            percent,
            charging,
            size,
            description,
        } = props;
        let face = ChargeFace::new(charge_of(percent), charging);
        self.set_charge(face.percent(), face.charging());
        self.set_size(size.unwrap_or_default());
        self.set_description(description.filter(|it| !it.trim().is_empty()));
        true
    }
}
