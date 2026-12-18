//! The `YouTube` client (`apps/tl/tube`), as people and the player drive it: a video watched
//! without touching the playhead is remembered where it got to, a playback that fails says why
//! and can be asked for again, a playlist shows its own videos in its maker's order and plays
//! from the first, each member's watch history and playback preferences are their own, and the
//! watch queue plays in the order videos were added to it.

use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, Role, TreePath, WorkspacePolicy};
use tilo_action_types::KindSet;
use tilolang_runtime::store::Store as _;
use tilolang_runtime::{Actor, InvokeOutcome, Meta, ResourceRef, UiNode, Value};

use crate::fixtures::{Replica, Workspace, field_id, nodes, person};
/// `name`'s access in the workspace: what the app's actions reach outside for is allowed, as an
/// install grants the effects an app declares, so these tests drive the app's own logic.
fn access(name: &str) -> MemberAccess {
    let mut policy = WorkspacePolicy::new("workspace", "ada");
    policy.members.insert("bo".to_owned(), Role::Editor.into());
    policy.grants.push(Grant::new(
        "the app's effects",
        Grantee::person(name),
        TreePath::workspace("workspace").app(TUBE).rest(),
        KindSet::OUTSIDE,
        Answer::Allow,
        Grantee::person("ada"),
    ));
    MemberAccess::person(policy, name)
}

/// A replica of `doc` for `name`, running the client with its effects allowed.
fn replica(name: &str, doc: Workspace) -> (Replica, Meta) {
    // The shared player comes first: a package compiles against the ones loaded before it.
    let (replica, packages) = Replica::access(
        name,
        doc,
        &[(PLAYBACK_SOURCE, PLAYBACK_IDS), (SOURCE, IDS)],
        Some(access(name)),
    );
    load_platform(&replica.host);
    (replica, packages.last().unwrap().meta.clone())
}

/// The platform's packages the client's source names, as the window's host holds them: its
/// presses reach the session's own actions, served by the device.
fn load_platform(host: &Host) {
    for meta in tilolang_tilo::platform::named_platform_packages(SOURCE)
        .expect("the platform's packages read")
    {
        host.runtime()
            .load_foreign(meta)
            .expect("the platform package loads");
    }
}

const TUBE: &str = "so.tilo.tube";
const SOURCE: &str = concat!(
    include_str!("../../../../apps/tl/tube/app.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0001-a-subscriptions-feed.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0002-a-channel.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0003-a-video-playing.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0004-search-results.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0005-no-subscriptions-yet.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0006-youtube-cannot-be-reached.scenario.tl"),
    "\n",
    include_str!("../../../../apps/tl/tube/0007-a-watch-history.scenario.tl"),
);
const IDS: &str = include_str!("../../../../apps/tl/tube/app.ids");
/// The shared player Tube plays through: the session's own type lives there.
const PLAYBACK: &str = "so.tilo.playback";
const PLAYBACK_SOURCE: &str = include_str!("../../../../apps/tl/playback/app.tl");
const PLAYBACK_IDS: &str = include_str!("../../../../apps/tl/playback/app.ids");

fn call(replica: &Replica, meta: &Meta, action: &str, args: Vec<Value>) -> Value {
    let id = meta
        .actions
        .iter()
        .find(|a| a.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    match replica
        .host
        .runtime()
        .invoke_action(&person(&replica.name), (id.as_str(), args))
        .unwrap()
    {
        InvokeOutcome::Done(value) => value,
        other => panic!("{action}: {other:?}"),
    }
}

fn seed(replica: &Replica, meta: &Meta, name: &str) {
    let scenario = meta
        .scenarios
        .iter()
        .find(|scenario| scenario.name == name)
        .unwrap_or_else(|| panic!("the scenario {name}"))
        .action
        .clone();
    // The client's first scenario is its seed: what YouTube holds comes in through the YouTube
    // origin, from the sample YouTube, before the scenario follows, likes and watches it.
    if meta
        .scenarios
        .first()
        .is_some_and(|first| first.name == name)
    {
        replica.host.root_of(TUBE).unwrap();
        tilolang_youtube::sample::take_in(&replica.host, TUBE, "2026-11-22T12:00:00Z").unwrap();
    }
    replica
        .host
        .runtime()
        .invoke_action(&person(&replica.name), (scenario.as_str(), vec![]))
        .unwrap();
}

/// Every item of the collection `field` of `at`.
fn items(replica: &Replica, at: &ResourceRef, field: &str) -> Vec<ResourceRef> {
    match replica.read(at, field) {
        Value::List(items) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::Ref(at) => Some((*at.target).clone()),
                _ => None,
            })
            .collect(),
        other => panic!("a collection: {other:?}"),
    }
}

fn text(value: Value) -> String {
    match value {
        Value::Text(text) => text,
        other => panic!("not a text: {other:?}"),
    }
}

/// The video keyed `key` the client holds.
fn video(replica: &Replica, meta: &Meta, root: &ResourceRef, key: &str) -> ResourceRef {
    let key_id = field_id(meta, "Video", "key");
    items(replica, root, &field_id(meta, "YouTube", "videos"))
        .into_iter()
        .find(|at| replica.read(at, &key_id) == Value::text(key))
        .unwrap_or_else(|| panic!("the video {key} is held"))
}

/// The first node of `kind` in `view`, after what the view drew since the last look.
fn drawn(view: &mut tilolang_runtime::ViewInstance, kind: &str) -> UiNode {
    view.poll_patches().unwrap();
    let node = view
        .tree()
        .first_of_kind(kind)
        .unwrap_or_else(|| panic!("a {kind} is drawn"));
    (*node).clone()
}

/// The key of the button `view` draws with `label`.
fn button(view: &mut tilolang_runtime::ViewInstance, label: &str) -> String {
    view.poll_patches().unwrap();
    nodes(view.tree())
        .into_iter()
        .find(|node| {
            node.kind == "ui.Button" && node.props.get("label") == Some(&Value::text(label))
        })
        .unwrap_or_else(|| panic!("a button saying {label}"))
        .key
        .clone()
}

/// Every node the window shows, the rows of its lists and grids included: a virtual list or grid
/// builds the rows it shows only when the window asks for them, as `view.row` does, so a read of
/// the tree alone would miss every card a person sees.
fn shown_nodes(view: &mut tilolang_runtime::ViewInstance) -> Vec<UiNode> {
    view.poll_patches().unwrap();
    let mut out: Vec<UiNode> = nodes(view.tree()).into_iter().cloned().collect();
    let lists: Vec<String> = out
        .iter()
        .filter(|node| {
            matches!(
                node.kind.as_str(),
                "list" | "ui.VirtualList" | "ui.TreeView" | "ui.MediaGrid"
            )
        })
        .map(|node| node.key.clone())
        .collect();
    for key in lists {
        let len = view.list_len(&key).unwrap_or(0);
        for at in 0..len {
            if let Ok(Some(row)) = view.row(&key, at) {
                out.extend(nodes(row).into_iter().cloned());
            }
        }
    }
    out
}

/// The text `view` draws of the nodes of `kind`, by the prop it shows it in, in the order they
/// stand.
fn named(view: &mut tilolang_runtime::ViewInstance, kind: &str, prop: &str) -> Vec<String> {
    shown_nodes(view)
        .into_iter()
        .filter(|node| node.kind == kind)
        .filter_map(|node| match node.props.get(prop) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The rows of the window's list, each as it builds when the window asks for it: a long list
/// builds only the rows in view.
fn rows(view: &mut tilolang_runtime::ViewInstance) -> Vec<UiNode> {
    view.poll_patches().unwrap();
    let Some(list) = view.tree().first_of_kind("ui.VirtualList") else {
        return Vec::new();
    };
    let list = list.key.clone();
    let len = view.list_len(&list).unwrap_or(0);
    (0..len)
        .filter_map(|at| view.row(&list, at).unwrap().cloned())
        .collect()
}

/// What each row of the window's list is called, in the order they stand.
fn row_titles(view: &mut tilolang_runtime::ViewInstance) -> Vec<String> {
    rows(view)
        .into_iter()
        .flat_map(|row| {
            nodes(&row)
                .into_iter()
                .filter(|node| node.kind == "ui.ListRow")
                .filter_map(|node| match node.props.get("title") {
                    Some(Value::Text(title)) => Some(title.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The client seeded from its first scenario, its root and the videos it holds.
struct Client {
    ada: Replica,
    meta: Meta,
    root: ResourceRef,
}

fn client() -> Client {
    let (ada, meta) = replica("ada", Workspace::new());
    let root = ada.host.root_of(TUBE).unwrap();
    seed(&ada, &meta, "a subscriptions feed");
    ada.commit();
    Client { ada, meta, root }
}

/// One watch entry of the client, by the video's key and whose it is.
fn history_entry(
    replica: &Replica,
    meta: &Meta,
    root: &ResourceRef,
    key: &str,
    whos: Option<&str>,
) -> Option<ResourceRef> {
    let key_id = field_id(meta, "WatchEntry", "key");
    let member_id = field_id(meta, "WatchEntry", "member");
    items(replica, root, &field_id(meta, "YouTube", "history"))
        .into_iter()
        .find(|at| {
            if replica.read(at, &key_id) != Value::text(key) {
                return false;
            }
            let member = replica.read(at, &member_id);
            match (whos, member) {
                (Some(who), Value::Opt(Some(held))) => *held == Value::Actor(person(who)),
                (None, Value::Opt(None)) => true,
                _ => false,
            }
        })
}

/// What a history entry says the person's place in the video was.
fn progress_of(replica: &Replica, meta: &Meta, entry: &ResourceRef) -> Value {
    replica.read(entry, &field_id(meta, "WatchEntry", "progress"))
}

/// Presses the page's Play, as a person starts the video, and answers the window: the page draws
/// the session's player once the video plays, and the poster and Play stand there until it does.
fn play_it(page: &mut tilolang_runtime::ViewInstance, replica: &Replica) {
    let play = button(page, "Play");
    page.press(&play).unwrap();
    replica.commit();
    page.poll_patches().unwrap();
}

/// The page's player, after the person started the video there.
fn started(page: &mut tilolang_runtime::ViewInstance, replica: &Replica) -> UiNode {
    play_it(page, replica);
    drawn(page, "ui.VideoPlayer")
}

/// The player reports where it got to while it played, and the video's history keeps it: a video
/// watched without touching the playhead is left where it was watched to.
#[test]
fn the_player_reporting_where_it_got_to_is_remembered_in_the_history() {
    let (ada, meta) = replica("ada", Workspace::new());
    let root = ada.host.root_of(TUBE).unwrap();
    seed(&ada, &meta, "a video playing");
    ada.commit();
    let magnet = video(&ada, &meta, &root, "v-magnet");
    let mut page = ada.host.open_resource(&magnet, None).unwrap();
    let player = started(&mut page, &ada).key;

    // The player says it got six tenths of the way in: the history entry the page's own person
    // watched moves there.
    page.fire_with(&player, "progress", Some(&Value::Float(0.6)))
        .unwrap();
    ada.commit();
    let entry = history_entry(&ada, &meta, &root, "v-magnet", Some("ada"))
        .expect("the entry the scenario seeded");
    assert_eq!(progress_of(&ada, &meta, &entry), Value::Float(0.6));

    // Played to its last seconds, the video is watched whole rather than left at the credits: a
    // resume starts it again.
    page.fire_with(&player, "progress", Some(&Value::Float(0.995)))
        .unwrap();
    ada.commit();
    let entry = history_entry(&ada, &meta, &root, "v-magnet", Some("ada"))
        .expect("the entry the scenario seeded");
    assert_eq!(progress_of(&ada, &meta, &entry), Value::Float(0.0));
}

/// A video the player cannot show says why, in its own words, and Try again asks the service for
/// the address again.
#[test]
fn a_playback_that_fails_says_why_and_try_again_asks_again() {
    let (ada, meta) = replica("ada", Workspace::new());
    let root = ada.host.root_of(TUBE).unwrap();
    seed(&ada, &meta, "a video playing");
    ada.commit();
    let magnet = video(&ada, &meta, &root, "v-magnet");
    let mut page = ada.host.open_resource(&magnet, None).unwrap();
    let player = started(&mut page, &ada).key;

    page.fire_with(
        &player,
        "fail",
        Some(&Value::List(vec![
            Value::text("YouTube refused this stream (403)"),
            Value::Float(0.0),
        ])),
    )
    .unwrap();
    ada.commit();
    let banner = drawn(&mut page, "ui.Banner");
    assert_eq!(
        banner.props.get("title"),
        Some(&Value::text("This video won't play here")),
        "the page says the video will not play here"
    );
    assert_eq!(
        banner.props.get("message"),
        Some(&Value::text("YouTube refused this stream (403)")),
        "and why, in the engine's words"
    );
    assert_eq!(
        banner.props.get("action"),
        Some(&Value::text("Try again")),
        "with the way to ask again"
    );

    page.fire(&banner.key, "act").unwrap();
    ada.commit();
    let stream = field_id(&meta, "Video", "stream");
    assert_eq!(
        ada.read(&magnet, &stream),
        Value::text("https://media.example/v-magnet.mp4"),
        "the address stays the service's to write: only it writes a video's `stream`"
    );
    assert!(
        !ada.host.store().pending_effects().is_empty(),
        "and the service is asked for the address again"
    );
}

/// A playlist shows the videos it holds, in the order its maker put them, and Play all plays its
/// first: not the videos of whoever made it.
#[test]
fn a_playlist_shows_its_own_videos_in_order_and_plays_the_first() {
    let client = client();
    let Client { ada, meta, root } = &client;
    let playlists = items(ada, root, &field_id(meta, "YouTube", "playlists"));
    let science = playlists
        .into_iter()
        .find(|at| ada.read(at, &field_id(meta, "Playlist", "key")) == Value::text("pl-science"))
        .expect("the playlist the scenario seeded");
    let mut page = ada.host.open_resource(&science, None).unwrap();
    let titles = named(&mut page, "ui.MediaCard", "title");
    assert_eq!(
        titles,
        [
            "Why undersea cables do not break",
            "Why every magnet you own is lying to you"
        ],
        "the playlist's own videos, older first, as its maker ordered them"
    );

    ada.commit();
    let play_all = button(&mut page, "Play all");
    page.press(&play_all).unwrap();
    ada.commit();
    let first = video(ada, meta, root, "v-wires");
    let entry = history_entry(ada, meta, root, "v-wires", Some("ada"))
        .expect("playing the playlist's first video watched it");
    assert_eq!(
        ada.read(&first, &field_id(meta, "Video", "key")),
        Value::text("v-wires")
    );
    assert_eq!(progress_of(ada, meta, &entry), Value::Float(0.0));
}

/// Each member reads their own watch history: what one watched is sealed to their devices, and
/// not in the other's.
#[test]
fn a_members_watch_history_is_their_own() {
    let client = client();
    let Client { ada, meta, root } = &client;
    // Bo's device takes in what Ada's sends it as a member's device does: only what Bo reads.
    let (bo, _) = replica("bo", Workspace::new());
    ada.send_to(&bo);

    let cache = video(ada, meta, root, "v-cache");
    let bread = video(ada, meta, root, "v-bread");
    call(
        ada,
        meta,
        "progress",
        vec![Value::resource(&cache), Value::Float(0.25)],
    );
    call(
        &bo,
        meta,
        "progress",
        vec![Value::resource(&bread), Value::Float(0.5)],
    );
    ada.commit();
    bo.commit();
    ada.send_to(&bo);
    bo.send_to(ada);

    // Each entry is sealed to its watcher's devices: the other's replica has none of it.
    assert!(
        history_entry(&bo, meta, root, "v-cache", Some("ada")).is_none(),
        "bo's device reads nothing of what ada watched"
    );
    assert!(
        history_entry(ada, meta, root, "v-bread", Some("bo")).is_none(),
        "ada's device reads nothing of what bo watched"
    );
    let cache_entry =
        history_entry(ada, meta, root, "v-cache", Some("ada")).expect("ada's own entry");
    let bread_entry =
        history_entry(&bo, meta, root, "v-bread", Some("bo")).expect("bo's own entry");
    let mut hers = ada.host.open_resource(&cache_entry, None).unwrap();
    let hers = row_titles(&mut hers);
    assert!(
        hers.contains(&"A cache is a lie your computer tells you".to_owned()),
        "ada's history holds what she watched: {hers:?}"
    );
    assert!(
        !hers.contains(&"Bread in a one-metre kitchen".to_owned()),
        "and not what bo watched: {hers:?}"
    );
    let mut his = bo.host.open_resource(&bread_entry, None).unwrap();
    let his = row_titles(&mut his);
    assert!(
        his.contains(&"Bread in a one-metre kitchen".to_owned()),
        "bo's history holds what he watched: {his:?}"
    );
    assert!(
        !his.contains(&"A cache is a lie your computer tells you".to_owned()),
        "and not what ada watched: {his:?}"
    );
}

/// Playback preferences are each member's own: one turns autoplay on, the other picks a quality,
/// and neither reads the other's.
#[test]
fn playback_preferences_are_each_members_own() {
    let client = client();
    let Client { ada, meta, root } = &client;
    let (bo, _) = replica("bo", ada.doc.fork());
    ada.sync_with(&bo);

    call(
        ada,
        meta,
        "set_autoplay",
        vec![Value::resource(root), Value::Bool(true)],
    );
    call(
        &bo,
        meta,
        "set_quality",
        vec![Value::resource(root), Value::text("480p")],
    );
    ada.commit();
    bo.commit();
    ada.sync_with(&bo);

    let prefs = |replica: &Replica, who: &str| -> Vec<Value> {
        let member_id = field_id(meta, "PlaybackPrefs", "member");
        items(replica, root, &field_id(meta, "YouTube", "playback"))
            .into_iter()
            .find(|at| replica.read(at, &member_id) == Value::Actor(person(who)))
            .map(|at| {
                [
                    replica.read(&at, &field_id(meta, "PlaybackPrefs", "autoplay")),
                    replica.read(&at, &field_id(meta, "PlaybackPrefs", "quality")),
                ]
                .to_vec()
            })
            .unwrap_or_default()
    };
    assert_eq!(
        prefs(&bo, "ada"),
        [Value::Bool(true), Value::text("auto")],
        "ada's record reached bo's device, with her autoplay and no quality of her own"
    );
    assert_eq!(
        prefs(ada, "bo"),
        [Value::Bool(false), Value::text("480p")],
        "and bo's is his: no autoplay, and the quality he chose"
    );
}

/// The playback package's metadata, where the shared session's own type lives.
fn playback_meta(replica: &Replica) -> Meta {
    replica
        .host
        .packages()
        .iter()
        .find(|package| package.meta.app == PLAYBACK)
        .expect("the shared player is loaded")
        .meta
        .clone()
}

/// The session the client root plays through.
fn session_of(replica: &Replica, meta: &Meta, root: &ResourceRef) -> ResourceRef {
    match replica.read(root, &field_id(meta, "YouTube", "playing")) {
        Value::Opt(Some(held)) => match *held {
            Value::Ref(at) => (*at.target).clone(),
            other => panic!("the session is a resource: {other:?}"),
        },
        other => panic!("the client plays nothing: {other:?}"),
    }
}

/// A field of the session, as the player's reports left it.
fn played(replica: &Replica, playback: &Meta, session: &ResourceRef, field: &str) -> Value {
    replica.read(session, &field_id(playback, "Playback", field))
}

/// Playing a video is the shared session, and the player's own reports move it: what plays,
/// where its bytes come from and how long it runs are the session's, so the shell's live card,
/// the media keys and another device read what the person watches here.
#[test]
fn playing_a_video_is_the_shared_session_and_the_player_moves_it() {
    let (ada, meta) = replica("ada", Workspace::new());
    let root = ada.host.root_of(TUBE).unwrap();
    seed(&ada, &meta, "a video playing");
    ada.commit();
    let playback = playback_meta(&ada);
    let magnet = video(&ada, &meta, &root, "v-magnet");

    call(&ada, &meta, "play", vec![Value::resource(&magnet)]);
    ada.commit();
    let session = session_of(&ada, &meta, &root);
    assert_eq!(
        played(&ada, &playback, &session, "track"),
        Value::text("v-magnet")
    );
    assert_eq!(
        played(&ada, &playback, &session, "title"),
        Value::text("Why every magnet you own is lying to you")
    );
    assert_eq!(
        played(&ada, &playback, &session, "artist"),
        Value::text("Veritasium")
    );
    assert_eq!(
        played(&ada, &playback, &session, "source"),
        Value::text("https://media.example/v-magnet.mp4"),
        "the address the player opens is the session's, so every device plays the same bytes"
    );
    assert_eq!(
        played(&ada, &playback, &session, "length"),
        Value::Float(1342.0)
    );
    // The session's state is the player's own kind of playback, kept as the package declares it:
    // the record reads as the case `playing`, beside the session it stands in.
    let playing = playback
        .enums
        .iter()
        .flat_map(|declared| declared.variants.iter())
        .find(|variant| variant.name == "playing")
        .map(|variant| variant.id.clone())
        .expect("the player declares its playing state");
    match played(&ada, &playback, &session, "state") {
        Value::Enum(case) => assert_eq!(
            case.variant, playing,
            "the session plays the video: {case:?}"
        ),
        other => panic!("the session's state is a playback state: {other:?}"),
    }

    // The page's player is the session's: its play state and place come from it, and what the
    // person presses there writes back into it.
    let mut page = ada.host.open_resource(&magnet, None).unwrap();
    let player = drawn(&mut page, "ui.VideoPlayer");
    assert!(
        matches!(player.props.get("playing"), Some(Value::Bool(true))),
        "the page's player plays what the session plays: {:?}",
        player.props.get("playing")
    );
    page.fire_with(&player.key, "progress", Some(&Value::Float(0.6)))
        .unwrap();
    ada.commit();
    let Value::Float(at) = played(&ada, &playback, &session, "at") else {
        panic!("the session holds a place");
    };
    assert!(
        (at - 805.2).abs() < 0.01,
        "six tenths of the video, as the player reported it: {at}"
    );
    page.fire_with(&player.key, "seek", Some(&Value::Float(0.25)))
        .unwrap();
    ada.commit();
    let Value::Float(at) = played(&ada, &playback, &session, "at") else {
        panic!("the session holds a place");
    };
    assert!(
        (at - 335.5).abs() < 0.01,
        "a quarter of the way in, where the person moved the playhead: {at}"
    );
    page.fire_with(&player.key, "set_playing", Some(&Value::Bool(false)))
        .unwrap();
    ada.commit();
    let paused = playback
        .enums
        .iter()
        .flat_map(|declared| declared.variants.iter())
        .find(|variant| variant.name == "paused")
        .map(|variant| variant.id.clone())
        .expect("the player declares its paused state");
    match played(&ada, &playback, &session, "state") {
        Value::Enum(case) => assert_eq!(
            case.variant, paused,
            "pausing in the player pauses the session: {case:?}"
        ),
        other => panic!("the session's state is a playback state: {other:?}"),
    }
}

/// Autoplay moves the session on to the next video of its queue, and that video is what the
/// person watched: the session plays it and the history keeps it.
#[test]
fn autoplay_moves_the_session_to_the_next_video() {
    let client = client();
    let Client { ada, meta, root } = &client;
    let playback = playback_meta(ada);
    call(ada, meta, "play_queue", vec![Value::resource(root)]);
    call(
        ada,
        meta,
        "set_autoplay",
        vec![Value::resource(root), Value::Bool(true)],
    );
    ada.commit();
    let session = session_of(ada, meta, root);
    assert_eq!(
        played(ada, &playback, &session, "track"),
        Value::text("v-rehearsal"),
        "the queue's oldest video plays first"
    );
    let queue = field_id(meta, "YouTube", "queue");
    assert_eq!(
        items(ada, root, &queue).len(),
        2,
        "two videos wait on the queue"
    );

    // The player reports the end of the video: what follows plays.
    call(
        ada,
        meta,
        "autoplay_next",
        vec![
            Value::resource(root),
            Value::resource(&session),
            Value::Float(1.0),
        ],
    );
    ada.commit();
    assert_eq!(
        played(ada, &playback, &session, "track"),
        Value::text("v-bread"),
        "the session moved on to the queue's next video"
    );
    history_entry(ada, meta, root, "v-bread", Some("ada"))
        .expect("the next video is what the person watched now");
}

/// The watch queue keeps the order videos were added in: Play all plays the video that was put on
/// it first, not the one added last.
#[test]
fn the_watch_queue_plays_in_the_order_videos_were_added() {
    let client = client();
    let Client { ada, meta, root } = &client;
    // The scenario puts the rehearsal on the queue first, then the bread; two more go on it in
    // the order they are added.
    let queue_field = field_id(meta, "YouTube", "queue");
    for key in ["v-phone", "v-cache"] {
        let at = video(ada, meta, root, key);
        call(
            ada,
            meta,
            "watch_later",
            vec![Value::resource(&at), Value::Bool(true)],
        );
    }
    ada.commit();
    let queued: Vec<String> = items(ada, root, &queue_field)
        .into_iter()
        .map(|at| text(ada.read(&at, &field_id(meta, "QueuedVideo", "key"))))
        .collect();
    assert_eq!(queued, ["v-rehearsal", "v-bread", "v-phone", "v-cache"]);

    ada.commit();
    call(ada, meta, "play_queue", vec![Value::resource(root)]);
    ada.commit();
    let entry = history_entry(ada, meta, root, "v-rehearsal", Some("ada"))
        .expect("the queue's oldest video was watched");
    assert_eq!(progress_of(ada, meta, &entry), Value::Float(0.0));
}

// The tests below drive the client as a session does: the effects its actions hand over go to
// the real YouTube origin, over a service that answers from a script (the connector's own
// boundary, with no network), and what it says is written back into the client's records.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tilolang_runtime::MemorySink;
use tilolang_tilo::OpenEffect;
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::origin::{OriginCx, RoutingSink, SharedOrigin};
use tilolang_tilo::runtime::NameHost;
use tilolang_youtube::{
    Branding, CaptionTrack, CaptionsPage, CommentItem, CommentsPage, NextPage, Scripted,
    SegmentItem, SegmentPage, VideoItem, Votes, scripted,
};

/// Hand the app's effects over to the device that carries them out, as a window's frames do: an
/// effect is marked as being handed over before it goes, so it takes two settlements.
fn settled(replica: &Replica) {
    replica.host.settle_effects().unwrap();
    replica.commit();
    replica.host.settle_effects().unwrap();
    replica.commit();
}

/// The client over the real `YouTube` origin, answered by a scripted service.
struct Connected {
    ada: Replica,
    meta: Meta,
    root: ResourceRef,
    origin: SharedOrigin,
}

fn connected(script: Scripted, scenario: &str) -> Connected {
    let (ada, meta) = replica("ada", Workspace::new());
    let origin = tilolang_youtube::origin(scripted(script), Arc::new(AtomicBool::new(false)));
    let shared: SharedOrigin = origin.clone();
    let origins = Rc::new(RefCell::new(vec![shared]));
    let sink = MemorySink::new();
    ada.host.runtime().set_sink(RoutingSink {
        origins,
        rest: Box::new(sink),
    });
    let root = ada.host.root_of(TUBE).unwrap();
    seed(&ada, &meta, scenario);
    ada.commit();
    Connected {
        ada,
        meta,
        root,
        origin,
    }
}

impl Connected {
    /// Hand the app's effects over and write what the service said into the records: what a
    /// window's frames do around the connector. An effect is marked as being handed over before
    /// it is handed over, so it takes two settlements.
    fn answered(&self) {
        settled(&self.ada);
        let waker: Waker = Arc::new(|| {});
        let cx = OriginCx {
            host: &self.ada.host,
            app: TUBE,
            waker: &waker,
            now: "2026-11-22T12:00:00Z".to_owned(),
        };
        self.origin.borrow_mut().poll(&cx);
        self.ada.commit();
    }

    /// The video keyed `key` the client holds.
    fn video(&self, key: &str) -> ResourceRef {
        video(&self.ada, &self.meta, &self.root, key)
    }

    /// Every item of the root's collection `collection`, by the key it holds.
    fn with_key(&self, collection: &str, ty: &str, key: &str) -> ResourceRef {
        items(
            &self.ada,
            &self.root,
            &field_id(&self.meta, "YouTube", collection),
        )
        .into_iter()
        .find(|at| self.ada.read(at, &field_id(&self.meta, ty, "key")) == Value::text(key))
        .unwrap_or_else(|| panic!("the {ty} keyed {key}"))
    }
}

/// Open `at` the way the system does: run its type's `opened action` as the person, which is
/// what every opening does, wherever it came from.
fn opened(replica: &Replica, at: &ResourceRef) {
    let action = replica
        .host
        .runtime()
        .opened_action(&at.ty)
        .unwrap_or_else(|| panic!("opening a {} asks for what it shows", at.ty));
    match replica
        .host
        .runtime()
        .invoke_action(
            &person(&replica.name),
            (action.as_str(), vec![Value::resource(at)]),
        )
        .unwrap()
    {
        InvokeOutcome::Done(_) => {}
        other => panic!("opening {at:?}: {other:?}"),
    }
}

/// What the view draws as text, in order.
fn texts(view: &mut tilolang_runtime::ViewInstance) -> Vec<String> {
    view.poll_patches().unwrap();
    nodes(view.tree())
        .into_iter()
        .filter(|node| node.kind == "ui.Text" || node.kind == "text")
        .filter_map(|node| match node.props.get("value") {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Invoke `action` as the replica's person and answer what became of it. An action the app does
/// not have is a test's own fault, said where it is named.
#[allow(
    clippy::panic_in_result_fn,
    reason = "the action list is the test's fixture: a missing one is not the call's failure"
)]
fn invoked(
    replica: &Replica,
    meta: &Meta,
    action: &str,
    args: Vec<Value>,
) -> Result<InvokeOutcome, tilolang_runtime::RuntimeError> {
    let id = meta
        .actions
        .iter()
        .find(|a| a.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    replica
        .host
        .runtime()
        .invoke_action(&person(&replica.name), (id.as_str(), args))
}

/// The client over a sink only: its effects are recorded where they are handed over, for what
/// the app asks of the connector rather than what it writes of the answer.
struct SinkClient {
    ada: Replica,
    meta: Meta,
    root: ResourceRef,
    sink: MemorySink,
}

fn sink_client(scenario: &str) -> SinkClient {
    let (ada, meta) = replica("ada", Workspace::new());
    let sink = MemorySink::new();
    ada.host.runtime().set_sink(sink.clone());
    let root = ada.host.root_of(TUBE).unwrap();
    seed(&ada, &meta, scenario);
    ada.commit();
    SinkClient {
        ada,
        meta,
        root,
        sink,
    }
}

impl SinkClient {
    /// The video keyed `key` the client holds.
    fn video(&self, key: &str) -> ResourceRef {
        video(&self.ada, &self.meta, &self.root, key)
    }
}

/// What the client asked of the connector, in order.
fn asked(sink: &MemorySink) -> Vec<(String, serde_json::Value)> {
    sink.delivered()
}

use crate::common::Alone;

/// A playlist a search found is known by its name and cover alone. Opening it asks the service
/// what it holds, so its page fills with its videos instead of the empty state until someone
/// presses Refresh.
#[test]
fn a_playlist_opened_from_a_search_asks_for_its_videos() {
    let sink = MemorySink::new();
    let (app_end, _window) = tilo_render_protocol::patch::local::pair();
    let mut window = Instance::new(
        Config {
            app: TUBE.to_owned(),
            me: "ada".into(),
            mode: Mode::Live,
            device: None,
            link_home: None,
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            root: RootView::default(),
            sink: Some(Box::new(sink.clone())),
        },
        Rc::new(
            crate::common::StaticPlatform::with_loader(|host| {
                load_platform(host);
                host.load_builtin(PLAYBACK_SOURCE, PLAYBACK_IDS).unwrap();
                host.load_builtin(SOURCE, IDS).unwrap();
                0
            })
            .with_now("2026-11-22T12:00:00Z"),
        ),
        Rc::new(Alone),
        Box::new(app_end),
    );
    window.set_access(Rc::new(|| Some(access("ada"))));
    window.sync();

    {
        let host = window.host().expect("the window opened");
        let meta = host.package(TUBE).unwrap().meta;
        let scenario = meta
            .scenarios
            .iter()
            .find(|scenario| scenario.name == "search results")
            .expect("the search scenario")
            .action
            .clone();
        host.runtime()
            .invoke_action(&person("ada"), (scenario.as_str(), vec![]))
            .unwrap();
    }
    window.sync();
    let playlist = {
        let host = window.host().unwrap();
        let root = host.root_of(TUBE).unwrap();
        let Value::List(playlists) = host.runtime().read(&root, "playlists").unwrap() else {
            panic!("the client holds its playlists");
        };
        playlists
            .into_iter()
            .filter_map(|item| match item {
                Value::Ref(r) => Some((*r.target).clone()),
                _ => None,
            })
            .find(|at| host.runtime().read(at, "key").unwrap() == Value::text("pl-phones"))
            .expect("the playlist the search found")
    };

    // The system opens it: the window shows it, and what opening it does asks the service.
    window.open_requests().borrow_mut().push(OpenEffect::Open {
        anchor: playlist.id_string(),
    });
    for _ in 0..3 {
        window.update();
        window.sync();
    }
    assert!(
        sink.delivered().iter().any(|(capability, payload)| {
            capability == "youtube.playlist" && payload == &serde_json::json!("pl-phones")
        }),
        "opening the playlist asked YouTube what it holds: {:?}",
        sink.delivered()
    );
}

/// A video's comments are read from the service, drawn on its page, and a member replies to one;
/// only the member who wrote a reply takes it back.
#[test]
fn comments_are_read_and_only_their_writer_takes_a_reply_back() {
    let mut script = Scripted::default();
    script.comments.insert(
        "v-cache".to_owned(),
        CommentsPage {
            video: "v-cache".to_owned(),
            comments: vec![
                CommentItem {
                    key: "c-love".to_owned(),
                    video_key: "v-cache".to_owned(),
                    author: "Sol".to_owned(),
                    text: "This finally made caches click".to_owned(),
                    likes: 12,
                    published: "2026-11-20T10:00:00Z".to_owned(),
                    ..CommentItem::default()
                },
                CommentItem {
                    key: "c-meh".to_owned(),
                    video_key: "v-cache".to_owned(),
                    author: "Bo".to_owned(),
                    text: "Too fast for me".to_owned(),
                    likes: 1,
                    published: "2026-11-21T10:00:00Z".to_owned(),
                    ..CommentItem::default()
                },
            ],
        },
    );
    let client = connected(script, "a subscriptions feed");
    let cache = client.video("v-cache");
    opened(&client.ada, &cache);
    client.answered();
    let mut page = client.ada.host.open_resource(&cache, None).unwrap();

    let shown = texts(&mut page);
    assert!(
        shown
            .iter()
            .any(|text| text == "This finally made caches click"),
        "the page draws what people said: {shown:?}"
    );
    assert!(shown.iter().any(|text| text == "Sol"), "{shown:?}");

    let love = client.with_key("comments", "Comment", "c-love");
    let answer = call(
        &client.ada,
        &client.meta,
        "reply_to_comment",
        vec![Value::resource(&love), Value::text("Same here")],
    );
    let Value::Ref(reply) = answer else {
        panic!("a reply names what it made: {answer:?}");
    };
    let reply = (*reply.target).clone();
    let mut page = client.ada.host.open_resource(&cache, None).unwrap();
    let shown = texts(&mut page);
    assert!(
        shown.iter().any(|text| text == "Same here"),
        "the reply stands under the comment it answers: {shown:?}"
    );

    // A reply is its writer's to take back: Bo did not write it.
    let (bo, _) = replica("bo", client.ada.doc.fork());
    let refused = invoked(
        &bo,
        &client.meta,
        "retract_reply",
        vec![Value::resource(&reply)],
    );
    assert!(
        !matches!(refused, Ok(InvokeOutcome::Done(_))),
        "someone else's reply is not Bo's to take back: {refused:?}"
    );

    call(
        &client.ada,
        &client.meta,
        "retract_reply",
        vec![Value::resource(&reply)],
    );
    let mut page = client.ada.host.open_resource(&cache, None).unwrap();
    let shown = texts(&mut page);
    assert!(
        !shown.iter().any(|text| text == "Same here"),
        "the writer took their reply back: {shown:?}"
    );
}

/// The segments `SponsorBlock` marks are skipped as playback reaches them, and stay where they are
/// when the person turns skipping off.
#[test]
fn a_segment_the_community_marks_is_skipped_as_it_plays() {
    let mut script = Scripted::default();
    script.segments.insert(
        "v-magnet".to_owned(),
        SegmentPage {
            video: "v-magnet".to_owned(),
            segments: vec![SegmentItem {
                video_key: "v-magnet".to_owned(),
                category: "sponsor".to_owned(),
                start: 0.0,
                end: 120.0,
                votes: 30,
            }],
        },
    );
    let client = connected(script, "a video playing");
    let magnet = client.video("v-magnet");
    let mut page = client.ada.host.open_resource(&magnet, None).unwrap();
    opened(&client.ada, &magnet);
    client.answered();
    let player = started(&mut page, &client.ada).key;

    // Sixty seconds in is a sponsor read: the playhead moves to where it ends.
    page.fire_with(&player, "progress", Some(&Value::Float(0.0447)))
        .unwrap();
    client.ada.commit();
    let entry = history_entry(
        &client.ada,
        &client.meta,
        &client.root,
        "v-magnet",
        Some("ada"),
    )
    .expect("the video being watched");
    let Value::Float(at) = progress_of(&client.ada, &client.meta, &entry) else {
        panic!("a share of the video");
    };
    assert!(
        at > 0.08 && at < 0.1,
        "the segment was skipped to its end: {at} of the video"
    );

    // Turned off, the same report is where the person was.
    call(
        &client.ada,
        &client.meta,
        "set_sponsorblock",
        vec![Value::resource(&client.root), Value::Bool(false)],
    );
    page.fire_with(&player, "progress", Some(&Value::Float(0.0447)))
        .unwrap();
    client.ada.commit();
    let entry = history_entry(
        &client.ada,
        &client.meta,
        &client.root,
        "v-magnet",
        Some("ada"),
    )
    .expect("the video being watched");
    let Value::Float(at) = progress_of(&client.ada, &client.meta, &entry) else {
        panic!("a share of the video");
    };
    assert!(
        at < 0.05,
        "nothing is skipped once the person turns it off: {at} of the video"
    );
}

/// `DeArrow`'s community title and Return `YouTube` Dislike's count are drawn on the page, and the
/// person can show the maker's own title again.
#[test]
fn the_community_names_the_video_and_counts_its_dislikes() {
    let mut script = Scripted::default();
    script.branding.insert(
        "v-magnet".to_owned(),
        Branding {
            video: "v-magnet".to_owned(),
            title: "Magnetism, without the lie".to_owned(),
            thumbnail: String::new(),
        },
    );
    script.votes.insert(
        "v-magnet".to_owned(),
        Votes {
            video: "v-magnet".to_owned(),
            dislikes: 4200,
            likes: Some(90000),
        },
    );
    let client = connected(script, "a video playing");
    let magnet = client.video("v-magnet");
    opened(&client.ada, &magnet);
    client.answered();
    let mut page = client.ada.host.open_resource(&magnet, None).unwrap();

    let shown = texts(&mut page);
    assert!(
        shown
            .iter()
            .any(|text| text == "Magnetism, without the lie"),
        "the page shows the community's title: {shown:?}"
    );
    assert!(
        !shown
            .iter()
            .any(|text| text == "Why every magnet you own is lying to you"),
        "and not the maker's: {shown:?}"
    );
    let facts = named(&mut page, "ui.Fact", "text");
    assert!(
        facts.iter().any(|text| text == "4.2K"),
        "the page shows how many disliked it: {facts:?}"
    );

    call(
        &client.ada,
        &client.meta,
        "set_dearrow",
        vec![Value::resource(&client.root), Value::Bool(false)],
    );
    let mut page = client.ada.host.open_resource(&magnet, None).unwrap();
    let shown = texts(&mut page);
    assert!(
        shown
            .iter()
            .any(|text| text == "Why every magnet you own is lying to you"),
        "the maker's title stands again: {shown:?}"
    );
}

/// The kind a search shows narrows the page at once: videos alone, not the channels it also
/// found.
#[test]
fn the_search_narrows_to_the_kind_the_person_chose() {
    let client = client();
    seed(&client.ada, &client.meta, "search results");
    client.ada.commit();
    let mut feed = client.ada.view(TUBE);
    let channels = named(&mut feed, "ui.ListRow", "title");
    assert!(
        channels.iter().any(|name| name == "MKBHD"),
        "the search shows the channel it found: {channels:?}"
    );

    call(
        &client.ada,
        &client.meta,
        "filter_search",
        vec![Value::resource(&client.root), Value::text("video")],
    );
    let mut feed = client.ada.view(TUBE);
    let videos = named(&mut feed, "ui.MediaCard", "title");
    assert!(
        videos
            .iter()
            .any(|title| title == "The phone that finally lasts a week"),
        "the videos show: {videos:?}"
    );
    let channels = named(&mut feed, "ui.ListRow", "title");
    assert!(
        !channels.iter().any(|name| name == "MKBHD"),
        "and the channels do not: {channels:?}"
    );
}

/// A length or a date narrows what `YouTube` is asked for: the search is asked again with the
/// filter the person chose.
#[test]
fn the_search_asks_youtube_with_its_length_and_date() {
    let client = sink_client("a subscriptions feed");
    call(
        &client.ada,
        &client.meta,
        "search",
        vec![Value::resource(&client.root), Value::text("phone reviews")],
    );
    settled(&client.ada);
    assert!(
        asked(&client.sink).iter().any(|(capability, payload)| {
            capability == "youtube.search"
                && payload == &serde_json::json!(["phone reviews", "all", "any", "any"])
        }),
        "the search asked YouTube as it stood: {:?}",
        asked(&client.sink)
    );

    call(
        &client.ada,
        &client.meta,
        "filter_length",
        vec![Value::resource(&client.root), Value::text("short")],
    );
    settled(&client.ada);
    assert!(
        asked(&client.sink).iter().any(|(capability, payload)| {
            capability == "youtube.search"
                && payload == &serde_json::json!(["phone reviews", "all", "short", "any"])
        }),
        "the search was asked again with the length: {:?}",
        asked(&client.sink)
    );

    call(
        &client.ada,
        &client.meta,
        "filter_published",
        vec![Value::resource(&client.root), Value::text("week")],
    );
    settled(&client.ada);
    assert!(
        asked(&client.sink).iter().any(|(capability, payload)| {
            capability == "youtube.search"
                && payload == &serde_json::json!(["phone reviews", "all", "short", "week"])
        }),
        "and with the date: {:?}",
        asked(&client.sink)
    );
}

/// The person's preferred quality is what the service is asked for a stream at: 480p is what the
/// player opens, not the tallest picture `YouTube` serves.
#[test]
fn the_preferred_quality_is_what_the_stream_is_asked_at() {
    let client = sink_client("a subscriptions feed");
    call(
        &client.ada,
        &client.meta,
        "set_quality",
        vec![Value::resource(&client.root), Value::text("480p")],
    );
    let cache = client.video("v-cache");
    opened(&client.ada, &cache);
    settled(&client.ada);
    assert!(
        asked(&client.sink).iter().any(|(capability, payload)| {
            capability == "youtube.stream" && payload == &serde_json::json!(["v-cache", "480p"])
        }),
        "the stream is asked at the quality the person chose: {:?}",
        asked(&client.sink)
    );
}

/// The caption tracks the service answered are the player's menu, the track the person chooses
/// asks for its own words, and the player draws them once they are written.
#[test]
fn a_video_s_captions_are_its_menu_and_the_player_draws_the_chosen_track() {
    const VTT: &str =
        "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nA magnet is not a thing you hold.\n";
    let mut script = Scripted::default();
    let tracks = vec![
        CaptionTrack {
            language: "en".to_owned(),
            label: "English".to_owned(),
            automatic: false,
        },
        CaptionTrack {
            language: "de".to_owned(),
            label: "Deutsch".to_owned(),
            automatic: true,
        },
    ];
    script.captions.insert(
        ("v-magnet".to_owned(), String::new()),
        CaptionsPage {
            video: "v-magnet".to_owned(),
            tracks: tracks.clone(),
            vtt: String::new(),
            trouble: String::new(),
        },
    );
    script.captions.insert(
        ("v-magnet".to_owned(), "en".to_owned()),
        CaptionsPage {
            video: "v-magnet".to_owned(),
            tracks,
            vtt: VTT.to_owned(),
            trouble: String::new(),
        },
    );
    let client = connected(script, "a video playing");
    let magnet = client.video("v-magnet");
    let mut page = client.ada.host.open_resource(&magnet, None).unwrap();
    opened(&client.ada, &magnet);
    client.answered();

    let player = started(&mut page, &client.ada);
    let Some(Value::Map(offered)) = player.props.get("caption_tracks") else {
        panic!("the player offers a track menu: {:?}", player.props);
    };
    assert_eq!(
        offered.as_slice(),
        [
            (Value::text("en"), Value::text("English")),
            (Value::text("de"), Value::text("Deutsch (auto-generated)")),
        ],
        "the tracks YouTube offers, the generated one saying so"
    );
    assert_eq!(
        player.props.get("caption_notice"),
        Some(&Value::text("")),
        "nothing is said beside Captions while its tracks stand"
    );

    // The person chooses English: its words are asked for and drawn over the picture.
    page.fire_with(&player.key, "select_captions", Some(&Value::text("en")))
        .unwrap();
    client.ada.commit();
    client.answered();
    let player = drawn(&mut page, "ui.VideoPlayer");
    assert_eq!(
        player.props.get("caption_language"),
        Some(&Value::text("en")),
    );
    assert_eq!(
        player.props.get("captions"),
        Some(&Value::text(VTT)),
        "the words of the track the person chose"
    );
    assert_eq!(
        player.props.get("caption_notice"),
        Some(&Value::text("")),
        "and nothing to explain"
    );
}

/// A caption menu says why the chosen track is not there: the video does not offer it, its words
/// could not be read, or its words are still on their way.
#[test]
fn a_caption_menu_says_why_a_track_is_not_offered_or_could_not_be_read() {
    fn answer(vtt: &str, trouble: &str) -> CaptionsPage {
        CaptionsPage {
            video: "v-magnet".to_owned(),
            tracks: vec![CaptionTrack {
                language: "en".to_owned(),
                label: "English".to_owned(),
                automatic: false,
            }],
            vtt: vtt.to_owned(),
            trouble: trouble.to_owned(),
        }
    }

    let mut script = Scripted::default();
    // The video offers English alone; French, the language kept from another video, is asked for
    // and answered with the same list, and English's words could not be read.
    script
        .captions
        .insert(("v-magnet".to_owned(), "fr".to_owned()), answer("", ""));
    script.captions.insert(
        ("v-magnet".to_owned(), "en".to_owned()),
        answer("", "the caption track was empty"),
    );
    let client = connected(script, "a video playing");
    let magnet = client.video("v-magnet");
    let mut page = client.ada.host.open_resource(&magnet, None).unwrap();
    opened(&client.ada, &magnet);
    client.answered();

    // A language the video does not offer says so.
    let player = started(&mut page, &client.ada);
    page.fire_with(&player.key, "select_captions", Some(&Value::text("fr")))
        .unwrap();
    client.ada.commit();
    client.answered();
    let player = drawn(&mut page, "ui.VideoPlayer");
    assert_eq!(
        player.props.get("caption_notice"),
        Some(&Value::text("not offered by this video")),
        "a track the video leaves out says so"
    );

    // One the service answered, whose words it could not read, says that instead.
    page.fire_with(&player.key, "select_captions", Some(&Value::text("en")))
        .unwrap();
    client.ada.commit();
    client.answered();
    let player = drawn(&mut page, "ui.VideoPlayer");
    assert_eq!(
        player.props.get("caption_notice"),
        Some(&Value::text("could not be loaded")),
        "a track whose words could not be read says so"
    );
}

/// What YouTube plays after a video is its up next list, in YouTube's order, each card opening
/// the video it names.
#[test]
fn the_video_page_lists_what_youtube_plays_next() {
    let mut script = Scripted::default();
    script.next.insert(
        "v-magnet".to_owned(),
        NextPage {
            video: "v-magnet".to_owned(),
            videos: vec![
                VideoItem {
                    key: "v-wires".to_owned(),
                    title: "Why undersea cables do not break".to_owned(),
                    channel_key: "UCveritasium".to_owned(),
                    channel_name: "Veritasium".to_owned(),
                    published: "2026-10-22T12:00:00Z".to_owned(),
                    duration: 1594,
                    ..VideoItem::default()
                },
                VideoItem {
                    key: "v-phone".to_owned(),
                    title: "The phone that finally lasts a week".to_owned(),
                    channel_key: "UCmkbhd".to_owned(),
                    channel_name: "MKBHD".to_owned(),
                    published: "2026-10-28T14:00:00Z".to_owned(),
                    duration: 921,
                    ..VideoItem::default()
                },
            ],
        },
    );
    let client = connected(script, "a video playing");
    let magnet = client.video("v-magnet");
    let mut page = client.ada.host.open_resource(&magnet, None).unwrap();
    opened(&client.ada, &magnet);
    client.answered();

    let sections = named(&mut page, "ui.Section", "title");
    assert!(
        sections.iter().any(|title| title == "Up next"),
        "the page names what comes after: {sections:?}"
    );
    // A grid's bands are read once beside the cards the tree already holds, so each card is seen
    // twice: what the list says is the order it first names them in.
    let mut titles: Vec<String> = Vec::new();
    for title in named(&mut page, "ui.MediaCard", "title") {
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    assert_eq!(
        titles,
        [
            "Why undersea cables do not break",
            "The phone that finally lasts a week"
        ],
        "YouTube's order, as its answer listed them"
    );

    // The first card stands for the video it names, so a press opens it.
    let wires = client.video("v-wires");
    let card = shown_nodes(&mut page)
        .into_iter()
        .find(|node| {
            node.kind == "ui.MediaCard"
                && node.props.get("title") == Some(&Value::text("Why undersea cables do not break"))
        })
        .expect("the first next card");
    assert!(
        matches!(card.props.get("item"), Some(Value::Ref(reference))
            if reference.target.id_string() == wires.id_string()),
        "the card names the video it opens: {:?}",
        card.props.get("item")
    );
}

#[cfg(test)]
mod youtube {
    //! The `YouTube` app (`apps/tl/tube/app.tl`) end to end: the settings place that holds each
    //! playback preference, a comments switch its video page obeys, and the speed the person chose
    //! following them to the next video.

    #[cfg(test)]
    mod cases {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;
        use std::sync::Arc;

        use crate::common::*;
        use tilolang_grayjay::testing::Peer;
        use tilolang_runtime::host_work::{EngineHost, JobHandlers};
        use tilolang_runtime::{InvokeOutcome, ResourceRef, Runtime, Value, ViewInstance};

        const SOURCE: &str = include_str!("../../../../apps/tl/tube/app.tl");
        /// The session the app plays through, so its `use` resolves.
        const PLAYBACK: &str = include_str!("../../../../apps/tl/playback/app.tl");
        struct Watch {
            rt: Runtime,
            app: App,
            yt: ResourceRef,
            dispatch: Dispatch,
            clipboard: Clipboard,
        }

        impl Watch {
            fn new() -> Self {
                let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
                rt.set_clock(|| "2026-11-23T09:00:00Z".to_owned());
                let playback = App::compile(PLAYBACK, &[]);
                playback.load(&rt);
                // The session is the platform's own: the app names what it opened lately on it.
                let session =
                    tilolang_tilo::platform::session_package().expect("the session's package");
                rt.load_foreign(session.clone()).expect("the session loads");
                let app = App::compile(SOURCE, &[playback.meta().clone(), session]);
                app.load(&rt);
                let dispatch = Dispatch::new();
                rt.set_foreign_invoker(dispatch.clone());
                let clipboard = Clipboard::default();
                rt.set_clipboard(clipboard.clone());
                let yt = rt.create_root("YouTube").unwrap();
                Self {
                    rt,
                    app,
                    yt,
                    dispatch,
                    clipboard,
                }
            }

            /// Runs `action` as the person does where the workspace asks them first: the window shows
            /// what it would do, they say yes, and the session delivers the call admitted. Answers
            /// what the action came to.
            fn call_and_approve(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
                self.approve_until(action, args, None)
            }

            fn approve_until(
                &self,
                action: &str,
                args: Vec<Value>,
                stop: Option<&str>,
            ) -> InvokeOutcome {
                use tilolang_runtime::delegate::{Invocation, Invoked};
                let mut outcome = self.call(action, args);
                let mut asked = false;
                loop {
                    match outcome {
                        InvokeOutcome::Asked(_) => {
                            asked = true;
                            let (call, values) = self.dispatch.asked();
                            outcome = self
                                .rt
                                .invoke_admitted(&me(), (call.as_str(), values), None)
                                .unwrap_or_else(|why| {
                                    panic!("{action}, the person said yes: {why}")
                                });
                        }
                        InvokeOutcome::WaitsJob { job, .. } => {
                            panic!("the run waits on the job {job}")
                        }
                        InvokeOutcome::Waits { .. }
                            if stop.is_some_and(|target| {
                                matches!(self.dispatch.waiting(), Invocation::Action { name, .. } if name == target)
                            }) =>
                        {
                            return outcome;
                        }
                        InvokeOutcome::Waits { run, .. } => {
                            asked = true;
                            let (call, values) = self.dispatch.asked();
                            let answer = match self
                                .rt
                                .invoke_admitted(&me(), (call.as_str(), values), None)
                                .unwrap_or_else(|why| {
                                    panic!("{action}, the person said yes: {why}")
                                }) {
                                InvokeOutcome::Done(value) => Invoked::Done(value),
                                other => Invoked::Failed(format!("{other:?}")),
                            };
                            outcome = self
                                .rt
                                .answer_call(&run, answer)
                                .unwrap_or_else(|why| {
                                    panic!("{action}'s run takes the answer: {why}")
                                })
                                .into();
                        }
                        InvokeOutcome::Done(_) => {
                            assert!(asked, "{action} did not ask the person first");
                            return outcome;
                        }
                        other @ InvokeOutcome::Denied => {
                            panic!("{action}, the person said yes, came to {other:?}")
                        }
                    }
                }
            }

            fn call(&self, action: &str, args: Vec<Value>) -> tilolang_runtime::InvokeOutcome {
                let id = self.app.action(action);
                self.rt
                    .invoke_action(&me(), (id.as_str(), args))
                    .unwrap_or_else(|why| panic!("{action}: {why}"))
            }

            /// Presses `event` of the node `key` in `view`, answering what it asks the person and
            /// waiting on as they would.
            fn press(&self, view: &ViewInstance, key: &str, event: &str) -> InvokeOutcome {
                use tilolang_runtime::delegate::Invoked;
                let mut outcome = view
                    .fire_with(key, event, None)
                    .unwrap_or_else(|why| panic!("{event} of {key}: {why}"));
                loop {
                    match outcome {
                        InvokeOutcome::Asked(_) => {
                            let (call, values) = self.dispatch.asked();
                            outcome = self
                                .rt
                                .invoke_admitted(&me(), (call.as_str(), values), None)
                                .unwrap_or_else(|why| panic!("{call}, the person said yes: {why}"));
                        }
                        InvokeOutcome::WaitsJob { job, .. } => {
                            panic!("the run waits on the job {job}")
                        }
                        InvokeOutcome::Waits { run, .. } => {
                            let (call, values) = self.dispatch.asked();
                            let answer = match self
                                .rt
                                .invoke_admitted(&me(), (call.as_str(), values), None)
                                .unwrap_or_else(|why| panic!("{call}, the person said yes: {why}"))
                            {
                                InvokeOutcome::Done(value) => Invoked::Done(value),
                                other => Invoked::Failed(format!("{other:?}")),
                            };
                            outcome = self
                                .rt
                                .answer_call(&run, answer)
                                .unwrap_or_else(|why| {
                                    panic!("{event}'s run takes the answer: {why}")
                                })
                                .into();
                        }
                        InvokeOutcome::Done(_) => return outcome,
                        other @ InvokeOutcome::Denied => {
                            panic!("{event} of {key} came to {other:?}")
                        }
                    }
                }
            }

            /// The payloads the app asked the service for through `capability`, in order.
            fn asked(&self, capability: &str) -> Vec<serde_json::Value> {
                self.rt
                    .pending_effects()
                    .into_iter()
                    .filter(|entry| entry.capability == capability)
                    .map(|entry| entry.payload)
                    .collect()
            }

            /// The text `field` of `at` reads.
            fn text(&self, at: &ResourceRef, field: &str) -> String {
                self.rt
                    .read(at, field)
                    .unwrap_or_else(|why| panic!("{field}: {why}"))
                    .as_text()
                    .unwrap_or_default()
                    .to_owned()
            }

            fn channel(&self, key: &str, name: &str) -> ResourceRef {
                seed_origin(
                    &self.rt,
                    "youtube.channel",
                    &self.yt,
                    &field_id(&self.app, "YouTube", "channels"),
                    &type_id(&self.app, "Channel"),
                    vec![
                        ("key", Value::text(key)),
                        ("name", Value::text(name)),
                        ("handle", Value::text(format!("@{key}"))),
                        ("subscribers", Value::Int(1000)),
                    ],
                )
            }

            fn video(&self, key: &str, title: &str, channel_key: &str, name: &str) -> ResourceRef {
                seed_origin(
                    &self.rt,
                    "youtube.video",
                    &self.yt,
                    &field_id(&self.app, "YouTube", "videos"),
                    &type_id(&self.app, "Video"),
                    vec![
                        ("key", Value::text(key)),
                        ("title", Value::text(title)),
                        ("channel_key", Value::text(channel_key)),
                        ("channel_name", Value::text(name)),
                        ("duration", Value::Int(600)),
                        ("published", Value::text("2026-11-01T12:00:00Z")),
                        (
                            "stream",
                            Value::text(format!("https://video.example/{key}.mp4")),
                        ),
                    ],
                )
            }

            /// A video whose maker's title and picture differ from the community's: what `DeArrow`
            /// offers, and what the settings decide between.
            fn branded_video(
                &self,
                key: &str,
                title: &str,
                channel_key: &str,
                name: &str,
            ) -> ResourceRef {
                seed_origin(
                    &self.rt,
                    "youtube.video",
                    &self.yt,
                    &field_id(&self.app, "YouTube", "videos"),
                    &type_id(&self.app, "Video"),
                    vec![
                        ("key", Value::text(key)),
                        ("title", Value::text(title)),
                        ("channel_key", Value::text(channel_key)),
                        ("channel_name", Value::text(name)),
                        ("duration", Value::Int(600)),
                        ("published", Value::text("2026-11-01T12:00:00Z")),
                        (
                            "stream",
                            Value::text(format!("https://video.example/{key}.mp4")),
                        ),
                        (
                            "thumbnail",
                            Value::text(format!("https://img.example/{key}-maker.jpg")),
                        ),
                        (
                            "dearrow_title",
                            Value::text(format!("The community's {key}")),
                        ),
                        (
                            "dearrow_thumbnail",
                            Value::text(format!("https://img.example/{key}-community.jpg")),
                        ),
                    ],
                )
            }

            /// One `SponsorBlock` segment of `video`, from `start` to `end` seconds.
            fn segment(&self, key: &str, video: &str, category: &str, start: i64, end: i64) {
                seed_origin(
                    &self.rt,
                    "youtube.segment",
                    &self.yt,
                    &field_id(&self.app, "YouTube", "segments"),
                    &type_id(&self.app, "Segment"),
                    vec![
                        ("key", Value::text(key)),
                        ("video_key", Value::text(video)),
                        ("category", Value::text(category)),
                        ("start", Value::Int(start)),
                        ("end", Value::Int(end)),
                        ("votes", Value::Int(4)),
                    ],
                );
            }

            /// Runs the app's scenario `name`, which answers the resource it names.
            fn scenario(&self, name: &str) -> ResourceRef {
                let action = self
                    .app
                    .meta()
                    .scenarios
                    .iter()
                    .find(|scenario| scenario.name == name)
                    .unwrap_or_else(|| panic!("no scenario {name}"))
                    .action
                    .clone();
                match self
                    .rt
                    .invoke_action(&me(), (action.as_str(), vec![]))
                    .unwrap()
                {
                    InvokeOutcome::Done(Value::Ref(at)) => std::rc::Rc::unwrap_or_clone(at.target),
                    other => panic!("the scenario {name} answers: {other:?}"),
                }
            }

            fn comment(&self, key: &str, video_key: &str, text: &str) -> ResourceRef {
                seed_origin(
                    &self.rt,
                    "youtube.comment",
                    &self.yt,
                    &field_id(&self.app, "YouTube", "comments"),
                    &type_id(&self.app, "Comment"),
                    vec![
                        ("key", Value::text(key)),
                        ("video_key", Value::text(video_key)),
                        ("author", Value::text("Nils")),
                        ("text", Value::text(text)),
                        ("likes", Value::Int(3)),
                        ("published", Value::text("2026-11-02T08:00:00Z")),
                    ],
                )
            }

            fn open(&self, view: &str, args: Vec<Value>) -> ViewInstance {
                let mut opened = self
                    .rt
                    .open_view(&me(), &self.app.view(view), args)
                    .unwrap_or_else(|why| panic!("{view}: {why}"));
                opened.set_lazy_rows(false).unwrap();
                opened
            }

            /// Every text the window shows.
            fn texts(view: &ViewInstance) -> Vec<String> {
                of_kind(view.tree(), "ui.Text")
                    .into_iter()
                    .map(|node| text_prop(node, "value"))
                    .collect()
            }

            /// The playback preferences the person has, as the app keeps them.
            fn preference(&self, field: &str) -> Value {
                let held = match self.rt.read(&self.yt, "playback").unwrap() {
                    Value::List(items) => items,
                    other => panic!("playback reads {other:?}"),
                };
                let mine = held
                    .into_iter()
                    .filter_map(|item| match item {
                        Value::Ref(r) => Some(std::rc::Rc::unwrap_or_clone(r.target)),
                        _ => None,
                    })
                    .find(|prefs| self.rt.read(prefs, "member").unwrap() == Value::Actor(me()))
                    .expect("the person's own preferences");
                self.rt.read(&mine, field).unwrap()
            }
        }

        /// This device's Grayjay bridge: the app's `engine` calls, answered over a key the test
        /// holds, so what it reads and writes stays in this process. It keeps the actions each job
        /// runs when it ends, as the device does.
        #[derive(Clone)]
        struct Bridge {
            engine: tilolang_grayjay::Engine,
            handlers: Rc<RefCell<HashMap<String, JobHandlers>>>,
            /// The record of each job the bridge told ended, as the device keeps it.
            ended: Arc<(
                std::sync::Mutex<HashMap<String, serde_json::Value>>,
                std::sync::Condvar,
            )>,
        }

        impl Bridge {
            /// The job's record as the device reads it, while it runs or once it ended.
            fn record(&self, job: &str) -> Option<serde_json::Value> {
                if let Some(ended) = self.ended.0.lock().unwrap().get(job) {
                    return Some(ended.clone());
                }
                let said = tilolang_grayjay::Engine::status(job).ok()?;
                tilolang_engine::record_of(job, &said)
            }

            /// The record of `job` once the bridge tells it ended.
            fn ended(&self, job: &str) -> serde_json::Value {
                let (held, told) = &*self.ended;
                let (held, waited) = told
                    .wait_timeout_while(
                        held.lock().unwrap(),
                        std::time::Duration::from_secs(6),
                        |held| !held.contains_key(job),
                    )
                    .unwrap();
                assert!(!waited.timed_out(), "the Grayjay job {job} did not end");
                held[job].clone()
            }
        }

        impl EngineHost for Bridge {
            fn call(&self, app: &str, op: &str, input: &str) -> Result<String, String> {
                if app != "so.tilo.tube" {
                    return Err(format!("`{app}` is not the app this bridge answers for"));
                }
                self.engine.call(op, input)
            }

            fn start(
                &self,
                app: &str,
                op: &str,
                input: &str,
                handlers: &JobHandlers,
            ) -> Result<String, String> {
                if app != "so.tilo.tube" {
                    return Err(format!("`{app}` is not the app this bridge answers for"));
                }
                // The host names each job, as the device does.
                let job = format!("grayjay-{}", self.handlers.borrow().len().saturating_add(1));
                let (named, ended) = (job.clone(), Arc::clone(&self.ended));
                self.engine.start(
                    &job,
                    op,
                    input,
                    Arc::new(move |_, detail| {
                        let record = tilolang_engine::record_of(&named, &detail.to_string())
                            .expect("the bridge tells a job's end as an object");
                        ended.0.lock().unwrap().insert(named.clone(), record);
                        ended.1.notify_all();
                    }),
                )?;
                self.handlers
                    .borrow_mut()
                    .insert(job.clone(), handlers.clone());
                Ok(job)
            }

            fn job(&self, job: &str) -> Result<Option<serde_json::Value>, String> {
                Ok(self.record(job))
            }

            fn cancel(&self, job: &str) -> bool {
                tilolang_grayjay::Engine::cancel(job)
            }
        }

        /// The `YouTube` app over its Grayjay bridge, with a Grayjay device the test runs.
        struct Linked {
            rt: Runtime,
            app: App,
            yt: ResourceRef,
            bridge: Bridge,
        }

        impl Linked {
            fn new() -> Self {
                let engine = tilolang_grayjay::Engine::with_key_source(Arc::new(
                    tilolang_grayjay::FixedKey::new(vec![7_u8; 32]),
                ));
                let rt = Runtime::new(ResourceStore::in_memory(), TestAuthority::new()).unwrap();
                rt.set_clock(|| "2026-11-23T09:00:00Z".to_owned());
                let bridge = Bridge {
                    engine,
                    handlers: Rc::new(RefCell::new(HashMap::new())),
                    ended: Arc::default(),
                };
                rt.set_engine(bridge.clone());
                let playback = App::compile(PLAYBACK, &[]);
                playback.load(&rt);
                let session =
                    tilolang_tilo::platform::session_package().expect("the session's package");
                rt.load_foreign(session.clone()).expect("the session loads");
                let app = App::compile(SOURCE, &[playback.meta().clone(), session]);
                app.load(&rt);
                rt.set_foreign_invoker(Dispatch::new());
                let yt = rt.create_root("YouTube").unwrap();
                Self {
                    rt,
                    app,
                    yt,
                    bridge,
                }
            }

            fn call(&self, action: &str, args: Vec<Value>) -> InvokeOutcome {
                let id = self.app.action(action);
                self.rt
                    .invoke_action(&me(), (id.as_str(), args))
                    .unwrap_or_else(|why| panic!("{action}: {why}"))
            }

            /// Waits for the job under way to end, then runs the action its start named for the
            /// end with the job's record, as the device does once the bridge's work is over.
            fn settle(&self) {
                loop {
                    let job = self.text("sync_job");
                    if job.is_empty() {
                        return;
                    }
                    let record = self.bridge.ended(&job);
                    self.rt.set_job(&job, &record);
                    let done = self.bridge.handlers.borrow()[&job]
                        .done
                        .clone()
                        .expect("the Grayjay job names what runs when it ends");
                    let call = self.rt.job_call(&done, &record).unwrap();
                    let outcome = self.rt.invoke_action(&me(), call).unwrap();
                    assert!(
                        matches!(outcome, InvokeOutcome::Done(_)),
                        "the Grayjay job's end came to {outcome:?}"
                    );
                    assert_ne!(self.text("sync_job"), job, "the job's end lets it go");
                }
            }

            fn text(&self, field: &str) -> String {
                match self.rt.read(&self.yt, field).unwrap() {
                    Value::Text(text) => text,
                    other => panic!("{field} reads {other:?}"),
                }
            }

            fn devices(&self) -> Vec<ResourceRef> {
                match self.rt.read(&self.yt, "devices").unwrap() {
                    Value::List(items) => items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::Ref(reference) => Some(Rc::unwrap_or_clone(reference.target)),
                            _ => None,
                        })
                        .collect(),
                    other => panic!("devices reads {other:?}"),
                }
            }

            fn device_field(&self, device: &ResourceRef, field: &str) -> Value {
                self.rt.read(device, field).unwrap()
            }

            /// The keys the app is subscribed to, as its own records hold them.
            fn subscribed_keys(&self) -> Vec<String> {
                match self.rt.read(&self.yt, "subscriptions").unwrap() {
                    Value::List(items) => items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::Ref(reference) => {
                                let held = Rc::unwrap_or_clone(reference.target);
                                match self.rt.read(&held, "key").unwrap() {
                                    Value::Text(key) => Some(key),
                                    _ => None,
                                }
                            }
                            _ => None,
                        })
                        .collect(),
                    other => panic!("subscriptions reads {other:?}"),
                }
            }

            /// The video keys the app's history holds.
            fn watched_keys(&self) -> Vec<String> {
                match self.rt.read(&self.yt, "history").unwrap() {
                    Value::List(items) => items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::Ref(reference) => {
                                let held = Rc::unwrap_or_clone(reference.target);
                                match self.rt.read(&held, "key").unwrap() {
                                    Value::Text(key) => Some(key),
                                    _ => None,
                                }
                            }
                            _ => None,
                        })
                        .collect(),
                    other => panic!("history reads {other:?}"),
                }
            }

            fn open(&self, view: &str, args: Vec<Value>) -> ViewInstance {
                let mut opened = self
                    .rt
                    .open_view(&me(), &self.app.view(view), args)
                    .unwrap_or_else(|why| panic!("{view}: {why}"));
                opened.set_lazy_rows(false).unwrap();
                opened
            }

            fn texts(view: &ViewInstance) -> Vec<String> {
                of_kind(view.tree(), "ui.Text")
                    .into_iter()
                    .map(|node| text_prop(node, "value"))
                    .collect()
            }

            /// A channel the service answered with, which the app's subscriptions key.
            fn channel(&self, key: &str, name: &str) -> ResourceRef {
                seed_origin(
                    &self.rt,
                    "youtube.channel",
                    &self.yt,
                    &field_id(&self.app, "YouTube", "channels"),
                    &type_id(&self.app, "Channel"),
                    vec![
                        ("key", Value::text(key)),
                        ("name", Value::text(name)),
                        ("handle", Value::text(format!("@{key}"))),
                        ("subscribers", Value::Int(1000)),
                    ],
                )
            }
        }

        /// A Grayjay device that holds one channel's subscription and one watched video.
        fn grayjay_peer() -> Peer {
            Peer::start(
                vec![tilolang_grayjay::SharedSubscription {
                    url: "https://youtube.com/@alice".into(),
                    name: "Alice".into(),
                }],
                vec!["https://youtube.com/watch?v=one".into()],
                Some("SECRET42".into()),
            )
        }

        tilo_test_env::scenario! {
            fn youtube_pairs_approves_revokes_and_syncs_with_grayjay;

            phase an_invite_records_a_device_waiting_for_approval;
            {
                let app = Linked::new();
                let peer = grayjay_peer();
                app.call(
                    "pair_device",
                    vec![Value::resource(&app.yt), Value::text(peer.invite())],
                );
                app.settle();

                let devices = app.devices();
                assert_eq!(
                    devices.len(),
                    1,
                    "the paired device is recorded; trouble {:?}, notice {:?}",
                    app.text("sync_trouble"),
                    app.text("sync_notice")
                );
                assert_eq!(
                    app.device_field(&devices[0], "key"),
                    Value::text(&peer.route().key),
                    "the device is known by its key, the fingerprint Grayjay shows"
                );
                assert_eq!(app.device_field(&devices[0], "approved"), Value::Bool(false));
                assert_eq!(app.device_field(&devices[0], "revoked"), Value::Bool(false));
                assert!(
                    app.text("sync_notice").contains("approve it"),
                    "the person is asked to check the fingerprint: {}",
                    app.text("sync_notice")
                );

                // The settings place shows the device with the fingerprint to check.
                let page = app.open("settings_page", vec![Value::resource(&app.yt)]);
                let sections: Vec<String> = of_kind(page.tree(), "ui.Section")
                    .into_iter()
                    .filter_map(|section| section.props.get("title").and_then(Value::as_text))
                    .map(str::to_owned)
                    .collect();
                assert!(sections.iter().any(|title| title == "Grayjay sync"), "{sections:?}");
                let rows: Vec<String> = of_kind(page.tree(), "ui.ListRow")
                    .into_iter()
                    .filter_map(|row| row.props.get("secondary").and_then(Value::as_text))
                    .map(str::to_owned)
                    .collect();
                assert!(
                    rows.iter().any(|row| row.contains(&peer.route().key)),
                    "the fingerprint is shown: {rows:?}"
                );
                let buttons: Vec<String> = of_kind(page.tree(), "ui.Button")
                    .into_iter()
                    .map(|button| text_prop(button, "label"))
                    .collect();
                assert!(buttons.iter().any(|label| label == "Pair device"), "{buttons:?}");
            }

            phase an_approved_device_carries_subscriptions_both_ways_and_history_in;
            {
                let app = Linked::new();
                let peer = grayjay_peer();
                app.call(
                    "pair_device",
                    vec![Value::resource(&app.yt), Value::text(peer.invite())],
                );
                app.settle();
                let device = app.devices().remove(0);
                app.call("approve_device", vec![Value::resource(&app.yt), Value::resource(&device)]);
                assert_eq!(app.device_field(&device, "approved"), Value::Bool(true));

                // The client follows one channel of its own, which the other app receives.
                let channel = app.channel("mkbhd", "MKBHD");
                app.call(
                    "subscribe",
                    vec![Value::resource(&channel), Value::Bool(true)],
                );

                app.call("sync_devices", vec![Value::resource(&app.yt)]);
                app.settle();

                assert!(
                    app.subscribed_keys().iter().any(|key| key == "@alice"),
                    "the channel Grayjay follows is subscribed here: {:?}; notice {:?}, trouble {:?}",
                    app.subscribed_keys(),
                    app.text("sync_notice"),
                    app.text("sync_trouble"),
                );
                assert!(
                    app.watched_keys().iter().any(|key| key == "one"),
                    "the video Grayjay watched is in the history: {:?}",
                    app.watched_keys()
                );
                assert_eq!(
                    peer.pushed(),
                    vec![vec![tilolang_grayjay::SharedSubscription {
                        url: "https://youtube.com/@mkbhd".into(),
                        name: "MKBHD".into(),
                    }]],
                    "the client's subscription went to the other app"
                );
                assert_eq!(app.device_field(&device, "last_error"), Value::text(""));
                assert_eq!(
                    app.text("sync_notice"),
                    "Synced: 1 new subscription and 1 new watched video came in."
                );

                // A second exchange finds nothing new and says so.
                app.call("sync_devices", vec![Value::resource(&app.yt)]);
                app.settle();
                assert_eq!(app.text("sync_notice"), "Grayjay and this client are in step.");
            }

            phase a_revoked_device_syncs_nothing;
            {
                let app = Linked::new();
                let peer = grayjay_peer();
                app.call(
                    "pair_device",
                    vec![Value::resource(&app.yt), Value::text(peer.invite())],
                );
                app.settle();
                let device = app.devices().remove(0);
                app.call("approve_device", vec![Value::resource(&app.yt), Value::resource(&device)]);
                app.call(
                    "revoke_device",
                    vec![Value::resource(&app.yt), Value::resource(&device)],
                );
                assert_eq!(app.device_field(&device, "revoked"), Value::Bool(true));
                assert_eq!(app.device_field(&device, "approved"), Value::Bool(false));

                app.call("sync_devices", vec![Value::resource(&app.yt)]);
                assert_eq!(
                    app.text("sync_trouble"),
                    "Approve a Grayjay device first",
                    "a revoked device is not exchanged with"
                );
                assert!(peer.pushed().is_empty(), "nothing was sent to the revoked device");

                // The settings place says the device is gone from the exchange.
                let page = app.open("settings_page", vec![Value::resource(&app.yt)]);
                let texts = Linked::texts(&page);
                assert!(
                    texts.iter().any(|text| text == "No approved devices yet. Pairing needs a confirmation on both ends."),
                    "{texts:?}"
                );
            }

            phase a_device_that_does_not_answer_says_why;
            {
                let app = Linked::new();
                let peer = grayjay_peer();
                app.call(
                    "pair_device",
                    vec![Value::resource(&app.yt), Value::text(peer.invite())],
                );
                app.settle();
                let device = app.devices().remove(0);
                app.call("approve_device", vec![Value::resource(&app.yt), Value::resource(&device)]);

                // The device goes away before the exchange.
                drop(peer);
                app.call("sync_devices", vec![Value::resource(&app.yt)]);
                app.settle();

                let said = match app.device_field(&device, "last_error") {
                    Value::Text(error) => error,
                    other => panic!("last_error reads {other:?}"),
                };
                assert!(!said.is_empty(), "the device's failure is recorded");
                assert_eq!(app.text("sync_notice"), "1 of 1 devices did not exchange.");
            }

            phase a_subscription_from_another_site_is_not_taken;
            {
                let app = Linked::new();
                let peer = Peer::start(
                    vec![
                        tilolang_grayjay::SharedSubscription {
                            url: "https://example.com/@spam".into(),
                            name: "Spam".into(),
                        },
                        tilolang_grayjay::SharedSubscription {
                            url: "https://youtube.com/@real".into(),
                            name: "Real".into(),
                        },
                    ],
                    vec![
                        "https://example.com/watch?v=no".into(),
                        "https://youtube.com/watch?v=yes".into(),
                    ],
                    None,
                );
                app.call(
                    "pair_device",
                    vec![Value::resource(&app.yt), Value::text(peer.invite())],
                );
                app.settle();
                let device = app.devices().remove(0);
                app.call(
                    "approve_device",
                    vec![Value::resource(&app.yt), Value::resource(&device)],
                );
                app.call("sync_devices", vec![Value::resource(&app.yt)]);
                app.settle();

                assert_eq!(
                    app.subscribed_keys(),
                    vec!["@real".to_string()],
                    "only a YouTube channel is subscribed"
                );
                assert_eq!(
                    app.watched_keys(),
                    vec!["yes".to_string()],
                    "only a YouTube video is kept in the history"
                );
            }

            phase an_invite_that_does_not_read_says_why;
            {
                let app = Linked::new();
                app.call(
                    "pair_device",
                    vec![Value::resource(&app.yt), Value::text("not an invite")],
                );
                app.settle();
                assert!(
                    app.text("sync_trouble").contains("Pairing failed"),
                    "the refusal is the person's to read: {}",
                    app.text("sync_trouble")
                );
                assert!(app.devices().is_empty(), "nothing was recorded");
            }
        }
        /// The poster the video page shows, as the address it reads.
        fn poster(page: &ViewInstance) -> Option<String> {
            of_kind(page.tree(), "ui.Image")
                .into_iter()
                .find_map(|image| match image.props.get("src") {
                    Some(Value::Text(src)) => Some(src.clone()),
                    _ => None,
                })
        }

        /// How far into the video keyed `key` the person's history says they got.
        fn history_progress(w: &Watch, key: &str) -> f64 {
            let held = match w.rt.read(&w.yt, "history").unwrap() {
                Value::List(items) => items,
                other => panic!("history reads {other:?}"),
            };
            for item in held {
                let Value::Ref(at) = item else { continue };
                let at = std::rc::Rc::unwrap_or_clone(at.target);
                if w.rt.read(&at, "key").unwrap() != Value::text(key) {
                    continue;
                }
                return match w.rt.read(&at, "progress").unwrap() {
                    Value::Float(progress) => progress,
                    other => panic!("progress reads {other:?}"),
                };
            }
            0.0
        }

        #[test]
        fn a_pending_session_cannot_supply_readers_for_a_discarded_one() {
            let w = Watch::new();
            w.channel("field", "Field notes");
            let video = w.video("v1", "At the lake", "field", "Field notes");
            let pending_queue = || {
                let outcome =
                    w.approve_until("play", vec![Value::resource(&video)], Some("play_list"));
                let InvokeOutcome::Waits { run, .. } = outcome else {
                    panic!("playing asks to fill the queue")
                };
                run
            };
            let run = pending_queue();
            let (action, args) = w.dispatch.asked();
            let tilolang_runtime::RunOutcome::Waits { run, .. } = w.dispatch.confirm(&w.rt, &run)
            else {
                panic!("resuming asks after the queue is filled")
            };
            decline(&w.rt, &run);
            assert_eq!(w.rt.read(&w.yt, "sessions").unwrap(), Value::List(vec![]));

            // A second play has its own new session. The old queue's parent
            // never reached the store and cannot inherit from this one.
            let run = pending_queue();
            let (_, fresh) = w.dispatch.asked();
            assert_ne!(args.first(), fresh.first());
            let Some(Value::Ref(old)) = args.first() else {
                panic!("play_list targets a session")
            };
            let missing = format!("not found: {}", old.target.id_string());
            let refused = w.rt.invoke_action(&me(), (action, args)).unwrap_err();
            assert!(refused.to_string().contains(&missing), "{refused}");
            decline(&w.rt, &run);
            w.call_and_approve("play", vec![Value::resource(&video)]);
            let Value::List(sessions) = w.rt.read(&w.yt, "sessions").unwrap() else {
                panic!("the sessions are a collection")
            };
            let [Value::Ref(session)] = sessions.as_slice() else {
                panic!("only the successful play made a session")
            };
            assert_eq!(w.text(&session.target, "track"), "v1");
        }

        tilo_test_env::scenario! {
            fn the_community_marks_take_their_colours_and_what_they_skip_is_said;

            phase the_seek_bar_marks_the_kinds_the_person_sees_and_not_the_ones_they_ignore;
            {
                let w = Watch::new();
                w.channel("mkbhd", "MKBHD");
                let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
                w.segment("s-intro", "v1", "intro", 0, 60);
                w.segment("s-sponsor", "v1", "sponsor", 120, 180);
                let marks = |page: &ViewInstance| match page
                    .tree()
                    .first_of_kind("ui.VideoPlayer")
                    .and_then(|player| player.props.get("markers"))
                {
                    Some(Value::Text(marks)) => marks.clone(),
                    other => panic!("the player's marks read {other:?}"),
                };
                w.call_and_approve("play", vec![Value::resource(&video)]);
                let page = w.open("video_page", vec![Value::resource(&video)]);
                let marked = marks(&page);
                assert!(
                    marked.contains("#00d400"),
                    "the sponsor read in its green: {marked}"
                );
                assert!(
                    marked.contains("#00ffff"),
                    "the intro in its cyan: {marked}"
                );
                assert!(marked.contains("Sponsor"), "and named: {marked}");

                w.call(
                    "set_segment_mode",
                    vec![
                        Value::resource(&w.yt),
                        Value::text("intro"),
                        Value::text("disabled"),
                    ],
                );
                let page = w.open("video_page", vec![Value::resource(&video)]);
                let marked = marks(&page);
                assert!(
                    !marked.contains("#00ffff"),
                    "an ignored kind is not marked: {marked}"
                );
                assert!(
                    marked.contains("#00d400"),
                    "the sponsor read still is: {marked}"
                );

                w.call(
                    "set_sponsorblock",
                    vec![Value::resource(&w.yt), Value::Bool(false)],
                );
                let page = w.open("video_page", vec![Value::resource(&video)]);
                assert_eq!(marks(&page), "", "nothing is marked while the marks are off");
            }

            phase a_skipped_segment_says_which_one_it_skipped;
            {
                let w = Watch::new();
                w.channel("mkbhd", "MKBHD");
                let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
                w.segment("s-sponsor", "v1", "sponsor", 120, 180);
                w.call_and_approve(
                    "skip_segment",
                    vec![Value::resource(&video), Value::Float(0.25)],
                );
                assert_eq!(
                    w.text(&w.yt, "notice"),
                    "Skipped Sponsor (2:00–3:00)",
                    "the notice names the kind and where it ran"
                );
                w.call("dismiss_notice", vec![Value::resource(&w.yt)]);
                assert_eq!(w.text(&w.yt, "notice"), "", "and the person may close it");
            }

            phase a_videos_link_is_copied_and_a_dead_one_says_so;
            {
                let w = Watch::new();
                w.channel("mkbhd", "MKBHD");
                let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
                w.call_and_approve("copy_link", vec![Value::resource(&video)]);
                assert_eq!(
                    w.clipboard.text(),
                    "https://youtu.be/v1",
                    "the link is on the clipboard"
                );
                assert_eq!(
                    w.text(&w.yt, "notice"),
                    "Link copied: https://youtu.be/v1"
                );
                w.call_and_approve(
                    "open_link",
                    vec![Value::resource(&w.yt), Value::text("tube:watch?v=gone")],
                );
                assert_eq!(
                    w.text(&w.yt, "notice"),
                    "That video is no longer available"
                );
            }

            phase a_comment_the_creator_liked_says_so;
            {
                let w = Watch::new();
                w.channel("mkbhd", "MKBHD");
                let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
                seed_origin(
                    &w.rt,
                    "youtube.comment",
                    &w.yt,
                    &field_id(&w.app, "YouTube", "comments"),
                    &type_id(&w.app, "Comment"),
                    vec![
                        ("key", Value::text("c1")),
                        ("video_key", Value::text("v1")),
                        ("author", Value::text("Nils")),
                        ("text", Value::text("The ferry was late")),
                        ("likes", Value::Int(3)),
                        ("published", Value::text("2026-11-02T08:00:00Z")),
                        ("hearted", Value::Bool(true)),
                    ],
                );
                let page = w.open("video_page", vec![Value::resource(&video)]);
                let chips: Vec<String> = of_kind(page.tree(), "ui.Chip")
                    .into_iter()
                    .filter_map(|chip| match chip.props.get("label") {
                        Some(Value::Text(label)) => Some(label.clone()),
                        _ => None,
                    })
                    .collect();
                assert!(
                    chips.iter().any(|chip| chip == "Liked by the creator"),
                    "a hearted comment says so: {chips:?}"
                );
            }

            phase what_each_change_did_is_a_sentence_the_history_reads;
            {
                let w = Watch::new();
                let did = |action: &str| {
                    w.app
                        .meta()
                        .action_named(action)
                        .and_then(|action| action.did.clone())
                };
                // The change each action makes says what it did, both ways where it goes both.
                for (action, said) in [
                    ("subscribe", "unsubscribed from a creator"),
                    ("like", "took back a like"),
                    ("watch_later", "removed a video from the watch queue"),
                    ("like_comment", "took back a comment like"),
                    ("reply_to_comment", "replied to a comment"),
                    ("retract_reply", "retracted a reply"),
                    ("forget", "deleted a video from the watch history"),
                    ("delete_history", "deleted the watch history"),
                ] {
                    assert_eq!(did(action).as_deref(), Some(said), "{action}'s words");
                }
                // A change that goes both ways picks its words by the parameter.
                for action in ["subscribe", "like", "watch_later", "like_comment"] {
                    assert!(
                        w.app.meta().action_named(action).is_some_and(|a| a.did_by.is_some()),
                        "{action} says what it did whichever way it went"
                    );
                }
            }

            phase the_settings_describe_each_kind_of_marked_segment;
            {
                let w = Watch::new();
                let page = w.open("settings_page", vec![Value::resource(&w.yt)]);
                let said = Watch::texts(&page);
                for words in [
                    "Paid promotion, paid referrals and direct advertisements.",
                    "Tangential scenes that only make the video longer.",
                    "Segments are marked by the SponsorBlock community, in their colour on the seek bar.",
                ] {
                    assert!(
                        said.iter().any(|said| said == words),
                        "{words}: {said:?}"
                    );
                }
                let buttons: Vec<String> = of_kind(page.tree(), "ui.Button")
                    .into_iter()
                    .filter_map(|button| text_prop(button, "label").into())
                    .collect();
                assert!(
                    buttons.iter().any(|label| label == "Automatic"),
                    "the quality row says Automatic: {buttons:?}"
                );
            }

            phase the_queue_counts_the_videos_whose_details_are_not_here;
            {
                let w = Watch::new();
                w.channel("mkbhd", "MKBHD");
                let video = w.video("v1", "A week on one charge", "mkbhd", "MKBHD");
                w.call("watch_later", vec![Value::resource(&video)]);
                seed_origin(
                    &w.rt,
                    "youtube.queued",
                    &w.yt,
                    &field_id(&w.app, "YouTube", "queue"),
                    &type_id(&w.app, "QueuedVideo"),
                    vec![("key", Value::text("elsewhere"))],
                );
                let mut page = w.open("feed", vec![Value::resource(&w.yt)]);
                page.set_view_state("place", Value::text("later"));
                page.poll_patches().expect("the place draws");
                let said = Watch::texts(&page);
                assert!(
                    said.iter()
                        .any(|t| t.contains("1 more queued videos will show once")),
                    "the queue counts what waits for its details: {said:?}"
                );
            }
        }
    }
}
