//! A window's share is the workspace's own: the session that shares it asks its device's daemon
//! to write the share into the workspace's governance, which the daemon holds and carries to the
//! workspace's other devices with the rest of what it writes there; the session's shell reads the
//! share back from that governance.

use std::path::Path;

use ed25519_dalek::SigningKey;

use super::*;
use crate::daemon_fixture::TestDaemon;
use tilo_desktop_model::window_share::shares_window;

/// The device `daemon` serves, kept under `root` as a computer keeps its own: the key a session
/// started there signs with and the certificate its person's root gave it. The key is taken here
/// as the device's daemon takes it, which is how a session in this process reads its identity, and
/// the take the caller keeps alive for the test.
fn provisioned(root: &Path, daemon: &TestDaemon) -> tilo_device_identity::persist::DeviceKeyLock {
    let paths = tilo_device_identity::IdentityPaths::under(root);
    paths
        .ensure_directories()
        .expect("the device's identity directories");
    tilo_device_identity::persist::write_device_key(&paths.device_privkey, &daemon.key())
        .expect("the device's key");
    let certificate = daemon.certificate();
    tilo_device_identity::persist::write_public_key(
        &paths.user_pubkey,
        &certificate.user_public_key,
    )
    .expect("the device's person");
    tilo_device_identity::persist::write_device_cert(
        &paths.device_cert_for_user(&certificate.user_public_key),
        &certificate,
    )
    .expect("the device's certificate");
    tilo_device_identity::persist::take_device_key(&paths).expect("this process takes the key")
}

/// The session of the device whose key is `key`, keeping its shell under `state` and its
/// workspaces at `daemon`: the device the identity this process reads names, on a live session
/// the test carries.
fn session_of(key: &SigningKey, label: &str, state: &Path, daemon: &TestDaemon) -> Member {
    let (sync, said) = Client::without_network(
        iroh::SecretKey::from_bytes(&key.to_bytes()).public(),
        OwnPresence {
            label: label.to_owned(),
            ..OwnPresence::default()
        },
    );
    let sync = Rc::new(sync);
    let (content, media, content_socket) = device_content();
    let session = Session::headless(
        Options {
            person: hex::encode(daemon.certificate().user_public_key),
            presentation: ui::headless::fixture_runner_inputs,
            state: Some(state.to_path_buf()),
            sync: Some(Rc::clone(&sync)),
            content_socket: Some(content_socket),
            shell_link: Some(daemon.shell_link()),
            ..Options::default()
        },
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
    )
    .expect("a session");
    Member {
        session,
        sync,
        _said: said,
        _content: content,
        _media: media,
        _launcher: None,
    }
}

/// Step `member` 's session, and the client whose window it shows, until `done` holds.
#[track_caller]
fn alone(
    member: &mut Member,
    client: &mut Option<TestClient>,
    what: &str,
    mut done: impl FnMut(&Member) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if let Some(client) = client.as_mut() {
            client.exchange();
        }
        member.session.step(Duration::from_millis(2)).expect("step");
        if done(member) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: not reached in time: {}",
            shares(&member.session)
        );
    }
}

/// How many shares of the window `tab` the member list the daemon has of `workspace` names.
fn listed_shares(daemon: &TestDaemon, workspace: WorkspaceId, tab: TabId) -> usize {
    let policy = daemon
        .copy(workspace)
        .governance()
        .member_policy()
        .expect("the workspace's member list");
    usize::from(shares_window(&policy, tab))
}

/// How many shares of the window `tab` the shell's copy of the workspace `workspace` names.
fn on_shell(session: &Session, workspace: WorkspaceId, tab: TabId) -> usize {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .filter(|kept| kept.id() == workspace && shares_window(&kept.policy, tab))
            .count()
    })
}

/// A link opening is not a workspace reading. Wait for the signed policy before
/// installing this test's layout, so the share always goes through the daemon.
fn connected(member: &mut Member, workspace: WorkspaceId) {
    let view = member
        .session
        .shared
        .view
        .clone()
        .expect("a shell link to its daemon");
    alone(
        member,
        &mut None,
        "the shell receives the workspace policy",
        |_| view.reading(workspace, |reading| reading.policy.is_some()) == Some(true),
    );
}

/// Follow the three boundaries independently so a timeout identifies the missing update.
/// The final check still requires the same grant in all three at once.
fn wait_for_share(
    member: &mut Member,
    client: &mut Option<TestClient>,
    daemon: &TestDaemon,
    workspace: WorkspaceId,
    tab: TabId,
) {
    let view = member
        .session
        .shared
        .view
        .clone()
        .expect("a shell link to its daemon");
    let subscribed = || {
        view.reading(workspace, |reading| {
            reading
                .policy
                .as_ref()
                .is_some_and(|policy| shares_window(policy, tab))
        }) == Some(true)
    };
    alone(member, client, "the daemon holds the signed share", |_| {
        listed_shares(daemon, workspace, tab) == 1
    });
    alone(
        member,
        client,
        "the shell link delivers the updated policy",
        |_| subscribed(),
    );
    alone(
        member,
        client,
        "the shell projects the signed share into the layout",
        |member| on_shell(&member.session, workspace, tab) == 1,
    );
    assert!(subscribed());
    assert_eq!(listed_shares(daemon, workspace, tab), 1);
    assert_eq!(on_shell(&member.session, workspace, tab), 1);
}

/// `tree` listing the window `tab` of another device in the workspace `workspace`, as the
/// workspace's shared shell lists a window another device opened, which this one opens its own
/// view of, before anything of it is shared.
fn listing(mut tree: Layout, workspace: WorkspaceId, tab: u64) -> Layout {
    if !tree.workspaces.iter().any(|held| held.id() == workspace) {
        tree.workspaces.push(Workspace::new(workspace, "Shell"));
    }
    let held = tree
        .workspaces
        .iter_mut()
        .find(|held| held.id() == workspace)
        .expect("the workspace is on the shell");
    let mut strip = Strip::new(StripId::from(tab.wrapping_add(2)), "Shared");
    strip.window_groups.push(WindowGroup {
        id: GroupId::from(tab.wrapping_add(1)),
        tabs: vec![Tab {
            id: TabId::from(tab),
            title: "Notes".to_owned(),
            tile: TileContent::LocalApp {
                app_id: APP.to_owned(),
                label: "Notes".to_owned(),
                note: String::new(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        }],
        active_tab: TabId::from(tab),
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    });
    held.strips.push(strip);
    tree.active = held.id();
    tree
}

/// A person's second device shares a window with the workspace their first device founded,
/// naming only its tab, as the window's menu and the shell's actions do. The share is in the
/// workspace's governance the second device's daemon holds, not only on its shell; it leaves for
/// the first device with what that daemon writes there; and the first device's shell then names
/// the share and asks the second device for the window, in a tab of its own beside the one that
/// stood for it — with nobody naming the window there.
#[test]
fn a_window_a_second_device_shares_reaches_the_first_through_the_workspaces_member_list() {
    tilo_window_share::flatpak_share::read_encoders();
    let mut env = tilo_test_env::ScopedEnv::new();
    let workspace_id = WorkspaceId::new();
    let (first, second) = TestDaemon::two_devices(workspace_id, "Shell");
    let (first_root, second_root) = (
        tempfile::tempdir().expect("the first device's identity"),
        tempfile::tempdir().expect("the second device's identity"),
    );
    let _first_key = provisioned(first_root.path(), &first);
    let _second_key = provisioned(second_root.path(), &second);
    let (first_state, second_state) = (
        tempfile::tempdir().expect("the first device's state"),
        tempfile::tempdir().expect("the second device's state"),
    );
    let mut shell = Workspace::new(workspace_id, "Shell");
    shell
        .policy
        .set_owner(hex::encode(first.certificate().user_public_key));
    let tree = Layout {
        active: workspace_id,
        workspaces: vec![shell],
        ..Layout::default()
    };

    // The second device maps the window it will share.
    env.set("TILO_IDENTITY_ROOT", second_root.path());
    let mut sharer = session_of(
        &second.key(),
        "Desktop branch 4c1f",
        second_state.path(),
        &second,
    );
    connected(&mut sharer, workspace_id);
    sharer.session.handle().replace_tree(tree.clone());
    for _ in 0..4 {
        sharer
            .session
            .step(Duration::from_millis(1))
            .expect("a frame");
    }
    let mut window = Some(mapped(&mut sharer.session, APP));
    let tab = tab_of(&sharer.session, APP);
    assert_eq!(
        tilo_desktop_model::peer_salt_of(tab),
        tilo_desktop_model::ids::device_salt_of_key(&second.certificate().device_public_key),
        "the window is the second device's own"
    );

    // The first device's own session, on the shell that lists the window as open on another
    // device, before anything of the share reached it.
    env.set("TILO_IDENTITY_ROOT", first_root.path());
    let mut viewer = session_of(&first.key(), "Desktop", first_state.path(), &first);
    connected(&mut viewer, workspace_id);
    viewer
        .session
        .handle()
        .replace_tree(listing(tree, workspace_id, tab));
    for _ in 0..8 {
        viewer
            .session
            .step(Duration::from_millis(2))
            .expect("a frame");
    }
    assert_eq!(
        listed_shares(&first, workspace_id, tab),
        0,
        "the first device knows nothing of the share before it is made"
    );
    assert!(
        hosted(&viewer.session, tab).is_none(),
        "and lists the window as one it opens its own view of"
    );

    // The second device's person shares the window it maps.
    sharer
        .session
        .invoke(
            SHARES_RESOURCE,
            "share",
            &arguments(serde_json::json!({ "tab": tab.to_string() })),
        )
        .expect("the window is shared with the workspace");
    alone(&mut sharer, &mut window, "the share starts", |sharer| {
        let reading = shares(&sharer.session);
        let refused = tilo_session_core::desktop::i18n::t("session-window-share-grant-refused");
        assert!(
            !rows(&reading, "starting")
                .iter()
                .any(|row| row["waiting_for"] == refused),
            "the workspace refused its owner's signed window grant: {reading}"
        );
        !rows(&reading, "sharing").is_empty()
    });
    // The daemon signs the share off the session's loop: it lands on a pass that follows.
    wait_for_share(&mut sharer, &mut window, &second, workspace_id, tab);
    assert_eq!(
        listed_shares(&second, workspace_id, tab),
        1,
        "the share is in the workspace's member list on the second device's daemon, one role \
         over the window for everyone: a share only its own shell names \
         reaches no other device"
    );
    assert_eq!(
        on_shell(&sharer.session, workspace_id, tab),
        1,
        "and its own shell reads it from there"
    );

    // The share is the workspace's, so nobody asks for it on the first device: its daemon admits
    // what the second device's daemon wrote, its shell names the share, and it asks the device
    // the governance says hosts the window for it.
    wait_for_share(&mut viewer, &mut None, &first, workspace_id, tab);
    let host = hex::encode(second.certificate().device_public_key);
    let named = tab.to_string();
    let asked = |viewer: &Member| {
        rows(&shares(&viewer.session), "watching")
            .iter()
            .any(|watched| watched["tab"] == named.as_str() && watched["host"] == host.as_str())
    };
    alone(
        &mut viewer,
        &mut None,
        "the first device asks the second for the window it shares",
        asked,
    );
    // The tab that listed the window is this session's own view of it and stays as it is. The
    // window the second device shares stands beside it, in a tab of its own that names the device
    // it runs on.
    let stands = viewer.session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .flat_map(Workspace::tabs)
            .filter(|shown| shown.id == tab)
            .count()
    });
    assert_eq!(stands, 1, "one tab stands under the window's own id");
    assert!(
        hosted(&viewer.session, tab).is_none(),
        "and it is still this shell's own view of the window"
    );
    let place: u64 = rows(&shares(&viewer.session), "watching")
        .iter()
        .find(|watched| watched["tab"] == named.as_str())
        .and_then(|watched| watched["shown_in"].as_str())
        .and_then(|place| place.parse().ok())
        .expect("the tab the shared window is pictured in");
    assert_ne!(place, tab, "the shared window stands in a tab of its own");
    assert_eq!(
        hosted(&viewer.session, place).as_deref(),
        Some(host.as_str()),
        "which shows it as the window running on the second device"
    );
    drop(window);
}
