//! Who holds an app's connection, as its owner meets it: their first start holds the connections
//! that ran before anyone recorded a holder, once for the workspace, so Mail keeps running as
//! theirs; one they let go stays stopped, however often and on whichever of their devices the
//! services start again, and Settings reads it as nobody's, until their Reconnect holds it and
//! its program starts again. A workspace made after the start has its connections held by its
//! person's connect of an account. Settings lists only the connections that have something
//! connected. Only the device's own person holds one: another member, their agent, or another
//! app is refused in words.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use std::sync::Arc;
use std::time::Duration;

use collab_types::WorkspaceId;
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_app_id::apps::{CALENDAR, MAIL, SETTINGS};
use tilo_dav::discovery::CalendarCollection;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};
use tilo_workspace_records::accounts as workspace_accounts;
use tilo_workspace_service::work::{
    HostConnections, Ineligible, NotTaken, Order, StartRefusal, Turn, connection_delegate,
    hold_connection, takes_turn_in,
};
use tilo_workspace_service::workspaces::actions::ServiceWorkspaceActions;

use crate::fixtures::{
    TestHost, admit, caller, device_cert, hosted, hosting_device, member_service, shared_with,
    test_host,
};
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

/// The mail account the owner's workspace keeps.
const ACCOUNT: &str = "owner@example.test";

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
    /// The workspace, with a mail account Mail's connection serves.
    async fn new() -> Self {
        let owned = Self::empty().await;
        owned
            .workspaces
            .keep_mail_account_as_added(&owned.workspace, ACCOUNT)
            .await
            .expect("the workspace keeps a mail account");
        owned
    }

    /// The workspace, with nothing connected.
    async fn empty() -> Self {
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
        listed(&self.workspaces, &self.workspace)
            .await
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

/// The connections the accounts reading Settings follows lists for `workspace`.
async fn listed(workspaces: &crate::PersonServices, workspace: &str) -> Value {
    workspaces.accounts_reading(workspace, &[]).await["connections"].clone()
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

/// A workspace with nothing connected lists no connection, held or not, though Mail is installed:
/// Settings shows no "nobody holds" row for it. Once the workspace keeps a mail account, Mail's
/// connection is listed, as nobody's until someone holds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_connection_with_something_connected_is_listed() {
    let owned = Owned::empty().await;
    assert_eq!(listed(&owned.workspaces, &owned.workspace).await, json!([]));
    owned.workspaces.adopt_connections().await;
    assert_eq!(
        owned.holder().await,
        None,
        "nothing connected, nothing adopted"
    );
    assert_eq!(listed(&owned.workspaces, &owned.workspace).await, json!([]));

    owned
        .workspaces
        .keep_mail_account_as_added(&owned.workspace, ACCOUNT)
        .await
        .expect("the workspace keeps a mail account");
    assert_eq!(
        listed(&owned.workspaces, &owned.workspace).await,
        json!([{ "app": MAIL, "held": false, "mine": false }])
    );
}

/// The workspace adopts its connections once, whichever device of the owner's does it: the
/// desktop adopts Mail's, the owner lets it go, and their laptop's first start after that adopts
/// nothing, so it stays nobody's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_let_go_stays_unheld_through_another_devices_first_start() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let laptop = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let (desktop, laptop, created, invitation) = shared_with(one.path(), "Ours", 62, laptop).await;
    let workspace = created.workspace;
    let on_desktop = &crate::PersonServices::of(desktop.workspaces());
    on_desktop
        .keep_mail_account_as_added(&workspace, ACCOUNT)
        .await
        .expect("the workspace keeps a mail account");
    on_desktop.adopt_connections().await;
    let owner = hex::encode(laptop.1.user_public_key);
    assert_eq!(
        connection_delegate(on_desktop, &workspace, MAIL).await,
        Some(owner),
        "the desktop's first start adopts Mail's connection as the owner's"
    );
    hold_connection(on_desktop, &workspace, MAIL, false)
        .await
        .expect("the owner lets Mail's connection go");

    let laptop = member_service(two.path(), laptop).await;
    laptop.workspaces().join_member(&invitation).await.unwrap();
    let on_laptop = &crate::PersonServices::of(laptop.workspaces());
    let reading = workspace.clone();
    tilo_test_env::within("the adoption and the let-go reach the laptop", async move {
        while !(on_laptop.connections_adopted(&reading).await
            && listed(on_laptop, &reading).await
                == json!([{ "app": MAIL, "held": false, "mine": false }]))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    on_laptop.adopt_connections().await;
    assert_eq!(
        connection_delegate(on_laptop, &workspace, MAIL).await,
        None,
        "the laptop's first start adopts nothing the workspace adopted once"
    );
    assert_eq!(
        listed(on_laptop, &workspace).await,
        json!([{ "app": MAIL, "held": false, "mine": false }])
    );
}

/// A workspace made after the start is not adopted; the person's own connect of an account in it
/// holds its connections, so its apps run for them with nothing else asked of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workspace_made_after_the_start_is_held_by_its_persons_connect() {
    const PASSWORD: &str = "made-up-calendar-password-5813";
    let owned = Owned::new().await;
    owned.workspaces.adopt_connections().await;
    owned
        .workspaces
        .discover_calendars_through(|server, _, password| {
            if password != PASSWORD {
                return Err("server rejected the saved credential".to_owned());
            }
            Ok(vec![CalendarCollection {
                href: format!("{server}dav/family/"),
                name: "Family".to_owned(),
                read_only: false,
            }])
        });

    let (later, later_id, service) = hosted(&owned.workspaces).await;
    assert!(!owned.workspaces.connections_adopted(&later).await);
    assert_eq!(
        connection_delegate(&owned.workspaces, &later, MAIL).await,
        None
    );

    ask_at(
        &service,
        later_id,
        (&owned.owner, &caller(&owned.owner)),
        workspace_accounts::target(workspace_accounts::ADD_CALENDAR),
        json!({
            "server": "dav.example.org",
            "username": ACCOUNT,
            "password": PASSWORD,
            "name": "Family",
        }),
    )
    .await
    .expect("the owner connects their calendar");
    for app in [CALENDAR, MAIL] {
        assert_eq!(
            connection_delegate(&owned.workspaces, &later, app).await,
            Some(owned.owner_id()),
            "the owner's connect holds {app}'s connection"
        );
    }
    assert_eq!(
        listed(&owned.workspaces, &later).await,
        json!([{ "app": CALENDAR, "held": true, "mine": true }]),
        "the calendar is connected, and no mail"
    );
}
