//! What the layout check of Tilo's own apps runs beside their windows: the sample data of the
//! outside services the Mail and Tube apps stand on, and the session's settings service over a
//! person's settings kept in memory, so a scenario makes a person's own themes through the
//! appearance's own actions and the window shows what the service then publishes.

use std::sync::Arc;

use serde_json::{Map, Value as Json};
use settings_sections::service::SettingsService;
use settings_store::SettingsSource;
use tilo_service::Service as _;

/// The device the settings service publishes its device sections for: one of the check's own,
/// never the machine's.
const DEVICE: &str = "abababababababababababababababababababababababababababababababab";

/// Register everything the check runs beside its windows. Called once, before it checks.
pub fn register() {
    tilolang_mail::sample::register();
    tilolang_youtube::sample::register();
    // The device sections are published at the check's own device, not at whichever device this
    // machine's session last left the settings on.
    ui::settings_device::read_settings_on(DEVICE);
    tilolang_cli::layout_check::register_service(settings);
}

/// The session's settings service as a window's provider, over settings it keeps in memory for as
/// long as the window lives: nothing it changes reaches this machine's settings, or another
/// window's.
struct Settings {
    service: SettingsService,
    /// The settings it keeps, which it reads as this thread's own only while it runs: a worker
    /// lays several windows out in turn, each over its own.
    kept: Arc<dyn SettingsSource>,
}

impl Settings {
    /// Run `work` over the settings this service keeps.
    fn over<T>(kept: &Arc<dyn SettingsSource>, work: impl FnOnce() -> T) -> T {
        let _scope = settings_store::scoped_source(Some(Arc::clone(kept)));
        work()
    }
}

/// A fresh settings service, the person at the window's own.
fn settings() -> Box<dyn tilolang_window::Service> {
    let (kept, _workspaces) = settings_sections::in_memory::attached();
    let kept: Arc<dyn SettingsSource> = kept;
    let service = Settings::over(&kept, || {
        let mut service = SettingsService::new();
        service.own_person(tilolang_cli::layout_check::ME, &[]);
        service
    });
    Box::new(Settings { service, kept })
}

impl tilolang_window::Service for Settings {
    fn app(&self) -> &'static str {
        settings_store::workspace::SURFACE_APP
    }

    /// The device grants changing the person's settings to the package that asks for it, as it
    /// does its own Settings app.
    fn grant(&self) -> Option<&'static str> {
        Some(settings_store::workspace::SET_EVERY_SETTING)
    }

    fn read(&self, resource: &str) -> Option<Json> {
        Self::over(&self.kept, || self.service.read(resource))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Json>,
    ) -> Result<(), String> {
        let service = &mut self.service;
        Self::over(&self.kept, || service.invoke(resource, action, arguments))
            .map(drop)
            .map_err(|error| error.to_string())
    }
}
