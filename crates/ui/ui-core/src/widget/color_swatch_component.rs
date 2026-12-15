//! [`ColorSwatchPicker`] as a described component.

use crate::widget::ColorSwatch;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Value,
};

use super::ColorSwatchPicker;

/// A grid of swatches, one chosen (a palette of accents): the chosen cell carries the ring.
#[derive(Component, Default)]
#[component(name = "ColorSwatchPicker", role = "Group", label = "label")]
pub struct ColorSwatchPickerProps {
    /// The swatches, as hex colours, in order.
    #[component(required)]
    #[component(data)]
    pub swatches: Vec<String>,
    /// Optional names in swatch order, used in tooltips and by assistive technology.
    pub names: Vec<String>,
    /// Optional ink colours in swatch order. Each supplied ink previews type on that background.
    pub inks: Vec<String>,
    /// How many stand in a row.
    pub columns: i64,
    /// Which is chosen, counted from 0: none until a person chooses one.
    pub selected: Option<i64>,
    /// Its spoken name.
    pub label: Option<String>,
    /// A swatch was chosen: carries its index, counted from 0.
    #[component(event(value = i64))]
    pub change: Event,
}

impl ColorSwatchPickerProps {
    fn column_count(&self) -> usize {
        usize::try_from(self.columns.max(1)).unwrap_or(1)
    }

    pub(crate) fn samples(
        &self,
    ) -> impl Iterator<Item = (ColorSwatch, Option<vello::peniko::Color>)> {
        use crate::color::parse_hex;
        self.swatches.iter().enumerate().map(|(i, hex)| {
            // Keep the index even while a colour is incomplete in an editor.
            let color = parse_hex(hex.trim()).unwrap_or(vello::peniko::Color::TRANSPARENT);
            let name = self.names.get(i).filter(|s| !s.trim().is_empty()).cloned();
            let ink = self.inks.get(i).and_then(|s| parse_hex(s.trim()));
            (ColorSwatch { color, name }, ink)
        })
    }
}

impl Described for ColorSwatchPicker {
    type Props = ColorSwatchPickerProps;

    fn from_props(_key: &str, props: ColorSwatchPickerProps) -> Self {
        let mut picker = Self::new([], props.column_count());
        picker.apply_samples(props);
        picker
    }

    fn set_props(&mut self, props: ColorSwatchPickerProps) -> bool {
        if props.swatches.len() != self.count() || props.column_count() != self.columns {
            return false;
        }
        self.apply_samples(props);
        true
    }
}

impl ColorSwatchPicker {
    fn apply_samples(&mut self, props: ColorSwatchPickerProps) {
        (self.swatches, self.inks) = props.samples().unzip();
        self.set_accessible_name(props.label);
        self.set_selected(props.selected.and_then(|index| usize::try_from(index).ok()));
        let change = props.change;
        self.on_change = if change.is_none() {
            None
        } else {
            Some(Box::new(move |index| {
                change.fire(Some(Value::Int(i64::try_from(index).unwrap_or(i64::MAX))));
            }))
        };
    }
}
