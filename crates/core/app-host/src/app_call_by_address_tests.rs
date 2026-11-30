// What an app's code calls by address (`actions.call`) is admitted as the app's own call of
// the action the address names would be: by that action's own kind, against the grants of whoever
// the app acts for, asking where that action asks, and recorded as theirs through the app. The
// address is no way around a grant, and one that names nothing is refused in words.

/// The registry's `call` of the action at `address`, continuing `on_behalf_of`: what the code's
/// `actions.call(address: ..., arguments: ...)` sends.
fn by_address(
    address: &str,
    on_behalf_of: Option<tilo_actions::InvocationId>,
) -> tilo_actions::remote::InvokeRequest {
    let mut arguments = serde_json::Map::new();
    arguments.insert("address".to_owned(), serde_json::json!(address));
    arguments.insert("arguments".to_owned(), serde_json::json!({}));
    tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        on_behalf_of,
        target: tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::ACTIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new("actions", "call"),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(arguments),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// The status of the invocation record a call by address answered with (`ended`, `running`,
/// `waiting`), or `None` where it was refused.
fn record_status(answer: &tilo_actions::remote::RemoteActionMessage) -> Option<String> {
    match answer {
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status: tilo_actions::remote::ReceiptStatus::Completed { output },
                ..
            },
        ) => output
            .value
            .as_ref()
            .and_then(|record| record["status"].as_str())
            .map(str::to_owned),
        _ => None,
    }
}

/// Why a call by address was refused, as the caller reads it; `None` where it was not.
fn refusal(answer: &tilo_actions::remote::RemoteActionMessage) -> Option<String> {
    match answer {
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status: tilo_actions::remote::ReceiptStatus::Rejected { error },
                ..
            },
        ) => Some(error.said()),
        _ => None,
    }
}

const NOTEBOOK: &str = "so.tilo.notes/notes.notebook";

/// An app holding no grant to Notes writes there by address no more than it does by calling Notes
/// itself: refused either way, in words, and nothing reaches Notes. Where the person's invocation
/// carries the call, a write whose own rule asks them first waits for them by address too.
#[tokio::test(flavor = "current_thread")]
async fn a_write_by_address_is_asked_or_refused_as_a_direct_call_of_it_is() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = native_person_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();

            // The app's own invocation: nobody asked it of the app, and the app holds nothing in
            // Notes.
            let own = id(0xca11);
            invoke(&app, own).await.unwrap();
            rig.delivered_effect(&env, own).await;
            let direct = app_asks(&app, new_note(Some(own))).await;
            assert!(refused(&direct), "{direct:?}");
            for on_behalf_of in [Some(own), None] {
                let write = format!("{NOTEBOOK}#create-page");
                let answer = app_asks(&app, by_address(&write, on_behalf_of)).await;
                let why = refusal(&answer).unwrap_or_else(|| {
                    panic!("a write the app may not make is refused: {answer:?}")
                });
                assert!(
                    why.starts_with("not_permitted"),
                    "the refusal says the app may not: {why}"
                );
            }
            assert!(notes.try_recv().is_err(), "nothing reached Notes");

            // The person's invocation: emptying the trash asks them first however it is called,
            // and nothing runs while they decide.
            let parent = id(0xca12);
            person_asks(&rig, &env, parent).await;
            let empty = by_address(&format!("{NOTEBOOK}#empty-trash"), Some(parent));
            let answer = app_asks(&app, empty).await;
            assert_eq!(
                record_status(&answer).as_deref(),
                Some("waiting"),
                "it waits for the person's yes: {answer:?}"
            );
            assert!(notes.try_recv().is_err(), "nothing ran while they decide");
            rig.stop().await;
        })
        .await;
}

/// A read by address goes through without asking anyone, as the read it is, and so does a write
/// the person's own invocation may make: neither waits.
#[tokio::test(flavor = "current_thread")]
async fn a_read_by_address_runs_without_asking() {
    tokio::task::LocalSet::new()
        .run_until(async {
            use crate::test_support::KindSet;
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            // The agent reads across the workspace and uses the app; it changes nothing in Notes.
            env.agent_may("scribe", KindSet::READ, &[&env.route.app_id]);
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let agent = rig.caller(&env, 905, Some("scribe")).await;
            let asked = id(0xca21);
            invoke(&agent.handle, asked).await.unwrap();
            rig.stream.as_ref().unwrap().read().await.unwrap();

            let read = app_asks(
                &app,
                by_address(&format!("{NOTEBOOK}#read-page"), Some(asked)),
            )
            .await;
            let status = record_status(&read);
            assert!(
                matches!(status.as_deref(), Some("running" | "ended")),
                "the read runs, asking nobody: {read:?}"
            );
            let delivered = notes.try_recv().expect("Notes reads");
            assert_eq!(delivered.action, "read-page");

            // A write the agent may not make, by the same address form, does not run unasked.
            let write = app_asks(
                &app,
                by_address(&format!("{NOTEBOOK}#create-page"), Some(asked)),
            )
            .await;
            assert!(
                !matches!(record_status(&write).as_deref(), Some("running" | "ended")),
                "a write is no read for being called by address: {write:?}"
            );
            assert!(notes.try_recv().is_err(), "no write reached Notes");
            drop(agent);
            rig.stop().await;
        })
        .await;
}

/// The call by address is recorded as the one the app made for whoever it acts for: delivered as
/// the agent, through the app, not as the person alone nor as nobody.
#[tokio::test(flavor = "current_thread")]
async fn a_call_by_address_is_recorded_as_the_app_acting_for_its_caller() {
    tokio::task::LocalSet::new()
        .run_until(async {
            use crate::test_support::KindSet;
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            env.agent_may("scribe", KindSet::READ, &[&env.route.app_id, NOTES]);
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let agent = rig.caller(&env, 905, Some("scribe")).await;
            let asked = id(0xca31);
            invoke(&agent.handle, asked).await.unwrap();
            rig.stream.as_ref().unwrap().read().await.unwrap();

            let made = app_asks(
                &app,
                by_address(&format!("{NOTEBOOK}#create-page"), Some(asked)),
            )
            .await;
            assert!(
                matches!(record_status(&made).as_deref(), Some("running" | "ended")),
                "{made:?}"
            );
            let note = notes.try_recv().expect("Notes makes the page");
            assert_eq!(note.action, "create-page");
            assert_eq!(
                note.actor,
                tilo_actions::Actor::Member(env.scribe()),
                "delivered as the agent the app acts for"
            );
            let invoker = tilo_actions::ActionInvoker::delivered(&note.actor, note.context());
            assert_eq!(
                invoker.acting.by,
                tilo_actions::Actor::member(env.scribe()),
                "its history names the agent"
            );
            assert_eq!(
                invoker.acting.app().map(ToString::to_string).as_deref(),
                Some(env.route.app_id.as_str()),
                "the app that called is the means it acted through: {:?}",
                invoker.acting
            );
            assert_ne!(
                invoker.acting.by,
                tilo_actions::Actor::from(tilo_actions::MemberId::person(person_id_for_root(
                    env.cert.user_public_key
                ))),
                "not the person alone"
            );
            assert!(notes.try_recv().is_err(), "one call, one delivery");
            drop(agent);
            rig.stop().await;
        })
        .await;
}

/// An address that names no action is refused in words naming it, and nothing is admitted in its
/// place: not as a read, not anywhere.
#[tokio::test(flavor = "current_thread")]
async fn an_address_naming_nothing_is_refused_in_words() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = native_person_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let parent = id(0xca41);
            person_asks(&rig, &env, parent).await;
            for address in [
                format!("{NOTEBOOK}#no-such-verb"),
                "so.tilo.nowhere/notes.notebook#read-page".to_owned(),
            ] {
                let answer = app_asks(&app, by_address(&address, Some(parent))).await;
                let why =
                    refusal(&answer).unwrap_or_else(|| panic!("{address} is refused: {answer:?}"));
                let (app_id, rest) = address.split_once('/').unwrap();
                assert!(
                    why.contains(&format!("{app_id} offers no {rest} here")),
                    "the refusal names what it looked for: {why}"
                );
            }
            let unwritten =
                app_asks(&app, by_address("so.tilo.notes#read-page", Some(parent))).await;
            assert!(
                refusal(&unwritten)
                    .is_some_and(|why| why.contains("<app id>/<resource id>#<action>")),
                "an address naming no resource says how one is written: {unwritten:?}"
            );
            assert!(notes.try_recv().is_err(), "nothing was admitted");
            rig.stop().await;
        })
        .await;
}
