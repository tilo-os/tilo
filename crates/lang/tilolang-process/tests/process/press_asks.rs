//! A press of a control in a window an app's instance serves is the app's own step: the window
//! tells the app the control fired, the app runs it, and an action whose press waits for the
//! person's yes leaves the press open on that yes, which the shell asks them. The window runs
//! none of it with a session of its own.

use super::*;

const SENDER: &str = "so.tilo.lang.sender";

/// A draft whose one button sends it away: nothing in the workspace takes a send back, so the
/// press waits for the person's yes first.
const SENDER_SOURCE: &str = r#"app so.tilo.lang.sender "Sender" (icon: .send, category: .utility)

/// A draft the person sends away.
type Draft {
    sent: Int merge counter
}

root Draft

default view draft for Draft

/// Sends the draft away: it reaches a service outside the workspace, so nothing takes it back and
/// the press waits for the person's yes first.
destructive action deliver(d: Draft) (icon: .send, label: "Send") {
    outside("post", d.sent)
    d.sent += 1
}

view draft(d: Draft) {
    std.page(d) {
        section("Draft") {
            ui.Text("{d.sent}")
        }
        button(deliver(d)) as send
    }
}
"#;

fn sender() -> Bundle {
    let compiled = compile(SENDER_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the sender package compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

const EFFECT: &str = "so.tilo.lang.effect";

/// A log whose one button marks it: a plain effect press, which asks nobody and runs at once.
const EFFECT_SOURCE: &str = r#"app so.tilo.lang.effect "Effect"

type Log {
    count: Int merge counter
}

root Log

default view log for Log

/// Marks the log.
action mark(l: Log) (icon: .check, label: "Mark") {
    l.count += 1
}

view log(l: Log) {
    std.page(l) {
        section("Log") {
            ui.Text("{l.count}")
        }
        button(mark(l)) as mark
    }
}
"#;

fn effect_app() -> Bundle {
    let compiled = compile(EFFECT_SOURCE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the effect package compiles: {diagnostics:?}"));
    Bundle::new(&compiled, [])
}

/// The log's count, as the instance keeps it.
fn effect_count(host: &TilolangProcess) -> i64 {
    let hosted = host.instances().next().expect("the app runs");
    let instance = hosted.instance();
    let host = instance.host().unwrap();
    let root = host.root_of(EFFECT).unwrap();
    match host.runtime().read(&root, "count").unwrap() {
        Value::Int(value) => value,
        other => panic!("the log's count is {other:?}"),
    }
}

/// Press the window's one button, as a person does, and answer the invocation the press began.
fn press_only_button(
    host: &mut TilolangProcess,
    window: &mut Window,
    sent: &Sent,
) -> tilo_actions::InvocationId {
    settle(host, window);
    let (key, event) = {
        let root = window.root.as_ref().expect("the window shows the log");
        root.of_kind("ui.Button")
            .into_iter()
            .find_map(|button| {
                button
                    .events
                    .keys()
                    .next()
                    .map(|event| (button.key.clone(), event.clone()))
            })
            .expect("the Mark button is drawn, with the press it runs")
    };
    tilo_ui_base::press::note(7);
    window.send(&[
        ToApp::Pressed(Some(7)),
        ToApp::Fire {
            level: Level::Root,
            key,
            event,
            value: None,
            gesture: None,
        },
    ]);
    settle(host, window);
    assert_eq!(window.took, 1, "the instance took the press");
    announce(sent)
}

/// Press the draft's Send control in its window, as a person does: the window tells the app the
/// control fired, and the app makes it a call of its own. The invocation the press began.
fn press_send(
    host: &mut TilolangProcess,
    window: &mut Window,
    sent: &Sent,
) -> tilo_actions::InvocationId {
    settle(host, window);
    let (key, event) = {
        let root = window.root.as_ref().expect("the window shows the draft");
        root.of_kind("ui.Button")
            .into_iter()
            .find_map(|button| {
                button
                    .events
                    .keys()
                    .next()
                    .map(|event| (button.key.clone(), event.clone()))
            })
            .expect("the Send button is drawn, with the press it runs")
    };
    // The serial is the person's press, which the window sends before what it runs.
    tilo_ui_base::press::note(7);
    window.send(&[
        ToApp::Pressed(Some(7)),
        ToApp::Fire {
            level: Level::Root,
            key,
            event,
            value: None,
            gesture: None,
        },
    ]);
    settle(host, window);
    assert_eq!(window.took, 1, "the instance took the press");
    assert_eq!(sent_count(host), 0, "nothing ran before the person's yes");
    assert!(
        host.instances().next().unwrap().waits_on_calls(),
        "the press waits on the person's yes"
    );
    announce(sent)
}

/// The calls `sent` carries, each as the app made it.
fn invokes(sent: &Sent) -> Vec<tilo_actions::remote::InvokeRequest> {
    sent.borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
                ..
            } => Some(invoke.clone()),
            _ => None,
        })
        .collect()
}

/// The invocation the press announced itself under (`OWN_PROVIDER`): the app's call of its own
/// action that its window's press made.
fn announce(sent: &Sent) -> tilo_actions::InvocationId {
    invokes(sent)
        .into_iter()
        .find(|invoke| invoke.target.provider == tilo_actions::remote::OWN_PROVIDER)
        .map(|invoke| invoke.invocation)
        .expect("the press announced itself to the dispatch")
}

/// The call the press makes of itself, which asks the person: it continues the press and is the
/// one the dispatch keeps as the asked record.
fn asking_call(
    sent: &Sent,
    press: tilo_actions::InvocationId,
) -> tilo_actions::remote::InvokeRequest {
    invokes(sent)
        .into_iter()
        .find(|invoke| invoke.on_behalf_of == Some(press))
        .expect("the press makes a call of itself that asks")
}

/// Deliver `invocation` of `address` to the instance through `inbox`, as the dispatch does for the
/// invoker `person`.
fn deliver(
    inbox: &Inbox,
    id: u64,
    invocation: tilo_actions::InvocationId,
    address: &tilo_actions::ActionAddress,
    person: &str,
) {
    deliver_as(
        inbox,
        id,
        invocation,
        address,
        tilo_actions::MemberId::person(person).into(),
        None,
    );
}

/// Answer the call `invocation` as the dispatch does once it ended: its update, as the app follows
/// it.
fn ended(
    inbox: &Inbox,
    invocation: tilo_actions::InvocationId,
    update: tilo_actions::InvocationUpdate,
) {
    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: tilo_actions::remote::RemoteActionMessage::Update {
            invocation,
            state: Some(tilo_actions::remote::InvocationState::new(
                invocation, update,
            )),
            correlation: None,
        },
    });
}

/// The update `sent` says the invocation `id` ended as, when it did.
fn answer_of(sent: &Sent, id: u64) -> Option<tilo_actions::InvocationUpdate> {
    sent.borrow().iter().find_map(|request| match request {
        CollabRequest::UpdateInvocation { id: ended, update } if *ended == id => {
            Some(update.clone())
        }
        _ => None,
    })
}

/// The draft's `sent` count, as the instance keeps it.
fn sent_count(host: &TilolangProcess) -> i64 {
    let hosted = host.instances().next().expect("the app runs");
    let instance = hosted.instance();
    let host = instance.host().unwrap();
    let root = host.root_of(SENDER).unwrap();
    match host.runtime().read(&root, "sent").unwrap() {
        Value::Int(value) => value,
        other => panic!("the draft's sent count is {other:?}"),
    }
}

tilo_test_env::scenario! {
    fn a_press_in_a_hosted_window_reaches_the_app_and_waits_for_the_persons_yes;

    phase the_window_tells_the_app_the_control_fired_and_it_asks_the_person;
    {
        let (mut host, mut window, sent, _inbox, _route) = running_app("ada", SENDER, sender());
        let press = press_send(&mut host, &mut window, &sent);
        assert!(
            invokes(&sent)
                .iter()
                .any(|invoke| invoke.invocation == press
                    && invoke.target.provider == tilo_actions::remote::OWN_PROVIDER),
            "the press announced itself as the app's own call"
        );
        assert_eq!(
            sent_count(&host),
            0,
            "nothing ran before the person's yes (sent {:?}, notices {:?})",
            sent.borrow(),
            window.notices,
        );
        tilo_ui_base::press::forget();
    }
}

tilo_test_env::scenario! {
    fn a_persons_yes_runs_the_press_and_its_result_shows;

    phase the_press_hands_back_the_call_it_made_asks_and_their_yes_runs_it;
    {
        let (mut host, mut window, sent, inbox, _route) = running_app("ada", SENDER, sender());
        let press = press_send(&mut host, &mut window, &sent);

        // The dispatch admits the press (the person's press is the yes it runs on) and hands it
        // back to the app, which already ran it: the app answers how it came out and sends the
        // call it made of itself, held until then.
        let announce = invokes(&sent)
            .into_iter()
            .find(|invoke| invoke.invocation == press)
            .expect("the press was announced");
        deliver(&inbox, 7, press, &announce.target.address, "ada");
        settle(&mut host, &mut window);

        let asking = asking_call(&sent, press);
        assert!(
            asking.target.provider != tilo_actions::remote::OWN_PROVIDER,
            "the call the press makes goes to the app, not its own connection: {:?}",
            asking.target
        );
        assert_eq!(
            sent_count(&host),
            0,
            "the call asks the person, and nothing runs until they answer"
        );
        assert!(
            host.instances().next().unwrap().waits_on_calls(),
            "the press waits on the call it made"
        );

        // The person answered yes: the dispatch admits the call again and delivers it to the app,
        // which runs the action the press named.
        let child = asking.invocation;
        deliver(&inbox, 8, child, &asking.target.address, "ada");
        settle(&mut host, &mut window);
        assert_eq!(
            sent_count(&host),
            1,
            "the person's yes ran the press (notices {:?})",
            window.notices
        );
        assert!(
            window
                .root
                .as_ref()
                .expect("the window shows the draft")
                .of_kind("ui.Text")
                .iter()
                .any(|text| {
                    text.props
                        .values()
                        .any(|value| *value == patch::Value::Text("1".into()))
                }),
            "the draft's sent count shows what the press did"
        );

        // The dispatch follows the call to its end, and the app answers the press with it.
        ended(
            &inbox,
            child,
            tilo_actions::InvocationUpdate::Succeeded {
                invocation: child,
                output: tilo_actions::ActionOutput::default(),
            },
        );
        settle(&mut host, &mut window);
        assert!(
            matches!(
                answer_of(&sent, 7),
                Some(tilo_actions::InvocationUpdate::Succeeded { .. })
            ),
            "the press is answered with the call's success: {:?}",
            answer_of(&sent, 7)
        );
        tilo_ui_base::press::forget();
    }
}

tilo_test_env::scenario! {
    fn a_persons_no_refuses_the_press_in_words_and_runs_nothing;

    phase the_no_ends_the_call_and_the_app_answers_the_press_with_it;
    {
        let (mut host, mut window, sent, inbox, _route) = running_app("ada", SENDER, sender());
        let press = press_send(&mut host, &mut window, &sent);
        let announce = invokes(&sent)
            .into_iter()
            .find(|invoke| invoke.invocation == press)
            .expect("the press was announced");
        deliver(&inbox, 7, press, &announce.target.address, "ada");
        settle(&mut host, &mut window);
        let child = asking_call(&sent, press).invocation;

        ended(
            &inbox,
            child,
            tilo_actions::InvocationUpdate::Cancelled {
                invocation: child,
                message: Some("The person did not allow it".to_owned()),
            },
        );
        settle(&mut host, &mut window);
        assert_eq!(sent_count(&host), 0, "nothing ran on the person's no");
        match answer_of(&sent, 7) {
            Some(tilo_actions::InvocationUpdate::Cancelled { message, .. }) => assert_eq!(
                message.as_deref(),
                Some("The person did not allow it"),
                "the press is refused in the person's words"
            ),
            other => panic!("the press is refused, not answered as a success: {other:?}"),
        }
        tilo_ui_base::press::forget();
    }
}

/// The call a person's device signs on a page for the press of `act` in a window of `app` in
/// `workspace`, as the page's window carries it to the instance: the act is the call's argument,
/// and its invocation is the one the press runs under.
fn signed_page_press(
    (workspace, app): (&str, &str),
    act: serde_json::Map<String, serde_json::Value>,
) -> tilo_actions::remote::SignedCall {
    use tilo_actions::remote::signed_invocation::InvocationStatement;
    use tilo_actions::remote::{
        InvokeArgument, InvokeRequest, RemoteActionTarget, SignedCall, SignedInvocation,
    };
    let mut request = InvokeRequest {
        asks: false,
        target: RemoteActionTarget {
            provider: app.to_owned(),
            address: tilo_actions::ActionAddress::new(app, "act"),
        },
        argument: InvokeArgument::Json(act),
        invocation: tilo_actions::InvocationId::new(),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let statement =
        InvocationStatement::of(workspace, &request, tilo_clock::unix_now_ns(), [5; 32]);
    request.signed = Some(Box::new(SignedInvocation::new(
        statement,
        [0; 64],
        Vec::new(),
    )));
    SignedCall::of(&request).expect("a signed request is the call its writes keep")
}

tilo_test_env::scenario! {
    fn a_press_the_device_attested_on_a_page_writes_under_the_call_the_person_signed;

    phase the_press_keeps_the_signed_call_so_the_change_is_made_for_the_person;
    {
        let (mut host, mut window, sent, _inbox, route) = running_app("ada", EFFECT, effect_app());
        settle(&mut host, &mut window);
        let (key, event) = {
            let root = window.root.as_ref().expect("the window shows the log");
            root.of_kind("ui.Button")
                .into_iter()
                .find_map(|button| {
                    button
                        .events
                        .keys()
                        .next()
                        .map(|event| (button.key.clone(), event.clone()))
                })
                .expect("the Mark button is drawn, with the press it runs")
        };
        // The page's window hands the instance the act the person's browser signed, and the
        // serial of the press the device attested for it, around the control firing.
        let act =
            serde_json::json!({"id": 1, "target": null, "action": "activate", "call": "c0ffee"});
        let call = signed_page_press(
            (&route.cluster_id.to_string(), EFFECT),
            act.as_object().expect("an act is an object").clone(),
        );
        let invocation = call.signed.statement().invocation;
        tilo_ui_base::press::note(7);
        window.send(&[
            ToApp::Serving {
                call: serde_json::to_vec(&call).expect("a call writes"),
                invoker: Some(writer("ada")),
            },
            ToApp::Pressed(Some(7)),
            ToApp::Fire {
                level: Level::Root,
                key,
                event,
                value: None,
                gesture: None,
            },
        ]);
        settle(&mut host, &mut window);
        assert_eq!(effect_count(&host), 1, "the press ran");
        assert_eq!(
            announce(&sent),
            invocation,
            "the press runs as the call the person signed, never as a call of its own"
        );
        // What the press wrote keeps that call: a device that keeps the record for the workspace
        // admits the change as one made for the caller who signed it, never as this device's own.
        let written: Vec<(String, bool)> = sent
            .borrow()
            .iter()
            .filter_map(|request| {
                let command =
                    command_of(request).filter(collab_types::store::wire::Command::writes)?;
                let stamp = stamp_of(&command)?;
                Some((
                    stamp.invocation.clone(),
                    stamp.signed.as_ref().is_some_and(|kept| {
                        kept.signed.statement().invocation == invocation
                    }),
                ))
            })
            .collect();
        assert!(
            written
                .iter()
                .any(|(kept, signed)| *kept == invocation.0.to_string() && *signed),
            "the press's write keeps the call the person signed: {written:?}"
        );
        tilo_ui_base::press::forget();
    }
}

tilo_test_env::scenario! {
    fn a_plain_effect_press_runs_with_no_ask;

    phase the_press_runs_at_once_and_answers_without_asking;
    {
        let (mut host, mut window, sent, inbox, _route) = running_app("ada", EFFECT, effect_app());
        let press = press_only_button(&mut host, &mut window, &sent);
        assert_eq!(
            effect_count(&host),
            1,
            "the plain effect press ran at once, with nobody asked"
        );
        // It makes no call of itself, so nothing waits for the person's yes.
        assert!(
            invokes(&sent)
                .iter()
                .all(|invoke| invoke.on_behalf_of.is_none()),
            "the press makes no call that asks: {:?}",
            invokes(&sent)
        );
        // The dispatch hands the press back: the app answers how it came out, as a success.
        let announcement = invokes(&sent)
            .into_iter()
            .find(|invoke| invoke.invocation == press)
            .expect("the press was announced");
        deliver(&inbox, 6, press, &announcement.target.address, "ada");
        settle(&mut host, &mut window);
        assert!(
            matches!(
                answer_of(&sent, 6),
                Some(tilo_actions::InvocationUpdate::Succeeded { .. })
            ),
            "the press answers with what it did, not a wait: {:?}",
            answer_of(&sent, 6)
        );
        tilo_ui_base::press::forget();
    }
}
