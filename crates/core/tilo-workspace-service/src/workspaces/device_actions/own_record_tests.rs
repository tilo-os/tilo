//! A person's call on their own shell record, brought from another member's computer, answered
//! by a device that keeps their own workspace.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvokeArgument, InvokeRequest, ReceiptStatus,
    RemoteActionTarget,
};
use tilo_actions::{ActionAddress, InvocationId};
use tilo_user_identity::DeviceCapabilities;

use crate::workspaces::fixtures::{device_cert, hosting_device, settled, test_host};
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

/// Bo's page on another member's computer reads what his shell keeps, the call carried to a
/// device of his and admitted there by the key he signed it with, a browser of his that his
/// workspace's roster does not list: the device answers it, with nothing while his shell keeps
/// nothing yet (what it answers once it does, a real shell's documents, the desktop page's tests
/// read), and a write is not answered as a read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_signed_read_of_their_shell_record_is_answered_here() {
    let dir = tempfile::tempdir().unwrap();
    let (key, device) = hosting_device();
    let host = test_host(dir.path(), &key, &device).await;
    let workspaces = host.workspaces();
    let own = person_workspace::found_named_by_the_fixture(workspaces)
        .await
        .expect("the device founds its person's own workspace");
    let shell = tilo_app_id::apps::SHELL;

    // As the device's actions are handed a call its signature admitted: as the key that signed
    // it, from another device, in his own workspace.
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (_, browser) = device_cert(&root, "browser", DeviceCapabilities::member());
    assert_eq!(browser.user_public_key, device.user_public_key);
    let bo = Caller::authenticated(browser.user_public_key, browser.device_public_key)
        .from_another_device()
        .in_workspace(&own);
    let desktop = uuid::Uuid::from_u128(0x5eed);
    let record =
        collab_types::record_id::person_document_for_workspace(&format!("tl.{shell}"), desktop);
    let read = collab_types::ShellRecordCall::Read.action();
    let dispatch = workspaces.device_actions();
    let receipt = settled(dispatch.invoke(&bo, shell_call(&record, read)))
        .await
        .expect("his read is answered");
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the read completes at once: {:?}", receipt.status);
    };
    let Some(serde_json::Value::String(readings)) = output.value else {
        panic!("a read answers its readings");
    };
    let readings: serde_json::Value = serde_json::from_str(&readings).unwrap();
    assert_eq!(
        readings,
        serde_json::json!({ "records": [] }),
        "a shell that keeps nothing yet is read as nothing"
    );

    let write = collab_types::ShellRecordCall::Write.action();
    assert_eq!(
        settled(dispatch.invoke(&bo, shell_call(&record, write))).await,
        Err(ActionCallError::UnknownAction),
        "a write is no read"
    );
}
