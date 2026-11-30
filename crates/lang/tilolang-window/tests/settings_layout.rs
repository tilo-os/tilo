//! Settings laid out at the sizes people keep windows in: every pane fits its window, the
//! sidebar folds into a drawer at a phone's width and opens a place from it, a long name wraps
//! rather than pushing content past the edge, a tall pane scrolls, and a larger text scale keeps
//! it all inside.
//!
//! What the deleted Rust app's layout tests checked, read off the production window after a real
//! layout pass: no rasterising, no GPU.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test assertions"
)]

mod support;

use support::{accessible, open, open_pane, said, set_reading, settle, settle_motion, shows};
use tilo_ui_base::widget::Widget;
use tilolang_window::Window;

/// Every pane the sidebar opens, by the app's own name for it.
const PANES: &[&str] = &[
    "appearance",
    "themes",
    "shell",
    "accessibility",
    "notifications",
    "shortcuts",
    "region",
    "spelling",
    "default_apps",
    "time",
    "network",
    "bluetooth",
    "usage",
    "displays",
    "sound",
    "speakers",
    "power",
    "drives",
    "server",
    "input",
    "content",
    "accounts",
    "billing",
    "permissions",
    "agent_models",
    "devices",
    "continuity",
    "firmware",
    "compatibility",
    "disk_unlock",
    "storage",
    "updates",
    "users",
    "about",
];

/// The windows people use, and the text scale they read at.
const WINDOWS: [((u32, u32), f32); 5] = [
    ((320, 568), 1.0),
    ((390, 844), 1.0),
    ((768, 1024), 1.0),
    ((1280, 800), 1.0),
    ((1280, 800), 1.5),
];

/// A rectangle as `[x, y, width, height]`.
fn rect(node: &ui::headless::InspectionNode) -> [f64; 4] {
    node.rect
}

fn right(node: &ui::headless::InspectionNode) -> f64 {
    rect(node)[0] + rect(node)[2]
}

fn bottom(node: &ui::headless::InspectionNode) -> f64 {
    rect(node)[1] + rect(node)[3]
}

/// Everything a pane draws past its window's right edge: a leaf whose visible part stands beyond
/// it, named for the person reading the failure.
fn past_the_edge(window: &Window, (width, height): (u32, u32)) -> Vec<String> {
    let snapshot = window.harness.inspection();
    let mut problems = Vec::new();
    let mut pending: Vec<&ui::headless::InspectionNode> = vec![&snapshot.root];
    while let Some(node) = pending.pop() {
        let r = rect(node);
        let drawn = r[2] > 0.5 && r[3] > 0.5;
        // A node stands where it is clipped only by its ancestors: one that is clipped out of
        // sight entirely (a drawer behind what the window shows) is not what a person reads.
        if drawn
            && right(node) > f64::from(width) + 1.0
            && r[1] + r[3] > 0.0
            && r[1] < f64::from(height)
        {
            problems.push(format!(
                "{} `{}` reaches {} past the window's {width}: {:?}",
                node.widget,
                node.semantics
                    .as_ref()
                    .and_then(|access| access.name.clone())
                    .unwrap_or_default(),
                right(node).round(),
                r
            ));
        }
        if bottom(node) < 0.0 {
            continue;
        }
        pending.extend(node.children.iter());
    }
    problems
}

/// Every pane fits every window: none of what it draws reaches past the window's right edge, and
/// the pane in front is the one chosen, drawn with words of its own.
#[test]
fn every_pane_fits_the_window_it_is_shown_in() {
    for (size, text_scale) in WINDOWS {
        let mut window = open(
            size,
            tilo_ui_base::Theme::light().with_text_scale(text_scale),
        );
        for pane in PANES {
            open_pane(&mut window, pane);
            assert!(
                !said(&window).is_empty(),
                "{pane} at {size:?} text {text_scale}: the window shows nothing"
            );
            let problems = past_the_edge(&window, size);
            assert!(
                problems.is_empty(),
                "{pane} at {size:?} text {text_scale} draws past its window: {problems:#?}"
            );
        }
    }
}

/// A phone's window folds the sidebar into a drawer and opens on the list of places: choosing one
/// shows it, and the window's way back to the list brings the list in front again.
#[test]
fn a_phone_folds_the_sidebar_into_a_drawer() {
    const PHONE: (u32, u32) = (390, 844);
    let mut window = open(PHONE, tilo_ui_base::Theme::light());

    assert!(
        !places_in_front(&window, PHONE).is_empty(),
        "a phone's window opens on the list of places: {:?}",
        said(&window)
    );
    assert!(
        !shows(&window, "Mode"),
        "and not on a pane: {:?}",
        said(&window)
    );

    press_place(&mut window, "Sound");
    settle_motion(
        &mut window,
        tilo_process_services::time::Duration::from_secs(1),
    );
    assert!(
        shows(&window, "Output"),
        "choosing Sound shows the Sound pane: {:?}",
        said(&window)
    );
    assert!(
        places_in_front(&window, PHONE).is_empty(),
        "the list goes behind what it opened: {:?}",
        said(&window)
    );

    press_window_control(&mut window, tilo_ui_nav::WINDOW_BACK);
    settle_motion(
        &mut window,
        tilo_process_services::time::Duration::from_secs(1),
    );
    assert!(
        !places_in_front(&window, PHONE).is_empty(),
        "the window's way back brings the list in front again: {:?}",
        said(&window)
    );
}

/// The sidebar's places the window shows now, inside its frame: a phone's window keeps the ones it
/// is not showing behind what it shows.
fn places_in_front(window: &Window, (width, height): (u32, u32)) -> Vec<String> {
    accessible(window)
        .into_iter()
        .filter(|node| node.role == tilo_ui_base::a11y::Role::TreeItem)
        .filter(|node| {
            node.bounds.is_some_and(|b| {
                b.x0 >= -0.5
                    && b.x1 <= f64::from(width) + 0.5
                    && b.y0 >= -0.5
                    && b.y1 <= f64::from(height) + 0.5
                    && b.x1 - b.x0 > 1.0
                    && b.y1 - b.y0 > 1.0
            })
        })
        .filter_map(|node| node.name)
        .collect()
}

/// Press the window's own control `id` in its bar: what a phone's window offers to go back to the
/// list of places it opened a pane from.
fn press_window_control(window: &mut Window, id: &str) {
    let node = window
        .harness
        .inspection()
        .root
        .nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .map_or_else(
            || {
                let ids: Vec<String> = window
                    .harness
                    .inspection()
                    .root
                    .nodes()
                    .into_iter()
                    .filter_map(|node| node.test_id.clone())
                    .collect();
                panic!("the window's bar offers {id}: {ids:?}")
            },
            |node| (node.rect[0], node.rect[1], node.rect[2], node.rect[3]),
        );
    window
        .harness
        .click_at(node.0 + node.2 / 2.0, node.1 + node.3 / 2.0);
    settle(window);
}

/// Press the sidebar's row `label`, where it stands.
fn press_place(window: &mut Window, label: &str) {
    let bounds = accessible(window)
        .into_iter()
        .find(|node| {
            node.role == tilo_ui_base::a11y::Role::TreeItem
                && node.name.as_deref() == Some(label)
                && node.bounds.is_some()
        })
        .and_then(|node| node.bounds)
        .unwrap_or_else(|| panic!("the list offers {label}"));
    window.harness.click_at(
        f64::midpoint(bounds.x0, bounds.x1),
        f64::midpoint(bounds.y0, bounds.y1),
    );
    settle(window);
}

/// A pane holding a long name wraps its words instead of pushing them past the window's edge.
#[test]
fn a_long_name_stays_inside_a_narrow_window() {
    const PHONE: (u32, u32) = (320, 568);
    let mut window = open(PHONE, tilo_ui_base::Theme::light());
    let long = "Wilhelmina Alexandrina Featherstonehaugh-McAllister the Third of \
                the Northern Quarter's Household";
    let people = format!(
        "{{\"serving\":true,\"accounts\":[{{\"username\":\"wilmadefeatherstonehaugh\",\
          \"full_name\":\"{long}\",\"uid\":1000,\"admin\":true,\"current\":true,\
          \"automatic_login\":false,\"automatic_login_error\":null}}],\
          \"read_error\":null,\"pending\":[],\"problem\":null}}"
    );
    set_reading(&window, "users", "so.tilo.device#Users", &people);
    open_pane(&mut window, "users");
    assert!(
        shows(&window, "Featherstonehaugh"),
        "the pane names the person: {:?}",
        said(&window)
    );
    let problems = past_the_edge(&window, PHONE);
    assert!(
        problems.is_empty(),
        "a long name stays inside the window: {problems:#?}"
    );
}

/// A pane taller than a short window scrolls: a wheel over it moves what it shows, and the pane
/// does not scroll sideways.
#[test]
fn a_tall_pane_scrolls_in_a_short_window() {
    const SHORT: (u32, u32) = (1100, 360);
    let mut window = open(SHORT, tilo_ui_base::Theme::light());
    open_pane(&mut window, "power");

    let before = content_scroll(&window);
    assert!(
        before.2 > before.1,
        "Power is taller than a short window: content {} tall in {}",
        before.2,
        before.1
    );
    // The pointer rests over the pane: a wheel is the pointer's, sent where it stands.
    window.harness.dispatch_to_root_with(
        &tilo_ui_base::synthetic_input::cursor_moved(
            f64::from(SHORT.0) / 2.0,
            f64::from(SHORT.1) / 2.0,
        ),
        &ui::winit::event::Modifiers::default(),
    );
    window.harness.relayout();
    for _ in 0..3 {
        window.harness.dispatch_to_root_with(
            &tilo_ui_base::synthetic_input::mouse_wheel(0.0, -3.0),
            &ui::winit::event::Modifiers::default(),
        );
        window.harness.relayout();
    }
    settle(&mut window);
    let after = content_scroll(&window);
    assert!(
        after.0 > before.0,
        "a wheel moves the pane: {} then {}",
        before.0,
        after.0
    );
    let problems = past_the_edge(&window, SHORT);
    assert!(problems.is_empty(), "{problems:#?}");
}

/// The settings list down the side scrolls by the wheel: its rows run past the window, and a wheel
/// over a row brings the places above the one it opened on into view.
#[test]
fn the_settings_sidebar_scrolls_by_wheel() {
    const WINDOW: (u32, u32) = (1280, 800);
    let mut window = open(WINDOW, tilo_ui_base::Theme::light());
    settle(&mut window);

    // Where a place's row stands now, when it is drawn inside the window.
    let place = |window: &Window, name: &str| {
        accessible(window)
            .into_iter()
            .find(|node| {
                node.role == tilo_ui_base::a11y::Role::TreeItem
                    && node.name.as_deref() == Some(name)
            })
            .and_then(|node| node.bounds)
    };
    let front = |window: &Window, name: &str| {
        place(window, name)
            .is_some_and(|b| b.y0 >= -0.5 && b.y1 <= f64::from(WINDOW.1) + 0.5 && b.x0 >= -0.5)
    };
    assert!(
        front(&window, "Appearance"),
        "the window opens on Appearance, drawn in the sidebar: {:?}",
        said(&window)
    );
    // Connectivity stands above the place the list opened on: a wheel up at the sidebar brings it.
    assert!(
        !front(&window, "Network"),
        "Network starts past the sidebar's head: {:?}",
        place(&window, "Network")
    );
    let at = place(&window, "Appearance").expect("Appearance's row");
    let (x, y) = (f64::midpoint(at.x0, at.x1), f64::midpoint(at.y0, at.y1));
    window.harness.dispatch_to_root_with(
        &tilo_ui_base::synthetic_input::cursor_moved(x, y),
        &ui::winit::event::Modifiers::default(),
    );
    window.harness.relayout();
    for _ in 0..6 {
        window.harness.dispatch_to_root_with(
            &tilo_ui_base::synthetic_input::mouse_wheel(0.0, 4.0),
            &ui::winit::event::Modifiers::default(),
        );
        window.harness.relayout();
    }
    settle(&mut window);
    assert!(
        front(&window, "Network"),
        "the wheel brings Network into the sidebar: {:?}",
        place(&window, "Network")
    );
}

/// Settings' own `read` answers a section by the name a read gives it, as the API reads the
/// document the panes set: the values its actions keep, whole and section by section.
#[test]
fn a_settings_section_reads_by_its_name() {
    use tilolang_tilo::runtime::Actor;
    use tilolang_tilo::runtime::ids::MemberId;

    let window = open((1280, 800), tilo_ui_base::Theme::light());
    let (published, ty) =
        tilolang_tilo::platform::section_root("power").expect("the power section");
    set_reading(
        &window,
        &published,
        &ty,
        r#"{"suspend_minutes":30,"battery_suspend_minutes":45}"#,
    );
    let host = window.instance.host().expect("the window runs an instance");
    let root_ty = host
        .package("so.tilo.settings")
        .expect("the app is loaded")
        .meta
        .types
        .iter()
        .find(|declared| declared.name == "Settings")
        .expect("the window's root")
        .id
        .clone();
    let root = host
        .root_resource("so.tilo.settings", &root_ty)
        .expect("the window's root resource");
    let reader = Actor::from(MemberId::person(support::PERSON));
    let reads = host.reads_for(&reader);
    let published_root = tilolang_tilo::naming::resource_id("so.tilo.settings", &root.id_string());
    for field in ["settings.power", "power"] {
        let ask = tilolang_tilo::ReadAsk {
            item: Some(published_root.clone()),
            field: Some(field.to_owned()),
            ..tilolang_tilo::ReadAsk::default()
        };
        let read = host
            .read_resource(&ask, &reads)
            .unwrap_or_else(|why| panic!("the read by {field:?}: {why}"));
        assert_eq!(read["suspend_minutes"], 30, "read by {field:?}: {read}");
        assert_eq!(
            read["battery_suspend_minutes"], 45,
            "read by {field:?}: {read}"
        );
    }
}

/// This device's display pane offers its display's scale, drawn from the snapshot the compositor
/// publishes: a machine with a screen says how large it draws, and does not show an empty page.
#[test]
fn the_displays_pane_offers_the_screens_scale() {
    let mut window = open((1280, 800), tilo_ui_base::Theme::light());
    set_reading(
        &window,
        "session:displays",
        "so.tilo.device#Displays",
        r#"{"displays":[{"connector":"eDP-1","name":"Built-in screen","brightness":null,
             "backlight":false,
             "colour":{"max_luminance_nits":100.0,"supports_pq_output":false,
                       "supports_hlg_output":false,"bt2020_gamut":false},
             "x":0,"y":0,"width":1280,"height":800,"scale":1.0,"transform":"normal",
             "primary":true,"bar_reached":false,"bar_covered":false,"dock_reached":false,
             "dock_covered":false,"mode":null,"modes":[],"hdr":false,"hdr_on":false,
             "sink_hdr":false,"hdr_unavailable":null,"sdr_brightness_nits":100,
             "vrr":false,"vrr_on":false,"sink_vrr":false,"vrr_unavailable":null,
             "colour_profile":null,"colour_profiles":[]}],
            "mode":"extend","pending":0,"pending_until_unix_ms":null,"focused":"eDP-1",
            "level":null,"ambient_sensor":false,"bar_reached":false,"bar_covered":false,
            "dock_reached":false,"dock_covered":false,"trusted_tools":[]}"#,
    );
    open_pane(&mut window, "displays");
    assert!(
        shows(&window, "Scale"),
        "the display's scale is offered: {:?}",
        said(&window)
    );
}

/// The content pane's scroll: how far it stands scrolled, how tall its viewport is, and how tall
/// what it holds is.
fn content_scroll(window: &Window) -> (f64, f64, f64) {
    fn collect<'a>(widget: &'a dyn Widget, out: &mut Vec<&'a dyn Widget>) {
        if widget.name() == "Scrollable" {
            out.push(widget);
        }
        for child in widget.children() {
            collect(child, out);
        }
    }
    let mut scrolls = Vec::new();
    collect(window.harness.root_widget(), &mut scrolls);
    let content = scrolls
        .into_iter()
        .max_by(|a, b| {
            a.get_rect()
                .x0
                .partial_cmp(&b.get_rect().x0)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .expect("the window has a content scroll");
    let child = *content
        .children()
        .first()
        .expect("the scroll wraps the content it holds");
    let viewport = content.get_rect();
    (
        viewport.y0 - child.get_rect().y0,
        viewport.height(),
        child.get_rect().height(),
    )
}
