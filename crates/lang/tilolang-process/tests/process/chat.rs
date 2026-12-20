//! Chat in a hosted window: the bar's New channel, run by the window as its own action — an
//! address on the app's root and no argument — makes a channel the app's own read holds.

use super::*;

const CHAT: &str = "so.tilo.chat";

/// Chat's instance in a workspace of its own.
fn chatting() -> (TilolangProcess, Window, Sent, Inbox, RouteSpec) {
    running_app("ada", CHAT, shipped(&shipped_dir().join("chat")).1)
}

/// The runtime the hosted instance runs over, as a handle of its own.
fn runtime(host: &TilolangProcess) -> tilolang_tilo::host::Host {
    super::sole_hosted(&host)
        .instance()
        .host()
        .expect("the runtime")
}

/// The channels the app's own read holds.
fn channels_of(runtime: &tilolang_tilo::host::Host) -> Vec<Value> {
    let root = runtime.root_of(CHAT).expect("the chat root");
    match runtime
        .runtime()
        .read(&root, "channels")
        .expect("the channels")
    {
        Value::List(items) => items,
        other => panic!("a list: {other:?}"),
    }
}

#[test]
fn the_bars_new_channel_makes_one() {
    let (mut host, mut window, _sent, _inbox, _route) = chatting();
    settle(&mut host, &mut window);

    // What the window does on the bar's New channel: the app's address and no argument. Every
    // argument the action takes has a default, so nothing is asked and the channel is made.
    let address = super::sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == "New channel")
        .expect("the app publishes the action that makes a channel")
        .address
        .clone();
    window.invoke_pressed(address);
    settle(&mut host, &mut window);
    assert!(
        window.form.is_none(),
        "nothing is asked of the person: {:?}",
        window.form.as_ref().map(|form| form.title.clone())
    );
    let chat = runtime(&host);
    let channels = channels_of(&chat);
    assert_eq!(
        channels.len(),
        1,
        "the bar made a channel: {channels:?}; the app said {:?}",
        window.notices
    );
    let Value::Ref(channel) = &channels[0] else {
        panic!("a channel is a resource: {:?}", channels[0]);
    };
    assert_eq!(
        chat.runtime()
            .read(&channel.target, "name")
            .expect("its name"),
        Value::text("new-channel"),
        "the channel is named by the words the action defaults to"
    );
}

/// Chat in a workspace of its own on `bus`, holding one channel the bar's New channel made, as
/// the workspace's owner Ada makes it: the channel, as a reference.
fn chatting_with_a_channel(
    bus: &Rc<Bus>,
) -> (
    TilolangProcess,
    Window,
    Sent,
    Inbox,
    RouteSpec,
    tilolang_tilo::runtime::value::RefValue,
) {
    let (mut host, mut window, sent, inbox, route) = running_on(
        "ada",
        CHAT,
        shipped(&shipped_dir().join("chat")).1,
        Rc::default(),
        bus,
    );
    settle(&mut host, &mut window);
    let new_channel = super::sole_hosted(&host)
        .published()
        .iter()
        .find(|action| action.action_label == "New channel")
        .expect("the app publishes New channel")
        .address
        .clone();
    window.invoke_pressed(new_channel);
    settle(&mut host, &mut window);
    let Value::Ref(channel) = channels_of(&runtime(&host))[0].clone() else {
        panic!("a channel is a resource");
    };
    (host, window, sent, inbox, route, channel)
}

/// `channel` renamed to `name`, as the action's address takes it.
fn rename(
    channel: &tilolang_tilo::runtime::value::RefValue,
    name: &str,
) -> (tilo_actions::ActionAddress, String) {
    (
        tilo_actions::ActionAddress::new(
            tilolang_tilo::naming::resource_id(CHAT, &channel.target.id_string()),
            "rename_channel",
        ),
        format!(
            "{}{}",
            tilo_actions::ARGUMENTS_JSON_PREFIX,
            serde_json::json!({ "name": name })
        ),
    )
}

/// `actor`'s call of `call`, delivered as the device that admitted it hands it on: with the role
/// it decided `actor` holds.
fn deliver_as(
    inbox: &Inbox,
    id: u64,
    (address, argument): (tilo_actions::ActionAddress, String),
    actor: tilo_actions::MemberId,
    role: tilo_action_policy::Role,
) {
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        id,
        invocation: tilo_actions::InvocationId::new(),
        resource: address.resource,
        action: address.action,
        argument: Some(argument),
        actor: actor.into(),
        context: None,
        role: Some(role),
    });
}

/// The name `channel` has now.
fn name_of(host: &TilolangProcess, channel: &tilolang_tilo::runtime::value::RefValue) -> Value {
    runtime(host)
        .runtime()
        .read(&channel.target, "name")
        .expect("its name")
}

/// Whether the call `id` was refused with `reason`.
fn refused_with(sent: &Sent, id: u64, reason: &str) -> bool {
    matches!(
        answered(sent, id),
        Some(tilo_actions::InvocationUpdate::Failed { error, .. })
            if format!("{error:?}").contains(reason)
    )
}

/// Ada's access in `workspace`, which Bob owns, as `role`.
fn ada_as(workspace: &str, role: tilo_action_policy::Role) -> tilo_action_policy::MemberAccess {
    let mut policy = tilo_action_policy::WorkspacePolicy::new(workspace, "bob");
    policy.members.insert("ada".to_owned(), role.into());
    tilo_action_policy::MemberAccess::person(policy, "ada")
}

const ONLY_MODERATORS: &str = "Only the workspace's moderators rename a channel";

/// A moderator renames a channel, whoever is at the window; a member the device says is no
/// moderator is refused, and reads why.
#[test]
fn a_moderator_renames_a_channel_and_anyone_else_reads_why_not() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut window, sent, inbox, _route, channel) = chatting_with_a_channel(&bus);

    deliver_as(
        &inbox,
        7,
        rename(&channel, "general"),
        tilo_actions::MemberId::person("bo"),
        tilo_action_policy::Role::Moderator,
    );
    settle(&mut host, &mut window);
    assert!(
        matches!(
            answered(&sent, 7),
            Some(tilo_actions::InvocationUpdate::Succeeded { .. })
        ),
        "a moderator's rename goes in: {:?}",
        answered(&sent, 7)
    );
    assert_eq!(name_of(&host, &channel), Value::text("general"));

    deliver_as(
        &inbox,
        8,
        rename(&channel, "random"),
        tilo_actions::MemberId::person("cy"),
        tilo_action_policy::Role::Editor,
    );
    settle(&mut host, &mut window);
    assert!(
        refused_with(&sent, 8, ONLY_MODERATORS),
        "an editor's rename is refused, saying why: {:?}",
        answered(&sent, 8)
    );
    assert_eq!(name_of(&host, &channel), Value::text("general"));
}

/// Ada's device makes her a viewer while her window is open: her rename is refused at once.
/// Made a moderator, her rename goes in, in the same window.
#[test]
fn a_role_changed_while_the_window_is_open_decides_the_next_rename() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut window, _sent, _inbox, route, channel) = chatting_with_a_channel(&bus);
    let workspace = route.cluster_id.to_string();
    let press = |window: &mut Window, name: &str| {
        let (address, argument) = rename(&channel, name);
        window.send(&[ToApp::Invoke {
            address,
            argument: Some(argument),
            by: tilo_render_protocol::patch::InvokedBy::Pressed(1),
        }]);
    };

    bus.grants_changed(
        &route,
        "ada",
        ada_as(&workspace, tilo_action_policy::Role::Viewer),
    );
    settle(&mut host, &mut window);
    press(&mut window, "general");
    settle(&mut host, &mut window);
    assert_eq!(
        name_of(&host, &channel),
        Value::text("new-channel"),
        "a viewer's rename is refused: the app said {:?}",
        window.notices
    );

    bus.grants_changed(
        &route,
        "ada",
        ada_as(&workspace, tilo_action_policy::Role::Moderator),
    );
    settle(&mut host, &mut window);
    press(&mut window, "general");
    settle(&mut host, &mut window);
    assert_eq!(
        name_of(&host, &channel),
        Value::text("general"),
        "made a moderator, her rename goes in: the app said {:?}",
        window.notices
    );
}

/// An agent calling through the app is held to its own role, never to that of the person at the
/// window: refused as an editor while Ada, the owner, watches; admitted as a moderator while Ada
/// is only a viewer.
#[test]
fn an_agents_call_is_decided_by_its_own_role_not_the_viewers() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut window, sent, inbox, route, channel) = chatting_with_a_channel(&bus);
    let agent = tilo_actions::MemberId::agent("helper", "ada");

    deliver_as(
        &inbox,
        7,
        rename(&channel, "general"),
        agent.clone(),
        tilo_action_policy::Role::Editor,
    );
    settle(&mut host, &mut window);
    assert!(
        refused_with(&sent, 7, ONLY_MODERATORS),
        "an editor agent is refused though the owner is at the window: {:?}",
        answered(&sent, 7)
    );
    assert_eq!(name_of(&host, &channel), Value::text("new-channel"));

    bus.grants_changed(
        &route,
        "ada",
        ada_as(
            &route.cluster_id.to_string(),
            tilo_action_policy::Role::Viewer,
        ),
    );
    settle(&mut host, &mut window);
    deliver_as(
        &inbox,
        8,
        rename(&channel, "general"),
        agent,
        tilo_action_policy::Role::Moderator,
    );
    settle(&mut host, &mut window);
    assert!(
        matches!(
            answered(&sent, 8),
            Some(tilo_actions::InvocationUpdate::Succeeded { .. })
        ),
        "a moderator agent's rename goes in though a viewer is at the window: {:?}",
        answered(&sent, 8)
    );
    assert_eq!(name_of(&host, &channel), Value::text("general"));
}

// A member's picture, as the picture the toolkit's fixture carries: the image's own bytes.
fn picture() -> collab_types::AvatarBytes {
    collab_types::AvatarBytes(
        collab_types::photo_bytes(ui::headless::FIXTURE_PICTURE).expect("the fixture picture"),
    )
}

// The Chat instance of `person`, as the host runs it.
fn chat_of(host: &TilolangProcess, person: &str) -> tilolang_tilo::host::Host {
    host.instances()
        .find(|hosted| hosted.spec().person == person)
        .unwrap_or_else(|| panic!("{person}'s Chat runs"))
        .instance()
        .host()
        .expect("the runtime")
}

// Open `place`, the sidebar item labelled so, in `window`.
fn open_place(window: &mut Window, place: &str) {
    let item = window
        .root
        .as_ref()
        .expect("the window shows the app")
        .of_kind("ui.NavItem")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&patch::Value::Text(place.to_owned())))
        .unwrap_or_else(|| panic!("the sidebar holds {place}"))
        .clone();
    assert!(
        item.events.contains_key("select"),
        "a place is selected: {:?}",
        item.events.keys().collect::<Vec<_>>()
    );
    window.fire(item.key, "select".to_owned());
}

// The key of the composer's rich input in the open conversation.
fn composer(window: &Window) -> String {
    window
        .detail
        .as_ref()
        .expect("the conversation is open")
        .first_of_kind("ui.RichInput")
        .expect("the conversation has a composer")
        .key
        .clone()
}

// The key the transcript's list stands under in the open conversation.
fn transcript(window: &Window) -> String {
    window
        .detail
        .as_ref()
        .expect("the conversation is open")
        .first_of_kind("ui.VirtualList")
        .expect("the conversation has a transcript")
        .key
        .clone()
}

/// A member's picture reaches another member's view of a message said before they set it: the
/// transcript's row names Ada as its author, and draws the picture she sets afterwards.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one scripted conversation reads whole: what each member says and what both read"
)]
fn a_members_picture_reaches_another_members_view_of_an_earlier_message() {
    let workspace = uuid::Uuid::new_v4();
    let route = RouteSpec::app(CHAT, workspace);
    let bus = Rc::new(Bus::default());
    let mut host = TilolangProcess::new(wake());
    let (mut ada, ..) = instance_on(
        &mut host,
        spec(1, "ada", &route),
        shipped(&shipped_dir().join("chat")).1,
        &route,
        Rc::default(),
        &bus,
    );
    let (mut bo, ..) = instance_on(
        &mut host,
        spec(2, "bo", &route),
        shipped(&shipped_dir().join("chat")).1,
        &route,
        Rc::default(),
        &bus,
    );
    let ada_id = ui::permissions::MemberId::person("ada");
    let bo_id = ui::permissions::MemberId::person("bo");
    bus.member(ada_id.clone(), "Ada");
    bus.member(bo_id, "Bo");
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);

    // Ada makes a channel and says something in it, through the window she looks at.
    let address = host
        .instances()
        .find(|hosted| hosted.spec().person == "ada")
        .expect("Ada's Chat runs")
        .published()
        .iter()
        .find(|action| action.action_label == "New channel")
        .expect("the app offers New channel")
        .address
        .clone();
    ada.invoke_pressed(address);
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    open_place(&mut ada, "new-channel");
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    let input = composer(&ada);
    let target = ada.detail_target.clone().expect("the channel is shown");
    ada.send(&[ToApp::EditRich {
        level: Level::Detail,
        target,
        key: input.clone(),
        edits: tilo_render_protocol::patch::rich::RichEdits {
            base: tilo_render_protocol::patch::rich::RichText::default(),
            now: typed_rich("Lunch is at noon."),
            record: false,
            accepted: false,
        },
        gesture: None,
        taken_at: None,
    }]);
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    ada.send(&[ToApp::Fire {
        level: Level::Detail,
        key: input,
        event: "submit".to_owned(),
        value: None,
        gesture: None,
    }]);
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    assert_eq!(
        messages_of(&chat_of(&host, "ada")),
        1,
        "the message is said in the channel"
    );

    // Bo opens the same conversation and reads Ada's message: its row names her, and her
    // picture is not one she set yet.
    open_place(&mut bo, "new-channel");
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    let list = transcript(&bo);
    let said = bo.detail.clone().expect("the conversation is open");
    bo.request_rows(Level::Detail, &said, 0, 10);
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    let author = |rows: &[patch::Node]| {
        let of = |value: &patch::Value| match value {
            patch::Value::Actor(author) => Some(author.clone()),
            patch::Value::Opt(Some(inner)) => match inner.as_ref() {
                patch::Value::Actor(author) => Some(author.clone()),
                _ => None,
            },
            _ => None,
        };
        // Each row the list draws wraps the item that names its author.
        rows.iter()
            .filter_map(|row| row.first_of_kind("ui.ListItem"))
            .find_map(|item| item.props.get("author").and_then(of))
            .expect("the transcript's row names its author")
    };
    let before = author(&bo.rows_of(&list));
    assert_eq!(before.name, "Ada", "the row names the member who said it");
    assert_eq!(before.picture, None, "she set no picture yet");

    // Ada sets a picture. Bo's view of the message she said earlier draws it, without the
    // message changing.
    let key = bo
        .rows_of(&list)
        .into_iter()
        .find(|row| row.first_of_kind("ui.ListItem").is_some())
        .unwrap()
        .key;
    bo.watched_row = Some((key.clone(), 0));
    bus.member_with_avatar(
        ui::permissions::MemberId::person("bo"),
        "Bo",
        Some(picture()),
    );
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    assert_eq!(bo.watched_row.take().unwrap().1, 0);
    bo.watched_row = Some((key.clone(), 0));
    bus.member_with_avatar(ada_id.clone(), "Ada", Some(picture()));
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    bo.request_rows(Level::Detail, &said, 0, 10);
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    assert_eq!(bo.watched_row.take().unwrap().1, 1);
    let after = author(&bo.rows_of(&list));
    assert_eq!(after.name, "Ada");
    assert_eq!(
        after.picture.as_deref(),
        Some(ui::headless::FIXTURE_PICTURE),
        "the message said before her picture now draws it"
    );
    bo.watched_row = Some((key, 0));
    bus.member_with_avatar(ada_id, "Ada", None);
    settle_all(&mut host, &mut [&mut ada, &mut bo], |_| false);
    assert_eq!(bo.watched_row.take().unwrap().1, 1);
    assert_eq!(author(&bo.rows_of(&list)).picture, None);
    assert_eq!(messages_of(&chat_of(&host, "bo")), 1);
}

// How many messages the channel of Ada's Chat holds.
fn messages_of(host: &tilolang_tilo::host::Host) -> usize {
    let root = host.root_of(CHAT).expect("the chat root");
    let Value::List(channels) = host
        .runtime()
        .read(&root, "channels")
        .expect("the channels")
    else {
        panic!("the channels are a list");
    };
    channels
        .into_iter()
        .filter_map(|channel| match channel {
            Value::Ref(channel) => Some(channel.target),
            _ => None,
        })
        .filter_map(|channel| match host.runtime().read(&channel, "messages") {
            Ok(Value::List(messages)) => Some(messages.len()),
            _ => None,
        })
        .sum()
}
