//! The record of a person's devices, kept in their own workspace on two of their devices: what
//! one device says there reaches the other as any change of the workspace does.
#![allow(
    clippy::large_futures,
    clippy::significant_drop_tightening,
    reason = "a fixture failing is its test failing, and each test keeps both devices to the end"
)]

use std::collections::BTreeSet;
use std::time::Duration;

use tilo_resource::{Id, Invoke, Resource as _};
use tilo_server_protocol::servers::person_workspace_id;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

use super::super::Workspaces;
use super::super::fixtures::{
    TestHost, device_cert, hosting_device, invitation, test_host_holding,
};
use super::super::fixtures::{group_keys, member_service};
use super::super::person_workspace::{
    self, apply_on,
    devices::{DEVICES, Devices, OwnerSession, UnlockAnswer},
    read_on,
    wake::{self, Ipv4Subnet, WAKE_FACT, WakeInterfaceKind, WakeRoute, WakeState},
};
use super::tests::catching_up;

/// The person's desktop, which founded their own workspace and keeps itself in the record of
/// their devices, its certificate, their laptop, which took the workspace in, and the workspace.
async fn desk_and_laptop(
    one: &std::path::Path,
    two: &std::path::Path,
) -> (TestHost, DeviceCert, TestHost, String) {
    let (desk_key, desk_cert) = hosting_device();
    let desk = test_host_holding(one, &desk_key, &desk_cert, group_keys()).await;
    let own = person_workspace::found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the desktop founds the person's own workspace");
    assert_eq!(own, person_workspace_id(&desk_cert.user_public_key));
    // The record is there before the laptop takes the workspace in, as it is once the desktop
    // kept itself: the laptop's copy follows it from then on.
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&desk_cert).unwrap(),
    )
    .await
    .expect("the desktop is among the person's devices");
    let laptop = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let invited = invitation(&desk, &desk_cert, &own, 51, &laptop.1).await;
    let laptop = member_service(two, laptop).await;
    let joined = laptop
        .workspaces()
        .join_member(&invited)
        .await
        .expect("the laptop takes the person's workspace in");
    assert_eq!(
        joined.to_string(),
        own,
        "the laptop holds the same workspace"
    );
    catching_up(laptop.workspaces(), joined).await;
    (desk, desk_cert, laptop, own)
}

/// Wait until `reader`'s record of the person's devices in `workspace` reads as `done` says.
async fn reads(reader: &Workspaces, workspace: &str, what: &str, done: fn(&Devices) -> bool) {
    let (reader, workspace) = (reader.clone(), workspace.to_owned());
    tilo_test_env::within(what, async move {
        loop {
            if read_on::<Devices>(&reader, &workspace, DEVICES)
                .await
                .is_ok_and(|devices| done(&devices))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The wake interface a device keeps on `lan`, its MAC ending `mac`.
fn on_lan(lan: Ipv4Subnet, mac: u8, magic_packet: bool) -> WakeRoute {
    WakeRoute {
        mac: [0x02, 0, 0, 0, 0, mac],
        kind: WakeInterfaceKind::Ethernet,
        magic_packet,
        subnet: Some(lan),
    }
}

/// The write that keeps `cert`'s wake interfaces as `routes` in the record of the person's
/// devices.
fn keeps(cert: &DeviceCert, routes: &[WakeRoute]) -> Invoke<Devices> {
    let Ok(encoded_cert) = postcard::to_allocvec(cert) else {
        unreachable!("a device certificate encodes");
    };
    Devices::KEEP_FACT.with((
        hex::encode(cert.device_public_key),
        hex::encode(encoded_cert),
        WAKE_FACT.to_owned(),
        wake::encoded(routes),
    ))
}

/// Each device keeps the interface it wakes through in the record of the person's devices, and
/// the laptop's reaches the desktop.
async fn keep_the_wake_interfaces(
    desk: &TestHost,
    laptop: &TestHost,
    own: &str,
    desk_cert: &DeviceCert,
    laptop_cert: &DeviceCert,
    lan: Ipv4Subnet,
) {
    let Ok(()) = apply_on(
        laptop.workspaces(),
        own,
        DEVICES,
        keeps(laptop_cert, &[on_lan(lan, 9, true)]),
    )
    .await
    else {
        unreachable!("the laptop keeps the interface it wakes through");
    };
    let Ok(()) = apply_on(
        desk.workspaces(),
        own,
        DEVICES,
        keeps(desk_cert, &[on_lan(lan, 1, false)]),
    )
    .await
    else {
        unreachable!("the desktop keeps its own");
    };
    reads(
        desk.workspaces(),
        own,
        "the laptop's interface reaches the desktop",
        |devices| devices.devices.values().any(wake::wakeable),
    )
    .await;
}

/// The laptop, back on its LAN, reads the ask of itself and says so in the record, where the
/// desktop reads that it woke.
async fn the_laptop_says_it_is_back(
    laptop: &TestHost,
    desk: &TestHost,
    own: &str,
    laptop_key: &str,
    desk_key: &str,
    lan: Ipv4Subnet,
    now_ns: i64,
    send: impl FnMut([u8; 6], Ipv4Subnet) -> bool,
) {
    reads(
        laptop.workspaces(),
        own,
        "the wake reaches the laptop",
        |devices| devices.wakes.values().any(|ask| ask.sent_ns > 0),
    )
    .await;
    let Ok(record) = read_on::<Devices>(laptop.workspaces(), own, DEVICES).await else {
        unreachable!("the laptop holds the record of its devices");
    };
    let writes = wake::answering(
        &record,
        laptop_key,
        &[on_lan(lan, 9, true)],
        now_ns,
        &mut BTreeSet::new(),
        send,
    );
    for write in writes {
        let Ok(()) = apply_on(laptop.workspaces(), own, DEVICES, write).await else {
            unreachable!("the laptop says it is back");
        };
    }
    reads(
        desk.workspaces(),
        own,
        "the laptop's word reaches the desktop",
        |devices| devices.wakes.values().any(|ask| ask.awake_ns > 0),
    )
    .await;
    let Ok(record) = read_on::<Devices>(desk.workspaces(), own, DEVICES).await else {
        unreachable!("the desktop holds the record of its devices");
    };
    let Some(ask) = record.wakes.get(&Id::from_raw(laptop_key)) else {
        unreachable!("the record lists the laptop's wake");
    };
    assert_eq!(ask.asked_by, desk_key);
    assert_eq!(ask.sent_by, desk_key, "the desktop sent the packets");
    assert_eq!(ask.state(i64::MAX), WakeState::Awake);
}

/// A lock the person says on their desktop shows on their laptop: the desktop writes it into the
/// record of their devices in their own workspace, and the laptop, holding that workspace too,
/// reads it there with no word between the two sessions.
#[tokio::test]
async fn the_person_s_lock_follows_their_other_devices() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let locked = OwnerSession {
        locked: true,
        changed_ms: 1_700_000_000_000,
        active_ms: 1_699_999_940_000,
        using: false,
    };
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::saying_session(&desk_cert.device_public_key, locked),
    )
    .await
    .expect("the desktop says it locked");

    let desktop = Id::from_raw(hex::encode(desk_cert.device_public_key));
    let said = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    assert_eq!(said.devices.get(&desktop).unwrap().session, locked);
    reads(
        laptop.workspaces(),
        &own,
        "the desktop's lock reaches the laptop",
        |devices| devices.devices.values().any(|device| device.session.locked),
    )
    .await;
    let read = read_on::<Devices>(laptop.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    assert_eq!(
        read.devices.get(&desktop).map(|device| device.session),
        Some(locked),
        "the laptop reads the desktop's lock as the desktop said it"
    );
    drop(desk);
}

/// What the person answered a boot on their desktop is theirs on their laptop too: the answer is in
/// the laptop's record, so a boot that asks it next hears the same answer, and the record's
/// history there lists the answer as the desktop's step.
#[tokio::test]
async fn an_answer_on_one_device_reads_in_the_others_record_and_history() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let answer = UnlockAnswer {
        device: hex::encode(desk_cert.device_public_key),
        enrolment: hex::encode([0x21; 32]),
        boot: hex::encode([0x33; 16]),
        slot: format!("{}:1", hex::encode([0x11; 16])),
        allowed: true,
        at_ns: 1_700_000_000_000_000_000,
        until_ns: 1_700_000_300_000_000_000,
    };
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::answering(&answer),
    )
    .await
    .expect("the person lets the boot unlock, on the desktop");

    reads(
        laptop.workspaces(),
        &own,
        "the desktop's answer reaches the laptop",
        |devices| !devices.unlocks.is_empty(),
    )
    .await;
    let read = read_on::<Devices>(laptop.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    assert_eq!(
        read.unlocks.values().cloned().collect::<Vec<_>>(),
        [answer],
        "the laptop holds the answer as it was made"
    );

    let bytes = laptop
        .workspaces()
        .resource_document(&own, DEVICES.0, DEVICES.1)
        .await
        .unwrap()
        .expect("the laptop holds the record");
    let mut doc = automerge::AutoCommit::load(&bytes).unwrap();
    let allow = Devices::declarations()
        .into_iter()
        .map(|declared| declared.id)
        .find(|id| id.starts_with("allow"))
        .expect("the record declares letting a boot unlock");
    let desktop = automerge::ActorId::from(desk_cert.device_public_key.to_vec());
    assert!(
        doc.get_changes(&[]).iter().any(|change| {
            change.actor_id() == &desktop
                && change
                    .message()
                    .is_some_and(|message| message.contains(&*allow))
        }),
        "the record's history lists the answer as the desktop's step"
    );
    drop(desk);
}

/// The person wakes their sleeping laptop from their desktop: the desktop asks it in the record of
/// their devices, the desktop's daemon finds itself on the laptop's LAN and sends the packets, and
/// the laptop, once back, says so in the record, where the desktop reads that it woke.
#[tokio::test]
async fn a_device_woken_from_another_says_it_is_back_in_the_record() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let laptop_cert = laptop.workspaces().device_cert().clone();
    let lan = "192.168.1.0/24".parse().unwrap();
    keep_the_wake_interfaces(&desk, &laptop, &own, &desk_cert, &laptop_cert, lan).await;

    let (desk_key, laptop_key) = (
        hex::encode(desk_cert.device_public_key),
        hex::encode(laptop_cert.device_public_key),
    );
    let asked_ns = 1_700_000_000_000_000_000;
    let record = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    let ask = wake::asking(
        &record,
        &desk_cert.user_public_key,
        &desk_key,
        "laptop",
        asked_ns,
    )
    .expect("the laptop can be woken from the desktop's LAN");
    apply_on(desk.workspaces(), &own, DEVICES, ask)
        .await
        .expect("the desktop asks the wake");

    // The desktop's daemon reads the ask and sends the packets from here.
    let record = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    let mut sent = Vec::new();
    let mut done = BTreeSet::new();
    let writes = wake::answering(
        &record,
        &desk_key,
        &[on_lan(lan, 1, false)],
        asked_ns + 1,
        &mut done,
        |mac, subnet| {
            sent.push((mac, subnet));
            true
        },
    );
    assert_eq!(
        sent,
        [([0x02, 0, 0, 0, 0, 9], lan)],
        "one packet, for the laptop"
    );
    for write in writes {
        apply_on(desk.workspaces(), &own, DEVICES, write)
            .await
            .expect("the desktop says it sent them");
    }
    assert!(
        wake::answering(
            &record,
            &desk_key,
            &[on_lan(lan, 1, false)],
            asked_ns + 2,
            &mut done,
            |_, _| { panic!("a wake taken up is not sent again") }
        )
        .is_empty()
    );

    // The laptop is back: its daemon reads the ask of itself and says so.
    the_laptop_says_it_is_back(
        &laptop,
        &desk,
        &own,
        &laptop_key,
        &desk_key,
        lan,
        asked_ns + 3,
        |_, _| panic!("the laptop does not wake itself"),
    )
    .await;
    drop(desk);
}

/// A speaker moves from the person's desktop to their laptop through the record of their devices:
/// the desktop asks, the laptop says it holds the speaker's bond, the desktop says it let go, and
/// the laptop says it connected it, each reading the other's step in its own copy.
#[tokio::test]
async fn an_accessory_moves_to_another_device_through_the_record() {
    use super::super::person_workspace::accessory::{self, Part, Radio};
    use super::super::person_workspace::devices::MoveStage;

    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let laptop_cert = laptop.workspaces().device_cert().clone();
    let (desk_key, laptop_key) = (
        hex::encode(desk_cert.device_public_key),
        hex::encode(laptop_cert.device_public_key),
    );
    apply_on(
        laptop.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&laptop_cert).unwrap(),
    )
    .await
    .expect("the laptop is among the person's devices");
    reads(
        desk.workspaces(),
        &own,
        "the laptop reaches the desktop's record",
        |devices| devices.devices.iter().count() == 2,
    )
    .await;

    let asked_ns = 1_700_000_000_000_000_000;
    let speaker = "AA:BB:CC:DD:EE:01";
    let here = |_: &str| true;
    let (mut on_desk, mut on_laptop) = (Part::default(), Part::default());
    let record = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    let ask = accessory::asking(
        &record,
        &desk_key,
        speaker,
        "Speaker",
        &laptop_key,
        asked_ns,
    )
    .expect("the speaker can move to the laptop");
    apply_on(desk.workspaces(), &own, DEVICES, ask)
        .await
        .expect("the desktop asks the move");

    // Each device takes its part as its copy of the record reaches the step before it.
    let steps = [
        (true, MoveStage::Asked, Radio::Inspect),
        (false, MoveStage::Ready, Radio::Release),
        (true, MoveStage::Released, Radio::Take),
    ];
    for (offset, (on_the_laptop, stage, radio)) in (1..).zip(steps) {
        let (host, key, part) = if on_the_laptop {
            (&laptop, laptop_key.as_str(), &mut on_laptop)
        } else {
            (&desk, desk_key.as_str(), &mut on_desk)
        };
        let (workspaces, workspace) = (host.workspaces().clone(), own.clone());
        let record = tilo_test_env::within("the step before reaches the device", async move {
            loop {
                if let Ok(record) = read_on::<Devices>(&workspaces, &workspace, DEVICES).await
                    && record.moves.values().any(|kept| kept.stage == stage)
                {
                    return record;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        let (writes, work) = accessory::turns(&record, key, here, asked_ns + offset, part);
        assert!(writes.is_empty(), "nothing is given up");
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].radio, radio);
        let write = accessory::finished(&work[0], true, part, asked_ns + offset).unwrap();
        apply_on(host.workspaces(), &own, DEVICES, write)
            .await
            .expect("the device says how its step went");
    }

    reads(
        desk.workspaces(),
        &own,
        "the laptop's word that it connected the speaker reaches the desktop",
        |devices| {
            devices
                .moves
                .values()
                .any(|kept| kept.stage == MoveStage::Moved)
        },
    )
    .await;
    let record = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    the_move_is_recorded(&record, &desk_key, &laptop_key, speaker, asked_ns + 2);
    // A move that ended asks nothing more of either device.
    assert!(
        accessory::turns(&record, &desk_key, here, asked_ns + 4, &mut on_desk)
            .1
            .is_empty()
    );
    drop(desk);
}

/// The move is in the record: from the desktop to the laptop, named as the person's speaker, let
/// go before the laptop took it.
fn the_move_is_recorded(
    record: &Devices,
    desk_key: &str,
    laptop_key: &str,
    speaker: &str,
    released_ns: i64,
) {
    let Some(kept) = record.moves.get(&Id::from_raw(speaker)) else {
        unreachable!("the record lists the move of the speaker");
    };
    assert_eq!(
        (kept.from.as_str(), kept.to.as_str()),
        (desk_key, laptop_key)
    );
    assert_eq!(kept.name, "Speaker");
    assert_eq!(kept.released_ns, released_ns);
}

/// A computer seals the records of the person's own workspace with its own key service from the
/// moment its service is built, and again once it starts over: nobody hands the service to the
/// keys, so what the service writes while it starts finds who reads the workspace.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread")]
async fn a_computer_seals_its_person_s_records_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let own = {
        let (computer, _keys) =
            super::super::fixtures::test_host_keyed(dir.path(), &key, &cert).await;
        let own = person_workspace::found_named_by_the_fixture(computer.workspaces())
            .await
            .expect("the computer founds the person's own workspace");
        apply_on(
            computer.workspaces(),
            &own,
            DEVICES,
            Devices::keeping(&cert).unwrap(),
        )
        .await
        .expect("the computer keeps itself among the person's devices");
        own
    };
    let (computer, _keys) = super::super::fixtures::test_host_keyed(dir.path(), &key, &cert).await;
    let sealed = computer
        .workspaces()
        .read_now(&own, |state| {
            // The record is a store document: the placement that founds it, and the content
            // that follows it. Both are the person's own and both are sealed.
            let records: Vec<(String, String)> = state
                .records()
                .into_iter()
                .filter(|(app, _)| *app == DEVICES.0)
                .collect();
            assert!(
                !records.is_empty(),
                "the workspace holds the record of the person's devices"
            );
            records
                .into_iter()
                .all(|(app, record)| state.publication().is_sealed_document(&app, &record))
        })
        .map(|(_, sealed)| sealed);
    assert_eq!(sealed, Some(true), "the record is sealed");
    let (_, laptop) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[2; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    apply_on(
        computer.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&laptop).unwrap(),
    )
    .await
    .expect("the computer writes the sealed record again once it started over");
    let devices = read_on::<Devices>(computer.workspaces(), &own, DEVICES)
        .await
        .expect("the computer opens its own record");
    for kept in [&cert, &laptop] {
        let id = Id::from_raw(hex::encode(kept.device_public_key));
        assert!(devices.devices.get(&id).is_some(), "both writes read back");
    }
}

/// The person's laptop takes their own workspace in and only reads it, its keys its own key
/// service's as on any device: it opens the record of their devices that the desktop wrote before
/// it came, sealed to the person's devices alone, and what the desktop writes there after. Nothing
/// the laptop writes asks for that record's keys: reading the record does, and the desktop's key
/// service lets it in with the keys of every write before.
#[cfg(feature = "device-keys")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_only_reads_opens_its_person_s_records_written_before_it_came() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk_key, desk_cert) = hosting_device();
    let (desk, _desk_keys) =
        super::super::fixtures::test_host_keyed(one.path(), &desk_key, &desk_cert).await;
    let own = person_workspace::found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the desktop founds the person's own workspace");
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&desk_cert).unwrap(),
    )
    .await
    .expect("the desktop is among the person's devices");

    let (laptop_key, laptop_cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let invited = invitation(&desk, &desk_cert, &own, 52, &laptop_cert).await;
    let (laptop, _laptop_keys) =
        super::super::fixtures::test_host_keyed_as_member(two.path(), &laptop_key, &laptop_cert)
            .await;
    let joined = laptop
        .workspaces()
        .join_member(&invited)
        .await
        .expect("the laptop takes the person's workspace in");
    catching_up(laptop.workspaces(), joined).await;
    holds_devices(
        laptop.workspaces(),
        &own,
        "the laptop opens what the desktop wrote before it came",
        &[&desk_cert],
    )
    .await;

    let (_, phone) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "phone",
        DeviceCapabilities::member(),
    );
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&phone).unwrap(),
    )
    .await
    .expect("the desktop keeps the phone");
    holds_devices(
        laptop.workspaces(),
        &own,
        "the laptop opens what the desktop writes after",
        &[&desk_cert, &phone],
    )
    .await;
    laptop.shutdown().await;
    desk.shutdown().await;
}

/// Wait until `reader`'s record of the person's devices in `workspace` keeps every one of `kept`.
#[cfg(feature = "device-keys")]
async fn holds_devices(reader: &Workspaces, workspace: &str, what: &str, kept: &[&DeviceCert]) {
    let ids: Vec<Id> = kept
        .iter()
        .map(|cert| Id::from_raw(hex::encode(cert.device_public_key)))
        .collect();
    tilo_test_env::within(what, async {
        loop {
            if read_on::<Devices>(reader, workspace, DEVICES)
                .await
                .is_ok_and(|devices| ids.iter().all(|id| devices.devices.get(id).is_some()))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A write to the record of the person's devices after the one that founded it names the app
/// whose record it is: every device decides a change of a document against that app's surface,
/// and a change naming no app has one guessed from the kind's id, which the app publishes no
/// verb of.
#[tokio::test]
async fn a_change_of_the_devices_record_names_the_app_that_keeps_it() {
    let one = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let desk = test_host_holding(one.path(), &key, &cert, group_keys()).await;
    let own = person_workspace::found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the desktop founds the person's own workspace");
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&cert).unwrap(),
    )
    .await
    .expect("the desktop is among the person's devices");
    // A change of the record the first write founded: the device it keeps says its session.
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::saying_session(
            &cert.device_public_key,
            OwnerSession {
                locked: false,
                changed_ms: 1_700_000_000_000,
                active_ms: 1_699_999_990_000,
                using: true,
            },
        ),
    )
    .await
    .expect("the change is decided against the record's app");

    let bytes = desk
        .workspaces()
        .resource_document(&own, DEVICES.0, DEVICES.1)
        .await
        .unwrap()
        .expect("the record is here");
    let mut doc = automerge::AutoCommit::load(&bytes).unwrap();
    let apps: Vec<String> = tilo_resource::history::versions(&mut doc)
        .iter()
        .filter_map(|version| {
            version
                .context
                .as_ref()?
                .app
                .as_ref()
                .map(|app| app.id.clone())
        })
        .collect();
    assert_eq!(
        apps,
        [DEVICES.0, DEVICES.0],
        "the founding write and the change each name the record's app"
    );
    drop(desk);
}

/// Two writes of the person's devices record from one device, made at once, both land: each is
/// built on what the one before it wrote, so one number is never given to two changes of the
/// record.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_writes_of_one_device_record_at_once_both_land() {
    let one = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let desk = test_host_holding(one.path(), &key, &cert, group_keys()).await;
    let own = person_workspace::found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the desktop founds the person's own workspace");
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&cert).unwrap(),
    )
    .await
    .expect("the desktop is among the person's devices");
    let (locked, open) = (
        OwnerSession {
            locked: true,
            changed_ms: 1_700_000_000_000,
            active_ms: 1_699_999_990_000,
            using: false,
        },
        OwnerSession {
            locked: false,
            changed_ms: 1_700_000_000_500,
            active_ms: 1_700_000_000_000,
            using: true,
        },
    );
    let (first, second) = tokio::join!(
        apply_on(
            desk.workspaces(),
            &own,
            DEVICES,
            Devices::saying_session(&cert.device_public_key, locked),
        ),
        apply_on(
            desk.workspaces(),
            &own,
            DEVICES,
            Devices::saying_session(&cert.device_public_key, open),
        ),
    );
    first.expect("the desktop says it locked");
    second.expect("the desktop says how its session stands");
    let bytes = desk
        .workspaces()
        .resource_document(&own, DEVICES.0, DEVICES.1)
        .await
        .unwrap()
        .expect("the record is here");
    let mut doc = automerge::AutoCommit::load(&bytes).unwrap();
    let mut numbers: Vec<(Vec<u8>, u64)> = Vec::new();
    for change in doc.get_changes(&[]) {
        let number = (change.actor_id().to_bytes().to_vec(), change.seq());
        assert!(
            !numbers.contains(&number),
            "one number {number:?} is given to two changes of the devices record"
        );
        numbers.push(number);
    }
    let desktop = Id::from_raw(hex::encode(cert.device_public_key));
    let record = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    let said = record
        .devices
        .get(&desktop)
        .expect("the desktop is kept")
        .session;
    assert!(
        said == locked || said == open,
        "the record keeps one of the two things the desktop said: {said:?}"
    );
    drop(desk);
}

/// The desktop says where its endpoint answers in the record of the person's devices; the laptop
/// reads those addresses there, so it dials the desktop directly when no relay and no discovery
/// find it.
#[tokio::test]
async fn a_devices_record_says_where_its_endpoint_answers() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let answers: Vec<std::net::SocketAddr> = desk
        .workspaces()
        .endpoint_addr()
        .addrs
        .iter()
        .filter_map(|address| match address {
            iroh_base::TransportAddr::Ip(socket) => Some(*socket),
            _ => None,
        })
        .collect();
    assert!(
        !answers.is_empty(),
        "the desktop's endpoint is bound at an address"
    );
    desk.workspaces()
        .say_endpoint()
        .await
        .expect("the desktop says where its endpoint answers");
    let told = answers.clone();
    let key = hex::encode(desk_cert.device_public_key);
    tilo_test_env::within("the laptop reads where the desktop answers", async move {
        loop {
            let devices = read_on::<Devices>(laptop.workspaces(), &own, DEVICES).await;
            if devices.is_ok_and(|devices| {
                devices
                    .devices
                    .iter()
                    .any(|(device, kept)| device.as_str() == key && kept.endpoint_addrs() == told)
            }) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Two of the person's devices write the record of their devices before either write is kept, as
/// a session's own write and the founding of their workspace reach it together: the record is
/// founded once, whole, so the write that comes after the founding finds it and both land.
#[tokio::test]
async fn two_writes_of_a_fresh_devices_record_both_land() {
    let one = tempfile::tempdir().unwrap();
    let (key, desk) = hosting_device();
    let host = test_host_holding(one.path(), &key, &desk, group_keys()).await;
    let own = person_workspace::found_named_by_the_fixture(host.workspaces())
        .await
        .expect("the person's own workspace is founded here");
    let (_, laptop) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let keeping = |cert: &DeviceCert| {
        apply_on(
            host.workspaces(),
            &own,
            DEVICES,
            Devices::keeping(cert).unwrap(),
        )
    };
    let (theirs, ours) = futures::join!(keeping(&desk), keeping(&laptop));
    theirs.expect("the desktop is listed in the record the founding places");
    ours.expect("the laptop is listed in the same record");
    let read = read_on::<Devices>(host.workspaces(), &own, DEVICES)
        .await
        .expect("the record of the person's devices reads");
    let listed = read.listed(&desk.user_public_key);
    for cert in [&desk, &laptop] {
        assert!(
            listed
                .iter()
                .any(|listed| listed.cert.device_public_key == cert.device_public_key),
            "the record lists {}",
            cert.device_label
        );
    }
}

/// Many writes of the person's devices at once, the first of them founding the record, all land:
/// each is numbered after the one kept before it, so the store refuses none as a change it
/// already holds under that number.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn writes_of_one_record_at_once_all_land() {
    let dir = tempfile::tempdir().unwrap();
    let (desk_key, desk_cert) = hosting_device();
    let desk = test_host_holding(dir.path(), &desk_key, &desk_cert, group_keys()).await;
    let own = person_workspace::found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the desktop founds the person's own workspace");
    let names: BTreeSet<String> = (0..50).map(|n| format!("fact{n}")).collect();
    let written = futures::future::join_all(names.iter().map(|name| {
        let (workspaces, cert) = (desk.workspaces().clone(), desk_cert.clone());
        let name = name.clone();
        tokio::spawn(async move {
            person_workspace::devices::keep_own_fact(&workspaces, &cert, &name, "00").await
        })
    }))
    .await;
    for kept in written {
        kept.unwrap().expect("each write of the record lands");
    }
    let devices = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    let desktop = Id::from_raw(hex::encode(desk_cert.device_public_key));
    let facts: BTreeSet<String> = devices
        .devices
        .get(&desktop)
        .unwrap()
        .facts
        .keys()
        .cloned()
        .collect();
    assert_eq!(facts, names, "the record holds every write");
    // Every write is this device's: the record's writers do not grow with its writes.
    let writers = writers_of(desk.workspaces(), &own).await;
    for name in &names {
        person_workspace::devices::keep_own_fact(desk.workspaces(), &desk_cert, name, "01")
            .await
            .expect("a further write lands");
    }
    assert_eq!(writers_of(desk.workspaces(), &own).await, writers);
    drop(desk);
}

/// The actors that wrote the person's devices record, as `workspaces`' store holds it.
async fn writers_of(workspaces: &Workspaces, own: &str) -> BTreeSet<automerge::ActorId> {
    let state = workspaces.workspace(own).await.unwrap();
    let mut hosted = state.lock().await;
    let mut store = workspaces.store_of(&mut hosted);
    let doc = store
        .content_document(Devices::KIND, DEVICES.1)
        .unwrap()
        .unwrap();
    let writers = doc
        .get_changes(&[])
        .iter()
        .map(|change| change.actor_id().clone())
        .collect();
    drop(store);
    writers
}

/// Wait until `reader` refuses `device` everywhere it reads a revocation: its log, a read of the
/// devices record in `workspace`, and the keys its gates refuse.
async fn refuses_from_now(reader: &Workspaces, workspace: &str, device: &DeviceCert) {
    let person = device.user_public_key;
    tilo_test_env::within("the device is kept in the log", async {
        while !reader.revocations().refuses(device) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    tilo_test_env::within("a read of the record lists the device revoked", async {
        loop {
            if read_on::<Devices>(reader, workspace, DEVICES)
                .await
                .is_ok_and(|read| {
                    read.listed(&person).iter().any(|listed| {
                        listed.cert.device_public_key == device.device_public_key
                            && listed.device.revoked(&listed.cert)
                    })
                })
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    tilo_test_env::within("the gates refuse the device", async {
        while !reader.blocked_keys().refuses(device) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The phone the person took back on their desktop, with the revocation in the rows their own
/// workspace's governance carries and none of it in the devices record, as after a raw write took
/// it out before the laptop read the record: the laptop refuses the phone all the same, at its
/// gates and in every read of the record, and nothing writes the revocation back into the record.
#[tokio::test]
async fn a_device_refuses_a_revocation_the_record_lacks_from_the_workspace_s_rows() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, _, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let person = root.verifying_key().to_bytes();
    let (_, phone) = device_cert(&root, "phone", DeviceCapabilities::member());
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&phone).unwrap(),
    )
    .await
    .expect("the desktop keeps the phone");
    let mut entry = tilo_user_identity::RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: phone.device_public_key,
        revoked_at_ns: phone.issued_at_ns + 1,
        reason: tilo_user_identity::RevocationReason::Stolen,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, &root).unwrap();
    // The desktop hosts the workspace: its governance carries the revocation, and the record
    // never holds it.
    let hosted = desk.workspaces().workspace(&own).await.unwrap();
    let mut hosted = hosted.lock().await;
    desk.workspaces()
        .carry_revocations(&mut hosted, std::slice::from_ref(&entry))
        .await
        .expect("the workspace carries the revocation");
    drop(hosted);

    let (reader, workspace) = (laptop.workspaces().clone(), own.clone());
    let id = tilo_server_protocol::WorkspaceId::parse(&own).unwrap();
    tilo_test_env::within("the laptop's copy carries the revocation", async {
        while !reader.member_copy(id).await.is_some_and(|(_, peer)| {
            peer.governance()
                .carried_revocations()
                .iter()
                .any(|carried| carried.revoked_device_public_key == phone.device_public_key)
        }) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    refuses_from_now(&reader, &workspace, &phone).await;
    for (device, workspaces) in [
        ("desktop", desk.workspaces()),
        ("laptop", laptop.workspaces()),
    ] {
        let raw = workspaces
            .resource_document(&own, DEVICES.0, DEVICES.1)
            .await
            .unwrap()
            .expect("the record is held");
        assert!(
            tilo_resource::Replica::<Devices>::load(&raw)
                .unwrap()
                .state()
                .unwrap()
                .revocations(&person)
                .is_empty(),
            "nothing writes the revocation into the {device}'s record"
        );
    }
}

/// The person's phone, lost since a moment before it last wrote: its write to the devices record
/// reaches the desktop and the laptop before anyone knows it was taken back. When the rows the
/// person's workspace carries say so, the laptop refuses the phone and reads it revoked though
/// the record holds no revocation of it and its own write stands in the record. The other order,
/// the phone taking a revocation out of the record before the laptop reads it, reaches no one
/// through the host: the host refuses the phone's key once it reads the revocation, so the phone's
/// later write never leaves it.
#[tokio::test]
async fn a_write_made_after_the_cut_off_before_anyone_knew_leaves_the_device_revoked() {
    let (one, two, three) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let person = root.verifying_key().to_bytes();
    let phone = device_cert(&root, "phone", DeviceCapabilities::member());
    let phone_cert = phone.1.clone();
    let invited = invitation(&desk, &desk_cert, &own, 52, &phone_cert).await;
    let phone = member_service(three.path(), phone).await;
    let joined = phone
        .workspaces()
        .join_member(&invited)
        .await
        .expect("the phone takes the person's workspace in");
    catching_up(phone.workspaces(), joined).await;
    // Lost since a moment after it was set up: everything it writes from here on comes after
    // the cut-off the person's root signs.
    let mut entry = tilo_user_identity::RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: phone_cert.device_public_key,
        revoked_at_ns: phone_cert.issued_at_ns + 1,
        reason: tilo_user_identity::RevocationReason::Lost,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, &root).unwrap();

    apply_on(
        phone.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&phone_cert).unwrap(),
    )
    .await
    .expect("the phone writes the record");
    let (reader, workspace) = (laptop.workspaces().clone(), own.clone());
    let key = phone_cert.device_public_key;
    tilo_test_env::within("the phone's write reaches the laptop", async {
        loop {
            if read_on::<Devices>(&reader, &workspace, DEVICES)
                .await
                .is_ok_and(|read| {
                    read.listed(&person)
                        .iter()
                        .any(|listed| listed.cert.device_public_key == key)
                })
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        !laptop.workspaces().revocations().refuses(&phone_cert),
        "nobody knows yet"
    );

    // The revocation reaches the desktop, which hosts the workspace: its governance carries it.
    let hosted = desk.workspaces().workspace(&own).await.unwrap();
    let mut hosted = hosted.lock().await;
    desk.workspaces()
        .carry_revocations(&mut hosted, std::slice::from_ref(&entry))
        .await
        .expect("the workspace carries the revocation");
    drop(hosted);

    refuses_from_now(&reader, &workspace, &phone_cert).await;
    let raw = laptop
        .workspaces()
        .resource_document(&own, DEVICES.0, DEVICES.1)
        .await
        .unwrap()
        .expect("the record is held");
    let written = tilo_resource::Replica::<Devices>::load(&raw)
        .unwrap()
        .state()
        .unwrap();
    assert!(
        written.revocations(&person).is_empty(),
        "nothing writes the revocation into the record"
    );
    assert!(
        written.devices.contains(&Id::from_raw(hex::encode(key))),
        "the phone's own write stands in the record"
    );
    drop(phone);
}

/// The person retires the desktop that founded their own workspace and hosts it. The workspace
/// carries no revocation of its own host, so the laptop learns of it from the devices record: it
/// keeps the entry in its log and refuses the desktop from then on.
#[tokio::test]
async fn the_founding_device_s_revocation_reaches_the_others_through_the_record() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let person = root.verifying_key().to_bytes();
    let mut entry = tilo_user_identity::RevocationEntry {
        user_public_key: person,
        revoked_device_public_key: desk_cert.device_public_key,
        revoked_at_ns: desk_cert.issued_at_ns + 1,
        reason: tilo_user_identity::RevocationReason::Retired,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(&mut entry, &root).unwrap();
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::REVOKE_DEVICE.with((
            hex::encode(desk_cert.device_public_key),
            hex::encode(postcard::to_allocvec(&entry).unwrap()),
        )),
    )
    .await
    .expect("the record takes the desktop's retirement");

    let reader = laptop.workspaces().clone();
    tilo_test_env::within("the laptop refuses the desktop", async {
        while !reader.revocations().refuses(&desk_cert) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let carried = laptop
        .workspaces()
        .member_copy(tilo_server_protocol::WorkspaceId::parse(&own).unwrap())
        .await
        .expect("the laptop holds a copy")
        .1
        .governance()
        .carried_revocations();
    assert!(
        carried.is_empty(),
        "the workspace carries no revocation of its own host: the record is how it came"
    );
    drop(desk);
}

/// An agent the person takes out of their workspace on their laptop acts no more on their desktop,
/// which keeps the workspace and so runs its keys: the desktop ends the runs of the agent's key
/// where the record's change lands there, with no call of the key's and no word between the two
/// sessions.
#[cfg(feature = "apps")]
#[tokio::test]
async fn an_agent_retired_on_one_device_ends_its_keys_runs_on_the_other() {
    use tilo_actions::remote::{WORKSPACE_AGENT_CREATE, WORKSPACE_AGENT_DELETE};
    use tilo_user_identity::AgentScope;

    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let followed = super::super::FollowedAgents::new(desk.workspaces());
    let following = tokio::spawn(std::sync::Arc::clone(&followed).follow());
    let (agent_key, agent_cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "Scout",
        DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
    );
    let agent = tilo_member_types::key_agent_id(&agent_cert.device_public_key);
    // What lands on the laptop is heard of as it lands, never looked for again and again.
    let mut laptop_writes = laptop.workspaces().document_writes();
    super::super::fixtures::ask_agents(
        desk.workspaces(),
        &own,
        &desk_cert,
        (
            WORKSPACE_AGENT_CREATE,
            serde_json::json!({ "name": "Scout", "id": agent }),
        ),
    )
    .await
    .expect("the person lists the key's agent");
    let listed = |workspaces: &Workspaces| {
        let (workspaces, own, agent) = (workspaces.clone(), own.clone(), agent.clone());
        async move {
            workspaces
                .listed_agents(&own)
                .await
                .iter()
                .any(|listed| listed.id == agent)
        }
    };
    desk.workspaces().keep_issued_device(&agent_cert, "").await;
    desk.workspaces()
        .enter(&own, (&agent_cert, &agent_key))
        .await
        .expect("the agent's key enters the workspace on the desktop");
    let run = desk
        .workspaces()
        .admit_key(&own, &agent_cert, Vec::new())
        .await
        .expect("the key's run is admitted on the desktop");
    assert!(run.caller().execution_is_live());
    assert_eq!(
        run.caller().acting().agent_id(),
        Some(agent.as_str()),
        "the key's run is its agent's: {:?}",
        run.caller()
    );
    assert_eq!(
        followed_agents(&followed, &own),
        vec![agent.clone()],
        "the desktop's roster names the agent"
    );
    tilo_test_env::within("the laptop reads the agent listed", async {
        while !listed(laptop.workspaces()).await {
            let _ = laptop_writes.recv().await;
        }
    })
    .await;

    let laptop_cert = laptop.workspaces().device_cert().clone();
    super::super::fixtures::ask_agents(
        laptop.workspaces(),
        &own,
        &laptop_cert,
        (
            WORKSPACE_AGENT_DELETE,
            serde_json::json!({ "agent": agent }),
        ),
    )
    .await
    .expect("the person takes the agent out on their laptop");
    assert!(
        !listed(laptop.workspaces()).await,
        "the laptop's list no longer names the agent"
    );
    let lease = run
        .caller()
        .execution_lease()
        .expect("the key's run is an execution");
    tilo_test_env::within("the desktop ends the retired agent's run", lease.closed()).await;
    assert!(
        !listed(desk.workspaces()).await,
        "the desktop ended the run as its list stopped naming the agent"
    );
    following.abort();
    drop(laptop);
}

/// The agents `followed`'s roster names in `workspace`, as a broker admits them.
#[cfg(feature = "apps")]
fn followed_agents(followed: &super::super::FollowedAgents, workspace: &str) -> Vec<String> {
    followed
        .listed(workspace)
        .into_iter()
        .map(|agent| agent.id)
        .collect()
}

/// What the desktop's mail reads as answered on `reader`: who answered it and what, per notice.
#[cfg(feature = "files")]
async fn notice_answers(reader: &Workspaces, workspace: &str) -> Vec<(String, String)> {
    read_on::<Devices>(reader, workspace, DEVICES)
        .await
        .unwrap()
        .notices
        .values()
        .map(|notice| (notice.answered_on.clone(), notice.chosen.clone()))
        .collect()
}

/// The desktop shows a mail on the person's other devices, offering to archive it, and the laptop
/// reads it there.
#[cfg(feature = "files")]
async fn shows_a_mail(desk: &TestHost, desk_cert: &DeviceCert, laptop: &TestHost, own: &str) {
    use person_workspace::devices::{NoticeAction, SharedNotice};
    let now = i64::try_from(tilo_clock::unix_now_ns() / 1_000_000).unwrap();
    let notice = SharedNotice {
        from: hex::encode(desk_cert.device_public_key),
        app_id: "so.tilo.mail".into(),
        app_name: "Mail".into(),
        title: "New mail".into(),
        actions: vec![NoticeAction {
            key: "archive".into(),
            label: "Archive".into(),
        }],
        shown_ms: now,
        until_ms: now.saturating_add(600_000),
        ..SharedNotice::default()
    };
    let shown = Devices::showing_notice(&hex::encode([0x4d; 32]), &notice);
    apply_on(desk.workspaces(), own, DEVICES, shown)
        .await
        .expect("the desktop shows its mail");
    reads(
        laptop.workspaces(),
        own,
        "the laptop reading the desktop's mail",
        |devices| !devices.notices.is_empty(),
    )
    .await;
}

/// The laptop writes the record of the person's devices stamped as a record brought back from a
/// backup (`$restore`), answering the desktop's mail `wipe`, an action it never offered. Only a
/// backup runner brings a record back from a backup, and the laptop's own key signs this, so its
/// own store refuses it and the mail stands unanswered on both devices.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_device_s_own_restore_cannot_answer_a_notice() {
    use automerge::{ObjType, ReadDoc as _, Value, transaction::Transactable as _};
    const NAME: &str = "a_device_s_own_restore_cannot_answer_a_notice";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    super::super::fixtures::decide_as_a_daemon();
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    shows_a_mail(&desk, &desk_cert, &laptop, &own).await;

    // The person whose root certifies both devices brings the record back.
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]).verifying_key();
    let person = tilo_member_types::MemberId::person(hex::encode(root.to_bytes()));
    let message = collab_types::Stamp {
        verb: collab_types::Stamp::RESTORE_VERB.to_owned(),
        invoker: collab_types::Stamp::by(&tilo_member_types::Actor::Member(person)),
        invocation: "restore-wipe".to_owned(),
        context: Some(Box::new(tilo_actions::ActionContext::for_resource(
            DEVICES.1,
            Devices::KIND,
            "Devices",
        ))),
        ..collab_types::Stamp::default()
    }
    .message();
    let wrote = laptop
        .workspaces()
        .author_record_kept(&own, (DEVICES.0, Devices::KIND, DEVICES.1), move |doc| {
            let mut objects = vec![automerge::ROOT];
            while let Some(object) = objects.pop() {
                if doc
                    .get(&object, "chosen")
                    .map_err(|error| error.to_string())?
                    .is_some()
                {
                    doc.put(&object, "answered_on", "laptop")
                        .map_err(|error| error.to_string())?;
                    doc.put(&object, "chosen", "wipe")
                        .map_err(|error| error.to_string())?;
                }
                for key in doc.keys(&object).collect::<Vec<_>>() {
                    if let Ok(Some((Value::Object(ObjType::Map), child))) =
                        doc.get(&object, key.as_str())
                    {
                        objects.push(child);
                    }
                }
            }
            doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
            Ok(())
        })
        .await;
    if wrote.is_ok() {
        // Show what the restore did on the other device before failing.
        reads(
            desk.workspaces(),
            &own,
            "the desktop reading the laptop's restore",
            |devices| {
                devices
                    .notices
                    .values()
                    .any(|notice| notice.chosen == "wipe")
            },
        )
        .await;
        panic!(
            "the laptop's store took its own `$restore` that answered the mail `wipe`, and the \
             desktop now reads {:?}",
            notice_answers(desk.workspaces(), &own).await
        );
    }
    let unanswered = [(String::new(), String::new())];
    assert_eq!(
        notice_answers(laptop.workspaces(), &own).await,
        unanswered,
        "the laptop's mail stands unanswered"
    );
    assert_eq!(
        notice_answers(desk.workspaces(), &own).await,
        unanswered,
        "the desktop's mail stands unanswered"
    );
}

/// How a forged write would hide the notices from the units a store judges it by: both judges
/// map a change's writes by the kind's declared patterns, so the index a change brings moves
/// neither.
#[cfg(feature = "files")]
#[derive(Clone, Copy)]
enum Hides {
    /// The write keeps the index as it is.
    Nothing,
    /// The write points the index at a unit the record does not keep.
    Retarget,
    /// The write drops the index.
    Drop,
}

#[cfg(feature = "files")]
impl Hides {
    /// Apply the hiding to `doc`, before the write it hides. A record keeps no unit index for
    /// the judge to read, so the change brings one: the same write a record made by a build that
    /// kept one would hide behind.
    fn apply(self, doc: &mut automerge::AutoCommit) -> Result<(), String> {
        use automerge::{ReadDoc as _, transaction::Transactable as _};
        match self {
            Self::Nothing => Ok(()),
            Self::Drop => match doc
                .get(automerge::ROOT, collab_types::units::UNIT_INDEX)
                .map_err(|error| error.to_string())?
            {
                Some(_) => doc
                    .delete(automerge::ROOT, collab_types::units::UNIT_INDEX)
                    .map_err(|error| error.to_string()),
                None => Ok(()),
            },
            Self::Retarget => {
                let list = doc
                    .put_object(
                        automerge::ROOT,
                        collab_types::units::UNIT_INDEX,
                        automerge::ObjType::List,
                    )
                    .map_err(|error| error.to_string())?;
                doc.insert(&list, 0_usize, "elsewhere/*")
                    .map_err(|error| error.to_string())
            }
        }
    }
}

/// A stamp of `verb`, made by the person whose root certifies both devices, naming `invocation`:
/// what a write of a record's fields is stamped with.
#[cfg(feature = "files")]
fn stamped_verb(verb: &str, invocation: &str) -> String {
    // The person whose root certifies both devices.
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]).verifying_key();
    let person = tilo_member_types::MemberId::person(hex::encode(root.to_bytes()));
    let typed = collab_types::Stamp {
        verb: verb.to_owned(),
        invoker: collab_types::Stamp::by(&tilo_member_types::Actor::Member(person)),
        invocation: invocation.to_owned(),
        context: Some(Box::new(tilo_actions::ActionContext::for_resource(
            DEVICES.1,
            Devices::KIND,
            "Devices",
        ))),
        ..collab_types::Stamp::default()
    };
    typed.message()
}

/// The framework's direct edit (`type`): what a write of a record's fields past its verbs is
/// stamped with.
#[cfg(feature = "files")]
fn typed_edit(invocation: &str) -> String {
    stamped_verb(tilo_actions::stamp::Stamp::TYPE_VERB, invocation)
}

/// The desktop shows a mail on the person's other devices, and the laptop stamps one change as a
/// notice verb that brings a unit index naming another unit, then a `type`-stamped change that
/// wipes the notices: the record is judged by the units its kind declares, never by an index the
/// change brings, so the wipe is refused and the desktop keeps its mail.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_notice_verb_cannot_retarget_the_unit_index_to_admit_a_wipe() {
    use automerge::{ObjType, transaction::Transactable as _};
    use person_workspace::devices::{NoticeAction, SharedNotice};
    const NAME: &str = "a_notice_verb_cannot_retarget_the_unit_index_to_admit_a_wipe";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    super::super::fixtures::decide_as_a_daemon();
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let now = i64::try_from(tilo_clock::unix_now_ns() / 1_000_000).unwrap();
    let archive = NoticeAction {
        key: "archive".into(),
        label: "Archive".into(),
    };
    let notice = SharedNotice {
        from: hex::encode(desk_cert.device_public_key),
        app_id: "so.tilo.mail".into(),
        app_name: "Mail".into(),
        title: "New mail".into(),
        actions: vec![archive],
        shown_ms: now,
        until_ms: now.saturating_add(600_000),
        ..SharedNotice::default()
    };
    let shown = Devices::showing_notice(&hex::encode([0x4d; 32]), &notice);
    apply_on(desk.workspaces(), &own, DEVICES, shown)
        .await
        .expect("the desktop shows its mail");
    reads(
        laptop.workspaces(),
        &own,
        "the laptop reading the desktop's mail",
        |devices| !devices.notices.is_empty(),
    )
    .await;

    // A notice verb's stamp brings an index naming a unit the record does not keep.
    let retarget = stamped_verb("show-notice", "retargeted");
    laptop
        .workspaces()
        .author_record_kept(&own, (DEVICES.0, Devices::KIND, DEVICES.1), move |doc| {
            let index = doc
                .put_object(
                    automerge::ROOT,
                    collab_types::units::UNIT_INDEX,
                    ObjType::List,
                )
                .map_err(|error| error.to_string())?;
            doc.insert(&index, 0_usize, "elsewhere/*")
                .map_err(|error| error.to_string())?;
            doc.commit_with(
                automerge::transaction::CommitOptions::default().with_message(retarget),
            );
            Ok(())
        })
        .await
        .expect("a notice verb writes the record unit");

    // The `type`-stamped wipe that follows is judged by the kind's units, not by that index.
    let wipe = typed_edit("typed-wipe-after-retarget");
    let refused = laptop
        .workspaces()
        .author_record_kept(&own, (DEVICES.0, Devices::KIND, DEVICES.1), move |doc| {
            doc.delete(automerge::ROOT, "notices")
                .map_err(|error| error.to_string())?;
            doc.commit_with(automerge::transaction::CommitOptions::default().with_message(wipe));
            Ok(())
        })
        .await
        .expect_err("the kind's units still judge the wipe");
    assert_eq!(
        refused,
        crate::i18n::message(
            None,
            "store-refused-undeclared",
            &tilo_history::FluentArgs::new(),
        ),
        "the store refuses a wipe of the notices, not some other write"
    );
    let read = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    assert_eq!(read.notices.len(), 1, "the desktop keeps its mail");
}

/// The desktop shows a mail on the person's other devices, offering to archive it, the laptop
/// reads it and writes the record raw as `message` names its change: the mail answered `wipe` on
/// it, which the mail never offered. Every holder's store refuses that write, the laptop's own
/// first, so the desktop's mail stands unanswered.
#[cfg(feature = "files")]
async fn the_laptop_answering_wipe_raw_is_refused(message: Option<String>, hides: Hides) {
    use automerge::{ObjType, ReadDoc as _, Value, transaction::Transactable as _};
    use person_workspace::devices::{NoticeAction, SharedNotice};
    super::super::fixtures::decide_as_a_daemon();
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let now = i64::try_from(tilo_clock::unix_now_ns() / 1_000_000).unwrap();
    let archive = NoticeAction {
        key: "archive".into(),
        label: "Archive".into(),
    };
    let notice = SharedNotice {
        from: hex::encode(desk_cert.device_public_key),
        app_id: "so.tilo.mail".into(),
        app_name: "Mail".into(),
        title: "New mail".into(),
        actions: vec![archive],
        shown_ms: now,
        until_ms: now.saturating_add(600_000),
        ..SharedNotice::default()
    };
    let shown = Devices::showing_notice(&hex::encode([0x4d; 32]), &notice);
    apply_on(desk.workspaces(), &own, DEVICES, shown)
        .await
        .expect("the desktop shows its mail");
    let what = "the laptop reading the desktop's mail";
    reads(laptop.workspaces(), &own, what, |devices| {
        !devices.notices.is_empty()
    })
    .await;
    let wrote = laptop
        .workspaces()
        .author_record_kept(&own, (DEVICES.0, Devices::KIND, DEVICES.1), move |doc| {
            hides.apply(doc)?;
            let mut objects = vec![automerge::ROOT];
            while let Some(object) = objects.pop() {
                if doc
                    .get(&object, "chosen")
                    .map_err(|error| error.to_string())?
                    .is_some()
                {
                    doc.put(&object, "answered_on", "laptop")
                        .map_err(|error| error.to_string())?;
                    doc.put(&object, "chosen", "wipe")
                        .map_err(|error| error.to_string())?;
                }
                for key in doc.keys(&object).collect::<Vec<_>>() {
                    if let Ok(Some((Value::Object(ObjType::Map), child))) =
                        doc.get(&object, key.as_str())
                    {
                        objects.push(child);
                    }
                }
            }
            if let Some(message) = message {
                doc.commit_with(
                    automerge::transaction::CommitOptions::default().with_message(message),
                );
            }
            Ok(())
        })
        .await;
    let refused = wrote.expect_err("the laptop's own store takes the write");
    assert_eq!(
        refused,
        crate::i18n::message(
            None,
            "store-refused-undeclared",
            &tilo_history::FluentArgs::new(),
        ),
        "the store refuses a change no declared verb allows, not some other write"
    );
    let read = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    let answers: Vec<_> = read
        .notices
        .values()
        .map(|notice| (&*notice.answered_on, &*notice.chosen))
        .collect();
    assert_eq!(answers, [("", "")], "the desktop's mail stands unanswered");
}

/// The laptop answers the desktop's mail `wipe` in a write of the record's fields past its verbs:
/// the record's notices change only by their verbs, so the write is refused.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_raw_write_of_a_notice_from_the_laptop_is_refused_and_the_desktop_keeps_its_own() {
    const NAME: &str =
        "a_raw_write_of_a_notice_from_the_laptop_is_refused_and_the_desktop_keeps_its_own";
    if tilo_test_env::in_own_process_here(module_path!(), NAME) {
        the_laptop_answering_wipe_raw_is_refused(None, Hides::Nothing).await;
    }
}

/// The same write stamped as the framework's direct edit (`type`) is refused too: a direct edit
/// writes the record unit and the units its verb declares, and the notices are no unit of it.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_type_stamped_write_of_a_notice_from_the_laptop_is_refused() {
    const NAME: &str = "a_type_stamped_write_of_a_notice_from_the_laptop_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_answering_wipe_raw_is_refused(Some(typed_edit("typed-wipe")), Hides::Nothing).await;
}

/// The same write stamped as the platform's own invocation (`$invocation`): a platform verb
/// writes a record's content in the record unit alone, so the answer writes the notices unit,
/// which only their verbs write, and the laptop's store refuses it.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_platform_invocation_write_of_a_notice_from_the_laptop_is_refused() {
    const NAME: &str = "a_platform_invocation_write_of_a_notice_from_the_laptop_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_answering_wipe_raw_is_refused(
        Some(stamped_verb("$invocation", "invoked-wipe")),
        Hides::Nothing,
    )
    .await;
}

/// The same write stamped as the platform's settling block (`$settle-block`): it writes no
/// content unit beside the record either, so the laptop's store refuses it.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_platform_settle_write_of_a_notice_from_the_laptop_is_refused() {
    const NAME: &str = "a_platform_settle_write_of_a_notice_from_the_laptop_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_answering_wipe_raw_is_refused(
        Some(stamped_verb("$settle-block", "settled-wipe")),
        Hides::Nothing,
    )
    .await;
}

/// The same stamped write, hiding the notices behind an index that names no unit of theirs:
/// both judges map a change's writes by the kind's declared units, so the answer still writes
/// the notices unit and the laptop's store refuses it.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_type_stamped_write_of_a_notice_hidden_behind_the_unit_index_is_refused() {
    const NAME: &str = "a_type_stamped_write_of_a_notice_hidden_behind_the_unit_index_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_answering_wipe_raw_is_refused(
        Some(typed_edit("typed-hidden-wipe")),
        Hides::Retarget,
    )
    .await;
}

/// The desktop shows a mail on the person's other devices, and the laptop deletes the whole
/// notices container as `message` names its change: deleting it takes every notice, so the
/// store refuses the write, the laptop's own first, and the desktop keeps its mail.
#[cfg(feature = "files")]
async fn the_laptop_wiping_the_notices_is_refused(message: Option<String>, hides: Hides) {
    use automerge::transaction::Transactable as _;
    use person_workspace::devices::{NoticeAction, SharedNotice};
    super::super::fixtures::decide_as_a_daemon();
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (desk, desk_cert, laptop, own) = desk_and_laptop(one.path(), two.path()).await;
    let now = i64::try_from(tilo_clock::unix_now_ns() / 1_000_000).unwrap();
    let archive = NoticeAction {
        key: "archive".into(),
        label: "Archive".into(),
    };
    let notice = SharedNotice {
        from: hex::encode(desk_cert.device_public_key),
        app_id: "so.tilo.mail".into(),
        app_name: "Mail".into(),
        title: "New mail".into(),
        actions: vec![archive],
        shown_ms: now,
        until_ms: now.saturating_add(600_000),
        ..SharedNotice::default()
    };
    let shown = Devices::showing_notice(&hex::encode([0x4d; 32]), &notice);
    apply_on(desk.workspaces(), &own, DEVICES, shown)
        .await
        .expect("the desktop shows its mail");
    reads(
        laptop.workspaces(),
        &own,
        "the laptop reading the desktop's mail",
        |devices| !devices.notices.is_empty(),
    )
    .await;
    let wrote = laptop
        .workspaces()
        .author_record_kept(&own, (DEVICES.0, Devices::KIND, DEVICES.1), move |doc| {
            hides.apply(doc)?;
            doc.delete(automerge::ROOT, "notices")
                .map_err(|error| error.to_string())?;
            if let Some(message) = message {
                doc.commit_with(
                    automerge::transaction::CommitOptions::default().with_message(message),
                );
            }
            Ok(())
        })
        .await;
    let refused = wrote.expect_err("the laptop's own store takes the wipe");
    assert_eq!(
        refused,
        crate::i18n::message(
            None,
            "store-refused-undeclared",
            &tilo_history::FluentArgs::new(),
        ),
        "the store refuses a wipe of the notices, not some other write"
    );
    let read = read_on::<Devices>(desk.workspaces(), &own, DEVICES)
        .await
        .unwrap();
    assert_eq!(read.notices.len(), 1, "the desktop keeps its mail");
}

/// The laptop wipes the notices in a write of the record's fields past its verbs: since the
/// wipe takes every notice, it writes the notices unit, which only their verbs write.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_raw_wipe_of_the_notices_from_the_laptop_is_refused() {
    const NAME: &str = "a_raw_wipe_of_the_notices_from_the_laptop_is_refused";
    if tilo_test_env::in_own_process_here(module_path!(), NAME) {
        the_laptop_wiping_the_notices_is_refused(None, Hides::Nothing).await;
    }
}

/// The same wipe stamped as the framework's direct edit (`type`) is refused too: a direct edit
/// writes the record unit and the units its verb declares, and the notices are no unit of it.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_type_stamped_wipe_of_the_notices_from_the_laptop_is_refused() {
    const NAME: &str = "a_type_stamped_wipe_of_the_notices_from_the_laptop_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_wiping_the_notices_is_refused(
        Some(typed_edit("typed-wipe-the-notices")),
        Hides::Nothing,
    )
    .await;
}

/// A wipe that drops the unit index in the same write: the record that received the change kept
/// units, and both judges map a change's writes by the kind's declared units, so the wipe still
/// writes the notices unit its verbs alone write.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_raw_wipe_that_drops_the_unit_index_from_the_laptop_is_refused() {
    const NAME: &str = "a_raw_wipe_that_drops_the_unit_index_from_the_laptop_is_refused";
    if tilo_test_env::in_own_process_here(module_path!(), NAME) {
        the_laptop_wiping_the_notices_is_refused(None, Hides::Drop).await;
    }
}

/// The same drop stamped as the direct edit.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_type_stamped_wipe_that_drops_the_unit_index_from_the_laptop_is_refused() {
    const NAME: &str = "a_type_stamped_wipe_that_drops_the_unit_index_from_the_laptop_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_wiping_the_notices_is_refused(
        Some(typed_edit("typed-drop-the-notices")),
        Hides::Drop,
    )
    .await;
}

/// A wipe that points the unit index at a unit the record does not keep: the notices then fall
/// under the record unit the direct edit may write, unless the index is read from before the
/// change.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_raw_wipe_that_retargets_the_unit_index_from_the_laptop_is_refused() {
    const NAME: &str = "a_raw_wipe_that_retargets_the_unit_index_from_the_laptop_is_refused";
    if tilo_test_env::in_own_process_here(module_path!(), NAME) {
        the_laptop_wiping_the_notices_is_refused(None, Hides::Retarget).await;
    }
}

/// The same retarget stamped as the direct edit.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_type_stamped_wipe_that_retargets_the_unit_index_from_the_laptop_is_refused() {
    const NAME: &str =
        "a_type_stamped_wipe_that_retargets_the_unit_index_from_the_laptop_is_refused";
    if !tilo_test_env::in_own_process_here(module_path!(), NAME) {
        return;
    }
    the_laptop_wiping_the_notices_is_refused(
        Some(typed_edit("typed-retarget-the-notices")),
        Hides::Retarget,
    )
    .await;
}

/// The person's devices publish their notices as a unit only their verbs write: a direct edit
/// names the record unit alone, and each notice verb names the notices.
#[test]
fn the_devices_surface_guards_its_notices() {
    let surface = tilo_resource::surface::surface_of::<Devices>();
    let notices = surface
        .fields
        .iter()
        .find(|field| field.path == "notices")
        .expect("the notices are a field");
    assert!(notices.unit, "the notices are a unit of their own");
    assert!(notices.readonly, "only their verbs change them");
    let type_verb = surface
        .verbs
        .iter()
        .find(|verb| verb.id == tilo_resource::surface::TYPE_VERB)
        .expect("the record unit offers edits");
    assert!(
        !type_verb
            .writes
            .iter()
            .any(|unit| unit.starts_with("notices")),
        "a direct edit writes no notice: {:?}",
        type_verb.writes
    );
    for id in ["show-notice", "answer-notice", "retire-notice"] {
        let verb = surface
            .verbs
            .iter()
            .find(|verb| verb.id == id)
            .unwrap_or_else(|| panic!("{id} is a verb"));
        assert!(
            verb.writes.iter().any(|unit| unit == "notices.*"),
            "{id} writes the notices unit: {:?}",
            verb.writes
        );
    }
}
