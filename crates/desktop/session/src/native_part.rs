//! Whether a package may run its native part on this device: a program of the package's own, as a
//! process of its own beside the package's language sandbox, with the GPU.
//!
//! Only the person at the device answers it ([`tilo_capabilities::DeviceCap::Native`] is personal):
//! they are asked once, on the system's own sheet, in words that say what the package gets. A lasting yes is
//! kept as their answer about this device, which Settings lists under Permissions and takes back;
//! a no leaves the package's language and wasm parts running, and says why its native part is off.

/// The question's kind, which the person is asked as an asked record ([`crate::program_asks`]).
/// It names the app and nothing else: what running the part gives it is the same for every
/// package.
pub(crate) const KIND: &str = "app.native";
