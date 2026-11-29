//! Who holds an app's connection, as its owner meets it: their first start here holds the
//! connections that ran before anyone recorded a holder, so Mail keeps running as theirs; one
//! they let go stays stopped, however often the services start again, and Settings reads it as
//! nobody's, until their Reconnect holds it and its program starts again. Only the device's own
//! person holds one: another member, their agent, or another app is refused in words.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use std::sync::Arc;

use collab_types::WorkspaceId;
use serde_json::{Value, json};
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_app_id::apps::{MAIL, SETTINGS};
use tilo_user_identity::DeviceCert;
use tilo_workspace_records::accounts as workspace_accounts;
use tilo_workspace_service::work::{
    HostConnections, Ineligible, NotTaken, Order, StartRefusal, Turn, connection_delegate,
    hold_connection, takes_turn_in,
};
use tilo_workspace_service::workspaces::actions::ServiceWorkspaceActions;

use crate::fixtures::{TestHost, admit, caller, hosted, hosting_device, test_host};
use crate::person_vault::vault_tests::ask_at;

/// Takes a turn without waiting for any other device.
const AT_ONCE: Order = Order {
    server_grace: std::time::Duration::ZERO,
    other_grace: std::time::Duration::ZERO,
};

/// Mail, installed here with what it needs; its process is the daemon's, so none runs.
struct MailHere;

impl HostConnections for MailHere {
    fn connections(&self) -> Vec<(String, Vec<String>)> {
        vec![(MAIL.to_owned(), Vec::new())]
    }
    fn installed(&self, app: &str) -> bool {
        app == MAIL
    }
    fn gives(&self, _: &str, _: &str, _: &str) -> bool {
        true
    }
    fn on_power(&self) -> bool {
        true
    }
    fn start<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), StartRefusal>> + Send + 'a>>
    {
        Box::pin(async { Ok(()) })
    }
    fn runs(&self, _: &str, _: &str) -> bool {
        false
    }
    fn stop(&self, _: &str, _: &str) {}
}

/// The owner's workspace, kept on their own device, which runs Mail.
struct Owned {
    workspaces: crate::PersonServices,
    service: ServiceWorkspaceActions,
    workspace: String,
    workspace_id: WorkspaceId,
    owner: DeviceCert,
    _host: TestHost,
    _dir: tempfile::TempDir,
}

impl Owned {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let host = test_host(dir.path(), &key, &owner).await;
        let workspaces = crate::PersonServices::of(host.workspaces());
        workspaces.run_connections(Arc::new(MailHere));
        let (workspace, workspace_id, service) = hosted(&workspaces).await;
        Self {
            workspaces,
            service,
            workspace,
            workspace_id,
            owner,
            _host: host,
            _dir: dir,
        }
    }

    fn owner_id(&self) -> String {
        hex::encode(self.owner.user_public_key)
    }

    /// Who holds Mail's connection, by person id.
    async fn holder(&self) -> Option<String> {
        connection_delegate(&self.workspaces, &self.workspace, MAIL).await
    }

    /// Mail's connection as the accounts reading Settings follows shows it.
    async fn shown(&self) -> Value {
        let reading = self.workspaces.accounts_reading(&self.workspace, &[]).await;
        reading["connections"]
            .as_array()
            .expect("the reading lists the connections")
            .iter()
            .find(|connection| connection["app"] == MAIL)
            .cloned()
            .expect("Mail's connection is listed")
    }

    /// Whether this device takes Mail's turn, and as whom.
    async fn takes(&self) -> Result<String, NotTaken> {
        takes_turn_in(
            &self.workspaces,
            &self.workspace,
            &Turn::connection(MAIL, Vec::new()),
            AT_ONCE,
        )
        .await
        .map(|claim| claim.holder().to_owned())
    }

    /// `who`, on the device `device` certifies, holds Mail's connection.
    async fn holds(&self, (device, who): (&DeviceCert, &Caller)) -> Result<Value, ActionCallError> {
        ask_at(
            &self.service,
            self.workspace_id,
            (device, who),
            workspace_accounts::target(workspace_accounts::HOLD_CONNECTION),
            json!({ "app": MAIL }),
        )
        .await
    }
}

/// The words `answer` refuses in.
fn refused(what: &str, answer: Result<Value, ActionCallError>) -> String {
    match answer {
        Err(ActionCallError::Refused { reason }) => reason,
        other => panic!("{what} is refused: {other:?}"),
    }
}

/// The owner's first start holds Mail's connection, which nobody held, and its program starts
/// as theirs. Once they let it go it stays stopped through every later start, Settings shows it
/// as nobody's, and their Reconnect from Settings holds it again and starts it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owners_first_start_adopts_a_connection_and_one_let_go_waits_for_reconnect() {
    let owned = Owned::new().await;
    assert_eq!(owned.holder().await, None, "nobody held it before");
    assert_eq!(
        owned.takes().await.err(),
        Some(NotTaken::Ineligible(Ineligible::NobodyHolds))
    );

    owned.workspaces.adopt_connections().await;
    assert_eq!(owned.holder().await, Some(owned.owner_id()));
    assert_eq!(
        owned.shown().await,
        json!({ "app": MAIL, "held": true, "mine": true })
    );
    assert_eq!(
        owned.takes().await.expect("the owner's device starts Mail"),
        owned.owner_id(),
        "its program acts as the owner"
    );

    hold_connection(&owned.workspaces, &owned.workspace, MAIL, false)
        .await
        .expect("the owner lets Mail's connection go");
    owned.workspaces.adopt_connections().await;
    assert_eq!(
        owned.holder().await,
        None,
        "a later start adopts nothing again"
    );
    assert_eq!(
        owned.shown().await,
        json!({ "app": MAIL, "held": false, "mine": false })
    );
    let stopped = owned.takes().await.err();
    assert_eq!(
        stopped.map(|why| why.to_string()).as_deref(),
        Some("nobody holds this connection")
    );

    let settings = Caller::local_app(SETTINGS).acting_for(owned.owner_id());
    owned
        .holds((&owned.owner, &settings))
        .await
        .expect("the owner's Reconnect in Settings holds it");
    assert_eq!(
        owned.shown().await,
        json!({ "app": MAIL, "held": true, "mine": true })
    );
    assert_eq!(
        owned.takes().await.expect("Mail starts again"),
        owned.owner_id()
    );
}

/// Only the device's own person holds a connection on it: another member, the owner's agent and
/// another app acting for the owner are each refused in words, and nobody holds it after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_devices_own_person_holds_a_connection() {
    let owned = Owned::new().await;
    let ada = admit(&owned.workspaces, &owned.workspace, &owned.owner, 1).await;
    let agent = caller(&owned.owner).delegated_to(tilo_actions::remote::device_agent_id(
        &owned.owner.user_public_key,
        "scout",
    ));
    let calendar = Caller::local_app("so.tilo.calendar").acting_for(owned.owner_id());
    for (what, asked, words) in [
        (
            "another member",
            owned.holds((&ada, &caller(&ada))).await,
            "A connection is held from a device of the person who holds it",
        ),
        (
            "the owner's agent",
            owned.holds((&owned.owner, &agent)).await,
            "Only a person holds a connection, never an agent",
        ),
        (
            "another app",
            owned.holds((&owned.owner, &calendar)).await,
            "An app holds no other app's connection",
        ),
    ] {
        assert_eq!(refused(what, asked), words, "{what}");
    }
    assert_eq!(owned.holder().await, None, "nobody holds it");
}
