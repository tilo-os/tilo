use super::{InvocationJournal, InvocationKey, InvocationOwner, InvocationUpdate, VERSION};

/// The terminal receipt a prepared effect carries: its workspace and bytes.
type Receipt = (String, Vec<u8>);

/// The original terminal is compared even after a crash between preparing and committing
/// the owner's receipt. Its digest is never the answer a retry or a restored call reads.
#[test]
fn only_status_survives_restart_for_an_effect_kept_on_this_device() {
    for end in ["success", "failure", "cancelled", "reconcile"] {
        effect_on_this_device(end);
    }
}

fn effect_on_this_device(end: &str) {
    const PRIVATE: &str = "sensitive-page-8ec7";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("journal");
    let mut journal = InvocationJournal::open(&root).unwrap();
    let invocation = tilo_actions::InvocationId::new();
    let actor = tilo_actions::Actor::from(tilo_actions::MemberId::person("reader"));
    let key = InvocationKey {
        workspace: uuid::Uuid::new_v4().to_string(),
        host: journal.host(),
        owner: InvocationOwner::Local {
            actor: actor.clone(),
        },
        invocation,
    };
    let context = tilo_actions::ActionContext::default();
    let intent = serde_json::json!({
        "device_only": true, "operation_kind": tilo_actions::OperationKind::Effect,
        "actor": actor, "context": context, "request": {
            "argument": PRIVATE, "receipt_context": {"signed": PRIVATE, "resource": {"label": PRIVATE}}
        }
    });
    let outcome = |text: &str| match end {
        "failure" => InvocationUpdate::Failed {
            invocation,
            error: tilo_actions::ActionFailure {
                code: text.to_owned(),
                message: text.to_owned(),
                details: Some(serde_json::json!({"url":text})),
                retryable: true,
            },
        },
        "cancelled" => InvocationUpdate::Cancelled {
            invocation,
            message: Some(text.to_owned()),
        },
        _ => InvocationUpdate::Succeeded {
            invocation,
            output: tilo_actions::ActionOutput {
                value: Some(serde_json::json!({"path":text})),
                resources: vec![text.to_owned()],
            },
        },
    };
    let update = outcome(PRIVATE);
    let expected = super::device_status(&update);
    let receipt = tilo_actions::receipt::WorkspaceEffectReceipt::redacted(
        invocation,
        &actor,
        context,
        tilo_actions::EffectReceiptStatus::from_terminal(&expected).unwrap(),
        100,
    );
    let receipt = (key.workspace.clone(), serde_json::to_vec(&receipt).unwrap());
    assert!(journal.admit(key.clone(), intent.clone(), 1).unwrap());
    let prepared = prepare(&mut journal, &key, update.clone(), &receipt).unwrap();
    let read = || std::fs::read_to_string(root.join("records.json")).unwrap();
    assert!(!read().contains(PRIVATE));
    drop(journal);
    let mut journal = InvocationJournal::open(&root).unwrap();
    assert!(!journal.admit(key.clone(), intent.clone(), 2).unwrap());
    assert!(prepare(&mut journal, &key, outcome("different"), &receipt).is_err());
    assert!(journal.update(&key, outcome("different"), false).is_err());
    assert_eq!(
        prepare(&mut journal, &key, update.clone(), &receipt).unwrap(),
        prepared
    );
    if end == "reconcile" {
        assert_eq!(
            journal.finish_effect(&key, &prepared).unwrap().update,
            expected
        );
    } else {
        journal.update(&key, update, false).unwrap();
    }
    drop(journal);
    let mut journal = InvocationJournal::open(&root).unwrap();
    let record = journal.lookup(&key).unwrap().unwrap();
    assert!(record.admitted_request_is(&intent["request"]));
    assert_eq!(record.update, expected);
    assert!(!record.update.asks_again());
    assert_eq!(record.prepared_effect.unwrap().update, expected);
    assert!(!journal.admit(key.clone(), intent.clone(), 3).unwrap());
    let mut changed = intent;
    changed["request"]["receipt_context"]["signed"] = "changed".into();
    assert!(journal.admit(key, changed, 4).is_err());
    assert!(!read().contains(PRIVATE));
    assert!(!read().contains("tilo.prepared:"));
}

/// Prepare `receipt`'s terminal on `journal`, waiting for the write here.
fn prepare(
    journal: &mut InvocationJournal,
    key: &InvocationKey,
    update: InvocationUpdate,
    receipt: &Receipt,
) -> Result<super::PreparedEffect, String> {
    journal.prepare_effect(key, update, &receipt.0, key.invocation.0, &receipt.1)
}

fn fixture(
    root: &std::path::Path,
) -> (InvocationJournal, InvocationKey, Receipt, InvocationUpdate) {
    let mut journal = InvocationJournal::open(root).unwrap();
    let key = InvocationKey {
        workspace: uuid::Uuid::new_v4().to_string(),
        host: journal.host(),
        owner: InvocationOwner::Local {
            actor: tilo_actions::Actor::from(tilo_actions::MemberId::person("person")),
        },
        invocation: tilo_actions::InvocationId::new(),
    };
    let context = tilo_actions::ActionContext::default();
    let intent = serde_json::json!({"operation_kind":tilo_actions::OperationKind::Effect,
        "context":context,"actor":{"member":{"person":"person"}}});
    assert!(journal.admit(key.clone(), intent, 1).unwrap());
    let update = InvocationUpdate::Succeeded {
        invocation: key.invocation,
        output: tilo_actions::ActionOutput::default(),
    };
    let mut receipt = tilo_actions::receipt::WorkspaceEffectReceipt::redacted(
        key.invocation,
        &tilo_actions::MemberId::person("person").into(),
        context,
        tilo_actions::EffectReceiptStatus::Succeeded,
        tilo_clock::unix_now_i64(),
    );
    receipt.completed_at = 100;
    let receipt = (key.workspace.clone(), serde_json::to_vec(&receipt).unwrap());
    (journal, key, receipt, update)
}

tilo_test_env::scenario! {
    fn a_prepared_effect_survives_restart_exactly_or_stays_uncertain;

    phase prepared_effect_restart_preserves_exact_bytes_without_dispatch;
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("journal");
        let (mut journal, key, receipt, update) = fixture(&root);
        let intent = journal.lookup(&key).unwrap().unwrap().intent;
        let prepared = prepare(&mut journal, &key, update.clone(), &receipt).unwrap();
        drop(journal);
        let mut journal = InvocationJournal::open(&root).unwrap();
        let record = journal.lookup(&key).unwrap().unwrap();
        assert!(record.uncertain);
        assert!(matches!(record.update, InvocationUpdate::Accepted { .. }));
        assert_eq!(record.prepared_effect.as_ref(), Some(&prepared));
        assert_eq!(
            prepared.receipt(),
            (receipt.0.as_str(), receipt.1.as_slice())
        );
        assert!(
            !journal.admit(key.clone(), intent, 2).unwrap(),
            "recovery never issues dispatch"
        );
        let terminal = journal.finish_effect(&key, &prepared).unwrap();
        assert_eq!(terminal.update, update);
        assert!(!terminal.uncertain);
        drop(journal);
        let journal = InvocationJournal::open(&root).unwrap();
        let record = journal.lookup(&key).unwrap().unwrap();
        assert_eq!(record.prepared_effect, Some(prepared));
        assert_eq!(record.update, update);
        assert!(!record.uncertain);
    }

    phase prepared_effect_conflict_and_failed_barriers_remain_uncertain;
    {
        for failure in [
            super::BarrierFailure::File,
            super::BarrierFailure::Directory,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("journal");
            let (mut journal, key, receipt, update) = fixture(&root);
            journal.fail_at = Some(failure);
            assert!(prepare(&mut journal, &key, update, &receipt).is_err());
            if failure == super::BarrierFailure::Directory {
                // The rename may have made it durable, so nothing is read until
                // recovery reads the store back.
                assert!(
                    journal.lookup(&key).is_err(),
                    "failed preparation poisons submission path"
                );
            } else {
                // The entry was withdrawn: the prepared effect is not there.
                assert!(!journal.failed());
                assert!(
                    journal
                        .lookup(&key)
                        .unwrap()
                        .unwrap()
                        .prepared_effect
                        .is_none(),
                    "a withdrawn preparation left no effect"
                );
            }
            drop(journal);
            let journal = InvocationJournal::open(&root).unwrap();
            assert!(journal.lookup(&key).unwrap().unwrap().uncertain);
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("journal");
        let (mut journal, key, receipt, update) = fixture(&root);
        let prepared = prepare(&mut journal, &key, update, &receipt).unwrap();
        let changed = InvocationUpdate::Cancelled {
            invocation: key.invocation,
            message: None,
        };
        assert!(prepare(&mut journal, &key, changed, &receipt).is_err());
        journal.fail_at = Some(super::BarrierFailure::File);
        assert!(journal.finish_effect(&key, &prepared).is_err());
        drop(journal);
        let journal = InvocationJournal::open(&root).unwrap();
        let record = journal.lookup(&key).unwrap().unwrap();
        assert!(record.uncertain);
        assert_eq!(record.prepared_effect, Some(prepared));
    }

    phase prepared_effect_restore_refuses_malformed_or_downgraded_bindings;
    {
        for corruption in CORRUPTIONS {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("journal");
            let (mut journal, key, receipt, update) = fixture(&root);
            prepare(&mut journal, &key, update, &receipt).unwrap();
            drop(journal);
            drop(InvocationJournal::open(&root).unwrap());
            let path = root.join("records.json");
            let mut data: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let mut version = data["version"].take();
            corrupt_prepared(corruption, &mut version, &mut data["records"][0]);
            data["version"] = version;
            std::fs::write(path, serde_json::to_vec(&data).unwrap()).unwrap();
            assert!(InvocationJournal::open(&root).is_err(), "{corruption}");
        }
    }

    phase prepared_effect_entry_refuses_malformed_or_downgraded_bindings;
    {
        for corruption in CORRUPTIONS {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("journal");
            let (mut journal, key, receipt, update) = fixture(&root);
            prepare(&mut journal, &key, update, &receipt).unwrap();
            drop(journal);
            let path = root.join("records.json");
            let bytes = std::fs::read(&path).unwrap();
            let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
            assert_eq!(lines.pop(), Some(&b""[..]), "every entry is terminated");
            let mut entry: serde_json::Value =
                serde_json::from_slice(lines.pop().expect("the preparation entry")).unwrap();
            assert!(entry["record"]["prepared_effect"].is_object());
            let mut version = entry["version"].take();
            corrupt_prepared(corruption, &mut version, &mut entry["record"]);
            entry["version"] = version;
            let corrupted = serde_json::to_vec(&entry).unwrap();
            lines.push(&corrupted);
            let mut stored = lines.join(&b'\n');
            stored.push(b'\n');
            std::fs::write(path, stored).unwrap();
            assert!(InvocationJournal::open(&root).is_err(), "{corruption}");
        }
    }
}

fn corrupt_prepared(
    corruption: &str,
    version: &mut serde_json::Value,
    row: &mut serde_json::Value,
) {
    match corruption {
        "version" => *version = 4.into(),
        "workspace" => {
            row["prepared_effect"]["workspace"] = uuid::Uuid::new_v4().to_string().into();
        }
        "actor" => row["intent"]["actor"] = serde_json::json!({"person": "other"}),
        "invocation" => {
            row["prepared_effect"]["invocation"] = uuid::Uuid::new_v4().to_string().into();
        }
        "null" => row["prepared_effect"] = serde_json::Value::Null,
        "unknown" => row["prepared_effect"]["authority"] = "fake".into(),
        "oversized" => {
            row["prepared_effect"]["redacted"] = serde_json::json!(vec![0u8; 17 * 1024]);
        }
        _ => panic!("unexpected corruption fixture"),
    }
}

const CORRUPTIONS: [&str; 7] = [
    "version",
    "workspace",
    "actor",
    "invocation",
    "null",
    "unknown",
    "oversized",
];

/// Admits an agent's invocation.
fn admit_agent(journal: &mut InvocationJournal, workspace: &str) -> InvocationKey {
    let key = InvocationKey {
        workspace: workspace.into(),
        host: journal.host(),
        owner: InvocationOwner::AuthenticatedLocal {
            root: [1; 32],
            device: [2; 32],
            agent: Some("scribe".into()),
        },
        invocation: tilo_actions::InvocationId::new(),
    };
    let intent = serde_json::json!({"operation_kind":tilo_actions::OperationKind::Effect,
        "context":tilo_actions::ActionContext::default(),
        "actor":{"agent":{"id":"scribe","person":hex::encode([1; 32])}}});
    assert!(journal.admit(key.clone(), intent, 2).unwrap());
    key
}

fn entry_versions(root: &std::path::Path) -> Vec<u64> {
    let bytes = std::fs::read(root.join("records.json")).unwrap();
    let mut values = serde_json::Deserializer::from_slice(&bytes).into_iter::<serde_json::Value>();
    values.next().expect("snapshot").unwrap();
    values
        .map(|entry| entry.unwrap()["version"].as_u64().unwrap())
        .collect()
}

tilo_test_env::scenario! {
    fn every_entry_carries_the_store_version_and_no_other_is_read;

    phase every_write_is_stamped_the_store_version;
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("journal");
        let (mut journal, key, receipt, update) = fixture(&root);
        let agent = admit_agent(&mut journal, &key.workspace);
        prepare(&mut journal, &key, update, &receipt).unwrap();
        drop(journal);
        assert_eq!(
            entry_versions(&root),
            [u64::from(VERSION); 3],
            "every entry names the store version this build writes"
        );
        let journal = InvocationJournal::open(&root).expect("the store reopens after a restart");
        assert_eq!(journal.snapshot.version, VERSION);
        assert!(journal.lookup(&agent).unwrap().unwrap().uncertain);
        assert!(
            journal
                .lookup(&key)
                .unwrap()
                .unwrap()
                .prepared_effect
                .is_some()
        );
    }

    phase an_entry_of_another_version_is_refused;
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("journal");
        let (mut journal, key, _, _) = fixture(&root);
        admit_agent(&mut journal, &key.workspace);
        drop(journal);
        let path = root.join("records.json");
        let stored = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        let mut lines: Vec<String> = stored.lines().map(str::to_owned).collect();
        let last = lines.last_mut().unwrap();
        *last = last.replacen(&format!("{{\"version\":{VERSION},"), "{\"version\":6,", 1);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        assert!(
            InvocationJournal::open(&root).is_err(),
            "a store of a version this build does not read is refused"
        );
    }
}
