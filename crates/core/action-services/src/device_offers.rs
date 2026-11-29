//! What only one of the person's devices has, as that device answers it: the programs installed
//! on it that are no Tilo app (a native app is the workspace's, and opens on any of its devices),
//! and the actions it offers on its own hardware.
//!
//! The device answers [`OFFERS`] under [`PROVIDER`], as an action of the app [`APP`] on the
//! resource [`RESOURCE`]. Another of the person's devices reads it through the own-device path
//! ([`crate::own_device`]), as the app the person uses there: the device decides it by the grant
//! letting that app drive it, and refuses it in words without one. Each [`HardwareAction`] it lists
//! is called the same way, at its own address under [`APP`] (`so.tilo.device/sound#mute`), and
//! decided by that grant for the action's kind.

use serde::{Deserialize, Serialize};

/// The app the offers are an action of: the device's own resources.
pub use tilo_actions::remote::DEVICE_APP as APP;
/// The provider a device answers its offers under.
pub use tilo_actions::remote::DEVICE_OFFERS_PROVIDER as PROVIDER;
/// The resource they are an action of: the device itself.
pub const RESOURCE: &str = "device";
/// Read what only this device has ([`Offers`]).
pub const OFFERS: &str = "offers";

/// What [`OFFERS`] answers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offers {
    /// The programs installed on the device that are no Tilo app, by name.
    pub programs: Vec<Program>,
    /// The actions the device offers on its own hardware, by label.
    pub actions: Vec<HardwareAction>,
}

/// One program installed on the device.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// Its desktop-file id, which names it on the device.
    #[serde(rename = "program_id")]
    pub id: String,
    /// What a person knows it by, in the device's language.
    pub name: String,
    /// What it is, when it says.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
}

/// One action the device offers on its own hardware.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareAction {
    /// The resource it is an action of, on the device.
    pub resource: String,
    /// Its id there.
    pub step: String,
    /// What a person calls it.
    pub label: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer reads as a view of another language reads it: field for field, an empty
    /// description left out.
    #[test]
    fn offers_read_field_for_field() {
        let offers = Offers {
            programs: vec![Program {
                id: "org.gimp.GIMP".into(),
                name: "GIMP".into(),
                about: String::new(),
            }],
            actions: vec![HardwareAction {
                resource: "sound".into(),
                step: "mute".into(),
                label: "Mute".into(),
            }],
        };
        let json = serde_json::to_value(&offers).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "programs": [{"program_id": "org.gimp.GIMP", "name": "GIMP"}],
                "actions": [{"resource": "sound", "step": "mute", "label": "Mute"}],
            })
        );
        assert_eq!(serde_json::from_value::<Offers>(json).unwrap(), offers);
    }
}
