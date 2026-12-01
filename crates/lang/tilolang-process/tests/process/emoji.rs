use super::*;

/// A picture as the workspace's emoji record keeps one: a PNG's signature, then its bytes.
fn picture() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.resize(64, 7);
    bytes
}

/// Ada's window, on a host of its own, over the workspace `bus` holds.
fn adas_window(bus: &Rc<Bus>) -> (TilolangProcess, Window, Sent, RouteSpec) {
    let route = RouteSpec::app(APP, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let (mut window, sent, _inbox) = instance_on(
        &mut host,
        spec(1, "ada", &route),
        counter(),
        &route,
        Rc::default(),
        bus,
    );
    settle_all(&mut host, &mut [&mut window], |_| false);
    (host, window, sent, route)
}

/// The workspace's policy with Ada in it as `role`, owned by Bo.
fn ada_as(route: &RouteSpec, role: tilo_action_policy::Role) -> tilo_action_policy::MemberAccess {
    let mut policy = tilo_action_policy::WorkspacePolicy::new(route.cluster_id.to_string(), "bo");
    policy.members.insert("ada".to_owned(), role.into());
    tilo_action_policy::MemberAccess::person(policy, "ada")
}

/// The calls of the emoji record's actions the window's connection sent, each with the press it
/// went under.
fn emoji_calls(sent: &Sent) -> Vec<(tilo_actions::remote::InvokeRequest, Option<u32>)> {
    sent.borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: tilo_actions::remote::RemoteActionMessage::Invoke(invoke),
                press,
            } if invoke.target.address.resource == tilo_workspace_emoji::KIND => {
                Some((invoke.clone(), *press))
            }
            _ => None,
        })
        .collect()
}

/// Ada's window is open when Bo adds `:dot:` at a device of his: the record read Ada's host
/// follows on the app's connection moves, and her window is sent the picture to draw `:dot:` with,
/// without opening again. The window reads nothing itself, and a workspace that holds no emoji
/// yet is one with none.
#[test]
fn an_emoji_another_member_adds_is_sent_to_an_open_window() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut ada, _sent, _route) = adas_window(&bus);
    assert_eq!(
        ada.emoji.as_deref(),
        Some(&[][..]),
        "the window is told the workspace has no emoji yet"
    );
    assert_eq!(ada.may_add_emoji, Some(true), "its owner may add the first");

    bus.emoji_added_by("bo", "dot", &picture()).unwrap();
    settle_all(&mut host, &mut [&mut ada], |_| false);

    assert_eq!(
        ada.emoji.as_deref().unwrap_or_default(),
        [patch::ShownEmoji {
            name: "dot".into(),
            picture: picture(),
        }],
        "the open window is sent `:dot:` to draw"
    );
}

/// What Ada adds at her window goes through the dispatch as the record's own action, called by the
/// app for her under the press she made it with, never written by the window's host: the device
/// makes it as her, and her window hears what it was added as. A picture added under its file's
/// name takes a free name made from it.
#[test]
fn an_emoji_added_at_a_window_is_the_apps_call_for_the_person_under_their_press() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut ada, sent, _route) = adas_window(&bus);

    ada.send(&[
        ToApp::Pressed(Some(42)),
        ToApp::AddEmoji {
            name: "dot".into(),
            after_file: false,
            picture: picture(),
        },
    ]);
    settle_all(&mut host, &mut [&mut ada], |_| false);

    let calls = emoji_calls(&sent);
    let [(call, press)] = calls.as_slice() else {
        panic!("one call of the record's action goes out: {calls:?}");
    };
    assert_eq!(call.target.provider, tilo_workspace_emoji::OWNER);
    assert_eq!(call.target.address.action, "add-emoji");
    assert_eq!(*press, Some(42), "the call goes under the window's press");
    assert!(
        call.context.is_none() && call.on_behalf_of.is_none() && call.signed.is_none(),
        "the app calls for the person its connection serves, claiming no one else: {call:?}"
    );
    assert!(
        !sent
            .borrow()
            .iter()
            .any(|request| matches!(request, CollabRequest::Document { .. })),
        "the host writes no record itself"
    );
    assert_eq!(ada.emoji_added, [Ok("dot".to_owned())]);
    let shown = ada.emoji.as_deref().unwrap_or_default();
    assert_eq!(
        shown.len(),
        1,
        "the window draws what the device made: {shown:?}"
    );

    ada.send(&[ToApp::AddEmoji {
        name: "Dot".into(),
        after_file: true,
        picture: picture(),
    }]);
    settle_all(&mut host, &mut [&mut ada], |_| false);
    assert_eq!(ada.emoji_added.last(), Some(&Ok("dot_2".to_owned())));
    assert_eq!(ada.emoji.as_ref().map(Vec::len), Some(2));
}

/// The workspace's roles decide at the gate: an editor removing someone else's emoji calls the
/// moderation removal, is refused, and reads why, and the emoji stays. A viewer's window does not
/// offer adding one.
#[test]
fn a_member_without_the_role_is_refused_removing_anyones_emoji() {
    let bus = Rc::new(Bus::default());
    let (mut host, mut ada, sent, route) = adas_window(&bus);
    bus.emoji_added_by("bo", "dot", &picture()).unwrap();
    bus.grants_changed(
        &route,
        "ada",
        ada_as(&route, tilo_action_policy::Role::Editor),
    );
    settle_all(&mut host, &mut [&mut ada], |_| false);
    assert_eq!(ada.may_add_emoji, Some(true), "an editor adds emoji");
    let notices = ada.notices.len();

    ada.send(&[ToApp::RemoveEmoji { name: "dot".into() }]);
    settle_all(&mut host, &mut [&mut ada], |_| false);

    let calls = emoji_calls(&sent);
    assert_eq!(
        calls
            .iter()
            .map(|(call, _)| call.target.address.action.as_str())
            .collect::<Vec<_>>(),
        ["remove-any-emoji"],
        "someone else's emoji goes by the moderation removal"
    );
    assert!(
        ada.notices.len() > notices,
        "the window says why it was not removed"
    );
    assert_eq!(ada.emoji.as_ref().map(Vec::len), Some(1), "the emoji stays");

    bus.grants_changed(
        &route,
        "ada",
        ada_as(&route, tilo_action_policy::Role::Viewer),
    );
    settle_all(&mut host, &mut [&mut ada], |_| false);
    assert_eq!(
        ada.may_add_emoji,
        Some(false),
        "a viewer's picker offers no add the gate would refuse"
    );
}
