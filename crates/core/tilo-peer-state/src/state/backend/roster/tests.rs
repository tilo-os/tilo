use super::*;
use crate::state::now_ns;
use ed25519_dalek::SigningKey;
use tilo_user_identity::{DeviceCertError, sign_device_cert};

fn labeled(mut certificate: DeviceCert, label: &str) -> DeviceCert {
    certificate.device_label = label.into();
    sign_device_cert(&mut certificate, &SigningKey::from_bytes(&[1; 32])).unwrap();
    certificate
}

tilo_test_env::scenario! {
    fn roster_restores_signed_entries_as_history_wrote_them;

    phase roster_preserves_historical_enrollment_conflicts_and_signature_checks;
    {
        let (peer, _, _, mut member, now) = crate::admission_tests::seeded();
        let authority = peer.owner_certificates()[0].clone();
        let now = now_ns(now);
        member.expires_at_ns = Some(now);
        sign_device_cert(&mut member, &SigningKey::from_bytes(&[1; 32])).unwrap();
        let stored = [member.clone()];
        let enrollment = [member.clone()];
        // Historical exact evidence can outlive expiry; a newly enrolled expired
        // certificate must still fail the current validity check.
        let historical = restore(stored.to_vec(), enrollment.to_vec(), &authority, now).unwrap();
        assert_eq!(
            historical.get(&member.device_public_key).map(AsRef::as_ref),
            Some(&member)
        );
        assert!(matches!(
            restore(Vec::new(), enrollment.to_vec(), &authority, now),
            Err(RosterError::Certificate(DeviceCertError::Expired))
        ));
        let conflicting = labeled(member.clone(), "different signed label");
        assert!(matches!(
            restore(
                vec![member.clone(), conflicting.clone()],
                Vec::new(),
                &authority,
                now
            ),
            Err(RosterError::StoredConflict)
        ));
        // The enrollment is the workspace's word: it stands over the certificate this replica
        // kept, so a device certified again for another person still opens the workspace it
        // joined under the first. A certificate the device carries now is added only for a key
        // the workspace knows nowhere.
        let mut enrolled = member.clone();
        enrolled.expires_at_ns = None;
        enrolled.device_label = "enrolled now".into();
        sign_device_cert(&mut enrolled, &SigningKey::from_bytes(&[1; 32])).unwrap();
        let restored = restore(
            stored.to_vec(),
            vec![enrolled.clone()],
            &authority,
            now,
        )
        .unwrap();
        assert_eq!(
            restored.get(&member.device_public_key).map(AsRef::as_ref),
            Some(&enrolled),
            "the enrollment stands over the durable copy"
        );
        let mut carried = member.clone();
        carried.expires_at_ns = None;
        carried.device_label = "carried now".into();
        sign_device_cert(&mut carried, &SigningKey::from_bytes(&[1; 32])).unwrap();
        let restored = restore(stored.to_vec(), Vec::new(), &carried, now).unwrap();
        assert_eq!(
            restored.get(&member.device_public_key).map(AsRef::as_ref),
            Some(&member),
            "the workspace keeps the certificate it knows, whatever the device carries now"
        );
        let fresh = restore(Vec::new(), Vec::new(), &carried, now).unwrap();
        assert!(
            fresh.contains_key(&carried.device_public_key),
            "a device the workspace knows nowhere is added as it is now"
        );
        member.signature[0] ^= 1;
        let forged = [member];
        assert!(matches!(
            restore(forged.to_vec(), Vec::new(), &authority, now),
            Err(RosterError::Certificate(DeviceCertError::BadSignature))
        ));
    }

    phase roster_restores_many_and_repeated_signed_entries;
    {
        let (peer, _, _, _, now) = crate::admission_tests::seeded();
        let authority = peer.owner_certificates()[0].clone();
        let root = SigningKey::from_bytes(&[1; 32]);
        let mut certificates = Vec::new();
        for index in 0u32..128 {
            let mut key = [91; 32];
            key[..4].copy_from_slice(&index.to_le_bytes());
            let mut value = authority.clone();
            value.device_public_key = SigningKey::from_bytes(&key).verifying_key().to_bytes();
            value.device_label = format!("signed member {index}: {}", "label".repeat(200));
            sign_device_cert(&mut value, &root).unwrap();
            certificates.push(value);
        }
        certificates.push(certificates[0].clone());
        let roster = restore(certificates.clone(), Vec::new(), &authority, now_ns(now)).unwrap();
        for certificate in &certificates {
            assert_eq!(
                roster
                    .get(&certificate.device_public_key)
                    .map(AsRef::as_ref),
                Some(certificate)
            );
        }
    }
}
