//! Who else is in a conversation and who of them is writing, as the people at two devices see it:
//! each device's instance runs in its own host, on a connection to the same document, the broker
//! relays what each says of its person to the other, and names everyone by the workspace's member
//! list it hands each connection.

use super::*;
use tilolang_process::testing::Bus;

/// Whether the window says someone is typing.
fn says_typing(session: &mut Session) -> Option<String> {
    session
        .shown()
        .into_iter()
        .find(|text| text.contains("typing"))
}

/// The person's composer in the conversation the window shows.
fn composer(session: &mut Session) -> (f64, f64) {
    let root = session.hosted().view().expect("the window is connected");
    let tree = root
        .detail_tree()
        .expect("the window shows the conversation");
    let key = find(&tree, &|node| {
        matches!(node.props.get("placeholder"), Some(tilo_app_window::Value::Text(p)) if p == "Message #design")
    })
    .expect("the conversation has its composer")
    .key
    .clone();
    let key = format!("{}{key}", tilo_app_window::shell::DETAIL);
    let rect = widget_by_id(session.window.root(), &key)
        .expect("the composer is laid out")
        .get_rect();
    (rect.center().x, rect.center().y)
}

/// Ada and Bo, members of one workspace, each at a Chat window on its document, both in the
/// conversation #design, which Ada made.
fn ada_and_bo_in_design() -> (Session, Session) {
    let (_, ada, bo, _) = design_on_a_bus();
    (ada, bo)
}

/// [`ada_and_bo_in_design`], with the workspace's bus and the conversation's id.
fn design_on_a_bus() -> (Rc<Bus>, Session, Session, String) {
    let bus = Rc::new(Bus::default());
    bus.member(ui::tilo_actions::MemberId::person("ada"), "Ada");
    bus.member(ui::tilo_actions::MemberId::person("bo"), "Bo");
    let route = RouteSpec::app(CHAT, uuid::Uuid::new_v4());
    let mut ada = Session::on_bus(&bus, &route, spec_of(&route, "ada"));
    let new_channel = ada.identity_doing("Conversations", "new_channel");
    let made = ada.invoke_doing(&new_channel, &serde_json::json!({ "name": "design" }));
    let ui::tilo_actions::InvocationUpdate::Succeeded { output, .. } = made else {
        panic!("the channel was made: {made:?}");
    };
    let channel = output
        .resources
        .into_iter()
        .next()
        .expect("the channel it made");
    ada.settle();
    // Bo's window reads and writes the workspace's one store, as Ada's does.
    let mut bo = Session::on_bus(&bus, &route, spec_of(&route, "bo"));
    for session in [&mut ada, &mut bo] {
        let (x, y) = shown_at(session, "design");
        session.window.click_at(x, y);
        session.settle();
    }
    (bus, ada, bo, channel)
}

#[test]
fn a_person_writing_in_a_conversation_reads_as_typing_to_the_other_person_there_until_they_send() {
    let (mut ada, mut bo) = ada_and_bo_in_design();
    assert_eq!(says_typing(&mut bo), None, "nobody writes yet");

    // Nobody told Bo's window what Ada is called: his instance's connection heard it from the
    // workspace's member list.
    let (x, y) = composer(&mut ada);
    ada.window.click_at(x, y);
    ada.window.type_text("Shall we");
    ada.settle();
    bo.settle();
    assert_eq!(
        says_typing(&mut bo).as_deref(),
        Some("Ada is typing…"),
        "Bo reads Ada writing in the conversation: {:?}",
        bo.shown()
    );
    assert_eq!(
        says_typing(&mut ada),
        None,
        "Ada is not told she is typing herself"
    );

    // Ada sends: the draft is gone, and so is the typing.
    let (_, focused) = ada.window.harness().a11y_focus().unwrap();
    assert_eq!(focused.role(), ui::accesskit::Role::MultilineTextInput);
    assert_eq!(focused.label(), Some("Message"));
    let bounds = focused.bounds().unwrap();
    assert!((bounds.x0..bounds.x1).contains(&x) && (bounds.y0..bounds.y1).contains(&y));
    ada.window.press_key(ui::winit::keyboard::NamedKey::Enter);
    ada.settle();
    bo.settle();
    assert_eq!(
        says_typing(&mut bo),
        None,
        "once Ada sent, Bo no longer reads her typing: {:?}",
        bo.shown()
    );
    // Messages are virtual rows, separate from the page that carries typing.
    composer(&mut bo);
    let view = bo.hosted().view().unwrap();
    let mut received = 0;
    for list in view.lists() {
        if !list.starts_with(tilo_app_window::shell::DETAIL) {
            continue;
        }
        let Some(rows) = view.rows_of(&list) else {
            continue;
        };
        let rows = rows.borrow();
        for key in rows.rendered() {
            let row = rows.row(&key).unwrap();
            let Some(item) = find(row, &|n| n.kind == "ui.ListItem") else {
                continue;
            };
            if matches!(item.props.get("author"), Some(tilo_app_window::Value::Actor(a)) if a.name == "Ada")
                && find(row, &|n| n.props.values().any(|v| matches!(v, tilo_app_window::Value::Rich(r) if r.blocks.iter().any(|b| b.text == "Shall we")))).is_some()
            {
                received += 1;
            }
        }
    }
    assert_eq!(received, 1, "Bo reads Ada's message once");
}

#[test]
fn a_writer_whose_window_vanished_stops_reading_as_typing_when_they_go_quiet_with_nothing_else_happening()
 {
    let (mut ada, mut bo) = ada_and_bo_in_design();
    let (x, y) = composer(&mut ada);
    ada.window.click_at(x, y);
    ada.window.type_text("Shall we");
    ada.settle();
    bo.settle();
    assert_eq!(says_typing(&mut bo).as_deref(), Some("Ada is typing…"));
    // Ada's window is gone without a word: she never says she stopped. Bo's host wakes by itself
    // when she has been quiet long enough.
    drop(ada);
    let wait = bo
        .host
        .wakes_in()
        .expect("Bo's host wakes when Ada's typing runs out");
    assert!(
        wait <= ui::presence::COMPOSING_LINGER,
        "it wakes within the time a quiet writer lingers: {wait:?}"
    );
    let woke_at = tilo_process_services::time::now() + wait;
    tilo_process_services::time::testing::with_monotonic_time(woke_at, || bo.settle());
    assert_eq!(
        tilo_process_services::time::testing::with_monotonic_time(woke_at, || says_typing(&mut bo)),
        None,
        "at that wake Bo no longer reads Ada typing: {:?}",
        bo.shown()
    );
}

/// A bridge carries Dana in from Discord and says she types in #design, as an app's persona: Bo
/// and Ada both read "Dana (Discord) is typing…", whoever else is at the conversation, and
/// nobody here is said to type.
#[test]
fn someone_a_bridge_carries_in_reads_as_typing_by_their_name_there_and_never_as_a_person_here() {
    let (bus, mut ada, mut bo, channel) = design_on_a_bus();
    let bridge = Broker::on(
        &bus,
        RouteSpec::app("so.tilo.discord", uuid::Uuid::new_v4()),
        "ada",
    )
    .presence_line();
    let dana = collab_types::presence::Persona {
        service: "discord".into(),
        account: "3001".into(),
        name: "Dana".into(),
    };
    // The bridge holds the conversation by its published address; presence keys it by its id.
    let id = channel
        .strip_prefix(&format!("tl:{CHAT}:"))
        .expect("the channel's published address");
    let key = ui::presence::PresenceKey::resource(CHAT, id, "TextChannel");
    let say = |composing: bool| {
        bridge
            .say(&collab_types::presence::Said {
                key: key.clone(),
                payload: collab_types::presence::Payload::Composing { composing },
                persona: Some(dana.clone()),
            })
            .expect("the device takes the bridge's word");
    };
    say(true);
    for session in [&mut ada, &mut bo] {
        session.settle();
        assert_eq!(
            says_typing(session).as_deref(),
            Some("Dana (Discord) is typing…"),
            "the person carried in types, by their name on Discord: {:?}",
            session.shown()
        );
    }
    say(false);
    for session in [&mut ada, &mut bo] {
        session.settle();
        assert_eq!(
            says_typing(session),
            None,
            "she stopped: {:?}",
            session.shown()
        );
    }
}

/// Where `member`'s caret stands in each field `session`'s window shows, as its window holds
/// what its app's connection heard of them.
fn carets_of(session: &mut Session, member: &str) -> Vec<usize> {
    fn keys(widget: &dyn Widget, out: &mut Vec<ui::presence::PresenceKey>) {
        // A holder answers with the key of what it holds: each key once.
        if let Some(key) = ui::presence::capability::presence_key(widget)
            && !out.contains(&key)
        {
            out.push(key);
        }
        for child in widget.children() {
            keys(child, out);
        }
    }
    let mut fields = Vec::new();
    keys(session.window.root(), &mut fields);
    let member = ui::tilo_actions::MemberId::person(member);
    let heard = session.window.app().presence_ctx();
    fields
        .iter()
        .filter_map(|key| heard.caret_for(key, &member))
        .collect()
}

/// Ada and Bo at the one page of Field box, each at a window whose instance runs in a host, so
/// neither window has a connection of its own: Ada's caret in the page's title reaches Bo's
/// window at that title, and moves there when she moves it.
#[test]
fn a_caret_in_a_field_reaches_the_other_members_window_at_that_field_and_moves_with_them() {
    use ui::winit::keyboard::NamedKey;
    let bus = Rc::new(Bus::default());
    bus.member(ui::tilo_actions::MemberId::person("ada"), "Ada");
    bus.member(ui::tilo_actions::MemberId::person("bo"), "Bo");
    let route = RouteSpec::app(FIELDBOX, uuid::Uuid::new_v4());
    let mut ada = Session::on_bus_window(&bus, &route, spec_of(&route, "ada"), Window::live);
    let mut bo = Session::on_bus_window(&bus, &route, spec_of(&route, "bo"), Window::live);
    assert_eq!(
        carets_of(&mut bo, "ada"),
        Vec::<usize>::new(),
        "Ada types nowhere yet"
    );

    let (x, y) = shown_at(&mut ada, "Title");
    ada.window.click_at(x, y);
    ada.window.type_text("Plan");
    ada.settle();
    bo.settle();
    assert_eq!(
        carets_of(&mut bo, "ada"),
        vec!["Plan".len()],
        "Bo's window holds Ada's caret after what she typed, in the title"
    );

    ada.window.press_key(NamedKey::Home);
    ada.settle();
    bo.settle();
    assert_eq!(
        carets_of(&mut bo, "ada"),
        vec![0],
        "her caret moved to the title's start, and Bo's window moved it there"
    );
    assert_eq!(
        carets_of(&mut ada, "ada"),
        Vec::<usize>::new(),
        "Ada's own window holds no caret of hers beside her own"
    );
}
