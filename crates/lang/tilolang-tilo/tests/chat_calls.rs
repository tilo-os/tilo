//! Chat's calls: who talks rings in the sidebar, how loud each person plays is this device's
//! own and is played the moment it is set and again on every join, and joining leaves the
//! microphone off.

use tilolang_runtime::{CallMember, CallStep, InvokeOutcome, UiNode, Value, ViewEvent};

use crate::fixtures::{Replica, Workspace, person, target, type_id};

const CHAT: &str = include_str!("../../../../apps/tl/chat/app.tl");
const CHAT_IDS: &str = include_str!("../../../../apps/tl/chat/app.ids");
const APP: &str = "so.tilo.chat";

fn call(r: &Replica, action: &str, args: Vec<Value>) -> Value {
    r.call(APP, action, args)
}

fn member(name: &str, mine: bool, speaking: bool) -> CallMember {
    CallMember {
        who: person(name),
        mine,
        speaking,
        muted: !speaking,
        deafened: false,
        camera: false,
        screen: false,
        volume: 100,
        bridged: None,
        handed: false,
    }
}

/// A voice channel called Lounge, with `people` in its call.
fn lounge(r: &Replica, people: &[CallMember]) -> Value {
    let all = Value::resource(&r.host.root_of(APP).unwrap());
    r.commit();
    let lounge = call(r, "new_voice_channel", vec![all, Value::text("Lounge")]);
    r.commit();
    let place = tilolang_runtime::platform::call_place(&target(&lounge));
    r.host.runtime().set_call(&place, people);
    lounge
}

fn label(node: &UiNode) -> Option<String> {
    match node.props.get("label") {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    }
}

/// Whether the flag `name` of `node` is set.
fn flag(node: &UiNode, name: &str) -> bool {
    match node.props.get(name) {
        Some(Value::Bool(on)) => *on,
        Some(Value::Int(n)) => *n != 0,
        _ => false,
    }
}

fn keyed(node: &UiNode, kind: &str, label_is: &str) -> String {
    node.of_kind(kind)
        .into_iter()
        .find(|n| label(n).as_deref() == Some(label_is))
        .unwrap_or_else(|| panic!("no {kind} {label_is}"))
        .key
        .clone()
}

/// The steps the window asked of the system's call.
fn steps(view: &mut tilolang_runtime::ViewInstance) -> Vec<CallStep> {
    view.poll_events()
        .into_iter()
        .filter_map(|event| match event {
            ViewEvent::Call { step, .. } => Some(step),
            _ => None,
        })
        .collect()
}

/// The steps the window asked of the system's call, each with the channel it was held on.
fn asked(view: &mut tilolang_runtime::ViewInstance) -> Vec<(String, CallStep)> {
    view.poll_events()
        .into_iter()
        .filter_map(|event| match event {
            ViewEvent::Call { target, step } => Some((target.item.unwrap_or_default(), step)),
            _ => None,
        })
        .collect()
}

/// Mutes bo for ada alone, then brings them back at the level they had: a device's own choice,
/// kept for it and played at once.
fn mute_and_restore(ada: &Replica, voice: &mut tilolang_runtime::ViewInstance) {
    let silence = keyed(voice.tree(), "ui.MenuItem", "Mute for me");
    voice.fire(&silence, "choose").unwrap();
    ada.commit();
    assert_eq!(
        steps(voice),
        vec![CallStep::Volume {
            member: "bo".into(),
            percent: 0
        }]
    );
    voice.poll_patches().unwrap();
    assert!(
        voice
            .tree()
            .of_kind("ui.MenuButton")
            .iter()
            .any(|b| label(b).as_deref() == Some("Muted for you")),
    );
    let silence = keyed(voice.tree(), "ui.MenuItem", "Mute for me");
    voice.fire(&silence, "choose").unwrap();
    ada.commit();
    assert_eq!(
        steps(voice),
        vec![CallStep::Volume {
            member: "bo".into(),
            percent: 50
        }]
    );
}

#[test]
fn whoever_talks_in_a_call_rings_under_its_channel() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(CHAT, CHAT_IDS)]);
    lounge(
        &ada,
        &[member("ada", true, false), member("bo", false, true)],
    );
    let sidebar = ada.view(APP);
    let rows = sidebar.tree().of_kind("ui.NavItem");
    let bo = rows
        .iter()
        .find(|row| row.props.get("person") == Some(&Value::Actor(person("bo"))))
        .expect("bo's row under the channel");
    assert!(
        flag(bo, "speaking"),
        "the talking person's face rings: {:?}",
        bo.props
    );
    let ada_row = rows
        .iter()
        .find(|row| row.props.get("person") == Some(&Value::Actor(person("ada"))))
        .expect("ada's row under the channel");
    assert!(!flag(ada_row, "speaking"), "a listener's does not");
    assert!(
        !format!("{:?}", bo.props.get("secondary")).contains("Speaking"),
        "the ring says it, not a word under the name"
    );
}

#[test]
fn how_loud_someone_plays_is_this_devices_own_and_plays_at_once_and_on_joining() {
    let (ada, loaded) =
        Replica::on_device("ada", "ada-laptop", Workspace::new(), &[(CHAT, CHAT_IDS)]);
    let meta = loaded[0].meta.clone();
    let channel = lounge(
        &ada,
        &[member("ada", true, false), member("bo", false, true)],
    );
    let mut voice = ada.host.open_resource(&target(&channel), None).unwrap();
    assert!(
        voice
            .tree()
            .of_kind("ui.MenuButton")
            .iter()
            .any(|b| label(b).as_deref() == Some("Volume 100%")),
        "bo plays as they arrive until the person sets otherwise"
    );

    // Half as loud: kept for this device and played at once.
    let half = keyed(voice.tree(), "ui.MenuItem", "Volume 50%");
    let fired = voice.fire(&half, "choose").unwrap();
    assert!(matches!(fired, InvokeOutcome::Done(_)), "{fired:?}");
    ada.commit();
    assert_eq!(
        steps(&mut voice),
        vec![CallStep::Volume {
            member: "bo".into(),
            percent: 50
        }],
        "the call plays bo at half at once"
    );
    let kept = tilolang_runtime::ResourceRef::root(
        format!(
            "devices/ada-laptop/{APP}/root-{}",
            type_id(&meta, "Hearing")
        ),
        type_id(&meta, "Hearing"),
    );
    let people = ada.read(&kept, "people");
    assert!(
        matches!(&people, Value::List(people) if people.len() == 1),
        "the level is kept under this device: {people:?}"
    );
    voice.poll_patches().unwrap();
    assert!(
        voice
            .tree()
            .of_kind("ui.MenuButton")
            .iter()
            .any(|b| label(b).as_deref() == Some("Volume 50%")),
        "and read back from it"
    );

    // Muted for ada alone, and back at the level they had.
    mute_and_restore(&ada, &mut voice);

    // Out of the call, joining joins muted and plays bo at the kept level: the microphone is
    // never turned on by joining.
    ada.host.runtime().set_call(
        &tilolang_runtime::platform::call_place(&target(&channel)),
        &[member("bo", false, true)],
    );
    voice.poll_patches().unwrap();
    // The system's call says its words through the window's own catalogue, which this host
    // has not: the button reads as its phrase.
    let join = voice
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|b| {
            matches!(
                label(b).as_deref(),
                Some("Join muted" | "tilolang-call-join")
            )
        })
        .expect("the call's Join muted")
        .key
        .clone();
    voice.fire(&join, "press").unwrap();
    assert_eq!(
        steps(&mut voice),
        vec![
            CallStep::Join,
            CallStep::Volume {
                member: "bo".into(),
                percent: 50
            }
        ],
        "joining asks no unmute, and plays bo as this device keeps them"
    );
}

/// A call the person moved here from another of their devices joins on its own, the way Chat
/// joins a call: the voice channel's view runs Chat's own join, levels and all, once, and a call
/// that is not handed joins only on a press.
#[test]
fn a_call_handed_from_another_device_joins_the_way_chat_joins() {
    let (ada, _) = Replica::on_device("ada", "ada-phone", Workspace::new(), &[(CHAT, CHAT_IDS)]);
    let channel = lounge(&ada, &[member("bo", false, true)]);
    let mut voice = ada.host.open_resource(&target(&channel), None).unwrap();
    assert!(
        voice.tree().of_kind("ui.Timer").is_empty(),
        "a call nobody handed here waits for a press"
    );

    let mut handed = member("ada", false, false);
    handed.handed = true;
    ada.host.runtime().set_call(
        &tilolang_runtime::platform::call_place(&target(&channel)),
        &[handed, member("bo", false, true)],
    );
    voice.poll_patches().unwrap();
    let timers = voice.tree().of_kind("ui.Timer");
    assert_eq!(timers.len(), 1, "the handed call is joined on its own");
    let clock = timers[0].key.clone();
    voice.fire(&clock, "tick").unwrap();
    ada.commit();
    assert_eq!(
        steps(&mut voice),
        vec![CallStep::Join],
        "the call is joined through Chat's own join"
    );
}

/// A call a window is asked to join from outside Chat — the shell's roster, a script — is joined
/// by the window the ask comes up in, which shows the channel the action answered: showing it
/// joins its call, and takes the ask back so no other window joins it again.
#[test]
fn a_window_asked_from_outside_joins_the_call_as_it_shows_the_channel() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(CHAT, CHAT_IDS)]);
    let all = Value::resource(&ada.host.root_of(APP).unwrap());
    ada.commit();
    // A voice channel, and its id as presence names a person's call by it.
    let channel = call(
        &ada,
        "new_voice_channel",
        vec![all.clone(), Value::text("Lounge")],
    );
    ada.commit();
    let id = target(&channel)
        .item
        .expect("a channel stands under the conversations");
    // What the roster runs when the person presses Join on someone in that call: it answers the
    // channel, which the window process shows in the window (what a delivered action made).
    let made = call(
        &ada,
        "join_voice_channel",
        vec![all, Value::text(id.clone())],
    );
    ada.commit();
    let shown = target(&made);
    assert_eq!(
        shown.item.as_deref(),
        Some(id.as_str()),
        "the ask answers the channel it names, so the window comes up showing it"
    );

    // Chat's window comes up on that channel: showing it joins the call.
    let mut window = ada.view(APP);
    assert!(window.show(&shown).unwrap(), "the window shows the channel");
    ada.commit();
    assert_eq!(
        asked(&mut window),
        vec![(id, CallStep::Join)],
        "the window joins the channel the ask named, as the system's call step"
    );
    window.poll_patches().unwrap();

    // The ask is taken back: showing the channel once more joins nothing.
    assert!(window.show(&shown).unwrap());
    ada.commit();
    assert!(
        asked(&mut window).is_empty(),
        "the ask is taken back, so no second window joins it again"
    );
}

/// A channel shown in a window nobody asked to join — the person moving to it, a search hit —
/// opens as it does, and joins nothing: joining a call is the person's own step.
#[test]
fn a_window_showing_a_channel_joins_nothing_unasked() {
    let (ada, _) = Replica::new("ada", Workspace::new(), &[(CHAT, CHAT_IDS)]);
    let all = Value::resource(&ada.host.root_of(APP).unwrap());
    ada.commit();
    let channel = call(&ada, "new_voice_channel", vec![all, Value::text("Lounge")]);
    ada.commit();

    let mut window = ada.view(APP);
    assert!(
        window.show(&target(&channel)).unwrap(),
        "the window shows the channel"
    );
    ada.commit();
    assert!(
        asked(&mut window).is_empty(),
        "a plain visit to a channel joins nothing"
    );
}
