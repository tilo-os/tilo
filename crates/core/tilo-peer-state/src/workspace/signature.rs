//! One signature per workspace change, over the change's identity: its writer's device signs the
//! change's body and must hold its actor, so another device's actor fails.
use super::WorkspaceRefusal;
use automerge::transaction::CommitOptions;
use automerge::{AutoCommit, Change, ChangeHash};
use collab_types::signer::{DeviceSigner, sign_now};

/// The domain a change's identity is hashed under.
const DOMAIN: &str = "tilo.workspace.change-signature/1";

/// Commit what `doc` holds as `key`'s device signs: nothing for a transaction that wrote nothing.
///
/// # Errors
/// The device's signer failed: the write is rolled back, as a change it did not sign never lands.
pub(crate) fn commit(
    doc: &mut AutoCommit,
    key: &dyn DeviceSigner,
    options: &CommitOptions,
) -> Result<Option<ChangeHash>, String> {
    let Some(pending) = doc.pending_change(options) else {
        doc.rollback();
        return Ok(None);
    };
    match footer(&pending, key) {
        Ok(footer) => Ok(doc.commit_pending(pending, footer)),
        Err(error) => {
            doc.rollback();
            Err(format!("this device could not sign its write: {error}"))
        }
    }
}
/// `change` signed again by `key`'s device: the seed a founding device installs, or a stored
/// change it reads back.
///
/// # Errors
/// The device signer refused or failed.
pub(crate) fn sign_stored(change: &Change, key: &dyn DeviceSigner) -> Result<Change, String> {
    Ok(change.with_signature_footer(&footer(change, key)?))
}

/// The device that signed `change`, when its signature holds and its actor is that device's of
/// `generation` — its own, or its host's where `hosts` lists it among the workspace's hosts.
///
/// A change among `signed_here`, which this device signed a moment ago and takes in itself, is
/// these very bytes, as its hash covers its signature: that signature is not checked again. Its
/// actor is, as every change's is.
///
/// # Errors
/// The change carries no signature or bytes after it, its signature does not decode or does not
/// match, or its actor is not the signing device's.
pub(crate) fn verify(
    change: &Change,
    generation: u64,
    hosts: &[[u8; 32]],
    signed_here: &[ChangeHash],
) -> Result<[u8; 32], WorkspaceRefusal> {
    let footer = change.signature_footer().ok_or_else(|| {
        WorkspaceRefusal::ChangeSignature(
            "a change carries no signature by its device, or bytes after it".into(),
        )
    })?;
    let Some((device, signature)) = footer.split_first_chunk::<32>() else {
        return Err(WorkspaceRefusal::ChangeSignature(
            "a change's signature does not decode".into(),
        ));
    };
    let Ok(signature) = <&[u8; 64]>::try_from(signature) else {
        return Err(WorkspaceRefusal::ChangeSignature(
            "a change's signature does not decode".into(),
        ));
    };
    if !signed_here.contains(&change.hash()) {
        tilo_user_identity::verify_remembered(device, &identity(change), signature, true).map_err(
            |error| {
                WorkspaceRefusal::ChangeSignature(format!(
                    "a change's signature does not match its identity: {error:?}"
                ))
            },
        )?;
    }
    let actor = change.actor_id();
    if *actor != crate::workspace_device_actor_at(device, generation)
        && !(hosts.contains(device) && *actor == crate::workspace_host_actor_at(device, generation))
    {
        return Err(WorkspaceRefusal::ForeignActor);
    }
    Ok(*device)
}

/// The device that signed `change`, as its footer names it, once the footer decodes.
#[cfg(test)]
#[must_use]
pub fn signer_of(change: &Change) -> Option<[u8; 32]> {
    change
        .signature_footer()?
        .split_first_chunk::<32>()
        .map(|(device, _)| *device)
}

/// The footer `key`'s device signs `change` with: the device and its signature over the change.
fn footer(change: &Change, key: &dyn DeviceSigner) -> Result<Vec<u8>, String> {
    let signature = sign_now(key, identity(change)).map_err(|error| error.to_string())?;
    let mut footer = key.device_public_key().to_vec();
    footer.extend_from_slice(&signature);
    Ok(footer)
}

fn identity(change: &Change) -> Vec<u8> {
    let mut hasher = blake3::Hasher::new_derive_key(DOMAIN);
    hasher.update(change.signed_body());
    hasher.finalize().as_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use crate::StatePeer;
    use crate::fixture::{WORKSPACE, at, device};
    use std::sync::Arc;

    /// A signer that refuses to sign, as a keystore that fails does.
    struct Refusing([u8; 32]);

    impl collab_types::signer::DeviceSigner for Refusing {
        fn device_public_key(&self) -> [u8; 32] {
            self.0
        }

        fn sign(&self, _: Vec<u8>) -> collab_types::signer::SignFuture<'_> {
            Box::pin(async { Err(collab_types::signer::SignError("locked".into())) })
        }
    }

    #[test]
    fn a_write_its_device_cannot_sign_is_an_error_and_lands_nothing() {
        use automerge::transaction::Transactable as _;
        let mut doc = automerge::AutoCommit::new();
        doc.put(automerge::ROOT, "held", 1_u64).unwrap();
        doc.commit();
        let heads = doc.get_heads();
        doc.put(automerge::ROOT, "written", 2_u64).unwrap();
        let refused = super::commit(
            &mut doc,
            &Refusing([7; 32]),
            &automerge::transaction::CommitOptions::default(),
        );
        assert!(refused.is_err_and(|error| error.contains("locked")));
        assert_eq!(doc.get_heads(), heads, "nothing it did not sign lands");
        assert_eq!(doc.pending_ops(), 0);
    }

    #[test]
    fn a_peer_refuses_a_signer_that_is_not_its_device() {
        let (owner_key, owner_cert) = device(1, 2);
        let (member_key, _) = device(1, 4);
        let mut peer = StatePeer::new(
            WORKSPACE,
            owner_cert,
            vec![],
            tilo_user_identity::RevocationList::new(),
            at(),
        )
        .unwrap();
        peer.write_as_device(owner_key.verifying_key().to_bytes());
        assert!(
            peer.hold_device_signer(Arc::new(member_key)).is_err(),
            "a peer signs only as the device whose copy it is"
        );
        assert!(
            peer.hold_device_signer(Arc::new(owner_key)).is_ok(),
            "and holds its own device's key"
        );
    }
}
