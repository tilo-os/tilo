//! A device decides its own sealed write once, where it drafts it: the record it keeps opened
//! takes that write as drafted once the history holds it, so the next draft opens and decides
//! only the writes other devices made since. Every other write is opened and decided as before.
use super::*;
use crate::owner::{LocalWrite, draft_local_write};
use std::cell::Cell;

/// This fixture's own device: the workspace's host, whose replica it is.
fn device(f: &Fixture) -> [u8; 32] {
    f.owner.verifying_key().to_bytes()
}

/// `author`'s record with `key` set to `value`: the changes, unencoded, as an app hands them.
fn changed(author: &mut Author, key: &str, value: &str) -> Vec<u8> {
    let heads = author.0.get_heads();
    author.0.put(ROOT, key, value).unwrap();
    author.commit();
    author.0.save_after(&heads)
}

/// `changes` drafted by this device as its write of the record, sealed under `keys`, and signed.
fn drafted(f: &Fixture, keys: &ContentKeys, changes: &[u8]) -> SignedOp {
    drafted_of(f, keys, (RECORD, false), changes)
}

/// `changes` drafted by this device as its write of `record`, the whole record that founds it
/// when `founding`, sealed under `keys`, and signed.
fn drafted_of(
    f: &Fixture,
    keys: &ContentKeys,
    (record, founding): (&str, bool),
    changes: &[u8],
) -> SignedOp {
    let (mut envelopes, _) = draft_local_write(
        &f.replica,
        WORKSPACE,
        &device(f),
        LocalWrite {
            app: APP,
            document: record,
            readers: None,
            changes,
            founding,
            snapshot: founding,
            sealed: Some(keys),
            commit: None,
            running_version: false,
            now: f.now,
        },
    )
    .expect("the device drafts its write");
    let mut envelope = envelopes.pop().expect("one frame");
    assert!(envelopes.is_empty(), "the write goes as one frame");
    collab_types::sign_op(&mut envelope, &f.owner).unwrap();
    envelope
}

/// The record this device decides its next write over, as `key`'s value, and how many writes it
/// opened to get there.
fn decided_over(f: &Fixture, keys: &ContentKeys, key: &str) -> (Option<String>, usize) {
    decided_over_record(f, keys, RECORD, key)
}

/// [`decided_over`] for `record`.
fn decided_over_record(
    f: &Fixture,
    keys: &ContentKeys,
    record: &str,
    key: &str,
) -> (Option<String>, usize) {
    let opened = Cell::new(0_usize);
    let (value, _) = f.replica.over_decided_record(
        device(f),
        (APP, record),
        f.now,
        &mut |op| {
            opened.set(opened.get().saturating_add(1));
            open(keys, op)
        },
        |record| {
            let record = record.expect("the record opens");
            record
                .get(ROOT, key)
                .unwrap()
                .and_then(|(value, _)| value.into_scalar().ok())
                .and_then(|value| value.into_string().ok())
        },
    );
    (value, opened.get())
}

/// A record with a sealed history this device keeps opened.
fn opened_record() -> (Fixture, ContentKeys) {
    let mut f = fixture();
    let keys = f.keys();
    let first = Author::new(&f.replica).edit("first", "written");
    let owner = f.owner.clone();
    put(&mut f.replica, &owner, &keys, &first, f.now);
    assert_eq!(
        decided_over(&f, &keys, "first"),
        (Some("written".into()), 1)
    );
    (f, keys)
}

#[test]
fn a_devices_next_write_is_drafted_without_opening_its_last_one_again() {
    let (mut f, keys) = opened_record();
    let mut author = Author::new(&f.replica);
    for at in 0..3 {
        let value = format!("own {at}");
        let own = drafted(&f, &keys, &changed(&mut author, "own", &value));
        let owner = f.owner.clone();
        admit(&mut f.replica, &owner, message(own), f.now);
        assert_eq!(
            decided_over(&f, &keys, "own"),
            (Some(value), 0),
            "the device's own write is taken as it drafted it, never opened again"
        );
    }
    // What it keeps is the record a whole read of the history opens to.
    let (whole, _) = reading(&f.replica, &keys);
    let text = |key: &str| {
        whole
            .get(ROOT, key)
            .unwrap()
            .and_then(|(value, _)| value.into_scalar().ok())
            .and_then(|value| value.into_string().ok())
    };
    assert_eq!(text("own").as_deref(), Some("own 2"));
    assert_eq!(text("first").as_deref(), Some("written"));

    // A restart keeps nothing opened: the record is opened from its history, and reads the same.
    f.replica.decided = super::super::decided_records::DecidedRecords::default();
    assert_eq!(decided_over(&f, &keys, "own"), (Some("own 2".into()), 4));
    let own = drafted(&f, &keys, &changed(&mut author, "own", "after"));
    let owner = f.owner.clone();
    admit(&mut f.replica, &owner, message(own), f.now);
    assert_eq!(decided_over(&f, &keys, "own"), (Some("after".into()), 0));
}

#[test]
fn another_members_write_is_still_opened_and_decided() {
    let (mut f, keys) = opened_record();
    let mut author = Author::new(&f.replica);
    let own = drafted(&f, &keys, &changed(&mut author, "own", "drafted"));
    let owner = f.owner.clone();
    admit(&mut f.replica, &owner, message(own), f.now);

    // The device's second device writes a change for a caller who never signed it, then the
    // editor writes on: the first is opened and refused, the second opened and taken.
    let caller = f
        .replica
        .owner_certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == device(&f))
        .unwrap();
    let mut second = Author::by(&f.replica, &f.other);
    let plaintext = super::kept_open::caller_change(
        &mut second,
        &f.replica,
        (&caller, &f.other),
        f.now,
        ("forged", None),
        false,
    )
    .encode()
    .unwrap();
    let other = f.other.clone();
    let unsigned_call = write(&f.replica, &other, &keys, &plaintext, f.now);
    admit(&mut f.replica, &other, unsigned_call, f.now);
    let editor = f.editor.clone();
    let edit = Author::by(&f.replica, &editor).edit("editor", "kept");
    put(&mut f.replica, &editor, &keys, &edit, f.now);

    let (value, opened) = decided_over(&f, &keys, "value");
    assert_eq!(opened, 2, "both writes of other devices are opened");
    assert_eq!(
        value.as_deref(),
        Some("base"),
        "the forged change is decided and left out"
    );
    assert_eq!(decided_over(&f, &keys, "editor").0.as_deref(), Some("kept"));
    assert_eq!(decided_over(&f, &keys, "own").0.as_deref(), Some("drafted"));
}

#[test]
fn a_write_that_lands_after_another_devices_is_opened_and_decided() {
    let (mut f, keys) = opened_record();
    let mut author = Author::new(&f.replica);
    // Drafted over the record as it stands, but another device's write lands first: the draft
    // was decided over a record the history no longer builds, so it is opened and decided again.
    let own = drafted(&f, &keys, &changed(&mut author, "own", "drafted"));
    let editor = f.editor.clone();
    let edit = Author::by(&f.replica, &editor).edit("editor", "kept");
    put(&mut f.replica, &editor, &keys, &edit, f.now);
    let owner = f.owner.clone();
    admit(&mut f.replica, &owner, message(own), f.now);
    assert_eq!(
        decided_over(&f, &keys, "own"),
        (Some("drafted".into()), 2),
        "the editor's write and the device's own after it are both opened"
    );
}

#[test]
fn a_record_the_device_founded_is_not_opened_again_for_its_next_write() {
    let mut f = fixture();
    let keys = f.keys();
    let record = "tab:founded";
    let mut author = Author::of(&f.replica, AutoCommit::new());
    author.0.put(ROOT, "founded", "here").unwrap();
    author.commit();
    let founding = drafted_of(&f, &keys, (record, true), &author.0.save());
    let owner = f.owner.clone();
    let message = |op: SignedOp| NeighbourMsg::AppDocument {
        peer: peer_handle(op.author.as_bytes()),
        app_id: APP.into(),
        cluster_id: WORKSPACE.into(),
        document_id: record.into(),
        envelope: Box::new(op),
        readers: None,
    };
    admit(&mut f.replica, &owner, message(founding), f.now);
    assert_eq!(
        decided_over_record(&f, &keys, record, "founded"),
        (Some("here".into()), 0),
        "the write that founded the record is taken as drafted"
    );
    let next = drafted_of(
        &f,
        &keys,
        (record, false),
        &changed(&mut author, "next", "too"),
    );
    admit(&mut f.replica, &owner, message(next), f.now);
    assert_eq!(
        decided_over_record(&f, &keys, record, "next"),
        (Some("too".into()), 0)
    );
    // Opened from its history, the record reads the same.
    f.replica.decided = super::super::decided_records::DecidedRecords::default();
    assert_eq!(
        decided_over_record(&f, &keys, record, "founded"),
        (Some("here".into()), 2)
    );
}

#[test]
fn a_founding_other_than_the_one_kept_is_opened_and_decided() {
    let mut f = fixture();
    let keys = f.keys();
    let record = "tab:raced";
    let founding = |value: &str| {
        let mut author = Author::of(&f.replica, AutoCommit::new());
        author.0.put(ROOT, "by", value).unwrap();
        author.commit();
        drafted_of(&f, &keys, (record, true), &author.0.save())
    };
    // Two foundings drafted, the second kept: the first lands, and it is not the write kept.
    let landed = founding("first");
    let _kept = founding("second");
    let owner = f.owner.clone();
    let message = NeighbourMsg::AppDocument {
        peer: peer_handle(landed.author.as_bytes()),
        app_id: APP.into(),
        cluster_id: WORKSPACE.into(),
        document_id: record.into(),
        envelope: Box::new(landed),
        readers: None,
    };
    admit(&mut f.replica, &owner, message, f.now);
    assert_eq!(
        decided_over_record(&f, &keys, record, "by"),
        (Some("first".into()), 1),
        "the founding that landed is opened and decided"
    );
}

#[test]
fn a_write_naming_the_version_the_workspace_runs_is_decided_where_it_is_drafted() {
    let (mut f, keys) = opened_record();
    // The workspace runs a version of the app this device signs no writes under.
    let running = [9_u8; 32];
    let owner = f.owner.clone();
    f.replica
        .write_versions_map_as_before(
            &crate::InstalledApp {
                release: crate::workspace_membership::AppRelease {
                    app: APP.into(),
                    version: "2.0.0".into(),
                    surface: hex::encode(running),
                    package: hex::encode([1_u8; 32]),
                    publisher: hex::encode([2_u8; 32]),
                    file: None,
                    dev: false,
                    pinned: false,
                    payload: crate::workspace_membership::AppPayload::Tapp,
                    pending: None,
                },
                installed_by: hex::encode(owner.verifying_key().to_bytes()),
                installed_at_ns: 1,
            },
            &owner,
            f.now,
        )
        .unwrap();
    assert_eq!(f.replica.signed_surface(APP), None);
    let mut author = Author::new(&f.replica);
    let changes = changed(&mut author, "own", "under the running version");
    let (mut envelopes, _) = draft_local_write(
        &f.replica,
        WORKSPACE,
        &device(&f),
        LocalWrite {
            app: APP,
            document: RECORD,
            readers: None,
            changes: &changes,
            founding: false,
            snapshot: false,
            sealed: Some(&keys),
            commit: None,
            running_version: true,
            now: f.now,
        },
    )
    .expect("the device drafts its write");
    let mut own = envelopes.pop().expect("one frame");
    assert_eq!(
        own.surface,
        Some(running),
        "the write names the running version"
    );
    collab_types::sign_op(&mut own, &owner).unwrap();
    admit(&mut f.replica, &owner, message(own), f.now);
    assert_eq!(
        decided_over(&f, &keys, "own"),
        (Some("under the running version".into()), 0),
        "decided under the version it names where it was drafted, it is never opened again"
    );
}
