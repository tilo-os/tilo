//! A view reads a workspace's record through the session's record API, plainly or held past the
//! revision it last read. The session keeps none of a workspace's records: both readings are the
//! device's daemon's, which keeps the record, and both name the one revision it names there.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a device lives until its session ends"
)]

use crate::common::people::{Device, Person, new_workspace};
use serde_json::{Value, json};
use tilo_actions::remote::MAX_REMOTE_WAIT_MS;
use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT};

/// A revision the desktop of a workspace nobody wrote yet was never at.
const NEVER: &str = "a revision this desktop was never at";

/// How many readings are tried before the desktop must stand still for one: each round it moves
/// takes a write, and a workspace writes its desktop a finite number of times.
const ROUNDS: u32 = 1_000;

/// The workspace's shared desktop (`DESKTOP_APP`, `DESKTOP_DOCUMENT`), as `device` reads it
/// through its session's record API, held until it moves past `after` for at most `wait_ms`.
fn read(device: &Device, workspace: &str, after: Option<&str>, wait_ms: Option<u32>) -> Value {
    device
        .read(workspace, (DESKTOP_APP, DESKTOP_DOCUMENT), after, wait_ms)
        .expect("the desktop reads through the session")
}

/// The same record as `device`'s daemon, which keeps it, reads it for a program of the person's:
/// held until it moves past `after` for at most `wait_ms`.
fn kept(device: &Device, workspace: &str, after: Option<&str>, wait_ms: Option<u32>) -> Value {
    device
        .read_at_daemon(workspace, (DESKTOP_APP, DESKTOP_DOCUMENT), after, wait_ms)
        .expect("a program of the person's reads the desktop at the daemon")
}

/// The revision a reading names.
fn revision(read: &Value) -> &str {
    read["revision"]
        .as_str()
        .unwrap_or_else(|| panic!("a reading names its revision: {read}"))
}

/// Whether a reading says the workspace holds no such record.
fn absent(read: &Value) -> bool {
    read["records"][0]["absent"] == json!(true)
}

/// The desktop as the daemon reads it, once the shell laid it out: it writes the layout just after
/// it shows the workspace, and a read at the daemon held at the absence is answered by that write.
/// A hold answered at its own deadline is placed again, so only the suite's hang bound calls the
/// layout missing, never a busy machine that wrote it late.
fn laid_out(device: &Device, workspace: &str) -> Value {
    let mut laid = kept(device, workspace, None, None);
    while absent(&laid) {
        let left = u32::try_from(tilo_test_env::hang_left().as_millis()).unwrap_or(u32::MAX);
        assert!(
            left > 0,
            "the shell never laid {workspace}'s desktop out: {laid}"
        );
        let after = revision(&laid).to_owned();
        laid = kept(
            device,
            workspace,
            Some(&after),
            Some(left.min(MAX_REMOTE_WAIT_MS)),
        );
    }
    laid
}

/// The reading `through` gives, read at the daemon, then through the session, then at the daemon
/// again: both daemon readings naming one revision means nothing was written in between, so the
/// session's reading is that of the daemon's, value and revision alike. A write that lands in
/// between is one the daemon names, so the round is taken again; the writes are finite.
fn at_rest(device: &Device, workspace: &str, through: impl Fn() -> Value) -> Value {
    for _ in 0..ROUNDS {
        let before = kept(device, workspace, None, None);
        let reading = through();
        if revision(&kept(device, workspace, None, None)) == revision(&before) {
            assert_eq!(
                reading, before,
                "a read through the session is the daemon's reading"
            );
            return reading;
        }
    }
    panic!("the record never stood still for one read");
}

/// A plain read of a workspace's record through the session is exactly what the daemon reads of
/// it, and so is a read held past a revision it never stood at: the one revision, and the value
/// at it.
#[test]
fn a_workspace_record_read_through_the_session_is_the_daemons() {
    let ada = Person::new("Ada");
    let mut laptop = ada.device("Ada's laptop");
    laptop.start();
    // The person's own workspace, the one a fresh device shows: its shell founds the shared
    // desktop and lays it out there.
    let workspace = tilo_action_policy::roles::person_workspace_id(&ada.public);
    laptop.wait_reading(&workspace);
    laptop.wait_showing(&workspace);
    laid_out(&laptop, &workspace);
    at_rest(&laptop, &workspace, || {
        read(&laptop, &workspace, None, None)
    });
    // Held past a revision the desktop never stood at, the read is answered at once with the
    // record as the daemon reads it now: its one revision and the value at it.
    at_rest(&laptop, &workspace, || {
        read(&laptop, &workspace, Some(NEVER), Some(MAX_REMOTE_WAIT_MS))
    });
}

/// The person's list of their workspaces, in the workspace that keeps what is theirs alone.
const LIST: (&str, &str) = ("so.tilo.identity", "identity.workspaces");

/// A read held through the session past the revision it last read is answered by the write that
/// moves the record, not by its wait running out: the person makes a workspace while their list
/// is held, and the hold answers with the list that names it. A hold its wait ended would answer
/// at the revision it was held at, so every answer is at a revision the list moved to.
#[test]
fn a_write_answers_a_read_held_through_the_session() {
    let ada = Person::new("Ada");
    let mut laptop = ada.device("Ada's laptop");
    laptop.start();
    let own = tilo_action_policy::roles::person_workspace_id(&ada.public);
    laptop.wait_reading(&own);
    laptop.wait_showing(&own);
    let listed = laptop
        .read(&own, LIST, None, None)
        .expect("the person's list reads through the session");
    let mut at = revision(&listed).to_owned();
    let mut held = laptop.read_held_apart(&own, LIST, &at, MAX_REMOTE_WAIT_MS);
    let asked = laptop.act(&new_workspace(), &json!({}));
    assert!(
        asked.get("err").is_none(),
        "{} makes a workspace: {asked}",
        laptop.label
    );
    loop {
        let answer = held
            .join()
            .expect("the held read answers")
            .expect("a held read of the person's list answers through the session");
        assert_ne!(
            revision(&answer),
            at,
            "a held read is answered by a write, not by its wait running out: {answer}"
        );
        if answer["records"][0]["value"] != listed["records"][0]["value"] {
            break;
        }
        at = revision(&answer).to_owned();
        held = laptop.read_held_apart(&own, LIST, &at, MAX_REMOTE_WAIT_MS);
    }
}
