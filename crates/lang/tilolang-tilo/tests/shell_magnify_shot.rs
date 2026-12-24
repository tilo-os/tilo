//! Captures of a dock magnifying under the pointer, in both themes, on the foot and on the
//! leading edge: the item under the pointer larger than its neighbours, the run giving it the
//! room.

#![cfg(target_os = "linux")]

use std::collections::HashMap;

use tilo_ui_base::num::usize_of_f64;
use ui::vello::kurbo::{Point, Rect};

use crate::shell_staged::StagedWindow;

/// The directory a capture is written to: the one the check names (`TILO_SHELL_MAGNIFY_SHOTS`),
/// or else beside the test's built binary, as the other shots are, since a source tree read from a
/// test may be read-only.
fn captures() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("TILO_SHELL_MAGNIFY_SHOTS") {
        return std::path::PathBuf::from(dir);
    }
    std::env::current_exe()
        .expect("the test's binary")
        .parent()
        .expect("its directory")
        .parent()
        .expect("the profile's directory")
        .parent()
        .expect("the build's directory")
        .join("shell-magnify-shot")
}

/// The dock's tiles among `targets`: the magnified items standing at the dock's edge, leading
/// first — along the foot for `foot`, down the leading edge otherwise.
fn tiles(targets: &HashMap<String, Rect>, foot: bool) -> Vec<Rect> {
    let mut out: Vec<Rect> = targets
        .iter()
        // Include the tile and its controls, never square buttons in a scrolled
        // app below the dock, such as the send button in a note's discussion.
        .filter(|(path, _)| path.contains("/Magnify["))
        .map(|(_, rect)| *rect)
        .filter(|rect| rect.x1 <= 1280.0 && rect.y1 <= 800.0)
        .filter(|rect| {
            (rect.width() - rect.height()).abs() < 1.5
                && rect.width() > 26.0
                && rect.width() < 160.0
        })
        .filter(|rect| {
            if foot {
                rect.y0 > 600.0
            } else {
                rect.x0 < 160.0 && rect.y0 > 120.0
            }
        })
        .collect();
    // Along the edge, then across it: two items never share a place, so the order a capture is
    // taken in is the dock's own and not the map's.
    out.sort_by(|a, b| {
        if foot {
            a.x0.total_cmp(&b.x0).then(a.y0.total_cmp(&b.y0))
        } else {
            a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0))
        }
    });
    // One rect per item: an item and its wrapper stand at the same box, and a glyph or a count
    // inside one is no item of the dock.
    out.dedup();
    let items = out.clone();
    out.retain(|rect| {
        !items.iter().any(|other| {
            other != rect
                && other.x0 <= rect.x0
                && other.y0 <= rect.y0
                && other.x1 >= rect.x1
                && other.y1 >= rect.y1
                && (other.width() > rect.width() + 0.5 || other.height() > rect.height() + 0.5)
        })
    });
    out
}

/// The tile whose middle stands nearest `at`: the one under the pointer.
fn nearest(tiles: &[Rect], at: Point) -> Option<Rect> {
    let mut best: Option<(f64, Rect)> = None;
    for rect in tiles {
        let distance = rect.center().distance(at);
        if best.is_none_or(|(near, _)| distance < near) {
            best = Some((distance, *rect));
        }
    }
    best.map(|(_, rect)| rect)
}

/// Whether the tile under the pointer is the widest, and wider than the ones away from it.
fn grew_in_place(tiles: &[Rect], at: Point) -> bool {
    let widest = tiles.iter().map(Rect::width).fold(0.0, f64::max);
    let narrowest = tiles.iter().map(Rect::width).fold(f64::INFINITY, f64::min);
    nearest(tiles, at).is_some_and(|rect| (rect.width() - widest).abs() < 0.5)
        && widest > narrowest + 4.0
}

// Hidden panels also have entries in the unordered hit target map.
fn visible_inspector(targets: &HashMap<String, Rect>) -> Rect {
    targets
        .iter()
        .find_map(|(path, rect)| {
            (path.ends_with("/FloatingPanel[0]") && rect.area() > 0.0).then_some(*rect)
        })
        .expect("visible desktop inspector")
}

/// Run frames until the window stands still, as it does a moment after the pointer stops.
fn settle(shell: &mut StagedWindow) {
    assert!(
        shell
            .harness
            .settle_for_capture(tilo_process_services::time::Duration::from_secs(10)),
        "the window comes to rest"
    );
}

/// Hover the middle tile of `shell`'s dock, with every item at rest first, and answer the tiles
/// as they stand magnified and the point the pointer came to.
fn magnify(shell: &mut StagedWindow, foot: bool) -> (Vec<Rect>, Point) {
    // Away from the dock first, so every item rests before the pointer comes to one: the light
    // capture follows one already magnified.
    shell.harness.hover_at(4.0, 4.0);
    settle(shell);
    let at_rest = tiles(&shell.harness.targets(), foot);
    assert!(
        at_rest.len() >= 3,
        "the dock's tiles are laid out, square and at the edge: {at_rest:?}"
    );
    let centre = at_rest[at_rest.len() / 2].center();
    shell.harness.hover_at(centre.x, centre.y);
    settle(shell);
    (tiles(&shell.harness.targets(), foot), centre)
}

/// `shell`'s dock at the foot, magnified under the pointer, in both themes, saved beside the
/// build.
#[test]
fn a_dock_on_the_foot_magnifies_under_the_pointer() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = false;
    let mut shell = StagedWindow::staged("the traditional desktop", (1280, 800), dark);
    // The first keystroke belongs to Q3 plan. Lentil soup is painted
    // first, behind it, and has its own editable title.
    let entry = shell.harness.focused_access_node().expect("keyboard entry");
    assert_eq!(entry.value.as_deref(), Some("Q3 plan"));
    let (grown, centre) = magnify(&mut shell, true);
    assert!(
        grew_in_place(&grown, centre),
        "the item under the pointer is the one that grew, larger than the items away from it: \
         {grown:?}"
    );
    let out = captures();
    std::fs::create_dir_all(&out).expect("the captures' directory");
    shell
        .harness
        .render_png(&out.join("dock-bottom-magnified-dark.png"));

    let mut light = tilo_ui_base::Theme::light();
    light.reduce_motion = false;
    shell
        .harness
        .relayout_themed((1280, 800), light)
        .expect("the light frame");
    let (grown, centre) = magnify(&mut shell, true);
    assert!(
        grew_in_place(&grown, centre),
        "the item under the pointer grew in the light theme too: {grown:?}"
    );
    shell
        .harness
        .render_png(&out.join("dock-bottom-magnified-light.png"));
    // The front window meets the lower edge of the work area. Beside
    // the floating dock its shadow should fade into the wallpaper, with
    // no hard horizontal cut where the desktop stops accepting input.
    let pixels = shell.harness.render_rgba();
    let lightness = |x: usize, y: usize| {
        (x..x + 40)
            .map(|col| u32::from(pixels[(y * 1280 + col) * 4]))
            .sum::<u32>()
            / 40
    };
    // Follow the bottom of the window over this strip of wallpaper.
    // A scrolled note's children can extend below its clip. Only the
    // frame casts a shadow, even when those targets share its path.
    let bottom = shell
        .harness
        .inspection()
        .root
        .nodes()
        .into_iter()
        .filter(|node| node.widget == "WindowFrame")
        .map(|node| node.rect)
        .filter(|[x, _, width, _]| *x <= 900.0 && x + width >= 940.0)
        .map(|[_, y, _, height]| usize_of_f64((y + height).ceil()))
        .max()
        .expect("a desktop window above the sample");
    let near = lightness(900, bottom + 2);
    let far = lightness(900, 782);
    assert!(
        near + 6 < far,
        "window shadow below {bottom}: {near} to {far}"
    );
    // The wallpaper changes tone across the desktop. Check for a seam
    // along the shadow's falloff, past the frame's antialiased rim.
    for y in bottom + 5..782 {
        let step = lightness(900, y).abs_diff(lightness(900, y + 1));
        assert!(step < 4, "window shadow jumps by {step} at row {y}");
    }
    // At the foot, crossing the right edge of the frame must also be smooth.
    for x in (900..1060).step_by(20) {
        let step = lightness(x, 782).abs_diff(lightness(x + 20, 782));
        assert!(step < 4, "shadow edge at column {x} jumps by {step}");
    }
    for theme in ["dark", "light"] {
        let path = out.join(format!("dock-bottom-magnified-{theme}.png"));
        assert!(
            std::fs::metadata(&path).is_ok_and(|held| held.len() > 0),
            "the {theme} capture is written: {}",
            path.display()
        );
    }
}

// The middle tile is Mail. Its target can grow even when the strip
// still clips the blue face and the unread badge to the resting width.
fn check_mail_face(pixels: &[u8], tile: Rect) {
    let x = usize_of_f64(tile.x1 - 4.0);
    let blue = pixels
        .chunks_exact(1280 * 4)
        .take(usize_of_f64(tile.y1))
        .skip(usize_of_f64(tile.y0))
        .filter_map(|row| row.chunks_exact(4).nth(x))
        .filter(|pixel| pixel[2].saturating_sub(pixel[0]) > 60)
        .count();
    assert!(
        blue >= 8,
        "Mail clipped at x={x} in {tile:?}, {blue} blue pixels"
    );
}

fn mail_held(widget: &dyn tilo_ui_base::Widget, point: Point) -> bool {
    if widget.name() == "Magnify" && widget.get_rect().contains(point) {
        return widget.has_held_press();
    }
    let mut held = false;
    widget.for_each_child(&mut |child| held = held || mail_held(child, point));
    held
}

#[test]
fn a_floating_dock_reaches_the_last_pixel_of_the_display() {
    for (scenario, foot, theme) in [
        ("the macos preset", true, tilo_ui_base::Theme::light()),
        ("the dock on the left", false, tilo_ui_base::Theme::dark()),
    ] {
        let mut shell =
            StagedWindow::staged(scenario, (1280, 800), theme.with_reduce_motion(false));
        let (grown, centre) = magnify(&mut shell, foot);
        let edge = if foot {
            Point::new(centre.x, 799.)
        } else {
            Point::new(0., centre.y)
        };
        shell.harness.hover_at(edge.x, edge.y);
        settle(&mut shell);
        let on_edge = tiles(&shell.harness.targets(), foot);
        assert!(
            grew_in_place(&on_edge, centre),
            "{scenario}: {grown:?} to {on_edge:?}"
        );
        let face = nearest(&on_edge, centre).unwrap();
        shell.harness.press_and_hold_at(edge.x, edge.y);
        assert!(
            mail_held(shell.harness.root_widget(), face.center()),
            "{scenario}: {face:?} at {edge:?}"
        );
        shell.harness.key("Escape");
    }
}

/// A dock on the leading edge magnifies the same way, standing up the edge, in both themes.
#[test]
fn a_dock_on_the_leading_edge_magnifies_under_the_pointer() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = false;
    let mut shell = StagedWindow::staged("the dock on the left", (1280, 800), dark);
    let (grown, centre) = magnify(&mut shell, false);
    assert!(
        grew_in_place(&grown, centre),
        "the item under the pointer is the one that grew, larger than the items away from it: \
         {grown:?}"
    );
    let out = captures();
    std::fs::create_dir_all(&out).expect("the captures' directory");
    check_mail_face(
        &shell.harness.render_rgba(),
        nearest(&grown, centre).unwrap(),
    );
    shell
        .harness
        .render_png(&out.join("dock-left-magnified-dark.png"));

    let mut light = tilo_ui_base::Theme::light();
    light.reduce_motion = false;
    shell
        .harness
        .relayout_themed((1280, 800), light)
        .expect("the light frame");
    let (grown, centre) = magnify(&mut shell, false);
    assert!(
        grew_in_place(&grown, centre),
        "the item under the pointer grew in the light theme too: {grown:?}"
    );
    check_mail_face(
        &shell.harness.render_rgba(),
        nearest(&grown, centre).unwrap(),
    );
    shell
        .harness
        .render_png(&out.join("dock-left-magnified-light.png"));
    // Moving onto the exposed side of the envelope keeps it enlarged.
    let mail = nearest(&grown, centre).unwrap();
    shell.harness.hover_at(mail.x1 - 4.0, mail.center().y);
    settle(&mut shell);
    assert!(grew_in_place(
        &tiles(&shell.harness.targets(), false),
        centre
    ));
    // The window behind the outer pixels must not win the press.
    shell
        .harness
        .press_and_hold_at(mail.x1 - 4.0, mail.center().y);
    settle(&mut shell);
    assert!(
        mail_held(shell.harness.root_widget(), mail.center()),
        "the exposed part presses Mail"
    );
    shell.harness.key("Escape");
    for theme in ["dark", "light"] {
        let path = out.join(format!("dock-left-magnified-{theme}.png"));
        assert!(
            std::fs::metadata(&path).is_ok_and(|held| held.len() > 0),
            "the {theme} capture is written: {}",
            path.display()
        );
    }
}

/// The dock keeps the room it rests in: as an item magnifies, the windows over the band stay
/// exactly where they were.
#[test]
fn the_windows_do_not_move_when_the_dock_magnifies() {
    let mut dark = tilo_ui_base::Theme::dark();
    dark.reduce_motion = false;
    let mut shell = StagedWindow::staged("the traditional desktop", (1280, 800), dark);
    shell.harness.hover_at(4.0, 4.0);
    settle(&mut shell);
    let before = shell.harness.targets();
    let rest = tiles(&before, true);
    assert!(rest.len() >= 3, "the dock's tiles are laid out: {rest:?}");
    let centre = rest[rest.len() / 2].center();
    let windows: Vec<(&String, Rect)> = before
        .iter()
        .filter(|(name, _)| name.contains("WindowFrame"))
        .map(|(name, rect)| (name, *rect))
        .collect();
    assert!(
        !windows.is_empty(),
        "the staged desktop's windows are addressable: {:?}",
        before.keys().collect::<Vec<_>>()
    );
    shell.harness.hover_at(centre.x, centre.y);
    settle(&mut shell);
    let after = shell.harness.targets();
    let grown = tiles(&after, true);
    assert!(
        grew_in_place(&grown, centre),
        "the dock magnified: {grown:?}"
    );
    for (name, rect) in windows {
        let now = after.get(name).copied().unwrap_or(Rect::ZERO);
        assert!(
            (now.x0 - rect.x0).abs() < 0.5
                && (now.y0 - rect.y0).abs() < 0.5
                && (now.x1 - rect.x1).abs() < 0.5
                && (now.y1 - rect.y1).abs() < 0.5,
            "{name} stayed where it was: {now:?} against {rect:?}"
        );
    }
}

/// The dock's items stand on the edge it rests on. As one magnifies, the others keep that floor:
/// the run grows away from it, so no tile lifts off the body's edge and no badge crosses it.
#[test]
fn the_docks_items_keep_its_floor_while_one_magnifies() {
    for (scenario, foot) in [
        ("the traditional desktop", true),
        ("the dock on the left", false),
    ] {
        let mut theme = tilo_ui_base::Theme::dark();
        theme.reduce_motion = false;
        let mut shell = StagedWindow::staged(scenario, (1280, 800), theme);
        shell.harness.hover_at(4.0, 4.0);
        settle(&mut shell);
        let at_rest = tiles(&shell.harness.targets(), foot);
        assert!(
            at_rest.len() >= 3,
            "{scenario}: the dock's tiles are laid out: {at_rest:?}"
        );
        // The edge they stand on: their feet along the bottom, their leading side up an edge.
        let floor = if foot {
            let floor = at_rest[0].y1;
            for rect in &at_rest {
                assert!(
                    (rect.y1 - floor).abs() < 0.5,
                    "{scenario}: the tiles rest on one floor: {at_rest:?}"
                );
            }
            floor
        } else {
            let floor = at_rest[0].x0;
            for rect in &at_rest {
                assert!(
                    (rect.x0 - floor).abs() < 0.5,
                    "{scenario}: the tiles rest on one floor: {at_rest:?}"
                );
            }
            floor
        };
        let centre = at_rest[at_rest.len() / 2].center();
        shell.harness.hover_at(centre.x, centre.y);
        settle(&mut shell);
        let grown = tiles(&shell.harness.targets(), foot);
        assert!(
            grew_in_place(&grown, centre),
            "{scenario}: the dock magnified: {grown:?}"
        );
        // A tile's own height rounds to the pixel, so the edge itself may land within a pixel of
        // the floor; what it may not do is leave it, as a centred run lifts every other tile.
        for rect in &grown {
            let off = if foot {
                rect.y1 - floor
            } else {
                rect.x0 - floor
            };
            assert!(
                off.abs() <= 1.5,
                "{scenario}: {rect:?} keeps the floor at {floor}: {grown:?}"
            );
        }
        // Switching away via the keyboard leaves the last pointer position over the dock.
        shell
            .harness
            .send(&ui::winit::event::WindowEvent::Focused(false));
        settle(&mut shell);
        assert_eq!(tiles(&shell.harness.targets(), foot), at_rest, "{scenario}");
        shell
            .harness
            .send(&ui::winit::event::WindowEvent::Focused(true));
        shell.harness.hover_at(centre.x + 1.0, centre.y);
        settle(&mut shell);
        assert!(grew_in_place(
            &tiles(&shell.harness.targets(), foot),
            centre
        ));
    }
}

// The macOS preset's dock rests just above the bottom of the display.
fn dock(shell: &StagedWindow) -> Vec<Rect> {
    tiles(&shell.harness.targets(), true)
        .into_iter()
        .filter(|r| r.y1 > 760.0)
        .collect()
}

fn check_grip_press(
    shell: &mut StagedWindow,
    icons: &[Rect],
    (x, y): (f64, f64),
    idle: &[u8],
    resting: &[u8],
) {
    shell.harness.press_and_hold_at(x, y);
    shell.exchange();
    let pressed = shell.harness.render_rgba();
    let diff = resting.iter().zip(&pressed).filter(|(a, b)| a != b).count();
    assert!(
        diff > 60,
        "grips should light on press, {diff} changed channels"
    );
    // Holding without movement leaves the tiles still and shows the
    // fitted percentage above the shelf, clear of the resize rails.
    settle(shell);
    let held = shell.harness.render_rgba();
    let region = |left: f64, top: f64, width: usize, height: usize, before: &[u8]| {
        let start = usize_of_f64(left).checked_mul(4).unwrap();
        let bytes = width.checked_mul(4).unwrap();
        before
            .chunks_exact(1280 * 4)
            .zip(held.chunks_exact(1280 * 4))
            .skip(usize_of_f64(top))
            .take(height)
            .flat_map(|(a, b)| a[start..][..bytes].iter().zip(&b[start..][..bytes]))
            .map(|(a, b)| a.abs_diff(*b))
            .collect::<Vec<_>>()
    };
    let caption = region(x - 32., icons[0].y0 - 76., 64, 62, idle);
    let changed = caption.iter().filter(|d| **d > 36).count();
    assert!(changed > 90, "no size caption above the grip: {changed}");
    let opposite = region(1280. - x - 4., y - 12., 8, 24, resting);
    assert!(opposite.iter().all(|d| *d == 0), "the other grip lit up");
    assert_eq!(dock(shell), icons);
}

#[test]
fn the_calendar_turns_the_page_without_moving_its_dock_target() {
    check_time_tiles("a full dock", false);
}

#[test]
fn shortcut_previews_follow_midnight_without_moving_their_targets() {
    check_time_tiles("previewing live dock tiles", true);
}

fn check_time_tiles(scenario: &str, picker: bool) {
    let mut shell = StagedWindow::staged(scenario, (1280, 800), tilo_ui_base::Theme::light());
    let host = shell.instance.host().expect("desktop");
    let at =
        tilolang_runtime::ResourceRef::parse_id("session:time", "so.tilo.device#Time").unwrap();
    let (mut clock, _) = host.runtime().reading(&at).unwrap();
    let mut capture = |name: &str, month: i64, day: i64, minute: i64| {
        clock["minute_of_day"] = minute.into();
        clock["month"] = month.into();
        clock["day"] = day.into();
        crate::fixtures::set_reading(&host, "session:time", &clock);
        shell.exchange();
        settle(&mut shell);
        let tile = shell
            .accessible()
            .into_iter()
            .filter(|node| node.name.as_deref() == Some(name))
            .filter_map(|node| node.bounds)
            .find(|r| {
                if picker {
                    r.y1 < 700. && r.y1 - r.y0 > 48.
                } else {
                    r.y0 > 700.
                }
            })
            .expect("time tile");
        let x = usize_of_f64(tile.x0).checked_mul(4).unwrap();
        let end = usize_of_f64(tile.x1).checked_mul(4).unwrap();
        let pixels = shell
            .harness
            .render_rgba()
            .chunks_exact(1280 * 4)
            .skip(usize_of_f64(tile.y0))
            .take(usize_of_f64(tile.y1 - tile.y0))
            .flat_map(|row| row[x..end].iter().copied())
            .collect::<Vec<_>>();
        (tile, pixels)
    };
    let last = capture("Calendar", 1, 31, 1439);
    let first = capture("Calendar", 2, 1, 0);
    assert_eq!(last.0, first.0);
    assert_ne!(last.1, first.1);
    assert_eq!(first, capture("Calendar", 3, 1, 10));
    let before = capture("Clocks", 3, 1, 1439);
    let midnight = capture("Clocks", 3, 2, 0);
    assert_eq!(before.0, midnight.0);
    assert_ne!(before.1, midnight.1);
    assert_eq!(midnight, capture("Clocks", 3, 2, 720));
}

#[test]
fn a_scrolled_dock_keeps_both_resize_handles_reachable() {
    let mut shell = StagedWindow::staged(
        "a full dock",
        (768, 800),
        tilo_ui_base::Theme::dark().with_reduce_motion(false),
    );
    let handles = |shell: &StagedWindow| {
        let mut ends: Vec<_> = shell
            .harness
            .targets()
            .into_iter()
            .filter_map(|(path, r)| {
                (path
                    .rsplit('/')
                    .next()
                    .is_some_and(|name| name.starts_with("Drawing["))
                    && r.y0 > 700.
                    && r.height() > r.width()
                    && r.x0 >= 0.
                    && r.x1 <= 768.)
                    .then_some(r.center())
            })
            .collect();
        ends.sort_by(|a, b| a.x.total_cmp(&b.x));
        ends.dedup();
        ends
    };
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    let ends = handles(&shell);
    assert_eq!(ends.len(), 2, "{ends:?}");
    let initial = dock(&shell);
    let middle = nearest(&initial, Point::new(384., 756.)).unwrap().center();
    shell.harness.hover_at(middle.x, middle.y);
    shell.harness.scroll(0., -5.);
    shell.exchange();
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    let moved = dock(&shell);
    assert!(
        moved[0].x0 < initial[0].x0 - initial[0].width(),
        "{moved:?}"
    );
    assert_eq!(handles(&shell), ends);
    for point in ends {
        shell.harness.press_and_hold_at(point.x, point.y);
        shell.exchange();
        shell.harness.hover_at(point.x, point.y - 16.);
        shell.exchange();
        settle(&mut shell);
        assert!(dock(&shell)[0].width() > moved[0].width() + 4.);
        shell.harness.key("Escape");
        shell.exchange();
        shell.harness.release_here();
        shell.exchange();
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        assert!((dock(&shell)[0].width() - moved[0].width()).abs() < 1.);
    }
}

/// A dock containing only pinned items has no second group to balance a divider.
#[test]
fn pinned_icons_stay_centred_when_resized_from_either_end() {
    let mut shell = StagedWindow::staged(
        "the default shell",
        (1280, 800),
        tilo_ui_base::Theme::light(),
    );
    let centred_width = |shell: &StagedWindow| {
        let icons = dock(shell);
        assert_eq!(icons.len(), 5, "{icons:?}");
        let left = icons.first().unwrap().x0;
        let right = icons.last().unwrap().x1;
        assert!((f64::midpoint(left, right) - 640.).abs() <= 1., "{icons:?}");
        right - left
    };
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    let before = centred_width(&shell);
    for cancel in [true, false] {
        if !cancel {
            shell
                .harness
                .relayout_themed((1280, 800), tilo_ui_base::Theme::dark())
                .expect("dark shelf");
            settle(&mut shell);
        }
        // Press the visible rim just outside the artwork. A control that
        // only accepts drags over the neighbouring icon would steal reorders.
        let icons = dock(&shell);
        let x = if cancel {
            icons.last().unwrap().x1 + 6.
        } else {
            icons.first().unwrap().x0 - 6.
        };
        let y = icons.first().unwrap().center().y;
        settle(&mut shell);
        let idle = shell.harness.render_rgba();
        shell.harness.hover_at(x, y);
        shell.exchange();
        settle(&mut shell);
        let resting = shell.harness.render_rgba();
        let rails = (usize_of_f64(y) - 12..usize_of_f64(y) + 12)
            .filter(|row| {
                let start = (row * 1280 + usize_of_f64(x) - 4) * 4;
                idle[start..start + 32] != resting[start..start + 32]
            })
            .count();
        assert!(rails >= 12, "only {rails} rows of grip feedback at {x},{y}");
        assert_eq!(dock(&shell), icons, "aiming at the grip moved the apps");
        if cancel {
            let out = captures();
            std::fs::create_dir_all(&out).expect("the captures' directory");
            shell.harness.render_png(&out.join("dock-resize-hover.png"));
        }
        check_grip_press(&mut shell, &icons, (x, y), &idle, &resting);
        let column = usize_of_f64(x);
        let out = captures();
        shell.harness.render_png(&out.join(if cancel {
            "dock-resize-held.png"
        } else {
            "dock-resize-leading.png"
        }));
        for delta in [4., 8., 12., 16.] {
            shell.harness.hover_at(x, y - delta);
            shell.exchange();
        }
        assert!(
            centred_width(&shell) > before + 10.,
            "no preview at {x},{y}"
        );
        settle(&mut shell);
        if !cancel {
            shell.harness.render_png(&out.join("dock-resize-grown.png"));
        }
        if cancel {
            shell.harness.key("Escape");
            shell.exchange();
        }
        shell.harness.release_here();
        shell.exchange();
        shell.harness.hover_at(4., 4.);
        shell.exchange();
        if cancel {
            assert!((centred_width(&shell) - before).abs() < f64::EPSILON);
            settle(&mut shell);
            let restored = shell.harness.render_rgba();
            for row in usize_of_f64(y) - 12..usize_of_f64(y) + 12 {
                let at = (row * 1280 + column - 4) * 4;
                assert_eq!(
                    idle[at..at + 32],
                    restored[at..at + 32],
                    "cancel left the grip highlighted"
                );
            }
        } else {
            assert!(
                centred_width(&shell) > before + 10.,
                "{x},{y}, {before}, {:?}",
                dock(&shell)
            );
        }
    }
}

/// A tile pushed aside by a growing neighbour keeps its original hover
/// centre. Sweeping back across the dock must give the same lens shape.
#[test]
fn the_same_pointer_position_gives_the_same_dock_from_either_direction() {
    let mut shell = StagedWindow::staged(
        "the macos preset",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    shell.harness.hover_at(4.0, 4.0);
    settle(&mut shell);
    let resting = dock(&shell);
    assert!(resting.len() >= 5, "{resting:?}");
    let centre = resting[resting.len() / 2].center();
    let mut approach = |from: Point| {
        shell.harness.hover_at(from.x, from.y);
        settle(&mut shell);
        shell.harness.hover_at(centre.x, centre.y);
        settle(&mut shell);
        dock(&shell)
    };
    let left = approach(resting[0].center());
    let right = approach(resting.last().unwrap().center());
    assert!(grew_in_place(&left, centre), "{left:?}");
    assert_eq!(left.len(), right.len());
    for (a, b) in left.iter().zip(right.iter()) {
        assert!(
            (a.width() - b.width()).abs() < 1.5 && a.center().distance(b.center()) < 1.5,
            "the hover depends on where the pointer came from: {left:?} vs {right:?}"
        );
    }
    shell.harness.hover_at(4.0, 4.0);
    settle(&mut shell);
    assert_eq!(dock(&shell), resting);
}

/// A window resize moves the dock without a cursor event. The lens should
/// arrive where a fresh hover on the new desktop would put it.
#[test]
fn resizing_the_desktop_moves_the_dock_under_a_still_pointer() {
    let mut shell = StagedWindow::staged(
        "the macos preset",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    shell.harness.hover_at(4.0, 4.0);
    settle(&mut shell);
    let resting = dock(&shell);
    let pointer = resting[2].center();
    shell.harness.hover_at(pointer.x, pointer.y);
    settle(&mut shell);
    assert!(grew_in_place(&dock(&shell), pointer));
    shell.harness.resize((1080, 800)).unwrap();
    settle(&mut shell);
    let moved = dock(&shell);
    shell.harness.hover_at(4.0, 4.0);
    settle(&mut shell);
    let resized = dock(&shell);
    assert!(resized[2].center().distance(pointer) > resting[2].width());
    shell.harness.hover_at(pointer.x, pointer.y);
    settle(&mut shell);
    let fresh = dock(&shell);
    assert!(grew_in_place(&fresh, pointer), "{fresh:?}");
    assert_eq!(moved.len(), fresh.len());
    for (a, b) in moved.iter().zip(&fresh) {
        assert!(
            (a.width() - b.width()).abs() < 1.5 && a.center().distance(b.center()) < 1.5,
            "resize retained old hover targets: {moved:?} vs {fresh:?}"
        );
    }
    shell.harness.resize((1080, 720)).unwrap();
    settle(&mut shell);
    let mut off = tiles(&shell.harness.targets(), true);
    off.retain(|rect| rect.y1 > 680.0);
    assert_eq!(off.len(), resized.len(), "{off:?}");
    for (tile, original) in off.iter().zip(&resized) {
        assert!((tile.width() - original.width()).abs() < 1.5, "{off:?}");
    }
}

// Check the actual controls. A run can fit the lane while squeezing
// the wrappers narrower than the buttons painted inside them.
fn check_dock_spacing(shell: &StagedWindow, count: usize) {
    let dock: Vec<_> = tiles(&shell.harness.targets(), true)
        .into_iter()
        .filter(|rect| rect.center().y > 715.)
        .collect();
    assert!(dock.len() >= count, "missing a dock item: {dock:?}");
    assert!(
        dock.windows(2).all(|pair| pair[0].x1 <= pair[1].x0 + 0.5),
        "dock hit targets overlap: {dock:?}"
    );
}

fn hover_front_minimize(shell: &mut StagedWindow) -> (f64, f64) {
    // The left corner of Tasks is underneath Notes. Use the exposed light
    // on the front window and check the glyph appears within its resting disc.
    let light = shell
        .accessible()
        .into_iter()
        .filter(|node| node.name.as_deref() == Some("Minimize"))
        .filter_map(|node| node.bounds)
        .min_by(|a, b| a.x0.total_cmp(&b.x0))
        .unwrap();
    let x = f64::midpoint(light.x0, light.x1);
    let y = f64::midpoint(light.y0, light.y1);
    assert!(x < 200.0, "the light leads the Notes toolbar: {light:?}");
    let centre = usize_of_f64(x);
    let scanline = |frame: &[u8]| {
        frame
            .chunks_exact(1280 * 4)
            .nth(usize_of_f64(y))
            .expect("the light is on screen")
            .as_chunks::<4>()
            .0
            .to_vec()
    };
    let resting = scanline(&shell.harness.render_rgba());
    shell.harness.hover_at(x, y);
    settle(shell);
    let hovered = scanline(&shell.harness.render_rgba());
    assert_ne!(resting[centre], hovered[centre], "hover reveals the minus");
    // Sample the red disc to the left. The pointer never entered it.
    let changed = resting[..centre]
        .iter()
        .zip(&hovered[..centre])
        .filter(|(face, ink)| {
            face[0].saturating_sub(face[1]) > 100 && face[0].saturating_sub(ink[0]) > 60
        })
        .count();
    assert!(changed >= 2, "hovering minimize also reveals close");
    (x, y)
}

#[test]
fn a_minimized_window_returns_from_its_own_dock_item() {
    for (name, theme) in [
        ("light", tilo_ui_base::Theme::light()),
        ("dark", tilo_ui_base::Theme::dark()),
    ] {
        minimize_and_restore(name, theme);
    }
}

fn check_restore_grips(shell: &mut StagedWindow) {
    let icons = dock(shell);
    let pin_gap = icons[1].x0 - icons[0].x1;
    let running_gap = icons[5].x0 - icons[4].x1;
    let restore_gap = icons[6].x0 - icons[5].x1;
    assert!(
        running_gap >= pin_gap + 16. && (restore_gap - running_gap).abs() < 1.,
        "{icons:?}"
    );
    for [left, right] in icons[4..7].array_windows() {
        let x = f64::midpoint(left.x1, right.x0);
        let y = left.center().y;
        shell.harness.press_and_hold_at(x, y);
        shell.exchange();
        for delta in [4., 8., 12., 16.] {
            shell.harness.hover_at(x, y - delta);
            shell.exchange();
        }
        assert!(
            dock(shell)[0].width() > icons[0].width() + 2.,
            "divider at {x}"
        );
        shell.harness.key("Escape");
        shell.exchange();
        shell.harness.release_here();
        shell.exchange();
        shell.harness.hover_at(4., 4.);
        settle(shell);
        assert_eq!(dock(shell), icons);
    }
}

// A portrait window and a transparent one both expose the shell behind
// the live picture. No part of the fallback lines should show through.
fn check_preview_backing(
    shell: &mut StagedWindow,
    well: Rect,
    previews: &tilo_ui_window_widgets::Previews,
    host: tilo_ui_window_widgets::window_preview::Installed,
    name: &str,
) -> tilo_ui_window_widgets::window_preview::Installed {
    use tilo_ui_window_widgets::{Previews, window_preview::install};
    let has_artwork = |shell: &StagedWindow| {
        let pixels = shell.harness.render_rgba();
        let inside = well.inset(-3.);
        let rows = usize_of_f64(inside.y0.ceil())..usize_of_f64(inside.y1);
        let columns = usize_of_f64(inside.x0.ceil())..usize_of_f64(inside.x1);
        let mut samples = pixels
            .chunks_exact(1280 * 4)
            .enumerate()
            .filter(|(y, _)| rows.contains(y))
            .flat_map(|(_, row)| &row.as_chunks::<4>().0[columns.clone()]);
        let first = samples.next().expect("inside the magnified well");
        samples.any(|pixel| pixel.iter().zip(first).any(|(a, b)| a.abs_diff(*b) > 12))
    };
    assert!(!has_artwork(shell), "placeholder under the live window");
    drop(host);
    let other = Previews::new();
    let temporary = install(other.clone());
    shell.harness.relayout();
    assert_eq!(other.picture("p-0"), Some(well));
    assert!(
        previews.picture("p-0").is_none(),
        "stale picture on the first host"
    );
    drop(temporary);
    shell.harness.relayout();
    assert!(other.picture("p-0").is_none());
    assert!(
        has_artwork(shell),
        "no fallback after the host disconnected"
    );
    shell
        .harness
        .render_png(&captures().join(format!("dock-fallback-{name}.png")));
    let host = install(previews.clone());
    shell.harness.relayout();
    assert_eq!(previews.picture("p-0"), Some(well));
    assert!(!has_artwork(shell), "fallback remained after reconnection");
    host
}

fn minimize_and_restore(name: &str, mut theme: tilo_ui_base::Theme) {
    let previews = tilo_ui_window_widgets::Previews::new();
    let preview_host = tilo_ui_window_widgets::window_preview::install(previews.clone());
    theme.reduce_motion = false;
    let mut shell = StagedWindow::staged("the macos preset", (1280, 800), theme);
    settle(&mut shell);
    check_dock_spacing(&shell, 6);
    let windows = |shell: &StagedWindow| {
        shell
            .accessible()
            .into_iter()
            .filter(|node| node.name.as_deref() == Some("Minimize") && node.bounds.is_some())
            .count()
    };
    let before = windows(&shell);
    assert!(before >= 2, "both windows have a minimize control");
    let (x, y) = hover_front_minimize(&mut shell);
    shell.harness.click_at(x, y);
    shell.exchange();
    shell.exchange();
    assert_eq!(
        windows(&shell).checked_add(1),
        Some(before),
        "the departed frame left the desktop"
    );
    let item = shell
        .accessible()
        .into_iter()
        .find_map(|node| {
            let name = node.name?;
            let rect = node.bounds?;
            (name.starts_with("Restore ") && rect.y0 > 650.).then_some(name)
        })
        .expect("the minimized place has a restore button on the dock");
    let out = captures();
    std::fs::create_dir_all(&out).expect("the captures' directory");
    check_dock_spacing(&shell, 7);
    let well = previews
        .picture("p-0")
        .expect("the dock asks for the Notes picture");
    assert!(previews.follows_tile("p-0"));
    let target = shell
        .accessible()
        .into_iter()
        .find_map(|node| {
            (node.name.as_ref() == Some(&item))
                .then_some(node.bounds)
                .flatten()
        })
        .unwrap();
    let target = Rect::new(target.x0, target.y0, target.x1, target.y1);
    assert_eq!(target.intersect(well), well);
    shell
        .harness
        .render_png(&out.join(format!("dock-minimized-{name}.png")));
    shell.harness.hover_at(target.center().x, target.center().y);
    settle(&mut shell);
    check_dock_spacing(&shell, 7);
    let grown = previews.picture("p-0").expect("a magnified picture");
    assert!(grown.width() > well.width(), "{well:?} -> {grown:?}");
    shell
        .harness
        .render_png(&out.join(format!("dock-minimized-hover-{name}.png")));
    let _host = check_preview_backing(&mut shell, grown, &previews, preview_host, name);
    // The switcher's larger preview can temporarily take over this
    // same window without losing the current position of the dock.
    let switcher = Rect::new(250., 300., 570., 500.);
    previews.place("p-0", switcher);
    assert!(!previews.follows_tile("p-0"));
    assert_eq!(previews.pictures()["p-0"], switcher);
    previews.remove("p-0");
    assert_eq!(previews.picture("p-0"), Some(grown));
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    check_restore_grips(&mut shell);
    shell.press(&item);
    assert!(
        previews.picture("p-0").is_none(),
        "restoring removes the miniature"
    );
    assert_eq!(windows(&shell), before);
    assert!(
        !shell
            .accessible()
            .iter()
            .any(|node| node.name.as_ref() == Some(&item))
    );
}

#[test]
fn consecutive_minimize_clicks_reach_the_revealed_window() {
    use tilo_ui_base::interaction::InteractionEnvironment;
    for env in [
        InteractionEnvironment::POINTER,
        InteractionEnvironment::TOUCH,
    ] {
        let mut shell = StagedWindow::staged(
            "the macos preset",
            (390, 844),
            tilo_ui_base::Theme::light().with_reduce_motion(false),
        );
        shell.harness.set_interaction_environment(env);
        shell.harness.relayout();
        settle(&mut shell);
        let controls = |shell: &StagedWindow| {
            shell
                .accessible()
                .into_iter()
                .filter_map(|node| {
                    let name = node.name?;
                    (name == "Minimize" || name.starts_with("Restore "))
                        .then_some((name, node.bounds?))
                })
                .collect::<Vec<_>>()
        };
        let before = controls(&shell);
        shell.press("Minimize");
        shell.exchange();
        let during = controls(&shell);
        assert!(
            during.iter().any(|(name, _)| name.starts_with("Restore ")),
            "{env:?} {before:?} -> {during:?}"
        );
        shell.press("Minimize");
        shell.exchange();
        let after = controls(&shell);
        settle(&mut shell);
        let done = controls(&shell);
        assert_eq!(
            done.iter()
                .filter(|(name, _)| name.starts_with("Restore "))
                .count(),
            2,
            "{env:?} {before:?} -> {during:?} -> {after:?} -> {done:?}"
        );
    }
}

#[test]
fn compact_dock_keeps_pins_beside_previews_without_duplicate_running_apps() {
    let mut shell =
        StagedWindow::staged("the macos preset", (390, 844), tilo_ui_base::Theme::light());
    shell
        .harness
        .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    shell.harness.relayout();
    settle(&mut shell);
    let on_dock = |shell: &StagedWindow, name: &str| {
        shell.accessible().into_iter().any(|node| {
            node.name.as_deref() == Some(name)
                && node
                    .bounds
                    .is_some_and(|r| r.y0 > 740. && r.x0 >= 0. && r.x1 <= 390.)
        })
    };
    assert!(on_dock(&shell, "Tasks"));
    for _ in 0..2 {
        shell.tap("Minimize");
        settle(&mut shell);
    }
    for name in ["Restore Tasks", "Launcher", "Notes", "Files"] {
        assert!(
            on_dock(&shell, name),
            "{name} is fully visible: {:?}",
            shell
                .accessible()
                .into_iter()
                .filter_map(|node| Some((node.name?, node.bounds?)))
                .collect::<Vec<_>>()
        );
    }
    assert!(!shell.accessible().into_iter().any(|node| {
        node.name.as_deref() == Some("Tasks") && node.bounds.is_some_and(|r| r.y0 > 740.)
    }));
    shell.tap("Restore Tasks");
    settle(&mut shell);
    assert!(on_dock(&shell, "Tasks"));
    assert!(!on_dock(&shell, "Restore Tasks"));
}

#[test]
fn a_compact_desktop_can_minimize_its_last_window_and_restore_either_place() {
    let mut shell = StagedWindow::staged(
        "the windows preset",
        (320, 568),
        tilo_ui_base::Theme::dark().with_reduce_motion(false),
    );
    settle(&mut shell);
    let visible = |shell: &StagedWindow, name: &str| {
        shell
            .accessible()
            .into_iter()
            .any(|node| node.name.as_deref() == Some(name) && node.bounds.is_some())
    };
    assert!(visible(&shell, "Minimize"));
    assert!(!visible(&shell, "Maximize"));
    shell.press("Minimize");
    shell.exchange();
    assert!(visible(&shell, "Minimize"), "Tasks came forward");
    shell.press("Minimize");
    shell.exchange();
    assert!(!visible(&shell, "Minimize"));
    let restores: Vec<_> = shell
        .accessible()
        .into_iter()
        .filter_map(|node| {
            let name = node.name?;
            let r = node.bounds?;
            (name.starts_with("Restore ")
                && r.x0 >= 0.
                && r.x1 <= 320.
                && r.y0 > 480.
                && r.y1 <= 568.)
                .then_some(name)
        })
        .collect();
    assert_eq!(
        restores.len(),
        2,
        "both restore buttons fit the visible dock"
    );
    let note = restores.iter().find(|name| name.contains("Notes")).unwrap();
    shell.press(note);
    assert!(visible(&shell, "Minimize"));
    assert!(!visible(&shell, note));
    assert!(visible(&shell, "Restore Tasks"));
    shell.press("Restore Tasks");
    assert!(!visible(&shell, "Restore Tasks"));
}

#[test]
fn pressing_a_magnified_tile_keeps_its_neighbours_and_destination_still() {
    use tilo_process_services::time::{Duration, Instant, testing::with_monotonic_time};
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = false;
    let mut shell = StagedWindow::staged("the macos preset", (1280, 800), theme);
    shell.harness.hover_at(4.0, 4.0);
    settle(&mut shell);
    let resting = dock(&shell);
    let centre = resting[resting.len() / 2].center();
    shell.harness.hover_at(centre.x, centre.y);
    settle(&mut shell);
    let grown = dock(&shell);
    assert!(grew_in_place(&grown, centre), "{grown:?}");
    let hovered = shell.harness.render_rgba();
    shell.harness.press_and_hold_at(centre.x, centre.y);
    settle(&mut shell);
    assert_eq!(dock(&shell), grown);
    let pressed = shell.harness.render_rgba();
    let tile = nearest(&grown, centre).expect("the pressed item");
    // Measure the coloured silhouette across the centre of the artwork.
    // Darkening just the pressed button must not satisfy this check.
    let width = |pixels: &[u8]| {
        let y = usize_of_f64(tile.center().y);
        let row = (y * 1280 + usize_of_f64(tile.x0)) * 4..(y * 1280 + usize_of_f64(tile.x1)) * 4;
        let mut colour = pixels[row]
            .chunks_exact(4)
            .enumerate()
            .filter_map(|(x, p)| {
                let [r, g, b] = [p[0], p[1], p[2]];
                (r.max(g).max(b) - r.min(g).min(b) > 40).then_some(x)
            });
        let start = colour.next().unwrap_or_else(|| {
            panic!(
                "missing icon at {tile:?} in {grown:?}, middle {:?}",
                &pixels[(y * 1280 + usize_of_f64(tile.center().x)) * 4..][..4]
            )
        });
        colour.next_back().expect("the far edge of the icon") - start
    };
    let before = width(&hovered);
    let during = width(&pressed);
    assert!(
        during < before,
        "tile at {centre:?} should compress from {before}px, got {during}px, held {}, targets {grown:?}",
        shell.harness.root_widget().has_held_press()
    );
    shell.harness.key("Escape");
    shell.harness.release_here();
    settle(&mut shell);
    assert_eq!(shell.holds_keyboard().as_deref(), Some("Chat"));
    assert_eq!(dock(&shell), grown);
    assert_eq!(width(&shell.harness.render_rgba()), before);

    // Cancel between paints, as when the compositor misses a frame. The
    // icon should never shrink to show pressure that was already released.
    let start = Instant::now();
    with_monotonic_time(start, || {
        shell.harness.press_and_hold_at(centre.x, centre.y);
        assert!(shell.harness.root_widget().has_held_press());
    });
    for ms in [32, 48, 80, 300] {
        with_monotonic_time(start + Duration::from_millis(ms), || {
            if ms == 32 {
                shell
                    .harness
                    .dispatch_to_root(&tilo_ui_base::synthetic_input::named_key(
                        ui::winit::keyboard::NamedKey::Escape,
                    ));
                shell
                    .harness
                    .dispatch_to_root(&tilo_ui_base::synthetic_input::mouse_release());
            }
            shell.harness.poll_frame().unwrap();
            assert_eq!(dock(&shell), grown);
            assert_eq!(width(&shell.harness.render_rgba()), before, "{ms} ms");
        });
    }
    assert_eq!(shell.holds_keyboard().as_deref(), Some("Chat"));
}

/// Fixed-size docks respond in paint. Check the top of the coloured Files
/// icon independently of the hit box so a change of tint alone cannot pass.
#[test]
fn a_second_click_at_the_same_taskbar_point_restores_the_window() {
    let previews = tilo_ui_window_widgets::Previews::new();
    let _host = tilo_ui_window_widgets::window_preview::install(previews.clone());
    let mut shell = StagedWindow::staged(
        "the windows preset",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    settle(&mut shell);
    let positions = dock(&shell);
    let notes = shell
        .accessible()
        .into_iter()
        .find_map(|node| {
            let r = node.bounds?;
            (node.name.as_deref() == Some("Notes") && r.y0 > 720.).then_some(r.to_rect())
        })
        .unwrap();
    let p = notes.center();
    for minimized in [true, false] {
        shell.harness.click_at(p.x, p.y);
        shell.exchange();
        shell.exchange();
        settle(&mut shell);
        assert_eq!(positions, dock(&shell), "shortcuts stay under the pointer");
        let picture = previews.picture("p-0");
        assert_eq!(picture.is_some(), minimized);
        if let Some(well) = picture {
            assert!(notes.contains(well.center()), "{well:?} outside {notes:?}");
        }
        let visible = shell
            .accessible()
            .into_iter()
            .filter(|node| node.name.as_deref() == Some("Minimize") && node.bounds.is_some())
            .count();
        assert_eq!(visible, if minimized { 1 } else { 2 });
    }
}

#[test]
fn hovering_a_fixed_taskbar_lifts_only_the_artwork() {
    use tilo_ui_base::Theme;
    for (name, theme, reduced) in [
        ("light", Theme::light(), false),
        ("dark", Theme::dark(), false),
        ("reduced", Theme::light(), true),
    ] {
        let mut shell = StagedWindow::staged(
            "the windows preset",
            (1280, 800),
            theme.with_reduce_motion(reduced),
        );
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        let targets = dock(&shell);
        let left = targets.first().expect("launcher").x0;
        let right = targets.last().expect("last running app").x1;
        assert!(
            (left - (1280.0 - right)).abs() <= 2.0,
            "the tray must not shift the centred shortcuts: {targets:?}"
        );
        let files = shell
            .accessible()
            .into_iter()
            .find_map(|node| {
                let rect = node.bounds?;
                (node.name.as_deref() == Some("Files") && rect.y0 > 700.).then_some(rect)
            })
            .expect("the Files shortcut");
        let middle = usize_of_f64(f64::midpoint(files.x0, files.x1));
        // Track the opaque folder flap inside the tile. Its antialiased outer
        // edge blends with the hover plate even when motion is disabled.
        let top = |pixels: &[u8]| {
            let inset = (files.y1 - files.y0) * 0.25;
            (usize_of_f64(files.y0 + inset)..usize_of_f64(files.y1 - inset))
                .find(|y| {
                    let i = (y * 1280 + middle) * 4;
                    pixels[i..i + 3].iter().all(|channel| *channel > 220)
                })
                .expect("the white folder flap")
        };
        let before = top(&shell.harness.render_rgba());
        shell.harness.hover_at(
            f64::midpoint(files.x0, files.x1),
            f64::midpoint(files.y0, files.y1),
        );
        settle(&mut shell);
        assert_eq!(dock(&shell), targets, "{name}");
        let after = top(&shell.harness.render_rgba());
        if reduced {
            assert_eq!(after, before);
        } else {
            assert!(after < before, "{name}: {before} to {after}");
            let out = captures();
            std::fs::create_dir_all(&out).expect("the captures' directory");
            shell
                .harness
                .render_png(&out.join(format!("taskbar-hover-{name}.png")));
        }
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        assert_eq!(top(&shell.harness.render_rgba()), before, "{name}");
    }
}

// Files begins at the cut edge, then moves into the middle when
// Tasks comes forward. Compare the same strip of blue artwork.
fn files_ink(shell: &StagedWindow, start: Rect) -> u32 {
    let files = shell
        .accessible()
        .into_iter()
        .find_map(|node| {
            let r = node.bounds?.to_rect();
            (node.name.as_deref() == Some("Files") && r.y0 > 480.).then_some(r)
        })
        .expect("Files on the taskbar");
    assert!(
        (files.center().y - start.center().y).abs() <= 0.5,
        "launcher and scrolling apps must share a baseline: {start:?} {files:?}"
    );
    let pixels = shell.harness.render_rgba();
    let x = usize_of_f64(files.x1 - 11.);
    pixels
        .chunks_exact(320 * 4)
        .take(usize_of_f64(files.y1))
        .skip(usize_of_f64(files.y0))
        .map(|row| {
            let pixel = row.as_chunks::<4>().0[x];
            u32::from(pixel[2].saturating_sub(pixel[0]))
        })
        .sum::<u32>()
}

#[test]
fn resizing_the_taskbar_keeps_shortcuts_centred_until_the_tray_needs_room() {
    let mut shell = StagedWindow::staged(
        "the windows preset",
        (1280, 800),
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    );
    settle(&mut shell);
    let settings = |shell: &StagedWindow| {
        // The wide clock is plain text. Measure the tray beside the
        // scroll lane even when none of its readings are interactive.
        let targets = shell.harness.targets();
        let row = targets
            .iter()
            .find_map(|(path, rect)| {
                if rect.y0 <= 700. {
                    return None;
                }
                path.strip_suffix("/Scrollable[0]")
            })
            .expect("taskbar scroll lane");
        let tray = format!("{row}/Row[0]");
        targets
            .iter()
            .find_map(|(path, rect)| (path == &tray).then_some(*rect))
            .expect("taskbar tray")
    };
    // Keep a usable launcher beside the previous layout's readings.
    shell.harness.resize((390, 800)).unwrap();
    let launcher = dock(&shell)[0];
    assert!(launcher.x0 >= 0. && launcher.x1 <= settings(&shell).x0);
    assert!(shell.harness.targets().iter().any(|(path, lane)| {
        path.ends_with("/Scrollable[0]")
            && lane.y0 > 700.
            && lane.contains(launcher.center())
            && lane.x1 <= settings(&shell).x0
    }));
    shell.exchange();
    shell.harness.resize((1280, 800)).unwrap();
    shell.exchange();
    for width in [540, 960, 840, 610, 840, 1280, 610] {
        if width == 610 {
            shell.harness.set_interaction_environment(
                tilo_ui_base::interaction::InteractionEnvironment::TOUCH,
            );
        }
        shell.harness.resize((width, 800)).unwrap();
        // The first frame still carries the previous width's status controls.
        // The scroll viewport must end before the tray, even when some icons
        // temporarily lie beyond the clip.
        let lane = shell
            .harness
            .targets()
            .into_iter()
            .find_map(|(path, rect)| {
                (path.ends_with("/Scrollable[0]") && rect.y0 > 700. && rect.y1 > 760.)
                    .then_some(rect)
            })
            .expect("taskbar scroll lane");
        let tray = settings(&shell);
        assert!(lane.x1 <= tray.x0, "{width}: {lane:?} {tray:?}");
        // Deliver the new viewport to the shell before inspecting the layout
        // it chooses for that size.
        shell.exchange();
        let icons = dock(&shell);
        assert_eq!(icons.len(), 6, "{width}: {icons:?}");
        let left = icons[0].x0;
        let right = icons[5].x1;
        let settings = settings(&shell);
        assert!(
            left >= 0. && right <= settings.x0,
            "{width}: {icons:?} {settings:?}"
        );
        if width >= 840 || width == 540 {
            assert!(
                (left + right - f64::from(width)).abs() <= 2.,
                "{width}: {icons:?}"
            );
        }
    }
    shell.harness.resize((1280, 800)).unwrap();
    shell.exchange();
    shell.tap("Quick settings, Volume, 62%, 76%, on the battery");
    assert_eq!(
        shell.called.argument("surface"),
        tilolang_runtime::Value::text("quick-settings")
    );
    shell.harness.resize((320, 800)).unwrap();
    let tray = settings(&shell);
    assert!(
        shell.harness.targets().iter().any(|(path, lane)| {
            path.ends_with("/Scrollable[0]")
                && lane.y0 > 700.
                && lane.width() >= 48.
                && lane.x1 <= tray.x0
        }),
        "{tray:?}"
    );
}

#[test]
fn editing_the_taskbar_keeps_pins_and_running_apps_in_place() {
    let mut shell = StagedWindow::staged(
        "choosing a desktop layout",
        (1280, 800),
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    );
    settle(&mut shell);
    let editing = dock(&shell);
    assert_eq!(editing.len(), 5, "launcher, three pins and the open note");
    assert!(editor_grip(shell.harness.root_widget(), true).is_some());
    shell.press("Preview");
    settle(&mut shell);
    assert!(editor_grip(shell.harness.root_widget(), true).is_none());
    let preview = dock(&shell);
    assert_eq!(preview.len(), editing.len());
    for (before, after) in editing.iter().zip(&preview) {
        assert!(
            before.center().distance(after.center()) <= 1.0,
            "the editor shifted a shortcut: {before:?} to {after:?}"
        );
    }
}

/// Moving between windows also moves the taskbar when the next app is
/// outside its viewport. Minimizing there must bring the restore tile back.
#[test]
fn a_crowded_taskbar_follows_the_front_place_and_reveals_restore() {
    use crate::shell_staged::{SHELL, ada};
    use tilolang_runtime::store::Scalar;
    let mut shell = StagedWindow::staged(
        "the windows preset",
        (320, 568),
        tilo_ui_base::Theme::dark().with_reduce_motion(false),
    );
    // The mouse-sized shortcuts fit at this width. A finger needs the
    // wider pitch, putting the last shortcut beyond the clock menu.
    shell
        .harness
        .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    shell.harness.relayout();
    settle(&mut shell);
    let visible = |shell: &StagedWindow, name: &str| {
        let nodes = shell.accessible();
        let control = |label: &str| {
            nodes.iter().find_map(|node| {
                let rect = node.bounds?;
                (node.name.as_deref() == Some(label) && rect.y0 > 480.).then_some(rect)
            })
        };
        let clock = control("4:28 PM").expect("the compact clock");
        control(name)
            .is_some_and(|rect| rect.x0 >= 0. && rect.x1 <= clock.x0 && rect.x1 - rect.x0 >= 40.)
    };
    let launcher = |shell: &StagedWindow| {
        let items: Vec<_> = shell
            .accessible()
            .into_iter()
            .filter_map(|node| {
                let bounds = node.bounds?;
                (node.name.as_deref() == Some("Launcher") && bounds.y0 > 480.).then_some(bounds)
            })
            .collect();
        assert_eq!(items.len(), 1, "one launcher on the taskbar");
        let rect = items[0];
        assert!(rect.x0 >= 0. && rect.x1 - rect.x0 >= 48., "{rect:?}");
        rect
    };
    let start = launcher(&shell);
    let edge = files_ink(&shell, start.to_rect());
    assert!(visible(&shell, "Notes"));
    assert!(!visible(&shell, "Tasks"));
    // The layout change a window switch publishes, without touching the dock.
    let host = shell.instance.host().expect("the shell's host");
    let package = host.package(SHELL).unwrap();
    let meta = &package.meta;
    let layout = meta.types.iter().find(|ty| ty.name == "Layout").unwrap();
    let root = host.root_resource(SHELL, &layout.id).unwrap();
    host.store()
        .set_register(
            &root,
            &crate::fixtures::field_id(meta, "Layout", "front"),
            Scalar::Text("s-r-Main-Tasks".into()),
            "switch",
            &ada(),
        )
        .unwrap();
    shell.exchange();
    let out = captures();
    std::fs::create_dir_all(&out).unwrap();
    shell
        .harness
        .render_png(&out.join("taskbar-active-dark.png"));
    assert_eq!(launcher(&shell), start);
    assert!(visible(&shell, "Tasks"), "{:?}", shell.said());
    let middle = files_ink(&shell, start.to_rect());
    assert!(
        edge > 0 && edge * 4 < middle * 3,
        "Files at the cut edge {edge}, in the middle {middle}"
    );
    shell.tap("Minimize");
    assert!(visible(&shell, "Restore Tasks"), "{:?}", shell.said());
    assert_eq!(launcher(&shell), start);
    shell.tap("Restore Tasks");
    assert_eq!(launcher(&shell), start);
    assert!(visible(&shell, "Tasks"));

    // Mouse motion changes the target sizes before a click. Find the
    // buttons again in the pointer layout the person now sees.
    shell.harness.hover_at(4., 4.);
    shell.exchange();
    shell.press("Minimize");
    assert!(visible(&shell, "Restore Tasks"));
    shell.press("Restore Tasks");
    assert!(visible(&shell, "Tasks"));
}

#[test]
fn a_compact_taskbar_keeps_the_last_app_beside_the_clock_menu() {
    let mut shell = StagedWindow::staged(
        "the windows preset",
        (320, 568),
        tilo_ui_base::Theme::light().with_reduce_motion(true),
    );
    shell
        .harness
        .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    shell.harness.relayout();
    settle(&mut shell);
    let taskbar = |name: &str| {
        shell
            .accessible()
            .into_iter()
            .find_map(|node| {
                let bounds = node.bounds?;
                (node.name.as_deref() == Some(name) && bounds.y0 > 480.0).then_some(bounds)
            })
            .unwrap_or_else(|| panic!("missing {name} on the taskbar: {:?}", shell.said()))
    };
    let files = taskbar("Files");
    let clock = taskbar("4:28 PM");
    assert!(
        files.x1 - files.x0 >= 48.0 && files.x1 <= clock.x0 && clock.x1 <= 320.0,
        "{files:?} {clock:?}"
    );
    // The open note has a wrapped body, a tag and two sub-notes. Its
    // discussion must still have a full touch target above the taskbar.
    let snapshot = shell.harness.inspection();
    let send = snapshot
        .root
        .nodes()
        .into_iter()
        .find(|node| {
            node.semantics.as_ref().and_then(|a| a.name.as_deref()) == Some("Send")
                && node.rect[2] > 1.0
        })
        .unwrap_or_else(|| panic!("missing comment action: {:?}", shell.said()))
        .rect;
    assert!(
        send[3] >= 44.0 && send[1] + send[3] <= clock.y0,
        "{send:?} {clock:?}"
    );
    shell.press("4:28 PM");
    assert!(shell.shows("Notifications"), "{:?}", shell.said());
    shell.press("Edit desktop");
    settle(&mut shell);
    assert!(shell.shows("Preview"), "{:?}", shell.said());
}

fn lane_at(widget: &dyn tilo_ui_base::Widget, tile: Rect) -> Option<bool> {
    use tilo_ui_base::widget::ScrollAxis;
    use ui::widget::Scrollable;

    if let Some(lane) = widget.as_any().and_then(|a| a.downcast_ref::<Scrollable>())
        && lane.is_strip()
        && widget.get_rect().contains(tile.center())
    {
        let thumb = lane.thumb_rect(ScrollAxis::Horizontal);
        if let Some(track) = thumb {
            assert!(
                track.y0 >= tile.y1,
                "thumb {track:?} covers the marks under {tile:?}"
            );
        }
        return Some(thumb.is_some());
    }
    let mut found = None;
    widget.for_each_child(&mut |child| {
        found = found.or_else(|| lane_at(child, tile));
    });
    found
}

#[test]
fn tasks_stays_in_place_while_notes_minimizes_and_returns() {
    use tilo_process_services::time::{Duration, Instant, testing::with_monotonic_time};

    let mut shell = StagedWindow::staged(
        "the macos preset",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    settle(&mut shell);
    let (x, y) = hover_front_minimize(&mut shell);
    let initial = shell.harness.render_rgba();
    let start = Instant::now();
    for ms in [0, 16, 64, 384, 480, 496, 544] {
        let at = start + Duration::from_millis(ms);
        if ms == 0 {
            with_monotonic_time(at, || shell.harness.click_at(x, y));
        } else if ms == 480 {
            let tile = dock(&shell).last().unwrap().center();
            with_monotonic_time(at, || shell.harness.click_at(tile.x, tile.y));
        }
        for _ in 0..4 {
            shell.frame_at(at);
        }
        assert_eq!(dock(&shell).len(), if ms < 480 { 7 } else { 6 });
        // The exposed right side of Tasks stays painted throughout both flights.
        let frame = shell.harness.render_rgba();
        for y in [300, 460, 590] {
            let pixel = (y * 1280 + 1030) * 4;
            assert!(
                initial[pixel].abs_diff(frame[pixel]) < 8,
                "Tasks moved at {ms} ms"
            );
        }
    }
}

#[test]
fn restoring_a_raised_preview_keeps_the_shelf_and_picture_visible() {
    use tilo_process_services::time::{Duration, Instant, testing::with_monotonic_time};

    let mut shell = StagedWindow::staged(
        "the macos preset",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    settle(&mut shell);
    let (x, y) = hover_front_minimize(&mut shell);
    shell.harness.click_at(x, y);
    shell.exchange();
    let at = dock(&shell).last().unwrap().center();
    shell.harness.hover_at(at.x, at.y);
    settle(&mut shell);
    let raised = dock(&shell);
    let preview = raised.last().unwrap();
    assert!(preview.width() > raised[0].width() * 1.4);
    let before = shell.harness.render_rgba();
    let now = Instant::now();
    with_monotonic_time(now, || shell.harness.click_at(at.x, at.y));
    for _ in 0..4 {
        shell.frame_at(now);
    }
    let remaining = dock(&shell);
    assert_eq!(remaining.len() + 1, raised.len());
    let first = shell.harness.render_rgba();
    // Sample the glass just outside Launcher and the top of the raised
    // preview. Neither should turn into wallpaper on the press frame.
    for point in [
        Point::new(raised[0].x0 - 3.0, raised[0].center().y),
        Point::new(preview.center().x, preview.y0 + 9.0),
    ] {
        let pixel = (usize_of_f64(point.y) * 1280 + usize_of_f64(point.x)) * 4;
        assert!(
            before[pixel].abs_diff(first[pixel]) < 16,
            "lost the dock at {point:?}"
        );
    }
    for ms in [0, 16, 32, 64, 128, 256] {
        shell.frame_at(now + Duration::from_millis(ms));
        assert_eq!(
            lane_at(shell.harness.root_widget(), remaining[1]),
            Some(false),
            "scroll thumb at {ms} ms"
        );
    }
}

#[test]
fn a_fitting_phone_dock_leaves_the_running_marks_clear() {
    // Six fractional widths round independently at this size. A real
    // overflow still needs a marker, even when the pointer is away.
    for (scenario, overflow) in [("the macos preset", false), ("a full dock", true)] {
        let mut shell = StagedWindow::staged(scenario, (390, 800), tilo_ui_base::Theme::dark());
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        let at = dock(&shell)[0];
        assert_eq!(
            lane_at(shell.harness.root_widget(), at),
            Some(overflow),
            "{scenario}"
        );
    }
}

/// A pointer on a phone-sized display can magnify Mail without scrolling
/// the launcher or the last running app out of reach.
#[test]
fn a_narrow_floating_dock_keeps_its_end_buttons_in_view_on_hover() {
    let mut shell = StagedWindow::staged(
        "the macos preset",
        (320, 800),
        tilo_ui_base::Theme::dark().with_reduce_motion(false),
    );
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    let resting = dock(&shell);
    assert_eq!(resting.len(), 6, "{resting:?}");
    for index in [2, 0, 5, 3] {
        // The previous hover can move a neighbour over this button's
        // resting centre. Aim at the button where it is drawn.
        let at = dock(&shell)[index].center();
        shell.harness.hover_at(at.x, at.y);
        settle(&mut shell);
        let grown = dock(&shell);
        let lane = shell
            .harness
            .targets()
            .into_iter()
            .find_map(|(path, rect)| {
                (path.ends_with("/Scrollable[0]") && rect.contains(at)).then_some(rect)
            })
            .expect("a scrolling lane around the dock buttons");
        assert_eq!(grown.len(), resting.len(), "{grown:?}");
        assert!(
            grown[index].width() > resting[index].width() + 4.,
            "hovering {index} at {at:?} from {resting:?} gave {grown:?}"
        );
        assert!(grown[index].contains(at), "{at:?} left {grown:?}");
        assert!(
            grown
                .iter()
                .all(|tile| tile.x0 >= lane.x0 && tile.x1 <= lane.x1),
            "hovering {index} clipped a button in {lane:?}: {grown:?}"
        );
        check_dock_spacing(&shell, 6);
    }
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    assert_eq!(dock(&shell), resting);
}

/// Input, layout and scene preparation for a sweep across the running shell.
/// Sample one frame per input, like a host presenting on its display clock.
/// Assert geometry and work, never a wall-clock threshold on a shared worker.
#[test]
fn a_dock_sweep_keeps_targets_apart_and_repaints_locally() {
    use tilo_process_services::time::{Duration, now};
    use ui::headless::Painted;

    let mut shell = StagedWindow::staged(
        "the macos preset",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    shell.harness.draws_only_damage(true);
    shell.harness.hover_at(4., 4.);
    settle(&mut shell);
    let resting = dock(&shell);
    let left = resting[0].center();
    let right = resting.last().unwrap().center();
    shell.harness.hover_at(left.x, left.y);
    settle(&mut shell);
    let _ = shell.harness.take_painted_damage();

    let mut samples = Vec::new();
    let mut regions = Vec::new();
    let mut dispatch = Vec::new();
    let mut missed = 0_usize;
    let mut lagged = 0_usize;
    let mut timings = Vec::new();
    shell.harness.begin_profiling();
    for (from, to) in [(left, right), (right, left)] {
        shell.harness.clear_profile_samples();
        for step in 0..=48 {
            let at = from.lerp(to, f64::from(step) / 48.);
            let start = now();
            tilo_ui_base::motion::note_pointer(at);
            shell
                .harness
                .dispatch_to_root(&tilo_ui_base::synthetic_input::cursor_moved(at.x, at.y));
            dispatch.push(now().duration_since(start).as_micros());
            shell.harness.profile_frame();
            samples.push(now().duration_since(start).as_micros());
            let layout = shell.harness.last_relayout();
            assert!(!layout.rebuilt && !layout.remounted, "{layout:?}");
            match shell.harness.take_painted_damage() {
                Painted::Whole => panic!("hover repainted the whole desktop"),
                Painted::Damage(rects) => regions.push(rects.len()),
                Painted::Nothing => {}
            }
            let items = dock(&shell);
            assert_eq!(items.len(), resting.len());
            assert!(
                items.windows(2).all(|pair| pair[0].x1 <= pair[1].x0 + 0.5),
                "{items:?}"
            );
            let peak = items
                .iter()
                .max_by(|a, b| a.width().total_cmp(&b.width()))
                .unwrap();
            missed = missed.saturating_add(usize::from(at.x < peak.x0 || at.x > peak.x1));
            // Gaps and the divider have no target. Allow one pixel for rounding.
            if items
                .iter()
                .any(|tile| tile.contains(at) && peak.width() - tile.width() > 1.0)
            {
                lagged = lagged.saturating_add(1);
            }
            let bg = tilo_process_services::background::Background::current();
            bg.park(start.checked_add(Duration::from_millis(16)).unwrap());
        }
        timings.extend(shell.harness.take_profile_samples());
        settle(&mut shell);
        assert!(grew_in_place(&dock(&shell), to));
        let _ = shell.harness.take_painted_damage();
    }
    assert_eq!(timings.len(), samples.len());
    dispatch.sort_unstable();
    let median_pass = |mut times: Vec<u64>| {
        times.sort_unstable();
        times[times.len() / 2]
    };
    eprintln!(
        "Dock median µs, pointer {}, sync {}, build {}, place {}, draw {}",
        dispatch[dispatch.len() / 2],
        median_pass(timings.iter().map(|t| t.sync_us).collect()),
        median_pass(timings.iter().map(|t| t.build_layout_us).collect()),
        median_pass(timings.iter().map(|t| t.apply_layout_us).collect()),
        median_pass(timings.iter().map(|t| t.draw_us).collect()),
    );
    samples.sort_unstable();
    regions.sort_unstable();
    let median = regions[regions.len() / 2];
    assert!(
        median <= resting.len().saturating_mul(2),
        "repeated damage for {} tiles: {median}",
        resting.len()
    );
    eprintln!(
        "Dock sweep over {} frames, CPU median {} µs, p95 {} µs, median regions {median}, pointer outside widest tile {missed} times, hovered tile behind by over a pixel {lagged} times",
        samples.len(),
        samples[samples.len() / 2],
        samples[samples.len().saturating_mul(95) / 100]
    );
}

#[test]
fn a_short_phone_can_choose_any_layout_and_window_controls_without_scrolling() {
    let mut shell = StagedWindow::staged(
        "choosing a desktop layout",
        (320, 568),
        tilo_ui_base::Theme::light().with_reduce_motion(true),
    );
    shell
        .harness
        .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    shell.harness.relayout();
    settle(&mut shell);
    let panel = visible_inspector(&shell.harness.targets());
    let choice = |shell: &StagedWindow, name: &str| {
        shell
            .accessible()
            .into_iter()
            .find_map(|node| {
                let rect = node.bounds?.to_rect();
                (node.name.as_deref() == Some(name)
                    && node.state.focusable
                    && rect.width() >= 48.
                    && rect.height() >= 48.
                    && rect.y1 <= panel.y1 - 12.)
                    .then_some((rect, node.state.selected))
            })
            .unwrap_or_else(|| panic!("missing {name} in {panel:?}: {:?}", shell.said()))
    };
    for name in ["Strips", "Canvas", "Windows", "macOS"] {
        choice(&shell, name);
    }
    shell.tap("Style");
    settle(&mut shell);
    assert_eq!(visible_inspector(&shell.harness.targets()), panel);
    let controls = ["Tilo", "macOS", "Windows", "Frameless"]
        .map(|name| choice(&shell, &format!("Window buttons: {name}")).0);
    for adjacent in controls.windows(2) {
        assert!(adjacent[0].x1 <= adjacent[1].x0);
    }
    shell.tap("Window buttons: Frameless");
    settle(&mut shell);
    assert!(choice(&shell, "Window buttons: Frameless").1);
    shell.tap("Window buttons: macOS");
    settle(&mut shell);
    assert!(choice(&shell, "Window buttons: macOS").1);
}

#[test]
fn desktop_style_previews_lift_only_the_artwork_and_respect_reduced_motion() {
    for reduced in [false, true] {
        let mut shell = StagedWindow::staged(
            "choosing a desktop style",
            (1280, 800),
            tilo_ui_base::Theme::light().with_reduce_motion(reduced),
        );
        let choice = |shell: &StagedWindow, name: &str| {
            shell
                .accessible()
                .into_iter()
                .find_map(|node| {
                    (node.name.as_deref() == Some(name) && node.state.focusable)
                        .then_some(node.bounds?.to_rect())
                })
                .unwrap_or_else(|| panic!("Missing {name}"))
        };
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        let windows = choice(&shell, "Windows");
        let buttons = ["Tilo", "macOS", "Windows", "Frameless"]
            .map(|name| choice(&shell, &format!("Window buttons: {name}")));
        assert!((buttons[0].y0 - buttons[1].y0).abs() < 0.5);
        assert!((buttons[2].y0 - buttons[3].y0).abs() < 0.5);
        assert!(buttons[2].y0 > buttons[0].y0);
        // Track the blue title in the miniature window. The background
        // changes on hover even with reduced motion.
        let title = |shell: &StagedWindow| {
            shell
                .harness
                .render_rgba()
                .chunks_exact(1280 * 4)
                .enumerate()
                .take(usize_of_f64(windows.center().y))
                .skip(usize_of_f64(windows.y0 + 4.))
                .find_map(|(y, scan)| {
                    let pixels = &scan.as_chunks::<4>().0
                        [usize_of_f64(windows.x0 + 4.)..usize_of_f64(windows.x1 - 4.)];
                    (pixels
                        .iter()
                        .filter(|[r, _, b, _]| b.saturating_sub(*r) > 80)
                        .count()
                        >= 6)
                        .then_some(y)
                })
                .expect("blue title in the Windows sample")
        };
        let rest = title(&shell);
        let at = windows.center();
        shell.harness.hover_at(at.x, at.y);
        settle(&mut shell);
        assert_eq!(choice(&shell, "Windows"), windows);
        if reduced {
            assert_eq!(title(&shell), rest);
        } else {
            assert!(title(&shell) < rest);
        }
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        assert_eq!(title(&shell), rest);
    }
}

#[test]
fn dock_position_samples_swap_the_two_live_shelves() {
    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(true),
    );
    settle(&mut shell);
    let sample = |shell: &StagedWindow, name: &str| {
        shell
            .accessible()
            .into_iter()
            .find_map(|node| {
                let rect = node.bounds?.to_rect();
                (node.name.as_deref() == Some(name) && node.state.focusable && rect.height() >= 48.)
                    .then_some((rect.center(), node.state.selected))
            })
            .unwrap_or_else(|| panic!("Missing placement preview for {name}"))
    };
    for (from, to) in [("Bottom", "Left"), ("Left", "Bottom")] {
        assert!(sample(&shell, from).1);
        let (point, selected) = sample(&shell, to);
        assert!(!selected);
        shell.harness.click_at(point.x, point.y);
        shell.exchange();
        settle(&mut shell);
        assert!(sample(&shell, to).1);
        let tiles = compact_faces(&shell.harness.targets());
        let left = tiles.iter().filter(|face| face.x1 <= 100.).count();
        let bottom = tiles.iter().filter(|face| face.y0 >= 700.).count();
        if to == "Left" {
            assert!(left > 1 && bottom == 1, "{left} left, {bottom} bottom");
        } else {
            assert!(bottom > 1 && left == 1, "{left} left, {bottom} bottom");
        }
    }
}

#[test]
fn compact_dock_samples_restyle_only_the_selected_shelf() {
    for (size, theme) in [
        ((320, 568), tilo_ui_base::Theme::light()),
        ((390, 844), tilo_ui_base::Theme::dark()),
    ] {
        let mut shell =
            StagedWindow::staged("editing the desktop", size, theme.with_reduce_motion(true));
        shell
            .harness
            .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
        shell.harness.relayout();
        settle(&mut shell);
        let sample = |shell: &StagedWindow, name: &str| {
            shell
                .accessible()
                .into_iter()
                .find_map(|node| {
                    let rect = node.bounds?.to_rect();
                    (node.name.as_deref() == Some(name)
                        && node.state.focusable
                        && rect.width() >= 48.
                        && rect.height() >= 48.)
                        .then_some((rect, node.state.selected))
                })
                .unwrap_or_else(|| {
                    panic!(
                        "missing touch sample {name} at {size:?}: {:?}",
                        shell.said()
                    )
                })
        };
        // Side shelves recenter between the bar and the live bottom
        // shelf. Read the launcher at its current position, ignoring the
        // translucent margin that picks up the wallpaper as it moves.
        let artwork = |shell: &StagedWindow| {
            let faces = compact_faces(&shell.harness.targets());
            let side = faces
                .iter()
                .min_by(|a, b| a.y0.total_cmp(&b.y0))
                .expect("side dock");
            let bottom = faces
                .iter()
                .filter(|r| r.y0 > f64::from(size.1) - 100.)
                .min_by(|a, b| a.x0.total_cmp(&b.x0))
                .expect("bottom launcher");
            assert!(side.y1 < bottom.y0);
            let frame = shell.harness.render_rgba();
            // Measure the violet launcher tile, allowing for fractional
            // positioning and antialiasing as the side dock recenters.
            let violet = |face: Rect| {
                frame
                    .chunks_exact(usize_of_f64(f64::from(size.0)) * 4)
                    .take(usize_of_f64(face.y1 - 4.))
                    .skip(usize_of_f64(face.y0 + 4.))
                    .map(|row| {
                        row.as_chunks::<4>()
                            .0
                            .iter()
                            .take(usize_of_f64(face.x1 - 4.))
                            .skip(usize_of_f64(face.x0 + 4.))
                            .filter(|[r, g, b, _]| *b > g.saturating_add(50) && *r > *g)
                            .count()
                    })
                    .sum::<usize>()
            };
            (violet(*bottom), violet(*side))
        };
        let (original, other) = artwork(&shell);
        assert!(
            original > 250 && other > 250,
            "launcher tiles: {original}, {other}"
        );
        assert!(sample(&shell, "Tiles").1);
        for name in ["Plain", "Compact", "Tiles"] {
            let (rect, selected) = sample(&shell, name);
            assert!(!selected);
            shell.harness.tap_at(rect.center().x, rect.center().y);
            shell.exchange();
            settle(&mut shell);
            assert_eq!(sample(&shell, name), (rect, true));
            let (active, untouched) = artwork(&shell);
            assert!(
                untouched.abs_diff(other) <= other / 10,
                "{size:?} {name} changed the other dock: {untouched} vs {other}"
            );
            assert_eq!(
                active > original / 2,
                name == "Tiles",
                "{size:?} {name}: {active} vs {original}"
            );
        }
    }
}

#[test]
fn compact_desktop_edits_the_live_dock_and_keeps_its_edge_after_preview() {
    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (390, 844),
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    );
    shell
        .harness
        .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    shell.harness.relayout();
    settle(&mut shell);
    let button = |shell: &StagedWindow, name: &str| {
        shell
            .accessible()
            .into_iter()
            .find_map(|node| {
                let bounds = node.bounds?;
                (node.name.as_deref() == Some(name)
                    && bounds.x1 - bounds.x0 >= 40.0
                    && bounds.y1 - bounds.y0 >= 40.0)
                    .then_some(bounds)
            })
            .unwrap_or_else(|| panic!("missing {name}: {:?}", shell.said()))
    };
    let tap = |shell: &mut StagedWindow, name: &str| {
        let bounds = button(shell, name);
        shell.harness.tap_at(
            f64::midpoint(bounds.x0, bounds.x1),
            f64::midpoint(bounds.y0, bounds.y1),
        );
        shell.exchange();
    };
    let bottom = button(&shell, "Files");
    assert!(bottom.y0 > 740.0 && bottom.y1 <= 844.0, "{bottom:?}");
    let grip = shell
        .harness
        .targets()
        .into_iter()
        .find_map(|(name, rect)| name.ends_with("/DragSource[0]").then_some(rect))
        .expect("the inspector carries the selected dock");
    assert!(grip.width() >= 40.0 && grip.height() >= 40.0, "{grip:?}");
    let start = grip.center();
    shell.harness.swipe_at((start.x, start.y), (388.0, 422.0));
    shell.exchange();
    settle(&mut shell);
    // Facing docks on a narrow phone keep the main shelf on its side
    // and move the extra launcher to the foot, including during preview.
    let check_shelves = |shell: &StagedWindow, left: bool| {
        let targets = shell.harness.targets();
        let panel = visible_inspector(&targets);
        let mut side = false;
        let mut foot = false;
        for (path, face) in &targets {
            if !path.contains("/Magnify[") || face.width() < 40.0 {
                continue;
            }
            assert!(
                panel.intersect(*face).area() <= 0.0,
                "inspector {panel:?} covers {face:?}"
            );
            if face.x0 < 195.0 && face.x1 > 195.0 {
                assert!(face.y0 >= panel.y1 && face.y1 <= 844.0, "{face:?}");
                foot = true;
            } else {
                assert!(
                    if left {
                        face.x1 <= panel.x0
                    } else {
                        face.x0 >= panel.x1
                    },
                    "{face:?}"
                );
                side = true;
            }
        }
        assert!(side && foot, "both docks must remain visible");
    };
    check_shelves(&shell, false);
    let right = button(&shell, "Files");
    assert!(right.x0 > 294.0 && right.x1 <= 390.0, "{right:?}");
    tap(&mut shell, "Left");
    shell.exchange();
    settle(&mut shell);
    check_shelves(&shell, true);
    let left = button(&shell, "Files");
    assert!(left.x0 >= 0.0 && left.x1 < 94.0, "{left:?}");
    tap(&mut shell, "Preview");
    settle(&mut shell);
    check_shelves(&shell, true);
    let preview = button(&shell, "Files");
    assert_eq!(preview, left);
    tap(&mut shell, "Edit desktop");
    settle(&mut shell);
    tap(&mut shell, "Done");
    settle(&mut shell);
    let result = button(&shell, "Files");
    assert_eq!(
        result, left,
        "the dock keeps the size and edge shown while editing"
    );
}

fn editor_grip(widget: &dyn tilo_ui_base::Widget, bottom: bool) -> Option<Point> {
    let rect = widget.get_rect();
    let edge = if bottom {
        rect.y0 > 700.0
    } else {
        rect.y1 < 80.0
    };
    if widget.name() == "DragSource" && edge && !rect.is_zero_area() {
        return Some(rect.center());
    }
    let mut found = None;
    widget.for_each_child(&mut |child| {
        if found.is_none() {
            found = editor_grip(child, bottom);
        }
    });
    found
}

/// The blank strip beside “Dock edge” lies over the Tasks toolbar. Its
/// letters must disappear into the blur even on a cold renderer that has to
/// retry the frame. Allow a gentle gradient from the underlying window.
fn check_inspector(pixels: &[u8]) {
    assert_eq!(pixels.len(), 1280 * 800 * 4);
    let edges = pixels
        .chunks_exact(1280 * 4)
        .skip(218)
        .take(13)
        .flat_map(|row| {
            // Compare the green channel of horizontally adjacent pixels.
            row.array_windows::<5>()
                .skip(911 * 4 + 1)
                .step_by(4)
                .take(215)
        })
        .filter(|[left, _, _, _, right]| left.abs_diff(*right) > 9)
        .count();
    assert!(edges < 20, "{edges} sharp edges behind the inspector");
}

#[test]
fn moving_the_bar_keeps_the_shared_edge_clear_and_leaves_the_dock_in_place() {
    for (size, theme) in [
        ((1280, 800), tilo_ui_base::Theme::light()),
        ((390, 844), tilo_ui_base::Theme::dark()),
    ] {
        let mut shell = StagedWindow::staged(
            "editing a shared edge",
            size,
            theme.with_reduce_motion(true),
        );
        let touch = size.0 < 500;
        if touch {
            shell.harness.set_interaction_environment(
                tilo_ui_base::interaction::InteractionEnvironment::TOUCH,
            );
            shell.harness.relayout();
        }
        settle(&mut shell);
        let mut first = None;
        for (step, here) in ["Bottom", "Top", "Bottom"].into_iter().enumerate() {
            let targets = shell.harness.targets();
            let panel = visible_inspector(&targets);
            let nodes = shell.accessible();
            let clock = nodes
                .iter()
                .find(|n| n.name.as_deref() == Some("4:28 PM") && n.bounds.is_some())
                .and_then(|n| n.bounds)
                .expect("clock on the bar");
            if here == "Bottom" {
                assert!(clock.y0 >= panel.y1, "{clock:?} behind {panel:?}");
                assert!(shell.shows("Show the bottom bar"));
            } else {
                assert!(clock.y1 <= panel.y0, "{clock:?} behind {panel:?}");
                assert!(shell.shows("Show the top bar"));
            }
            assert!(targets.iter().any(|(path, r)| path.contains("/Magnify[")
                && r.width() >= 40.0
                && r.y0 >= panel.y1.max(clock.y1)));
            let choice = |label| {
                nodes
                    .iter()
                    .find(|node| {
                        node.name.as_deref() == Some(label)
                            && node.state.focusable
                            && node
                                .bounds
                                .is_some_and(|r| panel.contains(r.to_rect().center()))
                    })
                    .expect("edge choice")
            };
            assert!(choice(here).state.selected);
            let top = choice("Top").bounds.expect("top edge choice").to_rect();
            assert_eq!(*first.get_or_insert(top), top, "edge choices moved");
            if step == 2 {
                break;
            }
            let next = if here == "Bottom" { "Top" } else { "Bottom" };
            let target = choice(next).bounds.expect("visible edge").to_rect();
            let at = target.center();
            if touch {
                assert!(target.height() >= 44.0);
                shell.harness.tap_at(at.x, at.y);
            } else {
                shell.harness.click_at(at.x, at.y);
            }
            shell.exchange();
            settle(&mut shell);
        }
    }
}

#[test]
fn editing_bar_items_keeps_the_dock_page_and_updates_the_live_menus() {
    for (name, theme) in [
        ("light", tilo_ui_base::Theme::light()),
        ("dark", tilo_ui_base::Theme::dark()),
    ] {
        let mut shell = StagedWindow::staged("editing the desktop", (1280, 800), theme);
        settle(&mut shell);
        let select = |shell: &mut StagedWindow, bottom| {
            let grip = editor_grip(shell.harness.root_widget(), bottom).expect("editor handle");
            shell.harness.click_at(grip.x, grip.y);
            shell.exchange();
            settle(shell);
        };
        let toggle = |shell: &mut StagedWindow, part: &str| {
            // The retained switch owns the bounds of its accessible name.
            let snapshot = shell.harness.inspection();
            let [x, y, w, h] = snapshot
                .root
                .nodes()
                .into_iter()
                .filter(|node| {
                    node.semantics.as_ref().and_then(|a| a.name.as_deref()) == Some(part)
                })
                .max_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
                .expect("bar switch")
                .rect;
            assert!(w > 32.0 && h > 20.0 && y + h < 680.0, "{x},{y} {w}x{h}");
            shell.harness.click_at(x + w - 18.0, y + h / 2.0);
            shell.exchange();
            settle(shell);
        };
        let menus = |shell: &StagedWindow| {
            shell.accessible().iter().any(|node| {
                node.name.as_deref() == Some("File") && node.bounds.is_some_and(|b| b.y0 < 60.0)
            })
        };
        select(&mut shell, false);
        assert!(
            shell.shows("Bar edge") && menus(&shell),
            "{:?}",
            shell.said()
        );
        let out = captures();
        std::fs::create_dir_all(&out).expect("captures");
        shell
            .harness
            .render_png(&out.join(format!("editor-bar-style-{name}.png")));
        move_live_app_menus(&mut shell, name);
        shell.press("Preview");
        settle(&mut shell);
        assert!(menus(&shell) && !shell.shows("Move later"));
        shell.press("Edit desktop");
        settle(&mut shell);
        assert!(shell.shows("App menus") && shell.shows("Move later"));
        shell.press("Items");
        settle(&mut shell);
        assert!(!shell.shows("Bar edge") && shell.shows("App menus"));
        shell
            .harness
            .render_png(&out.join(format!("editor-bar-items-{name}.png")));
        let clock = |shell: &StagedWindow| {
            let snapshot = shell.harness.inspection();
            snapshot
                .root
                .nodes()
                .into_iter()
                .find_map(|node| {
                    let access = node.semantics.as_ref()?;
                    access.nodes().into_iter().find_map(|part| {
                        (part.name.as_deref() == Some("4:28 PM"))
                            .then(|| part.bounds.map_or(node.rect[0], |rect| rect.x0))
                    })
                })
                .expect("live clock")
        };
        let right = clock(&shell);
        toggle(&mut shell, "Gap");
        assert!(clock(&shell) < right - 100.0);
        toggle(&mut shell, "Gap");
        assert!((clock(&shell) - right).abs() < 1.0);
        toggle(&mut shell, "App menus");
        assert!(!menus(&shell), "{:?}", shell.said());
        select(&mut shell, true);
        assert!(shell.shows("Dock edge"));
        select(&mut shell, false);
        assert!(shell.shows("App menus"));
        toggle(&mut shell, "App menus");
        assert!(menus(&shell));
    }
}

fn move_live_app_menus(shell: &mut StagedWindow, name: &str) {
    // The live titles select their group without opening app commands.
    // Move over the gap past hidden items, then restore the original order.
    let file = |shell: &StagedWindow| {
        shell
            .accessible()
            .iter()
            .find_map(|node| {
                node.bounds
                    .filter(|b| node.name.as_deref() == Some("File") && b.y0 < 60.0)
            })
            .expect("live File menu")
    };
    let start = file(shell).to_rect();
    shell.harness.click_at(start.center().x, start.center().y);
    shell.exchange();
    settle(shell);
    assert!(
        shell.shows("App menus") && shell.shows("Move later"),
        "{:?}",
        shell.said()
    );
    shell
        .harness
        .render_png(&captures().join(format!("editor-bar-selection-{name}.png")));
    shell.press("Move later");
    settle(shell);
    assert!(file(shell).x0 > start.x0 + 100.0);
    shell.press("Move earlier");
    settle(shell);
    assert!((file(shell).x0 - start.x0).abs() < 1.0);
}

/// The inspector leaves the right edge free for drop destinations.
/// Escape clears the guides without moving the selected dock.
#[test]
fn dragging_a_handle_reveals_only_the_edges_it_can_take() {
    for (name, theme) in [
        ("light", tilo_ui_base::Theme::light()),
        ("dark", tilo_ui_base::Theme::dark()),
    ] {
        let mut shell = StagedWindow::staged("editing the desktop", (1280, 800), theme);
        settle(&mut shell);
        let rest = shell.harness.render_rgba();
        let changes = |pixels: &[u8], x: usize, y: usize| {
            (y - 32..y + 32)
                .flat_map(|row| (x - 32..x + 32).map(move |col| (row * 1280 + col) * 4))
                .filter(|&i| (0..3).any(|c| rest[i + c].abs_diff(pixels[i + c]) > 40))
                .count()
        };
        let out = captures();
        std::fs::create_dir_all(&out).expect("captures");
        shell
            .harness
            .render_png(&out.join(format!("editor-rest-{name}.png")));
        check_inspector(&rest);
        for bottom in [false, true] {
            let grip = editor_grip(shell.harness.root_widget(), bottom).expect("handle");
            shell.harness.press_and_hold_at(grip.x, grip.y);
            shell.harness.hover_at(640., 400.);
            settle(&mut shell);
            let guides = shell.harness.render_rgba();
            check_inspector(&guides);
            let element = if bottom { "dock" } else { "bar" };
            shell
                .harness
                .render_png(&out.join(format!("editor-{element}-guides-{name}.png")));
            for (x, y, expected) in [
                (640, 32, bottom),
                (32, 400, bottom),
                (1248, 400, bottom),
                (640, 768, !bottom),
            ] {
                let count = changes(&guides, x, y);
                assert_eq!(
                    count > 120,
                    expected,
                    "{element} at {x},{y}: {count} pixels"
                );
            }
            shell.harness.key("Escape");
            shell.harness.release_here();
            settle(&mut shell);
            let cancelled = shell.harness.render_rgba();
            assert!(changes(&cancelled, 1248, 400) < 120);
            assert!(editor_grip(shell.harness.root_widget(), true).is_some());
        }
        let done = shell
            .accessible()
            .into_iter()
            .find_map(|node| {
                (node.name.as_deref() == Some("Done"))
                    .then_some(node.bounds)
                    .flatten()
            })
            .expect("editor Done button");
        assert!(
            done.x1 <= 1280.0 - 84.0,
            "Done overlaps the drop lane: {done:?}"
        );
        shell.press("Done");
        settle(&mut shell);
        assert!(editor_grip(shell.harness.root_widget(), true).is_none());
    }
}

#[test]
fn dragging_the_dock_to_the_screen_boundary_moves_its_live_tiles() {
    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::light(),
    );
    settle(&mut shell);
    // The top bar spans the screen. Only its selected rim should carry the
    // accent across the empty space between its menus and status controls.
    let bar_marked = |pixels: &[u8]| {
        (0..60).any(|y| {
            (480..800).all(|x| {
                let i = (y * 1280 + x) * 4;
                pixels[i + 2].saturating_sub(pixels[i]) > 70
            })
        })
    };
    assert!(!bar_marked(&shell.harness.render_rgba()));
    // A drop must also move the inspector to what was dragged, even
    // if another element was selected when the gesture started.
    let bar = editor_grip(shell.harness.root_widget(), false).expect("bar handle");
    shell.harness.click_at(bar.x, bar.y);
    shell.exchange();
    settle(&mut shell);
    assert!(shell.shows("Bar edge"));
    assert!(bar_marked(&shell.harness.render_rgba()));
    let grip = editor_grip(shell.harness.root_widget(), true).expect("dock drag handle");
    shell.harness.press_and_hold_at(grip.x, grip.y);
    shell.harness.hover_at(640., 400.);
    shell.harness.hover_at(1279., 400.);
    settle(&mut shell);
    let out = captures();
    std::fs::create_dir_all(&out).expect("captures");
    shell.harness.render_png(&out.join("editor-right-open.png"));
    shell.harness.release_here();
    shell.exchange();
    settle(&mut shell);
    shell.exchange();
    assert!(shell.shows("Dock edge"), "{:?}", shell.said());
    assert!(!bar_marked(&shell.harness.render_rgba()));
    shell.harness.render_png(&out.join("editor-right.png"));
    let files = shell
        .accessible()
        .into_iter()
        .filter_map(|node| {
            (node.name.as_deref() == Some("Files"))
                .then_some(node.bounds)
                .flatten()
        })
        .collect::<Vec<_>>();
    assert!(
        files
            .iter()
            .any(|rect| rect.x0 > 1180.0 && rect.x1 <= 1280.0),
        "dragged from {grip:?}: {files:?}"
    );
}

#[test]
fn the_first_running_app_joins_and_leaves_without_cutting_off_the_dock() {
    check_running_apps("the macos preset", false);
}

#[test]
fn inserting_an_app_before_notes_preserves_the_running_icons() {
    check_running_apps("an afternoon of work", true);
}

fn check_running_apps(scenario: &str, launcher_only: bool) {
    use tilo_process_services::time::{Duration, Instant, testing::with_monotonic_time};
    use tilo_ui_base::{motion::note_source, tokens::MotionSource};
    use tilolang_runtime::ResourceRef;

    let mut shell = StagedWindow::staged(
        scenario,
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    let host = shell.instance.host().unwrap();
    let at = ResourceRef::parse_id("session:windows", "so.tilo.device#Windows").unwrap();
    let (mut all, _) = host.runtime().reading(&at).unwrap();
    if launcher_only {
        // Notes, Tasks and Gallery sort with Notes in the middle.
        all["all"].as_array_mut().unwrap().truncate(3);
    }
    let mut few = all.clone();
    few["all"].as_array_mut().unwrap().truncate(1);
    if launcher_only {
        crate::fixtures::set_reading(&host, "session:windows", &few);
        shell.exchange();
    }
    settle(&mut shell);
    let mut now = Instant::now().checked_add(Duration::from_secs(1)).unwrap();
    let readings = if launcher_only {
        [&all, &few]
    } else {
        [&few, &all]
    };
    for windows in readings {
        let before = tiles(&shell.harness.targets(), true);
        let old = with_monotonic_time(now, || shell.harness.render_rgba());
        with_monotonic_time(now, || {
            note_source(MotionSource::Pointer);
            crate::fixtures::set_reading(&host, "session:windows", windows);
        });
        // Deliver the window change and layout without advancing the animation.
        for _ in 0..4 {
            shell.frame_at(now);
        }
        let first = with_monotonic_time(now, || {
            shell.harness.poll_frame().unwrap();
            shell.harness.render_rgba()
        });
        let after = tiles(&shell.harness.targets(), true);
        assert_ne!(before.len(), after.len());
        assert!((before[0].x0 - after[0].x0).abs() > 20.0);
        if launcher_only {
            assert!(matches!((before.len(), after.len()), (2, 4) | (4, 2)));
            for pair in after.windows(2) {
                assert!((pair[1].x0 - pair[0].x1 - 4.0).abs() < 1.0);
            }
        }
        // Even a newly inserted neighbour must leave the old artwork
        // intact on the first frame, including the middle of the run.
        for tile in &before {
            let left = usize_of_f64(tile.center().x - 16.0);
            let top = usize_of_f64(tile.center().y - 16.0);
            let changed = old
                .chunks_exact(1280 * 4)
                .zip(first.chunks_exact(1280 * 4))
                .skip(top)
                .take(32)
                .flat_map(|(a, b)| a.chunks_exact(4).zip(b.chunks_exact(4)).skip(left).take(32))
                .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 32))
                .count();
            assert!(changed < 100, "{changed} pixels jumped at {tile:?}");
        }
        if launcher_only && after.len() == 4 {
            // Tasks joins on the right. Its target is already usable, but
            // the teal face should fill it only as the launcher slides away.
            let slot = after[3];
            let mut teal_at = |ms| {
                let at = now.checked_add(Duration::from_millis(ms)).unwrap();
                shell.frame_at(at);
                assert_eq!(tiles(&shell.harness.targets(), true)[3], slot);
                with_monotonic_time(at, || shell.harness.render_rgba())
                    .chunks_exact(1280 * 4)
                    .take(usize_of_f64(slot.y1))
                    .skip(usize_of_f64(slot.y0))
                    .flat_map(|row| {
                        row.chunks_exact(4)
                            .take(usize_of_f64(slot.x1))
                            .skip(usize_of_f64(slot.x0))
                    })
                    .filter(|pixel| pixel[1].saturating_sub(pixel[0]) > 20)
                    .count()
            };
            let early = teal_at(48);
            let later = teal_at(96);
            assert!(
                early > 0 && later > early.saturating_mul(2),
                "Tasks ink {early} then {later}"
            );
        }
        now = now.checked_add(Duration::from_secs(1)).unwrap();
        shell.frame_at(now);
    }
}

#[test]
fn dock_marks_follow_local_window_groups_without_moving_the_shortcut() {
    use serde_json::json;
    use tilolang_runtime::ResourceRef;

    let mut shell = StagedWindow::staged(
        "the traditional desktop",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    let host = shell.instance.host().expect("desktop");
    let at = ResourceRef::parse_id("session:windows", "so.tilo.device#Windows").unwrap();
    let (mut windows, _) = host.runtime().reading(&at).unwrap();
    let mut tab = windows["all"][0].clone();
    tab["group_key"] = json!("first");
    tab["workspace_key"] = json!("home");
    let mut all = vec![tab.clone()];
    tab["focused"] = json!(false);
    for (key, group) in [
        ("tab", "first"),
        ("remote", "second"),
        ("away", "third"),
        ("p2", "fourth"),
        ("p4", "fifth"),
        ("p5", "sixth"),
    ] {
        tab["key"] = json!(key);
        tab["group_key"] = json!(group);
        tab["elsewhere"] = json!(key == "remote");
        tab["workspace_key"] = json!(if key == "away" { "work" } else { "home" });
        all.push(tab.clone());
    }
    // Keep Chat on the shelf while Notes opens, groups and closes windows.
    let chat = windows["all"][2].clone();
    let mut target = None;
    for (count, expected) in [(4, 1), (5, 2), (6, 3), (7, 3), (4, 1)] {
        windows["all"] = json!([&all[..count], std::slice::from_ref(&chat)].concat());
        crate::fixtures::set_reading(&host, "session:windows", &windows);
        shell.exchange();
        settle(&mut shell);
        let tile = shell
            .accessible()
            .into_iter()
            .filter(|n| n.name.as_deref() == Some("Notes"))
            .filter_map(|n| n.bounds)
            .find(|b| b.y0 > 700.)
            .expect("Notes in the dock");
        assert_eq!(*target.get_or_insert(tile), tile);
        // Count separate strokes in the accent ink below the app artwork.
        let centre = usize_of_f64(f64::midpoint(tile.x0, tile.x1));
        let bottom = usize_of_f64(tile.y1);
        let marks = shell
            .harness
            .render_rgba()
            .chunks_exact(1280 * 4)
            .skip(bottom - 7)
            .take(9)
            .map(|row| {
                let pixels = &row.as_chunks::<4>().0[centre - 10..centre + 10];
                pixels
                    .split(|[r, _, b, _]| b.saturating_sub(*r) < 75)
                    .filter(|span| span.len() >= 2)
                    .count()
            })
            .max();
        assert_eq!(marks, Some(expected), "{count} session tabs");
    }
}

#[test]
fn repeated_dock_presses_visit_each_local_window_once() {
    use serde_json::json;
    use tilolang_runtime::ResourceRef;

    let mut shell = StagedWindow::staged(
        "the traditional desktop",
        (1280, 800),
        tilo_ui_base::Theme::dark(),
    );
    let host = shell.instance.host().expect("desktop");
    let at = ResourceRef::parse_id("session:windows", "so.tilo.device#Windows").unwrap();
    let (mut windows, _) = host.runtime().reading(&at).expect("session windows");
    let sample = windows["all"][0].clone();
    let mut tabs = Vec::new();
    for (key, group) in [
        ("w1", "a"),
        ("w2", "d"),
        ("w3", "b"),
        ("w4", "c"),
        ("w5", "d"),
        ("w6", "e"),
    ] {
        let mut tab = sample.clone();
        tab["key"] = json!(key);
        tab["title"] = json!(format!("Draft {key}"));
        tab["group_key"] = json!(group);
        tab["tab_index"] = json!(i32::from(key == "w2"));
        tab["elsewhere"] = json!(key == "w3");
        tab["workspace_key"] = json!(if key == "w4" { "away" } else { "home" });
        tabs.push(tab);
    }
    for (from, to) in [("w1", "w5"), ("w5", "w6"), ("w6", "w1")] {
        // The session moves the newly focused tab to the front of recency order.
        tabs.sort_by_key(|tab| tab["key"] != from);
        for (index, tab) in tabs.iter_mut().enumerate() {
            tab["focused"] = json!(index == 0);
            tab["recency"] = json!(index + 1);
        }
        windows["all"] = json!(tabs);
        crate::fixtures::set_reading(&host, "session:windows", &windows);
        shell.exchange();
        settle(&mut shell);
        let tile = shell
            .accessible()
            .into_iter()
            .filter(|n| n.name.as_deref() == Some("Notes"))
            .filter_map(|n| n.bounds)
            .find(|b| b.y0 > 700.0)
            .expect("Notes in the dock");
        shell.harness.hover_at(
            f64::midpoint(tile.x0, tile.x1),
            f64::midpoint(tile.y0, tile.y1),
        );
        let expected = format!("Notes\nSwitch to Draft {to}");
        assert!(
            shell.harness.wait_until(
                tilo_process_services::time::Duration::from_secs(3),
                |driver| driver
                    .drawn_tooltip()
                    .is_some_and(|(name, _)| name == expected),
            ),
            "expected {expected:?}, saw {:?}",
            shell.harness.drawn_tooltip(),
        );
        let before = shell.called.calls().len();
        shell.harness.click_at(
            f64::midpoint(tile.x0, tile.x1),
            f64::midpoint(tile.y0, tile.y1),
        );
        shell.exchange();
        assert_eq!(shell.called.calls().len(), before + 1);
        assert_eq!(shell.called.called().1, "focus");
        let target =
            ResourceRef::parse_id(&format!("desktop:tab:{to}"), "so.tilo.session#Window").unwrap();
        shell.called.last_args_acting_on("focus", &target);
        shell.harness.hover_at(3., 3.);
    }
}

/// Moving toward the raised edge of the artwork should leave the wave intact.
/// A sweep at that height can still reach the next app without dipping back.
#[test]
fn a_pointer_can_cross_the_raised_part_of_the_dock() {
    for (scenario, foot) in [
        ("the traditional desktop", true),
        ("the dock on the left", false),
    ] {
        let mut shell = StagedWindow::staged(
            scenario,
            (1280, 800),
            tilo_ui_base::Theme::dark().with_reduce_motion(false),
        );
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        let rest = tiles(&shell.harness.targets(), foot);
        let middle = rest.len() / 2;
        let from = rest[middle].center();
        let to = rest[middle - 1].center();
        shell.harness.hover_at(from.x, from.y);
        settle(&mut shell);
        let grown = tiles(&shell.harness.targets(), foot);
        let peak = grown[middle];
        let raised = |p: Point| {
            if foot {
                Point::new(p.x, peak.y0 + 8.)
            } else {
                Point::new(peak.x1 - 8., p.y)
            }
        };
        assert!(!rest[middle].contains(raised(from)));
        for step in 0..=8 {
            let at = raised(from.lerp(to, f64::from(step) / 8.));
            shell.harness.hover_at(at.x, at.y);
            settle(&mut shell);
            let wave = tiles(&shell.harness.targets(), foot);
            if step == 0 {
                assert_eq!(wave, grown, "{scenario}: the neighbours stay up");
            }
            if step == 8 {
                assert!(
                    grew_in_place(&wave, at) && wave[middle - 1].contains(at),
                    "{scenario}: next icon should meet the pointer at {at:?}: {wave:?}"
                );
            }
        }
        shell.harness.hover_at(4., 4.);
        settle(&mut shell);
        assert_eq!(tiles(&shell.harness.targets(), foot), rest);
        // The same point over a closed dock belongs to the app above it.
        let outside = raised(from);
        shell.harness.hover_at(outside.x, outside.y);
        settle(&mut shell);
        assert_eq!(tiles(&shell.harness.targets(), foot), rest);
    }
}

#[test]
fn editor_resize_handles_grow_their_own_dock_and_cancel_cleanly() {
    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::dark(),
    );
    settle(&mut shell);
    for (bottom, cancel) in [(false, true), (false, false), (true, false)] {
        let targets = shell.harness.targets();
        let before = tiles(&targets, bottom)[0].width();
        let other = tiles(&targets, !bottom)[0].width();
        let grip = targets
            .iter()
            .find_map(|(path, r)| {
                (path.ends_with("/Drawing[0]")
                    && r.width() >= 40.0
                    && r.height() >= 40.0
                    && if bottom {
                        r.y0 > 700.0 && r.x0 > 640.0
                    } else {
                        r.x1 < 100.0 && r.y0 > 400.0
                    })
                .then(|| r.center())
            })
            .expect("a reachable resize handle beside the shortcuts");
        shell.harness.press_and_hold_at(grip.x, grip.y);
        shell.exchange();
        for delta in [5., 10., 15.] {
            if bottom {
                shell.harness.hover_at(grip.x, grip.y - delta);
            } else {
                shell.harness.hover_at(grip.x + delta, grip.y);
            }
            shell.exchange();
        }
        settle(&mut shell);
        let preview = shell.harness.targets();
        assert!(tiles(&preview, bottom)[0].width() > before + 6.0);
        assert!((tiles(&preview, !bottom)[0].width() - other).abs() < 0.5);
        let expected = if cancel {
            shell.harness.key("Escape");
            shell.exchange();
            before
        } else {
            tiles(&preview, bottom)[0].width()
        };
        shell.harness.release_here();
        shell.exchange();
        settle(&mut shell);
        assert!((tiles(&shell.harness.targets(), bottom)[0].width() - expected).abs() < 0.5);
        assert_eq!(shell.shows("Show the dock"), bottom || cancel);
    }
}

#[test]
fn changing_one_docks_size_leaves_the_other_at_its_chosen_size() {
    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::dark(),
    );
    let side = |shell: &StagedWindow| tiles(&shell.harness.targets(), false)[0];
    settle(&mut shell);
    let done_top = |shell: &StagedWindow| {
        shell
            .accessible()
            .into_iter()
            .find(|node| node.name.as_deref() == Some("Done"))
            .and_then(|node| node.bounds)
            .expect("inspector Done")
            .y0
    };
    let top = done_top(&shell);
    let main = dock(&shell)[0];
    let left = side(&shell);
    shell.harness.click_at(left.center().x, left.center().y);
    shell.exchange();
    settle(&mut shell);
    assert!(shell.shows("Remove shortcut"));
    shell.press("Back to dock");
    settle(&mut shell);
    shell.press("Size");
    settle(&mut shell);
    shell.press("Regular");
    settle(&mut shell);
    let smaller = side(&shell).width();
    assert!(smaller < left.width());
    assert!((dock(&shell)[0].width() - main.width()).abs() < 0.5);
    let out = captures();
    std::fs::create_dir_all(&out).expect("captures");
    shell.harness.render_png(&out.join("editor-side-size.png"));
    assert!((done_top(&shell) - top).abs() < 0.5);
    shell.press("Items");
    settle(&mut shell);
    assert!((done_top(&shell) - top).abs() < 0.5);
    assert!(shell.shows("Remove dock"));
    shell.press("Size");
    settle(&mut shell);

    shell.harness.click_at(main.center().x, main.center().y);
    shell.exchange();
    settle(&mut shell);
    shell.press("Back to dock");
    settle(&mut shell);
    shell.press("Small");
    settle(&mut shell);
    assert!(dock(&shell)[0].width() < main.width());
    assert!((side(&shell).width() - smaller).abs() < 0.5);
    shell.press("Done");
    settle(&mut shell);
    assert!((side(&shell).width() - smaller).abs() < 0.5);
}

#[test]
fn a_short_phone_can_move_and_unpin_a_shortcut_without_scrolling() {
    let mut shell = StagedWindow::staged(
        "editing a dock shortcut",
        (320, 568),
        tilo_ui_base::Theme::dark(),
    );
    settle(&mut shell);
    shell.tap("Move earlier");
    settle(&mut shell);
    assert!(shell.shows("1 / 3"), "{:?}", shell.said());
    shell.tap("Dot");
    settle(&mut shell);
    assert!(shell.shows("Mail, new activity"));
    shell.tap("To bottom dock");
    settle(&mut shell);
    assert!(
        shell.shows("3 / 3") && shell.shows("Mail, new activity"),
        "{:?}",
        shell.said()
    );
    shell.tap("Remove shortcut");
    settle(&mut shell);
    assert!(!shell.shows("Mail, new activity") && !shell.shows("Back to dock"));
    assert!(
        shell.shows("Notes") && shell.shows("Files"),
        "{:?}",
        shell.said()
    );
}

#[test]
fn shortcut_badge_follows_the_item_and_keeps_the_unread_count() {
    let mut shell = StagedWindow::staged(
        "editing a dock shortcut",
        (1280, 800),
        tilo_ui_base::Theme::light(),
    );
    settle(&mut shell);
    assert!(shell.shows("Mail, 12 new"), "{:?}", shell.said());
    shell.press("Dot");
    settle(&mut shell);
    assert!(shell.shows("Mail, new activity"), "{:?}", shell.said());
    assert!(!shell.shows("Mail, 12 new"));
    shell.press("Move later");
    settle(&mut shell);
    assert!(shell.shows("3 / 3") && shell.shows("Mail, new activity"));
    shell.press("Off");
    settle(&mut shell);
    assert!(!shell.shows("Mail, new activity") && !shell.shows("Mail, 12 new"));
    shell.press("Count");
    settle(&mut shell);
    assert!(shell.shows("Mail, 12 new"), "{:?}", shell.said());
}

#[test]
fn preview_returns_to_the_moved_shortcut_on_its_own_dock() {
    let mut shell = StagedWindow::staged(
        "editing a dock shortcut",
        (1280, 800),
        tilo_ui_base::Theme::dark(),
    );
    settle(&mut shell);
    assert!(shell.shows("2 / 3"), "{:?}", shell.said());
    shell.press("Move later");
    settle(&mut shell);
    assert!(shell.shows("3 / 3"), "{:?}", shell.said());
    shell.press("Preview");
    settle(&mut shell);
    assert!(!shell.shows("Move earlier"));
    shell.press("Edit desktop");
    settle(&mut shell);
    assert!(shell.shows("3 / 3"), "{:?}", shell.said());
    shell.press("Move earlier");
    settle(&mut shell);
    assert!(shell.shows("2 / 3"), "{:?}", shell.said());
}

#[test]
fn the_size_panel_previews_neighbours_and_keeps_the_tapped_app_raised() {
    use tilo_process_services::time::{Duration, Instant, testing::with_monotonic_time};
    use tilo_ui_base::a11y::Role;

    fn collect(widget: &dyn tilo_ui_base::Widget, lane: Rect, faces: &mut Vec<Rect>) {
        let rect = widget.get_rect();
        if widget.name() == "Magnify" && lane.contains(rect.center()) {
            faces.push(Rect::from_center_size(
                rect.center(),
                rect.size() * widget.magnification(),
            ));
        }
        for child in widget.children() {
            collect(child, lane, faces);
        }
    }

    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    settle(&mut shell);
    shell.press("Size");
    settle(&mut shell);
    let original = dock(&shell);
    let bounds = |shell: &StagedWindow, role, name: &str| {
        let snapshot = shell.harness.inspection();
        let [x, y, w, h] = snapshot
            .root
            .nodes()
            .into_iter()
            .find(|node| {
                node.semantics
                    .as_ref()
                    .is_some_and(|a| a.role == role && a.name.as_deref() == Some(name))
            })
            .unwrap_or_else(|| panic!("missing {name}: {:?}", shell.said()))
            .rect;
        Rect::new(x, y, x + w, y + h)
    };
    let lane = bounds(&shell, Role::Image, "Magnification preview");
    let slider = bounds(&shell, Role::Slider, "Magnification");
    let sample = |shell: &StagedWindow| {
        let mut faces = Vec::new();
        collect(shell.harness.root_widget(), lane, &mut faces);
        faces.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        assert_eq!(faces.len(), original.len(), "{faces:?}");
        assert!(faces.windows(2).all(|pair| pair[0].x1 <= pair[1].x0));
        faces
    };
    let check = |shell: &StagedWindow, peak: usize| {
        let faces = sample(shell);
        let neighbour = if peak == 0 { 1 } else { peak - 1 };
        let distant = if peak == 0 { 4 } else { 0 };
        assert!(faces[peak].width() > faces[neighbour].width());
        assert!(faces[neighbour].width() > faces[distant].width());
        assert_eq!(bounds(shell, Role::Slider, "Magnification"), slider);
        assert_eq!(dock(shell), original);
        faces
    };
    let first = check(&shell, 2)[0].center();
    shell.harness.hover_at(first.x, first.y);
    shell.exchange();
    settle(&mut shell);
    let last = check(&shell, 0)[4].center();
    shell.harness.tap_at(last.x, last.y);
    shell.exchange();
    shell.harness.hover_at(slider.center().x, slider.center().y);
    shell.exchange();
    settle(&mut shell);
    let normal = check(&shell, 4);
    // At the top of the slider the live shelf concentrates the wave on one tile.
    shell
        .harness
        .click_at(slider.x0 + slider.width() * 0.81, slider.center().y);
    shell.exchange();
    settle(&mut shell);
    let raised = sample(&shell);
    assert!(raised[4].width() > normal[4].width(), "{raised:?}");
    assert!(
        (raised[3].width() - raised[0].width()).abs() <= 1.0,
        "{raised:?}"
    );
    assert_eq!(dock(&shell), original);

    // After crossing the row, both icons should be in flight on the same frame.
    let now = Instant::now();
    with_monotonic_time(now, || shell.harness.hover_at(first.x, first.y));
    // Flush the hover binding without waiting for the spring to settle.
    for _ in 0..4 {
        shell.frame_at(now);
    }
    shell.frame_at(now + Duration::from_millis(32));
    let moving = sample(&shell);
    for i in [0, 4] {
        assert!(
            moving[i].width() > raised[0].width() && moving[i].width() < raised[4].width(),
            "{moving:?}"
        );
    }
    assert_eq!(bounds(&shell, Role::Slider, "Magnification"), slider);
    assert_eq!(dock(&shell), original);
}

#[test]
fn the_dock_inspector_switches_pages_and_edits_the_live_run() {
    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::light().with_reduce_motion(false),
    );
    settle(&mut shell);
    let out = captures();
    std::fs::create_dir_all(&out).expect("captures");
    let original = dock(&shell);
    assert_eq!(original.len(), 5);
    for (page, control) in [("Size", "Magnification"), ("Items", "Pinned items")] {
        shell.press(page);
        settle(&mut shell);
        assert!(shell.shows(control), "{page}: {:?}", shell.said());
        assert_eq!(dock(&shell), original, "inspecting leaves the dock alone");
        shell
            .harness
            .render_png(&out.join(format!("editor-{}.png", page.to_lowercase())));
    }
    shell.press("Preview");
    settle(&mut shell);
    assert!(editor_grip(shell.harness.root_widget(), true).is_none());
    assert!(!shell.shows("Pinned items"));
    assert_eq!(dock(&shell).len(), original.len());
    shell.harness.render_png(&out.join("editor-preview.png"));
    shell.press("Edit desktop");
    settle(&mut shell);
    assert!(editor_grip(shell.harness.root_widget(), true).is_some());
    assert!(shell.shows("Pinned items"));
    shell.press("Remove");
    settle(&mut shell);
    let edited = dock(&shell);
    assert_eq!(
        edited.len() + 1,
        original.len(),
        "the shortcut left the live dock"
    );
    shell.press("Style");
    settle(&mut shell);
    assert!(shell.shows("Dock edge"));
    assert_eq!(dock(&shell), edited);
    shell.press("Done");
    settle(&mut shell);
    assert_eq!(dock(&shell).len(), edited.len());
}

#[test]
fn shortcut_picker_keeps_choices_in_place_and_edits_only_the_selected_dock() {
    let mut shell = StagedWindow::staged(
        "choosing dock shortcuts",
        (1280, 800),
        tilo_ui_base::Theme::light(),
    );
    settle(&mut shell);
    let original = dock(&shell).len();
    assert_eq!(original, 3);
    // The same point must remove the item even after a second addition
    // and a trip through full-size preview.
    let chat = shell
        .accessible()
        .into_iter()
        .find(|node| node.name.as_deref() == Some("Chat"))
        .and_then(|node| node.bounds)
        .expect("Chat in the picker");
    shell.press("Chat");
    settle(&mut shell);
    assert_eq!(dock(&shell).len(), original + 1);
    shell.press("Settings");
    settle(&mut shell);
    assert_eq!(dock(&shell).len(), original + 2);
    shell.press("Preview");
    settle(&mut shell);
    assert!(!shell.shows("Back to dock"));
    shell.press("Edit desktop");
    settle(&mut shell);
    assert!(shell.shows("Back to dock"));
    shell.harness.click_at(
        f64::midpoint(chat.x0, chat.x1),
        f64::midpoint(chat.y0, chat.y1),
    );
    shell.exchange();
    settle(&mut shell);
    assert_eq!(dock(&shell).len(), original + 1);
    shell.press("Back to dock");
    settle(&mut shell);
    assert!(shell.shows("Pinned items"));

    let mut shell = StagedWindow::staged(
        "editing the desktop",
        (1280, 800),
        tilo_ui_base::Theme::dark(),
    );
    settle(&mut shell);
    let main = dock(&shell);
    let side = tiles(&shell.harness.targets(), false);
    let launcher = side[0].center();
    shell.harness.click_at(launcher.x, launcher.y);
    shell.exchange();
    settle(&mut shell);
    for control in ["Back to dock", "Items", "Add shortcut", "Settings"] {
        shell.press(control);
        settle(&mut shell);
    }
    assert_eq!(tiles(&shell.harness.targets(), false).len(), side.len() + 1);
    assert_eq!(dock(&shell), main);
}

// The compact dock can extend past the desktop capture's 800-pixel edge.
fn compact_faces(targets: &HashMap<String, Rect>) -> Vec<Rect> {
    targets
        .iter()
        .filter(|(path, _)| {
            path.rsplit('/')
                .next()
                .is_some_and(|part| part.starts_with("Magnify["))
        })
        .map(|(_, rect)| *rect)
        .collect()
}

#[test]
fn compact_picker_leaves_room_for_a_full_size_shelf_as_tiles_are_added() {
    let mut shell = StagedWindow::staged(
        "choosing dock shortcuts",
        (320, 568),
        tilo_ui_base::Theme::dark().with_reduce_motion(true),
    );
    shell
        .harness
        .set_interaction_environment(tilo_ui_base::interaction::InteractionEnvironment::TOUCH);
    shell.harness.relayout();
    settle(&mut shell);
    for count in [3, 4] {
        let targets = shell.harness.targets();
        let panel = visible_inspector(&targets);
        let faces = compact_faces(&targets);
        assert_eq!(faces.len(), count);
        for face in faces {
            assert!(panel.y1 + 8.0 <= face.y0, "{panel:?} covers {face:?}");
        }
        let settings = shell
            .accessible()
            .into_iter()
            .filter(|node| node.name.as_deref() == Some("Settings"))
            .filter_map(|node| node.bounds)
            // Once pinned, the dock itself has a Settings button too.
            .find(|bounds| (panel.y0..panel.y1).contains(&bounds.y0))
            .expect("Settings in the second row");
        assert!(
            settings.y1 < panel.y1,
            "{settings:?} extends past {panel:?}"
        );
        if count == 3 {
            // Touch the label end of the second row without scrolling.
            shell
                .harness
                .tap_at(f64::midpoint(settings.x0, settings.x1), settings.y1 - 4.0);
            shell.exchange();
            settle(&mut shell);
        }
    }
}

#[test]
fn shortcut_picker_filters_the_installed_apps_without_losing_the_live_selection() {
    let mut shell = StagedWindow::staged(
        "filtering dock shortcuts",
        (390, 844),
        tilo_ui_base::Theme::dark(),
    );
    settle(&mut shell);
    let before = compact_faces(&shell.harness.targets()).len();
    assert_eq!(before, 2);
    shell.press_field("Filter apps");
    shell.harness.type_text("CaL");
    shell.exchange();
    settle(&mut shell);
    assert!(
        shell.shows("Calendar") && shell.shows("Calculator"),
        "{:?}",
        shell.said()
    );
    assert!(!shell.shows("Photos"));
    shell.press("Calendar");
    settle(&mut shell);
    assert_eq!(compact_faces(&shell.harness.targets()).len(), before + 1);
    assert!(!shell.shows("Photos"));
    shell.press("Clear filter");
    settle(&mut shell);
    assert!(shell.shows("Photos"));
    shell.press_field("Filter apps");
    shell.harness.type_text("nomatch");
    shell.exchange();
    settle(&mut shell);
    assert!(shell.shows("No matching apps"), "{:?}", shell.said());
    shell.harness.key("Escape");
    shell.exchange();
    settle(&mut shell);
    assert!(
        shell.shows("Back to dock") && shell.shows("Calculator"),
        "{:?}",
        shell.said()
    );
    assert_eq!(compact_faces(&shell.harness.targets()).len(), before + 1);
}

#[test]
fn a_clipped_running_app_rises_from_the_same_edge_as_the_pins() {
    let mut shell = StagedWindow::staged(
        "the macos preset",
        (248, 720),
        tilo_ui_base::Theme::dark().with_reduce_motion(false),
    );
    shell.harness.hover_at(3.0, 3.0);
    settle(&mut shell);
    let rest = tiles(&shell.harness.targets(), true);
    let tasks = rest.last().expect("running shortcut");
    assert!(tasks.x1 > 248.0, "expected a clipped shortcut: {rest:?}");
    let at = Point::new(tasks.x0 + 6.0, tasks.center().y);
    shell.harness.hover_at(at.x, at.y);
    assert!(shell.harness.wait_until(
        tilo_process_services::time::Duration::from_secs(3),
        |driver| {
            driver
                .drawn_tooltip()
                .is_some_and(|(name, _)| name == "Tasks")
                && tiles(&driver.targets(), true)
                    .last()
                    .is_some_and(|tile| tile.x1 <= 248.0)
        },
    ));
    settle(&mut shell);
    let raised = tiles(&shell.harness.targets(), true);
    let shown = raised.last().expect("revealed shortcut");
    assert!(
        shown.contains(at) && shown.width() > tasks.width(),
        "{raised:?}"
    );
    assert!(
        raised.iter().all(|tile| (tile.y1 - tasks.y1).abs() <= 1.0),
        "{rest:?} -> {raised:?}"
    );
}
