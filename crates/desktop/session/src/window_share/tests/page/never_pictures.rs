//! A window whose app draws its page is never shared as pictures of it: not when its share is
//! asked for before the page is offered, not under another workspace's name than the one its
//! offer was filed under, and not for the rest of a share that started as pictures before its
//! app said anything. Pictures show a watcher what the page masks.

use super::*;

/// How long a window's first picture may take to be captured, encoded, carried and decoded on a
/// machine busy with the rest of the suite.
const PICTURED: Duration = Duration::from_secs(300);

/// How many passes a share is watched for while it must send nothing: the passes in which a
/// share that started as pictures would have captured, announced and sent its first one.
const HELD: usize = 64;

/// Two devices of one workspace as [`Two`] has them, before anything is shared or offered: the
/// first maps a window of the app, the second lists that window as one that runs on the first.
fn before_any_share(seeds: [u8; 2]) -> Two {
    let mut host = notes_host(seeds[0]);
    admit_reader(&host, seeds[1]);
    let window = Some(mapped(&mut host.session, APP));
    // The tab the shell shows the window in: what a share that names nothing else names.
    let tab = mapped_page_tab(&mut host.session);
    let viewer = Box::new(member_minting_under(
        seeds[1],
        showing(device(seeds[0]), APP, tab),
        1,
    ));
    Two {
        host,
        window,
        viewer,
        tab,
        page: page_objects(),
        handed_at: None,
        app: None,
    }
}

/// The windows `host`'s live session is asked for pictures of: what a watching shell asks for while no
/// page of the window is announced to it.
fn pictures_wanted(host: &Member) -> Vec<u64> {
    crate::calls::live_sessions_of(&host.sync)
        .get(WORKSPACE)
        .map(|live_session| live_session.wanted_windows())
        .unwrap_or_default()
}

/// The windows `host` captures and encodes pictures of, the ones it shares as their page, and
/// the ones whose share waits to start.
fn shared_how(host: &Member) -> (Vec<u64>, Vec<u64>, Vec<u64>) {
    let shares = host.session.shared.window_shares.borrow();
    (
        shares.hosted.keys().copied().collect(),
        shares.pages.keys().copied().collect(),
        shares.starting.iter().map(|start| start.tab).collect(),
    )
}

/// What `host` says of the share of `tab` that waits to start.
fn starting_row(host: &Member, tab: u64) -> Option<Value> {
    let wanted = tab.to_string();
    rows(&shares(&host.session), "starting")
        .iter()
        .find(|start| start["tab"].as_str() == Some(wanted.as_str()))
        .cloned()
}

/// Whether the watching shell draws the window's page: its tile holds the page, both devices say
/// so, and the page is what the sharing device says it sends.
fn page_drawn(two: &Two) -> bool {
    two.tile()
        .is_some_and(|tile| tile.page && tile.state == StreamState::Pictured)
        && two.received().is_some_and(|stream| {
            stream["pictured"] == true && stream["codec"].as_str() == Some(CODEC)
        })
        && two
            .shared()
            .is_some_and(|shared| shared["streaming"] == true && shared["as_page"] == true)
}

/// The names the watching shell gives what it shows: the text of a page it draws is among them,
/// and a picture of the window names none of it.
fn named_on_the_watching_shell(two: &Two) -> Vec<String> {
    two.viewer
        .session
        .controls()
        .into_iter()
        .map(|control| control.name)
        .collect()
}

/// Whether the watching shell names the words of the page.
fn names_the_page(two: &Two) -> bool {
    let named = named_on_the_watching_shell(two);
    ["Paint stream", "Alpha"]
        .iter()
        .all(|shown| named.iter().any(|name| name.contains(shown)))
}

/// Share the window with the workspace and carry the share to the watching device, which then
/// asks the sharing device for the window.
#[track_caller]
fn share_and_tell(two: &mut Two, host: u8) {
    let tab = two.tab;
    share(&mut two.host, APP, tab);
    assert!(
        two.within(LINK, false, |two| names_the_share(
            &two.host.session,
            two.tab
        )),
        "the workspace does not name the window's share:{}",
        two.said()
    );
    carry_governance(&two.host.session, &two.viewer.session);
    heard(&two.viewer, host, "Framework");
}

/// The window is shared while its app's offer of a page names no window. The app has two windows
/// and says it draws a page on the connection its launcher made, which names no tab, so the
/// session takes the offer up for neither. One of the two is shared then, and a device asks for
/// it. The share waits and says what for: no picture of the window is captured, announced or
/// sent, though the watching device's live session asks for its pictures. When the window names itself
/// the offer is taken up, the share is the page's, and the watching shell draws the page.
///
/// Before, the session decided once, when the share started: no page was offered for the tab, so
/// the window was shared as pictures, and stayed so for the whole share.
#[test]
fn a_window_shared_while_its_apps_offer_names_no_window_waits_for_its_page() {
    const HOST: u8 = 0xa4;
    let mut two = TwoWindows::opened([HOST, 0xa5, 0xa6]);
    let front = two.front;
    let page = page_objects();
    let mut app = App::launched(&two.host.session);
    app.say(&FloatingSurfaceClientMessage::PaintCapable);
    for _ in 0..16 {
        two.pass(&mut [&mut app]);
    }
    assert!(
        two.offered().is_empty(),
        "the offer names no window, and the session took it for the page of {:?}",
        two.offered()
    );

    // Shared, and asked for by a device that is announced no page: it asks for pictures.
    two.share(front);
    assert!(
        two.within(LINK, &mut [&mut app], |two, _| {
            names_the_share(&two.host.session, front)
        }),
        "the workspace does not name the window's share: {}",
        shares(&two.host.session)
    );
    carry_governance(&two.host.session, &two.viewer.session);
    heard(&two.viewer, HOST, "Framework");
    watch_offer(&mut two.viewer, front);
    assert!(
        two.within(LINK, &mut [&mut app], |two, _| {
            heard(&two.viewer, HOST, "Framework");
            pictures_wanted(&two.host) == [front]
        }),
        "the watching device never asked for the window: the sharing device's live_session is asked \
         for pictures of {:?}; the watching device says {}",
        pictures_wanted(&two.host),
        shares(&two.viewer.session)
    );

    // It waits: nothing of the window is captured or announced, pass after pass.
    for _ in 0..HELD {
        two.pass(&mut [&mut app]);
        heard(&two.viewer, HOST, "Framework");
        let (pictured, paged, starting) = shared_how(&two.host);
        assert!(
            pictured.is_empty(),
            "pictures of a window whose app draws its page are captured for the workspace: {}",
            shares(&two.host.session)
        );
        assert!(paged.is_empty(), "no page is offered for the window yet");
        assert_eq!(starting, [front], "the share waits to start");
    }
    assert_eq!(
        pictures_wanted(&two.host),
        [front],
        "the watching device still asks for the window's pictures, and is sent none"
    );
    assert!(
        rows(&shares(&two.viewer.session), "received").is_empty(),
        "something of the window reached the watching device: {}",
        shares(&two.viewer.session)
    );
    assert_eq!(
        crate::calls::live_sessions_of(&two.viewer.sync)
            .get(WORKSPACE)
            .map_or(0, |live_session| live_session.heard_total()),
        0,
        "the watching device's live session opened an object of a window that waits for its page"
    );
    let waits = starting_row(&two.host, front).expect("the share that waits");
    assert_eq!(waits["awaits_page"], true, "it waits for its page: {waits}");
    assert_eq!(
        waits["waiting_for"].as_str(),
        Some(tilo_session_core::desktop::i18n::t("session-window-share-page-unoffered").as_str()),
        "and says so in words"
    );
    assert!(
        rows(&shares(&two.host.session), "sharing").is_empty(),
        "a share that waits is not said to be shared: {}",
        shares(&two.host.session)
    );

    // The window names itself: its page is offered, and the share is the page's.
    app.say(&FloatingSurfaceClientMessage::Toolbar {
        toolbar: None,
        instance: Some(front),
    });
    assert!(
        two.within(LINK, &mut [&mut app], |two, _| {
            shared_how(&two.host) == (vec![], vec![front], vec![])
        }),
        "the window named itself as {front}, the session offers the pages of {:?}, and its \
         share is not the page's: {}",
        two.offered(),
        shares(&two.host.session)
    );
    assert!(
        two.within(LINK, &mut [&mut app], |two, apps| {
            heard(&two.viewer, HOST, "Framework");
            apps[0].asked()
        }),
        "the window's app was never asked for its page; the session told it {:?}, and says {}",
        app.told(),
        shares(&two.host.session)
    );
    app.hand_over(&page, Some(front));
    let drawn = |two: &TwoWindows| {
        two.viewer
            .session
            .handle()
            .peer_surface_read(front)
            .is_some_and(|tile| tile.page && tile.state == StreamState::Pictured)
    };
    assert!(
        two.within(LINK, &mut [&mut app], |two, _| {
            heard(&two.viewer, HOST, "Framework");
            drawn(two)
        }),
        "the page was not drawn on the watching shell: the sharing device says {}, the watching \
         one {}",
        shares(&two.host.session),
        shares(&two.viewer.session)
    );
    assert_eq!(
        shared_how(&two.host),
        (vec![], vec![front], vec![]),
        "the window goes out as its page and as nothing else"
    );
}

/// A page offered while its window is shared as pictures takes the share over. The window is
/// shared before its app said anything, by an app this device holds no package of: nothing says
/// it draws a page, so it goes out as pictures and the watching shell decodes them. Then the app
/// says it draws a page. In that pass the pictures end: the sharing device captures the window
/// no longer, shares it as its page and says so, and the watching shell lets the pictures' tile
/// go. Once the viewer opts in, that shell draws the page and its words.
///
/// Before, nothing turned a share of pictures into a share of the page: the window went on as
/// pictures until its share was stopped.
#[test]
fn a_page_offered_while_its_window_is_shared_as_pictures_takes_the_share_over() {
    const HOST: u8 = 0xa7;
    let mut two = before_any_share([HOST, 0xa8]);
    let tab = two.tab;
    share_and_tell(&mut two, HOST);
    assert!(
        two.within(PICTURED, false, |two| {
            heard(&two.viewer, HOST, "Framework");
            says_pictured(&two.viewer, two.tab)
        }),
        "the window's pictures did not reach the watching shell:{}",
        two.said()
    );
    assert_eq!(shared_how(&two.host), (vec![tab], vec![], vec![]));
    let pictures = two.received().expect("the pictures' stream");
    assert_ne!(pictures["codec"].as_str(), Some(CODEC));
    assert!(
        two.tile().is_some_and(|tile| !tile.page),
        "the tile decodes pictures"
    );
    assert_eq!(
        two.shared().expect("the share")["as_page"],
        false,
        "the sharing device says it sends pictures"
    );
    assert!(
        !names_the_page(&two),
        "pictures name nothing of the page: {:?}",
        named_on_the_watching_shell(&two)
    );

    // The app says its window draws a page, on its own connection.
    let mut app = App::launched(&two.host.session);
    app.say(&FloatingSurfaceClientMessage::PaintCapable);
    two.app = Some(app);
    assert!(
        two.within(LINK, false, |two| {
            shared_how(&two.host) == (vec![], vec![two.tab], vec![])
        }),
        "the app offered its window's page, and the window is still shared as pictures:{}",
        two.said()
    );
    let shared = two.shared().expect("the page's share");
    assert_eq!(
        shared["as_page"], true,
        "it is shared as its page: {shared}"
    );
    assert_eq!(
        shared["input_allowed"], false,
        "nobody controls a page: {shared}"
    );

    // The viewer has no package for this app. Its announcement identifies a page, and the
    // automatic picture watch ends without ever requesting the page.
    assert!(
        two.within(LINK, false, |two| {
            heard(&two.viewer, HOST, "Framework");
            two.available() && two.asked().is_empty() && two.tile().is_none()
        }),
        "the picture watch did not become an offer to watch the page:{}",
        two.said()
    );
    assert!(!two.app_asked(), "a picture watch never requests the page");
    watch(&mut two.viewer, tab);
    assert!(
        two.within(LINK, false, |two| {
            heard(&two.viewer, HOST, "Framework");
            two.received()
                .is_some_and(|stream| stream["codec"].as_str() == Some(CODEC))
                && two.asked() == [Track::Page(two.tab)]
                && two.tile().is_some_and(|tile| tile.page)
        }),
        "the page did not take the pictures' place on the watching shell: it asks the live_session for \
         {:?}:{}",
        two.asked(),
        two.said()
    );
    // What it asks the live session for reaches the sharing device's live session through their relay: once
    // it does, nobody asks for the window's pictures any more.
    assert!(
        two.within(LINK, false, |two| {
            heard(&two.viewer, HOST, "Framework");
            pictures_wanted(&two.host).is_empty()
        }),
        "the watching device still asks for the window's pictures: {:?}:{}",
        pictures_wanted(&two.host),
        two.said()
    );

    // The app is asked for the page on its connection, hands it over, and the page is drawn.
    let deadline = Instant::now() + LINK;
    let mut handed: Option<Instant> = None;
    while !(page_drawn(&two) && names_the_page(&two)) {
        assert!(
            Instant::now() < deadline,
            "the page that took the share over was not drawn on the watching shell, which \
             names {:?}; the app was told {:?}:{}",
            named_on_the_watching_shell(&two),
            two.app.as_ref().map(App::told),
            two.said()
        );
        two.pass(false);
        heard(&two.viewer, HOST, "Framework");
        if two.app_asked() && handed.is_none_or(|at| at.elapsed() >= HANDED_EVERY) {
            two.app_hands_over();
            handed = Some(Instant::now());
        }
    }

    // It stays the page's: a picture sent before the page took over, and carried after, draws
    // nothing over it.
    for _ in 0..HELD {
        two.pass(false);
        heard(&two.viewer, HOST, "Framework");
    }
    assert!(
        page_drawn(&two),
        "the page did not stay on the watching shell:{}",
        two.said()
    );
    assert_eq!(shared_how(&two.host), (vec![], vec![tab], vec![]));
    assert_eq!(
        two.viewer.session.handle().peer_surface_tabs(),
        vec![tab],
        "one tile stands for the window, in the tab the shell lists it in"
    );
}

/// A window shared by its tab alone goes out as its page, whatever workspace its app's offer
/// was filed under. Whoever shares at the session's actions names the tab and nothing else, so
/// the workspace is the one whose layout holds the tab. The offer is filed under the workspace
/// the app's launch named, here none, as for an app started in no workspace. The share is what
/// says where the page goes: the window is its page's from its first pass, nothing of it is
/// captured, and the watching shell draws the page.
///
/// Before, a window was shared as its page only if the two names were the same text: any other
/// offer left the window to be shared as pictures.
#[test]
fn a_window_shared_by_its_tab_alone_goes_out_as_its_page_whatever_its_offer_was_filed_under() {
    const HOST: u8 = 0xa9;
    let mut two = before_any_share([HOST, 0xaa]);
    let tab = two.tab;
    two.host.session.shared.pages.borrow_mut().capable(tab, "");
    two.host
        .session
        .invoke(
            SHARES_RESOURCE,
            "share",
            &arguments(serde_json::json!({ "tab": tab.to_string() })),
        )
        .expect("the window is shared by naming its tab");
    assert!(
        two.within(LINK, false, |two| {
            two.shared().is_some() && names_the_share(&two.host.session, two.tab)
        }),
        "the window was not shared:{}",
        two.said()
    );
    assert_eq!(
        shared_how(&two.host),
        (vec![], vec![tab], vec![]),
        "a window whose app offers its page is shared as pictures: {}",
        shares(&two.host.session)
    );
    assert_eq!(
        two.shared().expect("the share")["workspace"].as_str(),
        Some(WORKSPACE),
        "a share that names no workspace is with the one whose layout holds the tab"
    );
    carry_governance(&two.host.session, &two.viewer.session);
    heard(&two.viewer, HOST, "Framework");
    watch_offer(&mut two.viewer, tab);
    assert!(
        two.within(LINK, true, |two| {
            heard(&two.viewer, HOST, "Framework");
            page_drawn(two)
        }),
        "the page was not drawn on the watching shell:{}",
        two.said()
    );
    assert_eq!(shared_how(&two.host), (vec![], vec![tab], vec![]));
}

/// A window whose app's package says it is its page waits for the page from the first pass of
/// its share: the app has said nothing to the session yet, a device asks for the window's
/// pictures, and none is captured. Once the app offers the page, the share is the page's and the
/// watching shell draws it.
#[test]
fn a_window_whose_package_says_it_is_its_page_waits_for_the_page_before_its_app_spoke() {
    const HOST: u8 = 0xab;
    let mut two = before_any_share([HOST, 0xac]);
    let tab = two.tab;
    two.host
        .session
        .shared
        .window_shares
        .borrow_mut()
        .pages_declared_by(|app| app == APP);
    share_and_tell(&mut two, HOST);
    watch_offer(&mut two.viewer, tab);
    assert!(
        two.within(LINK, false, |two| {
            heard(&two.viewer, HOST, "Framework");
            pictures_wanted(&two.host) == [two.tab]
        }),
        "the watching device never asked for the window:{}",
        two.said()
    );
    for _ in 0..HELD {
        two.pass(false);
        heard(&two.viewer, HOST, "Framework");
        assert_eq!(
            shared_how(&two.host),
            (vec![], vec![], vec![tab]),
            "the share of a window that is its page does not wait for the page: {}",
            shares(&two.host.session)
        );
    }
    assert!(
        two.received().is_none() && two.opened() == 0,
        "something of the window reached the watching device:{}",
        two.said()
    );
    let waits = starting_row(&two.host, tab).expect("the share that waits");
    assert_eq!(waits["awaits_page"], true, "it waits for its page: {waits}");
    assert_eq!(
        waits["waiting_for"].as_str(),
        Some(tilo_session_core::desktop::i18n::t("session-window-share-page-unoffered").as_str())
    );

    // The app offers its window's page.
    two.host
        .session
        .shared
        .pages
        .borrow_mut()
        .capable(tab, WORKSPACE);
    assert!(
        two.within(LINK, true, |two| {
            heard(&two.viewer, HOST, "Framework");
            page_drawn(two)
        }),
        "the page was not drawn on the watching shell once it was offered:{}",
        two.said()
    );
    assert_eq!(shared_how(&two.host), (vec![], vec![tab], vec![]));
}

/// A share can be stopped while it is still waiting for the app. A late offer does not
/// resurrect the grant or send anything to the device that asked to watch.
#[test]
fn stopping_before_the_first_page_cancels_the_offer() {
    const HOST: u8 = 0xe6;
    let mut two = before_any_share([HOST, 0xe7]);
    let tab = two.tab;
    for member in [&two.host, &two.viewer] {
        member
            .session
            .shared
            .window_shares
            .borrow_mut()
            .pages_declared_by(|app| app == APP);
    }
    share_and_tell(&mut two, HOST);
    watch_offer(&mut two.viewer, tab);
    assert!(starting_row(&two.host, tab).is_some_and(|row| row["awaits_page"] == true));
    two.host
        .session
        .invoke(
            SHARES_RESOURCE,
            "stop",
            &arguments(serde_json::json!({ "tab": tab.to_string() })),
        )
        .expect("cancel the pending share");
    assert!(
        two.within(LINK, false, |two| {
            starting_row(&two.host, tab).is_none() && !names_the_share(&two.host.session, tab)
        }),
        "{}",
        two.said()
    );
    carry_governance(&two.host.session, &two.viewer.session);
    two.host
        .session
        .shared
        .pages
        .borrow_mut()
        .capable(tab, WORKSPACE);
    for _ in 0..HELD {
        two.pass(true);
        assert_eq!(shared_how(&two.host), (vec![], vec![], vec![]));
        assert!(two.tile().is_none() && two.received().is_none());
    }
    let reading = shares(&two.viewer.session);
    assert!(rows(&reading, "available").is_empty() && rows(&reading, "watching").is_empty());
    assert!(two.asked().is_empty() && two.wanted().is_empty());
}

/// A VM asks the workspace host to sign the grant. A pending, refused or cancelled request
/// cannot start a live page, even for a device that asks the relay for the page directly.
#[test]
fn a_page_waits_for_the_signed_grant_and_stops_when_it_is_revoked() {
    use std::cell::RefCell;
    use tilo_actions::remote::{Completer, Pending, pending};
    use tilo_desktop_model::window_share::window_node;
    use tilo_session_core::desktop::i18n::t;

    type Answer = Result<(), String>;
    struct Host {
        tab: u64,
        pending: RefCell<Option<(bool, Completer<Answer>)>>,
    }

    impl crate::window_share::ShareSource for Host {
        fn share(&self, workspace: &str, app_id: &str, tab: u64, shared: bool) -> Pending<Answer> {
            assert_eq!(workspace, WORKSPACE);
            assert_eq!(tab, self.tab);
            assert_eq!(
                app_id, APP,
                "Stop names the exact node of the initial grant"
            );
            let (complete, answer) = pending();
            assert!(self.pending.replace(Some((shared, complete))).is_none());
            answer
        }
    }
    impl Host {
        fn answer(&self, granting: bool, answer: Answer) {
            let (asked, done) = self.pending.take().expect("a request to the host");
            assert_eq!(asked, granting);
            done.complete(answer);
        }
    }

    const OWNER: u8 = 0xea;
    let mut two = before_any_share([OWNER, 0xeb]);
    let tab = two.tab;
    let host = Rc::new(Host {
        tab,
        pending: RefCell::default(),
    });
    two.host
        .session
        .shared
        .window_shares
        .borrow_mut()
        .shares_from(host.clone());
    two.host
        .session
        .shared
        .pages
        .borrow_mut()
        .capable(tab, WORKSPACE);
    let mut watcher = Watcher::of(0xec, device(OWNER));
    watcher.show(&[tab]);
    let live = crate::calls::live_sessions_of(&two.host.sync)
        .remove(WORKSPACE)
        .expect("live session");
    let stop = |two: &mut Two| {
        two.host
            .session
            .invoke(
                SHARES_RESOURCE,
                "stop",
                &arguments(serde_json::json!({ "tab": tab.to_string() })),
            )
            .expect("cancel the request");
        two.pass(false);
    };

    share(&mut two.host, APP, tab);
    assert!(two.within(LINK, false, |two| {
        starting_row(&two.host, tab).is_some() && live.wanted_pages() == [tab]
    }));
    assert!(two.wanted().is_empty());
    host.answer(true, Err("refused".to_owned()));
    assert!(two.within(ASKED, true, |two| {
        starting_row(&two.host, tab)
            .is_some_and(|row| row["waiting_for"] == t("session-window-share-grant-refused"))
    }));
    assert!(two.shared().is_none() && two.wanted().is_empty());
    watcher.hear();
    assert!(watcher.texts(tab).is_empty());
    stop(&mut two);

    // A late successful grant after Stop must be withdrawn even before the VM sees a copy.
    share(&mut two.host, APP, tab);
    two.pass(false);
    stop(&mut two);
    host.answer(true, Ok(()));
    assert!(two.within(ASKED, false, |_| host.pending.borrow().is_some()));
    host.answer(false, Ok(()));
    assert!(two.shared().is_none() && two.wanted().is_empty());

    // A successful receipt alone still sends nothing until this scope is visible locally.
    share(&mut two.host, APP, tab);
    two.pass(false);
    host.answer(true, Ok(()));
    for _ in 0..8 {
        two.pass(true);
        assert!(two.shared().is_none() && two.wanted().is_empty());
    }
    let shell = two.host.session.handle();
    let mut tree = shell.read(Clone::clone);
    tree.workspaces[0].policy.share_with_everyone(
        &window_node(WORKSPACE, APP, tab),
        Some(Role::Viewer),
        &person(OWNER),
    );
    shell.replace_tree(tree);
    // The grant is now real, but the raw subscriber has no permission to read it.
    assert!(two.within(ASKED, false, |two| two.shared().is_some()));
    heard(&two.host, 0xec, "Reader");
    watcher.ask(&[tab]);
    for _ in 0..16 {
        two.pass(true);
        watcher.hear();
        assert!(two.wanted().is_empty() && watcher.texts(tab).is_empty());
    }
    admit_reader(&two.host, 0xec);
    watcher.ask(&[tab]);
    assert!(
        two.within(LINK, true, |two| {
            watcher.hear();
            two.wanted() == [tab] && watcher.holds(tab, "Alpha", "Omega")
        }),
        "{}",
        two.said()
    );
    let shell = two.host.session.handle();
    let mut tree = shell.read(Clone::clone);
    tree.workspaces[0].end_window_shares(tab);
    shell.replace_tree(tree);
    assert!(two.within(ASKED, false, |two| two.shared().is_none()
        && two.wanted().is_empty()));
}

/// A window of an app that draws no page is shared as pictures, as it always was, on a device
/// that knows of another app that it draws its windows' pages: by its package, and by what it
/// said to the session.
#[test]
fn a_window_of_an_app_that_draws_no_page_is_shared_as_pictures_beside_one_that_does() {
    const HOST: u8 = 0xad;
    let mut two = before_any_share([HOST, 0xae]);
    let tab = two.tab;
    two.host
        .session
        .shared
        .window_shares
        .borrow_mut()
        .pages_declared_by(|app| app == PHOTOS);
    two.host.session.shared.pages.borrow_mut().engine_of(PHOTOS);
    share_and_tell(&mut two, HOST);
    assert!(
        two.within(PICTURED, false, |two| {
            heard(&two.viewer, HOST, "Framework");
            says_pictured(&two.viewer, two.tab)
        }),
        "the window's pictures did not reach the watching shell:{}",
        two.said()
    );
    assert_eq!(shared_how(&two.host), (vec![tab], vec![], vec![]));
    let shared = two.shared().expect("the share");
    assert_eq!(
        shared["as_page"], false,
        "it goes out as pictures: {shared}"
    );
    assert_eq!(shared["streaming"], true, "and is sent: {shared}");
    assert!(
        two.tile().is_some_and(|tile| !tile.page),
        "the watching shell decodes pictures"
    );
}

/// Withholding a window while it is being watched revokes its grant as well as
/// the page the watcher can see and read. Lifting the protection is not consent
/// to share it again.
#[test]
fn a_page_that_becomes_private_stops_sharing_and_cannot_be_shared_by_action() {
    let mut two = Two::sharing_from_its_app([0xe8, 0xe9]);
    let tab = two.tab;
    let cleared = |two: &Two| {
        two.tile().is_none()
            && named_on_the_watching_shell(two)
                .into_iter()
                .chain(two.viewer.session.accessible_labels())
                .all(|name| !name.contains("Alpha") && !name.contains("Paint stream"))
    };
    assert!(two.within(ASKED, false, Two::app_asked), "{}", two.said());
    two.app_hands_over();
    assert!(
        two.within(LINK, false, |two| page_drawn(two) && names_the_page(two)),
        "{}",
        two.said()
    );

    two.app.as_mut().expect("the sharing app").say(
        &FloatingSurfaceClientMessage::SetCaptureProtection {
            protected: true,
            generation: Some(1),
        },
    );
    assert!(
        two.within(LINK, false, |two| {
            two.host.session.handle().withholds_share(tab, APP)
                && two.shared().is_none()
                && !names_the_share(&two.host.session, tab)
        }),
        "{}",
        two.said()
    );
    carry_governance(&two.host.session, &two.viewer.session);
    assert!(
        two.within(LINK, false, |two| {
            two.received().is_none() && two.asked().is_empty() && cleared(two)
        }),
        "{}",
        two.said()
    );
    assert!(
        two.host
            .session
            .invoke(
                SHARES_RESOURCE,
                "share",
                &arguments(serde_json::json!({ "tab": tab.to_string() })),
            )
            .is_err(),
        "an explicit action must be denied too"
    );
    // A caller with the compositor's identifier of the private page cannot name
    // it as an ordinary app's window, even in an otherwise valid picture share.
    let private_window = identifier_of(two.host.session.compositor(), APP);
    let _photos = mapped(&mut two.host.session, PHOTOS);
    let photos = tab_of(&two.host.session, PHOTOS);
    two.host
        .session
        .invoke(
            SHARES_RESOURCE,
            "share",
            &arguments(serde_json::json!({
                "tab": photos.to_string(),
                "app_id": PHOTOS,
                "window": private_window,
                "workspace": WORKSPACE,
            })),
        )
        .expect("the compositor checks this window identifier on the next pass");
    two.pass(false);
    assert_eq!(shared_how(&two.host), (vec![], vec![], vec![]));
    assert!(!names_the_share(&two.host.session, photos));
    two.app.as_mut().expect("the sharing app").say(
        &FloatingSurfaceClientMessage::SetCaptureProtection {
            protected: false,
            generation: Some(2),
        },
    );
    assert!(two.within(LINK, false, |two| {
        !two.host.session.handle().withholds_share(tab, APP)
    }));
    for _ in 0..HELD {
        two.pass(false);
        assert_eq!(shared_how(&two.host), (vec![], vec![], vec![]));
        assert!(cleared(&two));
    }
}
