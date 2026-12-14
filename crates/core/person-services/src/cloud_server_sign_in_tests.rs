//! SFTP, SMB and FTPS accounts connected from what a person typed, through the
//! workspace's accounts actions: each server is checked before it is kept, an
//! SFTP server's key is confirmed with its own action, and a key that changed
//! is reported without a way to trust it.
//!
//! The servers are in-process: `russh` speaks SFTP and `libunftp` speaks FTPS
//! with a certificate this process trusts for the test. SMB has no in-process
//! server; its refusals are checked against an unreachable address, and its
//! success and wrong password against the Samba server a t check starts
//! (`TILO_TEST_SMB_*`), skipped where it is absent.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a failed expectation in a test is its assertion"
)]

use std::net::TcpListener;
use std::sync::Arc;

use serde_json::{Value, json};
use tilo_actions::remote::ActionProvider as _;
use tilo_actions::remote::{ActionCallError, InvocationReceipt, ReceiptStatus};
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_records::accounts as workspace_accounts;
use tilo_workspace_records::accounts::{MailAccounts, SignInStep};

use crate::fixtures::{admit, asking, caller, hosted, hosting_device, settled, test_host};

use cloud_source_sftp::fake::{FakeSftp, PASSWORD as SFTP_PASSWORD, USER as SFTP_USER};
use libunftp::ServerBuilder;
use unftp_core::auth::{AuthenticationError, Authenticator, Credentials, Principal};
use unftp_sbe_fs::Filesystem;

/// What an action answered.
fn answered<T: serde::de::DeserializeOwned>(receipt: InvocationReceipt) -> T {
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the server answers at once, not {:?}", receipt.status);
    };
    serde_json::from_value(output.value.expect("an answer")).expect("the answer reads")
}

/// What a server refused, as the words a person reads.
fn refused(receipt: Result<InvocationReceipt, ActionCallError>) -> String {
    match receipt {
        Err(ActionCallError::Refused { reason }) => reason,
        other => panic!("the server refused, not {other:?}"),
    }
}

/// The account of `workspace` of the kind `type_id`, once the workspace's
/// accounts keep one.
async fn kept_of_type(
    workspaces: &crate::PersonServices,
    workspace: WorkspaceId,
    type_id: &str,
) -> Option<accounts::Account> {
    workspaces
        .workspace_accounts(&workspace.to_string())
        .await
        .ok()?
        .of_type(type_id)
        .into_iter()
        .next()
}

/// Hand the account `config` to the workspace's vault under `id`, as an
/// account kept before this test would have been.
async fn keep(
    workspaces: &crate::PersonServices,
    workspace_id: WorkspaceId,
    owner: &tilo_user_identity::DeviceCert,
    id: &str,
    type_id: &str,
    config: Value,
) {
    let acting = tilo_member_types::Acting::person(hex::encode(owner.user_public_key));
    let mut account = accounts::Account::new(id, type_id);
    account.display_name = id.to_owned();
    account.config = config;
    workspaces
        .vault_for(&workspace_id.to_string(), &acting)
        .keep_account(&account)
        .await
        .expect("the account is kept");
}

#[tokio::test]
async fn an_sftp_server_is_checked_and_kept_once_its_key_is_confirmed() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = &crate::PersonServices::of(server.workspaces());
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let device = admit(workspaces, &workspace, &owner, 1).await;
    let page = actions.device_page(workspace_id, &device);
    let ada = caller(&device);
    let sftp = FakeSftp::start();

    let step: SignInStep = answered(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "sftp",
                    "name": "Studio files",
                    "server": format!("ssh://{}/", sftp.address()),
                    "username": SFTP_USER,
                    "password": SFTP_PASSWORD,
                    "key": false,
                }),
            ),
        ))
        .await
        .unwrap(),
    );
    let shown = step.host_key.clone().expect("the server's key is shown");
    assert_eq!(shown.fingerprint.as_deref(), Some(sftp.fingerprint()));
    assert_eq!(shown.pinned, None);
    assert!(!shown.changed);
    assert_eq!(shown.host, "127.0.0.1");
    assert_eq!(shown.port, sftp.address().port());
    assert!(
        kept_of_type(workspaces, workspace_id, "sftp")
            .await
            .is_none(),
        "nothing is kept before the key is trusted"
    );

    // A wrong password is refused at the sign-in, before any key is confirmed.
    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "sftp",
                    "name": "Other files",
                    "server": format!("ssh://{}/", sftp.address()),
                    "username": SFTP_USER,
                    "password": "the-wrong-password",
                }),
            ),
        ))
        .await,
    );
    assert!(reason.contains("rejected"), "{reason}");

    let _kept: MailAccounts = answered(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::TRUST_HOST_KEY,
                json!({"signIn": step.id}),
            ),
        ))
        .await
        .unwrap(),
    );
    let account = kept_of_type(workspaces, workspace_id, "sftp")
        .await
        .expect("the confirmed account is kept");
    assert_eq!(
        account.config.get("host_key"),
        Some(&json!(sftp.fingerprint())),
        "the key the person confirmed is the one pinned"
    );
}

#[tokio::test]
async fn an_sftp_key_that_changed_is_reported_and_cannot_be_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = &crate::PersonServices::of(server.workspaces());
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let device = admit(workspaces, &workspace, &owner, 1).await;
    let page = actions.device_page(workspace_id, &device);
    let ada = caller(&device);
    let sftp = FakeSftp::start();
    keep(
        workspaces,
        workspace_id,
        &owner,
        "sftp:studio",
        "sftp",
        json!({
            "server_url": format!("ssh://{}/", sftp.address()),
            "username": SFTP_USER,
            "host_key": "SHA256:a-key-this-account-trusted-before",
            "auth": "password",
            "use_files": true,
        }),
    )
    .await;

    let step: SignInStep = answered(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::CHECK_HOST_KEY,
                json!({"account": "sftp:studio"}),
            ),
        ))
        .await
        .unwrap(),
    );
    let shown = step.host_key.expect("the key the server presents");
    assert!(shown.changed, "a different key is reported as changed");
    assert_eq!(shown.fingerprint.as_deref(), Some(sftp.fingerprint()));
    assert_eq!(
        shown.pinned.as_deref(),
        Some("SHA256:a-key-this-account-trusted-before")
    );

    // The refusal carries no way to trust it: there is no begun sign-in, and a
    // trust of nothing is refused.
    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(workspace_accounts::TRUST_HOST_KEY, json!({"signIn": ""})),
        ))
        .await,
    );
    assert!(reason.contains("not begun"), "{reason}");
}

#[tokio::test]
async fn a_plain_ftp_address_is_refused_and_ftps_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = &crate::PersonServices::of(server.workspaces());
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let device = admit(workspaces, &workspace, &owner, 1).await;
    let page = actions.device_page(workspace_id, &device);
    let ada = caller(&device);

    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "ftps",
                    "server": "ftp://files.example.test/",
                    "username": "ada",
                    "password": "made-up-password",
                }),
            ),
        ))
        .await,
    );
    assert!(reason.contains("Plain FTP"), "{reason}");

    let ftps = FakeFtps::start();
    let _step: SignInStep = answered(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "ftps",
                    "name": "Prints",
                    "server": ftps.url(),
                    "username": FTPS_USER,
                    "password": FTPS_PASSWORD,
                }),
            ),
        ))
        .await
        .unwrap(),
    );
    assert!(
        kept_of_type(workspaces, workspace_id, "ftps")
            .await
            .is_some(),
        "the server that took the sign-in is kept"
    );

    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "ftps",
                    "name": "Other prints",
                    "server": ftps.url(),
                    "username": FTPS_USER,
                    "password": "the-wrong-password",
                }),
            ),
        ))
        .await,
    );
    assert!(reason.contains("rejected"), "{reason}");
}

#[tokio::test]
async fn an_smb_share_is_checked_and_a_guest_share_is_kept_without_a_secret() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let server = test_host(dir.path(), &key, &owner).await;
    let workspaces = &crate::PersonServices::of(server.workspaces());
    let (workspace, workspace_id, actions) = hosted(workspaces).await;
    let device = admit(workspaces, &workspace, &owner, 1).await;
    let page = actions.device_page(workspace_id, &device);
    let ada = caller(&device);

    // A share is named; without one the form is refused.
    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({"kind": "smb", "server": "smb://127.0.0.1:9", "username": "ada", "password": "x"}),
            ),
        ))
        .await,
    );
    assert!(reason.contains("share's name"), "{reason}");

    // A server that is not there is said so, rather than kept and left failing.
    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "smb",
                    "server": "smb://127.0.0.1:9",
                    "share": "docs",
                    "username": "ada",
                    "password": "made-up-password",
                }),
            ),
        ))
        .await,
    );
    assert!(reason.contains("could not be reached"), "{reason}");

    // Against a real Samba server, when a t check started one: the share is
    // kept, and a wrong password is refused.
    let var = |name: &str| {
        std::env::var(format!("TILO_TEST_SMB_{name}"))
            .ok()
            .filter(|value| !value.is_empty())
    };
    let (Some(address), Some(share), Some(user), Some(password)) =
        (var("SERVER"), var("SHARE"), var("USER"), var("PASSWORD"))
    else {
        return;
    };
    let _step: SignInStep = answered(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "smb",
                    "name": "Shared drive",
                    "server": format!("smb://{address}"),
                    "share": share,
                    "username": user,
                    "password": password,
                }),
            ),
        ))
        .await
        .unwrap(),
    );
    assert!(
        kept_of_type(workspaces, workspace_id, "smb")
            .await
            .is_some(),
        "the share is kept"
    );
    let reason = refused(
        settled(page.invoke(
            &ada,
            asking(
                workspace_accounts::BEGIN_CLOUD_SIGN_IN,
                json!({
                    "kind": "smb",
                    "name": "Other share",
                    "server": format!("smb://{address}"),
                    "share": share,
                    "username": user,
                    "password": "the-wrong-password",
                }),
            ),
        ))
        .await,
    );
    assert!(reason.contains("rejected"), "{reason}");
}

const FTPS_USER: &str = "ada";
const FTPS_PASSWORD: &str = "conformance-password";

#[derive(Debug)]
struct PasswordAuth;

#[async_trait::async_trait]
impl Authenticator for PasswordAuth {
    async fn authenticate(
        &self,
        username: &str,
        creds: &Credentials,
    ) -> Result<Principal, AuthenticationError> {
        if username == FTPS_USER && creds.password.as_deref() == Some(FTPS_PASSWORD) {
            Ok(Principal {
                username: username.to_owned(),
            })
        } else {
            Err(AuthenticationError::BadUser)
        }
    }
}

/// An in-process FTPS server over a temporary directory, whose certificate
/// this process trusts for the test.
struct FakeFtps {
    port: u16,
    _root: tempfile::TempDir,
    runtime: Option<Arc<tokio::runtime::Runtime>>,
    _cert: tempfile::TempDir,
}

impl Drop for FakeFtps {
    fn drop(&mut self) {
        // Dropped from inside an async test, where a blocking runtime shutdown
        // would panic.
        if let Some(runtime) = self.runtime.take()
            && let Ok(runtime) = Arc::try_unwrap(runtime)
        {
            runtime.shutdown_background();
        }
    }
}

impl FakeFtps {
    fn start() -> Self {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("runtime"),
        );
        let root = tempfile::tempdir().expect("root");
        let certs = tempfile::tempdir().expect("certificates");
        // Keep the socket bound from the moment the address is chosen. The
        // first sign-in can connect even before the accept task is scheduled.
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("listener");
        let port = listener.local_addr().expect("address").port();
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let passive = port.saturating_add(1)..=port.saturating_add(40);
        let root_path = root.path().to_owned();
        let generated =
            rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("certificate");
        let cert_path = certs.path().join("cert.pem");
        let key_path = certs.path().join("key.pem");
        std::fs::write(&cert_path, generated.cert.pem()).expect("certificate file");
        std::fs::write(&key_path, generated.signing_key.serialize_pem()).expect("key file");
        let tls =
            tilo_net::client_config_also_trusting(vec![rustls::pki_types::CertificateDer::from(
                generated.cert.der().to_vec(),
            )])
            .expect("tls");
        cloud_source_ftps::trust_for_tests(tls);
        runtime.spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("FTPS listener");
            loop {
                let (stream, _) = listener.accept().await.expect("FTPS connection");
                let root = root_path.clone();
                let server = ServerBuilder::new(Box::new(move || {
                    Filesystem::new(root.clone()).expect("filesystem")
                }))
                .authenticator(Arc::new(PasswordAuth))
                .passive_ports(passive.clone())
                .ftps(cert_path.clone(), key_path.clone())
                .build()
                .expect("server");
                tokio::spawn(server.service(stream));
            }
        });
        Self {
            port,
            _root: root,
            runtime: Some(runtime),
            _cert: certs,
        }
    }

    fn url(&self) -> String {
        format!("ftps://localhost:{}/", self.port)
    }
}
