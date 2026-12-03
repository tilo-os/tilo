// What an app's effect asks of another app while it runs an invocation
// someone asked of it is that someone's: decided by their grants, delivered
// as theirs, and never widened by the app's own identity or by an
// invocation the app made of itself.

const NOTES: &str = "so.tilo.notes";
const NOTES_PEER: u64 = 908;
const MAIL: &str = "so.tilo.mail";
const MAIL_PEER: u64 = 909;

/// `action` on `resource`, published as a background job of `kind`,
/// tagged `tags`.
fn published(
    resource: &str,
    action: &str,
    kind: tilo_actions::ActionKind,
    tags: &[&str],
) -> ActionDescriptor {
    ActionDescriptor {
        did: None,
        state: tilo_actions::ActionState::default(),
        semantic_identity: None,
        address: tilo_actions::ActionAddress::new(resource, action),
        resource_kind: resource.into(),
        resource_label: resource.into(),
        action_label: action.into(),
        keywords: Vec::new(),
        icon: None,
        description: None,
        locus: tilo_actions::ExecutionLocus::ClientLocal,
        kind: tilo_actions::OperationKind::Effect,
        params: Vec::new(),
        contract: tilo_actions::ActionContract {
            kind,
            execution: tilo_actions::ExecutionMode::Background { cancellable: true },
            result: tilo_actions::ResultSpec::Job,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..Default::default()
        },
        input: InputSpec::None,
        view: None,
    }
}

/// Notes, publishing its notebook's `create-page` (an edit), `read-page`
/// (a read), `clear-done` (destructive) and `empty-trash` (which asks its caller
/// first) on connection [`NOTES_PEER`], and Mail its `send` on
/// [`MAIL_PEER`]; what is delivered to Notes arrives on the receiver.
fn publish_notes(
    rig: &Rig,
    env: &Environment,
) -> tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope> {
    use tilo_actions::ActionKind::{Read, Undoable};
    let surface = |peer_id: u64, app_id: &str, actions: Vec<ActionDescriptor>| PublishedSurface {
        peer_id,
        app_id: app_id.into(),
        route: CrdtRoute::record(app_id, env.route.cluster_id.clone(), "record"),
        actions,
        live: true,
    };
    let notebook = "notes.notebook";
    rig.state.replace_published_surfaces_for_test(vec![
        surface(
            NOTES_PEER,
            NOTES,
            vec![
                published(notebook, "create-page", Undoable, &[]),
                published(notebook, "read-page", Read, &[]),
                {
                    let mut clear = published(notebook, "clear-done", Undoable, &[]);
                    clear.contract.risk = tilo_actions::RiskLevel::Destructive;
                    clear
                },
                {
                    let mut empty = published(notebook, "empty-trash", Undoable, &[]);
                    empty.contract.confirmation = tilo_actions::ConfirmationPolicy::Confirm;
                    empty
                },
            ],
        ),
        surface(
            MAIL_PEER,
            MAIL,
            vec![published("mail.outbox", "send", Undoable, &[])],
        ),
    ]);
    drop(rig.state.capture_invocations_for_test(MAIL_PEER));
    rig.state.capture_invocations_for_test(NOTES_PEER)
}

/// `action` of `resource` on connection `peer`, continuing `on_behalf_of`.
fn call(
    peer: u64,
    resource: &str,
    action: &str,
    on_behalf_of: Option<tilo_actions::InvocationId>,
) -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        on_behalf_of,
        target: tilo_actions::remote::RemoteActionTarget {
            provider: peer.to_string(),
            address: tilo_actions::ActionAddress::new(resource, action),
        },
        argument: tilo_actions::remote::InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// A new note in Notes' notebook, continuing `on_behalf_of`.
fn new_note(
    on_behalf_of: Option<tilo_actions::InvocationId>,
) -> tilo_actions::remote::InvokeRequest {
    call(NOTES_PEER, "notes.notebook", "create-page", on_behalf_of)
}

/// Notes' `action` on its notebook, continuing `on_behalf_of`.
fn notebook(
    action: &str,
    on_behalf_of: tilo_actions::InvocationId,
) -> tilo_actions::remote::InvokeRequest {
    call(NOTES_PEER, "notes.notebook", action, Some(on_behalf_of))
}

/// Whether `answer` waits for the person's confirmation nobody gave.
fn unconfirmed(answer: &tilo_actions::remote::RemoteActionMessage) -> bool {
    matches!(
        answer,
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status: tilo_actions::remote::ReceiptStatus::Rejected {
                    error: tilo_actions::remote::ActionCallError::ConfirmationRequired { .. },
                },
                ..
            }
        )
    )
}

/// `request`, carrying a person's approve of an asked record it never was kept as.
fn approved(
    mut request: tilo_actions::remote::InvokeRequest,
) -> tilo_actions::remote::InvokeRequest {
    request.confirmation = Some(tilo_actions::remote::Confirmation::Asked(
        tilo_actions::remote::asked::Approval::new(
            tilo_actions::remote::asked::RecordRef {
                workspace: "w1".to_owned(),
                record: format!("tilo.invocations/{}", request.invocation.0),
                device: None,
            },
            None,
        ),
    ));
    request
}

/// What `answer` waits for the person with: the facts they are shown.
fn asked(
    answer: &tilo_actions::remote::RemoteActionMessage,
) -> tilo_actions::remote::asked::AskedFacts {
    match answer {
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status:
                    tilo_actions::remote::ReceiptStatus::Rejected {
                        error: tilo_actions::remote::ActionCallError::ConfirmationRequired(facts),
                    },
                ..
            },
        ) => (**facts).clone(),
        other => unreachable!("not waiting for the person: {other:?}"),
    }
}

/// That `answer` admitted `request`, and Notes ran it for the agent: the
/// invocation it continues from there.
fn ran(
    notes: &mut tokio::sync::mpsc::UnboundedReceiver<InvocationEnvelope>,
    request: &tilo_actions::remote::InvokeRequest,
    answer: &tilo_actions::remote::RemoteActionMessage,
    scribe: tilo_actions::MemberId,
) -> tilo_actions::InvocationId {
    assert!(admitted(answer), "{answer:?}");
    let delivered = notes.try_recv().expect("Notes runs the call");
    assert_eq!(delivered.invocation, request.invocation);
    assert_eq!(delivered.actor, tilo_actions::Actor::Member(scribe));
    request.invocation
}

fn admitted(answer: &tilo_actions::remote::RemoteActionMessage) -> bool {
    matches!(
        answer,
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status: tilo_actions::remote::ReceiptStatus::Accepted
                    | tilo_actions::remote::ReceiptStatus::Completed { .. },
                ..
            }
        )
    )
}

#[tokio::test(flavor = "current_thread")]
async fn an_effects_call_of_another_apps_action_is_its_callers_by_their_grants() {
    tokio::task::LocalSet::new()
        .run_until(async {
            use crate::test_support::KindSet;
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            env.agent_may("scribe", KindSet::READ, &[&env.route.app_id, NOTES]);
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let agent = rig.caller(&env, 905, Some("scribe")).await;
            let asked = id(0xc4a1);
            invoke(&agent.handle, asked).await.unwrap();
            let delivered = rig.stream.as_ref().unwrap().read().await.unwrap();
            assert_eq!(delivered.actor, tilo_actions::Actor::Member(env.scribe()));

            // The person could send mail, and the app is theirs; the agent
            // may not, so its effect may not either.
            let beyond = app_asks(&app, call(MAIL_PEER, "mail.outbox", "send", Some(asked))).await;
            assert!(!admitted(&beyond), "{beyond:?}");

            let child = new_note(Some(asked));
            let made = app_asks(&app, child.clone()).await;
            assert!(admitted(&made), "{made:?}");
            let note = notes.try_recv().expect("Notes runs the call");
            assert_eq!(note.action, "create-page");
            assert_eq!(
                note.actor,
                tilo_actions::Actor::Member(env.scribe()),
                "delivered as the agent's own"
            );
            let invoker = tilo_actions::ActionInvoker::delivered(&note.actor, note.context());
            assert_eq!(
                invoker.acting.by,
                tilo_actions::Actor::member(env.scribe()),
                "its history names the agent"
            );
            assert!(notes.try_recv().is_err(), "one call, one delivery");

            // Kept under the agent's own ownership: the agent follows the
            // child it asked for through its app, as its own invocation.
            let agent_caller = rig
                .state
                .continuing_caller(903, asked)
                .expect("the invocation still runs for the agent");
            assert!(
                rig.state
                    .action_observe(&agent_caller, &child.invocation)
                    .is_some(),
                "the child is the agent's"
            );

            // An invocation nobody delivered to the app, and a child reusing
            // the invocation it continues, are nobody's.
            let foreign = app_asks(&app, new_note(Some(id(0xc4a2)))).await;
            assert!(refused(&foreign), "{foreign:?}");
            let mut reused = new_note(Some(asked));
            reused.invocation = asked;
            let reused = app_asks(&app, reused).await;
            assert!(refused(&reused), "{reused:?}");
            assert!(notes.try_recv().is_err());
            drop(agent);
            rig.stop().await;
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_continuing_what_an_app_asked_of_itself_is_the_apps_own() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let own = id(0xc4a3);
            invoke(&app, own).await.unwrap();
            rig.delivered_effect(&env, own).await;

            // The person may make notes, but the app holds no grant to
            // Notes: naming its own invocation does not make it theirs.
            let laundered = app_asks(&app, new_note(Some(own))).await;
            assert!(refused(&laundered), "{laundered:?}");
            let unnamed = app_asks(&app, new_note(None)).await;
            assert!(refused(&unnamed), "{unnamed:?}");
            assert!(notes.try_recv().is_err(), "nothing reached Notes");
            rig.stop().await;
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_call_continuing_the_persons_press_is_theirs_and_an_app_cannot_make_one() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let (rig, _launcher) = pressed_opens_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let delivered = |id: tilo_actions::InvocationId| {
                let stream = rig.stream.as_ref().unwrap();
                async move {
                    let delivered = stream.read().await.unwrap();
                    assert_eq!(delivered.invocation_uuid, *id.0.as_bytes());
                    delivered
                }
            };

            // The person presses in the app's window: the app's call of its own action is
            // theirs, and so is the call its code makes of another app while it runs.
            rig.state
                .note_press(crate::collab_app_broker::TEST_LINK, (WINDOW, 7), None);
            let press = id(0xc4c1);
            {
                use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
                let frame =
                    RemoteActionFrame::new(RemoteActionMessage::Invoke(durable_request(press)))
                        .pressed(Some(7))
                        .encode()
                        .unwrap();
                app.remote_action(&frame).await.unwrap();
            }
            let pressed = delivered(press).await;
            // The call the person's press made is theirs: it runs as them, never as the app they
            // pressed in, so the record it changes is a step of theirs, with their undo.
            assert_eq!(
                pressed.actor,
                tilo_actions::Actor::from(tilo_actions::MemberId::person(person_id_for_root(
                    env.cert.user_public_key
                ))),
                "the press's call is the person's, not the app's"
            );
            // The app the press went through stays the means: history reads "you, in it".
            let context: tilo_actions::ActionContext = serde_json::from_str(&pressed.context_json)
                .expect("the host sets the call's context");
            let invoker = context
                .invoker
                .as_ref()
                .expect("the host names the call's invoker");
            assert_eq!(
                invoker.acting.member_id(),
                Some(&tilo_actions::MemberId::person(person_id_for_root(
                    env.cert.user_public_key
                ))),
                "the person acts"
            );
            assert_eq!(
                invoker.acting.app().map(ToString::to_string).as_deref(),
                Some(env.route.app_id.as_str()),
                "the app is the means the press went through"
            );
            let child = new_note(Some(press));
            let made = app_asks(&app, child.clone()).await;
            assert!(admitted(&made), "{made:?}");
            let note = notes.try_recv().expect("Notes runs the call");
            assert_eq!(note.invocation, child.invocation);
            assert_eq!(
                note.actor, pressed.actor,
                "decided and delivered as the person"
            );
            // The press is the person's, but not their yes to what asks first: a confirmation
            // the app writes into the call answers nothing, and the call waits for them.
            let mut claimed = call(NOTES_PEER, "notes.notebook", "empty-trash", Some(press));
            claimed.confirmation = Some(tilo_actions::remote::Confirmation::Operated);
            let claimed = app_asks(&app, claimed).await;
            assert!(!admitted(&claimed), "{claimed:?}");
            assert!(
                notes.try_recv().is_err(),
                "nothing ran on the app's own word"
            );

            // One press makes one call: the app's next call of its own action, which nobody
            // pressed for, is the app's own, and the app holds no grant to Notes.
            let unpressed = id(0xc4c2);
            invoke(&app, unpressed).await.unwrap();
            delivered(unpressed).await;
            let forged = app_asks(&app, new_note(Some(unpressed))).await;
            assert!(refused(&forged), "{forged:?}");
            // Nor does a serial the compositor issued to another window, or one that proved its
            // call already.
            rig.state
                .note_press(crate::collab_app_broker::TEST_LINK, (WINDOW + 1, 8), None);
            for (serial, own) in [(8, id(0xc4c3)), (7, id(0xc4c4))] {
                use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
                let own_call = RemoteActionMessage::Invoke(durable_request(own));
                let frame = RemoteActionFrame::new(own_call).pressed(Some(serial));
                app.remote_action(&frame.encode().unwrap()).await.unwrap();
                delivered(own).await;
                let forged = app_asks(&app, new_note(Some(own))).await;
                assert!(refused(&forged), "serial {serial}: {forged:?}");
            }

            // A serial the compositor never attested is refused as soon as it attests a later
            // press in the same window: its serials are ordered, so the call it names cannot have
            // been pressed, and it is answered in words rather than held open.
            rig.state
                .note_press(crate::collab_app_broker::TEST_LINK, (WINDOW, 15), None);
            {
                use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
                let own_call = RemoteActionMessage::Invoke(durable_request(id(0xc4c5)));
                let frame = RemoteActionFrame::new(own_call).pressed(Some(14));
                let answer = app.remote_action(&frame.encode().unwrap()).await.unwrap();
                let answer = RemoteActionFrame::decode(&answer).unwrap().message;
                assert_eq!(
                    refused_in_words(&answer).as_deref(),
                    Some("the press never reached this window"),
                    "a serial the compositor pressed past is refused in words: {answer:?}"
                );
            }
            assert!(notes.try_recv().is_err(), "nothing more reached Notes");
            rig.stop().await;
        })
        .await;
}

/// A restarted session's compositor counts its serials from the start again, in windows the
/// session shows again under the same ids: once the shell link of the compositor before it ended,
/// a press it attests proves the call naming it, though the one before it issued that serial in
/// that window and went past it. Its own serials stay ordered: one it pressed past is refused.
#[tokio::test(flavor = "current_thread")]
async fn a_restarted_sessions_press_is_the_persons() {
    use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let (rig, _launcher) = pressed_opens_rig(&env).await;
            let app = rig.worker.handle.clone();
            let person = tilo_actions::Actor::from(tilo_actions::MemberId::person(
                person_id_for_root(env.cert.user_public_key),
            ));
            let pressed = |invocation: tilo_actions::InvocationId, serial: u32| {
                let app = app.clone();
                async move {
                    let frame = RemoteActionFrame::new(RemoteActionMessage::Invoke(
                        durable_request(invocation),
                    ))
                    .pressed(Some(serial));
                    let answer = app.remote_action(&frame.encode().unwrap()).await.unwrap();
                    RemoteActionFrame::decode(&answer).unwrap().message
                }
            };
            let delivered = |invocation: tilo_actions::InvocationId| {
                let stream = rig.stream.as_ref().unwrap();
                async move {
                    let delivered = stream.read().await.unwrap();
                    assert_eq!(delivered.invocation_uuid, *invocation.0.as_bytes());
                    delivered.actor
                }
            };
            let before = crate::collab_app_broker::TEST_LINK;
            let after = before + 1;

            // The session before: its press 7 proved a call, and its compositor went on to 15.
            rig.state.note_press(before, (WINDOW, 7), None);
            rig.state.note_press(before, (WINDOW, 15), None);
            let first = id(0xc501);
            pressed(first, 7).await;
            assert_eq!(delivered(first).await, person, "the first session's press");

            // The session restarts: its shell link ends, and the next one's compositor issues 7
            // in the same window again.
            rig.state.shell_link_ended(before);
            rig.state.note_press(after, (WINDOW, 7), None);
            let again = id(0xc502);
            pressed(again, 7).await;
            assert_eq!(
                delivered(again).await,
                person,
                "the restarted session's press is the person's, not refused for the session before"
            );

            // Its serials are ordered too: 3 was never attested and it pressed past it.
            let answer = pressed(id(0xc503), 3).await;
            assert_eq!(
                refused_in_words(&answer).as_deref(),
                Some("the press never reached this window"),
                "{answer:?}"
            );
            rig.stop().await;
        })
        .await;
}

/// A window's code calls another app's action for the person's press (the Assistant's sign-in
/// asking the workspace's model providers): the call is theirs, decided and delivered as them,
/// though the app holds no grant there. The press makes that one call; the app's next call naming
/// it, and one naming no press, are the app's own and refused.
#[tokio::test(flavor = "current_thread")]
async fn a_press_makes_the_one_call_of_another_apps_action_its_window_sends_theirs() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let (rig, _launcher) = pressed_opens_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();

            rig.state
                .note_press(crate::collab_app_broker::TEST_LINK, (WINDOW, 7), None);
            let pressed = new_note(None);
            let made = app_asks_pressed(&app, pressed.clone(), Some(7)).await;
            assert!(admitted(&made), "{made:?}");
            let note = notes.try_recv().expect("Notes runs the call");
            assert_eq!(note.invocation, pressed.invocation);
            assert_eq!(
                note.actor,
                tilo_actions::Actor::from(tilo_actions::MemberId::person(person_id_for_root(
                    env.cert.user_public_key
                ))),
                "decided and delivered as the person who pressed"
            );

            let again = app_asks_pressed(&app, new_note(None), Some(7)).await;
            assert!(refused(&again), "the press made one call: {again:?}");
            let unpressed = app_asks(&app, new_note(None)).await;
            assert!(refused(&unpressed), "{unpressed:?}");
            assert!(notes.try_recv().is_err(), "nothing more reached Notes");
            rig.stop().await;
        })
        .await;
}

/// The words `answer` refuses with, when it refuses a call whose press the compositor never
/// attested.
fn refused_in_words(answer: &tilo_actions::remote::RemoteActionMessage) -> Option<String> {
    match answer {
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status:
                    tilo_actions::remote::ReceiptStatus::Rejected {
                        error: tilo_actions::remote::ActionCallError::Refused { reason },
                    },
                ..
            },
        ) => Some(reason.clone()),
        _ => None,
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_child_reaches_no_further_than_what_it_continues() {
    tokio::task::LocalSet::new()
        .run_until(async {
            use crate::test_support::KindSet;
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            env.agent_may("scribe", KindSet::READ, &[&env.route.app_id, NOTES]);
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            // Notes runs on a connection of its own, whose effects continue
            // what was delivered to it.
            let notes_app = rig.app_caller(&env, NOTES_PEER, NOTES, None).await;
            let agent = rig.caller(&env, 905, Some("scribe")).await;
            let begun = id(0xc4b1);
            invoke(&agent.handle, begun).await.unwrap();
            rig.stream.as_ref().unwrap().read().await.unwrap();
            let notes = &mut notes;
            let scribe = || env.scribe();

            // An edit continuing an edit, and a read, stay within it.
            let edit = new_note(Some(begun));
            let edit = ran(notes, &edit, &app_asks(&app, edit.clone()).await, scribe());
            let read = notebook("read-page", begun);
            let read = ran(notes, &read, &app_asks(&app, read.clone()).await, scribe());

            // The agent may edit Notes, but what continues its read reads:
            // an edit is put to the person, and nobody here answers.
            let beyond = app_asks(&notes_app.handle, notebook("create-page", read)).await;
            assert!(unconfirmed(&beyond), "{beyond:?}");
            let within = notebook("read-page", read);
            let within = ran(
                notes,
                &within,
                &app_asks(&notes_app.handle, within.clone()).await,
                scribe(),
            );
            let after_edit = notebook("create-page", edit);
            ran(
                notes,
                &after_edit,
                &app_asks(&notes_app.handle, after_edit.clone()).await,
                scribe(),
            );

            // Down a chain: what continues the read reaches no further than it.
            let beyond = app_asks(&notes_app.handle, notebook("create-page", within)).await;
            assert!(unconfirmed(&beyond), "{beyond:?}");
            // Naming a confirmation of its own answers nothing.
            let mut claimed = notebook("create-page", read);
            claimed.confirmation = Some(tilo_actions::remote::Confirmation::Operated);
            let claimed = app_asks(&notes_app.handle, claimed).await;
            assert!(!admitted(&claimed), "{claimed:?}");
            assert!(notes.try_recv().is_err(), "nothing beyond reached Notes");

            // It waits for the person as its asked record, showing them Notes' action; an approve
            // the app sends itself answers nothing: only the dispatch carries one.
            let waiting = app_asks(&notes_app.handle, notebook("create-page", read)).await;
            assert_eq!(asked(&waiting).verb, "create-page");
            let forged = app_asks(&notes_app.handle, approved(notebook("create-page", read))).await;
            assert!(!admitted(&forged) && !unconfirmed(&forged), "{forged:?}");
            assert!(notes.try_recv().is_err(), "nothing ran unanswered");

            drop((agent, notes_app));
            rig.stop().await;
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_persons_invocation_lets_its_effect_call_another_app_as_them() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = native_person_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let asked = id(0xc4a4);
            let delivered = person_asks(&rig, &env, asked).await;

            let made = app_asks(&app, new_note(Some(asked))).await;
            assert!(admitted(&made), "{made:?}");
            let note = notes.try_recv().expect("Notes runs the call");
            assert_eq!(note.actor, delivered.actor, "the person who asked");
            rig.stop().await;
        })
        .await;
}

/// What a person's invocation calls of another app's action it does not declare is no part of
/// what their yes to it covered: it is decided as their own call of that action would be. One no
/// rule asks of them runs as them; one whose rule asks them first waits for them, standing over
/// the window the invocation was delivered to.
#[tokio::test(flavor = "current_thread")]
async fn a_persons_child_call_asks_them_only_where_its_own_rule_does() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = native_person_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let parent = id(0xc4d1);
            let delivered = person_asks(&rig, &env, parent).await;

            // No rule asks the person before they make a page: it runs, as them.
            let made = app_asks(&app, new_note(Some(parent))).await;
            assert!(admitted(&made), "{made:?}");
            let note = notes.try_recv().expect("Notes makes the page");
            assert_eq!(note.actor, delivered.actor, "the person who asked");

            // Emptying the trash asks its caller first: their yes to the invocation does not
            // answer it, and nothing runs while it waits.
            let empty = call(NOTES_PEER, "notes.notebook", "empty-trash", Some(parent));
            let facts = asked(&app_asks(&app, empty.clone()).await);
            assert_eq!(facts.verb, "empty-trash");
            assert!(
                notes.try_recv().is_err(),
                "nothing runs while the person decides"
            );

            // Kept for them, the question stands over the window the invocation was delivered
            // to, as one a press there asked.
            rig.state.bind_window_instance_for_test(903, 41);
            let device = env.cert.device_public_key;
            assert_eq!(
                rig.state.parent_view(903, &device, &empty),
                Some(tilo_actions::remote::asked::Pressed {
                    device: hex::encode(env.cert.device_public_key),
                    app: env.route.app_id.clone(),
                    instance: "41".to_owned(),
                    resource: "workspace:atlas".to_owned(),
                    at: None,
                    control: None,
                })
            );
            assert_eq!(
                rig.state.parent_view(903, &device, &new_note(None)),
                None,
                "a call that continues nothing asks over no window of its own"
            );
            rig.stop().await;
        })
        .await;
}

#[tokio::test(flavor = "current_thread")]
async fn a_persons_read_does_not_make_their_edit_unasked() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = native_person_rig(&env).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();
            let notes_app = rig.app_caller(&env, NOTES_PEER, NOTES, None).await;
            let asked = id(0xc4b2);
            person_asks(&rig, &env, asked).await;
            let read = notebook("read-page", asked);
            assert!(admitted(&app_asks(&app, read.clone()).await));
            notes.try_recv().expect("Notes reads");

            // The person may edit; their read's effect may not, even when it
            // claims their confirmation.
            for confirmation in [None, Some(tilo_actions::remote::Confirmation::Operated)] {
                let mut edit = notebook("create-page", read.invocation);
                edit.confirmation = confirmation;
                let edit = app_asks(&notes_app.handle, edit).await;
                assert!(!admitted(&edit), "{edit:?}");
            }
            assert!(notes.try_recv().is_err(), "no edit reached Notes");
            drop(notes_app);
            rig.stop().await;
        })
        .await;
}

/// The rig with the host's native device, the API the person's own palette
/// and sheets invoke through.
async fn native_person_rig(env: &Environment) -> Rig {
    Rig::with_services(
        env,
        ProcessServices {
            local_person: Some(Arc::new(super::signed_worker::NativePerson(
                env.authority.clone(),
            ))),
            ..env.membership.services()
        },
    )
    .await
}

/// The device of a host whose identity a login is still writing: reading it
/// answers that the registry has not named the person yet, and the ask the
/// device's first action makes waits for it, after which the identity is there.
struct Arriving {
    host: Arc<CurrentHost>,
    named: std::sync::atomic::AtomicBool,
}

impl crate::services::LocalPersonServices for Arriving {
    fn certificate(
        &self,
        workspace: &str,
        person: &str,
    ) -> Result<tilo_user_identity::DeviceCert, String> {
        if !self.named.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("this device's identity is not ready yet".into());
        }
        crate::services::LocalPersonServices::certificate(
            &super::signed_worker::NativePerson(Arc::clone(&self.host)),
            workspace,
            person,
        )
    }

    fn certificate_when_named(
        &self,
        workspace: &str,
        person: &str,
    ) -> Result<tilo_user_identity::DeviceCert, String> {
        // What the wait ends on: the registry names the person, and the identity is there from
        // then on — the effect's own re-check asks again.
        self.named.store(true, std::sync::atomic::Ordering::SeqCst);
        self.certificate(workspace, person)
    }
}

/// A person's first action of a login is answered by the identity, not
/// refused before the registry names them.
#[tokio::test(flavor = "current_thread")]
async fn a_persons_first_action_is_answered_once_the_identity_names_them() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = Rig::with_services(
                &env,
                ProcessServices {
                    local_person: Some(Arc::new(Arriving {
                        host: env.authority.clone(),
                        named: std::sync::atomic::AtomicBool::new(false),
                    })),
                    ..env.membership.services()
                },
            )
            .await;
            let _notes = publish_notes(&rig, &env);
            let asked = id(0xc4c1);
            // The receipt is accepted, as `person_asks` holds: an identity that is being written
            // is waited for, never refused.
            person_asks(&rig, &env, asked).await;
            rig.stop().await;
        })
        .await;
}

/// The person asks the rig's application for its action as `asked`; the
/// invocation it is handed.
async fn person_asks(
    rig: &Rig,
    env: &Environment,
    asked: tilo_actions::InvocationId,
) -> runtime_collab::Invocation {
    let mut request = local_host_request(true);
    request.invocation = asked;
    let receipt = local_host_answer(rig.state.action_invoke_local_person(
        &super::signed_worker::native_person(&env.route, &env.cert),
        &request,
    ))
    .await
    .unwrap();
    assert!(
        matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Accepted
        ),
        "{receipt:?}"
    );
    rig.stream.as_ref().unwrap().read().await.unwrap()
}

/// Where the test's workspace records the grants a person gives.
struct TreeGrants(crate::test_support::WorkspaceTreeHandle);
impl crate::services::WorkspaceGrants for TreeGrants {
    fn spend(&self, _workspace: &str, grant: &str) -> bool {
        self.0
            .write()
            .workspaces
            .first_mut()
            .unwrap()
            .policy
            .revoke_grant(&tilo_action_policy::GrantId::new(grant))
    }
}

#[tokio::test(flavor = "current_thread")]
async fn an_apps_own_change_of_another_app_waits_for_the_person_until_a_grant_names_it() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let mut services = env.membership.services();
            // Where a grant given once is taken back: the workspace's grants.
            services.workspace_grants = Some(Arc::new(TreeGrants(env.membership.clone())));
            // The app declares that it takes other apps' actions.
            services.app_action_access = Some(Arc::new(|_: &str| {
                crate::app_actions::AppActionAccess {
                    query: false,
                    invoke: true,
                }
            }));
            let rig = Rig::with_services(&env, services).await;
            let mut notes = publish_notes(&rig, &env);
            let app = rig.worker.handle.clone();

            // The app holds no grant to Notes: the call waits for the person, naming the app as
            // who asks and Notes' action as what. Asked of the app by its id, as one app asks
            // another's api.
            let mut clear = call(NOTES_PEER, "notes.notebook", "clear-done", None);
            clear.target = tilo_actions::remote::application_action_target(
                &env.route.cluster_id,
                NOTES,
                "notes.notebook",
                "clear-done",
            );
            let facts = asked(&app_asks(&app, clear.clone()).await);
            assert!(
                matches!(
                    &facts.by,
                    tilo_actions::remote::asked::AskedBy::App { app, .. } if *app == env.route.app_id
                ),
                "{facts:?}"
            );
            assert_eq!(facts.verb, "clear-done");
            assert!(facts.effect.is_some(), "a grant can be given with the answer");
            assert!(notes.try_recv().is_err(), "nothing runs while the person decides");
            // An approve the app sends itself answers nothing.
            let forged = app_asks(&app, approved(clear.clone())).await;
            assert!(!admitted(&forged) && !unconfirmed(&forged), "{forged:?}");
            assert!(notes.try_recv().is_err(), "nothing runs on the app's own word");

            // A grant naming the app, as approving it for good gives, lets it run unasked.
            let granted = {
                use crate::test_support::{Grants as _, KindSet};
                env.membership.write().workspaces[0].allow_app(
                    tilo_action_policy::Grantee::app(env.route.app_id.clone()),
                    NOTES,
                    KindSet::ALL,
                )
            };
            let unasked = app_asks(&app, call(NOTES_PEER, "notes.notebook", "create-page", None)).await;
            assert!(admitted(&unasked), "{unasked:?}");
            notes.try_recv().expect("Notes makes the page");

            // Revoked, as Privacy & Security does, the app waits for the person again.
            assert!(
                env.membership.write().workspaces[0]
                    .policy
                    .revoke_grant(&granted),
                "the grant is revoked"
            );
            let again = app_asks(&app, call(NOTES_PEER, "notes.notebook", "create-page", None)).await;
            assert!(unconfirmed(&again), "{again:?}");
            assert!(notes.try_recv().is_err(), "Notes is handed nothing once revoked");
            rig.stop().await;
        })
        .await;
}

/// A provider of this device that says, of each call it ran, whether that call carried the act the
/// person's device signed for their press.
#[derive(Default)]
struct CarriedActs {
    seen: Mutex<Vec<(&'static str, bool)>>,
}

/// A provider of the pressed app's own, which the device registered as its code: a call of it
/// is a step of the app's action.
const OWN_STEP: &str = "tilo.own-step";
/// A provider registered under the pressed app's id, as a shell link or a device service is,
/// which is not the app's own: whose grants decide it is no word on who owns it.
const UNDER_ITS_ID: &str = "tilo.under-its-id";
/// A provider of another app's, which the pressed action declares no step of.
const OTHER_STEP: &str = "tilo.other-step";

/// The rows a probe provider `provider` publishes: one run of a check.
fn step_rows(provider: &str) -> Vec<tilo_actions::api::PlacedAction> {
    let mut descriptor = published("checks", "run", tilo_actions::ActionKind::Undoable, &[]);
    provider.clone_into(&mut descriptor.resource_kind);
    tilo_actions::remote::admitted::top_level(vec![descriptor])
}

/// A probe provider `$name` answering as `$provider` under `$app`'s grants, noting of each call
/// whether it carried the act.
macro_rules! step_probe {
    ($name:ident, $provider:expr, $app:expr) => {
        struct $name(Arc<CarriedActs>);
        impl tilo_actions::remote::Admits for $name {
            const PROVIDER: &'static str = $provider;
            const APP: &'static str = $app;
            fn rows(&self) -> Vec<tilo_actions::api::PlacedAction> {
                step_rows($provider)
            }
            fn start(
                &self,
                _: &tilo_actions::remote::Caller,
                request: &tilo_actions::remote::InvokeRequest,
                _: &tilo_actions::remote::Admitted,
            ) -> Result<tilo_actions::remote::Pending<tilo_actions::remote::Outcome>, String> {
                let carried = request.signed.is_some();
                self.0.seen.lock().unwrap().push(($provider, carried));
                Ok(tilo_actions::remote::Pending::ready(Ok(
                    tilo_actions::ActionOutput::default(),
                )))
            }
        }
    };
}
step_probe!(OwnStep, OWN_STEP, tilo_app_id::apps::WORD_PROCESSOR);
step_probe!(UnderItsId, UNDER_ITS_ID, tilo_app_id::apps::WORD_PROCESSOR);
step_probe!(OtherStep, OTHER_STEP, NOTES);

/// The call of `provider`'s run, continuing `press`, that code in the language makes by address
/// through the action registry (`actions.call(address: …)`).
fn step_by_address(
    provider: &str,
    press: tilo_actions::InvocationId,
) -> tilo_actions::remote::InvokeRequest {
    let mut step = call(0, "tl:tilo.actions", "call", Some(press));
    tilo_actions::remote::ACTIONS_PROVIDER.clone_into(&mut step.target.provider);
    step.argument = tilo_actions::remote::InvokeArgument::Json(
        serde_json::json!({ "address": format!("{provider}/checks#run"), "arguments": {} })
            .as_object()
            .cloned()
            .unwrap(),
    );
    step
}

/// Whether `answer` refuses the call as one the app may not make.
fn refused_as_not_permitted(answer: &tilo_actions::remote::RemoteActionMessage) -> bool {
    matches!(
        answer,
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status: tilo_actions::remote::ReceiptStatus::Rejected {
                    error: tilo_actions::remote::ActionCallError::NotPermitted
                },
                ..
            }
        )
    )
}

/// A call of `provider`'s run, continuing `press`.
fn step_of(
    provider: &str,
    press: tilo_actions::InvocationId,
) -> tilo_actions::remote::InvokeRequest {
    let mut step = call(0, "checks", "run", Some(press));
    provider.clone_into(&mut step.target.provider);
    step
}

/// The person presses in the app's window on this device, and the device signs the act for the
/// press as it signs a press on a page: the app's window hands the act with the press's call, the
/// frame's own proof having been dropped where it entered, and the broker keeps it. A call the
/// press's action makes of its app's own provider carries the act. None of these does: a call of
/// a provider merely registered under the app's id (as a shell link or a device service is), a
/// call of another app's provider; and a call a step makes in turn, or any call once the press's
/// action ended, is refused before it reaches a provider at all. A step made by address through the action registry, as the language makes it,
/// is the same step: it carries the act and is not asked of the app again.
#[tokio::test(flavor = "current_thread")]
async fn a_press_here_carries_its_act_only_to_the_steps_its_action_takes() {
    tokio::task::LocalSet::new()
        .run_until(async {
            use tilo_actions::remote::press_arguments::PressArguments;
            use tilo_actions::remote::signed_invocation::{PRESS_TEMPLATE, PRESS_TEXTS};
            use tilo_actions::remote::{RemoteActionFrame, RemoteActionMessage};
            let env = Environment::new(true).await;
            let carried = Arc::new(CarriedActs::default());
            let providers = tilo_workspace_service::workspaces::providers::Providers::default();
            let here = tilo_workspace_service::workspaces::providers::Reach::ThisDevice;
            providers.provide_own(
                OWN_STEP,
                tilo_app_id::apps::WORD_PROCESSOR,
                here,
                Arc::new(OwnStep(Arc::clone(&carried))),
            );
            providers.provide(
                UNDER_ITS_ID,
                tilo_app_id::apps::WORD_PROCESSOR,
                here,
                Arc::new(UnderItsId(Arc::clone(&carried))),
            );
            providers.provide(
                OTHER_STEP,
                NOTES,
                here,
                Arc::new(OtherStep(Arc::clone(&carried))),
            );
            let rig = Rig::with_services(
                &env,
                ProcessServices {
                    launcher: Some(Arc::new(PressedOpens {
                        opened: Mutex::new(Vec::new()),
                    })),
                    providers: Some(providers),
                    ..env.membership.services()
                },
            )
            .await;
            rig.state.bind_window_instance_for_test(APP_PEER, WINDOW);
            // The app may call another app's actions on its own, so what decides each call below
            // is only whether it carries her press.
            rig.state
                .set_app_action_access(Arc::new(|_| crate::app_actions::AppActionAccess {
                    query: false,
                    invoke: true,
                }));
            let app = rig.worker.handle.clone();
            // The surface the app's connection publishes: what it is pressed on, and what it
            // says that resource is, which a step of the press is held to.
            let mut open = published(
                "workspace:atlas",
                "open",
                tilo_actions::ActionKind::Undoable,
                &[],
            );
            open.semantic_identity = Some(tilo_actions::ResourceSemanticIdentity {
                kind: "workspace".into(),
                key: "atlas".into(),
            });
            rig.state.publish_surface_for_test(PublishedSurface {
                peer_id: 903,
                app_id: env.route.app_id.clone(),
                route: env.route.clone(),
                actions: vec![open],
                live: true,
            });

            // Her press, and the act this device signed for the call it makes.
            rig.state
                .note_press(crate::collab_app_broker::TEST_LINK, (WINDOW, 7), None);
            let mut pressed = durable_request(id(0xc4d1));
            let template = PressArguments::given(pressed.target.address.clone(), &pressed.argument)
                .expect("the press makes a call");
            let act = tilo_server_protocol::invocation::sign_act_now(
                (&env.route.cluster_id, &env.route.app_id),
                serde_json::Map::from_iter([
                    (
                        PRESS_TEMPLATE.to_owned(),
                        serde_json::to_value(template).unwrap(),
                    ),
                    (PRESS_TEXTS.to_owned(), serde_json::json!({})),
                ]),
                &env.cert,
                &env.key,
                tilo_clock::unix_now_ns(),
            )
            .expect("the device signs its person's press");
            let press = act.signed.statement().invocation;
            pressed.invocation = press;
            pressed.context = Some(tilo_actions::ActionContext {
                signed: Some(Box::new(act.clone())),
                ..tilo_actions::ActionContext::default()
            });
            pressed.signed = Some(Box::new(act.signed.clone()));
            let frame = RemoteActionFrame::new(RemoteActionMessage::Invoke(pressed))
                .pressed(Some(7))
                .encode()
                .unwrap();
            app.remote_action(&frame).await.unwrap();
            let delivered = rig.stream.as_ref().unwrap().read().await.unwrap();
            assert_eq!(delivered.invocation_uuid, *press.0.as_bytes());

            let step = step_of(OWN_STEP, press);
            let child = step.invocation;
            let own = app_asks(&app, step).await;
            assert!(admitted(&own), "{own:?}");
            for provider in [UNDER_ITS_ID, OTHER_STEP] {
                let answer = app_asks(&app, step_of(provider, press)).await;
                assert!(admitted(&answer), "{provider}: {answer:?}");
            }
            assert_eq!(
                *carried.seen.lock().unwrap(),
                [(OWN_STEP, true), (UNDER_ITS_ID, false), (OTHER_STEP, false)],
                "her act goes with the step of the app's own, never with a call of another's"
            );

            // A call the step makes in turn is no step of her press: it continues nothing
            // delivered to the app, and is refused before it reaches anyone.
            let grandchild = app_asks(&app, step_of(OWN_STEP, child)).await;
            assert!(refused_as_not_permitted(&grandchild), "{grandchild:?}");
            // The step by address, as the language calls it, with the app allowed nothing of its
            // own: the yes her press was given covers it, so it runs and carries her act.
            rig.state
                .set_app_action_access(Arc::new(|_| crate::app_actions::AppActionAccess {
                    query: false,
                    invoke: false,
                }));
            let by_address = app_asks(&app, step_by_address(OWN_STEP, press)).await;
            assert!(admitted(&by_address), "{by_address:?}");
            rig.state
                .set_app_action_access(Arc::new(|_| crate::app_actions::AppActionAccess {
                    query: false,
                    invoke: true,
                }));
            // Once the press's action ended, no call made for it carries her act.
            app.update_invocation(
                delivered.id,
                &serde_json::to_string(&tilo_actions::InvocationUpdate::Succeeded {
                    invocation: press,
                    output: tilo_actions::ActionOutput::default(),
                })
                .unwrap(),
            )
            .await
            .unwrap();
            let after = app_asks(&app, step_of(OWN_STEP, press)).await;
            assert!(refused_as_not_permitted(&after), "{after:?}");
            assert_eq!(
                carried.seen.lock().unwrap()[3..],
                [(OWN_STEP, true)],
                "the step by address carried her act; neither a step's own call nor a call once \
                 her press ended reached the provider"
            );
            rig.stop().await;
        })
        .await;
}

/// What an app's action declares as its steps is the app's own word: an invocation it made of
/// itself, with no press behind it, lends none of them the person's standing. Its calls of the
/// other app's action and of the device's provider it declares wait for the person, as the app's
/// own calls do, and reach neither.
#[tokio::test(flavor = "current_thread")]
async fn what_an_app_declares_of_its_own_unpressed_call_is_asked_of_the_person() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let carried = Arc::new(CarriedActs::default());
            let providers = tilo_workspace_service::workspaces::providers::Providers::default();
            providers.provide(
                OTHER_STEP,
                NOTES,
                tilo_workspace_service::workspaces::providers::Reach::ThisDevice,
                Arc::new(OtherStep(Arc::clone(&carried))),
            );
            let rig = Rig::with_services(
                &env,
                ProcessServices {
                    providers: Some(providers),
                    app_action_access: Some(Arc::new(|_: &str| {
                        crate::app_actions::AppActionAccess {
                            query: false,
                            invoke: true,
                        }
                    })),
                    ..env.membership.services()
                },
            )
            .await;
            let mut notes = publish_notes(&rig, &env);
            let mut open = published(
                "workspace:atlas",
                "open",
                tilo_actions::ActionKind::Undoable,
                &[],
            );
            let declares = tilo_actions::ActionEffect::new;
            open.contract.effects = vec![
                declares("908", "notes.notebook", "create-page"),
                declares(OTHER_STEP, "checks", "run"),
            ];
            rig.state.publish_surface_for_test(PublishedSurface {
                peer_id: 903,
                app_id: env.route.app_id.clone(),
                route: env.route.clone(),
                actions: vec![open],
                live: true,
            });
            let app = rig.worker.handle.clone();
            let own = id(0xc4a7);
            invoke(&app, own).await.unwrap();
            rig.delivered_effect(&env, own).await;

            for step in [new_note(Some(own)), step_of(OTHER_STEP, own)] {
                let answer = app_asks(&app, step).await;
                assert!(unconfirmed(&answer), "{answer:?}");
            }
            assert!(notes.try_recv().is_err() && carried.seen.lock().unwrap().is_empty());
            rig.stop().await;
        })
        .await;
}

/// What an app's answer to an asked record is refused with when the device installed no
/// dispatch: the rule that only the person answers, said where the app's call reaches it.
fn answers_no_question(answer: &tilo_actions::remote::RemoteActionMessage) -> bool {
    matches!(
        answer,
        tilo_actions::remote::RemoteActionMessage::Receipt(
            tilo_actions::remote::InvocationReceipt {
                status: tilo_actions::remote::ReceiptStatus::Rejected {
                    error: tilo_actions::remote::ActionCallError::Refused { reason },
                },
                ..
            }
        ) if reason == tilo_actions::remote::asked::CONFIRMED_BY_THE_SYSTEM
    )
}

/// An app's `host.resolve`, sent from its window for the record `record`, continuing `parent`.
fn resolve(
    record: &str,
    parent: Option<tilo_actions::InvocationId>,
) -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        on_behalf_of: parent,
        target: tilo_actions::remote::RemoteActionTarget {
            provider: tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(record, "resolve"),
        },
        argument: tilo_actions::remote::InvokeArgument::Json(serde_json::Map::from_iter([(
            "resolution".to_owned(),
            serde_json::Value::from("approve"),
        )])),
        context: None,
        confirmation: None,
        revision: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// An app answers no question of its own: its `host.resolve` reaches the device's one dispatch,
/// which refuses it at once with what only the person's own shell may answer. It is never kept as
/// a question the person never asked, whether the app calls it inside an invocation or on its own,
/// and whether or not its window named a press.
#[tokio::test(flavor = "current_thread")]
async fn an_apps_answer_to_an_asked_record_is_refused_at_once() {
    use tilo_actions::remote::asked::AskedCalls;

    struct TheDevice {
        answered: std::sync::Mutex<Vec<String>>,
    }

    impl AskedCalls for TheDevice {
        fn resolve(
            &self,
            _caller: &tilo_actions::remote::Caller,
            request: tilo_actions::remote::InvokeRequest,
        ) -> tilo_actions::remote::Pending<
            Result<tilo_actions::remote::InvocationReceipt, tilo_actions::remote::ActionCallError>,
        > {
            self.answered
                .lock()
                .unwrap()
                .push(request.target.address.resource);
            tilo_actions::remote::Pending::ready(Err(
                tilo_actions::remote::ActionCallError::Refused {
                    reason: tilo_actions::remote::asked::CONFIRMED_BY_THE_SYSTEM.to_owned(),
                },
            ))
        }
    }

    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            let app = rig.worker.handle.clone();
            let device = Arc::new(TheDevice {
                answered: std::sync::Mutex::new(Vec::new()),
            });
            rig.state.serve_asked_calls(device.clone());

            // On the app's own, the answer reaches the device's dispatch.
            let alone = app_asks(&app, resolve("asked-record", None)).await;
            assert!(answers_no_question(&alone), "{alone:?}");
            assert_eq!(
                device.answered.lock().unwrap().as_slice(),
                ["asked-record".to_owned()]
            );

            // Naming a press no compositor is open on this device to attest, it is still the
            // device's answer, never a wait: the call is decided at once.
            rig.state.bind_window_instance_for_test(903, 11);
            let unproven = app_asks_pressed(&app, resolve("another-record", None), Some(5)).await;
            assert!(answers_no_question(&unproven), "{unproven:?}");
            assert_eq!(
                device.answered.lock().unwrap().as_slice(),
                ["asked-record".to_owned(), "another-record".to_owned()]
            );
            rig.stop().await;
        })
        .await;
}

/// A press an app's window announces while no compositor is open on this device to attest one is
/// the app's own call: it is answered at once, never waited for until the app's window goes away.
/// What a press's action calls on its way then goes out, and is answered.
#[tokio::test(flavor = "current_thread")]
async fn a_press_no_compositor_can_attest_is_the_apps_own_call() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let env = Environment::new(true).await;
            let rig = Rig::new(&env).await;
            let app = rig.worker.handle.clone();
            // The app's connection is a window of this desktop; no shell link of a compositor is
            // open here, as on a phone whose own session shows it.
            rig.state.bind_window_instance_for_test(903, 11);
            let mut press = call(0, "asked-record", "answer", None);
            press.target.provider = tilo_actions::remote::OWN_PROVIDER.to_owned();
            let answer = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                app_asks_pressed(&app, press, Some(5)),
            )
            .await
            .expect("a press nothing attests is decided, not waited for");
            assert!(
                matches!(
                    answer,
                    tilo_actions::remote::RemoteActionMessage::Receipt(_)
                ),
                "the press is answered as what it is, never left waiting: {answer:?}"
            );
            rig.stop().await;
        })
        .await;
}
