//! Drive server responses through the production origin and Mail package, without
//! connecting to a mail server, opening a window or installing an outgoing sink.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "test assertions"
)]

use super::*;
use crate::sample::ACCOUNT;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::publish::{Caller, PlanRequest};
use tilolang_tilo::runtime::{Actor, ids::MemberId};

const APP: &str = "so.tilo.mail";
const NOW: &str = "2026-11-23T09:00:00Z";
const PERSON: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn mailbox() -> (Host, State) {
    let host = Host::new(Actor::from(MemberId::person(PERSON)), || None).unwrap();
    for &(source, ids) in tilolang_tilo::fixtures::MAIL_SET {
        host.load_builtin(source, ids).unwrap();
    }
    let root = host.root_of(APP).unwrap();
    crate::sample::take_in(&host, APP, NOW).unwrap();
    let (types, _) = types_of(&host, APP).unwrap();
    let state = ImapOrigin::load(&host, types, root, BTreeMap::new()).unwrap();
    (host, state)
}

fn message(id: &str, sender: &str) -> ImapMessage {
    ImapMessage {
        key: id.into(),
        thread: "same-thread".into(),
        subject: "Review".into(),
        from: sender.into(),
        from_name: "Sender".into(),
        to: ACCOUNT.into(),
        cc: String::new(),
        received: 1_790_000_000,
        body: "Can we discuss this?".into(),
        html: String::new(),
        message_id: id.into(),
        references: String::new(),
        attachments: Vec::new(),
        unread: true,
        flagged: false,
        mailbox: "inbox".into(),
    }
}

fn receive(host: &Host, state: &mut State, mut changes: Changes) {
    changes.account = ACCOUNT.into();
    take_in_step(host, NOW, state, &changes, |_, _| false).unwrap();
}

fn draft(host: &Host, message: &ResourceRef, body: &str) -> Result<(), String> {
    let package = host.package(APP).unwrap();
    let action = package
        .meta
        .actions
        .iter()
        .find(|a| a.name == "draft_answer")
        .unwrap();
    let worker = Caller {
        actor: Actor::from(MemberId::agent("scout", PERSON)),
        agent: true,
        on_behalf_of: Some(PERSON.to_owned()),
        handed: true,
        app: None,
        holds_connection: false,
        run: None,
        acting: None,
    };
    let request = PlanRequest {
        app: APP,
        kind: &package.meta.kind_of("Message"),
        action_id: &action.id,
        resource: Some(&message.id_string()),
        args: &serde_json::Map::from_iter([("body".to_owned(), Json::from(body))]),
        caller: Some(&worker),
        from: None,
    };
    host.carrying_out(&worker.actor, || host.plan(&request))
        .map(drop)
}

#[test]
fn only_live_deliveries_can_leave_an_unsent_draft_on_the_original_message() {
    let (host, mut state) = mailbox();
    let marker = |m: &Msg| {
        host.runtime()
            .read(
                &m.record,
                state.types.message.field("inbox_arrival").unwrap(),
            )
            .unwrap()
    };
    let imported = &state.accounts[ACCOUNT].messages;
    assert!(
        imported
            .values()
            .any(|m| m.confirmed.mailbox == "inbox" && m.confirmed.unread)
    );
    assert!(imported.values().all(|m| marker(m) == Value::none()));
    let sender = "first@example.test";
    for (key, mailbox, reset, more) in [
        ("cold", "inbox", true, None),
        ("older", "inbox", false, Some(false)),
        ("search", "", false, None),
        ("read", "inbox", false, None),
        ("junk", "junk", false, None),
    ] {
        let mut msg = message(key, sender);
        msg.unread = key != "read";
        if key == "junk" {
            msg.mailbox = "junk".into();
        }
        receive(
            &host,
            &mut state,
            Changes {
                mailbox: mailbox.into(),
                reset,
                more,
                messages: vec![msg],
                ..Changes::default()
            },
        );
        let old = &state.accounts[ACCOUNT].messages[key].record;
        assert!(draft(&host, old, "Do not draft this.").is_err(), "{key}");
    }
    receive(
        &host,
        &mut state,
        Changes {
            mailbox: "inbox".into(),
            messages: vec![
                message("original", sender),
                message("newest", "other@example.test"),
            ],
            ..Changes::default()
        },
    );
    let original = &state.accounts[ACCOUNT].messages["original"].record;
    draft(&host, original, "Thanks for asking.").unwrap();
    draft(&host, original, "Redelivery must leave it alone.").unwrap();
    let package = host.package(APP).unwrap();
    let field = |ty: &str, name: &str| {
        package
            .meta
            .types
            .iter()
            .find(|t| t.name == ty)
            .unwrap()
            .fields
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .id
            .clone()
    };
    let drafts = try_items(&host, &state.root, &field("Mail", "drafts")).unwrap();
    let [one] = drafts.as_slice() else {
        panic!("one draft, got {drafts:?}")
    };
    let read = |key| host.runtime().read(one, &field("Draft", key)).unwrap();
    assert_eq!(read("from"), Value::text(ACCOUNT));
    assert_eq!(read("to"), Value::text(sender));
    assert_eq!(read("in_reply_to"), Value::text("original"));
    assert!(
        read("body")
            .as_text()
            .unwrap()
            .starts_with("Thanks for asking.")
    );
    assert_eq!(read("sent"), Value::Bool(false));
    assert_eq!(read("leaves_at"), Value::none());
    assert!(!host.effects_wait(), "no external effect was queued");
}
