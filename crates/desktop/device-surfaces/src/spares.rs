//! Spare tilolang processes as the device publishes them: whether this device keeps one ready in
//! each workspace, so an app opens without waiting for its process to start and enter its sandbox.

use tilo_resource::Effect;

/// What the spare processes resource offers: keeping one ready, or letting it go.
#[derive(Clone, Debug, PartialEq, Effect)]
#[effect(operation = "so.tilo.session.spares")]
pub enum SpareAction {
    /// Keep a spare tilolang process ready in each workspace, or stop; a spare holds its
    /// process's memory until a launch claims it
    #[effect(kind = "outside")]
    #[effect(own_device, idempotent, label = "so-tilo-session-spares-keep")]
    Keep {
        /// Whether to keep one ready
        #[param("Whether to keep one ready")]
        on: bool,
    },
}

/// Whether this device keeps a spare tilolang process ready in each workspace.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
pub struct SpareView {
    /// Whether a spare waits in each workspace.
    #[serde(default = "keeping")]
    pub keeping: bool,
}

fn keeping() -> bool {
    true
}

/// The spare processes as a view of another language reads them, and the verb it offers.
#[must_use]
pub(crate) fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<SpareView, SpareAction>("spares", "Spare processes")
}
