//! A hosted app's calls of another app's action go through the dispatch as child invocations of
//! the invocation being served: the run waits on the answer, and the invocation the broker served
//! is answered when the run ends.

use super::*;

use tilo_actions::remote::{
    ActionCallError, InvocationReceipt, ReceiptStatus, RemoteActionMessage,
};
use tilo_actions::{ActionOutput, InvocationId, InvocationUpdate};

/// An app another one calls: one action, on its own package, answering what it was given.
const CALLEE: &str = r#"app test.callee "Callee"

action add(n: Int) -> Int {
    n
}
"#;

/// An app whose action writes its counter, calls another app's action, and writes again: what
/// it wrote before the call is the run's, and taken back when the run traps after it.
const CALLER: &str = r#"app test.caller "Caller"

use test.callee as callee

type Counter {
    value: Int merge counter
}

root Counter

default view counter for Counter

view counter(c: Counter) {
    row(gap: .related) {
        text("{c.value}")
        button(bump(c)) as bump
    }
}

action bump(c: Counter) -> Int {
    c.value += 1
    c.value
}

action twice(c: Counter) -> Int {
    c.value += 1
    let n = callee.add(2)
    c.value += n
    c.value
}
"#;

const CALLER_APP: &str = "test.caller";
const CALLEE_APP: &str = "test.callee";

/// The caller and the package it uses, compiled from their sources.
fn bundles() -> Bundle {
    let callee = compile(CALLEE, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the callee compiles: {diagnostics:#?}"));
    let client = compile(
        CALLER,
        &tilolang::IdsLock::new(),
        std::slice::from_ref(&callee.meta),
    )
    .unwrap_or_else(|diagnostics| panic!("the caller compiles: {diagnostics:#?}"));
    Bundle::new(&client, std::slice::from_ref(&callee))
}

/// What the caller's counter holds.
fn counter(hosted: &Hosted) -> i64 {
    let host = hosted.instance().host().expect("the runtime");
    let root = host.root_of(CALLER_APP).expect("the caller's root");
    match host
        .runtime()
        .read(&root, "value")
        .expect("the counter reads")
    {
        Value::Int(value) => value,
        other => panic!("the counter's value is {other:?}"),
    }
}

/// The address the caller publishes its action `name` at.
fn published_at(hosted: &Hosted, name: &str) -> tilo_actions::ActionAddress {
    hosted
        .published()
        .iter()
        .find(|action| action.address.action == name)
        .unwrap_or_else(|| panic!("the caller publishes `{name}`"))
        .address
        .clone()
}

/// Every call the instance sent through the dispatch, in order.
fn invokes(sent: &Sent) -> Vec<tilo_actions::remote::InvokeRequest> {
    sent.borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(request),
                ..
            } => Some(request.clone()),
            _ => None,
        })
        .collect()
}

/// The one press the instance sent through the dispatch: the app's call of its own action, which
/// continues nothing.
fn the_press(sent: &Sent) -> tilo_actions::remote::InvokeRequest {
    let presses: Vec<_> = invokes(sent)
        .into_iter()
        .filter(|request| request.target.provider == tilo_actions::remote::OWN_PROVIDER)
        .collect();
    assert_eq!(presses.len(), 1, "one press, one call: {presses:#?}");
    let press = presses.into_iter().next().unwrap();
    assert!(press.on_behalf_of.is_none(), "a press continues nothing");
    press
}

/// The calls the instance made continuing `parent`.
fn children_of(sent: &Sent, parent: InvocationId) -> Vec<tilo_actions::remote::InvokeRequest> {
    invokes(sent)
        .into_iter()
        .filter(|request| request.on_behalf_of == Some(parent))
        .collect()
}

/// The dispatch hands the press `press` of `address` back to the instance as `id`, admitted as
/// the person who pressed.
fn hand_back(inbox: &Inbox, id: u64, press: InvocationId, address: &tilo_actions::ActionAddress) {
    serve(
        inbox,
        id,
        press,
        &(address.resource.clone(), address.action.clone()),
    );
}

/// The caller's instance with a window, the person at it: what its connection sent, and what the
/// test's dispatch hands it.
fn pressed_caller() -> (TilolangProcess, Window, Sent, Inbox) {
    let route = RouteSpec::app(CALLER_APP, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let mut attributes = spec(1, "ada", &route);
    attributes
        .installed
        .insert(CALLEE_APP.to_owned(), String::new());
    let (mut window, sent, inbox) = instance_on(
        &mut host,
        attributes,
        bundles(),
        &route,
        Rc::default(),
        &Rc::default(),
    );
    settle(&mut host, &mut window);
    (host, window, sent, inbox)
}

/// Press the caller's action `name`, as the palette or a menu does.
fn press(host: &mut TilolangProcess, window: &mut Window, name: &str) {
    let address = published_at(super::sole_hosted(&host), name);
    window.invoke_pressed(address);
    settle(host, window);
}

/// What the caller's counter holds, in the instance `host` runs.
fn count(host: &TilolangProcess) -> i64 {
    counter(super::sole_hosted(&host))
}

/// The first node of `tree`, depth first, that `which` picks.
fn find_node<'a>(
    tree: &'a patch::Node,
    which: &dyn Fn(&patch::Node) -> bool,
) -> Option<&'a patch::Node> {
    if which(tree) {
        return Some(tree);
    }
    tree.children
        .iter()
        .find_map(|child| find_node(child, which))
}

tilo_test_env::scenario! {
    fn a_press_is_a_call_of_its_own_run_here_at_once;

    phase a_press_runs_at_once_and_is_answered_once_the_dispatch_hands_it_back;
    {
        let (mut host, mut window, sent, inbox) = pressed_caller();
        press(&mut host, &mut window, "bump");
        assert_eq!(count(&host), 1, "the press ran at once, before the dispatch answered");
        let bump = published_at(super::sole_hosted(&host), "bump");
        let call = the_press(&sent);
        assert_eq!(call.target.address, bump, "the call is of the pressed action");
        assert_eq!(
            call.confirmation, None,
            "a press writes no yes of its own: only the system's confirm view answers an ask"
        );
        assert!(answered(&sent, 21).is_none(), "nothing to answer before it is handed back");

        // The dispatch admitted it as the person and hands it back: the instance answers it with
        // what it did, and does not run it again.
        hand_back(&inbox, 21, call.invocation, &bump);
        settle(&mut host, &mut window);
        assert_eq!(count(&host), 1, "a press runs once");
        match answered(&sent, 21) {
            Some(InvocationUpdate::Succeeded { invocation, output }) => {
                assert_eq!(invocation, call.invocation);
                assert_eq!(output.value, Some(serde_json::json!(1)), "what the action answered");
            }
            other => panic!("the press is answered succeeded: {other:?}"),
        }

        // One press is one step of the person's: their undo takes it back whole.
        window.send(&[ToApp::Undo]);
        settle(&mut host, &mut window);
        assert_eq!(count(&host), 0, "undo takes the press back");
    }

    phase a_call_the_press_makes_continues_it_once_the_dispatch_has_it;
    {
        let (mut host, mut window, sent, inbox) = pressed_caller();
        press(&mut host, &mut window, "twice");
        assert_eq!(count(&host), 1, "what the press wrote before its call is held");
        let call = the_press(&sent);
        assert!(
            children_of(&sent, call.invocation).is_empty(),
            "its call waits until the dispatch has the press it continues"
        );

        let address = published_at(super::sole_hosted(&host), "twice");
        hand_back(&inbox, 22, call.invocation, &address);
        settle(&mut host, &mut window);
        let children = children_of(&sent, call.invocation);
        assert_eq!(children.len(), 1, "the call goes, continuing the press: {children:#?}");
        let child = &children[0];
        assert_eq!(child.target.address.action, "add");
        assert!(answered(&sent, 22).is_none(), "the press waits on its call");

        receipt(&inbox, child.invocation, completed(serde_json::json!(2)));
        settle(&mut host, &mut window);
        assert_eq!(count(&host), 3, "the press went on with the answer");
        match answered(&sent, 22) {
            Some(InvocationUpdate::Succeeded { invocation, .. }) => {
                assert_eq!(invocation, call.invocation, "the press ends with its run");
            }
            other => panic!("the press is answered succeeded: {other:?}"),
        }

        window.send(&[ToApp::Undo]);
        settle(&mut host, &mut window);
        assert_eq!(count(&host), 0, "one undo takes the whole press back");
    }

    phase a_press_the_dispatch_refuses_continues_nothing;
    {
        let (mut host, mut window, sent, inbox) = pressed_caller();
        press(&mut host, &mut window, "twice");
        let call = the_press(&sent);
        receipt(
            &inbox,
            call.invocation,
            ReceiptStatus::Rejected {
                error: ActionCallError::NotPermitted,
            },
        );
        settle(&mut host, &mut window);
        assert!(
            children_of(&sent, call.invocation).is_empty(),
            "nothing goes continuing a press the dispatch refused"
        );
        assert_eq!(count(&host), 0, "the run its call refused takes back what it wrote");
    }

    phase a_control_pressed_in_the_window_is_a_call_too;
    {
        let (mut host, mut window, sent, inbox) = pressed_caller();
        let root = window.root.as_ref().expect("the window shows");
        // The window's one control: the button that runs `bump`.
        let button = find_node(root, &|node| !node.events.is_empty())
            .unwrap_or_else(|| panic!("the window shows the bump button: {root:#?}"))
            .clone();
        let event = button.events.keys().next().expect("the button presses").clone();
        window.send(&[ToApp::Fire {
            level: patch::Level::Root,
            key: button.key,
            event,
            value: None,
            gesture: None,
        }]);
        settle(&mut host, &mut window);
        assert_eq!(count(&host), 1, "the button's press ran at once");
        let call = the_press(&sent);
        assert_eq!(call.target.address.action, "bump");
        hand_back(&inbox, 23, call.invocation, &call.target.address);
        settle(&mut host, &mut window);
        assert_eq!(count(&host), 1, "a press runs once");
        assert!(
            matches!(
                answered(&sent, 23),
                Some(InvocationUpdate::Succeeded { invocation, .. }) if invocation == call.invocation
            ),
            "{:?}",
            answered(&sent, 23)
        );
    }
}

/// The address the caller publishes `twice` at.
fn twice(hosted: &Hosted) -> (String, String) {
    let action = hosted
        .published()
        .iter()
        .find(|action| action.address.action == "twice")
        .expect("the caller publishes `twice`");
    (
        action.address.resource.clone(),
        action.address.action.clone(),
    )
}

/// Deliver the broker's invocation `id` of the action `address` to the instance.
fn serve(inbox: &Inbox, id: u64, invocation: InvocationId, address: &(String, String)) {
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id,
        invocation,
        resource: address.0.clone(),
        action: address.1.clone(),
        argument: None,
        actor: tilo_actions::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        context: None,
    });
}

/// Answer the child call `invocation` as the dispatch would.
fn receipt(inbox: &Inbox, invocation: InvocationId, status: ReceiptStatus) {
    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: RemoteActionMessage::Receipt(InvocationReceipt { invocation, status }),
    });
}

/// The child call the instance sent, as the dispatch reads it from what crossed its connection.
fn child_sent(sent: &Sent) -> Option<tilo_actions::remote::InvokeRequest> {
    sent.borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            // A place the app asks the system to show is no call its code made.
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(request),
                ..
            } if request.target.address.action != collab_types::app_actions::OPEN => {
                Some(request.clone())
            }
            _ => None,
        })
}

/// The answer the instance gave the broker for the invocation delivered as `id`.
fn answered(sent: &Sent, id: u64) -> Option<InvocationUpdate> {
    sent.borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::UpdateInvocation {
                id: answered,
                update,
            } if *answered == id => Some(update.clone()),
            _ => None,
        })
}

/// The completed answer of a call answering `value`.
fn completed(value: serde_json::Value) -> ReceiptStatus {
    ReceiptStatus::Completed {
        output: ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        },
    }
}

tilo_test_env::scenario! {
    fn a_child_call_waits_on_the_dispatch_and_its_answer_ends_the_served_invocation;

    phase a_call_that_needs_a_yes_waits_until_the_person_answers_and_then_answers_the_served_invocation;
    {
        let route = RouteSpec::app(CALLER_APP, uuid::Uuid::new_v4());
        let mut host = TilolangProcess::new(wake());
        let mut attributes = spec(1, "ada", &route).showing(Shows::Nothing);
        attributes.installed.insert(CALLEE_APP.to_owned(), String::new());
        let (mut window, sent, inbox) = instance_on(
            &mut host,
            attributes,
            bundles(),
            &route,
            Rc::default(),
            &Rc::default(),
        );
        settle(&mut host, &mut window);
        let address = twice(super::sole_hosted(&host));
        let served = InvocationId::new();

        // The broker delivers the caller's action: the app's code writes, calls the other app,
        // and waits for its answer.
        serve(&inbox, 7, served, &address);
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the call went through the dispatch");
        assert!(
            child.on_behalf_of == Some(served),
            "the call continues the served invocation: {child:?}"
        );
        assert_eq!(
            counter(super::sole_hosted(&host)),
            1,
            "what it wrote before the call is held, not published"
        );
        assert!(
            answered(&sent, 7).is_none(),
            "the served invocation waits on the call"
        );

        // The dispatch asks the person: the call stays open and the run keeps waiting.
        receipt(
            &inbox,
            child.invocation,
            ReceiptStatus::Rejected {
                error: ActionCallError::ConfirmationRequired(Box::default()),
            },
        );
        settle(&mut host, &mut window);
        assert!(
            answered(&sent, 7).is_none(),
            "an asked call is still open: nothing answers the served invocation"
        );

        // They allow it: the run goes on, writes again, and the served invocation is answered.
        receipt(&inbox, child.invocation, completed(serde_json::json!(2)));
        settle(&mut host, &mut window);
        assert_eq!(
            counter(super::sole_hosted(&host)),
            3,
            "the run went on with the answer and added it"
        );
        match answered(&sent, 7) {
            Some(InvocationUpdate::Succeeded { invocation, .. }) => {
                assert_eq!(invocation, served, "the served invocation is answered");
            }
            other => panic!("the served invocation is answered succeeded: {other:?}"),
        }
        assert!(
            super::sole_hosted(&host)
                .store()
                .open_runs()
                .is_empty(),
            "nothing waits once the run ended"
        );
    }

    phase a_declined_call_ends_the_run_and_takes_back_what_it_wrote;
    {
        let route = RouteSpec::app(CALLER_APP, uuid::Uuid::new_v4());
        let mut host = TilolangProcess::new(wake());
        let mut attributes = spec(1, "ada", &route).showing(Shows::Nothing);
        attributes.installed.insert(CALLEE_APP.to_owned(), String::new());
        let (mut window, sent, inbox) = instance_on(
            &mut host,
            attributes,
            bundles(),
            &route,
            Rc::default(),
            &Rc::default(),
        );
        settle(&mut host, &mut window);
        let address = twice(super::sole_hosted(&host));
        let served = InvocationId::new();
        serve(&inbox, 8, served, &address);
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the call went through the dispatch");
        assert_eq!(counter(super::sole_hosted(&host)), 1);

        // The dispatch refuses the call: the app's code traps after the call, and what the run
        // wrote before it is taken back.
        receipt(
            &inbox,
            child.invocation,
            ReceiptStatus::Rejected {
                error: ActionCallError::NotPermitted,
            },
        );
        settle(&mut host, &mut window);
        assert_eq!(
            counter(super::sole_hosted(&host)),
            0,
            "what the run wrote before the call is taken back"
        );
        assert!(
            matches!(answered(&sent, 8), Some(InvocationUpdate::Failed { .. })),
            "the served invocation is answered failed: {:?}",
            answered(&sent, 8)
        );
    }

    phase a_host_starting_over_the_stores_runs_ends_them_a_failure;
    {
        let route = RouteSpec::app(CALLER_APP, uuid::Uuid::new_v4());
        let bus = Rc::default();
        let mut host = TilolangProcess::new(wake());
        let mut attributes = spec(1, "ada", &route).showing(Shows::Nothing);
        attributes.installed.insert(CALLEE_APP.to_owned(), String::new());
        let (mut window, sent, inbox) = instance_on(
            &mut host,
            attributes.clone(),
            bundles(),
            &route,
            Rc::default(),
            &bus,
        );
        settle(&mut host, &mut window);
        let address = twice(super::sole_hosted(&host));
        let served = InvocationId::new();
        serve(&inbox, 9, served, &address);
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the call went through the dispatch");
        assert_eq!(counter(super::sole_hosted(&host)), 1);
        // The store keeps the waiting run: it is what a host starting over it waits on.
        let store = super::sole_hosted(&host).store().clone();
        assert_eq!(store.open_runs().len(), 1, "the run waits on its call");
        drop(host);

        // A host starts over the store: the run left waiting cannot be answered (the invocation
        // the call went out as died with the host, and what the run held went with it), so it is
        // ended with the failure that is true of it rather than left waiting for ever.
        let mut restarted = TilolangProcess::new(wake());
        let (mut window, sent, inbox) =
            instance_with_store(&mut restarted, attributes, bundles(), &route, &bus, store);
        settle(&mut restarted, &mut window);
        let restarted_instance = super::sole_hosted(&restarted);
        assert_eq!(
            restarted_instance.store().open_runs().len(),
            0,
            "the run left waiting is ended, not left waiting"
        );
        // The invocation the run served ends with it, where the person sees it, saying why.
        let ended = answered(&sent, 9).expect("the served invocation is answered");
        let InvocationUpdate::Failed { invocation, error } = ended else {
            panic!("the served invocation ends failed: {ended:?}");
        };
        assert_eq!(invocation, served, "the invocation the run served is the one that ends");
        assert!(
            error.message.contains("stopped when its app restarted"),
            "{}",
            error.message
        );
        // An answer to the call arrives late: nobody waits on it any more, and nothing runs.
        receipt(&inbox, child.invocation, completed(serde_json::json!(2)));
        settle(&mut restarted, &mut window);
        assert_eq!(
            counter(super::sole_hosted(&restarted)),
            0,
            "a failed run's writes are taken back, and nothing of it went on"
        );
    }
}

/// [`instance_on`] over a store the test already holds: a host starting over what an earlier
/// one left waiting.
fn instance_with_store(
    host: &mut TilolangProcess,
    attributes: Spec,
    bundle: Bundle,
    route: &RouteSpec,
    bus: &Rc<Bus>,
    store: ResourceStore,
) -> (Window, Sent, Inbox) {
    let broker = Broker::on(bus, route.clone(), &attributes.person);
    let (sent, inbox) = (broker.sent(), broker.inbox());
    let mut manager = CollaborationManager::with_peer_transport(broker);
    assert!(manager.send(CollabRequest::Hello {
        app_id: route.app_id.clone(),
        cluster_id: route.cluster_id,
        record: route.document.clone(),
        resource_type: None,
        handle: Some(attributes.person.clone()),
    }));
    let _ = manager.poll();
    let connection = Connection::new(manager).expect("the connection joined its route");
    let (ours, theirs) = Channel::pair().unwrap();
    let watched = ours.as_fd().try_clone_to_owned().unwrap();
    let hosted = Hosted::new(
        bus.launched(route, attributes, &bundle),
        connection,
        (store, tilolang_process::hosted::memory_content()),
        Arc::new(bundle),
        &tilolang_process::hosted::Kept::default(),
        Box::new(ChannelTransport::new(ours).unwrap()),
        (&Rc::new(Phrases::new("en-US")), host.formats()),
        wake(),
    );
    host.add(hosted, Some(watched));
    let window = Window::over(ChannelTransport::new(theirs).unwrap());
    (window, sent, inbox)
}

/// An app whose answer drafts a message and sends it: the send reaches outside, so the person is
/// asked first, and what they read is the draft the answer wrote.
const ANSWERS: &str = r#"app test.answers "Answers"

type Draft {
    to: Text
    subject: Text
    body: Text
    key: Text
    sent: Bool = false
}

type Box {
    drafts: Collection<Draft>
}

root Box

default view box for Box

view box(b: Box) {
    text("{b.drafts.len()}")
}

action send(d: Draft) (shows: [(d.to, .addresses), d.subject, (d.body, .long), (d.key, .secret)]) {
    d.sent = true
    outside("post", (d.to, d.subject, d.body))
}

action answer(b: Box, to: Text, body: Text) -> Draft {
    let d = b.drafts.insert(Draft(to: to, subject: "Re: lunch", body: body, key: "s3cret"))
    send(d)
    d
}

action draft(b: Box, to: Text, body: Text) -> Draft {
    b.drafts.insert(Draft(to: to, subject: "Re: lunch", body: body, key: "s3cret"))
}

/// Answers with a draft and keeps a copy of it on the mail server: what it does outside the
/// workspace is queued, and Undo cannot take that back, so its press asks.
destructive action answer_for_good(b: Box, to: Text, body: Text) -> Draft {
    let d = b.drafts.insert(Draft(to: to, subject: "Re: lunch", body: body, key: "s3cret"))
    outside("imap.save_draft", (to, body))
    d
}
"#;

const ANSWERS_APP: &str = "test.answers";

/// The drafts the answers app holds, each by whether it went.
fn drafts(hosted: &Hosted) -> Vec<bool> {
    let host = hosted.instance().host().expect("the runtime");
    let runtime = host.runtime();
    let root = host.root_of(ANSWERS_APP).expect("the app's root");
    let Value::List(drafts) = runtime.read(&root, "drafts").expect("the drafts read") else {
        panic!("drafts is a list");
    };
    drafts
        .into_iter()
        .map(|draft| {
            let Value::Ref(at) = draft else {
                panic!("a draft is a record: {draft:?}");
            };
            runtime.read(&at.target, "sent").expect("sent reads") == Value::Bool(true)
        })
        .collect()
}

/// What is behind a call the dispatch delivers as `ada`.
#[derive(Clone, Copy)]
enum Behind {
    /// Neither her press nor her yes: her plain call.
    Nothing,
    /// Her yes on the system's confirm, as the dispatch admits a call again once she answered
    /// its asked record.
    Approved,
    /// Her press on the system's own surfaces (the palette's row), as the dispatch attested it.
    Pressed,
}

/// Deliver the broker's invocation `id` of `action` on `resource`, with `arguments`, as `ada`,
/// with `behind` behind it.
fn deliver(
    inbox: &Inbox,
    id: u64,
    invocation: InvocationId,
    (resource, action): (String, String),
    (arguments, behind): (&serde_json::Value, Behind),
) {
    let context = match behind {
        Behind::Nothing => None,
        Behind::Approved => {
            let record = tilo_actions::remote::asked::RecordRef {
                workspace: "workspace".to_owned(),
                record: format!("asked/{invocation:?}"),
                device: None,
            };
            Some(Box::new(tilo_actions::ActionContext {
                approval: Some(tilo_actions::remote::asked::Approval::new(record, None)),
                ..tilo_actions::ActionContext::default()
            }))
        }
        Behind::Pressed => Some(Box::new(tilo_actions::ActionContext {
            pressed: true,
            ..tilo_actions::ActionContext::default()
        })),
    };
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id,
        invocation,
        resource,
        action,
        argument: Some(format!(
            "{}{arguments}",
            tilo_actions::ARGUMENTS_JSON_PREFIX
        )),
        actor: tilo_actions::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        context,
    });
}

/// The answers app running for `ada`, with the address it publishes `answer` at.
fn answers() -> (TilolangProcess, Window, Sent, Inbox, (String, String)) {
    answers_from(ANSWERS)
}

// Keep queued effects observable without a provider settling them during the test.
fn held_answers() -> (TilolangProcess, Window, Sent, Inbox, (String, String)) {
    answers_from(&ANSWERS.replace(
        r#"outside("post", (d.to, d.subject, d.body))"#,
        r#"outside("post", (d.to, d.subject, d.body), at: Time("2099-01-01T00:00:00Z"))"#,
    ))
}

fn answers_from(source: &str) -> (TilolangProcess, Window, Sent, Inbox, (String, String)) {
    let compiled = compile(source, &tilolang::IdsLock::new(), &[])
        .unwrap_or_else(|diagnostics| panic!("the app compiles: {diagnostics:#?}"));
    let route = RouteSpec::app(ANSWERS_APP, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let attributes = spec(1, "ada", &route).showing(Shows::Nothing);
    let (mut window, sent, inbox) = instance_on(
        &mut host,
        attributes,
        Bundle::new(&compiled, &[]),
        &route,
        Rc::default(),
        &Rc::default(),
    );
    settle(&mut host, &mut window);
    let answer = super::sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.address.action == "answer")
        .map(|action| {
            (
                action.address.resource.clone(),
                action.address.action.clone(),
            )
        })
        .expect("the app publishes `answer`");
    (host, window, sent, inbox, answer)
}

tilo_test_env::scenario! {
    fn an_asked_call_of_the_apps_own_action_shows_what_its_run_drafted;

    phase allowed_the_send_runs_once_without_asking_again;
    {
        // Ada's plain call of `answer`, delivered by the dispatch with neither her press nor
        // her yes behind it: it covers `answer` alone, so the send its code makes asks her.
        let (mut host, mut window, sent, inbox, answer) = answers();
        let served = InvocationId::new();
        deliver(
            &inbox,
            7,
            served,
            answer,
            (
                &serde_json::json!({ "to": "bo@example.org", "body": "Noon works" }),
                Behind::Nothing,
            ),
        );
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the send went through the dispatch");
        // Nobody pressed the run that makes it: the call asks her itself.
        assert!(child.on_behalf_of == Some(served) && child.asks, "{child:?}");
        let facts = child.context.as_ref().map(|context| context.shows.clone());
        assert_eq!(
            facts,
            Some(vec![
                tilo_actions::remote::asked::Fact::new("To", "bo@example.org"),
                tilo_actions::remote::asked::Fact::new("Subject", "Re: lunch"),
                tilo_actions::remote::asked::Fact::new("Body", "Noon works"),
                tilo_actions::remote::asked::Fact::new("Key", ""),
            ]),
            "the card reads the draft the answer wrote, and never the secret"
        );
        assert_eq!(drafts(super::sole_hosted(&host)), [false]);

        // The dispatch asks the person, who allows it: it delivers the send again with her yes,
        // and the app runs it as the answer it was given, without asking again.
        receipt(
            &inbox,
            child.invocation,
            ReceiptStatus::Rejected {
                error: ActionCallError::ConfirmationRequired(Box::default()),
            },
        );
        settle(&mut host, &mut window);
        let tilo_actions::remote::InvokeArgument::Json(arguments) = child.argument.clone() else {
            panic!("the send's arguments are named: {:?}", child.argument);
        };
        deliver(
            &inbox,
            8,
            child.invocation,
            (
                child.target.address.resource.clone(),
                child.target.address.action.clone(),
            ),
            (&serde_json::Value::Object(arguments), Behind::Approved),
        );
        settle(&mut host, &mut window);
        assert!(
            matches!(answered(&sent, 8), Some(InvocationUpdate::Succeeded { .. })),
            "the allowed send runs: {:?}",
            answered(&sent, 8)
        );
        assert_eq!(
            child_sent(&sent).map(|again| again.invocation),
            Some(child.invocation),
            "nobody is asked again"
        );
        assert_eq!(drafts(super::sole_hosted(&host)), [true]);
        receipt(&inbox, child.invocation, completed(serde_json::Value::Null));
        settle(&mut host, &mut window);
        assert!(
            matches!(answered(&sent, 7), Some(InvocationUpdate::Succeeded { .. })),
            "the answer is answered once its send went: {:?}",
            answered(&sent, 7)
        );
        assert_eq!(drafts(super::sole_hosted(&host)), [true], "the committed answer stays sent");
    }

    phase approved_the_answer_runs_its_send_on_the_same_yes;
    {
        // Ada approved `answer` itself on the system's confirm, as it was shown to her: the run
        // is the one she answered, so the send its own code makes runs on that yes.
        let (mut host, mut window, sent, inbox, answer) = answers();
        deliver(
            &inbox,
            7,
            InvocationId::new(),
            answer,
            (
                &serde_json::json!({ "to": "bo@example.org", "body": "Noon works" }),
                Behind::Approved,
            ),
        );
        settle(&mut host, &mut window);
        assert!(
            child_sent(&sent).is_none(),
            "nobody is asked again about the send"
        );
        assert!(
            matches!(answered(&sent, 7), Some(InvocationUpdate::Succeeded { .. })),
            "the approved answer runs to its end: {:?}",
            answered(&sent, 7)
        );
        assert_eq!(drafts(super::sole_hosted(&host)), [true], "the draft went");
    }

    phase a_pressed_call_that_reaches_outside_asks_the_person;
    {
        // Ada picked `answer` in the system's palette with a press the dispatch attested. Its
        // send leaves the workspace, which nothing takes back, so its effect is destructive and
        // her press is no yes to it: the run hands the call it was given back to the dispatch,
        // on behalf of her pick, asking her. (A press of a call that destroys nothing is its
        // own answer, and its run hands nothing back.) Once she says yes, the send runs on it,
        // asked no more.
        let (mut host, mut window, sent, inbox, answer) = answers();
        let picked = InvocationId::new();
        let arguments = serde_json::json!({ "to": "bo@example.org", "body": "Noon works" });
        deliver(&inbox, 8, picked, answer.clone(), (&arguments, Behind::Pressed));
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the call went through the dispatch");
        assert!(child.on_behalf_of == Some(picked) && child.asks, "{child:?}");
        assert_eq!(child.target.address.action, answer.1, "{child:?}");
        deliver(&inbox, 9, child.invocation, answer, (&arguments, Behind::Approved));
        settle(&mut host, &mut window);
        assert!(
            matches!(answered(&sent, 9), Some(InvocationUpdate::Succeeded { .. })),
            "her yes runs the answer and its send: {:?}",
            answered(&sent, 9)
        );
        assert_eq!(
            child_sent(&sent).map(|again| again.invocation),
            Some(child.invocation),
            "nobody is asked about the send"
        );
        assert_eq!(drafts(super::sole_hosted(&host)), [true], "the draft went");
        receipt(&inbox, child.invocation, completed(serde_json::Value::Null));
        settle(&mut host, &mut window);
        assert!(
            matches!(answered(&sent, 8), Some(InvocationUpdate::Succeeded { .. })),
            "the picked answer runs to its end: {:?}",
            answered(&sent, 8)
        );
    }

    phase a_pressed_call_that_stays_here_runs_without_asking;
    {
        // Ada picked `draft`, which writes a draft here and destroys nothing, with a press the
        // dispatch attested. Her press is her answer: it runs at once, and nothing goes back to
        // the dispatch to ask her.
        let (mut host, mut window, sent, inbox, _) = answers();
        let draft = super::sole_hosted(&host)
            .published()
            .iter()
            .find(|action| action.address.action == "draft")
            .map(|action| (action.address.resource.clone(), action.address.action.clone()))
            .expect("the app publishes `draft`");
        let picked = InvocationId::new();
        let arguments = serde_json::json!({ "to": "bo@example.org", "body": "Noon works" });
        deliver(&inbox, 8, picked, draft, (&arguments, Behind::Pressed));
        settle(&mut host, &mut window);
        assert!(
            child_sent(&sent).is_none(),
            "nothing is handed back to ask her: {:?}",
            child_sent(&sent)
        );
        assert!(
            matches!(answered(&sent, 8), Some(InvocationUpdate::Succeeded { .. })),
            "her press runs it: {:?}",
            answered(&sent, 8)
        );
        assert_eq!(drafts(super::sole_hosted(&host)), [false], "the draft stands");
    }

    phase a_pressed_call_of_a_destructive_action_asks;
    {
        // Ada picked `answer_for_good`, which its app marks destructive and which keeps a copy
        // on the mail server: Undo cannot take that back, so a press of it asks even though she
        // pressed it. The call it hands back to the dispatch asks her itself.
        let (mut host, mut window, sent, inbox, answer) = answers();
        let for_good = super::sole_hosted(&host)
            .published()
            .iter()
            .find(|action| action.address.action.starts_with("answer") && action.address.action != answer.1)
            .map(|action| (action.address.resource.clone(), action.address.action.clone()))
            .expect("the app publishes `answer_for_good`");
        let picked = InvocationId::new();
        let arguments = serde_json::json!({ "to": "bo@example.org", "body": "Noon works" });
        deliver(&inbox, 8, picked, for_good.clone(), (&arguments, Behind::Pressed));
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the call went through the dispatch");
        assert!(child.on_behalf_of == Some(picked) && child.asks, "{child:?}");
        assert_eq!(child.target.address.action, for_good.1, "{child:?}");
    }

    phase declined_the_answer_ends_and_its_draft_is_taken_back;
    {
        // Ada's plain call again: the send asks her, and she says no.
        let (mut host, mut window, sent, inbox, answer) = answers();
        deliver(
            &inbox,
            9,
            InvocationId::new(),
            answer,
            (
                &serde_json::json!({ "to": "bo@example.org", "body": "Noon works" }),
                Behind::Nothing,
            ),
        );
        settle(&mut host, &mut window);
        let child = child_sent(&sent).expect("the send went through the dispatch");
        assert_eq!(drafts(super::sole_hosted(&host)), [false]);
        receipt(
            &inbox,
            child.invocation,
            ReceiptStatus::Rejected {
                error: ActionCallError::ConfirmationRequired(Box::default()),
            },
        );
        settle(&mut host, &mut window);

        // The person declines, and the dispatch ends the call so: the whole run is refused, and
        // the draft it wrote is gone.
        receipt(
            &inbox,
            child.invocation,
            ReceiptStatus::Cancelled {
                message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
            },
        );
        settle(&mut host, &mut window);
        assert!(
            drafts(super::sole_hosted(&host)).is_empty(),
            "declining takes the draft back"
        );
        assert!(
            matches!(answered(&sent, 9), Some(InvocationUpdate::Failed { .. })),
            "the answer is refused: {:?}",
            answered(&sent, 9)
        );
    }
}

/// A package a workspace's host keeps for a person, as the device hands it to an app: the one
/// resource the committed package declares, published at the address its kind names.
fn host_kept(file: &str, app: &str, title: &str) -> tilo_actions::remote::ProvidedPackage {
    use tilo_actions::remote::{ProvidedPackage, ProvidedResource};
    let surface = tilolang_tilo::catalogue::parse_surfaces(file)
        .unwrap_or_else(|why| panic!("{app} reads: {why}"))
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("{app} publishes a resource"));
    let address = surface.kind.clone();
    ProvidedPackage {
        app: app.to_owned(),
        title: title.to_owned(),
        resources: vec![ProvidedResource { address, surface }],
    }
}

/// An app that signs an account in again through the package the workspace's host keeps, which
/// offers the verb without a receiver.
const RENEWING_APP: &str = "test.renewing";

const RENEWING: &str = r#"app test.renewing "Renewing"

use tilo.accounts as accounts

type Counter {
    value: Int merge counter
}

root Counter

default view counter for Counter

view counter(c: Counter) {
    row(gap: .related) {
        text("{c.value}")
    }
}

action renew(c: Counter) -> Int {
    c.value += 1
    accounts.reconnect(account: "ada")
    c.value
}
"#;

/// The device's accounts package, and the app that uses it compiled against it.
fn renewing() -> (Bundle, Vec<tilo_actions::remote::ProvidedPackage>) {
    let accounts = host_kept(
        include_str!("../../../../core/workspace-records/accounts-package.json"),
        "tilo.accounts",
        "Connected accounts",
    );
    let (meta, _) = tilolang_tilo::catalogue::provided(&accounts);
    let compiled = compile(
        RENEWING,
        &tilolang::IdsLock::new(),
        std::slice::from_ref(&meta),
    )
    .unwrap_or_else(|diagnostics| panic!("the app compiles: {diagnostics:#?}"));
    (Bundle::new(&compiled, &[]), vec![accounts])
}

/// An app that uses `tilo.accounts` is named that package twice: its own `use` compiles it as
/// the platform's, and the device's providers publish it beside them. It reaches the runtime
/// once, so the window draws rather than being refused on the duplicate declaration.
#[test]
fn an_app_using_accounts_through_both_paths_opens() {
    let route = RouteSpec::app(RENEWING_APP, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let mut attributes = spec(1, "ada", &route).showing(Shows::View);
    let (bundle, provided) = renewing();
    attributes.provided = provided;
    let (mut window, _sent, _inbox) = instance_on(
        &mut host,
        attributes,
        bundle,
        &route,
        Rc::default(),
        &Rc::default(),
    );
    settle(&mut host, &mut window);
    let hosted = super::sole_hosted(&host);
    let instance = hosted.instance();
    assert!(
        instance.refused().is_none(),
        "the accounts package loads once: {:?}",
        instance.refused()
    );
    let drawn = instance.host().expect("the window's host opened");
    assert!(
        drawn.runtime().holds_app("tilo.accounts"),
        "the accounts package reached the runtime"
    );
}

tilo_test_env::scenario! {
    fn a_receiverless_package_verb_is_a_call_on_the_root_resource;

    // USER REQUIREMENT: an app calls the accounts' `reconnect` without a receiver, and the call
    // the dispatch records names the provider, the root resource and the action, so history,
    // permissions and undo name the record it changed.
    phase a_verb_the_package_offers_alone_is_recorded_on_the_root_its_package_names;
    {
        let route = RouteSpec::app(RENEWING_APP, uuid::Uuid::new_v4());
        let mut host = TilolangProcess::new(wake());
        let mut attributes = spec(1, "ada", &route).showing(Shows::Nothing);
        let (bundle, provided) = renewing();
        attributes.provided = provided;
        let (mut window, sent, inbox) = instance_on(
            &mut host,
            attributes,
            bundle,
            &route,
            Rc::default(),
            &Rc::default(),
        );
        settle(&mut host, &mut window);
        let address = published_at(super::sole_hosted(&host), "renew");
        let served = InvocationId::new();
        serve(&inbox, 9, served, &(address.resource, address.action));
        settle(&mut host, &mut window);

        let child = child_sent(&sent).expect("the call went through the dispatch");
        assert_eq!(
            child.on_behalf_of,
            Some(served),
            "the call continues the invocation being served: {child:?}"
        );
        let (workspace, app) = tilo_actions::remote::application_provider(&child.target.provider)
            .unwrap_or_else(|| panic!("the call names the app it is for: {child:?}"));
        assert_eq!(app, "tilo.accounts", "the provider the record names");
        assert_eq!(
            workspace,
            route.cluster_id.to_string(),
            "in the workspace the app is in"
        );
        assert_eq!(
            child.target.address,
            tilo_actions::ActionAddress::new("accounts", "reconnect"),
            "the package's root resource and its verb, not the app's own document: {child:?}"
        );
    }
}

#[test]
fn only_the_waited_call_can_fill_a_pending_item() {
    use tilolang_tilo::runtime::store::Store as _;
    let (mut host, mut window, sent, inbox, answer) = held_answers();
    deliver(
        &inbox,
        31,
        InvocationId::new(),
        answer,
        (
            &serde_json::json!({"to":"bo@example.org","body":"Lunch"}),
            Behind::Nothing,
        ),
    );
    settle(&mut host, &mut window);
    let child = child_sent(&sent).expect("waiting for the child");
    let tilo_actions::remote::InvokeArgument::Json(args) = child.argument.clone() else {
        panic!("named arguments")
    };
    let deliver_child = |id, call| {
        deliver(
            &inbox,
            id,
            call,
            (
                child.target.address.resource.clone(),
                child.target.address.action.clone(),
            ),
            (&serde_json::Value::Object(args.clone()), Behind::Approved),
        );
    };
    let store = super::sole_hosted(&host).store().clone();
    deliver_child(32, InvocationId::new());
    settle(&mut host, &mut window);
    assert!(
        matches!(answered(&sent, 32), Some(InvocationUpdate::Failed { .. })),
        "independent call: {:?}",
        answered(&sent, 32)
    );
    assert_eq!(drafts(super::sole_hosted(&host)), [false]);
    assert!(store.pending_effects().is_empty());
    deliver_child(33, child.invocation);
    settle(&mut host, &mut window);
    assert!(
        matches!(
            answered(&sent, 33),
            Some(InvocationUpdate::Succeeded { .. })
        ),
        "nested call: {:?}",
        answered(&sent, 33)
    );
    assert_eq!(drafts(super::sole_hosted(&host)), [true]);
    assert!(store.pending_effects().is_empty());
    deliver_child(34, child.invocation);
    settle(&mut host, &mut window);
    assert!(
        matches!(answered(&sent, 34), Some(InvocationUpdate::Failed { .. })),
        "duplicate: {:?}",
        answered(&sent, 34)
    );
    assert!(store.pending_effects().is_empty());
    receipt(
        &inbox,
        child.invocation,
        ReceiptStatus::Cancelled {
            message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
        },
    );
    settle(&mut host, &mut window);
    assert!(drafts(super::sole_hosted(&host)).is_empty());
    assert!(store.pending_effects().is_empty());
    receipt(&inbox, child.invocation, completed(serde_json::Value::Null));
    settle(&mut host, &mut window);
    assert!(drafts(super::sole_hosted(&host)).is_empty());
    assert!(store.pending_effects().is_empty());
    assert!(store.open_runs().is_empty());
}

#[test]
fn a_receipt_for_one_call_cannot_release_another_items_effect() {
    use tilolang_tilo::runtime::store::Store as _;
    let (mut host, mut window, sent, inbox, answer) = held_answers();
    let start = |id, body, behind| {
        deliver(
            &inbox,
            id,
            InvocationId::new(),
            answer.clone(),
            (
                &serde_json::json!({"to":"bo@example.org","body":body}),
                behind,
            ),
        );
    };
    let store = super::sole_hosted(&host).store().clone();
    start(40, "Earlier", Behind::Approved);
    settle(&mut host, &mut window);
    let earlier = store.pending_effects();
    assert_eq!(earlier.len(), 1);
    start(41, "First", Behind::Nothing);
    settle(&mut host, &mut window);
    let first = child_sent(&sent).expect("first child");
    start(42, "Second", Behind::Nothing);
    settle(&mut host, &mut window);
    let second = child_sent(&sent).expect("second child");
    assert_ne!(first.invocation, second.invocation);
    let tilo_actions::remote::InvokeArgument::Json(args) = second.argument.clone() else {
        panic!("named arguments")
    };
    let deliver_child = |id, call| {
        deliver(
            &inbox,
            id,
            call,
            (
                second.target.address.resource.clone(),
                second.target.address.action.clone(),
            ),
            (&serde_json::Value::Object(args.clone()), Behind::Approved),
        );
    };
    deliver_child(43, first.invocation);
    settle(&mut host, &mut window);
    assert!(matches!(
        answered(&sent, 43),
        Some(InvocationUpdate::Failed { .. })
    ));
    deliver_child(44, second.invocation);
    settle(&mut host, &mut window);
    assert!(matches!(
        answered(&sent, 44),
        Some(InvocationUpdate::Succeeded { .. })
    ));
    assert_eq!(store.pending_effects(), earlier);
    receipt(
        &inbox,
        first.invocation,
        ReceiptStatus::Cancelled {
            message: Some(tilo_actions::remote::asked::DECLINED.to_owned()),
        },
    );
    settle(&mut host, &mut window);
    assert_eq!(store.pending_effects(), earlier);
    receipt(
        &inbox,
        second.invocation,
        completed(serde_json::Value::Null),
    );
    settle(&mut host, &mut window);
    assert!(matches!(
        answered(&sent, 42),
        Some(InvocationUpdate::Succeeded { .. })
    ));
    assert_eq!(drafts(super::sole_hosted(&host)), [true, true]);
    let after = store.pending_effects();
    assert_eq!(after.len(), 2);
    assert!(after.contains(&earlier[0]));
    assert!(
        after
            .iter()
            .any(|effect| effect.payload.to_string().contains("Second"))
    );
    receipt(&inbox, first.invocation, completed(serde_json::Value::Null));
    settle(&mut host, &mut window);
    assert_eq!(store.pending_effects(), after);
}
