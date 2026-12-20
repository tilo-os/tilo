//! Chat with the person's agent, through the window a person uses: they open the conversation with
//! their agent from the sidebar, write in the composer and send it with the Send control. The
//! agent answers through Chat's published `send`, with the turn the dispatch records it as, and
//! the answer stands in the conversation under who wrote it. A view the agent wrote with
//! `send_view` is drawn in its message, and a step that waits on the person draws Allow, Always
//! and Deny: pressing Allow sends the dispatch the answer it waits for, and what the agent writes
//! after it stands in the conversation.
//!
//! The turn's record is the system dispatch's, not the app's: these tests stand in for the
//! dispatch's side of a turn (the invocation records and what the agent writes through the Action
//! API, as the workspace's agent does), and read what the window does with it.

use std::rc::Rc;

use collaboration::RouteSpec;
use serde_json::{Map, json};
use tilo_action_policy as policy;
use tilo_action_policy::MemberAccess;
use tilo_app_window::{UiNode, Value};
use tilolang_process::testing::Bus;
use tilolang_tilo::runtime::{Invoked, ResourceRef, Value as RtValue};
use ui::component_lifecycle::WindowTitle as _;
use ui::tilo_actions::MemberId;

use super::{CHAT, HostedWindow, Session, Window, find, root_id, signed_press, spec_of};

/// The agent the person keeps in the workspace, as the policy and the member list name it.
const AGENT: &str = "helper";
/// What the member list calls the agent.
const AGENT_NAME: &str = "Helper";

/// Ada at Chat, in a workspace whose policy holds the agent `helper` for her and whose member
/// list names it.
fn chat_with_an_agent() -> (Session, String) {
    chat_with_an_agent_on(
        &Rc::new(Bus::default()),
        &RouteSpec::app(CHAT, uuid::Uuid::new_v4()),
        |hosted| hosted,
    )
}

/// [`chat_with_an_agent`] on `bus`, at `route`, in the window `window` makes of the hosted one.
fn chat_with_an_agent_on(
    bus: &Rc<Bus>,
    route: &RouteSpec,
    window: impl FnOnce(HostedWindow) -> HostedWindow,
) -> (Session, String) {
    bus.member(MemberId::person("ada"), "Ada");
    bus.member(MemberId::agent(AGENT, "ada"), AGENT_NAME);
    let workspace = route.cluster_id.to_string();
    let mut policy = policy::WorkspacePolicy::new(workspace.as_str(), "ada");
    // Ada's agent, admitted by her: an agent is the pair of its id and its person.
    policy.grants.push(policy::Grant::new(
        format!("agent-member:{AGENT}"),
        policy::Grantee::agent(AGENT, "ada"),
        policy::TreePath::workspace(&workspace),
        tilo_action_types::KindSet::READ_UNDOABLE,
        policy::Answer::Allow,
        policy::Grantee::person("ada"),
    ));
    bus.grants_changed(route, "ada", MemberAccess::person(policy, "ada"));
    let spec = spec_of(route, "ada");
    // A window tall enough to show a conversation's messages and the turn under them without
    // scrolling: what the test reads and presses is what the person sees.
    let mut session = Session::on_bus_window(bus, route, spec, |hosted| {
        Window::in_harness_sized(window(hosted), (1280, 1600))
    });
    session.settle();
    (session, workspace)
}

/// A workspace holding nothing yet, as a person's first Chat window opens on it: no channel and
/// nobody else to talk to, the window says what is missing where the first channel would stand,
/// and the places keep the workspace's agent. The agent's places open the views behind them.
#[test]
fn a_first_workspace_lists_the_workspaces_agent() {
    let _settled = ui::motion::testing::settled();
    let bus = Rc::new(Bus::default());
    bus.member(MemberId::person("ada"), "Ada");
    let route = RouteSpec::app(CHAT, uuid::Uuid::new_v4());
    let spec = spec_of(&route, "ada");
    let mut session = Session::on_bus_window(&bus, &route, spec, |hosted| {
        Window::in_harness_sized(hosted, (1280, 1600))
    });
    session.settle();
    let names = |session: &mut Session| {
        session
            .controls()
            .into_iter()
            .map(|control| control.name)
            .collect::<Vec<_>>()
    };
    let offered = names(&mut session);
    assert!(
        offered.iter().any(|name| name == "Sub-agents"),
        "a first workspace lists the agent's places: {offered:?}"
    );
    session.window.press_named("Sub-agents");
    session.settle();
    let opened = names(&mut session);
    assert!(
        opened.iter().any(|name| name == "Create assistant"),
        "the agent's place opens the view behind it: {opened:?}"
    );
}

/// The person opens the conversation with their agent from the sidebar: Everyone lists who the
/// workspace holds, the agent among them as the member list names it, and the way to the
/// conversation with it opens that conversation.
fn open_the_agents_conversation(session: &mut Session) {
    session.window.press_named("Everyone");
    session.settle();
    let nodes = session.window.harness().a11y_nodes();
    let (_, row) = nodes
        .iter()
        .find_map(|(at, node)| (node.label() == Some(AGENT_NAME)).then_some((*at, node)))
        .unwrap_or_else(|| {
            let named = session
                .controls()
                .into_iter()
                .map(|control| control.name)
                .collect::<Vec<_>>();
            panic!("Everyone lists {AGENT_NAME:?}: {named:?}")
        });
    let row = row.bounds().expect("the agent's row is laid out");
    // The Message control in that row, past the agent's name.
    let message = nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.label() == Some("Message"))
                .then(|| node.bounds())
                .flatten()
                .filter(|rect| rect.y0 >= row.y0 - 1.0 && rect.y1 <= row.y1 + 1.0)
        })
        .min_by(|one, two| one.x0.total_cmp(&two.x0))
        .expect("the agent's row offers Message");
    session.window.click_at(
        f64::midpoint(message.x0, message.x1),
        f64::midpoint(message.y0, message.y1),
    );
    session.settle();
}

/// The direct conversation `name` of the window's workspace.
fn conversation(session: &Session, name: &str) -> ResourceRef {
    let host = session.instance_host();
    let all = host.root_of(CHAT).expect("the conversations");
    let RtValue::List(items) = host.runtime().read(&all, "channels").expect("the channels") else {
        panic!("the conversations list their channels");
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            RtValue::Ref(at) => Some((*at.target).clone()),
            _ => None,
        })
        .find(|at| host.runtime().read(at, "name").ok() == Some(RtValue::Text(name.to_owned())))
        .unwrap_or_else(|| panic!("the conversation with {name}"))
}

/// The messages of `direct`, oldest first.
fn messages(session: &Session, direct: &ResourceRef) -> Vec<ResourceRef> {
    let host = session.instance_host();
    let RtValue::List(items) = host
        .runtime()
        .read(direct, "messages")
        .expect("the messages")
    else {
        panic!("a conversation lists its messages");
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            RtValue::Ref(at) => Some((*at.target).clone()),
            _ => None,
        })
        .collect()
}

/// What the message `m` says.
fn said(session: &Session, m: &ResourceRef) -> String {
    match session
        .instance_host()
        .runtime()
        .read(m, "body")
        .expect("a message says something")
    {
        RtValue::Rich(rich) => rich.written_text(),
        RtValue::Text(text) => text,
        other => panic!("a message's body reads as text: {other:?}"),
    }
}

/// A resource as the Action API's arguments name one: its id, `document/item`, as the runtime's
/// references are written.
fn resource_argument(session: &Session, ty: &str, at: &ResourceRef) -> serde_json::Value {
    json!({
        "app": CHAT,
        "kind": session.kind(ty),
        "id": at.id_string(),
        "label": "",
    })
}

/// The agent invokes Chat's published `action`, acting for the person it works for, as the
/// workspace's agent does: the invoker the broker admits carries the person with it.
fn agent_invokes(session: &mut Session, action: &str, arguments: &Map<String, serde_json::Value>) {
    let identity = session.published_doing(&format!("tl.{CHAT}"), action);
    let address = ui::tilo_actions::ActionAddress::parse(&identity)
        .unwrap_or_else(|| panic!("{identity} names a resource and an action"));
    let invoker = ui::tilo_actions::ActionInvoker::agent(AGENT, "ada").acting_for("ada");
    let ambient = ui::tilo_actions::ActionContext::default();
    session
        .invoke(
            Some(invoker),
            Some(&ambient),
            &address.resource,
            &address.action,
            arguments,
        )
        .unwrap_or_else(|why| panic!("the agent's {action} ran: {why}"));
}

/// The agent writes `body` in `direct`, answering `reply_to` when it names a message, as the
/// workspace's agent writes its answer: through Chat's published `send`.
fn agent_says(
    session: &mut Session,
    direct: &ResourceRef,
    body: &str,
    reply_to: Option<&ResourceRef>,
    turn: &str,
) {
    let mut arguments = json!({
        "to": resource_argument(session, "Direct", direct),
        "body": body,
        "turn": turn,
    });
    if let Some(reply_to) = reply_to {
        arguments["reply_to"] = resource_argument(session, "Message", reply_to);
    }
    agent_invokes(
        session,
        "send",
        &arguments.as_object().cloned().unwrap_or_default(),
    );
}

/// The agent sends the view `definition`, called `title`, through Chat's published `send_view`.
fn agent_sends_view(session: &mut Session, direct: &ResourceRef, title: &str, definition: &str) {
    let arguments = json!({
        "to": resource_argument(session, "Direct", direct),
        "title": title,
        "definition": definition,
    });
    agent_invokes(
        session,
        "send_view",
        &arguments.as_object().cloned().unwrap_or_default(),
    );
}

/// What the dispatch records of the invocation `id`: the window reads it with `invoked(id)`.
fn dispatched(session: &Session, id: &str, record: &Invoked) {
    session
        .instance_host()
        .runtime()
        .set_invoked(id, Some(record));
}

/// Record a turn and its steps on the dispatch, in the order the window reads them: the turn
/// first, so the view reads its steps, then each step. A record set before the window read it is
/// the dispatch's to read again, and the window's reader of invocations clears what it has not
/// read yet.
fn dispatch_a_turn(session: &mut Session, turn: &Invoked, steps: &[Invoked]) {
    dispatched(session, &turn.id, turn);
    session.settle();
    for step in steps {
        dispatched(session, &step.id, step);
    }
    session.settle();
}

/// An invocation of the turn that answered the conversation.
fn turn_in(workspace: &str, id: &str, state: &str, calls: Vec<String>) -> Invoked {
    Invoked {
        workspace: workspace.to_owned(),
        id: id.to_owned(),
        state: state.to_owned(),
        action: "so.tilo.agent#answer".to_owned(),
        title: "Answer the conversation".to_owned(),
        summary: String::new(),
        failure: String::new(),
        calls,
        provider: "anthropic".to_owned(),
        model: "claude-sonnet-5-5".to_owned(),
        cost: 0.001_2,
        made: Vec::new(),
        ..Invoked::default()
    }
}

/// One step of that turn.
fn step_in(workspace: &str, id: &str, state: &str, title: &str) -> Invoked {
    Invoked {
        workspace: workspace.to_owned(),
        id: id.to_owned(),
        state: state.to_owned(),
        action: "so.tilo.chat#send".to_owned(),
        title: title.to_owned(),
        summary: String::new(),
        failure: String::new(),
        calls: Vec::new(),
        provider: String::new(),
        model: String::new(),
        cost: 0.0,
        made: Vec::new(),
        ..Invoked::default()
    }
}

/// One message the window draws: who it is by, what it says, and the row itself.
struct Shown {
    author: Option<String>,
    text: String,
    row: UiNode,
}

/// The messages the transcript draws now, oldest first.
fn transcript(session: &mut Session) -> Vec<Shown> {
    let view = session.hosted().view().expect("the window is connected");
    let mut shown = Vec::new();
    for list in view.lists() {
        let Some(rows) = view.rows_of(&list) else {
            continue;
        };
        let rows = rows.borrow();
        for key in rows.rendered() {
            let Some(row) = rows.row(&key) else {
                continue;
            };
            let Some(item) = find(row, &|node| node.kind == "ui.ListItem") else {
                continue;
            };
            let author = match item.props.get("author") {
                Some(Value::Actor(who)) => Some(who.name.clone()),
                _ => None,
            };
            let mut text = String::new();
            texts(row, &mut text);
            shown.push(Shown {
                author,
                text,
                row: row.clone(),
            });
        }
    }
    shown
}

/// Every word a node and its children show, rich text as written.
fn texts(node: &UiNode, out: &mut String) {
    for value in node.props.values() {
        match value {
            Value::Text(text) => {
                out.push_str(text);
                out.push(' ');
            }
            Value::Actor(who) => {
                out.push_str(&who.name);
                out.push(' ');
            }
            Value::Rich(rich) => {
                for block in &rich.blocks {
                    out.push_str(&block.text);
                    out.push(' ');
                }
            }
            _ => {}
        }
    }
    for child in &node.children {
        texts(child, out);
    }
}

/// The person types `said` into the composer and sends it with the Send control, as a person does.
fn send_with_the_control(session: &mut Session, said: &str) {
    let (x, y) = crate::interaction::composer(session.window.harness());
    session.window.click_at(x, y);
    session.window.type_text(said);
    session.window.harness().relayout();
    let (x, y) = crate::interaction::send_button(session.window.harness());
    session.window.click_at(x, y);
    session.settle();
}

/// The person opens Chat, opens the conversation with their agent, writes a message and sends it
/// with the Send control: the message is in the conversation, by them.
#[test]
fn a_person_writes_a_message_in_a_conversation_with_their_agent_and_sends_it() {
    let _settled = ui::motion::testing::settled();
    let (mut session, _workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "Plan the release with me");

    let direct = conversation(&session, AGENT_NAME);
    let messages = messages(&session, &direct);
    assert_eq!(messages.len(), 1, "one message was sent");
    assert_eq!(said(&session, &messages[0]), "Plan the release with me");

    // It stands in the window, by the person who sent it.
    let shown = transcript(&mut session);
    let sent = shown.last().expect("the transcript draws the message");
    assert!(
        sent.text.contains("Plan the release with me"),
        "the message shows in the conversation: {sent:?}",
        sent = sent.text
    );
    assert_eq!(
        sent.author.as_deref(),
        Some("Ada"),
        "the message is by the person who sent it"
    );
}

/// A press in Chat's window serves the call the person's device signed for it: the message the
/// press sends keeps that call, so the workspace, which names Chat's shared process as the maker
/// of every write that keeps no call its person signed, names the person who sent it, and offers
/// them its Edit. What Chat writes with no press of theirs keeps no call, and stays Chat's own.
#[test]
fn a_message_a_signed_press_sends_is_its_persons_and_theirs_to_edit() {
    let _settled = ui::motion::testing::settled();
    let bus = Rc::new(Bus::default());
    bus.workspace().writes_as_process_of(CHAT);
    let route = RouteSpec::app(CHAT, uuid::Uuid::new_v4());
    let workspace = route.cluster_id.to_string();
    let presses = Rc::new(std::cell::RefCell::new(Vec::new()));
    let signed = Rc::clone(&presses);
    let (mut session, _) = chat_with_an_agent_on(&bus, &route, move |mut hosted| {
        // The person's device, as the session hands the window its presses to sign: each press's
        // own call, for Chat in this workspace, by Ada.
        hosted.sign_presses(Box::new(move |press| {
            let call = signed_press((&workspace, CHAT), press);
            signed
                .borrow_mut()
                .push(call.signed.statement().invocation.0.to_string());
            let ada = ui::tilo_actions::Actor::member(MemberId::person("ada"));
            Some((
                serde_json::to_vec(&call).ok()?,
                serde_json::to_string(&ada).ok()?,
            ))
        }));
        hosted
    });
    let opened = bus.workspace().written().len();
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "Plan the release with me");

    let written = bus.workspace().written();
    assert!(
        written[..opened].iter().all(|stamp| stamp.signed.is_none()),
        "what Chat wrote as it opened, with no press, keeps no call of the person's: {written:?}"
    );
    // The window's own state it keeps as the person moves (`view-state`) is no press's.
    let pressed_writes: Vec<_> = written[opened..]
        .iter()
        .filter_map(|stamp| Some((stamp, stamp.signed.as_deref()?)))
        .collect();
    assert!(
        pressed_writes.len() >= 2,
        "the press that opened the conversation and the one that sent the message wrote under \
         their calls: {written:?}"
    );
    for (stamp, call) in pressed_writes {
        let statement = call.signed.statement();
        assert_eq!(statement.invocation.0.to_string(), stamp.invocation);
        assert_eq!(statement.target.address.resource, CHAT);
        assert!(presses.borrow().contains(&stamp.invocation), "{stamp:?}");
    }
    // The send is the call the person's device signed it for: the composer's control makes the
    // call the drawn view gave it, with the draft and the reply it showed.
    let made = super::presses_make_their_signed_calls(&session);
    assert!(
        made.iter().any(|action| action == "send"),
        "the send is a press of the call its act signs: {made:?}"
    );

    let shown = transcript(&mut session);
    let sent = shown.last().expect("the transcript draws the message");
    assert_eq!(
        sent.author.as_deref(),
        Some("Ada"),
        "the message is by the person whose press sent it, not by Chat"
    );
    let controls: Vec<String> = session
        .controls()
        .into_iter()
        .map(|control| control.name)
        .collect();
    assert!(
        controls.iter().any(|name| name == "Edit"),
        "its author may edit the message: {controls:?}"
    );
}

/// Press the control `name` as a tool or a screen reader does: its accessibility action, at the
/// place the window draws it, never a pointer aimed at where it stood.
fn activate(session: &mut Session, name: &str) {
    let node = session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| node.label().map(str::trim) == Some(name))
        .unwrap_or_else(|| panic!("no control named {name:?}"))
        .0;
    session
        .window
        .a11y_action(node, &ui::a11y::Action::Activate);
}

/// The author edits the message they sent with a signed press: the editor stands in its place
/// with what it says, and Save keeps the words typed into it in the record, as the person's own
/// change of a message they wrote.
#[test]
fn a_signed_press_saves_the_authors_edit_of_their_message() {
    let _settled = ui::motion::testing::settled();
    let bus = Rc::new(Bus::default());
    bus.workspace().writes_as_process_of(CHAT);
    let route = RouteSpec::app(CHAT, uuid::Uuid::new_v4());
    let workspace = route.cluster_id.to_string();
    let (mut session, _) = chat_with_an_agent_on(&bus, &route, move |mut hosted| {
        hosted.sign_presses(Box::new(move |press| {
            let call = signed_press((&workspace, CHAT), press);
            let ada = ui::tilo_actions::Actor::member(MemberId::person("ada"));
            Some((
                serde_json::to_vec(&call).ok()?,
                serde_json::to_string(&ada).ok()?,
            ))
        }));
        hosted
    });
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "Plan the release with me");
    let direct = conversation(&session, AGENT_NAME);
    let sent = messages(&session, &direct)
        .into_iter()
        .next()
        .expect("the person's message");

    // The pointer stands on the message, where its toolbar shows, as a person's does when they
    // reach for Edit.
    let (x, y) = session.named("Plan the release with me");
    session.window.move_to(x, y);
    session.settle();
    activate(&mut session, "Edit");
    session.settle();
    let (x, y) = session.named("Edit message");
    session.window.click_at(x, y);
    session.window.chord(&["ctrl"], "a");
    session.window.type_text("Hello team!");
    // Save at once, as a hand does: the app may not have said it ran the press that opened the
    // editor yet, and the words are still the words.
    activate(&mut session, "Save");
    session.settle();

    assert_eq!(
        said(&session, &sent),
        "Hello team!",
        "the words typed into the editor are the message's now"
    );
}

/// The agent answers: the answer stands in the conversation by the agent, with the turn that wrote
/// it, the model it asked and the step it took.
#[test]
fn an_agents_answer_stands_with_its_turn_and_author() {
    let _settled = ui::motion::testing::settled();
    let (mut session, workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "Plan the release with me");

    let direct = conversation(&session, AGENT_NAME);
    let asked = messages(&session, &direct)
        .into_iter()
        .next()
        .expect("the person's message");
    let turn = "agents.agent:helper#answer:1";
    let step = "agents.agent:helper#answer:1/step-1";
    agent_says(
        &mut session,
        &direct,
        "Here is the plan: design on Monday, release on Friday.",
        Some(&asked),
        turn,
    );
    dispatch_a_turn(
        &mut session,
        &turn_in(&workspace, turn, "ended", vec![step.to_owned()]),
        &[step_in(&workspace, step, "ended", "Wrote the plan")],
    );

    let shown = transcript(&mut session);
    let answer = shown.last().expect("the transcript draws the answer");
    assert!(
        answer
            .text
            .contains("Here is the plan: design on Monday, release on Friday."),
        "the answer shows in the conversation: {}",
        answer.text
    );
    assert_eq!(
        answer.author.as_deref(),
        Some(AGENT_NAME),
        "the answer is by the agent"
    );
    assert!(
        answer.text.contains("Done"),
        "the turn stands with the answer: {}",
        answer.text
    );
    assert!(
        answer.text.contains("anthropic/claude-sonnet-5-5"),
        "the turn names the model it asked: {}",
        answer.text
    );
    assert!(
        answer.text.contains("Wrote the plan"),
        "the turn's step stands with it: {}",
        answer.text
    );
}

/// The agent answers with a view it wrote: the view is drawn in its message, natively, not named
/// in words.
#[test]
fn an_agents_written_view_is_drawn_inside_its_message() {
    let _settled = ui::motion::testing::settled();
    let (mut session, _workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "How many of each?");

    let direct = conversation(&session, AGENT_NAME);
    let definition = "view numbers() {\n\
        stack(gap: .tight) {\n\
            ui.ListRow(title: \"Apples\", secondary: \"3\")\n\
            ui.ListRow(title: \"Pears\", secondary: \"5\")\n\
        }\n\
    }";
    agent_sends_view(&mut session, &direct, "Apples and pears", definition);
    session.settle();

    let shown = transcript(&mut session);
    let view = shown.last().expect("the transcript draws the sent view");
    let rows = view.row.of_kind("ui.ListRow");
    assert_eq!(
        rows.len(),
        2,
        "the view's rows are drawn in the message: {}",
        view.text
    );
    for word in ["Apples", "3", "Pears", "5"] {
        assert!(
            view.text.contains(word),
            "the view shows {word:?} in the message: {}",
            view.text
        );
    }
}

/// The agent's turn with a step that waits on the person: the conversation it answers, the
/// person's message it replies to, the turn's id and the step's.
fn a_waiting_step(
    session: &mut Session,
    workspace: &str,
) -> (ResourceRef, ResourceRef, &'static str, String) {
    open_the_agents_conversation(session);
    send_with_the_control(session, "Send the plan to the team");
    let direct = conversation(session, AGENT_NAME);
    let asked = messages(session, &direct)
        .into_iter()
        .next()
        .expect("the person's message");
    let turn = "agents.agent:helper#answer:2";
    let step = format!("{turn}/step-1");
    agent_says(
        session,
        &direct,
        "I am ready to send it.",
        Some(&asked),
        turn,
    );
    dispatch_a_turn(
        session,
        &turn_in(workspace, turn, "waiting", vec![step.clone()]),
        &[step_in(workspace, &step, "waiting", "Send the plan")],
    );
    assert!(
        !session
            .controls()
            .iter()
            .any(|c| matches!(c.name.as_str(), "Allow" | "Always" | "Deny"))
    );
    let question = json!({
        "id": step, "by": {"name":"Ada","kind":"person"}, "status":"waiting",
        "started_ms":1, "changes":0, "undone":0, "undoable":false, "recorded":true, "remembered":true,
        "asked": {
            "record":{"workspace":workspace,"record":step}, "workspace":workspace,
            "workspaceName":"Workspace", "app":"so.tilo.chat", "action":"send",
            "name":"Allow", "askedAtMs":1, "by":{"agent":null,"app":null,"device":null,"program":null},
            "offers":["approve","approve_and_grant","decline"], "words":"Send the plan",
            "facts":[], "effects":[], "destructive":false, "choices":[], "verb":"Send",
            "plural":"messages", "conversation":null, "takes":[], "many":false, "kind":"", "form":[]
        }
    });
    let publish = |session: &mut Session, record: serde_json::Value| {
        session
            .instance_host()
            .runtime()
            .set_reading(
                &tilolang_runtime::foreign::listing_of("tilo.invocations#Invocation"),
                &json!({tilolang_runtime::foreign::LISTED:[record]}).to_string(),
            )
            .unwrap();
        session.settle();
    };
    let mut other = question.clone();
    other["id"] = json!("other/step-2");
    other["asked"]["record"]["record"] = json!("other/step-2");
    publish(session, other);
    assert!(
        !session
            .controls()
            .iter()
            .any(|c| matches!(c.name.as_str(), "Allow" | "Always" | "Deny"))
    );
    publish(session, question);
    (direct, asked, turn, step)
}

/// The person presses the answer `name` of the question the window draws, with Shift held when
/// `shift`: the press lands where the frame's accessibility tree puts the button, not on the
/// words it shows.
fn press_answer(session: &mut Session, name: &str, shift: bool) {
    let snapshot = session.window.harness().inspection();
    let answer = snapshot
        .root
        .nodes()
        .into_iter()
        .filter_map(|node| node.semantics.as_ref())
        .flat_map(ui::a11y::AccessNode::nodes)
        .find(|node| node.role == ui::a11y::Role::Button && node.answers_to(name))
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("the window draws the answer {name:?}"));
    session.window.hold_shift(shift);
    session.window.click_at(
        f64::midpoint(answer.x0, answer.x1),
        f64::midpoint(answer.y0, answer.y1),
    );
    session.window.hold_shift(false);
    session.settle();
}

/// A step of the turn waits on the person: the window draws Allow, Always and Deny, the person
/// presses Allow, and the answer goes to the dispatch the turn waits on. What the agent writes
/// after it stands in the conversation.
#[test]
fn an_agents_ask_shows_and_the_persons_answer_goes_to_the_dispatch() {
    let _settled = ui::motion::testing::settled();
    let (mut session, workspace) = chat_with_an_agent();
    let (direct, asked, turn, step) = a_waiting_step(&mut session, &workspace);

    let shown = session
        .controls()
        .into_iter()
        .map(|control| control.name)
        .collect::<Vec<_>>();
    for (control, why) in [
        ("Allow", "the ask is answerable"),
        ("Always", "the person may stop being asked"),
        ("Deny", "the person may refuse"),
    ] {
        assert!(
            shown.iter().any(|name| name == control),
            "{control} stands where the turn waits ({why}): {shown:?}"
        );
    }

    let before = messages(&session, &direct);
    session.forget_sent();
    press_answer(&mut session, "Allow", false);
    assert_eq!(
        messages(&session, &direct),
        before,
        "answering is not a second send"
    );
    assert!(
        resolve_asked(&session, &step, "approve"),
        "pressing Allow answers the waiting step: {:?}",
        session
            .sent
            .borrow()
            .iter()
            .map(|request| format!("{request:?}"))
            .collect::<Vec<_>>()
    );

    // The dispatch takes the answer: the step ends, and what the agent writes after it stands in
    // the conversation, with nothing left to answer.
    dispatch_a_turn(
        &mut session,
        &turn_in(&workspace, turn, "ended", vec![step.clone()]),
        &[step_in(&workspace, &step, "ended", "Sent the plan")],
    );
    agent_says(
        &mut session,
        &direct,
        "Sent. The team has it now.",
        Some(&asked),
        turn,
    );
    session.settle();
    let shown = transcript(&mut session);
    let after = shown.last().expect("the agent's message after the answer");
    assert!(
        after.text.contains("Sent. The team has it now."),
        "the agent goes on in the conversation: {}",
        after.text
    );
    let allowed = session
        .controls()
        .into_iter()
        .map(|control| control.name)
        .collect::<Vec<_>>();
    assert!(
        !allowed.iter().any(|name| name == "Allow"),
        "the ask is answered and offers nothing more: {allowed:?}"
    );
}

/// Shift held on an agent's question answers it for once: the answer is the plain approve,
/// whichever allow the shift fell on, so a shifted press never lets the agent do the same from
/// then on. Without Shift the answers are what they were.
#[test]
fn a_shifted_answer_allows_once_and_never_grants() {
    let _settled = ui::motion::testing::settled();
    let (mut session, workspace) = chat_with_an_agent();
    let (_, _, _, step) = a_waiting_step(&mut session, &workspace);

    session.forget_sent();
    press_answer(&mut session, "Allow", true);
    assert!(
        resolve_asked(&session, &step, "approve"),
        "Shift on Allow answers once"
    );

    session.forget_sent();
    press_answer(&mut session, "Always", true);
    assert!(
        resolve_asked(&session, &step, "approve"),
        "Shift on Always answers once"
    );
    assert!(
        !resolve_asked(&session, &step, "approve_and_grant"),
        "a shifted press never writes a grant"
    );

    session.forget_sent();
    press_answer(&mut session, "Always", false);
    assert!(
        resolve_asked(&session, &step, "approve_and_grant"),
        "a plain press of Always still lets it for good"
    );
}

/// The person writes `body` in `direct` through Chat's published `send`, as their own press does.
fn person_says(session: &mut Session, direct: &ResourceRef, body: &str) {
    let identity = session.published_doing(&format!("tl.{CHAT}"), "send");
    let address = ui::tilo_actions::ActionAddress::parse(&identity)
        .unwrap_or_else(|| panic!("{identity} names a resource and an action"));
    let arguments = json!({
        "to": resource_argument(session, "Direct", direct),
        "body": body,
    });
    let arguments = arguments.as_object().cloned().unwrap_or_default();
    session
        .invoke(None, None, &address.resource, &address.action, &arguments)
        .unwrap_or_else(|why| panic!("the person's send ran: {why}"));
}

/// Whether the window sent the dispatch an answer of `approval` to the invocation `step`.
fn resolve_asked(session: &Session, step: &str, approval: &str) -> bool {
    use ui::tilo_actions::remote::{InvokeArgument, RemoteActionMessage};
    // The dispatch names an invocation record by the id its app stores it under: its item.
    let item = step.rsplit('/').next().unwrap_or(step);
    let sent = session.sent.borrow();
    let mut answers = sent.iter().filter_map(|request| {
        let collaboration::CollabRequest::RemoteAction {
            message: RemoteActionMessage::Invoke(request),
            ..
        } = request
        else {
            return None;
        };
        (request.target.address.action == "resolve").then_some(request)
    });
    let Some(request) = answers.next() else {
        return false;
    };
    assert!(answers.next().is_none(), "one answer per press");
    assert_eq!(request.target.address.resource, item);
    let InvokeArgument::Json(arguments) = &request.argument else {
        return false;
    };
    arguments.get("resolution").and_then(|it| it.as_str()) == Some(approval)
}

/// Run the wheel's glide to where it rests, as the window draws it away.
fn glide(session: &mut Session) {
    use tilo_process_services::time::testing::with_monotonic_time;
    let mut at = tilo_process_services::time::Instant::now();
    for _ in 0..400 {
        with_monotonic_time(at, || {
            session.settle_host();
            session.window.frame();
        });
        if !session
            .window
            .harness()
            .frame_schedule()
            .needs_animation_frame
        {
            return;
        }
        at += tilo_process_services::time::Duration::from_millis(16);
    }
    panic!("the list's glide never came to rest");
}

/// A turn that runs: the window offers Stop on it, and pressing Stop cancels the invocation the
/// turn is, so the dispatch ends it and what it wrote so far stays.
#[test]
fn a_running_turn_is_stopped_from_its_message() {
    use ui::tilo_actions::remote::{InvokeArgument, RemoteActionMessage};
    let _settled = ui::motion::testing::settled();
    let (mut session, workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "Plan the release with me");

    let direct = conversation(&session, AGENT_NAME);
    let asked = messages(&session, &direct)
        .into_iter()
        .next()
        .expect("the person's message");
    let turn = "agents.agent:helper#answer:7";
    agent_says(
        &mut session,
        &direct,
        "Design on Monday.",
        Some(&asked),
        turn,
    );
    dispatch_a_turn(
        &mut session,
        &turn_in(&workspace, turn, "running", Vec::new()),
        &[],
    );

    let shown = session
        .controls()
        .into_iter()
        .map(|control| control.name)
        .collect::<Vec<_>>();
    assert!(
        shown.iter().any(|name| name == "Stop"),
        "a running turn offers Stop: {shown:?}"
    );

    session.forget_sent();
    session.window.press_named("Stop");
    session.settle();

    let cancelled = session.sent.borrow().iter().any(|request| {
        let collaboration::CollabRequest::RemoteAction {
            message: RemoteActionMessage::Invoke(request),
            ..
        } = request
        else {
            return false;
        };
        request.target.address.action == "cancel"
            && matches!(request.argument, InvokeArgument::Json(_))
    });
    assert!(
        cancelled,
        "pressing Stop cancels the turn's invocation: {:?}",
        session
            .sent
            .borrow()
            .iter()
            .map(|request| format!("{request:?}"))
            .collect::<Vec<_>>()
    );
}

/// A long conversation: the window opens at its newest message, and scrolling back reaches the
/// first one, so a person reads a conversation of any length from its start.
#[test]
fn a_long_conversation_is_read_back_to_its_first_message() {
    let _settled = ui::motion::testing::settled();
    let (mut session, _workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);
    let direct = conversation(&session, AGENT_NAME);
    for n in 0..40 {
        person_says(&mut session, &direct, &format!("Message number {n}"));
    }
    session.settle();

    let newest = transcript(&mut session);
    let last = newest
        .last()
        .expect("the transcript draws the newest message");
    assert!(
        last.text.contains("Message number 39"),
        "the window opens at the newest message: {}",
        last.text
    );

    // The person turns the wheel over the conversation until its first message stands in the
    // window.
    // The pointer stands over the conversation, where a person's wheel turns it.
    session.window.move_to(640.0, 700.0);
    session.settle();
    let mut found = false;
    for _ in 0..100 {
        let shown = transcript(&mut session);
        found = shown.iter().any(|shown| {
            shown.text.split(' ').any(|word| word == "number")
                && shown.text.contains("Message number 0")
        });
        if found {
            break;
        }
        session.window.scroll(0.0, 20.0);
        glide(&mut session);
    }
    assert!(found, "the conversation reads back to its first message");
    assert_eq!(
        messages(&session, &direct).len(),
        40,
        "every message the person wrote is in the conversation"
    );
}

/// A person replies to a message: Reply on its row puts it above the composer, and the message
/// then sent quotes it above its own words, in the conversation and in what Chat keeps.
#[test]
fn a_person_replies_to_a_message_and_the_window_quotes_what_it_answers() {
    let _settled = ui::motion::testing::settled();
    let (mut session, _workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);
    send_with_the_control(&mut session, "Plan the release with me");

    let direct = conversation(&session, AGENT_NAME);
    let asked = messages(&session, &direct)
        .into_iter()
        .next()
        .expect("the person's message");
    agent_says(
        &mut session,
        &direct,
        "Friday suits the team.",
        Some(&asked),
        "agents.agent:helper#answer:3",
    );
    session.settle();
    let answered = messages(&session, &direct)
        .into_iter()
        .last()
        .expect("the agent's answer");

    // The person points at the agent's answer and presses Reply where it stands.
    let nodes = session.window.harness().a11y_nodes();
    let answer_at = nodes
        .iter()
        .find_map(|(_, node)| {
            node.label()
                .is_some_and(|label| label.contains("Friday suits the team."))
                .then(|| node.bounds())
                .flatten()
        })
        .expect("the answer stands in the conversation");
    // The pointer stands on the answer, where its toolbar shows.
    session.window.move_to(
        f64::midpoint(answer_at.x0, answer_at.x1),
        f64::midpoint(answer_at.y0, answer_at.y1),
    );
    session.settle();
    let reply_at = session
        .window
        .harness()
        .a11y_nodes()
        .iter()
        .filter_map(|(_, node)| {
            (node.label() == Some("Reply"))
                .then(|| node.bounds())
                .flatten()
                .filter(|rect| rect.y1 <= answer_at.y0 + 1.0)
        })
        .max_by(|one, two| one.y1.total_cmp(&two.y1))
        .expect("Reply stands over the answer");
    session.window.click_at(
        f64::midpoint(reply_at.x0, reply_at.x1),
        f64::midpoint(reply_at.y0, reply_at.y1),
    );
    session.settle();
    send_with_the_control(&mut session, "Then Friday it is.");

    let sent = messages(&session, &direct);
    assert_eq!(sent.len(), 3, "the reply is a message of the conversation");
    let reply = sent.last().expect("the reply");
    let host = session.instance_host();
    let answering = host
        .runtime()
        .read(reply, "reply_to")
        .expect("the reply says what it answers");
    let id = answered.id_string();
    let item = id.rsplit('/').next().unwrap_or(&id);
    assert!(
        format!("{answering:?}").contains(item),
        "the reply answers the agent's message ({item}): {answering:?}"
    );

    let shown = transcript(&mut session);
    let answer = shown.last().expect("the transcript draws the reply");
    assert!(
        answer.text.contains("Then Friday it is."),
        "the person's words stand in the reply: {}",
        answer.text
    );
    assert!(
        answer.text.contains("Friday suits the team."),
        "the reply quotes what it answers above its words: {}",
        answer.text
    );
}

/// The person's chooser at the window: it answers a contents pick with the files `files` names,
/// as a person choosing them in the system's chooser does, and keeps what it was asked.
struct Picks {
    files: Vec<(&'static str, &'static [u8])>,
    asked: std::sync::Mutex<Vec<tilo_dialogs::portal::PickRequest>>,
}

impl Picks {
    /// A chooser the person answers with `files`, in that order.
    fn several(files: Vec<(&'static str, &'static [u8])>) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            files,
            asked: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// What it was asked, oldest first.
    fn asked(&self) -> Vec<tilo_dialogs::portal::PickRequest> {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// A channel no test reaches for: the picks a window never makes here.
fn unanswered<T>() -> std::sync::mpsc::Receiver<T> {
    std::sync::mpsc::channel().1
}

impl tilo_dialogs::FilePicker for Picks {
    fn pick(&self, _: tilo_dialogs::portal::PickRequest) -> tilo_dialogs::portal::PortalChannel {
        unanswered()
    }

    fn launch(
        &self,
        _: tilo_dialogs::portal::LaunchRequest,
    ) -> tilo_dialogs::portal::LaunchChannel {
        unanswered()
    }

    fn pick_multiple(
        &self,
        request: tilo_dialogs::portal::PickRequest,
    ) -> tilo_dialogs::portal::MultiChannel {
        self.asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request);
        let (sender, receiver) = std::sync::mpsc::channel();
        let references = self
            .files
            .iter()
            .map(|(name, _)| std::path::PathBuf::from(name))
            .collect();
        let _ = sender.send(tilo_dialogs::portal::MultiOutcome::Selected(references));
        receiver
    }

    /// Each file it chose opens as the bytes the person chose, by the reference it answered.
    fn reopen(
        &self,
        reference: &std::path::Path,
        _write: bool,
    ) -> tilo_dialogs::portal::OpenFileChannel {
        let (sender, receiver) = std::sync::mpsc::channel();
        let answer = self
            .files
            .iter()
            .find(|(name, _)| std::path::Path::new(name) == reference)
            .map_or_else(
                || tilo_dialogs::portal::OpenFileOutcome::Failed("no such choice".to_owned()),
                |(name, bytes)| {
                    tilo_dialogs::portal::OpenFileOutcome::Opened(
                        tilo_dialogs::portal::OpenedFile::from_bytes(
                            bytes.to_vec(),
                            *name,
                            reference.to_path_buf(),
                        ),
                    )
                },
            );
        let _ = sender.send(answer);
        receiver
    }
}

/// A listing that offers the app `app` for a file of the kind asked.
fn listing(app: &str) -> runtime_interface::tools::ToolReply {
    runtime_interface::tools::ToolReply {
        accepted: true,
        message: "listed".to_owned(),
        documents: vec![runtime_interface::tools::DocumentApp {
            id: app.to_owned(),
            name: app.to_owned(),
            is_default: true,
            icon: None,
            source: Some(runtime_interface::tools::AppKind::Tilo),
            artwork: None,
        }],
        ..runtime_interface::tools::ToolReply::default()
    }
}

/// The session opening the file it was asked to.
fn opened() -> runtime_interface::tools::ToolReply {
    runtime_interface::tools::ToolReply {
        accepted: true,
        message: "opened".to_owned(),
        ..runtime_interface::tools::ToolReply::default()
    }
}

/// The person adds two files from the workspace to a message and sends it: the window asks the
/// system's chooser for them, the message carries both and shows them, and pressing one opens it
/// in the app that opens its kind, through the system's open action.
#[test]
fn a_person_adds_two_files_to_a_message_and_opens_one() {
    let _settled = ui::motion::testing::settled();
    let picks = Picks::several(vec![
        ("Launch plan.pdf", b"%PDF-1.4 the launch plan"),
        ("notes.md", b"# Notes\n"),
    ]);
    let chooser: std::sync::Arc<dyn tilo_dialogs::FilePicker> = picks.clone();
    Session::choosing_files_with(&chooser);
    let (tools, served) =
        super::ToolsStub::serving_answers(vec![listing("so.tilo.notes"), opened()]);
    Session::opening_files_through(&tools);
    let (mut session, _workspace) = chat_with_an_agent();
    open_the_agents_conversation(&mut session);

    // The person writes the message, adds the files with the composer's Attach, and sends it.
    let (x, y) = crate::interaction::composer(session.window.harness());
    session.window.click_at(x, y);
    session.window.type_text("Here is the plan and the notes");
    session.window.harness().relayout();
    session.window.press_named("Attach");
    session.settle();
    let (x, y) = crate::interaction::send_button(session.window.harness());
    session.window.click_at(x, y);
    session.settle();

    // The chooser was asked for several files at once, and the message carries both of them.
    let asked = picks.asked();
    assert_eq!(asked.len(), 1, "the chooser was asked once");
    assert!(
        asked[0].is_multiple(),
        "the message takes more than one file: {:?}",
        asked[0]
    );
    let direct = conversation(&session, AGENT_NAME);
    let sent = messages(&session, &direct)
        .into_iter()
        .last()
        .expect("the message the person sent");
    let RtValue::List(files) = session
        .instance_host()
        .runtime()
        .read(&sent, "attachments")
        .expect("the message says what it carries")
    else {
        panic!("a message lists the files it carries");
    };
    let names = files
        .iter()
        .map(|file| match file {
            RtValue::Ref(at) => session
                .instance_host()
                .runtime()
                .read(&at.target, "name")
                .expect("an attachment says its name"),
            other => panic!("a message carries files, not {other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            RtValue::Text("Launch plan.pdf".to_owned()),
            RtValue::Text("notes.md".to_owned())
        ],
        "the message carries both files, in the order they were chosen"
    );

    // The window shows both with the message.
    let shown = transcript(&mut session);
    let message = shown.last().expect("the transcript draws the message");
    for name in ["Launch plan.pdf", "notes.md"] {
        assert!(
            message.text.contains(name),
            "the message shows {name:?}: {}",
            message.text
        );
    }

    // Pressing one opens it in the app that opens its kind, through the system's open action.
    session.window.press_named("Launch plan.pdf");
    session.settle();
    let open = served
        .asked()
        .into_iter()
        .find_map(|intent| match intent {
            runtime_interface::tools::ToolIntent::OpenContent { name, app, .. } => {
                Some((name, app))
            }
            _ => None,
        })
        .expect("the file reaches the system's open action");
    assert_eq!(open.0, "Launch plan.pdf", "the file the person pressed");
    assert_eq!(open.1, "so.tilo.notes", "the app that opens its kind");
}

/// A call the person's Join on the shell's roster asks Chat to join, delivered to a window process
/// as the dispatch delivers it: the action answers the channel, and the window comes up showing
/// it — its call,
/// with the way in — rather than leaving the person on the sidebar. Showing the channel is what
/// joins its call and takes the ask back (`chat_calls` holds the step a window takes there).
#[test]
fn a_join_asked_from_outside_shows_the_channels_call() {
    let mut session = Session::new(CHAT, "ada");
    let root = format!("tl:{CHAT}:{}", root_id(&session, CHAT));
    let new_channel = crate::change_marks::action_id(&mut session, &root, "New voice channel");
    let mut channel = Map::new();
    channel.insert("name".to_owned(), json!("Lounge"));
    let made = session
        .invoke(None, None, &root, &new_channel, &channel)
        .expect("the channel is made");
    let id = made
        .value
        .as_ref()
        .and_then(|value| value.get("id"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("the channel answers its id: {:?}", made.value))
        .to_owned();

    let join = crate::change_marks::action_id(&mut session, &root, "Join the call…");
    let expected = format!("tl:{CHAT}:{id}");
    let mut ask = Map::new();
    ask.insert("channel".to_owned(), json!(id));
    // The person pressed Join on the roster: the host that admitted the call attests their
    // press, which is what lets a delivered call move the window (a script's or an agent's
    // call leaves it as it was).
    let pressed = ui::tilo_actions::ActionContext {
        pressed: true,
        ..ui::tilo_actions::ActionContext::default()
    };
    let asked = session
        .invoke(None, Some(&pressed), &root, &join, &ask)
        .expect("the ask runs");
    assert_eq!(
        asked.resources,
        vec![expected],
        "the ask answers the channel, so the window comes up showing it"
    );
    session.settle();
    assert_eq!(
        session.hosted().window_title(),
        Some("Lounge"),
        "the window shows the channel's call, the page its own view gives it"
    );
    let names = session
        .controls()
        .into_iter()
        .map(|control| control.name)
        .collect::<Vec<_>>();
    assert!(
        names.iter().any(|name| name == "Join muted"),
        "with the call's way in: {names:?}"
    );
}

/// Ada's agent asking her Chat window for its history, a diff and a review of a restore is
/// answered as the agent reads, not as Ada does: her conversation with Bo, which the agent does
/// not read, shows in none of them, while her own history of the window still lists it.
#[test]
fn an_agent_asking_a_window_for_its_history_reads_only_what_it_reads() {
    use tilolang_tilo::runtime::{Actor, InvokeOutcome};
    let bus = Rc::new(Bus::default());
    let route = RouteSpec::app(CHAT, uuid::Uuid::new_v4());
    bus.member(MemberId::person("ada"), "Ada");
    bus.member(MemberId::person("bo"), "Bo");
    bus.member(MemberId::agent(AGENT, "ada"), AGENT_NAME);
    let workspace = route.cluster_id.to_string();
    let mut policy = policy::WorkspacePolicy::new(workspace.as_str(), "ada");
    policy
        .members
        .insert("bo".to_owned(), policy::Role::Editor.into());
    policy.grants.push(policy::Grant::new(
        format!("agent-member:{AGENT}"),
        policy::Grantee::agent(AGENT, "ada"),
        policy::TreePath::workspace(&workspace),
        tilo_action_types::KindSet::READ_UNDOABLE,
        policy::Answer::Allow,
        policy::Grantee::person("ada"),
    ));
    bus.grants_changed(&route, "ada", MemberAccess::person(policy, "ada"));
    let spec = spec_of(&route, "ada");
    let mut session = Session::on_bus_window(&bus, &route, spec, |hosted| {
        Window::in_harness_sized(hosted, (1280, 1600))
    });
    session.settle();
    let host = session.instance_host();
    let message_person = host
        .find_in_packages(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|action| action.name == "message_person")
                .map(|action| action.id.clone())
        })
        .expect("Chat's message_person");
    let ada = Actor::from(MemberId::person("ada"));
    let all = host.root_of(CHAT).expect("the conversations");
    let bo = RtValue::Actor(Actor::from(MemberId::person("bo")));
    let with_bo = match host
        .runtime()
        .invoke_action(
            &ada,
            (message_person.as_str(), vec![RtValue::resource(&all), bo]),
        )
        .expect("Ada messages Bo")
    {
        InvokeOutcome::Done(RtValue::Ref(at)) => (*at.target).clone(),
        other => panic!("the conversation: {other:?}"),
    };
    session.settle();
    person_says(&mut session, &with_bo, "The salaries sheet is ready");
    session.settle();
    let helper = Actor::from(MemberId::agent(AGENT, "ada"));
    assert!(
        !host.runtime().may_read(&helper, &with_bo),
        "the agent does not read her conversation with Bo"
    );
    let kept = with_bo.id_string();
    let root = tilolang_tilo::naming::package_resource_id(CHAT);
    let agent = || Some(ui::tilo_actions::ActionInvoker::agent(AGENT, "ada").acting_for("ada"));
    let args = |value: serde_json::Value| value.as_object().cloned().unwrap_or_default();
    let said = |answer: Result<ui::tilo_actions::ActionOutput, String>| {
        format!("{:?}", answer.map(|output| output.value))
    };
    let last = args(json!({ "last": 1000 }));
    let hers = session
        .invoke(None, None, &root, "history", &last)
        .expect("Ada's history");
    let first = hers
        .value
        .as_ref()
        .and_then(|value| value["versions"][0]["change"].as_str())
        .expect("a first version")
        .to_owned();
    assert!(
        said(Ok(hers)).contains(&kept),
        "Ada's history lists her conversation with Bo"
    );
    let history = said(session.invoke(agent(), None, &root, "history", &last));
    let from = args(json!({ "from": first }));
    let diff = said(session.invoke(agent(), None, &root, "diff", &from));
    let review = args(json!({ "version": first, "paths": [] }));
    let review = said(session.invoke(agent(), None, &root, "review-restore", &review));
    for (verb, answer) in [("history", history), ("diff", diff), ("review", review)] {
        assert!(
            !answer.contains(&kept) && !answer.contains("salaries"),
            "the agent's {verb} names her conversation with Bo: {answer}"
        );
    }
}
