//! What the sharing device tells its person of who sees a shared window. A device that asked to
//! see a window is not yet one that sees it: until something of the window goes out, what the bar
//! is told and the window's menu say that the device waits, and neither says that anyone watches.
//! They follow what the share's own reading says goes out (`streaming`), for a window shared as
//! its page and for one shared as pictures.

use tilo_ui_webview::paint::PaintEngine;
use tilo_ui_webview::paint::stream::wire::Payload;
use tilo_webview::test_engine::TestEngine;
use tilo_webview::{WebViewCommand, WebViewEngine};

use tilo_desktop_model::window_share::WorkspaceShare;

use super::menu::{STOP_ROW, label_of, menu_of};
use super::*;

/// The engine's page: a snapshot with a header, a sidebar and a button.
const TOP: &str =
    include_str!("../../../../../platform/paint-stream/tests/fixtures/layers.top.json");

/// How long a page may take to go out once its app handed it over, on a machine busy with the
/// rest of the suite.
const SAID: Duration = Duration::from_secs(120);

/// How often the app hands its page over again while it is wanted.
const HANDED_EVERY: Duration = Duration::from_millis(250);

/// What the window's app hands the session of its page, each payload with whether it is a whole
/// frame: the whole frame, then the images it names.
fn page_objects() -> Vec<(bool, Vec<u8>)> {
    let test = TestEngine::new();
    test.set_paint_snapshot(TOP);
    let engine = PaintEngine::with_interval(test, Duration::ZERO);
    engine.send(WebViewCommand::Resize {
        width: 800,
        height: 600,
        scale_factor: 1.0,
    });
    for _ in 0..4 {
        drop(engine.paint_frame());
        drop(engine.drain_events());
    }
    engine
        .take_paint_stream(true)
        .iter()
        .map(|payload| {
            let bytes = payload.encode().expect("an encoded payload");
            (Payload::is_key(&bytes), bytes)
        })
        .collect()
}

/// The shell of the device `seed` : one window of the app, in a tab that device minted, which is
/// the window its menu offers to share. With the salt its ids are minted under.
fn shell_of(seed: u8) -> (Layout, u16) {
    let salt = tilo_desktop_model::ids::device_salt_of_key(device(seed).as_bytes());
    let shell = shell(
        TileContent::LocalApp {
            app_id: APP.to_owned(),
            label: "Notes".to_owned(),
            note: String::new(),
        },
        tilo_desktop_model::ids::compose_id(salt, 1),
    );
    (shell, salt)
}

/// One device of the workspace that is in its live session and only listens there: it hears its
/// members and what they ask of it, and nothing of what it shares has a way out.
fn member_whose_live_session_only_listens(seed: u8, mut shell: Layout, salt: u16) -> Member {
    shell.workspaces[0].policy.set_owner(person(seed));
    let (sync, said) = Client::without_network(
        device(seed),
        OwnPresence {
            label: format!("Device {seed:x}"),
            ..OwnPresence::default()
        },
    );
    let sync = Rc::new(sync.on_live_sessions(
        live_session_publishing(device(seed), false),
        live_sessions().runtime.handle().clone(),
    ));
    let (content, media, content_socket) = device_content();
    let mut session = Session::headless(
        Options {
            person: person(seed),
            presentation: ui::headless::fixture_runner_inputs,
            salt,
            sync: Some(Rc::clone(&sync)),
            content_socket: Some(content_socket),
            ..Options::default()
        },
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
    )
    .expect("session");
    session.handle().replace_tree(shell);
    for _ in 0..4 {
        session.step(Duration::from_millis(1)).expect("step");
    }
    Member {
        session,
        sync,
        _said: said,
        _content: content,
        _media: media,
        _launcher: None,
    }
}

/// What the sharing device's reading says of the window in `tab` .
fn shared(host: &Member, tab: u64) -> Option<Value> {
    let wanted = tab.to_string();
    rows(&shares(&host.session), "sharing")
        .iter()
        .find(|shared| shared["tab"].as_str() == Some(wanted.as_str()))
        .cloned()
}

/// Whether the reading of `host` names one device that asked to see the window in `tab` .
fn asked_for_by_one(host: &Member, tab: u64) -> bool {
    shared(host, tab).is_some_and(|shared| {
        shared["viewers"]
            .as_array()
            .is_some_and(|viewers| viewers.len() == 1)
    })
}

/// What the sharing device's bar is told: each device that asked to see a window, the window, and
/// whether anything of it goes out.
fn told(host: &Member) -> Vec<(u64, u64, bool)> {
    host.session
        .shared
        .window_shares
        .borrow()
        .exposures()
        .iter()
        .map(|viewer| (viewer.peer, viewer.surface, viewer.streaming))
        .collect()
}

/// A window shared as its page, whose app has handed no page over. The device showing it asked
/// for it and holds nothing of it, and the sharing device's reading says so: nothing goes out
/// (`streaming`), and what the window waits for. The bar is told the device waits, and the
/// reading the window's menu counts from says it waits: neither says that anyone watches.
/// Once the app hands its page over and the reading says it goes out, the bar is told the device
/// watches, and the reading the menu counts from says it watches rather than waits.
#[test]
fn a_device_showing_a_page_that_has_not_gone_out_waits_and_watches_once_it_has() {
    tilo_window_share::flatpak_share::read_encoders();
    let (shell, salt) = shell_of(0x91);
    let mut host = member_minting_under(0x91, shell, salt);
    admit_reader(&host, 0x92);
    let mut window = Some(mapped(&mut host.session, APP));
    let tab = mapped_page_tab(&mut host.session);
    // The window's app runs a page engine, and said so when its window opened.
    host.session
        .shared
        .pages
        .borrow_mut()
        .capable(tab, WORKSPACE);
    let mut viewer = member_minting_under(0x92, showing(device(0x91), APP, tab), 1);
    share(&mut host, APP, tab);
    until(&mut host, &mut window, &mut viewer, |host, _, _| {
        shared(host, tab).is_some()
    });
    carry_governance(&host.session, &viewer.session);
    heard(&viewer, 0x91, "Framework");
    watch_offer(&mut viewer, tab);

    // The device showing the window asked for it, and the app has handed nothing over.
    until(&mut host, &mut window, &mut viewer, |host, _, _| {
        asked_for_by_one(host, tab)
            && shared(host, tab).is_some_and(|shared| {
                shared["waiting_for"]
                    .as_str()
                    .is_some_and(|waits| !waits.is_empty())
            })
    });
    let reading = shared(&host, tab).expect("the window is shared");
    assert_eq!(
        reading["streaming"].as_bool(),
        Some(false),
        "nothing of the page went out: {reading}"
    );
    let asking = viewer.sync.peer();
    assert_eq!(
        told(&host),
        [(asking, tab, false)],
        "the bar is told that the device waits: {reading}"
    );
    // The app hands its page over, as it does while a shell asks for it.
    let page = page_objects();
    let deadline = Instant::now() + SAID;
    let mut handed_at: Option<Instant> = None;
    loop {
        if handed_at.is_none_or(|at| at.elapsed() >= HANDED_EVERY) {
            let mut pages = host.session.shared.pages.borrow_mut();
            for (whole, bytes) in &page {
                pages.received(tab, *whole, bytes.clone());
            }
            drop(pages);
            handed_at = Some(Instant::now());
        }
        settle(&mut host, &mut window, &mut viewer);
        if shared(&host, tab).is_some_and(|shared| shared["streaming"].as_bool() == Some(true)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the page never went out: {}",
            shares(&host.session)
        );
    }
    assert_eq!(
        told(&host),
        [(asking, tab, true)],
        "the bar is told that the device watches a window that goes out"
    );
    // What the shell's window menus read of the share, as the session hands it to them.
    let menus = crate::window_share::menu::reading_for_menus(
        &host.session.shared.window_shares,
        Some(&host.sync),
    );
    assert_eq!(
        menus(
            tab,
            tilo_desktop_model::window_share::MappedWindow {
                app_id: APP,
                surface_id: 0,
                workspace: WORKSPACE,
            }
        ),
        Some(WorkspaceShare {
            shared: true,
            viewers: 1,
            streaming: true,
        }),
        "the window's menu is told that the window goes out to the device that asked for it"
    );
}

/// A window shared as pictures by a device that is in the workspace's live session and publishes
/// nothing there: it hears the device that asks for the window, and its pictures have no way out.
/// The device that asks to see it is named by the share's reading, which says that the window is
/// not sent and what it waits for. The bar is told the device waits, and the window's menu counts
/// the device as waiting: neither says that anyone watches.
#[test]
fn a_device_asking_for_a_window_whose_pictures_have_no_way_out_waits() {
    tilo_window_share::flatpak_share::read_encoders();
    let (shell, salt) = shell_of(0x93);
    let mut host = member_whose_live_session_only_listens(0x93, shell, salt);
    let mut window = Some(mapped(&mut host.session, APP));
    let tab = foreign_tab(&host.session);
    let mut viewer = member(0x94, showing(host.sync.publisher(), APP, tab));
    share(&mut host, APP, tab);
    watch(&mut viewer, tab);
    until(&mut host, &mut window, &mut viewer, |host, _, _| {
        asked_for_by_one(host, tab)
    });
    settle(&mut host, &mut window, &mut viewer);

    let reading = shared(&host, tab).expect("the window is shared");
    assert_eq!(
        reading["streaming"].as_bool(),
        Some(false),
        "a window with no way out is not sent: {reading}"
    );
    assert!(
        reading["waiting_for"]
            .as_str()
            .is_some_and(|waits| !waits.is_empty()),
        "the share says what it waits for: {reading}"
    );
    assert_eq!(
        told(&host),
        [(viewer.sync.peer(), tab, false)],
        "the bar is told that the device waits: {reading}"
    );
    // What the window's own menu says, asked of the shares where the bar asks: the device waits,
    // and nothing of the window has gone out to it.
    let menu = menu_of(&mut host, tab);
    assert_eq!(
        label_of(&menu, STOP_ROW),
        Some("Stop sharing with workspace (1 waiting)"),
        "the window's menu is told that the device waits: {menu:?}"
    );
}
