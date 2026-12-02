#![allow(
    clippy::unwrap_used,
    reason = "in a test these are the assertion, not a hazard"
)]

use crate::MemberId;
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ROOT};

use tilo_automerge::ApplyIncoming as _;

use super::{READ, UndoLog};

const WINDOW: super::InstanceId = 1;

/// Write and close one step of `author`'s.
fn step(doc: &mut AutoCommit, history: &mut UndoLog, author: &MemberId, word: usize) {
    let before = doc.get_heads();
    doc.put(ROOT, "word", word.to_string()).unwrap();
    doc.commit();
    let after = doc.get_heads();
    history.record_committed_span(
        doc,
        before,
        after,
        None,
        None,
        Some(author.clone()),
        Some(WINDOW),
    );
    assert!(history.next_undo_in(doc, author, WINDOW).is_some());
}

/// How many changes asking for the next undo reads after one more step,
/// once `steps` steps were taken and asked about.
fn read_for_next_step(steps: usize) -> usize {
    let author = MemberId::person("ada");
    let mut doc = AutoCommit::new();
    let mut history = UndoLog::new(&mut doc);
    for word in 0..steps {
        step(&mut doc, &mut history, &author, word);
    }
    READ.with(|read| read.set(0));
    step(&mut doc, &mut history, &author, steps);
    READ.with(std::cell::Cell::get)
}

#[test]
fn asking_for_the_next_undo_reads_what_came_since_not_the_session() {
    let short = read_for_next_step(20);
    let long = read_for_next_step(400);
    assert!(short > 0, "the step was read");
    assert_eq!(
        short, long,
        "the next undo reads the same however many steps came before"
    );
}

#[test]
fn a_change_no_step_closed_over_stays_out_of_every_step() {
    let author = MemberId::person("ada");
    let mut doc = AutoCommit::new();
    let mut history = UndoLog::new(&mut doc);
    step(&mut doc, &mut history, &author, 0);
    let closed = doc.get_heads();
    // Written and asked about before any step closes over it.
    doc.put(ROOT, "word", "open").unwrap();
    doc.commit();
    let next = history.next_undo_in(&doc, &author, WINDOW).unwrap();
    assert_eq!(next.after, closed, "the open change is nobody's step yet");
    // Closing a step over it makes it the next undo.
    let open = doc.get_heads();
    history.record_committed_span(
        &doc,
        closed,
        open.clone(),
        None,
        None,
        Some(author.clone()),
        Some(WINDOW),
    );
    let next = history.next_undo_in(&doc, &author, WINDOW).unwrap();
    assert_eq!(next.after, open);
}

/// A change is committed as `acting` made it, as an action's change is.
fn commit_as(doc: &mut AutoCommit, acting: &tilo_actions::Acting) {
    let message = tilo_actions::ActionContext {
        invoker: Some(tilo_actions::ActionInvoker::admitted(acting)),
        ..tilo_actions::ActionContext::default()
    }
    .entry_in(&*doc)
    .expect("the action's change has a message");
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
}

/// A step an agent made for the person is theirs to take back, and one made for someone else is
/// not: the person's undo walks past another person's agent's work as it walks past that person's.
#[test]
fn a_step_an_agent_made_for_the_person_is_theirs_to_take_back() {
    let person = MemberId::person("ada");
    let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from(vec![7_u8; 32]));
    doc.put(ROOT, "word", "theirs".to_owned()).unwrap();
    commit_as(
        &mut doc,
        &tilo_actions::Acting::agent("scout", "ada")
            .acting_for(tilo_actions::Acting::person("ada")),
    );
    let history = UndoLog::new(&mut doc);
    assert!(
        history.next_undo_as(&doc, Some(&person)).is_some(),
        "the agent worked for them, so its step is theirs"
    );
    assert!(
        history
            .next_undo_as(&doc, Some(&MemberId::person("bo")))
            .is_none(),
        "and it is no one else's"
    );
}

/// Whether `doc` holds the root key `key`.
fn holds(doc: &AutoCommit, key: &str) -> bool {
    use automerge::ReadDoc as _;
    doc.get(ROOT, key).unwrap().is_some()
}

/// Whose step a change is, is what its stamp names: another member writing under the person's
/// handle, or under this device's own writer, writes no step of theirs, so the person's undo
/// walks past it to their own and their redo brings that back, in a window's history and in one
/// that follows them across their devices. That one takes back her own change from another of her
/// devices, whatever writer it was written under there.
#[test]
fn a_change_forged_under_the_persons_actor_is_not_theirs_to_take_back() {
    let ada = MemberId::person("ada");
    let device = automerge::ActorId::from(vec![7_u8; 16]);
    let mut doc = AutoCommit::new().with_actor(device);
    doc.put(ROOT, "hers", true).unwrap();
    commit_as(&mut doc, &tilo_actions::Acting::person("ada"));
    let hers = doc.get_heads();
    let posing = [
        automerge::ActorId::from(crate::actors::device_actor(
            &ada.actor_bytes(),
            &automerge::ActorId::random(),
        )),
        automerge::ActorId::from([&[7_u8; 4][..], &[9_u8; 12]].concat()),
    ];
    for (at, actor) in posing.into_iter().enumerate() {
        let mut forged = doc.fork().with_actor(actor);
        forged.put(ROOT, format!("forged {at}"), true).unwrap();
        commit_as(&mut forged, &tilo_actions::Acting::person("bo"));
        doc.merge_incoming(&mut forged).unwrap();
    }
    // Her own change on another of her devices, under whatever writer it has there.
    let mut elsewhere = doc.fork().with_actor(automerge::ActorId::random());
    elsewhere.put(ROOT, "elsewhere", true).unwrap();
    commit_as(&mut elsewhere, &tilo_actions::Acting::person("ada"));
    let hers_elsewhere = elsewhere.get_heads();
    doc.merge_incoming(&mut elsewhere).unwrap();
    let forged_stay = |doc: &AutoCommit| holds(doc, "forged 0") && holds(doc, "forged 1");

    // The history that follows her across her devices.
    let mut across = doc.clone();
    let mut history = UndoLog::new(&mut across).on_any_device();
    let undone = history
        .undo_as(&mut across, Some(&ada), None, None)
        .expect("her change from her other device is hers to take back");
    assert_eq!(
        undone.after, hers_elsewhere,
        "her undo takes back her newest change"
    );
    assert!(!holds(&across, "elsewhere") && forged_stay(&across));
    let next = history.next_undo_as(&across, Some(&ada)).unwrap();
    assert_eq!(next.after, hers, "the forged changes are walked past");
    history
        .redo_as(&mut across, Some(&ada), None, None)
        .expect("what she took back she brings back");
    assert!(holds(&across, "elsewhere") && forged_stay(&across));

    // A window's history, which keeps to what was done on this device.
    let mut on_device = doc.clone();
    let mut history = UndoLog::new(&mut on_device);
    let next = history.next_undo_in(&on_device, &ada, WINDOW).unwrap();
    assert_eq!(
        next.after, hers,
        "the window takes back her change made here"
    );
    let undone = history
        .undo_in(&mut on_device, &ada, WINDOW, None, None)
        .unwrap();
    assert_eq!(undone.after, hers);
    assert!(!holds(&on_device, "hers") && forged_stay(&on_device));
    assert!(
        history.next_undo_in(&on_device, &ada, WINDOW).is_none(),
        "nothing forged under this device's writer is hers"
    );
    assert!(history.next_redo_in(&on_device, &ada, WINDOW).is_some());
    history
        .redo_in(&mut on_device, &ada, WINDOW, None, None)
        .unwrap();
    assert!(holds(&on_device, "hers") && forged_stay(&on_device));
}

/// A history that follows the person across their devices begins once and is kept: a step of
/// theirs from another device that reaches the document after it began is theirs, and the newest,
/// so their undo takes it back before their older step here. A change of the step still open here
/// is no step yet.
#[test]
fn a_step_from_another_device_after_the_history_began_is_theirs() {
    let ada = MemberId::person("ada");
    let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from(vec![7_u8; 16]));
    let mut history = UndoLog::new(&mut doc).on_any_device();
    let before = doc.get_heads();
    doc.put(ROOT, "here", true).unwrap();
    commit_as(&mut doc, &tilo_actions::Acting::person("ada"));
    let here = doc.get_heads();
    history.record_committed_span(
        &doc,
        before,
        here.clone(),
        None,
        None,
        Some(ada.clone()),
        None,
    );

    let mut elsewhere = doc.fork().with_actor(automerge::ActorId::random());
    elsewhere.put(ROOT, "elsewhere", true).unwrap();
    commit_as(&mut elsewhere, &tilo_actions::Acting::person("ada"));
    let there = elsewhere.get_heads();
    doc.merge_incoming(&mut elsewhere).unwrap();

    // Written here under the step still open, and not closed yet.
    doc.put(ROOT, "open", true).unwrap();
    let open = tilo_actions::ActionContext {
        invoker: Some(tilo_actions::ActionInvoker::person("ada")),
        gesture: tilo_actions::current_step(),
        ..tilo_actions::ActionContext::default()
    }
    .entry_in(&doc)
    .unwrap();
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(open));

    let undone = history.undo_as(&mut doc, Some(&ada), None, None).unwrap();
    assert_eq!(
        undone.after, there,
        "her newest step is the one from her other device"
    );
    assert!(!holds(&doc, "elsewhere") && holds(&doc, "here") && holds(&doc, "open"));
    let next = history.next_undo_as(&doc, Some(&ada)).unwrap();
    assert_eq!(next.after, here, "then her step here");
}

/// Who made a change of `doc`, as its stamp names them.
fn stamped_by(doc: &AutoCommit, hash: automerge::ChangeHash) -> Option<tilo_actions::Acting> {
    use automerge::ReadDoc as _;
    let change = doc.get_change_by_hash(&hash)?;
    tilo_actions::ActionContext::from_change_message(change.message()?)?
        .invoker
        .map(|invoker| invoker.acting)
}

/// A step an agent took for Ada is hers to take back, and taking it back is her act: the undo
/// names her, so she can bring the step back again.
#[test]
fn the_person_brings_back_the_agents_step_they_took_back() {
    let ada = MemberId::person("ada");
    let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from(vec![7_u8; 16]));
    doc.put(ROOT, "agent's", true).unwrap();
    commit_as(
        &mut doc,
        &tilo_actions::Acting::agent("scout", "ada")
            .acting_for(tilo_actions::Acting::person("ada")),
    );
    let mut history = UndoLog::new(&mut doc);
    history.undo_as(&mut doc, Some(&ada), None, None).unwrap();
    assert!(!holds(&doc, "agent's"));
    let undo = doc.get_heads();
    assert_eq!(
        stamped_by(&doc, undo[0]).and_then(|acting| acting.member_id().cloned()),
        Some(ada.clone()),
        "the undo is hers"
    );
    history
        .redo_as(&mut doc, Some(&ada), None, None)
        .expect("what she took back she brings back");
    assert!(holds(&doc, "agent's"));
}
