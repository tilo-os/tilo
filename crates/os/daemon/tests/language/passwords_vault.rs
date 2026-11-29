//! Passwords, running as its own app process on the person's device, keeps a login in the
//! workspace's vault and lists it back, as the person asks it in its window: every call it makes of
//! the vault is the person's through Passwords, decided by the workspace's host.

#![cfg(target_os = "linux")]

use serde_json::{Value, json};
use tilo_actions::remote::RemoteActionTarget;

use crate::language::host;

/// The Passwords app.
const PASSWORDS: &str = "so.tilo.passwords";

/// Where Passwords offers `action` to the person now, as its running process publishes it.
async fn offered(host: &host::Host, action: &str) -> RemoteActionTarget {
    let page = host::listed(host, PASSWORDS)
        .await
        .expect("Passwords lists what it publishes");
    let address = page
        .rows
        .iter()
        .filter_map(|row| row.action.as_ref())
        .map(|offered| &offered.address)
        .find(|address| address.action == action)
        .unwrap_or_else(|| panic!("Passwords offers {action}: {page:?}"))
        .clone();
    host::app_action(host, PASSWORDS, &address.resource, &address.action)
}

#[test]
fn the_person_keeps_a_login_through_passwords_and_lists_it() {
    host::run_with(&["passwords"], |host| async move {
        let host = host.as_ref();
        host::open_app(host, PASSWORDS).await;
        let ask = json!({
            "kind": "login",
            "title": "Example",
            "username": "ada",
            "belongsTo": ["https://example.com"],
            "secret": "correct horse battery staple",
        })
        .to_string();
        let added = host::output(host, offered(host, "add_new").await, json!({ "ask": ask }))
            .await
            .unwrap_or_else(|refused| panic!("Passwords is asked to add a login: {refused:?}"))
            .value
            .unwrap_or_default();
        if added.is_null() || added == json!({"none": null}) {
            let kept = host::record(host, PASSWORDS, "").await;
            panic!("the vault keeps the login Passwords adds: {added}\nPasswords: {kept:#?}");
        }
        let listed = host::output(host, offered(host, "list_logins").await, Value::Null)
            .await
            .unwrap_or_else(|refused| panic!("Passwords lists its logins: {refused:?}"))
            .value
            .unwrap_or_default();
        assert!(
            listed.to_string().contains("Example"),
            "the login Passwords kept is listed: {listed}"
        );
    });
}
