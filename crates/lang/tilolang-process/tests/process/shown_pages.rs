//! What a window draws through its view (`show`) is published: the resource is in the surface the
//! window offers callers while it draws it, its own actions with it, and it is removed when the
//! window stops drawing it or closes — so an agent never reaches an action on what a person can no
//! longer see.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use tilolang_process::testing::Sent;

use super::*;

/// The test's window runs on the instance's thread. Answer the synchronous page call here,
/// while delivering each request over the patch channel for the receiving window to inspect.
pub(super) struct Engine {
    transport: ChannelTransport,
    answer: Option<Vec<u8>>,
}

impl Engine {
    pub(super) fn over(transport: ChannelTransport) -> Self {
        Self {
            transport,
            answer: None,
        }
    }
}

impl patch::Transport for Engine {
    fn send(&mut self, batch: Vec<u8>) -> Result<(), tilo_render_protocol::WireError> {
        for message in patch::decode_batch::<ToUi>(&batch)? {
            if let ToUi::Page { request_id, .. } | ToUi::PageFor { request_id, .. } = message {
                self.answer = Some(patch::encode_batch(&[ToApp::PageAnswer {
                    request_id,
                    answer: br#"{"ok":true,"outline":"A line on this page"}"#.to_vec(),
                }])?);
            }
        }
        self.transport.send(batch)
    }

    fn recv(&mut self) -> Result<Option<Vec<u8>>, tilo_render_protocol::WireError> {
        if let Some(answer) = self.answer.take() {
            return Ok(Some(answer));
        }
        self.transport.recv()
    }

    fn waits_for_room(&self) -> bool {
        self.transport.waits_for_room()
    }
}

/// The resources the window published to the workspace, by the id the app publishes: every
/// surface delta applied in order, as the broker holds them.
fn published(sent: &Sent) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for request in sent.borrow().iter() {
        if let CollabRequest::PublishActionSurface { delta } = request {
            if delta.reset {
                out.clear();
            }
            for resource in &delta.resources {
                out.insert(resource.resource.clone());
            }
            for removed in &delta.removed {
                out.remove(removed);
            }
        }
    }
    out
}

/// The items published under the app's root (`tl:<app>:root-…`), by the ids the app publishes.
fn items_under(sent: &Sent, app: &str) -> Vec<String> {
    let root = format!("tl:{app}:root-");
    published(sent)
        .into_iter()
        .filter(|id| id.starts_with(&root) && id.contains('/'))
        .collect()
}

/// The one button of the window whose words are `label`: its key, and the event a press fires.
fn button(window: &Window, label: &str) -> (String, String) {
    fn visit<'a>(node: &'a patch::Node, label: &str, out: &mut Vec<&'a patch::Node>) {
        if node.kind == "ui.Button"
            && node
                .props
                .get("label")
                .is_some_and(|value| matches!(value, patch::Value::Text(text) if text == label))
        {
            out.push(node);
        }
        for child in &node.children {
            visit(child, label, out);
        }
    }
    let mut found = Vec::new();
    visit(
        window.root.as_ref().expect("the window shows"),
        label,
        &mut found,
    );
    let pressed = found
        .first()
        .unwrap_or_else(|| panic!("the window shows {label}"));
    let event = pressed
        .events
        .keys()
        .next()
        .expect("the button fires")
        .clone();
    (pressed.key.clone(), event)
}

/// Press the window's button `label`, as a person does.
fn press(host: &mut TilolangProcess, window: &mut Window, label: &str) {
    let (key, event) = button(window, label);
    window.fire(key, event);
    settle(host, window);
}

#[test]
fn an_item_a_view_draws_through_show_is_published_while_drawn_and_let_go_when_it_is_not() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/window/shown");
    let (app, bundle) = shipped(&fixture);
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    eprintln!(
        "DEBUG drawn shown_resources {:?}",
        super::sole_hosted(&host).instance().shown_resources()
    );
    assert_eq!(
        items_under(&sent, &app).len(),
        1,
        "the item the view draws is in the surface the window offers: {:?}",
        published(&sent)
    );
    // Put it away: the view stops drawing it, and the resource leaves the surface.
    press(&mut host, &mut window, "Put it away");
    assert!(
        items_under(&sent, &app).is_empty(),
        "an item no longer drawn is no longer published: {:?}",
        published(&sent)
    );
    // Bring it back: it comes with the drawing.
    press(&mut host, &mut window, "Bring it back");
    assert_eq!(
        items_under(&sent, &app).len(),
        1,
        "drawn again, it is published again: {:?}",
        published(&sent)
    );
}

/// A record a control the view draws acts on is shown by that control: the window publishes the
/// record with its own actions while it draws it, though the view shows no page of it. A press at
/// the control runs that action on that record, so the dispatch must be offered it.
#[test]
fn a_record_a_drawn_control_acts_on_is_published_with_its_action() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/window/drawn");
    let (app, bundle) = shipped(&fixture);
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    let item = items_under(&sent, &app)
        .into_iter()
        .next()
        .unwrap_or_else(|| {
            panic!(
                "the record the drawn control acts on is in the surface the window offers: {:?}",
                published(&sent)
            )
        });
    let hosted = super::sole_hosted(&host);
    let offered: Vec<&ui::tilo_actions::ActionAddress> = hosted
        .published()
        .iter()
        .map(|descriptor| &descriptor.address)
        .filter(|address| address.resource == item)
        .collect();
    assert!(
        offered.iter().any(|address| address.action == "touch"),
        "the record the drawn control acts on offers the action its press runs, by its own \
         address: {offered:?}"
    );
}

#[test]
fn a_shown_resources_row_is_still_a_call_the_workspace_may_refuse() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/window/shown");
    let (app, bundle) = shipped(&fixture);
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    let item = items_under(&sent, &app)
        .into_iter()
        .next()
        .expect("the item the view draws is published");
    let resource = item
        .strip_prefix(&format!("tl:{app}:"))
        .expect("a published id names its app")
        .to_owned();
    // Published or not, a call is admitted as any call is: this action the workspace does not
    // allow answers with its reason and runs nothing.
    window.send(&[ToApp::Invoke {
        address: tilo_actions::ActionAddress::new(&resource, "secret"),
        argument: None,
        by: tilo_render_protocol::patch::InvokedBy::Pressed(1),
    }]);
    settle(&mut host, &mut window);
    assert!(
        window
            .notices
            .iter()
            .any(|words| format!("{words:?}").contains("secret")),
        "the call on a shown resource the workspace does not allow is refused, and runs nothing: {:?}",
        window.notices
    );
}

#[test]
fn the_page_a_browser_window_draws_is_published_until_the_window_closes() {
    let directory = Rc::new(RefCell::new(tilolang_process::testing::Directory::default()));
    let (app, bundle) = shipped(&shipped_dir().join("browser"));
    let (mut host, mut window, sent, _inbox, _route) = running_with("ada", &app, bundle, directory);
    settle(&mut host, &mut window);
    assert_eq!(
        window.page_calls.first().map(String::as_str),
        Some("sign_ins")
    );
    assert!(
        !items_under(&sent, &app).is_empty(),
        "the page the browser window draws is in the surface it offers, with its actions: {:?}",
        published(&sent)
    );
    // The window closes: the instance ends with it, so the page and the surface it published go
    // with it, and nothing is left for an agent to call.
    drop(window);
    host.turn();
    assert!(
        host.is_empty(),
        "the page's provider ends with its window, and nothing is left to call"
    );
}

#[test]
fn a_page_action_cannot_be_taken_by_an_idle_catalogue() {
    let (_, bundle) = shipped(&shipped_dir().join("browser"));
    let surfaces = tilolang_tilo::surface::package_surfaces(
        &bundle.meta,
        &tilolang_tilo::runtime::SourceWords,
    );
    for verb in [
        "new_page",
        "new_private_page",
        "new_related_page",
        "open_link",
        "go",
        "open_from_page",
        "open_account",
        "read_page",
    ] {
        assert!(
            surfaces
                .iter()
                .any(|surface| surface.shows.iter().any(|name| name == verb)),
            "{verb} needs a window even when a catalogue is running"
        );
    }
}

#[test]
fn the_browser_delivers_each_agents_own_page_actor_and_verified_origin() {
    let (app, bundle) = shipped(&shipped_dir().join("browser"));
    let (mut host, mut window, sent, inbox, _) = running_with(ADA, &app, bundle, Rc::default());
    settle(&mut host, &mut window);
    let page = sole_hosted(&host).instance().page_resource().unwrap();
    for name in [
        "read_page",
        "read_page_changes",
        "read_page_fields",
        "read_page_record",
    ] {
        let read = sole_hosted(&host)
            .published()
            .iter()
            .find(|action| action.address.resource == page && action.address.action == name)
            .expect("a published page reading");
        assert_eq!(read.contract.kind, tilo_actions::ActionKind::Read, "{name}");
    }
    let read = tilo_actions::ActionAddress::new(page, "read_page_changes");
    let laptop = tilo_actions::InvokerDevice::certified([0x31; 32], "Laptop");
    for (id, name, device) in [
        (1, "writer", Some(laptop)),
        (2, "reviewer", None),
        (3, "writer", None),
    ] {
        let (actor, mut context) = agent_step(name, ADA);
        context.as_mut().unwrap().invoker.as_mut().unwrap().device = device.clone();
        deliver_as(
            &inbox,
            id,
            tilo_actions::InvocationId::new(),
            &read,
            actor.clone(),
            context,
        );
        settle(&mut host, &mut window);
        assert!(matches!(
            answered(&sent, id),
            Some(tilo_actions::InvocationUpdate::Succeeded { .. })
        ));
        let by = window
            .page_invokers
            .iter()
            .rev()
            .find(|by| by.actor.agent_id().is_some())
            .unwrap();
        assert_eq!(by.actor, actor);
        assert_eq!(by.device, device.map(|from| (from.id, from.name)));
        assert_eq!(by.access, patch::PageAccess::Inspect);
        assert!(!by.local_owner);
    }
}

/// Raise the departure through the window's own prompt handling and keep
/// the exact invocation that now waits for its person's answer.
fn held_departure(
    host: &TilolangProcess,
    prompts: &mut tilolang_process::page_prompts::PagePrompts,
    workspace: &str,
    app: &str,
    page: &str,
) -> tilo_actions::remote::InvokeRequest {
    use tilo_actions::remote::{InvocationReceipt, ReceiptStatus, RemoteActionMessage};
    use tilolang_process::page_prompts::Answered;
    let mut raised = Vec::new();
    let question = serde_json::json!({
        "raised":"departure", "id":42, "facts":{
            "origin":"https://example.test", "method":"POST", "leaving":"Save this revision"
        }
    });
    assert!(prompts.take(
        question.to_string().as_bytes(),
        (workspace, app, Some(page)),
        |request| {
            raised.push(request);
            true
        },
        |_| panic!("the question was raised"),
    ));
    let Ok(
        [
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(request),
                ..
            },
        ],
    ) = <[_; 1]>::try_from(raised)
    else {
        panic!("the page asks once");
    };
    assert!(request.asks);
    let address = &request.target.address;
    assert_eq!(address.resource, page);
    assert_eq!(address.action, "let_leave");
    assert!(
        sole_hosted(host)
            .published()
            .iter()
            .any(|offered| &offered.address == address)
    );
    assert_eq!(request.argument.as_object().unwrap()["id"], 42);
    let waiting = RemoteActionMessage::Receipt(InvocationReceipt {
        invocation: request.invocation,
        status: ReceiptStatus::Accepted,
    });
    assert!(
        matches!(prompts.answered(&waiting), Some(Answered::Goes(id)) if id == request.invocation)
    );
    request
}

#[test]
fn only_the_approved_page_question_reaches_the_engine_on_the_agents_call() {
    use tilo_actions::remote::InvokeArgument;
    use tilo_actions::remote::asked::{Approval, RecordRef};
    use tilolang_process::page_prompts::PagePrompts;
    let (app, bundle) = shipped(&shipped_dir().join("browser"));
    let (mut host, mut window, sent, inbox, route) = running_with(ADA, &app, bundle, Rc::default());
    settle(&mut host, &mut window);
    let page = sole_hosted(&host).instance().page_resource().unwrap();
    let workspace = route.cluster_id.to_string();
    let mut prompts = PagePrompts::default();
    let request = held_departure(&host, &mut prompts, &workspace, &app, &page);
    // The person can leave the question open over several turns. Approval is carried
    // on the named call's actual delivery alone, in the broker's typed argument slot.
    for _ in 0..3 {
        host.turn();
    }
    let raw =
        serde_json::json!({"op":"answer_held_request","ask_id":42,"allow":true,"local_owner":true});
    let mut arguments = serde_json::Map::new();
    arguments.insert("request".into(), raw.to_string().into());
    let raw = InvokeArgument::Json(arguments);
    for (id, verb, argument, approved, valid_origin) in [
        (1, "ask_page", &raw, true, true),
        (2, "let_leave", &request.argument, false, true),
        (3, "let_leave", &request.argument, true, false),
        (4, "let_leave", &request.argument, true, true),
    ] {
        let (actor, mut context) = agent_step("reader", ADA);
        let facts = context.as_mut().unwrap();
        let mut device = tilo_actions::InvokerDevice::certified([0x31; 32], "Tablet");
        if !valid_origin {
            device.id.clear();
        }
        facts.invoker.as_mut().unwrap().device = Some(device);
        let invocation = if id == 4 {
            request.invocation
        } else {
            tilo_actions::InvocationId::new()
        };
        if approved {
            facts.approval = Some(Approval::new(
                RecordRef {
                    workspace: workspace.clone(),
                    record: format!("tilo.invocations/{}", invocation.0),
                    device: None,
                },
                None,
            ));
        }
        inbox.borrow_mut().push_back(CollabEvent::Invocation {
            role: None,
            id,
            invocation,
            resource: page.clone(),
            action: verb.into(),
            argument: argument.to_slot(),
            actor,
            context,
        });
        settle(&mut host, &mut window);
        assert_eq!(
            window
                .page_calls
                .iter()
                .filter(|op| *op == "answer_held_request")
                .count(),
            usize::from(id == 4),
            "question {id} on {verb}: {:?}",
            answered(&sent, id)
        );
    }
    assert_succeeded(&answered(&sent, 4).unwrap(), "the signed-off departure ran");
    let remote = window
        .page_invokers
        .iter()
        .find(|by| by.actor.agent_id().is_some())
        .unwrap();
    assert!(!remote.local_owner);
    assert_eq!(remote.access, patch::PageAccess::AnswerPrompt);
    assert_eq!(remote.device.as_ref().unwrap().1, "Tablet");
}

/// A page reader whose nested action uses a reply from a different app as
/// its request. The reply cannot make a suspended read into a write.
fn suspended_reader() -> Bundle {
    let service = compile(
        r#"app test.provider "Provider"
action command() -> Text { "response" }
"#,
        &tilolang::IdsLock::new(),
        &[],
    )
    .unwrap();
    let client = compile(
        r#"app test.reader "Reader" (
    engine: "tilo-runtime/2026.10.23-chromium",
    document: desk.sheets,
)
use test.provider as source
type Sheet (readers: author here) { title: Text }
type Desk { sheets: Collection<Sheet> }
root desk: Desk
primary action blank(d: Desk) -> Sheet {
    d.sheets.insert(Sheet(title: "Blank"))
}
action perform(s: Sheet, command: Text) -> Text uses page {
    page.call(command)
}
action preview(s: Sheet) -> Text uses page {
    let command = source.command()
    perform(s, command)
}
default view desk_view for Desk
default view content for Sheet
view desk_view(d: Desk) {
    state current: Option<Sheet> = .none kept
    on show(s: Sheet): set(current, .some(s))
    stack {
        if let s = current { show(s) }
    }
}
view content(s: Sheet) { ui.Text(s.title) }
"#,
        &tilolang::IdsLock::new(),
        std::slice::from_ref(&service.meta),
    )
    .unwrap();
    Bundle::new(&client, &[service])
}

#[test]
fn a_suspended_page_read_keeps_its_ceiling_through_a_nested_action() {
    use tilo_actions::remote::{InvocationReceipt, ReceiptStatus, RemoteActionMessage};
    use tilo_actions::{ActionKind, ActionOutput, InvocationId};
    let route = RouteSpec::app("test.reader", uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let mut attributes = spec(1, ADA, &route);
    attributes
        .installed
        .insert("test.provider".to_owned(), String::new());
    let (mut window, sent, inbox) = instance_on(
        &mut host,
        attributes,
        suspended_reader(),
        &route,
        Rc::default(),
        &Rc::default(),
    );
    settle(&mut host, &mut window);
    let read = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.address.action == "preview")
        .unwrap();
    assert_eq!(read.contract.kind, ActionKind::Read);
    let invocation = InvocationId::new();
    let (actor, mut context) = agent_step("reviewer", ADA);
    let device = tilo_actions::InvokerDevice::certified([0x34; 32], "Desk");
    let facts = context.as_mut().unwrap();
    facts.invoker.as_mut().unwrap().device = Some(device.clone());
    facts.kind = Some(ActionKind::Read);
    deliver_as(
        &inbox,
        36,
        invocation,
        &read.address,
        actor.clone(),
        context,
    );
    settle(&mut host, &mut window);
    assert!(answered(&sent, 36).is_none());
    let child = sent
        .borrow()
        .iter()
        .find_map(|request| match request {
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(child),
                ..
            } if child.on_behalf_of == Some(invocation) => Some(child.invocation),
            _ => None,
        })
        .expect("the action is waiting for its child");
    let command =
        serde_json::json!({"op":"fill","text":"sample","element":"d1e1","access":"operate"});
    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: RemoteActionMessage::Receipt(InvocationReceipt {
            invocation: child,
            status: ReceiptStatus::Completed {
                output: ActionOutput {
                    value: Some(command.to_string().into()),
                    resources: vec![],
                },
            },
        }),
    });
    settle(&mut host, &mut window);
    // This fixture observes the patch before the real window's typed
    // operation check, which refuses a fill under this exact ceiling.
    assert_eq!(window.page_calls.last().map(String::as_str), Some("fill"));
    let held = window.page_invokers.last().expect("the invocation resumed");
    assert_eq!(held.actor, actor);
    assert_eq!(held.device, Some((device.id, device.name)));
    assert_eq!(held.access, patch::PageAccess::Inspect);
}

#[test]
fn a_private_page_and_an_agents_read_reach_only_their_own_window() {
    let (app, bundle) = shipped(&shipped_dir().join("browser"));
    let bus = Rc::new(Bus::default());
    let (mut host, mut reader, sent, inbox, route) =
        running_on(ADA, &app, bundle.clone(), Rc::default(), &bus);
    settle(&mut host, &mut reader);
    let first = sole_hosted(&host).instance().page_resource().unwrap();
    let create = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.address.action == "new_private_page")
        .unwrap()
        .address
        .clone();
    reader.invoke_pressed(create);
    settle(&mut host, &mut reader);
    assert_eq!(reader.beside.len(), 1, "one press creates one tab");
    assert!(!reader.page_calls.iter().any(|op| op == "private"));
    let second = tilolang_tilo::naming::resource_id(&app, &reader.beside[0]);
    assert_ne!(first, second);
    let (mut private, sent_private, inbox_private) = instance_on(
        &mut host,
        spec(2, ADA, &route),
        bundle,
        &route,
        Rc::default(),
        &bus,
    );
    host.reveal(2, second.clone());
    settle_all(&mut host, &mut [&mut reader, &mut private], |_| false);
    assert_eq!(
        private.page_calls.first().map(String::as_str),
        Some("private")
    );
    assert!(!private.page_calls.iter().any(|op| op == "sign_ins"));
    assert!(private.beside.is_empty());
    for window in host.instances() {
        let own = window.instance().page_resource().unwrap();
        assert_eq!(
            own,
            if window.spec().instance == 1 {
                &first
            } else {
                &second
            }
            .as_str()
        );
        let reads = window
            .published()
            .iter()
            .filter(|action| action.address.action == "read_page")
            .map(|action| &action.address.resource)
            .collect::<Vec<_>>();
        assert_eq!(reads, [&own]);
    }
    let address = tilo_actions::ActionAddress::new(&first, "read_page");
    let (actor, context) = agent_step("helper", ADA);
    deliver_as(
        &inbox_private,
        7,
        tilo_actions::InvocationId::new(),
        &address,
        actor.clone(),
        context.clone(),
    );
    deliver_as(
        &inbox,
        8,
        tilo_actions::InvocationId::new(),
        &address,
        actor,
        context,
    );
    settle_all(&mut host, &mut [&mut reader, &mut private], |_| false);
    assert!(matches!(
        answered(&sent_private, 7),
        Some(tilo_actions::InvocationUpdate::Failed { .. })
    ));
    assert!(matches!(
        answered(&sent, 8),
        Some(tilo_actions::InvocationUpdate::Succeeded { .. })
    ));
    assert!(reader.page_calls.iter().any(|op| op == "outline"));
    assert!(!private.page_calls.iter().any(|op| op == "outline"));

    private_access(
        &mut host,
        &mut reader,
        &mut private,
        &second,
        &inbox_private,
        &sent_private,
    );
}

fn private_access(
    host: &mut TilolangProcess,
    reader: &mut Window,
    private: &mut Window,
    second: &str,
    inbox_private: &Inbox,
    sent_private: &Sent,
) {
    // Targeting the *correct* provider and private page does not confer
    // permission. Both a delegated call and a remote owner stay outside.
    for (id, verb) in [
        (9, "read_page"),
        (10, "read_page_changes"),
        (11, "read_page_forms"),
        (12, "read_page_record"),
        (13, "read_page_fields"),
        (14, "refresh_page"),
        (15, "ask_page"),
        (16, "read_back_history"),
        (17, "capture_page"),
    ] {
        let (actor, context) = agent_step("helper", ADA);
        let target = tilo_actions::ActionAddress::new(second, verb);
        deliver_as(
            inbox_private,
            id,
            tilo_actions::InvocationId::new(),
            &target,
            actor,
            context,
        );
    }
    let private_read = tilo_actions::ActionAddress::new(second, "read_page");
    let remote = tilo_actions::ActionInvoker::person(ADA).from_device(Some(
        tilo_actions::InvokerDevice::certified([0x91; 32], "Away"),
    ));
    deliver_as(
        inbox_private,
        18,
        tilo_actions::InvocationId::new(),
        &private_read,
        remote.acting.by.clone(),
        Some(Box::new(
            tilo_actions::ActionContext::default().with_invoker(remote),
        )),
    );
    settle_all(host, &mut [reader, private], |_| false);
    for id in 9..=18 {
        let Some(tilo_actions::InvocationUpdate::Failed { error, .. }) = answered(sent_private, id)
        else {
            panic!("the private page call {id} should have been refused");
        };
        assert_eq!(error.code, "permission_denied");
    }
    assert!(!private.page_calls.iter().any(|op| op == "outline"));
    deliver(inbox_private, 19, &private_read, ADA);
    settle_all(host, &mut [reader, private], |_| false);
    assert!(matches!(
        answered(sent_private, 19),
        Some(tilo_actions::InvocationUpdate::Succeeded { .. })
    ));
    assert!(private.page_calls.iter().any(|op| op == "outline"));
}

#[test]
fn a_new_tab_of_a_private_window_stays_private_and_losing_the_source_cannot_start_an_ordinary_page()
{
    let (app, bundle) = shipped(&shipped_dir().join("browser"));
    let bus = Rc::new(Bus::default());
    let (mut host, mut first, _, _, route) =
        running_on(ADA, &app, bundle.clone(), Rc::default(), &bus);
    settle(&mut host, &mut first);
    let create = sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.address.action == "new_private_page")
        .unwrap()
        .address
        .clone();
    first.invoke_pressed(create);
    settle(&mut host, &mut first);
    let [item] = first.beside.as_slice() else {
        panic!("one new tab")
    };
    let private = tilolang_tilo::naming::resource_id(&app, item);

    // A newly made item is revealed directly. A New tab command from its window
    // carries its real address again, now naming an engine that is already open.
    let open = |host: &mut TilolangProcess, number| {
        let (window, _, _) = instance_on(
            host,
            spec(number, ADA, &route),
            bundle.clone(),
            &route,
            Rc::default(),
            &bus,
        );
        host.reveal(number, private.clone());
        window
    };
    let mut source = open(&mut host, 2);
    settle_all(&mut host, &mut [&mut first, &mut source], |_| false);
    assert_eq!(
        source.page_calls.first().map(String::as_str),
        Some("private")
    );
    let mut related = open(&mut host, 3);
    settle_all(
        &mut host,
        &mut [&mut first, &mut source, &mut related],
        |_| false,
    );
    assert_eq!(
        related.page_calls.first().map(String::as_str),
        Some("private")
    );
    assert!(!related.page_calls.iter().any(|op| op == "sign_ins"));
    let pages: BTreeSet<_> = host
        .instances()
        .filter_map(|instance| instance.instance().page_resource())
        .collect();
    assert_eq!(pages.len(), 3, "each live engine has its own document");
    assert!(pages.contains(&private));

    // The source disappears after the request but before the receiving window's
    // first turn. Neither this open nor a delayed copy may touch a normal profile.
    let mut pending = open(&mut host, 4);
    drop(source);
    settle_all(
        &mut host,
        &mut [&mut first, &mut related, &mut pending],
        |_| false,
    );
    assert!(pending.page_calls.is_empty());
    let mut stale = open(&mut host, 5);
    settle_all(
        &mut host,
        &mut [&mut first, &mut related, &mut pending, &mut stale],
        |_| false,
    );
    assert!(stale.page_calls.is_empty());
    assert!(
        host.instances()
            .filter(|instance| instance.spec().instance >= 4)
            .all(|instance| instance.instance().page_resource().is_none())
    );
}
