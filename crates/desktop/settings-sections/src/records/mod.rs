//! The settings sections as records the session keeps: each published where
//! the settings keep it, with its verbs and a setter of each field, and
//! changed through the settings document with what made the change and who.

mod person;
mod resources;
mod section;

pub use resources::{Declare, Resources};
pub use section::{SettingsResources, section_address, section_surface};
pub use ui::records::{SETTER_VALUE, app_preferences};
