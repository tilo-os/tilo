//! Whether this device keeps a spare tilolang process, as the device publishes it
//! (`device.spares`): an app then opens without waiting for its process to start and enter its
//! sandbox, and pays for it in the memory a spare holds until a launch claims it.

use serde_json::{Map, Value};
use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_service::{Service, Started, decode, offer, reading};

pub(crate) use tilo_device_surfaces::spares::{SpareAction, SpareView};

pub(crate) const RESOURCE: &str = "session:spares";

/// The spare processes as the session publishes them: the kind a reader with no words of its own
/// knows them by.
#[derive(tilo_resource::Row)]
#[row(kind = "session", label = "Spare processes")]
pub(crate) struct SpareRoot;

/// The spare processes, and whether a spare waits in each workspace.
pub(crate) struct Served {
    /// What the person last set, as this service last read it.
    seen: Option<bool>,
}

impl Served {
    pub(crate) fn new() -> Self {
        Self { seen: None }
    }

    /// Whether a spare waits now.
    fn keeping() -> bool {
        settings_store::launch::SPARE_PROCESSES.get()
    }
}

impl Service for Served {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![offer::<SpareAction>(
            tilo_resource::LiveRow::typed::<SpareRoot>(RESOURCE, crate::i18n::t("session-spares"))
                .into_resource(),
        )]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == RESOURCE).then(|| {
            reading(&SpareView {
                keeping: Self::keeping(),
            })
        })
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        match decode::<SpareAction>(&self.resources(), resource, action, arguments)? {
            SpareAction::Keep { on } => {
                if let Err(error) = settings_store::launch::SPARE_PROCESSES.set(on) {
                    return Err(ApiError::Unavailable {
                        code: "spares-not-kept".to_owned(),
                        reason: format!("the setting is not this device's to keep: {error}"),
                    });
                }
                self.seen = Some(on);
            }
        }
        Ok(Started::Done(ActionOutput::default()))
    }

    /// Whether the setting moved under this service: set from another device, or by the person
    /// elsewhere, so what the page shows is what the device does.
    fn poll(&mut self) -> bool {
        let now = Self::keeping();
        if self.seen == Some(now) {
            return false;
        }
        self.seen = Some(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    tilo_test_env::scenario! {
        fn the_spare_process_setting_is_read_and_kept;

        phase a_device_keeps_spares_until_it_is_told_not_to;
        {
            let store = Arc::new(settings_store::HostDocument::new(
                serde_json::Map::new(),
                |_| Ok(()),
            ));
            let _scoped = settings_store::scoped_source(Some(store));
            let mut served = Served::new();
            assert_eq!(
                served.read(RESOURCE).unwrap()["keeping"],
                true,
                "a device keeps a spare until the person says otherwise"
            );
            let mut arguments = Map::new();
            arguments.insert("on".to_owned(), Value::Bool(false));
            served
                .invoke(RESOURCE, "keep", &arguments)
                .expect("the device is told");
            assert_eq!(served.read(RESOURCE).unwrap()["keeping"], false);
            assert!(!settings_store::launch::SPARE_PROCESSES.get());
            assert!(!served.poll(), "a change this service made is not news again");
            // What another writer makes of it — another window, another device — is news.
            settings_store::launch::SPARE_PROCESSES
                .set(true)
                .expect("the device keeps it");
            assert!(served.poll(), "a change made elsewhere is news");
            assert_eq!(served.read(RESOURCE).unwrap()["keeping"], true);
            assert!(!served.poll(), "and is not news again");
        }
    }
}
