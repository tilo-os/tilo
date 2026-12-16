#![allow(
    clippy::significant_drop_tightening,
    reason = "a test keeps what it serves until it ends, as the daemon does"
)]

//! A computer nobody set up is handed a ticket at its start: it spends it once, and the person's
//! certificate for its key is filed under the person; a later start leaves the ticket alone.

use std::sync::Arc;

use ed25519_dalek::SigningKey;
use serde_json::json;
use tilo_actions::remote::{ActionProvider as _, Caller, InvokeArgument, InvokeRequest};
use tilo_api::daemon::admission::{Admission, Admitted};
use tilo_device_identity::login::{ISSUE, LOG_IN, PROVIDER, Place, RESOURCE};

use super::first_workspace::FirstWorkspace;
use super::ticket::Tickets;
use super::ticket_tests::{ask_device, endpoint, root_in, serve};
use super::unclaimed::{TICKET_CREDENTIAL, claimed, take_handed_ticket};
use crate::device::services::tests::isolated_root;

const HANDED_TICKET_TEST: &str =
    "device::unclaimed_tests::a_handed_ticket_is_spent_once_and_files_the_persons_certificate";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one machine handed a ticket, then a second person, read top to bottom"
)]
async fn a_handed_ticket_is_spent_once_and_files_the_persons_certificate() {
    let Some(root) = isolated_root(HANDED_TICKET_TEST) else {
        return;
    };
    let workspace = tilo_desktop_model::WorkspaceId::new();
    let (issuer, state, issuer_key, issuer_cert, _paths) =
        super::workspaces::ServiceWorkspaces::test_hosting_person(workspace).await;
    let tickets = Tickets::new(
        (issuer_key.clone(), issuer_cert.clone()),
        issuer.endpoint(),
        None,
        root_in(state.path().to_path_buf()),
        Some(FirstWorkspace::founded(Arc::clone(&issuer), workspace)),
        Some(Arc::clone(&issuer)),
        Place::at(
            state.path().join("issuer"),
            tilo_device_identity::IdentityPaths::under(state.path().join("issuer-keys")),
        ),
        issuer.copies().action_service(),
    );
    let router = serve(&issuer, issuer.copies().action_service());
    let printed = ask_device(&tickets, ISSUE, json!({"capability": "member"}))
        .await
        .expect("the person's device issues a ticket");

    // A new machine: its device key, and nothing else. The isolated child starts with a person
    // of its own, which this test's machine is not.
    let _ = std::fs::remove_dir_all(tilo_device_identity::persist::collaboration_identity_root());
    if let Ok(dir) = tilo_identity::store::account_identity_dir_from_env() {
        let _ = std::fs::remove_dir_all(dir);
    }
    let keys = tilo_api::calls::device_keys();
    let key = SigningKey::from_bytes(&[0x5a; 32]);
    // Its daemon spends the ticket at its start, holding the key it took.
    let _machine_daemon = super::ticket_tests::the_daemons_key(&keys, &key);
    let place = Place::here(keys.clone()).unwrap();
    let credentials = root.join("credentials");
    std::fs::create_dir_all(&credentials).unwrap();
    std::fs::write(
        credentials.join(TICKET_CREDENTIAL),
        format!("{}\n", printed["ticket"].as_str().unwrap()),
    )
    .unwrap();
    let own = crate::device::services::this_account_uid();
    assert!(
        !claimed(&place, &key, &root, own),
        "no identity names the key yet"
    );
    let machine_endpoint = endpoint(&key).await;
    let machine_service = tilo_peer_state::actions::ActionService::new(
        key.clone(),
        Arc::new(tilo_peer_state::actions::NoActions),
    );
    assert_eq!(
        take_handed_ticket(&place, &key, &root, own, None)
            .await
            .map(|taken| taken.is_ok()),
        None,
        "a start handed no ticket spends none"
    );

    let device = take_handed_ticket(&place, &key, &root, own, Some(&credentials))
        .await
        .expect("an unclaimed machine spends the ticket it was handed")
        .unwrap_or_else(|why| panic!("the issuer certifies the machine: {why:#}"));
    let person = issuer_cert.user_public_key;
    assert_eq!(device.cert.user_public_key, person);
    assert_eq!(
        device.cert.device_public_key,
        key.verifying_key().to_bytes()
    );
    let filed =
        tilo_device_identity::persist::read_device_cert(&keys.device_cert_for_user(&person))
            .expect("the certificate is filed under the person it names");
    assert_eq!(filed, device.cert);
    assert!(
        claimed(&place, &key, &root, own),
        "the person's certificate names the key now"
    );

    // A second start: the ticket beside the certificate is left unspent, so its being spent
    // already says nothing.
    assert!(
        take_handed_ticket(&place, &key, &root, own, Some(&credentials))
            .await
            .is_none(),
        "a claimed machine leaves a handed ticket alone"
    );

    // A second person logs in on the same machine with a ticket of their own: the one device key
    // gets a second certificate, filed under them, and the first stays.
    let second = tilo_desktop_model::WorkspaceId::new();
    let (second_service, second_state, second_key, second_cert, _) =
        super::workspaces::ServiceWorkspaces::test_hosting_person(second).await;
    let second_tickets = Tickets::new(
        (second_key.clone(), second_cert.clone()),
        second_service.endpoint(),
        None,
        root_in(second_state.path().to_path_buf()),
        Some(FirstWorkspace::founded(Arc::clone(&second_service), second)),
        Some(Arc::clone(&second_service)),
        Place::at(
            second_state.path().join("issuer"),
            tilo_device_identity::IdentityPaths::under(second_state.path().join("issuer-keys")),
        ),
        second_service.copies().action_service(),
    );
    let second_router = serve(&second_service, second_service.copies().action_service());
    let second_printed = ask_device(&second_tickets, ISSUE, json!({"capability": "member"}))
        .await
        .expect("the second person's device issues a ticket");
    let machine_daemon = Tickets::new(
        (key.clone(), device.cert.clone()),
        machine_endpoint.clone(),
        None,
        Arc::new(|| Ok(None)),
        None,
        None,
        place.clone(),
        machine_service.clone(),
    );
    ask_device(
        &machine_daemon,
        LOG_IN,
        json!({"ticket": second_printed["ticket"], "agent": "tilo"}),
    )
    .await
    .unwrap_or_else(|why| panic!("the second person's device certifies the machine: {why}"));
    let theirs = |cert: &tilo_user_identity::DeviceCert| {
        tilo_device_identity::persist::read_device_cert(
            &keys.device_cert_for_user(&cert.user_public_key),
        )
        .unwrap()
    };
    assert_eq!(
        theirs(&second_cert).device_public_key,
        key.verifying_key().to_bytes()
    );
    assert_eq!(
        theirs(&issuer_cert),
        device.cert,
        "the first person's certificate stays"
    );

    machine_endpoint.close().await;
    let _ = second_router.shutdown().await;
    let _ = router.shutdown().await;
}

/// A connection of this process's own account, as the daemon reads it.
#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn this_account(_: &std::os::unix::net::UnixStream) -> std::io::Result<crate::seats::Peer> {
    Ok(crate::seats::Peer {
        uid: rustix::process::geteuid().as_raw(),
        pid: None,
    })
}

/// The device key signs as the device for another program only through the daemon: a connection of
/// this device's own account or of its person is answered with a signature under the device's
/// public key, and a stranger's account, another person's key and a founding link are refused.
/// The request names no device: the daemon's own key is the only one it can sign with. A program
/// of the account, an app Tilo launched among them, is asked about instead.
/// This device's own actions, as a connection of this account admitted as what it says asks them.
#[cfg(unix)]
fn seated_by(
    key: &SigningKey,
    dir: &std::path::Path,
) -> impl Fn(
    Admitted,
    Option<u32>,
    bool,
    Option<crate::seats::AppAt>,
) -> crate::device::unclaimed::DeviceOnly {
    use crate::seats::{Seat, Seated, Seats};
    let keys = tilo_device_identity::IdentityPaths::under(dir.join("identity"));
    let own = rustix::process::geteuid().as_raw();
    let admission = Box::leak(Box::new(Admission::new(own, false)));
    let place = Place::at(dir.join("login"), keys);
    let answered = crate::device::unclaimed::DeviceOnly::new(key.clone(), place);
    let seats = Arc::new(Seats::new(admission, answered.clone(), this_account));
    move |admitted, pid, linked, app| {
        let seat = Seat {
            uid: own,
            pid,
            pin: None,
            admitted,
            account: admitted,
            app,
            founding: false,
            linked,
        };
        answered.seated(Seated::new(seat, Arc::clone(&seats)))
    }
}

/// The device's own `action` with `args`, as invocation `id`.
fn request(
    action: &str,
    args: &serde_json::Value,
    id: tilo_actions::InvocationId,
) -> InvokeRequest {
    crate::device::test_support::invoke_with_id(
        id,
        tilo_actions::remote::RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(RESOURCE, action),
        },
        InvokeArgument::json(args.clone()),
    )
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_device_key_signs_only_for_its_own_system_and_its_person() {
    use tilo_actions::remote::{ActionCallError, ReceiptStatus};
    use tilo_device_identity::login::{OPEN_VAULT, SIGN};

    let dir = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[0x2f; 32]);
    let message = b"the device signs this";
    let seat = seated_by(&key, dir.path());
    let signing = json!({"message": hex::encode(message)});
    let ask = |admitted, linked, app| {
        let signs = request(SIGN, &signing, tilo_actions::InvocationId::new());
        seat(admitted, None, linked, app).invoke(&Caller::local_system(), signs)
    };

    // This device's own account and its person, from their linked shell: answered with the
    // device's signature, asking nobody.
    let launched = crate::seats::AppAt {
        app: "so.tilo.notes".to_owned(),
        workspace: String::new(),
        pid: 1,
        acts_for: crate::seats::ActsFor::App,
    };
    for (admitted, linked) in [
        (Admitted::Device, true),
        (Admitted::Person([0x31; 32]), true),
    ] {
        let receipt = ask(admitted, linked, None)
            .await
            .expect("a call is answered")
            .expect("the device signs for its own system and its person");
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("the device signed: {receipt:?}");
        };
        let signature = output
            .value
            .as_ref()
            .and_then(|value| value.get("signature"))
            .and_then(serde_json::Value::as_str)
            .expect("the answer carries a signature");
        let signature = ed25519_dalek::Signature::from_bytes(
            &<[u8; 64]>::try_from(hex::decode(signature).unwrap()).unwrap(),
        );
        key.verifying_key()
            .verify_strict(message, &signature)
            .expect("the signature is the device key's");
    }

    // Any other program of the account, an app Tilo launched among them, is asked about on the
    // person's devices before the key serves it: with no person here to ask, it is refused in
    // words that say where it would have been asked, and neither signs nor opens the vault.
    let vault = json!({
        "salt": hex::encode([0u8; 32]),
        "account": "ada",
        "sealed": hex::encode(b"the vault"),
    });
    for (action, args) in [(SIGN, &signing), (OPEN_VAULT, &vault)] {
        for app in [None, Some(launched.clone())] {
            let unasked = seat(Admitted::Device, None, false, app)
                .invoke(
                    &Caller::local_system(),
                    request(action, args, tilo_actions::InvocationId::new()),
                )
                .await
                .unwrap()
                .unwrap();
            let ReceiptStatus::Failed { error } = unasked.status else {
                panic!("a program nobody can be asked about is refused: {unasked:?}");
            };
            assert!(
                error.message.contains("Tilo asks you on your devices"),
                "{error:?}"
            );
        }
    }

    // Any other account, another person's key and a founding link: refused, and no signature.
    for admitted in [
        Admitted::Stranger,
        Admitted::Key {
            person: [0x32; 32],
            key: [0x33; 32],
        },
        Admitted::Founding { key: [0x34; 32] },
    ] {
        let refused = ask(admitted, false, None)
            .await
            .expect("a refusal is an answer")
            .expect_err("the device key is not theirs to sign with");
        assert!(
            matches!(refused, ActionCallError::Refused { .. }),
            "{admitted:?} must be refused: {refused:?}"
        );
    }
}

/// How a call ended is read by one connection of the process that made it: no other process
/// naming the call reads it, nor one the kernel names not, nor its own other connections.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_calls_answer_is_read_once_by_the_caller_that_made_it() {
    use Admitted::Device;
    use tilo_actions::remote::InvocationState as State;

    let dir = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[0x2f; 32]);
    let seat = seated_by(&key, dir.path());
    let (caller, id) = (Caller::local_system(), tilo_actions::InvocationId::new());
    let (me, another) = (std::process::id(), std::os::unix::process::parent_id());
    let (me, another) = (Some(me), Some(another));
    let mine = seat(Device, me, false, None);
    // A login with nothing to log in with: taken at once, and failed after.
    let invoked = mine.invoke(&caller, request(LOG_IN, &json!({}), id));
    invoked.await.unwrap().unwrap();
    let read = |pid| seat(Device, pid, false, None).observe(&caller, &id);
    assert!(read(another).is_none(), "another process reads it");
    assert!(read(None).is_none(), "an unnamed process reads it");
    let ended = || mine.observe(&caller, &id).filter(State::is_terminal);
    tilo_test_env::wait_for("the login to end", ended);
    assert!(ended().is_some(), "its reader reads its end again");
    assert!(read(me).is_none(), "its own other connection reads its end");
    drop(mine);
    assert!(read(me).is_none(), "its end is read twice");
    assert!(read(another).is_none(), "another process reads its end");
}

/// A computer nobody claimed lists its own actions and its seats' to root in the language root
/// asks in: every label is its catalogue's, none written in the code.
#[cfg(target_os = "linux")]
#[test]
fn a_computer_nobody_claimed_names_its_actions_in_the_callers_language() {
    use tilo_actions::remote::{CatalogueQuery, MAX_CATALOGUE_PAGE};

    // What the daemon does before its endpoint answers anyone.
    tilo_ui_base::i18n::install_resource_words();
    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    let device = crate::device::unclaimed::DeviceOnly::new(
        SigningKey::from_bytes(&[0x3c; 32]),
        Place::at(dir.path().join("login"), keys),
    );
    let listed = |provider: &str, language: &str| -> Vec<(String, String)> {
        let query = CatalogueQuery {
            provider: Some(provider.to_owned()),
            language: Some(language.to_owned()),
            max_results: MAX_CATALOGUE_PAGE,
            ..CatalogueQuery::default()
        };
        device
            .query(&Caller::local_system(), query)
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the computer answers")
            .expect("root reads its listing")
            .rows
            .into_iter()
            .filter_map(|row| row.action)
            .map(|action| (action.address.action, action.action_label))
            .collect()
    };
    let mut in_code = Vec::new();
    for provider in [
        tilo_device_identity::login::PROVIDER,
        crate::seats::PROVIDER,
    ] {
        let german = listed(provider, "de-DE");
        assert!(!german.is_empty(), "{provider} lists its actions");
        let source = listed(provider, "en-US");
        in_code.extend(
            super::environment_directory_tests::not_read_from_a_catalogue(
                provider,
                &german,
                Some(&source),
            ),
        );
    }
    assert!(in_code.is_empty(), "listed in English: {in_code:#?}");
}

/// The certificate a person's root signs for this computer's device key, listed `label`, as a
/// ticket login files it.
fn signed_for(root: &SigningKey, key: &SigningKey, label: &str) -> tilo_user_identity::DeviceCert {
    let now = tilo_clock::unix_now_ns();
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.to_owned(),
        capabilities: tilo_user_identity::DeviceCapabilities::member(),
        issued_at_ns: now.saturating_sub(60_000_000_000),
        expires_at_ns: Some(now.saturating_add(3_600_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, root).unwrap();
    cert
}

/// What a login answers for this computer, whose key is `key`: the person's root `person` signed
/// its certificate, and it enters through no server of theirs yet.
fn logged_in_as(
    key: &SigningKey,
    person: &SigningKey,
    label: &str,
) -> tilo_device_identity::login::Device {
    let cert = signed_for(person, key, label);
    tilo_device_identity::login::Device {
        site: "tilo.sh".to_owned(),
        host_origin: "https://tilo.sh".to_owned(),
        workspace: "phone".to_owned(),
        workspace_name: None,
        agent: "tilo".to_owned(),
        server_cert: cert.clone(),
        cert,
        server_address: None,
    }
}

/// A login killed as it wrote its entry wrote nothing: the next start has nothing to finish, and
/// goes on waiting for a sign-in as a computer that never had one.
#[test]
fn a_login_stopped_before_its_entry_is_a_computer_that_never_signed_in() {
    let test = "device::unclaimed_tests::a_login_stopped_before_its_entry_is_a_computer_that_never_signed_in";
    let Some(profile) = super::services::tests::isolated_profile(test) else {
        return;
    };
    let own = crate::device::services::this_account_uid();
    let _taken = super::services::tests::taking_the_device_key();
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let key = tilo_device_identity::persist::taken_device_key(&keys).unwrap();
    let place = Place::here(keys.clone()).unwrap();
    let device = logged_in_as(&key, &SigningKey::from_bytes(&[0x41; 32]), "phone");

    // The cut is the login's own first write: the path it writes is taken by a directory, so the
    // login stops there as a process killed as it wrote stops, having published nothing.
    let entry = place.dir().join(tilo_device_identity::login::ENTRY);
    std::fs::create_dir(&entry).unwrap();
    tilo_device_identity::login::file_login(&place, &device)
        .expect_err("the login stops at its first write");
    std::fs::remove_dir(&entry).unwrap();

    assert!(
        tilo_device_identity::login::kept_entry(&place).is_none()
            && tilo_device_identity::login::served_cert(&keys).is_none(),
        "a login cut before its first write kept nothing"
    );
    super::unclaimed::finish_stopped_sign_in(&place, &key, &profile, own)
        .expect("nothing was kept, so nothing is left to finish");
    assert!(
        !claimed(&place, &key, &profile, own),
        "the person's services wait for a sign-in rather than start as nobody"
    );
}

/// A login killed between writing its entry and writing the certificate the entry carries leaves
/// the entry alone. The next start files the certificate from the entry and writes the identity,
/// so the person's services start as their device instead of waiting on a sign-in that is over.
#[test]
fn a_login_stopped_between_its_entry_and_certificate_is_finished_at_the_next_start() {
    let test = "device::unclaimed_tests::\
                a_login_stopped_between_its_entry_and_certificate_is_finished_at_the_next_start";
    let Some(profile) = super::services::tests::isolated_profile(test) else {
        return;
    };
    let own = crate::device::services::this_account_uid();
    let _taken = super::services::tests::taking_the_device_key();
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let key = tilo_device_identity::persist::taken_device_key(&keys).unwrap();
    let place = Place::here(keys.clone()).unwrap();
    let person = SigningKey::from_bytes(&[0x42; 32]);
    let device = logged_in_as(&key, &person, "phone");

    // The cut is the login's own second write: the entry is published, and the certificate's
    // path is taken by a directory, so the login stops before the certificate is.
    let certificate = keys.device_cert_for_user(&device.cert.user_public_key);
    std::fs::create_dir_all(&certificate).unwrap();
    tilo_device_identity::login::file_login(&place, &device)
        .expect_err("the login stops at its second write");
    std::fs::remove_dir(&certificate).unwrap();

    assert_eq!(
        tilo_device_identity::login::kept_entry(&place).as_ref(),
        Some(&device),
        "the entry the login wrote says where this computer enters"
    );
    assert!(
        tilo_device_identity::login::filed_entry(&place).is_none(),
        "the certificate the entry carries is not filed beside it yet"
    );
    assert!(
        !claimed(&place, &key, &profile, own),
        "the identity record is what a killed sign-in leaves out"
    );

    super::unclaimed::finish_stopped_sign_in(&place, &key, &profile, own)
        .expect("the sign-in is finished from the entry it kept");

    assert!(
        claimed(&place, &key, &profile, own),
        "the person's services start as the person the certificate names"
    );
    assert_eq!(
        tilo_device_identity::login::filed_entry(&place).as_ref(),
        Some(&device),
        "the certificate is filed from the entry, and a start can enter through it"
    );
}

/// A login killed after it filed its entry and certificate but before it wrote the identity
/// leaves both; the next start writes the identity, which is the last step the login had left.
#[test]
fn a_login_stopped_between_its_certificate_and_identity_is_finished_at_the_next_start() {
    let test = "device::unclaimed_tests::\
                a_login_stopped_between_its_certificate_and_identity_is_finished_at_the_next_start";
    let Some(profile) = super::services::tests::isolated_profile(test) else {
        return;
    };
    let own = crate::device::services::this_account_uid();
    let _taken = super::services::tests::taking_the_device_key();
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let key = tilo_device_identity::persist::taken_device_key(&keys).unwrap();
    let place = Place::here(keys.clone()).unwrap();
    let person = SigningKey::from_bytes(&[0x43; 32]);
    let device = logged_in_as(&key, &person, "phone");
    tilo_device_identity::login::file_login(&place, &device).unwrap();

    // The cut is the identity's own first write: the person's key path is taken by a directory,
    // so the login stops there, with everything it filed before it.
    std::fs::remove_file(&keys.user_pubkey).unwrap();
    std::fs::create_dir_all(&keys.user_pubkey).unwrap();
    let cut = tilo_identity::provisioning::adopt_login_certificate(
        &crate::device::services::this_accounts_root_dir().unwrap(),
        &keys,
        &device.cert,
        tilo_clock::unix_now_ns(),
    );
    assert!(
        cut.is_err(),
        "the login stops at the identity's first write"
    );
    std::fs::remove_dir(&keys.user_pubkey).unwrap();
    assert!(
        !claimed(&place, &key, &profile, own),
        "the identity record is what a killed sign-in leaves out"
    );

    super::unclaimed::finish_stopped_sign_in(&place, &key, &profile, own)
        .expect("the sign-in is finished from what it kept");

    assert!(
        claimed(&place, &key, &profile, own),
        "the person's services start as the person the certificate names"
    );
    let record = tilo_identity::store::resolve_active_identity(
        &crate::device::services::this_accounts_root_dir().unwrap(),
    )
    .expect("the identity the login was writing is kept");
    let metadata = tilo_identity::store::load_metadata_from_path(&record).unwrap();
    assert_eq!(
        metadata.group_public_key,
        person.verifying_key().to_bytes(),
        "the identity is the person the certificate names"
    );
    // A start looks again at every part that follows: finishing twice is finishing once.
    super::unclaimed::finish_stopped_sign_in(&place, &key, &profile, own)
        .expect("a sign-in already finished is left as it is");
}

/// A certificate with no entry beside it names nowhere to enter, so nothing kept can finish it.
/// The start says so and drops it, so the computer is one that never signed in rather than one
/// that waits forever for a sign-in it cannot finish.
#[test]
fn a_certificate_with_no_entry_beside_it_is_said_and_dropped() {
    let test = "device::unclaimed_tests::a_certificate_with_no_entry_beside_it_is_said_and_dropped";
    let Some(profile) = super::services::tests::isolated_profile(test) else {
        return;
    };
    let own = crate::device::services::this_account_uid();
    let _taken = super::services::tests::taking_the_device_key();
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    let key = tilo_device_identity::persist::taken_device_key(&keys).unwrap();
    let place = Place::here(keys.clone()).unwrap();
    let cert = signed_for(&SigningKey::from_bytes(&[0x44; 32]), &key, "phone");
    tilo_device_identity::login::file_certificate(&place, &cert).unwrap();

    let error = super::unclaimed::finish_stopped_sign_in(&place, &key, &profile, own)
        .expect_err("a certificate that names nowhere to enter cannot be finished");
    assert!(
        error.to_string().contains("Tilo sign-in did not finish")
            && error.to_string().contains("Sign in again"),
        "the start says what a person does about it: {error}"
    );
    assert!(
        tilo_device_identity::login::served_cert(&keys).is_none(),
        "the certificate nothing names is dropped"
    );
    assert!(
        super::unclaimed::finish_stopped_sign_in(&place, &key, &profile, own).is_ok(),
        "a computer that never signed in is waited on for one, not failed"
    );
}

/// A device whose daemon took its key, its key and certificates kept in `dir`: its key, its
/// place, and the hold on its key, which certificates are filed under.
fn a_device_in(
    dir: &std::path::Path,
) -> (
    SigningKey,
    Place,
    tilo_device_identity::persist::DeviceKeyLock,
) {
    let keys = tilo_device_identity::IdentityPaths::under(dir.join("identity"));
    keys.ensure_directories().unwrap();
    let key = SigningKey::from_bytes(&[0x5d; 32]);
    let taken = super::ticket_tests::the_daemons_key(&keys, &key);
    (key, Place::at(dir.join("login"), keys), taken)
}

/// A computer's person is the first person whose certificate for its key was filed: a second
/// person's sign-in on it files their certificate beside the first's and never takes the device
/// over, whichever of the two is filed first: the device is served as the first's certificate.
#[test]
fn the_first_person_filed_stays_the_devices_person() {
    let ada = SigningKey::from_bytes(&[0x61; 32]);
    let bo = SigningKey::from_bytes(&[0x62; 32]);
    for (first, second) in [(&ada, &bo), (&bo, &ada)] {
        let dir = tempfile::tempdir().unwrap();
        let (key, place, _taken) = a_device_in(dir.path());
        for person in [first, second] {
            tilo_device_identity::login::file_certificate(&place, &signed_for(person, &key, "pc"))
                .unwrap();
        }
        let device = crate::device::unclaimed::DeviceOnly::new(key.clone(), place.clone());
        assert_eq!(
            tilo_device_identity::login::certified_by(&place, &device.public_key()).len(),
            2,
            "both people's certificates name the key"
        );
        let first = first.verifying_key().to_bytes();
        assert_eq!(
            device.person(),
            Some(first),
            "the person filed first is the device's"
        );
        let served = tilo_device_identity::login::served_cert(place.keys());
        assert_eq!(served.map(|cert| cert.user_public_key), Some(first));
    }
}

/// A certificate for this computer's key that was filed with no person named beside it is
/// nobody's: the device has no person, and is nobody's device yet.
#[test]
fn a_certificate_filed_with_no_person_named_is_nobodys() {
    let dir = tempfile::tempdir().unwrap();
    let keys = tilo_device_identity::IdentityPaths::under(dir.path().join("identity"));
    keys.ensure_directories().unwrap();
    let key = SigningKey::from_bytes(&[0x5e; 32]);
    let cert = signed_for(&SigningKey::from_bytes(&[0x63; 32]), &key, "pc");
    tilo_device_identity::persist::write_device_cert(
        &keys.device_cert_for_user(&cert.user_public_key),
        &cert,
    )
    .unwrap();
    let place = Place::at(dir.path().join("login"), keys);
    let device = crate::device::unclaimed::DeviceOnly::new(key.clone(), place.clone());
    assert_eq!(device.person(), None, "the certificate names no person");
    assert!(
        !tilo_device_identity::login::claimed(&place, &key.verifying_key().to_bytes()),
        "a device with no person is nobody's"
    );
}
