//! The person's devices, read for the package store each time it asks.
//!
//! The images an environment stacks may come from any of the person's devices, so which those
//! are is asked afresh of this computer's daemon ([`PERSON_DEVICES`]): the certificates and
//! revocations the record of their devices in their own workspace holds, their servers among
//! them. Each is verified against the person's root as it is added, and nothing is remembered
//! between reads, so a removed device is refused as soon as the removal has synced.

use std::path::PathBuf;

use package_store::{CertifiedFleet, FleetSource};
use tilo_device_identity::login::PERSON_DEVICES;
use tilo_device_identity::login::daemon::DeviceActions;
use tilo_user_identity::{DeviceCert, RevocationEntry};

#[derive(Debug, Clone)]
pub struct UserFleet {
    /// The daemon's native endpoint, which reads the record.
    daemon: PathBuf,
}

/// What the daemon answers of the person's devices.
#[derive(serde::Deserialize)]
struct PersonDevices {
    person: String,
    certificates: Vec<DeviceCert>,
    revocations: Vec<RevocationEntry>,
}

impl UserFleet {
    /// The person's devices as the daemon whose native endpoint is `daemon` reads them.
    pub fn at(daemon: impl Into<PathBuf>) -> Self {
        Self {
            daemon: daemon.into(),
        }
    }

    pub fn from_env() -> Self {
        Self::at(
            crate::images::device_actions()
                .map(|actions| actions.native().to_owned())
                .unwrap_or_default(),
        )
    }
}

impl FleetSource for UserFleet {
    fn fleet(&self) -> Result<CertifiedFleet, String> {
        let answer = DeviceActions::at(&self.daemon).act(PERSON_DEVICES, serde_json::json!({}))?;
        let devices: PersonDevices =
            serde_json::from_value(answer).map_err(|error| error.to_string())?;
        let person = hex::decode(&devices.person)
            .ok()
            .and_then(|person| <[u8; 32]>::try_from(person).ok())
            .ok_or("the daemon named no person's root")?;
        let mut fleet = CertifiedFleet::new(person);
        // Each is checked as it is added: one that does not verify, or is another person's,
        // makes nobody a device of this person.
        for cert in devices.certificates {
            let _ = fleet.certify(cert);
        }
        for entry in devices.revocations {
            let _ = fleet.revoke(entry);
        }
        Ok(fleet)
    }
}
