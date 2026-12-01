//! A workspace's mail accounts as a live read: a window that follows them is
//! sent the whole listing again when they change, woken by the change rather
//! than asking for it again.
//!
//! A page keeps no vault and no mail connection, so its window reads the
//! accounts the workspace keeps, and another member's add or removal must
//! reach it when it happens.

use serde_json::json;
use tilo_actions::InvocationId;
use tilo_actions::remote::{ActionProvider as _, Caller, ReceiptStatus};
use tilo_workspace_records::accounts::{self as workspace_accounts, MailAccounts};

use crate::fixtures::{admit, asking, caller, hosted, hosting_device, settled, test_host};

/// `address` kept in the workspace's accounts, as a window's add keeps one.
async fn keep(workspaces: &crate::PersonServices, workspace: &str, address: &str) {
    let mut account = accounts::Account::new(address, accounts::email::TYPE_ID);
    account.config = json!({
        "email": address,
        "imap_host": "imap.example.test",
        "imap_port": 993,
        "smtp_host": "smtp.example.test",
        "smtp_port": 465,
    });
    workspaces
        .keep_workspace_account((workspace, &workspaces.acting_or_own(None), None), &account)
        .await
        .expect("the account is kept");
}

/// The listing the follow `id` reads now, as the window is sent it.
pub(super) fn listed(
    host: &impl tilo_actions::remote::ActionProvider,
    caller: &Caller,
    id: InvocationId,
) -> MailAccounts {
    let state = host
        .observe(caller, &id)
        .expect("the follow is the caller's");
    let tilo_actions::InvocationUpdate::Item { value, .. } = state.update else {
        panic!("a follow answers the whole listing, not {state:?}");
    };
    serde_json::from_value(value).expect("the listing reads")
}

/// A window following the workspace's accounts is sent the whole listing
/// again when another member removes one: no timer asks the host, and the
/// wake is the change.
#[tokio::test]
async fn a_window_following_the_accounts_is_sent_them_again_when_they_change() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = &crate::PersonServices::of(server.workspaces());
    let (workspace, workspace_id, host) = hosted(workspaces).await;
    let ada = admit(workspaces, &workspace, &owner, 1).await;
    let bo = admit(workspaces, &workspace, &owner, 2).await;
    let keeping = workspace_id.to_string();
    keep(workspaces, &keeping, "ada@example.test").await;
    keep(workspaces, &keeping, "bob@example.test").await;
    let hers = host.device_page(workspace_id, &ada);
    let ada = caller(&ada);
    let bos_page = host.device_page(workspace_id, &bo);
    let bo = caller(&bo);

    // Her window follows them: the host reads them as they are.
    let receipt = settled(hers.invoke(&ada, asking(workspace_accounts::WATCH, json!({}))))
        .await
        .unwrap();
    let id = receipt.invocation;
    assert!(
        matches!(receipt.status, ReceiptStatus::Accepted),
        "a follow stays open: {:?}",
        receipt.status
    );
    assert_eq!(listed(&hers, &ada, id).accounts.len(), 2);

    // Another member's window removes one through the same host, and hers is
    // woken by that change rather than asking again.
    let waking = hers.next_change(&ada, &id).expect("a follower is woken");
    settled(bos_page.invoke(
        &bo,
        asking(
            workspace_accounts::REMOVE,
            json!({"account": "bob@example.test"}),
        ),
    ))
    .await
    .unwrap();
    settled(waking).await;

    let now = listed(&hers, &ada, id);
    assert_eq!(
        now.accounts
            .iter()
            .map(|account| account.address.as_str())
            .collect::<Vec<_>>(),
        ["ada@example.test"]
    );
}

/// Names each change by its verb, as the daemon's words do where no person's names are at hand.
struct VerbWords;

impl collab_types::history::authors::ResolveAuthor for VerbWords {
    fn resolve(&self, actor_hex: &str) -> collab_types::history::authors::HistoryAuthor {
        collab_types::history::authors::ResolveAuthor::resolve(
            &collab_types::history::authors::Unnamed,
            actor_hex,
        )
    }
}

impl collab_types::history::words::HistoryWords for VerbWords {
    fn sentence(&self, entry: &tilo_actions::ActionContext) -> String {
        entry.purpose.clone().unwrap_or_default()
    }
}

/// The accounts record's changes, as the workspace's watch reads them in `page`.
fn accounts_changes(page: &tilo_actions::remote::ChangePage) -> Vec<&serde_json::Value> {
    let record = crate::account_logins::accounts_document();
    page.changes
        .iter()
        .filter(|change| change.app == accounts::person::ACCOUNTS_OWNER && change.record == record)
        .map(|change| &change.entry)
        .collect()
}

/// A program that keeps a copy of the workspace's accounts (the files service mounting cloud
/// accounts) follows the workspace's events, not a timer: an account kept, and a sign-in
/// reported on it, each wake the watch and are read on its feed as a change of the accounts.
#[tokio::test]
async fn an_account_kept_and_signed_in_wakes_the_workspace_watch() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = &crate::PersonServices::of(server.workspaces());
    let (_, workspace_id, _host) = hosted(workspaces).await;
    let workspace = workspace_id.to_string();
    let watching = caller(&owner).in_workspace(workspace.clone());
    let feed =
        tilo_workspace_service::change_feed::DocumentsFeed::new(std::sync::Arc::new(VerbWords));
    let now = feed
        .page_of_service(server.workspaces(), &watching, None)
        .await
        .expect("the workspace is watched");

    let mut writes = server.workspaces().document_writes();
    keep(workspaces, &workspace, "ada@example.test").await;
    tilo_test_env::within("the kept account wakes the watch", writes.recv())
        .await
        .expect("a write is told");
    let kept = feed
        .page_of_service(server.workspaces(), &watching, Some(&now.cursor))
        .await
        .unwrap();
    assert!(
        !accounts_changes(&kept).is_empty(),
        "the kept account is a change of the accounts: {kept:?}"
    );

    let mut writes = server.workspaces().document_writes();
    workspaces
        .report_account_sync(
            (&workspace, &workspaces.acting_or_own(None), None),
            "ada@example.test",
            accounts::SyncHealth::Healthy,
            true,
            ("", ""),
            (true, false),
            None,
        )
        .await
        .expect("the sign-in is reported");
    tilo_test_env::within("the sign-in wakes the watch", writes.recv())
        .await
        .expect("a write is told");
    let signed_in = feed
        .page_of_service(server.workspaces(), &watching, Some(&kept.cursor))
        .await
        .unwrap();
    let changes = accounts_changes(&signed_in);
    assert!(
        !changes.is_empty(),
        "the sign-in is a change of the accounts: {signed_in:?}"
    );
    // The event stream tells each change by what it did to its resource: one that names none
    // would end the stream's read rather than reach the follower.
    for entry in changes {
        let happened = entry.get("happened").and_then(serde_json::Value::as_str);
        assert!(
            happened
                .and_then(tilo_actions::remote::What::of_word)
                .is_some(),
            "the change says what it did: {entry}"
        );
    }
}
