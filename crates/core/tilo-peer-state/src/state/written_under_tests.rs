//! The governance a write is judged by: what a merge of the workspace's own changes says.
use super::*;
use automerge::{AutoCommit, ROOT, transaction::Transactable as _};

/// A workspace document with `elsewhere`'s change merged beside a device's check of a
/// checkpoint: the state two devices' changes make when they meet, and the heads the write to be
/// judged names.
fn merged_beside_a_check(elsewhere: &str) -> (CachedDocument, BTreeSet<[u8; 4]>) {
    let mut base = AutoCommit::new();
    base.put(ROOT, "workspace", "governance").unwrap();
    base.commit();
    let named: BTreeSet<[u8; 4]> = base
        .get_heads()
        .iter()
        .map(|head| collab_types::governance_head(&head.0))
        .collect();
    let mut checks = base.fork();
    checks
        .put(ROOT, crate::CHECKPOINT_CHECKS_KEY, "a device's check")
        .unwrap();
    checks.commit();
    let mut other = base.fork();
    other.put(ROOT, elsewhere, "a change of its own").unwrap();
    other.commit();
    tilo_automerge::ApplyIncoming::merge_incoming(&mut base, &mut checks).unwrap();
    tilo_automerge::ApplyIncoming::merge_incoming(&mut base, &mut other).unwrap();
    (CachedDocument::from(base), named)
}

/// A removal's cut merged beside a device's check is no coverage: the write is judged under the
/// governance the merge makes, as the removal intends, never let go as one only a check changed.
#[test]
fn a_removal_merged_beside_a_check_is_no_coverage() {
    let (doc, named) = merged_beside_a_check(crate::standing::FIELD_V1);
    assert!(
        !only_coverage_since(&doc, &named),
        "a merged removal is judged, not passed over"
    );
}

/// A grant withdrawal merged beside a device's check is no coverage either.
#[test]
fn a_withdrawal_merged_beside_a_check_is_no_coverage() {
    let (doc, named) = merged_beside_a_check(collab_types::workspace_grant::WORKSPACE_GRANTS_KEY);
    assert!(
        !only_coverage_since(&doc, &named),
        "a merged withdrawal is judged, not passed over"
    );
}

/// Checks merged one beside the other, and nothing else, are coverage: no judgement of who may
/// write reads them, so a write naming the heads before them is judged as now — through the
/// merge, which names more than one head.
#[test]
fn checks_merged_beside_one_another_are_coverage() {
    let (doc, named) = merged_beside_a_check(crate::coverage::FIELD_V2);
    assert!(
        only_coverage_since(&doc, &named),
        "the walk reads a merge's heads as the state they reach"
    );
}
