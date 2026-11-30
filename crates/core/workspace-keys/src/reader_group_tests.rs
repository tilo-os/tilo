// A document only some members of a workspace read seals under the group of its reader set:
// the devices of its people hold the keys, no one else's, and a person or a device that leaves
// gets none of what is sealed after.

/// The people a device is one of, by seed: devices 1, 4 and 6 are Ada's, 2 Bob's, 3 Cleo's.
fn person_of(seed: u8) -> [u8; 32] {
    match seed {
        1 | 4 | 6 => [0xa0; 32],
        2 => [0xb0; 32],
        _ => [0xc0; 32],
    }
}

/// A policy whose workspace admits the devices `seeds` name, each one of its person's.
fn people_policy(seeds: impl IntoIterator<Item = u8> + Clone) -> Policy {
    let policy = Policy::readers(seeds.clone());
    for seed in seeds {
        policy
            .people
            .lock()
            .unwrap()
            .insert(public(seed), person_of(seed));
    }
    policy
}

/// Every device's protocol for `seconds` of simulated time.
fn pump_for(devices: &mut [&mut Device], now: &mut Instant, seconds: u64) {
    for _ in 0..seconds.saturating_mul(4) {
        *now = now.checked_add(Duration::from_millis(250)).unwrap();
        for device in devices.iter_mut() {
            device.service.pump(&device.endpoint, *now, 1_000);
        }
    }
}

/// What `device` may do with the group of `readers` in `workspace_id`, asking for it.
fn reader_access(
    device: &mut Device,
    workspace_id: WorkspaceId,
    readers: &str,
    now: Instant,
) -> KeyAccess {
    let group = device
        .service
        .reader_group(workspace_id, readers)
        .expect("a reader set");
    device.service.access(group, now)
}

/// The keys `device` holds of the group of `readers` in `workspace_id`.
fn reader_keys(
    device: &mut Device,
    workspace_id: WorkspaceId,
    readers: &str,
    now: Instant,
) -> ContentKeys {
    let KeyAccess::Ready(keys) = reader_access(device, workspace_id, readers, now) else {
        panic!("a reader's device holds the group's keys");
    };
    keys
}

/// The workspace no longer admits device `seed`, and its key holders follow.
fn leaves(policy: &Policy, seed: u8, devices: &mut [&mut Device], now: &mut Instant) {
    policy.allowed.lock().unwrap().remove(&public(seed));
    pump_for(devices, now, 5);
}

/// `founder` creates the workspace and `members` join its own group; answers the keys the last
/// of them holds.
fn members_join(
    founder: &mut Device,
    members: [&mut Device; 3],
    workspace_id: WorkspaceId,
    now: &mut Instant,
) -> ContentKeys {
    create(founder, workspace_id, *now);
    let [first, second, third] = members;
    for member in [&mut *first, &mut *second, &mut *third] {
        member.service.access(workspace_id, *now);
    }
    pump_for(&mut [founder, first, second, &mut *third], now, 20);
    let KeyAccess::Ready(keys) = third.service.access(workspace_id, *now) else {
        panic!("every member holds the workspace's keys");
    };
    keys
}

#[test]
fn every_member_reads_under_the_workspaces_own_group() {
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1]);
    let dir = tempfile::tempdir().unwrap();
    let workspace = Arc::new(Workspace::default());
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dir.path());
    assert_eq!(
        ada.service
            .reader_group(workspace_id, collab_types::EVERY_MEMBER),
        Some(workspace_id)
    );
    assert_eq!(ada.service.reader_group(workspace_id, "not a set"), None);
}

/// A set that stays on its device has no group: no key of it is made, kept, wrapped to another
/// device or asked for, and nothing a device keeps names it after a restart.
#[test]
fn a_set_that_stays_on_its_device_has_no_group_and_nothing_of_it_is_kept() {
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1]);
    let dir = tempfile::tempdir().unwrap();
    let workspace = Arc::new(Workspace::default());
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dir.path());
    let here = collab_types::Readers::Device([1; 32]).text();
    assert_eq!(ada.service.reader_group(workspace_id, &here), None);
    assert!(ada.service.reader_groups_of(workspace_id).is_empty());
}

#[test]
fn only_the_readers_devices_hold_their_groups_keys_and_one_that_leaves_reads_nothing_after() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 2, 3, 4]);
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut bob = device(&workspace, workspace_id, 1, 2, &policy, dirs[1].path());
    let mut cleo = device(&workspace, workspace_id, 2, 3, &policy, dirs[2].path());
    let mut phone = device(&workspace, workspace_id, 3, 4, &policy, dirs[3].path());
    // Every member reads the workspace's own group.
    let everyone = members_join(
        &mut ada,
        [&mut bob, &mut cleo, &mut phone],
        workspace_id,
        &mut now,
    );

    let readers = collab_types::Readers::people([person_of(1), person_of(2)])
        .unwrap()
        .text();
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    // Cleo is no reader: her device takes no part in the group.
    assert!(matches!(
        reader_access(&mut cleo, workspace_id, &readers, now),
        KeyAccess::Unavailable
    ));
    reader_access(&mut ada, workspace_id, &readers, now);
    reader_access(&mut bob, workspace_id, &readers, now);
    reader_access(&mut phone, workspace_id, &readers, now);
    pump_for(
        &mut [&mut ada, &mut bob, &mut cleo, &mut phone],
        &mut now,
        20,
    );
    // Every device of a reader holds the group's keys.
    let held = [&mut ada, &mut bob, &mut phone]
        .map(|reader| reader_keys(reader, workspace_id, &readers, now));
    assert!(!matches!(cleo.service.record_keys(group), Some(Ok(_))));
    assert!(matches!(
        reader_access(&mut cleo, workspace_id, &readers, now),
        KeyAccess::Unavailable
    ));

    // The readers' devices derive one key for a document; Cleo's keys open none of it.
    let id = workspace_id.to_string();
    let artifact = collab_types::content_artifact_id(&id, &readers, "plans/budget#0");
    let (metadata, payload) = held[0]
        .seal_content(artifact, ContentRetention::Delta, b"for the two of us")
        .unwrap();
    for keys in &held[1..] {
        let opened = keys.open_content(artifact, &metadata, &payload).unwrap();
        assert_eq!(opened.as_slice(), b"for the two of us");
    }
    assert!(
        everyone
            .open_content(artifact, &metadata, &payload)
            .is_err()
    );
    // The key is the document's: the same content under another document does not open.
    let other = collab_types::content_artifact_id(&id, &readers, "plans/budget#1");
    assert!(held[1].open_content(other, &metadata, &payload).is_err());

    // A revoked device leaves the group: what is sealed after, it cannot open.
    leaves(
        &policy,
        4,
        &mut [&mut ada, &mut bob, &mut cleo, &mut phone],
        &mut now,
    );
    assert!(matches!(
        reader_access(&mut phone, workspace_id, &readers, now),
        KeyAccess::Removed
    ));
    let after_revocation = reader_keys(&mut ada, workspace_id, &readers, now);
    assert!(after_revocation.epoch() > held[2].epoch());
    let (metadata, payload) = after_revocation
        .seal_content(artifact, ContentRetention::Delta, b"after the phone")
        .unwrap();
    assert!(held[2].open_content(artifact, &metadata, &payload).is_err());
    let bobs = reader_keys(&mut bob, workspace_id, &readers, now);
    assert_eq!(
        bobs.open_content(artifact, &metadata, &payload)
            .unwrap()
            .as_slice(),
        b"after the phone"
    );

    // Bob leaves the workspace: he leaves the group, and reads nothing sealed after.
    leaves(
        &policy,
        2,
        &mut [&mut ada, &mut bob, &mut cleo, &mut phone],
        &mut now,
    );
    assert!(matches!(
        reader_access(&mut bob, workspace_id, &readers, now),
        KeyAccess::Removed
    ));
    let after_removal = reader_keys(&mut ada, workspace_id, &readers, now);
    assert!(after_removal.epoch() > bobs.epoch());
    let (metadata, payload) = after_removal
        .seal_content(artifact, ContentRetention::Delta, b"Ada alone")
        .unwrap();
    assert!(bobs.open_content(artifact, &metadata, &payload).is_err());
    // The workspace's own group went on as it was, for the members it still has.
    assert!(matches!(
        cleo.service.access(workspace_id, now),
        KeyAccess::Ready(_)
    ));
}

/// A device revoked from a reader set's group reads on, and so asks for the group's keys again
/// as any reader's device that reads its records does: no key holder lets it back in, and nothing
/// it holds opens what is sealed after it left, while the set's other devices go on reading.
#[test]
fn a_device_that_left_asks_again_and_opens_nothing_sealed_after() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 2, 3, 4]);
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut bob = device(&workspace, workspace_id, 1, 2, &policy, dirs[1].path());
    let mut cleo = device(&workspace, workspace_id, 2, 3, &policy, dirs[2].path());
    let mut phone = device(&workspace, workspace_id, 3, 4, &policy, dirs[3].path());
    let readers = two_read(
        &mut [&mut ada, &mut phone],
        &mut bob,
        &mut cleo,
        workspace_id,
        &mut now,
    );
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    let held = reader_keys(&mut phone, workspace_id, &readers, now);

    leaves(
        &policy,
        4,
        &mut [&mut ada, &mut bob, &mut cleo, &mut phone],
        &mut now,
    );
    let after = reader_keys(&mut ada, workspace_id, &readers, now);
    assert!(after.epoch() > held.epoch());
    let id = workspace_id.to_string();
    let artifact = collab_types::content_artifact_id(&id, &readers, "plans/budget#0");
    let (metadata, payload) = after
        .seal_content(artifact, ContentRetention::Delta, b"after the phone")
        .unwrap();

    for _ in 0..3 {
        reader_access(&mut phone, workspace_id, &readers, now);
        pump_for(
            &mut [&mut ada, &mut bob, &mut cleo, &mut phone],
            &mut now,
            20,
        );
    }
    assert!(!matches!(
        reader_access(&mut phone, workspace_id, &readers, now),
        KeyAccess::Ready(_)
    ));
    assert!(
        !matches!(phone.service.record_keys(group), Some(Ok(keys))
            if keys.open_content(artifact, &metadata, &payload).is_ok()),
        "the phone opens nothing sealed after it left"
    );
    assert_eq!(
        reader_keys(&mut bob, workspace_id, &readers, now)
            .open_content(artifact, &metadata, &payload)
            .unwrap()
            .as_slice(),
        b"after the phone"
    );
}

/// Ada and Bob read a group of their own beside the workspace's, which Cleo reads too; Ada's
/// devices are `ada_devices`. Answers the group's readers.
fn two_read(
    ada_devices: &mut [&mut Device],
    bob: &mut Device,
    cleo: &mut Device,
    workspace_id: WorkspaceId,
    now: &mut Instant,
) -> String {
    let readers = collab_types::Readers::people([person_of(1), person_of(2)])
        .unwrap()
        .text();
    create(&mut *ada_devices[0], workspace_id, *now);
    for member in &mut ada_devices[1..] {
        member.service.access(workspace_id, *now);
    }
    bob.service.access(workspace_id, *now);
    cleo.service.access(workspace_id, *now);
    for reader in ada_devices.iter_mut() {
        reader_access(reader, workspace_id, &readers, *now);
    }
    reader_access(bob, workspace_id, &readers, *now);
    let mut all: Vec<&mut Device> = ada_devices.iter_mut().map(|device| &mut **device).collect();
    all.push(bob);
    all.push(cleo);
    pump_for(&mut all, now, 20);
    readers
}

#[test]
fn a_restarted_key_holder_removes_a_reader_without_being_asked_for_the_keys() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 2, 3]);
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut bob = device(&workspace, workspace_id, 1, 2, &policy, dirs[1].path());
    let mut cleo = device(&workspace, workspace_id, 2, 3, &policy, dirs[2].path());
    let readers = two_read(&mut [&mut ada], &mut bob, &mut cleo, workspace_id, &mut now);
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    let bobs = reader_keys(&mut bob, workspace_id, &readers, now);

    // Ada's laptop starts again; nothing on it asks for the group's keys.
    drop(ada);
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    leaves(&policy, 2, &mut [&mut ada, &mut bob, &mut cleo], &mut now);
    let Some(Ok(after)) = ada.service.history_keys(group) else {
        panic!("Ada's laptop holds the group's keys");
    };
    assert!(
        after.epoch() > bobs.epoch(),
        "Bob's removal rotated the keys"
    );
    assert!(matches!(
        reader_access(&mut bob, workspace_id, &readers, now),
        KeyAccess::Removed
    ));
}

#[test]
fn a_device_that_was_away_catches_up_on_its_reader_groups_from_another_of_its_persons() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 2, 3, 4]);
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut bob = device(&workspace, workspace_id, 1, 2, &policy, dirs[1].path());
    let mut cleo = device(&workspace, workspace_id, 2, 3, &policy, dirs[2].path());
    let mut phone = device(&workspace, workspace_id, 3, 4, &policy, dirs[3].path());
    let readers = two_read(
        &mut [&mut ada, &mut phone],
        &mut bob,
        &mut cleo,
        workspace_id,
        &mut now,
    );
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    let held = reader_keys(&mut phone, workspace_id, &readers, now).epoch();

    // Bob leaves while Ada's phone is away: it hears nothing of the commit.
    leaves(&policy, 2, &mut [&mut ada, &mut bob, &mut cleo], &mut now);
    drop(phone.endpoint.take_inbound());
    let current = reader_keys(&mut ada, workspace_id, &readers, now).epoch();
    assert!(current > held);

    // Back, the phone asks Ada's laptop for each of its groups from the epoch it holds.
    let asked = phone.service.reader_groups_of(workspace_id);
    assert_eq!(asked, [(group, held)]);
    let answered: Vec<InboundGovernance> = asked
        .into_iter()
        .flat_map(|(group, epoch)| ada.service.frames_for(group, &public(4), epoch, 1_000))
        .map(|frame| {
            InboundGovernance::from_message(NeighbourMsg::MlsGovernance {
                workspace: ada.service.carrier(group).to_string(),
                frame: Box::new(frame),
                delivery: 0,
            })
            .unwrap()
        })
        .collect();
    assert!(!answered.is_empty());
    phone
        .service
        .pump_inbound(answered, &phone.endpoint, now, 1_000);
    let Some(Ok(caught_up)) = phone.service.history_keys(group) else {
        panic!("the phone holds the group's keys");
    };
    assert_eq!(caught_up.epoch(), current);
    // Cleo is no reader: Ada's laptop answers her nothing of the group.
    assert!(
        ada.service
            .frames_for(group, &public(3), 0, 1_000)
            .is_empty()
    );
}

/// A group whose readers name a role follows who holds it in the workspace's governance, as a
/// group of people follows who is admitted: a member given the role joins it and opens what was
/// sealed before, one demoted or gone leaves it and opens nothing sealed after, and a device the
/// workspace does not admit gets none of it whatever role its person is written down with.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one walk of a role's holders through a grant, a demotion and a leave"
)]
fn a_group_naming_a_role_is_read_by_whoever_holds_it_and_only_inside_the_workspace() {
    use collab_types::readers::Role;
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    // Ada files a report; Cleo moderates; Bob is an editor; device 5 is a stranger's.
    let policy = people_policy([1, 2, 3]);
    let stranger = [0xd0; 32];
    policy.people.lock().unwrap().insert(public(5), stranger);
    {
        let mut roles = policy.roles.lock().unwrap();
        roles.insert(person_of(1), Role::Editor);
        roles.insert(person_of(2), Role::Editor);
        roles.insert(person_of(3), Role::Moderator);
        roles.insert(stranger, Role::Owner);
    }
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut bob = device(&workspace, workspace_id, 1, 2, &policy, dirs[1].path());
    let mut cleo = device(&workspace, workspace_id, 2, 3, &policy, dirs[2].path());
    let mut outside = device(&workspace, workspace_id, 3, 5, &policy, dirs[3].path());
    create(&mut ada, workspace_id, now);
    for member in [&mut bob, &mut cleo, &mut outside] {
        member.service.access(workspace_id, now);
    }
    pump_for(
        &mut [&mut ada, &mut bob, &mut cleo, &mut outside],
        &mut now,
        20,
    );

    let readers = collab_types::Readers::role(Role::Moderator, [person_of(1)]).text();
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    for device in [&mut ada, &mut bob, &mut cleo, &mut outside] {
        reader_access(device, workspace_id, &readers, now);
    }
    pump_for(
        &mut [&mut ada, &mut bob, &mut cleo, &mut outside],
        &mut now,
        20,
    );
    // The reporter and the moderator hold the keys; the editor and the stranger do not.
    let filed = reader_keys(&mut ada, workspace_id, &readers, now);
    let moderators = reader_keys(&mut cleo, workspace_id, &readers, now);
    assert!(matches!(
        reader_access(&mut bob, workspace_id, &readers, now),
        KeyAccess::Unavailable
    ));
    assert!(!matches!(outside.service.record_keys(group), Some(Ok(_))));
    let id = workspace_id.to_string();
    let artifact = collab_types::content_artifact_id(&id, &readers, "reports/spam#0");
    let (metadata, payload) = filed
        .seal_content(artifact, ContentRetention::Delta, b"spam in #design")
        .unwrap();
    assert_eq!(
        moderators
            .open_content(artifact, &metadata, &payload)
            .unwrap()
            .as_slice(),
        b"spam in #design"
    );

    // Bob is made a moderator: he joins the group and reads the report filed before.
    policy
        .roles
        .lock()
        .unwrap()
        .insert(person_of(2), Role::Moderator);
    reader_access(&mut bob, workspace_id, &readers, now);
    pump_for(
        &mut [&mut ada, &mut bob, &mut cleo, &mut outside],
        &mut now,
        20,
    );
    let bobs = reader_keys(&mut bob, workspace_id, &readers, now);
    assert!(metadata.epoch < bobs.epoch(), "sealed before Bob moderated");
    assert_eq!(
        bobs.open_content(artifact, &metadata, &payload)
            .unwrap()
            .as_slice(),
        b"spam in #design"
    );

    // Cleo is demoted: she leaves the group and opens nothing sealed after.
    policy
        .roles
        .lock()
        .unwrap()
        .insert(person_of(3), Role::Editor);
    pump_for(
        &mut [&mut ada, &mut bob, &mut cleo, &mut outside],
        &mut now,
        5,
    );
    assert!(matches!(
        reader_access(&mut cleo, workspace_id, &readers, now),
        KeyAccess::Removed
    ));
    let after_demotion = reader_keys(&mut ada, workspace_id, &readers, now);
    assert!(after_demotion.epoch() > moderators.epoch());
    let (metadata, payload) = after_demotion
        .seal_content(artifact, ContentRetention::Delta, b"after Cleo")
        .unwrap();
    assert!(
        moderators
            .open_content(artifact, &metadata, &payload)
            .is_err()
    );

    // Bob leaves the workspace, moderator still in name: he leaves the group too.
    leaves(
        &policy,
        2,
        &mut [&mut ada, &mut bob, &mut cleo, &mut outside],
        &mut now,
    );
    assert!(matches!(
        reader_access(&mut bob, workspace_id, &readers, now),
        KeyAccess::Removed
    ));
    let after_leave = reader_keys(&mut ada, workspace_id, &readers, now);
    assert!(after_leave.epoch() > after_demotion.epoch());
    let (metadata, payload) = after_leave
        .seal_content(artifact, ContentRetention::Delta, b"Ada alone")
        .unwrap();
    assert!(bobs.open_content(artifact, &metadata, &payload).is_err());
    // The stranger, an owner somewhere, was never let in.
    assert!(!matches!(outside.service.record_keys(group), Some(Ok(_))));
    assert!(
        ada.service
            .frames_for(group, &public(5), 0, 1_000)
            .is_empty()
    );
}

/// What a person keeps for themselves alone (the view of each of their windows, which says what
/// they were looking at) names them as its one reader: their other device holds the keys and
/// reads it, another member's device takes no part in the group and opens none of it.
#[test]
fn a_persons_own_reader_set_is_read_by_their_devices_alone() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 2, 3, 4]);
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut bob = device(&workspace, workspace_id, 1, 2, &policy, dirs[1].path());
    let mut cleo = device(&workspace, workspace_id, 2, 3, &policy, dirs[2].path());
    let mut phone = device(&workspace, workspace_id, 3, 4, &policy, dirs[3].path());
    let everyone = members_join(
        &mut ada,
        [&mut bob, &mut cleo, &mut phone],
        workspace_id,
        &mut now,
    );

    let readers = collab_types::Readers::people([person_of(1)])
        .unwrap()
        .text();
    reader_access(&mut ada, workspace_id, &readers, now);
    reader_access(&mut phone, workspace_id, &readers, now);
    assert!(matches!(
        reader_access(&mut bob, workspace_id, &readers, now),
        KeyAccess::Unavailable
    ));
    pump_for(
        &mut [&mut ada, &mut bob, &mut cleo, &mut phone],
        &mut now,
        20,
    );
    let laptop = reader_keys(&mut ada, workspace_id, &readers, now);
    let phones = reader_keys(&mut phone, workspace_id, &readers, now);

    let id = workspace_id.to_string();
    let artifact = collab_types::content_artifact_id(&id, &readers, "views/window#0");
    let (metadata, payload) = laptop
        .seal_content(artifact, ContentRetention::Delta, b"on the issue's page")
        .unwrap();
    assert_eq!(
        phones
            .open_content(artifact, &metadata, &payload)
            .unwrap()
            .as_slice(),
        b"on the issue's page",
        "the person's other device reads it"
    );
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    for other in [&mut bob, &mut cleo] {
        assert!(matches!(
            reader_access(other, workspace_id, &readers, now),
            KeyAccess::Unavailable
        ));
        assert!(!matches!(other.service.record_keys(group), Some(Ok(_))));
    }
    assert!(
        everyone
            .open_content(artifact, &metadata, &payload)
            .is_err(),
        "the workspace's own keys, which every member holds, open none of it"
    );
}

/// The devices of Ada that read a reader set of hers, by seed, the one whose device key sorts
/// lowest first.
fn adas_devices_lowest_first() -> [u8; 3] {
    let mut seeds = [1, 4, 6];
    seeds.sort_by_key(|seed| public(*seed));
    seeds
}

/// Who signed the genesis of `group` as `device` holds it.
fn genesis_signer(device: &Device, group: WorkspaceId) -> Option<collab_types::Ed25519PublicKey> {
    device.service.peers[&group]
        .peer
        .current_frames()
        .into_iter()
        .find(|frame| matches!(frame.action, collab_types::MlsGovernanceAction::Genesis))
        .map(|frame| frame.signed_by)
}

/// The lowest of a reader set's devices is off. Another of its devices needs the group's keys for
/// a write: it creates the group itself and writes at once, and every reader's device that comes
/// up later is let in and reads what it wrote.
#[test]
fn a_write_never_waits_on_the_lowest_reader_that_is_off() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 4, 6]);
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let [lowest_seed, writer_seed, later_seed] = adas_devices_lowest_first();
    let mut lowest = device(
        &workspace,
        workspace_id,
        0,
        lowest_seed,
        &policy,
        dirs[0].path(),
    );
    let mut writer = device(
        &workspace,
        workspace_id,
        1,
        writer_seed,
        &policy,
        dirs[1].path(),
    );
    let mut later = device(
        &workspace,
        workspace_id,
        2,
        later_seed,
        &policy,
        dirs[2].path(),
    );
    assert!(ready_epoch(&create(&mut lowest, workspace_id, now)).is_some());
    writer.service.access(workspace_id, now);
    later.service.access(workspace_id, now);
    pump_for(&mut [&mut lowest, &mut writer, &mut later], &mut now, 20);
    let readers = collab_types::Readers::people([person_of(1)])
        .unwrap()
        .text();
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();

    // The lowest device is off: only the writer runs, and its write has its keys at once.
    reader_access(&mut writer, workspace_id, &readers, now);
    pump_for(&mut [&mut writer], &mut now, 1);
    let keys = reader_keys(&mut writer, workspace_id, &readers, now);
    let artifact = collab_types::content_artifact_id(
        &workspace_id.to_string(),
        &readers,
        "settings/appearance#0",
    );
    let (metadata, payload) = keys
        .seal_content(
            artifact,
            ContentRetention::Delta,
            b"dark, while the laptop was off",
        )
        .unwrap();

    // The other devices come up, and come to the group as they read the write.
    reader_access(&mut lowest, workspace_id, &readers, now);
    reader_access(&mut later, workspace_id, &readers, now);
    pump_for(&mut [&mut lowest, &mut writer, &mut later], &mut now, 60);
    for reader in [&mut lowest, &mut writer, &mut later] {
        let keys = reader_keys(reader, workspace_id, &readers, now);
        assert_eq!(
            keys.open_content(artifact, &metadata, &payload)
                .unwrap()
                .as_slice(),
            b"dark, while the laptop was off",
            "every reader's device reads what was written while the lowest was off"
        );
        assert_eq!(
            genesis_signer(reader, group),
            Some(public(writer_seed)),
            "every device holds the group the writer created"
        );
    }
}

/// Two of a reader set's devices need its group at once and each creates one, and each writes
/// under its own before it hears of the other. Every device settles on the same genesis, and both
/// writes open on every reader's device, one that comes up only afterwards included.
#[test]
fn two_readers_that_create_a_group_at_once_settle_on_one_and_both_writes_open() {
    // Which genesis wins is down to its digest: enough workspaces that both sides win.
    for _ in 0..6 {
        two_readers_that_create_a_group_at_once_settle_on_one_once();
    }
}

fn two_readers_that_create_a_group_at_once_settle_on_one_once() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 4, 6]);
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut ada = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut phone = device(&workspace, workspace_id, 1, 4, &policy, dirs[1].path());
    let mut tablet = device(&workspace, workspace_id, 2, 6, &policy, dirs[2].path());
    assert!(ready_epoch(&create(&mut ada, workspace_id, now)).is_some());
    phone.service.access(workspace_id, now);
    tablet.service.access(workspace_id, now);
    pump_for(&mut [&mut ada, &mut phone, &mut tablet], &mut now, 20);
    let readers = collab_types::Readers::people([person_of(1)])
        .unwrap()
        .text();
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();
    let id = workspace_id.to_string();

    // Both create the group before either hears of the other's, and write under it.
    let mut writes = Vec::new();
    for (device, text) in [
        (&mut ada, b"from the laptop".as_slice()),
        (&mut phone, b"from the phone".as_slice()),
    ] {
        reader_access(device, workspace_id, &readers, now);
        device.service.found(group, now, 1_000);
        let keys = reader_keys(device, workspace_id, &readers, now);
        let artifact = collab_types::content_artifact_id(&id, &readers, "settings/#0");
        let (metadata, payload) = keys
            .seal_content(artifact, ContentRetention::Delta, text)
            .unwrap();
        writes.push((artifact, metadata, payload, text));
    }
    assert_ne!(
        genesis_signer(&ada, group),
        genesis_signer(&phone, group),
        "each created a group of its own"
    );

    pump_for(&mut [&mut ada, &mut phone], &mut now, 60);
    // The tablet was off for all of it, and comes to the group afterwards.
    reader_access(&mut tablet, workspace_id, &readers, now);
    pump_for(&mut [&mut ada, &mut phone, &mut tablet], &mut now, 60);
    let winner = genesis_signer(&ada, group);
    assert!(winner.is_some());
    let settled = reader_keys(&mut ada, workspace_id, &readers, now);
    for reader in [&mut ada, &mut phone, &mut tablet] {
        assert_eq!(
            genesis_signer(reader, group),
            winner,
            "every device keeps the same genesis"
        );
        let keys = reader_keys(reader, workspace_id, &readers, now);
        assert!(
            keys.same_write_key(&settled),
            "every device seals under one key"
        );
        for (artifact, metadata, payload, text) in &writes {
            assert_eq!(
                keys.open_content(*artifact, metadata, payload)
                    .unwrap()
                    .as_slice(),
                *text,
                "a write sealed under either genesis opens on every reader's device"
            );
        }
    }
}

/// Ada's phone comes to her workspace after her laptop founded her own reader set's group, and
/// hears that group's frames as it catches up, before anything on it asked about the group. They
/// are held rather than dropped: the group is seen, so when the phone needs its keys it founds
/// no second genesis, and takes the frames in once it takes part.
#[test]
fn frames_of_a_group_heard_before_it_was_asked_about_are_kept_and_no_second_genesis_is_made() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 4]);
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut laptop = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut phone = device(&workspace, workspace_id, 1, 4, &policy, dirs[1].path());
    assert!(ready_epoch(&create(&mut laptop, workspace_id, now)).is_some());
    phone.service.access(workspace_id, now);
    pump_for(&mut [&mut laptop, &mut phone], &mut now, 20);
    let readers = collab_types::Readers::people([person_of(1)])
        .unwrap()
        .text();
    let group = collab_types::reader_group(workspace_id, &readers).unwrap();

    // The laptop founds the group; the phone hears it without having asked about it.
    reader_access(&mut laptop, workspace_id, &readers, now);
    pump_for(&mut [&mut laptop, &mut phone], &mut now, 5);
    assert_eq!(genesis_signer(&laptop, group), Some(public(1)));
    assert!(
        phone.service.unnamed.contains_key(&group),
        "the frames the phone heard before it named the group are held"
    );

    // A read on the phone asks for the group as a write would: it founds nothing.
    reader_access(&mut phone, workspace_id, &readers, now);
    pump_for(&mut [&mut laptop, &mut phone], &mut now, 30);
    assert_eq!(
        genesis_signer(&phone, group),
        Some(public(1)),
        "the phone holds the laptop's genesis, not one of its own"
    );
    assert!(
        reader_keys(&mut phone, workspace_id, &readers, now).same_write_key(&reader_keys(
            &mut laptop,
            workspace_id,
            &readers,
            now
        )),
        "both seal under one key"
    );
    assert!(
        !phone.service.unnamed.contains_key(&group),
        "the held frames were taken in once the phone took part"
    );
}

/// A device that only joins a group founds none, however long no genesis reaches it: its key
/// holders are off. Once one of them comes up and founds the group, the device is let into that.
#[test]
fn a_device_that_joins_a_group_founds_none_and_is_let_into_the_founders() {
    let workspace = Arc::new(Workspace::default());
    let workspace_id = WorkspaceId::new();
    let policy = people_policy([1, 4]);
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let mut now = Instant::now();
    let mut laptop = device(&workspace, workspace_id, 0, 1, &policy, dirs[0].path());
    let mut phone = device(&workspace, workspace_id, 1, 4, &policy, dirs[1].path());
    assert!(ready_epoch(&create(&mut laptop, workspace_id, now)).is_some());
    phone.service.access(workspace_id, now);
    pump_for(&mut [&mut laptop, &mut phone], &mut now, 20);
    let readers = collab_types::Readers::people([person_of(1)])
        .unwrap()
        .text();
    let group = phone
        .service
        .reader_group(workspace_id, &readers)
        .expect("a reader set");

    // The laptop is off: the phone asks and waits, and a later ask that would found does not.
    assert!(matches!(phone.service.join(group, now), KeyAccess::Waiting));
    pump_for(&mut [&mut phone], &mut now, 60);
    assert!(matches!(
        reader_access(&mut phone, workspace_id, &readers, now),
        KeyAccess::Waiting
    ));
    pump_for(&mut [&mut phone], &mut now, 10);
    assert_eq!(
        genesis_signer(&phone, group),
        None,
        "the phone founded nothing"
    );

    // The laptop comes up and founds the group: the phone is let in.
    reader_access(&mut laptop, workspace_id, &readers, now);
    pump_for(&mut [&mut laptop, &mut phone], &mut now, 60);
    assert_eq!(genesis_signer(&phone, group), Some(public(1)));
    assert!(matches!(
        reader_access(&mut phone, workspace_id, &readers, now),
        KeyAccess::Ready(_)
    ));
}
