//! What an app the daemon started reaches of the person's account over its own connection:
//! nothing. The account answers as the person's own key, so an app that reached it would list,
//! make and delete their workspaces and mint keys to them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Map;
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, Caller, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, InvocationId};

use crate::RuntimeServices as _;
use crate::device::services::Daemon;
use crate::device::services::tests::isolated_root;

const TEST: &str = "device::account_reach_tests::an_apps_connection_reaches_no_account";
const APP: &str = "so.tilo.notes";

/// An app's own connection asks the account for the person's workspaces, by path as its SDK
/// does and by the account's provider named outright, and to mint a key to its workspace: each is
/// refused, saying the account is the person's.
#[test]
fn an_apps_connection_reaches_no_account() {
    let Some(root) = isolated_root(TEST) else {
        return;
    };
    let daemon = Arc::new(Daemon::start_reporting(&root, &mut |_| {}).unwrap());
    let workspace = daemon.workspace().expect("the person's workspace");
    let at = crate::seats::AppAt {
        app: APP.to_owned(),
        workspace: workspace.clone(),
        pid: std::process::id(),
        acts_for: crate::seats::ActsFor::App,
    };
    let line = super::live_speaking::tests::app_connection(&daemon, &at);
    let caller = Caller::launched(APP).in_workspace(&workspace);
    let mint = {
        let mut arguments = Map::new();
        arguments.insert("workspace".into(), workspace.into());
        arguments
    };
    let asks = [
        InvokeRequest::at_path("account/workspaces#list", Map::new()),
        InvokeRequest::plain(
            RemoteActionTarget {
                provider: tilo_api::account::PROVIDER.to_owned(),
                address: ActionAddress::new(tilo_api::account::WORKSPACES, "list"),
            },
            Map::new(),
        ),
        InvokeRequest::at_path("account/keys#mint", mint),
    ];
    for ask in asks {
        let asked = format!(
            "{}#{}",
            ask.target.address.resource, ask.target.address.action
        );
        // Asked again while the device is still opening the workspace the app runs in.
        let deadline = Instant::now() + tilo_test_env::hang_bound();
        let status = loop {
            let mut again = ask.clone();
            again.invocation = InvocationId::new();
            match line
                .invoke(&caller, again)
                .wait_timeout(tilo_test_env::hang_bound())
                .ok()
                .flatten()
            {
                Some(Ok(receipt)) => break receipt.status,
                other => {
                    assert!(
                        Instant::now() < deadline,
                        "{asked} was never answered: {other:?}"
                    );
                    std::thread::park_timeout(Duration::from_millis(50));
                }
            }
        };
        match status {
            ReceiptStatus::Rejected {
                error: ActionCallError::Refused { reason },
            } => assert!(
                reason.contains(APP) && reason.contains("the person's account"),
                "{asked} is refused in words that say whose the account is: {reason}"
            ),
            other => panic!("an app's {asked} reached the person's account: {other:?}"),
        }
    }
}
