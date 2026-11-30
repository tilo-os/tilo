//! Where a sheet sits: the display the person is working on, the first one when that display is
//! gone, and above a window that fills the display without that window keeping the keyboard.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::time::Duration;

use crate::common::window::{Client, KEY_A, KEY_ESCAPE, WINDOW, WINDOW_BYTES, window_of};
use tilo_actions::ResourceSpec;
use tilo_compositor::{Compositor, OutputConfig, Screenshot};
use tilo_session::{Options, Session};
use tilo_session_core::desktop::verbs::DISPLAY_KIND;
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;

const WIDTH: i32 = 1000;
const HEIGHT: i32 = 700;

/// A session on `outputs` , each `WIDTH` x `HEIGHT` at the place it names.
fn session_at(outputs: &[OutputConfig]) -> Session {
    let mut session = crate::common::headless_on(
        outputs,
        Options {
            collab: false,
            ..Options::default()
        },
    );
    session.step(Duration::from_millis(1)).unwrap();
    session
}

/// The displays `HEADLESS-1` and further, `WIDTH` x `HEIGHT` at `places` .
fn displays_at(places: &[(i32, i32)]) -> Session {
    let outputs: Vec<OutputConfig> = places
        .iter()
        .enumerate()
        .map(|(index, place)| {
            OutputConfig::new(format!("HEADLESS-{}", index + 1), WIDTH, HEIGHT).at(place.0, place.1)
        })
        .collect();
    session_at(&outputs)
}

/// Two displays side by side.
fn docked() -> Session {
    displays_at(&[(0, 0), (WIDTH, 0)])
}

fn client(session: &mut Session) -> Client {
    let mut client = Client::connect(session.compositor());
    client.pump(session, |_, seen| {
        seen.wm_base.is_some() && seen.shm.is_some() && seen.seat.is_some()
    });
    // The state tells the client its capabilities on its first event.
    client.pump(session, |_, seen| seen.keyboard.is_some());
    client
}

/// Open toplevel of `app_id` (set up by `before` ), drawn at the size it was configured to, else
/// `fallback` , and wait until it is mapped.
fn map(
    session: &mut Session,
    client: &mut Client,
    app_id: &str,
    fallback: (i32, i32),
    before: impl FnOnce(&XdgToplevel),
) -> usize {
    client.map(session, app_id, fallback, before)
}

/// The window of `app` and its rectangle `(x, y, w, h)` .
fn window(compositor: &Compositor, app: &str) -> Option<(u64, (i32, i32, i32, i32))> {
    window_of(compositor, app)
}

fn rect(session: &mut Session, app: &str) -> (i32, i32, i32, i32) {
    window(session.compositor(), app).expect("mapped").1
}

/// The displays the shell publishes, in reading order.
fn displays(session: &Session) -> Vec<ResourceSpec> {
    fn find(resources: &[ResourceSpec], hit: &dyn Fn(&ResourceSpec) -> bool) -> Vec<ResourceSpec> {
        resources
            .iter()
            .flat_map(|resource| {
                let mut found = find(&resource.children, hit);
                if hit(resource) {
                    found.insert(0, resource.clone());
                }
                found
            })
            .collect()
    }
    find(&session.resources(), &|resource| {
        resource.kind == DISPLAY_KIND
    })
}

fn focuses(session: &mut Session, client: &mut Client, index: usize) {
    let display = displays(session)[index].id.clone();
    session
        .invoke(display.as_str(), "focus-display", &serde_json::Map::new())
        .unwrap_or_else(|error| panic!("{display:?} focus: {error:?}"));
    for _ in 0..4 {
        client.exchange();
        session.step(Duration::from_millis(1)).unwrap();
    }
}

/// A frame of `output` , once the session has drawn what it has.
fn shot(session: &mut Session, output: &str) -> Screenshot {
    session
        .compositor()
        .screenshot(output)
        .unwrap_or_else(|error| panic!("a frame of {output}: {error}"))
}

fn pixel(frame: &Screenshot, x: i32, y: i32) -> [u8; 4] {
    let x = u32::try_from(x).expect("on the output");
    let y = u32::try_from(y).expect("on the output");
    frame.pixel(x, y).expect("a pixel of the frame")
}

/// The rectangle of the display `HEADLESS-2` , the right one of two.
fn right() -> (i32, i32, i32, i32) {
    (WIDTH, 0, WIDTH, HEIGHT)
}

/// Put the display sheet up, as Super+P does.
fn open_display_sheet(session: &mut Session) {
    session
        .invoke(
            tilo_session_core::shell::DISPLAYS_RESOURCE,
            "open-sheet",
            &serde_json::Map::new(),
        )
        .expect("the display sheet opens");
}

/// Where the surface stack places the display sheet while it is up, `(x, y, w, h)` .
fn display_sheet_place(session: &Session) -> Option<(f64, f64, f64, f64)> {
    let overlays = session.read(tilo_session_core::shell::OVERLAYS)?;
    let surface = overlays["stack"]
        .as_array()?
        .iter()
        .find(|surface| surface["part"] == "displays")?
        .clone();
    let place = &surface["place"];
    Some((
        place["x"].as_f64()?,
        place["y"].as_f64()?,
        place["w"].as_f64()?,
        place["h"].as_f64()?,
    ))
}

/// Whether the place `(x, y, w, h)` lies on the display `(dx, dy, dw, dh)` .
fn on_display(place: (f64, f64, f64, f64), display: (i32, i32, i32, i32)) -> bool {
    let (x, y, w, h) = place;
    let (dx, dy, dw, dh) = display;
    x >= f64::from(dx)
        && y >= f64::from(dy)
        && x + w <= f64::from(dx + dw)
        && y + h <= f64::from(dy + dh)
}

/// The first row under the top bar: everything below is the shell the banners and cards float over.
fn under_bar() -> i32 {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the bar's height is a few dozen pixels"
    )]
    let height = tilo_session_core::desktop::overlays::TOPBAR_HEIGHT_PX.ceil() as i32;
    height
}

/// How many pixels of `after` below row `from` differ from `before` : both frames of one display.
fn changed(before: &Screenshot, after: &Screenshot, from: i32) -> usize {
    let rows = i32::try_from(after.height).expect("a display with rows");
    let columns = i32::try_from(after.width).expect("a display with columns");
    let mut count = 0;
    for y in from..rows {
        for x in 0..columns {
            if pixel(before, x, y) != pixel(after, x, y) {
                count += 1;
            }
        }
    }
    count
}

tilo_test_env::scenario! {
    fn sheets_and_cards_stand_on_the_display_in_focus;

    phase a_sheet_opens_on_the_display_in_focus;
    // Where every sheet puts itself: on the display the person is working on.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = docked();
        let mut client = client(&mut session);
        assert_eq!(displays(&session).len(), 2, "the shell tells both apart");
        focuses(&mut session, &mut client, 1);

        let before_left = shot(&mut session, "HEADLESS-1");
        let before_right = shot(&mut session, "HEADLESS-2");

        open_display_sheet(&mut session);
        client.pump(&mut session, |session, _| {
            display_sheet_place(session).is_some_and(|place| on_display(place, right()))
        });
        let place = display_sheet_place(&session).expect("the sheet is up for the person");
        assert!(
            on_display(place, right()),
            "the sheet stands on the display in focus: {place:?}"
        );
        // The sheet's card stands in the middle of the display it covers.
        let (cx, cy) = (WIDTH + WIDTH / 2, HEIGHT / 2);

        let _after_right = crate::common::wait_for(
            &mut session,
            format!("the sheet drawn on the display in focus, at ({cx}, {cy}) of it"),
            |session| {
                session.step(Duration::from_millis(16)).expect("step");
                let frame = shot(session, "HEADLESS-2");
                (pixel(&frame, cx, cy) != pixel(&before_right, cx, cy)).then_some(frame)
            },
        );
        let after_left = shot(&mut session, "HEADLESS-1");
        assert_eq!(
            pixel(&after_left, cx - WIDTH, cy),
            pixel(&before_left, cx - WIDTH, cy),
            "and nothing of it reaches the other display"
        );
    }

    phase a_banner_and_an_activity_card_stand_on_the_display_in_focus;
    // A banner and an activity card stand where the sheets do: on the display the person is working
    // on, and on the other display once they work there.
    {
        use tilo_notifications_service::centre::Notification;
        use ui::live_activity::{Kind, Published, Summary};

        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = docked();
        let mut client = client(&mut session);
        assert_eq!(displays(&session).len(), 2, "the shell tells both apart");
        // Each display as it looks with and without the focus: the strip column's controls stand
        // on the display in focus, so they move with it whatever the banner does.
        focuses(&mut session, &mut client, 0);
        let left_in_focus = shot(&mut session, "HEADLESS-1");
        let right_away = shot(&mut session, "HEADLESS-2");
        focuses(&mut session, &mut client, 1);
        let left = shot(&mut session, "HEADLESS-1");
        let right = shot(&mut session, "HEADLESS-2");

        // An app floats a card over the shell, and a notification puts a banner beside it.
        let mut card = Published::of(Summary::new(Kind::Timer, "Tea", "4:32").with_id("tea"));
        card.overlay = true;
        session.live_activities().show(
            "so.tilo.clocks",
            Some(serde_json::to_value(card).expect("an activity is JSON")),
        );
        session.notifications().post(
            Notification::new("Build finished", "All 524 tests passed")
                .with_shown_at(tilo_process_services::time::now())
                .with_dismiss_after(Duration::from_secs(60)),
        );
        crate::common::wait_for(
            &mut session,
            "the banner and the card drawn on the display in focus",
            |session| {
                session.step(Duration::from_millis(16)).expect("step");
                let shown = session.shell_text_bounds("Build finished");
                let frame = shot(session, "HEADLESS-2");
                (shown.is_some() && changed(&right, &frame, under_bar()) > 1_000).then_some(())
            },
        );
        assert_eq!(
            session.notifications().log().active().len(),
            1,
            "the banner is up for the person"
        );
        assert_eq!(
            changed(&left, &shot(&mut session, "HEADLESS-1"), under_bar()),
            0,
            "nothing of them reaches the other display"
        );

        // The person moves to the other display: what stands over the shell moves with them.
        focuses(&mut session, &mut client, 0);
        crate::common::wait_for(
            &mut session,
            "the banner and the card on the display the person works on",
            |session| {
                session.step(Duration::from_millis(16)).expect("step");
                let frame = shot(session, "HEADLESS-1");
                (changed(&left_in_focus, &frame, under_bar()) > 1_000).then_some(())
            },
        );
        assert_eq!(
            changed(&right_away, &shot(&mut session, "HEADLESS-2"), under_bar()),
            0,
            "and nothing of them stays behind"
        );
    }

    phase a_window_filling_the_display_keeps_the_sheet_on_top_and_takes_no_keys;
    // A window maximised over the whole display stays under the sheet, and the sheet, not the window,
    // gets the person's keys while it is up.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = session_at(&[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)]);
        let mut client = client(&mut session);
        let editor = map(
            &mut session,
            &mut client,
            "org.example.Editor",
            (300, 200),
            |_| {},
        );
        client.toplevel(editor).set_maximized();

        // The compositor hands the client the size it fills, which the client then draws at: nothing of
        // the display shows around it.
        let before = client.seen.toplevels[editor].size;
        client.pump(&mut session, |_, seen| seen.toplevel(editor).size != before);
        if let Some((w, h)) = client.seen.toplevels[editor].size
            && w > 0
            && h > 0
        {
            client.show(editor, w, h, WINDOW_BYTES);
        }
        client.pump(&mut session, |session, _| {
            let (x, y, w, h) = rect(session, "org.example.Editor");
            x == 0 && w == WIDTH && y + h == HEIGHT
        });
        client.pump(&mut session, |_, seen| seen.keyboard_focused);

        // The window has the keyboard to itself before the sheet comes up.
        client.tap(&mut session, KEY_A);
        client.pump(&mut session, |_, seen| seen.keys.contains(&(KEY_A, true)));
        assert!(
            !client.seen.keys.iter().any(|(key, _)| *key == KEY_ESCAPE),
            "no key of the sheet's reached the window yet: {:?}",
            client.seen.keys
        );

        let before = shot(&mut session, "HEADLESS-1");
        open_display_sheet(&mut session);
        client.pump(&mut session, |session, _| {
            display_sheet_place(session).is_some()
        });
        // The sheet's card stands in the middle of the display.
        let (cx, cy) = (WIDTH / 2, HEIGHT / 2);
        let (wx, wy, ww, wh) = rect(&mut session, "org.example.Editor");
        assert!(
            cx >= wx && cx < wx + ww && cy >= wy && cy < wy + wh,
            "the sheet's middle ({cx}, {cy}) is over the window {:?}",
            (wx, wy, ww, wh)
        );
        assert_eq!(
            pixel(&before, cx, cy),
            WINDOW,
            "the window filled the display at ({cx}, {cy}) before the sheet"
        );
        crate::common::wait_for(
            &mut session,
            "the sheet painting over the maximised window",
            |session| {
                session.step(Duration::from_millis(16)).expect("step");
                let frame = shot(session, "HEADLESS-1");
                (pixel(&frame, cx, cy) != WINDOW).then_some(())
            },
        );
        let (x, y, w, h) = rect(&mut session, "org.example.Editor");
        assert_eq!(
            (x, w, y + h),
            (0, WIDTH, HEIGHT),
            "and the window still fills the display"
        );

        // Escape is the sheet's while it is up: the window sees nothing of it.
        let seen_before = client.seen.keys.clone();
        client.tap(&mut session, KEY_ESCAPE);
        client.pump(&mut session, |session, _| {
            display_sheet_place(session).is_none()
        });
        assert_eq!(
            client.seen.keys, seen_before,
            "Escape closed the sheet and never reached the window"
        );

        // The window is still the client with focus, and takes keys again once the sheet is gone.
        assert!(client.seen.keyboard_focused, "the window kept the state");
        client.tap(&mut session, KEY_A);
        client.pump(&mut session, |_, seen| {
            seen.keys
                .iter()
                .filter(|(key, pressed)| *key == KEY_A && *pressed)
                .count()
                >= 2
        });
    }
}
