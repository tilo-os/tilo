#![expect(
    clippy::arithmetic_side_effects,
    reason = "a test's arithmetic is its assertion"
)]

//! A thousand small workspace writes, committed on one device and admitted on another, each phase
//! timed as the median of a few rounds of a fresh pair, after a warm-up. One governance write is
//! timed too, as the other path a change takes. Built optimised, as a device runs:
//! `t test workspace-change-cost`.

use std::time::Instant;
use tilo_peer_state::HeldCopy;
use tilo_peer_state::fixture::{Founding, WORKSPACE, at, caught_up_as, device, origin};

/// The writes a round makes, each one a change of its own.
const WRITES: u32 = 1_000;
/// Rounds timed, each on a fresh pair.
const ROUNDS: usize = 5;

/// A copy's standing as the `n`th write says it: one field, so no two writes say the same.
fn held(n: u32) -> HeldCopy {
    HeldCopy {
        content_missing: n,
        ..HeldCopy::default()
    }
}

fn median(mut times: Vec<u128>) -> u128 {
    times.sort_unstable();
    times[times.len() / 2]
}

/// One device of the pair: its key and the certificate the roster holds it by.
type Device = (ed25519_dalek::SigningKey, tilo_user_identity::DeviceCert);

/// Commit `WRITES` changes on `a`'s device and admit them on `b`'s, then write one governance
/// change on `a`'s device: the three phases' µs. Both devices are fresh in a fresh founding, so
/// every round starts from the same history.
fn round(a: &Device, b: &Device) -> (u128, u128, u128) {
    let founding = Founding::by(a).with([&b.1]);
    let mut writer = founding.peer();
    let mut reader = caught_up_as(&mut writer, &founding, b);

    let before = reader.workspace_heads().unwrap();
    let began = Instant::now();
    for n in 0..WRITES {
        let changed = writer
            .workspace_mut()
            .report_copy(&a.1, &held(n + 1), at())
            .unwrap();
        assert!(changed, "every write changes the workspace");
    }
    let commit = began.elapsed().as_micros();

    let changes = writer.workspace_changes_since(&before);
    assert_eq!(
        changes.len(),
        usize::try_from(WRITES).unwrap(),
        "every write is one change"
    );
    let began = Instant::now();
    reader
        .receive_from(
            origin(&a.0),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes,
                workspace: WORKSPACE.to_owned(),
            },
            at(),
        )
        .unwrap();
    let admit = began.elapsed().as_micros();

    assert_eq!(
        reader.workspace_changes_since(&before).len(),
        usize::try_from(WRITES).unwrap(),
        "every write was admitted"
    );
    assert_eq!(
        reader.workspace_heads().unwrap(),
        writer.workspace_heads().unwrap(),
        "the two devices stand at one history"
    );

    // A governance write, which commits twice: once for the row it writes, once for the change
    // the membership operation joins.
    let began = Instant::now();
    let wrote = writer
        .governance_mut()
        .forget_device(b.1.device_public_key, &a.0, at())
        .unwrap();
    let membership = began.elapsed().as_micros();
    assert!(wrote, "one governance write changes the workspace");
    (commit, admit, membership)
}

#[test]
#[ignore = "measured in an optimised build, by the workspace-change-cost check"]
fn a_thousand_writes_commit_and_admit_as_fast_as_they_are_made() {
    let a = device(1, 2);
    let b = device(1, 3);

    // A round first, unmeasured: it warms the allocator and the shared fixtures.
    let _ = round(&a, &b);
    let mut commits = Vec::with_capacity(ROUNDS);
    let mut admissions = Vec::with_capacity(ROUNDS);
    let mut memberships = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let (commit, admit, membership) = round(&a, &b);
        commits.push(commit);
        admissions.push(admit);
        memberships.push(membership);
    }
    println!(
        "a thousand workspace writes: commit median {} µs | admit median {} µs",
        median(commits),
        median(admissions)
    );
    println!("a governance write: median {} µs", median(memberships));
}

#[test]
fn a_copy_report_survives_restart_without_changing_an_earlier_snapshot() {
    let a = device(1, 2);
    let b = device(1, 3);
    let founding = Founding::by(&a).with([&b.1]);
    let mut writer = founding.peer();
    let reader = caught_up_as(&mut writer, &founding, &b);
    assert_eq!(reader.workspace_heads(), writer.workspace_heads());

    let report = |peer: &mut tilo_peer_state::StatePeer, n| {
        peer.workspace_mut()
            .report_copy(&a.1, &held(n), at())
            .unwrap()
    };
    assert!(report(&mut writer, 1));
    let earlier = writer.clone();
    let bytes = earlier.durable().unwrap();
    for n in 2..=8 {
        assert!(report(&mut writer, n));
        let mut reopened = tilo_peer_state::fixture::restored(&writer, at()).unwrap();
        assert_eq!(reopened.workspace_heads(), writer.workspace_heads());
        assert!(!report(&mut reopened, n));
    }
    assert_eq!(earlier.durable().unwrap(), bytes);
    let mut reopened = tilo_peer_state::fixture::restored(&earlier, at()).unwrap();
    assert!(!report(&mut reopened, 1));
}
