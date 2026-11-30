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

impl crate::Shared {
    /// Tell the person about each native part they declined, or this device cannot draw, since the
    /// last pass: the rest of the app runs, and its own program is off. One they allowed started
    /// already.
    pub(crate) fn follow_native_parts(&self) {
        let Some(apps) = &self.launch else {
            return;
        };
        for (answer, app) in apps.answered_native() {
            let why = match answer {
                crate::apps::NativeAnswer::Allowed => continue,
                crate::apps::NativeAnswer::Declined => "native-part-off",
                crate::apps::NativeAnswer::NoVulkan => "native-part-no-vulkan",
            };
            let name = crate::app_names::app_name(&app);
            let notice = crate::platform::notice::Notice::new(
                name.clone(),
                1,
                crate::i18n::t_args("native-part-off-title", &[("app", name.into())]),
                crate::i18n::t(why),
            );
            self.notifications.borrow().tell(&notice);
        }
    }
}
