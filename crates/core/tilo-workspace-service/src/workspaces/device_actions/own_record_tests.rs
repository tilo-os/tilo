//! A person's call on their own shell record, brought from another member's computer, answered
//! by a device that keeps their own workspace.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use automerge::transaction::Transactable as _;
use automerge::{ROOT, ReadDoc as _};
use collab_types::claim::CommitNamed as _;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvokeArgument, InvokeRequest, ReceiptStatus,
    RemoteActionTarget,
};
use tilo_actions::{ActionAddress, InvocationId};
use tilo_user_identity::DeviceCapabilities;

use crate::workspaces::fixtures::{
    declare_record_kind_named, device_cert, hosting_device, settled, test_host,
};
use crate::workspaces::person_workspace;

/// A call on `record` of the shell, `action`, with no argument.
fn shell_call(record: &str, action: &str) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: tilo_app_id::apps::SHELL.into(),
            address: ActionAddress::new(record, action),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The document a read answered, from its readings: the record's one document, whole.
fn answered_document(output: Option<serde_json::Value>) -> automerge::AutoCommit {
    let Some(serde_json::Value::String(readings)) = output else {
        panic!("a read answers its readings: {output:?}");
    };
    let readings: serde_json::Value = serde_json::from_str(&readings).unwrap();
    let document = readings["records"][0]["document"]
        .as_str()
        .unwrap_or_else(|| panic!("the record is read whole: {readings}"));
    automerge::AutoCommit::load(&hex::decode(document).unwrap()).unwrap()
}

/// Bo's page on another member's computer reads his own shell record, the call carried to a
/// device of his and admitted there by the key he signed it with, a browser of his that his
/// workspace's roster does not list: the device reads it through its one record reader and
/// answers the record whole. His record for another desktop, held nowhere, reads absent; a write
/// is not answered as a read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_signed_read_of_their_shell_record_answers_it_whole() {
    let dir = tempfile::tempdir().unwrap();
    let (key, device) = hosting_device();
    let host = test_host(dir.path(), &key, &device).await;
    let workspaces = host.workspaces();
    let own = person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the device founds its person's own workspace");
    let shell = tilo_app_id::apps::SHELL;
    let kind = format!("tl.{shell}");
    declare_record_kind_named(workspaces, shell, &kind);
    let desktop = uuid::Uuid::from_u128(0x5eed);
    let record = collab_types::record_id::person_document_for_workspace(&kind, desktop);
    let mut layout = automerge::AutoCommit::new();
    layout.put(ROOT, "value", "Bo's layout").unwrap();
    layout.commit_edit(&kind, "value", &device.user_public_key);
    workspaces
        .own_record_write(&own, (shell, Some(&kind), &record), &layout.save(), None)
        .await
        .expect("the shell keeps its person's record");

    // As the device's actions are handed a call its signature admitted: as the key that signed
    // it, from another device, in his own workspace.
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (_, browser) = device_cert(&root, "browser", DeviceCapabilities::member());
    assert_eq!(browser.user_public_key, device.user_public_key);
    let bo = Caller::authenticated(browser.user_public_key, browser.device_public_key)
        .from_another_device()
        .in_workspace(&own);
    let read = collab_types::ShellRecordCall::Read.action();
    let dispatch = workspaces.device_actions();
    let receipt = settled(dispatch.invoke(&bo, shell_call(&record, read)))
        .await
        .expect("his read is answered");
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the read completes at once: {:?}", receipt.status);
    };
    let held = answered_document(output.value);
    assert_eq!(
        held.get(ROOT, "value")
            .unwrap()
            .and_then(|(value, _)| value.into_string().ok())
            .as_deref(),
        Some("Bo's layout"),
        "the record as his workspace holds it"
    );

    let elsewhere =
        collab_types::record_id::person_document_for_workspace(&kind, uuid::Uuid::from_u128(7));
    let receipt = settled(dispatch.invoke(&bo, shell_call(&elsewhere, read)))
        .await
        .expect("a record held nowhere is answered");
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the read completes at once: {:?}", receipt.status);
    };
    let Some(serde_json::Value::String(readings)) = output.value else {
        panic!("a read answers its readings");
    };
    assert!(readings.contains("\"absent\":true"), "{readings}");

    let write = collab_types::ShellRecordCall::Write.action();
    assert_eq!(
        settled(dispatch.invoke(&bo, shell_call(&record, write))).await,
        Err(ActionCallError::UnknownAction),
        "a write is no read"
    );
}
