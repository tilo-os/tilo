use std::time::Duration;

use package_store::{ImageTrust, MaterializeError};
use tilo_app_package::{ImageSpec, Kind, PackageMeta, SigningIdentity, manifest::Arch, seal_image};
use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert, RevocationEntry};
use tilo_workspace_service::workspaces::person_workspace::devices;

const TEST: &str = "device::shell_runtime_tests::an_image_another_device_of_the_persons_signed_is_trusted_while_their_record_lists_it";

/// An image another device of the person's built is trusted by the shell runtime while the
/// record of their devices lists it, and refused once their root took it back, once its
/// certificate ran out, and for every key the root did not sign as a device of theirs: an
/// agent's, one confined to a workspace, one a stand-in issued and one a host placed.
#[test]
fn an_image_another_device_of_the_persons_signed_is_trusted_while_their_record_lists_it() {
    let Some(profile) = crate::device::services::tests::isolated_root(TEST) else {
        return;
    };
    let running = crate::daemon::Running::start(&profile).unwrap();
    let daemon = running.services(Duration::from_secs(60)).unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set(tilo_machine::DAEMON_NATIVE_VAR, running.native_socket());
    let trust = ImageTrust::new().with_fleet(ush::fleet::UserFleet::from_env());
    let root = tilo_identity::store::load_from_path(
        crate::device::services::device_root_record().unwrap(),
    )
    .unwrap();
    let person = root.group_public_key();
    let dir = tempfile::tempdir().unwrap();
    let workspaces = daemon.workspaces();
    let (now, minute) = (tilo_clock::unix_now_ns(), 60_000_000_000);
    let keep = |cert: &DeviceCert| {
        let kept = tilo_rt::part()
            .handle()
            .block_on(devices::keep(workspaces, cert));
        kept.unwrap();
    };
    let sealed = |label: &str, signer: &SigningIdentity| sealed(&dir.path().join(label), signer);
    let listed = |label: &str, capabilities, expires_at_ns| {
        let signer = SigningIdentity::generate();
        let mut cert = DeviceCert {
            user_public_key: person,
            device_public_key: signer.public_key_bytes(),
            device_label: label.into(),
            capabilities,
            issued_at_ns: now.saturating_sub(minute),
            expires_at_ns,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, &root).unwrap();
        keep(&cert);
        (cert, sealed(label, &signer))
    };

    let (desk, built) = listed("desk", DeviceCapabilities::member(), None);
    trust
        .check(&built)
        .expect("the desk is one of the person's devices");
    let ended = Some(now.saturating_sub(1));
    let (_, expired) = listed("old-phone", DeviceCapabilities::member(), ended);
    let agents = DeviceCapabilities::agent_grant(AgentScope::agent_in([1; 16], "codex"));
    let (_, agents) = listed("agent", agents, Some(now.saturating_add(minute)));
    let (_, confined) = listed("vm", DeviceCapabilities::workspace_device([7; 16]), None);

    // A stand-in the root took back still signed for a device, and a host the person let place
    // records (none of their devices) placed one: neither device is one the root signed.
    let (stand_in, issued) = issued_by_others(&root, person, now);
    let mut taken_back = RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: stand_in.device_public_key,
        revoked_at_ns: now.saturating_sub(5 * minute),
        reason: tilo_user_identity::RevocationReason::Compromised,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut taken_back, &root).unwrap();
    // A stand-in is none of the person's devices: the record keeps neither it nor its revocation.
    let revoking = devices::revoke(workspaces, &person, &taken_back);
    tilo_rt::part().handle().block_on(revoking).unwrap_err();
    let [late, placed] = issued.map(|(cert, signer)| {
        keep(&cert);
        sealed(&cert.device_label, &signer)
    });
    for image in [&expired, &agents, &confined, &late, &placed] {
        let refused = trust.check(image);
        assert!(
            matches!(refused, Err(MaterializeError::Untrusted { .. })),
            "{refused:?}"
        );
    }

    let mut entry = RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: desk.device_public_key,
        revoked_at_ns: now,
        reason: tilo_user_identity::RevocationReason::Stolen,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, &root).unwrap();
    let revoking = devices::revoke(workspaces, &person, &entry);
    tilo_rt::part().handle().block_on(revoking).unwrap();
    let refused = trust.check(&built);
    assert!(
        matches!(refused, Err(MaterializeError::Revoked { .. })),
        "{refused:?}"
    );
    running.stop().unwrap();
}

/// A stand-in the person's root certified with the device it then issued, and the device a host
/// the root granted placing placed: each device's certificate with its key.
fn issued_by_others(
    root: &dyn tilo_user_identity::StatementSigner,
    person: [u8; 32],
    now: u64,
) -> (DeviceCert, [(DeviceCert, SigningIdentity); 2]) {
    let minute = 60_000_000_000;
    let stand_in_key = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    let mut stand_in = tilo_user_identity::prepare_stand_in_cert(
        person,
        stand_in_key.verifying_key().to_bytes(),
        "stand-in",
        now.saturating_sub(10 * minute),
        now.saturating_add(60 * minute),
    );
    tilo_user_identity::sign_device_cert(&mut stand_in, root).unwrap();
    let late = SigningIdentity::generate();
    let mut issued = DeviceCert {
        user_public_key: person,
        device_public_key: late.public_key_bytes(),
        device_label: "after-revocation".into(),
        capabilities: DeviceCapabilities::member(),
        issued_at_ns: now.saturating_sub(minute),
        expires_at_ns: Some(now.saturating_add(30 * minute)),
        signature: [0; 64],
        issuer: Some(Box::new(stand_in.clone())),
    };
    tilo_user_identity::sign_device_cert(&mut issued, &stand_in_key).unwrap();
    let host_key = ed25519_dalek::SigningKey::from_bytes(&[43; 32]);
    let records = tilo_user_identity::PlacedRecords::new([9; 16], [[1; 32]]).unwrap();
    let mut grant = tilo_user_identity::prepare_placing_grant(
        person,
        host_key.verifying_key().to_bytes(),
        records.clone(),
        "host",
        now.saturating_sub(10 * minute),
        None,
    );
    tilo_user_identity::sign_device_cert(&mut grant, root).unwrap();
    let placed_key = SigningIdentity::generate();
    let mut placed = tilo_user_identity::prepare_placed_device_cert(
        &grant,
        placed_key.public_key_bytes(),
        records,
        "placed",
        now.saturating_sub(minute),
        now.saturating_add(60 * minute),
    );
    tilo_user_identity::sign_device_cert(&mut placed, &host_key).unwrap();
    (stand_in, [(issued, late), (placed, placed_key)])
}

/// A runtime image holding only `tree`'s `bash`, signed by `signer`.
fn sealed(tree: &std::path::Path, signer: &SigningIdentity) -> PackageMeta {
    std::fs::create_dir_all(tree.join("usr/bin")).unwrap();
    std::fs::write(
        tree.join("usr/bin/bash"),
        tree.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    let spec = ImageSpec {
        kind: Kind::EnvRuntime,
        id: "so.tilo.env-runtime".into(),
        version: "44.1.0".into(),
        name: None,
        arch: Arch::X86_64,
        runtime: None,
        packages: vec!["bash-0:5.2.37-1.fc44.x86_64".into()],
    };
    seal_image(tree, &spec, signer).unwrap().meta
}
