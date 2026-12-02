#![allow(
    clippy::future_not_send,
    reason = "one scenario in order, on a fixture that is not sent between tasks"
)]
//! An action whose parameter is a resource of the workspace takes that resource however a
//! caller holds it: by the path `tilo_ls` lists it at, by the published address an answer gave
//! (`tl:<app>:<resource>`), or by its id with its kind, as `tilo do` and an agent write them.

use serde_json::{Value, json};

use crate::language::host;
use crate::language::host::{act, open_app};

const CONTACTS: &str = "so.tilo.contacts";

/// What `contacts#refresh_priority` answers when it is given the contact as `c`.
async fn refresh(agent: &host::Agent, c: Value) -> Value {
    agent
        .tool_structured(
            "tilo_do",
            &json!({"path": "contacts#refresh_priority", "args": {"c": c}}),
        )
        .await
}

#[test]
fn a_contact_is_an_argument_by_its_path_its_address_and_its_id() {
    host::run_with(&["contacts"], |host| async move {
        open_app(&host, CONTACTS).await;
        let agent = host.agent();
        let made = act(
            &agent,
            CONTACTS,
            "new_contact",
            &json!({"name": "Ada Lovelace"}),
        )
        .await;
        // An answer names what it made by its published address; the id inside the app is its
        // last part, as the contact's own record keeps it.
        let Some(address) = made["resources"][0].as_str() else {
            panic!("the new contact is named by its address: {made}");
        };
        let id = address.rsplit_once(':').map_or(address, |(_, id)| id);
        for (how, c) in [
            ("its path", json!("contacts/Ada Lovelace")),
            ("its published address", json!(address)),
            (
                "its id and kind",
                json!({"id": id, "kind": "tl.so.tilo.contacts.Contact"}),
            ),
        ] {
            let answer = refresh(&agent, c).await;
            assert_ne!(
                answer["isError"], true,
                "the contact is taken by {how}: {answer}"
            );
        }
        // An address of no contact is still refused, saying so, not read as an app.
        let missing = refresh(&agent, json!(format!("tl:{CONTACTS}:root-none/inothing"))).await;
        assert_eq!(missing["isError"], true, "{missing}");
        assert!(
            !missing.to_string().contains("unknown_app"),
            "an address names its app: {missing}"
        );
    });
}
