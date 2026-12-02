//! A device added beside another of the person's introduces itself when the record asks for it.
//!
//! The person adds a device from one beside it (`so.tilo.devices` `add-nearby-device`): the
//! record of their devices keeps the ask under the new key, named ([`Devices::joins`]). The new
//! device reads the record as any device of theirs does, and when the ask names its own key it
//! keeps the certificate the person's root signed for it into the record under the name the ask
//! holds ([`Devices::keep_nearby_device`]). Every list of their devices shows it from then on, and
//! the hosts keeping the record admit it.
//!
//! Only the device the ask names does this: another device of theirs that reads the ask knows no
//! certificate of the key it may write in its name.

use tilo_user_identity::DeviceCert;
use tilo_workspace_service::workspaces::person_workspace::devices::{DEVICES, Devices};
use tilo_workspace_service::workspaces::{FollowedRecord, Workspaces, person_workspace};

/// Read the record of the person's devices as it changes, and introduce this device when the
/// person asks for its key beside one of theirs: `cert` is this device's certificate, and
/// `workspaces` keeps the record it writes into.
pub(crate) fn serve(devices: FollowedRecord, cert: DeviceCert, workspaces: Workspaces) {
    let mut changes = devices.changes();
    tilo_rt::part().spawn(async move {
        loop {
            // The record as it stands now, an ask it already holds at this start included.
            introduce(&devices, &cert, &workspaces).await;
            if changes.changed().await.is_err() {
                return;
            }
        }
    });
}

/// Keep this device's certificate, under the name the record asks for, once the record asks.
async fn introduce(devices: &FollowedRecord, cert: &DeviceCert, workspaces: &Workspaces) {
    if asked_name(devices, cert).is_none() {
        return;
    }
    let certificate = match postcard::to_allocvec(cert) {
        Ok(bytes) => hex::encode(bytes),
        Err(error) => {
            tracing::warn!(%error, "this device's certificate does not encode");
            return;
        }
    };
    let key = hex::encode(cert.device_public_key);
    let workspace = person_workspace::workspace_id(workspaces);
    if let Err(error) = person_workspace::apply_on(
        workspaces,
        &workspace,
        DEVICES,
        Devices::KEEP_NEARBY_DEVICE.with((key, certificate)),
    )
    .await
    {
        tracing::warn!(
            %error,
            "this device, asked for beside another, is not listed in the record"
        );
    }
}

/// The name the record asks this device by: `None` where the record keeps no ask for its key, has
/// its certificate already, or does not read here.
fn asked_name(devices: &FollowedRecord, cert: &DeviceCert) -> Option<String> {
    asked_in(&devices.state::<Devices>().ok()?, cert)
}

/// [`asked_name`], in one reading of the record.
fn asked_in(record: &Devices, cert: &DeviceCert) -> Option<String> {
    let key = tilo_resource::Id::from_raw(hex::encode(cert.device_public_key));
    if record
        .devices
        .get(&key)
        .is_some_and(|kept| kept.cert().is_some())
    {
        return None;
    }
    record
        .joins
        .get(&key)
        .map(|asked| asked.name.clone())
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use tilo_user_identity::{DeviceCapabilities, DeviceCert};

    use super::*;

    fn certificate(seed: u8) -> DeviceCert {
        let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
        let mut cert = DeviceCert {
            user_public_key: root.verifying_key().to_bytes(),
            device_public_key: ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .to_bytes(),
            device_label: "a tablet".to_owned(),
            capabilities: DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, &root).expect("the root signs");
        cert
    }

    /// The ask names this device until its certificate is kept, with the name the person gave it:
    /// another key's ask is no ask of this device's, and keeping the certificate takes the ask
    /// away with the name it holds.
    #[test]
    fn the_ask_names_this_device_until_its_certificate_is_kept() {
        let cert = certificate(2);
        let key = hex::encode(cert.device_public_key);
        let mut record = tilo_resource::Replica::<Devices>::new().in_app("so.tilo.model", "Model");
        record
            .apply(Devices::ADD_NEARBY_DEVICE.with((key.clone(), "Ada's tablet".to_owned())))
            .expect("the person adds it beside their laptop");
        let state = record.state().expect("the record reads");
        assert!(
            state.devices.is_empty(),
            "an ask is no entry of the person's devices yet"
        );
        assert_eq!(
            asked_in(&state, &cert).as_deref(),
            Some("Ada's tablet"),
            "the ask names this device"
        );
        assert_eq!(
            asked_in(&state, &certificate(3)),
            None,
            "another device's ask is none of this device's"
        );
        record
            .apply(Devices::KEEP_NEARBY_DEVICE.with((
                key.clone(),
                hex::encode(postcard::to_allocvec(&cert).expect("a certificate encodes")),
            )))
            .expect("this device keeps its certificate");
        let state = record.state().expect("the record reads");
        assert_eq!(
            asked_in(&state, &cert),
            None,
            "the certificate kept completes the ask"
        );
        let kept = state
            .devices
            .get(&tilo_resource::Id::from_raw(key))
            .expect("the entry is the person's device now");
        assert_eq!(kept.name.as_deref(), Some("Ada's tablet"));
    }
}
