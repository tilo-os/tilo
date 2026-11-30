//! Reads of only the changes since a revision the reader holds.
use super::*;
use crate::owner::{History, Holding};
use automerge::ObjType;
use tilo_automerge::ApplyIncoming as _;

/// Commit `edit` to the shared chat document as the member, through the
/// owner's ordinary signed write.
fn commit(joined: &Enrolled, edit: impl FnOnce(&mut AutoCommit)) {
    let request = joined
        .owner
        .with_current(joined.workspace, |view| {
            let mut chat = AutoCommit::load(&view.peer().document(APP, "").unwrap()).unwrap();
            let before = chat.get_heads();
            edit(&mut chat);
            chat.commit_edit("fixture", "edit", &crate::owner::testing::member_person());
            let message = view.peer().clone().publication_mut().publish_incremental(
                APP,
                "",
                chat.save_after(&before),
                &crate::owner::testing::member_key(),
                joined.now,
            )?;
            let NeighbourMsg::AppDocument { envelope, .. } = message else {
                return Err("test edit was not a signed document write".into());
            };
            Ok(*envelope)
        })
        .unwrap();
    super::commit(&joined.owner, joined.workspace, request, joined.now).unwrap();
}

/// A whole read, as a test names its parts.
struct Whole {
    revision: [u8; 32],
    heads: Vec<[u8; 32]>,
    bytes: Vec<u8>,
}

fn full(joined: &Enrolled, reader: [u8; 32]) -> Whole {
    let Ok(DocumentRead::Whole {
        revision,
        heads,
        bytes,
        ..
    }) = joined.owner.with_current(joined.workspace, |view| {
        view.read_document(reader, APP, "", None, usize::MAX, joined.now)
    })
    else {
        panic!("a member reads the admitted document whole");
    };
    Whole {
        revision,
        heads,
        bytes,
    }
}

/// A read by a reader holding the revision of `heads`, as an earlier read handed them out.
fn changes(
    joined: &Enrolled,
    reader: [u8; 32],
    heads: &[[u8; 32]],
    maximum: usize,
) -> Result<DocumentRead, String> {
    let held: Vec<_> = heads.iter().copied().map(automerge::ChangeHash).collect();
    let holding = Holding {
        revision: Some(crate::committed_document_revision(&held)),
        heads,
    };
    joined.owner.with_current(joined.workspace, |view| {
        let history = History {
            open: &mut |_| Err("the record is not sealed".into()),
            kept: &mut crate::KeptDocument::default(),
        };
        view.read_document_with_history(reader, (APP, ""), holding, maximum, joined.now, history)
    })
}

fn topic(document: &AutoCommit) -> Option<String> {
    document
        .get(ROOT, "topic")
        .unwrap()
        .map(|(value, _)| value.to_string())
}

tilo_test_env::scenario! {
    fn a_changes_read_completes_a_held_revision_as_a_whole_read_would;

    phase the_changes_since_a_held_revision_complete_it_to_the_current_read;
    // The changes since a held revision, applied to that revision, are the
    // document a whole read hands out now, with its revision.
    {
        let joined = enrolled();
        let member = member().verifying_key().to_bytes();
        let held = full(&joined, member);
        commit(&joined, |chat| chat.put(ROOT, "topic", "edited").unwrap());
        let Ok(DocumentRead::Changes {
            revision,
            heads,
            bytes: changes_bytes,
        }) = changes(&joined, member, &held.heads, usize::MAX)
        else {
            panic!("the member is handed the changes since what it holds");
        };
        let current = full(&joined, member);
        assert_eq!(revision, current.revision);
        assert_eq!(heads, current.heads);
        let mut replica = AutoCommit::load(&held.bytes).unwrap();
        replica.load_incoming(&changes_bytes).unwrap();
        assert!(replica.get_missing_deps(&[]).is_empty());
        let mut heads = replica
            .get_heads()
            .iter()
            .map(|head| head.0)
            .collect::<Vec<_>>();
        heads.sort_unstable();
        assert_eq!(heads, current.heads);
        assert_eq!(topic(&replica), Some("\"edited\"".into()));
        assert!(
            changes_bytes.len() < current.bytes.len(),
            "{} change bytes for one edit, {} for the whole document",
            changes_bytes.len(),
            current.bytes.len()
        );
        assert!(matches!(
            changes(&joined, member, &current.heads, usize::MAX),
            Ok(DocumentRead::Unchanged(revision)) if revision == current.revision
        ));
    }

    phase a_changes_read_refuses_a_stranger_and_leaves_the_rest_to_a_whole_read;
    // The delta path decides nothing a whole read decides differently: a
    // stranger is refused, and a base the document does not hold, heads out of
    // order or changes over the limit are answered with a whole read.
    {
        let joined = enrolled();
        let member = member().verifying_key().to_bytes();
        let stranger = SigningKey::from_bytes(&[99; 32]).verifying_key().to_bytes();
        let held = full(&joined, member);
        commit(&joined, |chat| chat.put(ROOT, "topic", "one").unwrap());
        let between = full(&joined, member);
        commit(&joined, |chat| chat.put(ROOT, "topic", "two").unwrap());
        assert!(
            changes(&joined, stranger, &held.heads, usize::MAX).is_err(),
            "a device outside the workspace is refused, as by a whole read"
        );
        assert!(full_refused(&joined, stranger));
        assert!(matches!(
            changes(&joined, member, &[[7; 32]], usize::MAX),
            Ok(DocumentRead::Whole { .. })
        ));
        let mut unordered = between.heads.clone();
        unordered.extend(&held.heads);
        unordered.sort_unstable();
        unordered.reverse();
        if unordered.len() > 1 {
            assert!(matches!(
                changes(&joined, member, &unordered, usize::MAX),
                Ok(DocumentRead::Whole { .. })
            ));
        }
        assert!(
            changes(&joined, member, &held.heads, 1).is_err(),
            "changes over the limit are read whole, which the limit refuses too"
        );
        let Ok(DocumentRead::Changes { bytes: read, .. }) =
            changes(&joined, member, &between.heads, usize::MAX)
        else {
            panic!("an intermediate revision is completed too");
        };
        let mut replica = AutoCommit::load(&between.bytes).unwrap();
        replica.load_incoming(&read).unwrap();
        assert_eq!(topic(&replica), Some("\"two\"".into()));
    }

    phase a_changes_read_between_the_frames_of_one_checkpoint_is_pending;
    // A changes read between the frames of one checkpoint hands out nothing:
    // it says pending, as the whole read does.
    {
        let joined = enrolled();
        let member = member().verifying_key().to_bytes();
        let held = full(&joined, member);
        let owner_copy_key = SigningKey::from_bytes(&[61; 32]);
        let covered = edit_with(&joined.owner, joined.workspace, joined.now, "covered next");
        super::commit(&joined.owner, joined.workspace, covered, joined.now).unwrap();
        let mut remote = joined
            .owner
            .with_current(joined.workspace, |view| Ok(view.peer().clone()))
            .unwrap();
        let frames = remote
            .publication_mut()
            .bootstrap_messages(&owner_copy_key, joined.now)
            .unwrap();
        let mut pending = 0;
        for frame in frames {
            joined
                .owner
                .receive(
                    joined.workspace,
                    crate::fixture::origin(&owner_copy_key),
                    frame,
                    joined.now,
                )
                .unwrap();
            let whole = joined.owner.with_current(joined.workspace, |view| {
                view.read_document(member, APP, "", None, usize::MAX, joined.now)
            });
            if matches!(whole, Ok(DocumentRead::CheckpointPending)) {
                pending += 1;
                assert!(
                    matches!(
                        changes(&joined, member, &held.heads, usize::MAX),
                        Ok(DocumentRead::CheckpointPending)
                    ),
                    "a pending checkpoint is never answered with changes"
                );
            }
        }
        assert!(
            pending > 0,
            "the checkpoint's frames leave the workspace between cuts"
        );
    }

    phase a_remote_edit_of_a_large_document_costs_its_reader_the_edit;
    // What one remote edit of a large shared document costs a reader that
    // already holds it: before, a whole read (the owner captures the whole
    // document; the reader loads and merges all of it); now, the
    // changes since (the owner reads the edit's changes; the reader takes them
    // in). Budgeted: bytes per edit, and the speedup on both sides.
    {
        let joined = enrolled();
        let member = member().verifying_key().to_bytes();
        // One signed write carrying the document's whole history: an edit per
        // line, as typing leaves it.
        commit(&joined, |chat| {
            let body = chat.put_object(ROOT, "body", ObjType::Text).unwrap();
            let line_characters = LARGE_CHARACTERS / LARGE_EDITS;
            chat.commit_edit("fixture", "body", &crate::owner::testing::member_person());
            for edit in 0..LARGE_EDITS {
                let mut line = format!("{edit:04} {:x} ", edit.wrapping_mul(7919));
                while line.len() < line_characters.saturating_sub(1) {
                    let letter = line.len().wrapping_mul(31).wrapping_add(edit) % 26;
                    line.push(char::from(
                        b'a'.saturating_add(u8::try_from(letter).unwrap()),
                    ));
                }
                line.push('\n');
                let end = chat.length(&body);
                chat.splice_text(&body, end, 0, &line).unwrap();
                chat.commit_edit("fixture", "line", &crate::owner::testing::member_person());
            }
        });
        let held = full(&joined, member);
        commit(&joined, |chat| {
            let body = chat.get(ROOT, "body").unwrap().unwrap().1;
            chat.splice_text(&body, LARGE_CHARACTERS / 2, 0, "x")
                .unwrap();
        });
        let (whole_owner, whole) = fastest(3, || {
            joined
                .owner
                .with_current(joined.workspace, |view| {
                    view.read_document(member, APP, "", Some(held.revision), usize::MAX, joined.now)
                })
                .unwrap()
        });
        let DocumentRead::Whole {
            revision: whole_revision,
            heads: whole_heads,
            bytes: whole,
            ..
        } = whole
        else {
            panic!("a whole read hands out the edited document");
        };
        let (changes_owner, read) = fastest(3, || changes(&joined, member, &held.heads, usize::MAX));
        let Ok(DocumentRead::Changes {
            revision,
            bytes: changes_bytes,
            ..
        }) = read
        else {
            panic!("the reader is handed the edit's changes");
        };
        assert_eq!(revision, whole_revision);
        let base = AutoCommit::load(&held.bytes).unwrap();
        let mut replicas = std::iter::repeat_with(|| base.clone())
            .take(6)
            .collect::<Vec<_>>();
        let (whole_reader, ()) = fastest(3, || {
            let mut replica = replicas.pop().unwrap();
            let mut incoming = AutoCommit::load(&whole).unwrap();
            replica.merge_incoming(&mut incoming).unwrap();
        });
        let (changes_reader, mut replica) = fastest(3, || {
            let mut replica = replicas.pop().unwrap();
            replica.load_incoming(&changes_bytes).unwrap();
            replica
        });
        let mut heads = replica
            .get_heads()
            .iter()
            .map(|head| head.0)
            .collect::<Vec<_>>();
        heads.sort_unstable();
        assert_eq!(heads, whole_heads, "both reads end at the same document");
        eprintln!(
            "COMMITTED-READ-LARGE characters={LARGE_CHARACTERS} edits={LARGE_EDITS} whole_bytes={} changes_bytes={} owner_whole_us={} owner_changes_us={} reader_whole_us={} reader_changes_us={}",
            whole.len(),
            changes_bytes.len(),
            whole_owner.as_micros(),
            changes_owner.as_micros(),
            whole_reader.as_micros(),
            changes_reader.as_micros(),
        );
        assert!(
            changes_bytes.len() <= CHANGES_BYTES_BUDGET,
            "one edit handed {} change bytes (budget {CHANGES_BYTES_BUDGET}); the whole document is {}",
            changes_bytes.len(),
            whole.len()
        );
        assert!(
            changes_owner <= whole_owner * OWNER_CHANGES_OVER_WHOLE,
            "the owner read the changes in {changes_owner:?}, the whole document in {whole_owner:?}"
        );
        assert!(
            changes_reader * READER_SPEEDUP_BUDGET <= whole_reader,
            "the reader took the changes in in {changes_reader:?}, the whole document in {whole_reader:?}"
        );
    }

    phase many_changes_are_handed_out_in_a_turn_of_its_own_and_held_as_its_document;
    // A reader that opens its history a turn at a time (a page) is handed what changed in the
    // turn after the one that opened it, so the two never hold its thread together; and the
    // document those changes bring it to is held for the window that merges them next.
    {
        let joined = enrolled();
        let member = member().verifying_key().to_bytes();
        let held = full(&joined, member);
        commit(&joined, |chat| {
            let body = chat.put_object(ROOT, "body", ObjType::Text).unwrap();
            let mut seed = 0x9e37_79b9_u32;
            let text: String = std::iter::repeat_with(|| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                char::from(b'a' + u8::try_from(seed % 26).unwrap())
            })
            .take(LARGE_CHARACTERS)
            .collect();
            chat.splice_text(&body, 0, 0, &text).unwrap();
        });
        tilo_automerge::shared::clear();
        let (late, stopped) = crate::opening::in_turns(|| true, || {
            changes(&joined, member, &held.heads, usize::MAX)
        });
        assert!(
            matches!(late, Ok(DocumentRead::Arriving)) && stopped,
            "a turn already over hands out nothing"
        );
        let (read, stopped) = crate::opening::in_turns(|| false, || {
            changes(&joined, member, &held.heads, usize::MAX)
        });
        let Ok(DocumentRead::Changes {
            heads: read_heads,
            bytes: read,
            ..
        }) = read
        else {
            panic!("the next turn hands out the changes");
        };
        assert!(!stopped);
        let heads: Vec<_> = read_heads
            .iter()
            .copied()
            .map(automerge::ChangeHash)
            .collect();
        let mut copy = tilo_automerge::shared::held_at(&heads).unwrap_or_else(|| {
            panic!("changes of {} bytes are held as its document", read.len())
        });
        let mut replica = AutoCommit::load(&held.bytes).unwrap();
        replica.load_incoming(&read).unwrap();
        let body = |doc: &AutoCommit| {
            let body = doc.get(ROOT, "body").unwrap().unwrap().1;
            doc.text(&body).unwrap()
        };
        assert_eq!(body(&copy), body(&replica), "the copy reads as the changes applied");
        let mut copy_heads = copy.get_heads();
        let mut replica_heads = replica.get_heads();
        copy_heads.sort_unstable();
        replica_heads.sort_unstable();
        assert_eq!(copy_heads, replica_heads);
    }
}

fn full_refused(joined: &Enrolled, reader: [u8; 32]) -> bool {
    joined
        .owner
        .with_current(joined.workspace, |view| {
            view.read_document(reader, APP, "", None, usize::MAX, joined.now)
        })
        .is_err()
}

/// Characters in the large document, one text op each, written in
/// [`LARGE_EDITS`] changes of a line each, as a member's typing leaves
/// a document's history.
const LARGE_CHARACTERS: usize = 50_000;
const LARGE_EDITS: usize = 100;
/// One-edit change bytes a reader may be handed for a large document.
const CHANGES_BYTES_BUDGET: usize = 1024;
/// How many times the owner's changes read may cost the whole read it replaces, on the large
/// document. A whole read is the document saved, which costs the owner about as little as
/// finding the changes: what a changes read saves is the reader's loading the document whole.
const OWNER_CHANGES_OVER_WHOLE: u32 = 10;
/// How many times cheaper taking in the changes must be for the reader
/// than loading and merging the whole document.
const READER_SPEEDUP_BUDGET: u32 = 3;

fn fastest<T>(runs: usize, mut run: impl FnMut() -> T) -> (std::time::Duration, T) {
    let mut best = None;
    let mut last = None;
    for _ in 0..runs {
        let started = std::time::Instant::now();
        let value = run();
        let elapsed = started.elapsed();
        best = Some(best.map_or(elapsed, |best: std::time::Duration| best.min(elapsed)));
        last = Some(value);
    }
    (best.unwrap(), last.unwrap())
}
