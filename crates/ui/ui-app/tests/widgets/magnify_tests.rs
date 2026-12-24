//! A dock item that magnifies under the pointer: the item under it is larger than its
//! neighbours, those than the items further off, and leaving settles every one back.

use std::cell::*;
use std::collections::*;
use std::path::*;
use std::rc::*;
use std::sync::atomic::*;
use std::sync::*;
use std::time::*;
use tilo_ui_app::app::driver::Driver;
use tilo_ui_app::headless::*;
use tilo_ui_app::kurbo::*;
use tilo_ui_app::testing::*;
use tilo_ui_app::vello::*;
use tilo_ui_app::widget::*;
use tilo_ui_base::a11y::*;
use tilo_ui_base::component::*;
use tilo_ui_base::i18n::*;
use tilo_ui_base::icons::*;
use tilo_ui_base::interaction::*;
use tilo_ui_base::paint::*;
use tilo_ui_base::presence::*;
use tilo_ui_base::synthetic_input::*;
use tilo_ui_base::text_selection::*;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::*;
use tilo_ui_base::widget::*;
use tilo_ui_window_widgets::{
    ChromeBody, ChromeEdge, ChromeProps, ChromeShape, Magnify, MagnifyProps,
};
use winit::event::*;
use winit::keyboard::*;
/// A row of `count` tile buttons, each in a `Magnify` of `zoom` and a container between them, as
/// the dock draws them: a view call around the button is a wrapper, and the scale reaches the
/// button through it.
fn dock(zoom: f64, count: usize) -> Row {
    scaled_dock(zoom, count, None)
}

fn scaled_dock(zoom: f64, count: usize, scale: Option<f64>) -> Row {
    let mut row = Row::new().with_rhythm(Rhythm::Sibling).with_id("dock");
    for index in 0..count {
        let tile = Button::icon_only(
            &format!("t{index}"),
            tilo_ui_base::icons::Icon::X,
            &format!("Tile {index}"),
        );
        let mut wrapper = Container::new().hug().with_id(format!("p{index}"));
        wrapper.set_child(Box::new(tile));
        row = row.push(Box::new(Magnify::from_props(
            &format!("m{index}"),
            MagnifyProps {
                growth: None,
                active: false,
                keep: None,
                destination: None,
                preview: None,
                scale,
                tile: scale.map(|_| format!("app-{index}")),
                zoom,
                axis: None,
                body: Some(Box::new(wrapper)),
            },
        )));
    }
    row
}

fn driver_with(zoom: f64, theme: Theme) -> Driver {
    let mut driver = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(dock(zoom, 5)),
        (600, 140),
        theme,
    );
    driver.relayout();
    driver
}

/// Run frames until the motion stops, recording each size the tile under the pointer took.
fn settle(driver: &mut Driver, along: &mut Vec<f64>) -> bool {
    driver.wait_until(Duration::from_secs(3), |driver| {
        if let Some(rect) = driver.targets().get("t2") {
            let height = rect.height();
            if along.last().is_none_or(|last| (last - height).abs() > 0.01) {
                along.push(height);
            }
        }
        driver.next_frame().is_none()
    })
}

fn divided_shelf(zoom: f64) -> Driver {
    use tilo_ui_app::widget::arrange::{Align, Distribute, Row as Shelf};

    let tile = |name: &str| {
        Box::new(Magnify::from_props(
            name,
            MagnifyProps {
                scale: Some(1.5),
                zoom,
                tile: Some(name.to_owned()),
                body: Some(Box::new(Button::icon_only(name, Icon::Folder, name))),
                ..Default::default()
            },
        ))
    };
    let row = Shelf::row()
        .gap(Rhythm::Tight)
        .align(Align::End)
        .push(tile("music"))
        .push(tile("files"))
        .push(Box::new(Button::icon_only("grip", Icon::X, "Resize dock")))
        .push(tile("tasks"))
        .push(tile("notes"));
    let strip = Scrollable::from_props(
        "strip",
        ScrollProps {
            across: true,
            strip: true,
            content: Some(Box::new(row)),
            ..Default::default()
        },
    );
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        Shelf::row()
            .fill_width()
            .distribute(Distribute::Center)
            .align(Align::End)
            .push(Box::new(bottom_shelf(Box::new(strip)))),
        (600, 230),
        Theme::light().with_reduce_motion(false),
    );
    driver.relayout();
    driver
}

#[test]
fn the_outer_shortcuts_hold_the_shelf_steady_across_the_grip() {
    for zoom in [0.5, 0.65, 0.95] {
        let mut driver = divided_shelf(zoom);
        driver.hover_at(0.0, 0.0);
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.targets();
        let start = rest["files"].center();
        let end = rest["tasks"].center();
        let widths = (0..=10)
            .map(|step| {
                let at = start.lerp(end, f64::from(step) / 10.0);
                driver.hover_at(at.x, at.y);
                assert!(settle(&mut driver, &mut Vec::new()));
                let frame = driver.targets();
                frame["notes"].x1 - frame["music"].x0
            })
            .collect::<Vec<_>>();
        let low = widths.iter().copied().fold(f64::INFINITY, f64::min);
        let high = widths.iter().copied().fold(0.0, f64::max);
        assert!(high - low <= 2.0, "{zoom}: {widths:?}");
    }
}

#[test]
fn the_resize_handle_keeps_its_hit_area_and_the_wave_crosses_without_a_dip() {
    let mut driver = divided_shelf(1.5);
    driver.hover_at(0.0, 0.0);
    assert!(settle(&mut driver, &mut Vec::new()));
    let rest = driver.targets();
    let start = rest["files"].center();
    let end = rest["tasks"].center();
    let mut peak = 0.0;
    for step in (0..=10).chain((0..10).rev()) {
        let at = start.lerp(end, f64::from(step) / 10.0);
        driver.hover_at(at.x, at.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let frame = driver.targets();
        let width = frame["tasks"].x1 - frame["files"].x0;
        if peak == 0.0 {
            peak = width;
            assert!(frame["files"].height() > rest["files"].height() * 2.0);
        }
        assert!(
            (width - peak).abs() <= 2.0,
            "step {step}: {width} vs {peak}"
        );
        assert!((frame["grip"].width() - rest["grip"].width()).abs() <= 1.0);
        if step == 5 {
            assert!(frame["grip"].contains(at));
        }
    }
}

#[test]
fn a_short_control_names_itself_above_the_raised_dock() {
    let mut driver = divided_shelf(0.65);
    let rest = driver.targets();
    let grip = rest["grip"];
    driver.hover_at(grip.center().x, grip.center().y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let tiles = driver.targets();
    let (name, chip) = driver.drawn_tooltip().expect("resize caption");
    assert_eq!(name, "Resize dock");
    for key in ["files", "tasks"] {
        assert!(tiles[key].height() > rest[key].height());
        assert!(chip.y1 <= tiles[key].y0, "{chip:?} over {:?}", tiles[key]);
    }
    assert!(tiles["grip"].x0 <= chip.center().x && chip.center().x <= tiles["grip"].x1);
}

fn centered_shelf(zoom: f64) -> Driver {
    use tilo_ui_app::widget::arrange::{Align, Distribute, Row as Shelf};

    let row = scaled_dock(zoom, 6, Some(1.4))
        .no_wrap()
        .with_align_items(taffy::AlignItems::FlexEnd);
    let root = Shelf::row()
        .fill_width()
        .distribute(Distribute::Center)
        .align(Align::End)
        .push(Box::new(bottom_shelf(Box::new(row))));
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        root,
        (760, 240),
        Theme::dark().with_reduce_motion(false),
    );
    driver.relayout();
    driver.hover_at(4.0, 4.0);
    assert!(settle(&mut driver, &mut Vec::new()));
    driver
}

#[test]
fn a_moving_wave_hands_off_the_lift_on_the_same_frame() {
    use tilo_process_services::time::testing::with_monotonic_time;

    for hz in [60, 120] {
        let mut driver = centered_shelf(1.5);
        let rest = driver.targets();
        let start = rest["t1"].center();
        let end = rest["t4"].center();
        driver.hover_at(start.x, start.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let now = Instant::now();
        let steps = hz * 3 / 10;
        let mut outward = Vec::new();
        for (frame, step) in (0..=steps).chain((0..steps).rev()).enumerate() {
            let point = start.lerp(end, f64::from(step) / f64::from(steps));
            let elapsed = Duration::from_secs_f64(frame as f64 / f64::from(hz));
            let tiles = with_monotonic_time(now + elapsed, || {
                driver.hover_at(point.x, point.y);
                driver.poll_frame().unwrap();
                driver.targets()
            });
            let span = tiles["t5"].x1 - tiles["t0"].x0;
            let sizes = ["t1", "t2", "t3", "t4"].map(|key| tiles[key].width());
            if frame == 0 {
                assert!(sizes[0] > 2.0 * rest["t1"].width());
            } else {
                let (first, _): &(f64, [f64; 4]) = &outward[0];
                assert!(
                    (span - first).abs() <= 2.0,
                    "{hz} Hz frame {frame}: {span} vs {first}"
                );
            }
            if step as usize == frame {
                outward.push((span, sizes));
            } else {
                for (size, earlier) in sizes.into_iter().zip(outward[step as usize].1) {
                    assert!(
                        (size - earlier).abs() <= 2.0,
                        "{hz} Hz frame {frame}: {size} vs {earlier}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_sweep_between_shortcuts_keeps_the_shelf_length_steady() {
    for zoom in [0.65, 0.95, 1.5] {
        let mut driver = centered_shelf(zoom);
        let rest = driver.targets();
        let start = rest["t2"].center();
        let end = rest["t3"].center();
        let mut shortest = f64::INFINITY;
        let mut longest = 0.0_f64;
        for step in 0..=12 {
            let point = start.lerp(end, f64::from(step) / 12.0);
            driver.hover_at(point.x, point.y);
            assert!(settle(&mut driver, &mut Vec::new()));
            let tiles = driver.targets();
            if step == 0 {
                assert!(
                    tiles["t2"].height() >= rest["t2"].height() * (1.0 + zoom) - 2.0,
                    "zoom {zoom}: {:?} to {:?}",
                    rest["t2"],
                    tiles["t2"]
                );
            }
            let span = tiles["t5"].x1 - tiles["t0"].x0;
            shortest = shortest.min(span);
            longest = longest.max(span);
        }
        assert!(
            longest - shortest <= 2.0,
            "zoom {zoom}: {shortest}..{longest}"
        );
    }
}

#[test]
fn a_resized_dock_keeps_its_new_size_after_hover() {
    let original = driver_with(0.0, Theme::dark()).targets()["t2"].height();
    let mut driver = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(scaled_dock(0.5, 5, Some(1.4))),
        (600, 140),
        Theme::dark(),
    );
    driver.relayout();
    let rest = driver.targets()["t2"];
    assert!(rest.height() > original + 4.0);
    let centre = rest.center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!(driver.targets()["t2"].height() > rest.height() + 4.0);
    driver.hover_at(590.0, 130.0);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!((driver.targets()["t2"].height() - rest.height()).abs() < 0.5);
}

#[test]
fn the_item_under_the_pointer_grows_more_than_its_neighbours() {
    for theme in [Theme::dark(), Theme::light()] {
        let mut driver = driver_with(0.6, theme);
        let rest = driver.targets().clone();
        for name in ["t0", "t1", "t2", "t3", "t4"] {
            assert!(
                (rest[&name.to_owned()].height() - rest["t2"].height()).abs() < 0.5,
                "{name} stands at the dock's rest size: {rest:?}"
            );
        }
        let centre = rest["t2"].center();
        driver.hover_at(centre.x, centre.y);
        let mut along = Vec::new();
        assert!(settle(&mut driver, &mut along), "the growth settles");
        let grown = driver.targets();
        let height = |name: &str| {
            grown
                .get(name)
                .map_or(0.0, tilo_ui_app::kurbo::Rect::height)
        };
        let (near, neighbour, far) = (height("t2"), height("t1"), height("t0"));
        assert!(
            near > neighbour + 2.0 && neighbour > far + 1.0,
            "the item grows most, its neighbour less, the one beyond least: {grown:?}"
        );
        assert!(
            along
                .iter()
                .any(|step| *step > rest["t2"].height() + 1.0 && *step < near - 1.0),
            "it grows through the frames between, not in one jump: {along:?}"
        );
    }
}

fn bottom_shelf(body: Box<dyn tilo_ui_base::widget::Widget>) -> ChromeBody {
    ChromeBody::from_props(
        "dock",
        ChromeProps {
            name: Some("Dock".to_owned()),
            shape: Some(ChromeShape::Rounded),
            edge: Some(ChromeEdge::Bottom),
            material: None,
            over: None,
            reserve: true,
            bare: false,
            selected: false,
            body: Some(body),
        },
    )
}

fn shelf_driver(theme: Theme) -> Driver {
    let chrome = bottom_shelf(Box::new(scaled_dock(0.65, 5, Some(1.2))));
    let mut driver = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(chrome),
        (600, 140),
        theme,
    );
    driver.relayout();
    driver
}

#[test]
fn the_reserved_edge_lifts_names_and_opens_only_the_matching_shortcut() {
    use tilo_ui_window_widgets::magnify::MagnifyAxis;
    for edge in [
        ChromeEdge::Bottom,
        ChromeEdge::Top,
        ChromeEdge::Leading,
        ChromeEdge::Trailing,
    ] {
        let side = matches!(edge, ChromeEdge::Leading | ChromeEdge::Trailing);
        let clicks = Rc::new(Cell::new(None));
        let tile = |i| {
            let clicked = clicks.clone();
            let face = Button::icon_only(&format!("t{i}"), Icon::X, &format!("Tile {i}"))
                .on_click(move || clicked.set(Some(i)));
            Box::new(Magnify::from_props(
                &format!("m{i}"),
                MagnifyProps {
                    axis: side.then_some(MagnifyAxis::Vertical),
                    zoom: 0.55,
                    tile: Some(format!("app-{i}")),
                    body: Some(Box::new(face)),
                    ..Default::default()
                },
            ))
        };
        let row: Element = if side {
            Box::new(
                Column::new()
                    .with_no_padding()
                    .push(tile(0))
                    .push(tile(1))
                    .push(tile(2)),
            )
        } else {
            Box::new(
                Row::new()
                    .no_wrap()
                    .push(tile(0))
                    .push(tile(1))
                    .push(tile(2)),
            )
        };
        let lane = Scrollable::from_props(
            "strip",
            ScrollProps {
                strip: true,
                across: !side,
                content: Some(row),
                ..Default::default()
            },
        );
        let chrome = ChromeBody::from_props(
            "shelf",
            ChromeProps {
                edge: Some(edge),
                shape: Some(ChromeShape::Rounded),
                reserve: true,
                body: Some(Box::new(lane)),
                ..Default::default()
            },
        );
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(
                Row::new()
                    .with_padding(10., 10.)
                    .with_align_items(taffy::AlignItems::Center)
                    .push(Box::new(chrome)),
            ),
            (440, 440),
            if side { Theme::light() } else { Theme::dark() }.with_reduce_motion(false),
        );
        driver.relayout();
        let tiles = driver.targets();
        let shelf = tiles["shelf"];
        let rest = tiles["t1"];
        let at = |outset| match edge {
            ChromeEdge::Bottom => Point::new(rest.center().x, shelf.y1 + outset),
            ChromeEdge::Top => Point::new(rest.center().x, shelf.y0 - outset),
            ChromeEdge::Leading => Point::new(shelf.x0 - outset, rest.center().y),
            ChromeEdge::Trailing => Point::new(shelf.x1 + outset, rest.center().y),
        };
        let point = at(9.);
        driver.hover_at(point.x, point.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert!(
            driver.targets()["t1"].width() > rest.width() + 1.,
            "{edge:?} {shelf:?} {rest:?} {point:?} {:?}",
            driver.targets()
        );
        assert_eq!(
            driver.drawn_tooltip().map(|(name, _)| name),
            Some("Tile 1"),
            "{edge:?}"
        );
        let current = driver.targets()["t1"];
        let next = driver.targets()["t2"];
        let gap = if side {
            Point::new(point.x, f64::midpoint(current.y1, next.y0))
        } else {
            Point::new(f64::midpoint(current.x1, next.x0), point.y)
        };
        driver.hover_at(gap.x, gap.y);
        assert_eq!(
            driver.drawn_tooltip().map(|(name, _)| name),
            Some("Tile 1"),
            "{edge:?} gap"
        );
        driver.hover_at(point.x, point.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        driver.press_and_hold_at(point.x, point.y);
        driver.release_here();
        assert_eq!(clicks.take(), Some(1), "{edge:?}");
        let beyond = at(11.);
        driver.press_and_hold_at(beyond.x, beyond.y);
        driver.release_here();
        assert_eq!(clicks.take(), None, "{edge:?}");
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(driver.targets()["t1"], rest, "{edge:?}");
    }
}

#[test]
fn keyboard_focus_moves_the_wave_until_the_pointer_moves_again() {
    for reduced in [false, true] {
        let theme = if reduced {
            Theme::light()
        } else {
            Theme::dark()
        };
        let mut driver = shelf_driver(theme.with_reduce_motion(reduced));
        let rest = driver.targets()["t2"];
        let parked = driver.targets()["t4"].center();
        driver.hover_at(parked.x, parked.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        for _ in 0..3 {
            assert!(driver.tab(false).is_some());
        }
        let mut heights = Vec::new();
        assert!(settle(&mut driver, &mut heights));
        let tiles = driver.targets();
        if reduced {
            assert_eq!(tiles["t2"], rest);
        } else {
            assert!(tiles["t2"].height() > tiles["t1"].height(), "{tiles:?}");
            assert!(tiles["t1"].height() > tiles["t0"].height());
            assert!(tiles["t3"].height() > tiles["t4"].height());
            assert!(heights.len() > 1, "the wave should animate");
        }
        let focus = driver.focused();
        driver.hover_at(parked.x - 1.0, parked.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(driver.focused(), focus);
        assert!(tilo_ui_base::focus_visible::shown());
        if !reduced {
            assert!(driver.targets()["t4"].height() > driver.targets()["t2"].height());
        }
    }
}

#[test]
fn keyboard_launch_moves_only_the_painted_tile_and_returns_to_rest() {
    use tilo_process_services::time::testing::with_monotonic_time;

    for (theme, reduced) in [(Theme::dark(), false), (Theme::light(), true)] {
        let launches = Rc::new(Cell::new(0));
        let count = launches.clone();
        let button = Button::icon_only("files", Icon::Folder, "Files")
            .on_click(move || count.set(count.get() + 1));
        let mut wrapper = Container::new().hug();
        wrapper.set_child(Box::new(button));
        let item = Magnify::from_props(
            "item",
            MagnifyProps {
                tile: Some("folder".into()),
                body: Some(Box::new(wrapper)),
                ..Default::default()
            },
        );
        let mut driver = Driver::for_root(
            tilo_ui_app::State::new(),
            Row::new().push(Box::new(item)),
            (240, 100),
            theme.with_reduce_motion(reduced),
        );
        driver.hover_at(220., 80.);
        assert!(driver.tab(false).is_some());
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.render_rgba();
        let target = driver.targets()["files"];
        let start = Instant::now();
        with_monotonic_time(start, || driver.key("Enter"));
        assert_eq!(launches.get(), 1);
        for ms in [40, 500] {
            with_monotonic_time(start + Duration::from_millis(ms), || {
                driver.poll_frame().unwrap();
                assert_eq!(driver.targets()["files"], target);
                assert_eq!(driver.render_rgba() != rest, !reduced && ms == 40);
            });
        }
    }
}

#[test]
fn jumping_to_a_displaced_shortcut_keeps_it_under_the_pointer() {
    use tilo_process_services::time::testing::with_monotonic_time;
    use tilo_ui_app::widget::arrange::{Align, Distribute, Row as Shelf};
    use tilo_ui_app::widget::{ButtonRole, ControlSize};

    for zoom in [0.65, 1.5] {
        let clicked = Rc::new(Cell::new(None));
        let mut row = Shelf::row().gap(Rhythm::Tight).align(Align::End);
        for index in 0..6 {
            let key = format!("app-{index}");
            let hit = Rc::clone(&clicked);
            let tile = Button::icon_only(&format!("t{index}"), Icon::X, &key)
                .role(ButtonRole::Tile)
                .control_size(ControlSize::Large)
                .on_click(move || hit.set(Some(index)));
            row = row.push(Box::new(Magnify::from_props(
                &key,
                MagnifyProps {
                    growth: None,
                    active: false,
                    keep: None,
                    destination: None,
                    preview: None,
                    scale: Some(1.4),
                    tile: Some(key.clone()),
                    zoom,
                    axis: None,
                    body: Some(Box::new(tile)),
                },
            )));
        }
        let chrome = bottom_shelf(Box::new(row));
        let root = Shelf::row()
            .fill_width()
            .distribute(Distribute::Center)
            .align(Align::End)
            .push(Box::new(chrome));

        let mut driver = Driver::for_root(
            tilo_ui_app::State::new(),
            root,
            (760, 240),
            Theme::dark().with_reduce_motion(false),
        );
        driver.relayout();
        driver.hover_at(4.0, 4.0);
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.targets()["t2"].height();
        for name in ["t2", "t4", "t1", "t3"] {
            let point = driver.targets()[name].center();
            driver.hover_at(point.x, point.y);
            assert!(settle(&mut driver, &mut Vec::new()));
            let hit = driver.targets()[name];
            assert!(
                hit.contains(point),
                "{name} moved away from {point:?} to {hit:?} at {zoom}"
            );
            assert!(
                hit.height() >= rest * (1.0 + zoom) - 2.0,
                "{name} stopped at {hit:?} at {zoom}"
            );
        }

        // The outside of the displaced face can be beyond the centre
        // of another resting shortcut. Keep the actual hit throughout
        // the approach and through the click in both directions.
        for (index, direction, returning) in [
            (4, 1.0, false),
            (2, -1.0, false),
            (4, 1.0, true),
            (2, -1.0, true),
        ] {
            let middle = driver.targets()["t3"].center();
            driver.hover_at(middle.x, middle.y);
            assert!(settle(&mut driver, &mut Vec::new()));
            let name = format!("t{index}");
            let edge =
                |rect: Rect| rect.center() + Vec2::new(direction * (rect.width() / 2.0 - 3.0), 0.0);
            let mut start = Instant::now();
            let (face, point) = if returning {
                let x = edge(driver.targets()[&name]).x;
                with_monotonic_time(start, || driver.hover_at(x, 4.0));
                start += Duration::from_millis(16);
                with_monotonic_time(start, || {
                    // Aim at the face after the exit frame has actually
                    // been painted. Return perpendicular to the shelf.
                    driver.poll_frame().unwrap();
                    let face = driver.targets()[&name];
                    let point = edge(face);
                    driver.hover_at(point.x, 4.0);
                    (face, point)
                })
            } else {
                let face = driver.targets()[&name];
                (face, edge(face))
            };
            with_monotonic_time(start, || driver.hover_at(point.x, point.y));
            for ms in [0, 16, 32, 48, 80, 128, 200, 400] {
                with_monotonic_time(start + Duration::from_millis(ms), || {
                    driver.poll_frame().unwrap();
                    let tile = driver.targets()[&name];
                    assert!(
                        tile.contains(point),
                        "{name} lost {point:?} at {ms}ms at zoom {zoom}: {face:?} to {tile:?}"
                    );
                });
            }
            let settled = driver.targets();
            assert!(
                settled[&name].height() > settled["t3"].height(),
                "{name} should rise above the previous shortcut at {zoom}: {settled:?}"
            );
            with_monotonic_time(start + Duration::from_millis(420), || {
                driver.click_at(point.x, point.y);
            });
            assert_eq!(clicked.take(), Some(index));
        }
    }
}

#[test]
fn pressing_during_a_sweep_holds_the_whole_shelf_until_release() {
    let mut driver = shelf_driver(Theme::dark().with_reduce_motion(false));
    let first = driver.targets()["t0"].center();
    driver.hover_at(first.x, first.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let next = driver.targets()["t2"].center();
    driver.press_and_hold_at(next.x, next.y);
    assert!(driver.root_widget().has_held_press());
    let positions = |driver: &Driver| {
        let tiles = driver.targets();
        ["t0", "t1", "t2", "t3", "t4"].map(|id| tiles[id])
    };
    let held = positions(&driver);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert_eq!(positions(&driver), held);
    driver.release_here();
    assert!(settle(&mut driver, &mut Vec::new()));
    assert_ne!(positions(&driver), held);
}

#[test]
fn sweeping_toward_the_next_tile_moves_it_on_the_input_frame() {
    let mut driver = driver_with(0.65, Theme::light().with_reduce_motion(false));
    let rest = driver.targets().clone();
    let centre = rest["t2"].center();
    let next = rest["t3"].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let before = driver.targets()["t3"].height();
    // Take one small step along the wave. The neighbour should follow the
    // pointer within a pixel without waiting for a later animation frame.
    driver.hover_at(centre.x + (next.x - centre.x) * 0.15, centre.y);
    let first = driver.targets()["t3"].height();
    assert!(
        first > before,
        "neighbour stayed at {before} on the input frame"
    );
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!((driver.targets()["t3"].height() - first).abs() <= 1.0);
}

// Read the scale used by the shelf. Rounding each moving edge to
// pixels can change the measured height of a resting neighbour by one.
fn scales(widget: &dyn Widget, values: &mut Vec<f64>) {
    if widget.as_any().is_some_and(|item| item.is::<Magnify>()) {
        values.push(widget.magnification());
    } else {
        widget.for_each_child(&mut |child| scales(child, values));
    }
}

#[test]
fn returning_to_the_same_shortcut_reverses_from_the_visible_wave() {
    use tilo_process_services::time::testing::with_monotonic_time;

    use tilo_ui_app::widget::arrange::{Align, Distribute, Row as Shelf};

    for (hz, theme) in [(60, Theme::light()), (120, Theme::dark())] {
        // The middle shortcut stays under the same point at every scale
        // on a centred dock. An edge-aligned row can expose another face.
        let row = scaled_dock(0.65, 5, Some(1.2))
            .no_wrap()
            .with_align_items(taffy::AlignItems::FlexEnd);
        let root = Shelf::row()
            .fill_width()
            .distribute(Distribute::Center)
            .align(Align::End)
            .push(Box::new(bottom_shelf(Box::new(row))));
        let mut driver = Driver::for_root(
            tilo_ui_app::State::new(),
            root,
            (600, 140),
            theme.with_reduce_motion(false),
        );
        driver.relayout();
        driver.hover_at(590., 139.);
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.targets()["t2"];
        let at = rest.center();
        driver.hover_at(at.x, at.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let peak = driver.targets()["t2"].height();
        let start = Instant::now();
        let tick = Duration::from_secs_f64(1.0 / f64::from(hz));
        with_monotonic_time(start, || driver.hover_at(590., 139.));
        let mut last = Vec::new();
        with_monotonic_time(start + tick * 2, || {
            driver.poll_frame().unwrap();
            let height = driver.targets()["t2"].height();
            assert!(
                height > rest.height() && height < peak,
                "{hz} Hz: {height} of {peak}"
            );
            assert!(driver.targets()["t2"].contains(at));
            scales(driver.root_widget(), &mut last);
        });
        // Deliver the return before the next paint, with the spring still
        // carrying downward velocity from the exit.
        for frame in 3..=12 {
            with_monotonic_time(start + tick * frame, || {
                if frame == 3 {
                    tilo_ui_base::motion::note_pointer(at);
                    driver.dispatch_to_root(&cursor_moved(at.x, at.y));
                }
                driver.poll_frame().unwrap();
                let mut now = Vec::new();
                scales(driver.root_widget(), &mut now);
                assert_eq!(now.len(), 5);
                assert!(
                    now.iter().zip(&last).all(|(a, b)| a >= b),
                    "{hz} Hz frame {frame}: {last:?} to {now:?}"
                );
                last = now;
            });
        }
        with_monotonic_time(start + Duration::from_millis(500), || {
            driver.poll_frame().unwrap();
            assert_eq!(driver.targets()["t2"].height(), peak);
        });
    }
}

#[test]
fn a_fleeting_hover_returns_from_the_last_visible_frame() {
    use tilo_process_services::time::testing::with_monotonic_time;

    for (theme, tile) in [(Theme::light(), "t0"), (Theme::dark(), "t4")] {
        let mut driver = shelf_driver(theme.with_reduce_motion(false));
        driver.hover_at(590., 139.);
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.targets()[tile];
        let at = rest.center();
        let start = Instant::now();
        with_monotonic_time(start, || driver.hover_at(at.x, at.y));
        with_monotonic_time(start + Duration::from_millis(24), || {
            driver.hover_at(at.x + 0.1, at.y);
        });
        let mut last = Vec::new();
        scales(driver.root_widget(), &mut last);
        assert_eq!(last.len(), 5);
        assert!(driver.targets()[tile].height() > rest.height());
        // Deliver the exit before the next frame. hover_at serves a due
        // frame first, which would still have the pointer over the icon.
        with_monotonic_time(start + Duration::from_millis(32), || {
            tilo_ui_base::motion::note_pointer(Point::new(590., 139.));
            driver.dispatch_to_root(&cursor_moved(590., 139.));
        });
        // Check the entire wave, including neighbours still starting up.
        for ms in [32, 40, 48, 64, 96, 144, 240, 500] {
            with_monotonic_time(start + Duration::from_millis(ms), || {
                driver.poll_frame().unwrap();
                let mut now = Vec::new();
                scales(driver.root_widget(), &mut now);
                assert_eq!(now.len(), last.len());
                assert!(
                    now.iter()
                        .zip(&last)
                        .all(|(height, before)| height <= before),
                    "rise after exit at {ms} ms: {last:?} to {now:?}"
                );
                last = now;
            });
        }
        assert_eq!(driver.targets()[tile], rest);
    }
}

#[test]
fn moving_the_wave_requests_layout_without_a_model_sync() {
    let mut driver = shelf_driver(Theme::dark().with_reduce_motion(false));
    let centre = driver.targets()["t2"].center();
    let next = driver.targets()["t3"].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));

    // Take a step on the settled wave and inspect what the shelf asks
    // of its host before the host handles either request.
    let state = tilo_ui_app::State::new();
    tilo_ui_base::motion::note_pointer(centre.lerp(next, 0.15));
    let _ = tilo_ui_base::widget::take_layout_moved();
    let sync = driver.root_widget_mut().update(&state.doc, &state.root);
    assert!(tilo_ui_base::widget::take_layout_moved());
    assert!(!sync);
}

#[test]
fn crossing_the_workspace_during_dock_return_does_not_swing_the_light() {
    use tilo_process_services::time::testing::with_monotonic_time;

    for theme in [Theme::dark(), Theme::light()] {
        let mut driver = shelf_driver(theme.with_reduce_motion(false));
        let rest = driver.targets()["t2"];
        driver.hover_at(rest.center().x, rest.center().y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let peak = driver.targets()["t2"].height();
        let exit = Instant::now();
        with_monotonic_time(exit, || driver.hover_at(1., 139.));
        // Sample the same instant of the return with the pointer on opposite
        // sides of the workspace. Only the passage of time should change it.
        with_monotonic_time(exit + Duration::from_millis(32), || {
            driver.hover_at(2., 139.);
            let height = driver.targets()["t2"].height();
            assert!(height > rest.height() && height < peak);
            let left = driver.render_rgba();
            driver.hover_at(599., 139.);
            assert!(driver.render_rgba() == left);
        });
    }
}

#[test]
fn leaving_settles_every_item_back_to_its_size() {
    let mut driver = driver_with(0.6, Theme::dark());
    let rest = driver.targets()["t2"].height();
    let centre = driver.targets()["t2"].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!(
        driver.targets()["t2"].height() > rest + 2.0,
        "the item grew under the pointer"
    );
    driver.hover_at(560.0, 8.0);
    assert!(settle(&mut driver, &mut Vec::new()));
    for name in ["t0", "t1", "t2", "t3", "t4"] {
        let height = driver.targets()[name].height();
        assert!(
            (height - rest).abs() < 0.5,
            "{name} is back at rest: {height} against {rest}"
        );
    }
}

#[test]
fn reduced_motion_keeps_pointer_targets_still_across_the_dock() {
    let mut driver = driver_with(0.8, Theme::light().with_reduce_motion(true));
    let rest = driver.targets().clone();
    for name in ["t0", "t2", "t4"] {
        let centre = rest[name].center();
        driver.hover_at(centre.x, centre.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        for item in ["t0", "t1", "t2", "t3", "t4"] {
            assert_eq!(driver.targets()[item], rest[item]);
        }
    }
}

#[test]
fn with_zoom_off_no_item_grows() {
    let mut driver = driver_with(0.0, Theme::dark());
    let rest = driver.targets()["t2"].height();
    let centre = driver.targets()["t2"].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    for name in ["t0", "t1", "t2", "t3", "t4"] {
        let height = driver.targets()[name].height();
        assert!(
            (height - rest).abs() < 0.5,
            "{name} keeps its size with zoom off: {height} against {rest}"
        );
    }
}

#[test]
fn the_dock_grows_itself_so_the_items_never_overlap() {
    let mut driver = driver_with(0.6, Theme::dark());
    let rest: Vec<_> = (0..5)
        .map(|index| driver.targets()[&format!("t{index}")])
        .collect();
    let centre = rest[3].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let grown: Vec<_> = (0..5)
        .map(|index| driver.targets()[&format!("t{index}")])
        .collect();
    for pair in grown.windows(2) {
        assert!(
            pair[0].x1 <= pair[1].x0 + 0.01,
            "items stand apart rather than over each other: {grown:?}"
        );
    }
    assert!(
        grown[4].x1 > rest[4].x1 + 1.0,
        "the dock itself is wider: {:?} against {:?}",
        grown[4],
        rest[4]
    );
}

/// Tiles the shell draws straight in a row — each a `Magnify` of its button, no wrapper between —
/// under a finger: the row places each face by the target it stands at, so no face is drawn over
/// its neighbour, and a grown tile pushes the row wider rather than over it.
#[test]
fn a_row_of_bare_tiles_at_touch_keeps_them_apart() {
    // The dock's running tiles: a row on the edge's floor, its faces hugging at the sibling gap.
    // The row a layout makes, not the legacy row widget the older tests here use.
    let mut row = tilo_ui_app::widget::arrange::Row::row()
        .fill_width()
        .gap(Rhythm::Sibling)
        .align(tilo_ui_app::widget::arrange::Align::End)
        .with_id("dock");
    for index in 0..6 {
        row = row.push(Box::new(Magnify::from_props(
            &format!("m{index}"),
            MagnifyProps {
                growth: None,
                active: false,
                keep: None,
                destination: None,
                preview: None,
                scale: None,
                tile: None,
                zoom: 0.6,
                axis: None,
                // Each tile as the shell's view builds it: a component's props, an icon-only
                // plain button at the dock's size, with its badge.
                body: Some(Box::new(<Button as Described>::from_props(
                    &format!("t{index}"),
                    tilo_ui_app::widget::ButtonProps {
                        label: format!("Tile {index}"),
                        icon: Some(tilo_ui_base::icons::Icon::X),
                        icon_only: true,
                        role: Some(tilo_ui_app::widget::ButtonRole::Plain),
                        size: tilo_ui_app::widget::ControlSize::Regular,
                        count: Some(0),
                        ..Default::default()
                    },
                ))),
            },
        )));
    }
    // The shell's dock scrolls along the edge: the row stands in a horizontal scroll's content,
    // as the dock's does.
    let mut driver = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(Scrollable::new_horizontal().with_child(Box::new(row))),
        (320, 80),
        Theme::dark(),
    );
    // The window is laid once for a mouse, then reached by a finger, as a window that is told its
    // input after its first frame is.
    driver.relayout();
    driver.set_interaction_environment(InteractionEnvironment::TOUCH);
    driver.relayout();
    let tiles = |driver: &Driver| -> Vec<Rect> {
        let snapshot = driver.inspection();
        snapshot
            .root
            .nodes()
            .into_iter()
            .filter(|node| node.widget == "Button")
            .map(|node| {
                let [x, y, w, h] = node.rect;
                Rect::new(x, y, x + w, y + h)
            })
            .collect()
    };
    let rest = tiles(&driver);
    for pair in rest.windows(2) {
        assert!(
            pair[0].x1 <= pair[1].x0 + 0.01,
            "tiles stand apart at rest: {rest:?}"
        );
    }
    let centre = rest[2].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let grown = tiles(&driver);
    for group in [&rest, &grown] {
        for pair in group.windows(2) {
            assert!(
                pair[0].x1 <= pair[1].x0 + 0.01,
                "no face is drawn over its neighbour: {grown:?} against {rest:?}"
            );
        }
    }
    for face in &rest {
        assert!(
            face.width() >= 47.5,
            "a face under a finger is a target: {face:?}"
        );
    }
    // The same row under a pointer: the item under it grows and the row makes room, so the
    // neighbour it pushes stands further along rather than under it.
    driver.set_interaction_environment(InteractionEnvironment::POINTER);
    driver.hover_at(560.0, 8.0);
    assert!(settle(&mut driver, &mut Vec::new()));
    let pointer_rest = tiles(&driver);
    let centre = pointer_rest[3].center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let magnified = tiles(&driver);
    for pair in magnified.windows(2) {
        assert!(
            pair[0].x1 <= pair[1].x0 + 0.01,
            "a grown face pushes its neighbour apart rather than over it: {magnified:?}"
        );
    }
    assert!(
        magnified[3].width() > pointer_rest[3].width() + 1.0,
        "the face under the pointer grows: {magnified:?} against {pointer_rest:?}"
    );
    assert!(
        magnified[4].x0 > pointer_rest[4].x0 + 1.0,
        "the row makes room for it: {magnified:?} against {pointer_rest:?}"
    );
}

/// A tile's props at `size`, as the dock builds its buttons.
fn tile_props(size: tilo_ui_app::widget::ControlSize) -> tilo_ui_app::widget::ButtonProps {
    tilo_ui_app::widget::ButtonProps {
        label: "Tile".to_owned(),
        icon: Some(tilo_ui_base::icons::Icon::X),
        icon_only: true,
        size,
        ..tilo_ui_app::widget::ButtonProps::default()
    }
}

#[test]
fn a_size_setting_change_reaches_its_new_height_through_the_frames_between() {
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        <Button as Described>::from_props(
            "tile",
            tile_props(tilo_ui_app::widget::ControlSize::Regular),
        ),
        (400, 200),
        Theme::dark(),
    );
    driver.relayout();
    let regular = driver.targets()["tile"].height();
    let taken = driver
        .with_widget_mut(|button: &mut Button| {
            button.set_props(tile_props(tilo_ui_app::widget::ControlSize::Large))
        })
        .is_some_and(|taken| taken);
    assert!(taken, "the new size is taken in place, keeping the face");
    let mut along: Vec<f64> = Vec::new();
    driver.wait_until(Duration::from_secs(3), |driver| {
        if let Some(rect) = driver.targets().get("tile") {
            let height = rect.height();
            if along.last().is_none_or(|last| (last - height).abs() > 0.01) {
                along.push(height);
            }
        }
        driver.next_frame().is_none()
    });
    let large = driver.targets()["tile"].height();
    assert!(
        large > regular + 2.0,
        "the larger size is taken: {large} against {regular}"
    );
    assert!(
        along
            .iter()
            .any(|step| *step > regular + 0.5 && *step < large - 0.5),
        "the face passes through the sizes between rather than jumping: {along:?}"
    );
}

/// A dock body that keeps its band: a Chrome that reserves its rested height, holding one
/// magnifying item, keeps its own height and its foot edge while the item grows over the band.
#[test]
fn a_dock_body_keeps_its_band_while_an_item_grows_over_it() {
    use tilo_ui_window_widgets::chrome_body;

    use tilo_ui_base::widget::Widget;
    let tile = Button::icon_only("tile", tilo_ui_base::icons::Icon::X, "Tile");
    let magnify = Magnify::from_props(
        "m",
        MagnifyProps {
            growth: None,
            active: false,
            keep: None,
            destination: None,
            preview: None,
            scale: None,
            tile: None,
            zoom: 0.6,
            axis: None,
            body: Some(Box::new(tile)),
        },
    );
    let chrome = ChromeBody::from_props(
        "dock",
        ChromeProps {
            name: Some("Dock".to_owned()),
            shape: Some(ChromeShape::Rounded),
            edge: Some(ChromeEdge::Bottom),
            material: None,
            over: None,
            reserve: true,
            bare: false,
            selected: false,
            body: Some(Box::new(magnify)),
        },
    );
    let mut driver = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(chrome),
        (300, 200),
        Theme::dark(),
    );
    driver.relayout();
    let band = |driver: &mut Driver| {
        driver
            .with_widget_mut(|dock: &mut ChromeBody| tilo_ui_base::widget::Widget::get_rect(dock))
            .expect("the dock is the root")
    };
    let before = band(&mut driver);
    let tile_rest = driver.targets()["tile"];
    let centre = tile_rest.center();
    driver.hover_at(centre.x, centre.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let grown = driver.targets()["tile"];
    assert!(
        grown.height() > tile_rest.height() + 4.0,
        "the item grew: {grown:?} against {tile_rest:?}"
    );
    let after = band(&mut driver);
    assert!(
        (after.height() - before.height()).abs() < 0.5 && (after.y1 - before.y1).abs() < 0.5,
        "the dock keeps the band it rests in, foot edge and height: {after:?} against {before:?}"
    );
}

/// An icon button's hover plate is seen on the ground it stands on, here a chrome body's. The
/// plate is a state cue, not the control's boundary, so it is a visible step of that ground, and
/// the label keeps its own floor in every state: on the bare ground at rest, on the plate and on
/// the press. The step is measured on the body's flat ground: the glass's sheen peaks only at the
/// body's top-left corner and is gone by its middle.
#[test]
fn a_plain_hover_plate_is_a_visible_step_on_chrome() {
    use tilo_ui_app::widget::{ButtonRole, Interaction, face_colors};
    use tilo_ui_base::a11y::contrast_ratio;
    use tilo_ui_base::tokens::colors::ON_FILL_MIN_CONTRAST;
    let states = [
        ("rest", Interaction::default()),
        (
            "hovered",
            Interaction {
                hovered: true,
                ..Interaction::default()
            },
        ),
        (
            "pressed",
            Interaction {
                pressed: true,
                ..Interaction::default()
            },
        ),
    ];
    for theme in [Theme::dark(), Theme::light(), Theme::high_contrast()] {
        let inside = theme.on_ground(tilo_ui_base::chrome::panel_ground(&theme));
        let ground = inside.tokens.colors.surfaces.content;
        for role in [ButtonRole::Plain, ButtonRole::Bar, ButtonRole::Key] {
            for (state, interact) in states {
                let (fill, _, ink) = face_colors(&inside, role, interact);
                let face = if fill.components[3] <= 0.0 {
                    ground
                } else {
                    fill
                };
                if state == "hovered" && role != ButtonRole::Key {
                    let step = contrast_ratio(face, ground);
                    assert!(
                        step >= tilo_ui_base::tokens::colors::VISIBLE_STEP_MIN_CONTRAST,
                        "{} {role:?}: the hover plate is a {step:.2}:1 step on the chrome",
                        theme.name
                    );
                }
                let label = contrast_ratio(ink, face);
                assert!(
                    label >= ON_FILL_MIN_CONTRAST,
                    "{} {role:?}/{state}: the label is {label:.2}:1 on the chrome",
                    theme.name
                );
            }
        }
    }
}

/// A row of a layout places each part after the one before it: an icon and the words beside it
/// stand a gap apart, never over each other.
#[test]
fn a_rows_parts_follow_each_others_widths() {
    let check = |width: u32| {
        let row = tilo_ui_app::widget::arrange::Row::row()
            .fill_width()
            .gap(Rhythm::Related)
            .push(Box::new(tilo_ui_app::widget::IconWidget::new(
                tilo_ui_base::icons::Icon::Bot,
            )))
            .push(Box::new(tilo_ui_app::widget::Text::new("Name")));
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(row),
            (width, 60),
            Theme::dark(),
        );
        driver.relayout();
        let snapshot = driver.inspection();
        let rects: Vec<(&str, Rect)> = snapshot
            .root
            .nodes()
            .into_iter()
            .filter(|node| node.widget == "IconWidget" || node.widget == "Text")
            .map(|node| {
                let [x, y, w, h] = node.rect;
                (node.widget.as_str(), Rect::new(x, y, x + w, y + h))
            })
            .collect();
        let icon = rects
            .iter()
            .find(|(widget, _)| *widget == "IconWidget")
            .map(|(_, rect)| *rect)
            .expect("the icon is drawn");
        let text = rects
            .iter()
            .find(|(widget, _)| *widget == "Text")
            .map(|(_, rect)| *rect)
            .expect("the words are drawn");
        assert!(
            text.x0 >= icon.x1 + 8.0 - 0.5,
            "at {width} px the words stand a related gap after the icon, not over it: \
             {text:?} against {icon:?}"
        );
    };
    // Room to spare, and a row far too narrow for both parts: the parts never stand over each
    // other, the row goes on past the room it was given instead.
    check(320);
    check(60);
}

fn crowded_shelf() -> Driver {
    crowded_shelf_with(Theme::dark())
}

fn crowded_shelf_with(theme: Theme) -> Driver {
    let lane = Scrollable::from_props(
        "strip",
        ScrollProps {
            across: true,
            strip: true,
            content: Some(Box::new(
                scaled_dock(0.5, 20, Some(1.0))
                    .no_wrap()
                    .with_align_items(taffy::AlignItems::FlexEnd),
            )),
            ..Default::default()
        },
    );
    let chrome = ChromeBody::from_props(
        "dock",
        ChromeProps {
            name: Some("Dock".to_owned()),
            shape: Some(ChromeShape::Rounded),
            edge: Some(ChromeEdge::Bottom),
            material: None,
            over: None,
            reserve: true,
            bare: false,
            selected: false,
            body: Some(Box::new(lane)),
        },
    );
    let mut driver = Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(
            Column::new()
                .with_no_padding()
                .with_extra_top_padding(50.0)
                .push(Box::new(chrome)),
        ),
        (300, 120),
        theme,
    );
    driver.relayout();
    driver
}

#[test]
fn tabbing_through_a_crowded_dock_keeps_the_focused_tile_out_of_the_fade() {
    use tilo_ui_base::surface::{ContentEdge, content_edge_fade_band};

    for reduced in [false, true] {
        let theme = if reduced {
            Theme::light()
        } else {
            Theme::dark()
        };
        let mut driver = crowded_shelf_with(theme.with_reduce_motion(reduced));
        driver.tab(false); // scroll pane
        driver.tab(false); // first tile
        assert!(settle(&mut driver, &mut Vec::new()));
        let start = driver.targets()["t0"].x0;
        let band =
            tilo_ui_base::widget::Widget::get_rect(driver.widget_mut::<ChromeBody>().unwrap());
        for _ in 0..10 {
            driver.tab(false);
        }
        let mut positions = Vec::new();
        assert!(driver.wait_until(Duration::from_secs(3), |driver| {
            positions.push(driver.targets()["t0"].x0);
            driver.next_frame().is_none()
        }));
        let end = driver.targets()["t0"].x0;
        assert!(end < start);
        assert_eq!(
            positions.iter().any(|&x| x < start && x > end),
            !reduced,
            "strip travel: {positions:?}"
        );
        for (back, index) in [(false, 10), (true, 3)] {
            if back {
                for _ in 3..10 {
                    driver.tab(true);
                }
                assert!(settle(&mut driver, &mut Vec::new()));
            }
            assert_eq!(
                driver.focused_access_node().and_then(|node| node.name),
                Some(format!("Tile {index}"))
            );
            let tile = driver.targets()[&format!("t{index}")];
            let (name, chip) = driver.drawn_tooltip().expect("keyboard caption");
            assert_eq!(name, format!("Tile {index}"));
            assert!(
                chip.y1 < tile.y0 && chip.x0 >= 0. && chip.x1 <= 300.,
                "{chip:?} against {tile:?}"
            );
            let clip = driver
                .widget_mut::<Scrollable>()
                .unwrap()
                .content_viewport_rect();
            assert!(
                tile.y1 <= band.y1 && tile.y0 >= 0.0,
                "tile {tile:?}, shelf {band:?}"
            );
            let neighbour =
                driver.targets()[&format!("t{}", if back { index + 1 } else { index - 1 })];
            assert!(
                (neighbour.y1 - tile.y1).abs() <= 1.0,
                "tiles should share a baseline: {neighbour:?} and {tile:?}"
            );
            let leading = content_edge_fade_band(clip, ContentEdge::Leading);
            let trailing = content_edge_fade_band(clip, ContentEdge::Trailing);
            assert!(
                tile.x0 >= leading.x1 - 1.0 && tile.x1 <= trailing.x0 + 1.0,
                "focused tile {index} under a fade: {tile:?}, viewport {clip:?}"
            );
        }
    }
}

#[test]
fn home_and_end_reveal_the_outer_tiles_of_a_crowded_dock() {
    let mut driver = crowded_shelf();
    driver.tab(false); // scroll pane
    driver.tab(false); // first tile
    for (key, index) in [("End", 19), ("Home", 0)] {
        driver.key(key);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(
            driver.focused_access_node().and_then(|node| node.name),
            Some(format!("Tile {index}"))
        );
        let tile = driver.targets()[&format!("t{index}")];
        let (label, chip) = driver.drawn_tooltip().expect("arriving shortcut");
        assert_eq!(label, format!("Tile {index}"));
        assert!(chip.x0 <= tile.center().x && chip.x1 >= tile.center().x);
        assert!(tile.x0 >= 0.0 && tile.x1 <= 300.0, "{tile:?}");
        assert!(tile.height() > driver.targets()["t10"].height());
    }
}

#[test]
fn a_caption_finishes_revealing_after_the_shortcut_comes_to_rest() {
    let mut driver = crowded_shelf();
    let mouse = driver.targets()["t2"].center();
    driver.hover_at(mouse.x, mouse.y);
    assert!(driver.wait_until(Duration::from_secs(3), |d| d.drawn_tooltip().is_some()));
    assert!(driver.settle_for_capture(Duration::from_secs(3)));
    assert!(
        driver.next_frame().is_none(),
        "caption still animating, schedule {:?}, requesters {:?}, widget deadline {:?}",
        driver.frame_schedule(),
        driver.frame_requesters(),
        driver.root_widget().next_wake_deadline()
    );
    assert_eq!(driver.drawn_tooltip().unwrap().0, "Tile 2");
}

#[test]
fn dock_captions_follow_the_last_input_and_escape_dismisses_them() {
    let mut driver = crowded_shelf();
    let name = |d: &Driver| d.drawn_tooltip().map(|(name, _)| name.to_owned());
    let mouse = driver.targets()["t2"].center();
    driver.hover_at(mouse.x, mouse.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert_eq!(name(&driver).as_deref(), Some("Tile 2"));
    driver.tab(false);
    driver.tab(false);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert_eq!(name(&driver).as_deref(), Some("Tile 0"));
    driver.tab(false);
    assert_eq!(name(&driver).as_deref(), Some("Tile 1"));
    driver.key("Escape");
    assert!(settle(&mut driver, &mut Vec::new()));
    assert_eq!(name(&driver), None);
    driver.tab(true);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert_eq!(name(&driver).as_deref(), Some("Tile 0"));
    let next = driver.targets()["t1"].center();
    driver.hover_at(next.x, next.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!(
        driver.targets()["t1"].contains(next),
        "the shortcut must remain clickable"
    );
    assert_eq!(name(&driver).as_deref(), Some("Tile 1"));
}

fn crowded_side_shelf() -> Driver {
    use tilo_ui_window_widgets::magnify::MagnifyAxis;
    let mut column = Column::new().with_no_padding();
    for index in 0..20 {
        let tile = Button::icon_only(
            &format!("t{index}"),
            tilo_ui_base::icons::Icon::X,
            &format!("Tile {index}"),
        );
        column = column.push(Box::new(Magnify::from_props(
            &format!("m{index}"),
            MagnifyProps {
                axis: Some(MagnifyAxis::Vertical),
                tile: Some(format!("app-{index}")),
                zoom: 0.5,
                body: Some(Box::new(tile)),
                ..Default::default()
            },
        )));
    }
    let lane = Scrollable::from_props(
        "strip",
        ScrollProps {
            strip: true,
            content: Some(Box::new(column)),
            ..Default::default()
        },
    );
    let chrome = ChromeBody::from_props(
        "dock",
        ChromeProps {
            name: Some("Dock".to_owned()),
            shape: Some(ChromeShape::Rounded),
            edge: Some(ChromeEdge::Leading),
            material: None,
            over: None,
            reserve: true,
            bare: false,
            selected: false,
            body: Some(Box::new(lane)),
        },
    );
    Driver::new_with_theme(
        tilo_ui_app::State::new(),
        Box::new(
            Row::new()
                .with_align_items(taffy::AlignItems::Center)
                .push(Box::new(chrome)),
        ),
        (120, 300),
        Theme::light(),
    )
}

#[test]
fn a_long_floating_dock_keeps_distant_shortcuts_still_during_jumps() {
    use tilo_ui_app::widget::arrange::{Align, Row as Shelf};
    use tilo_ui_app::widget::{ButtonRole, ControlSize};

    let mut row = Shelf::row().gap(Rhythm::Tight).align(Align::End);
    for index in 0..30 {
        let key = format!("app-{index}");
        let button = Button::icon_only(&format!("t{index}"), Icon::Mail, &key)
            .role(ButtonRole::Tile)
            .control_size(ControlSize::Large);
        row = row.push(Box::new(Magnify::from_props(
            &key,
            MagnifyProps {
                scale: Some(0.85),
                tile: Some(key.clone()),
                zoom: 0.65,
                body: Some(Box::new(button)),
                ..Default::default()
            },
        )));
    }
    let lane = Scrollable::from_props(
        "strip",
        ScrollProps {
            across: true,
            strip: true,
            content: Some(Box::new(row)),
            ..Default::default()
        },
    );
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        Column::new()
            .with_no_padding()
            .with_extra_top_padding(86.0)
            .push(Box::new(bottom_shelf(Box::new(lane)))),
        (770, 160),
        Theme::dark().with_reduce_motion(false),
    );
    driver.relayout();
    for width in [770, 1280] {
        driver.resize((width, 160)).unwrap();
        driver.hover_at(2., 2.);
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.targets();
        for (index, distant) in [(1, "t16"), (10, "t0"), (2, "t16"), (15, "t0")] {
            let name = format!("t{index}");
            let aim = rest[&name].center();
            driver.hover_at(aim.x, aim.y);
            assert!(settle(&mut driver, &mut Vec::new()));
            let tiles = driver.targets();
            assert!(tiles[&name].contains(aim));
            assert!(tiles[&name].height() > rest[&name].height() * 1.5);
            assert!((tiles[distant].x0 - rest[distant].x0).abs() <= 1.0);
            assert_eq!(driver.drawn_tooltip().unwrap().0, format!("app-{index}"));
            for i in 1..17 {
                assert!(tiles[&format!("t{}", i - 1)].x1 <= tiles[&format!("t{i}")].x0);
            }
        }
        driver.hover_at(2., 2.);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(driver.targets(), rest);
        if width == 770 {
            // Scroll a middle shortcut to each visible edge. Neither end
            // of the underlying list is anywhere near the pointer.
            for (key, leading) in [("t6", true), ("t22", false)] {
                let lane = driver.widget_mut::<Scrollable>().unwrap();
                let clip = lane.content_viewport_rect();
                let offset = if leading {
                    rest[key].x0 - clip.x0 - 2.0
                } else {
                    rest[key].x1 - clip.x1 + 2.0
                };
                lane.keep_offset(tilo_ui_base::num::f32_of_f64(offset), 0.0);
                driver.relayout();
                let settled = driver.targets()[key];
                let point = settled.center();
                driver.hover_at(point.x, point.y);
                assert!(settle(&mut driver, &mut Vec::new()));
                let grown = driver.targets()[key];
                assert!(
                    grown.width() > settled.width() * 1.4 && grown.contains(point),
                    "{key}: {settled:?} -> {grown:?}"
                );
                assert!(
                    grown.x0 >= clip.x0 && grown.x1 <= clip.x1,
                    "{key}: {grown:?} grew outside {clip:?}"
                );
                driver.hover_at(2., 2.);
                assert!(settle(&mut driver, &mut Vec::new()));
                assert_eq!(driver.targets()[key], settled);
            }
            driver
                .widget_mut::<Scrollable>()
                .unwrap()
                .keep_offset(0., 0.);
            driver.relayout();
        }
    }
}

#[test]
fn a_crowded_dock_opens_around_the_hovered_tile_without_scrolling() {
    for side in [false, true] {
        let mut driver = if side {
            crowded_side_shelf()
        } else {
            crowded_shelf()
        };
        driver.relayout();
        driver.hover_at(4.0, 4.0);
        assert!(settle(&mut driver, &mut Vec::new()));
        let axis = if side {
            ScrollAxis::Vertical
        } else {
            ScrollAxis::Horizontal
        };
        let marker = driver
            .widget_mut::<Scrollable>()
            .unwrap()
            .thumb_rect(axis)
            .expect("overflow marker");
        let rest = driver.targets()["t2"];
        let point = rest.center();
        driver.hover_at(point.x, point.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let grown = driver.targets()["t2"];
        let along = |rect: Rect| {
            if side {
                rect.center().y
            } else {
                rect.center().x
            }
        };
        assert!(
            grown.height() > rest.height() + 2.0,
            "{rest:?} -> {grown:?}"
        );
        assert!(
            (along(grown) - along(rest)).abs() <= 2.0,
            "drift: {rest:?} -> {grown:?}"
        );
        assert!(grown.contains(point));
        let (label, chip) = driver.drawn_tooltip().expect("settled tile label");
        assert_eq!(label, "Tile 2");
        if side {
            assert!(
                chip.x0 >= grown.x1,
                "label over the next shortcut: {chip:?}"
            );
        } else {
            assert!(chip.y1 <= grown.y0, "label over the shelf: {chip:?}");
        }
        let lane = driver.widget_mut::<Scrollable>().unwrap();
        let raised = lane.thumb_rect(axis).expect("overflow marker during hover");
        assert!(
            (along(raised) - along(marker)).abs() < 0.5,
            "the indicator moved without scrolling: {marker:?} -> {raised:?}"
        );
        assert_eq!((lane.offset_x(), lane.offset_y()), (0.0, 0.0));
        if side {
            assert!(lane.content_viewport_rect().y1 <= 300.0);
            assert!(lane.max_offset_y() > 0.0);
        }
        driver.hover_at(4.0, 4.0);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(driver.targets()["t2"], rest);
    }
}

#[test]
fn a_pause_reveals_the_clipped_shortcut_without_losing_the_press() {
    use tilo_process_services::time::testing::with_monotonic_time;
    for side in [false, true] {
        let mut driver = if side {
            crowded_side_shelf()
        } else {
            crowded_shelf()
        };
        driver.relayout();
        driver.hover_at(4.0, 4.0);
        assert!(settle(&mut driver, &mut Vec::new()));
        let lane = driver.widget_mut::<Scrollable>().unwrap();
        let clip = lane.content_viewport_rect();
        if side {
            lane.scroll_by(0.0, 22.0);
        } else {
            lane.scroll_by(22.0, 0.0);
        }
        driver.relayout();
        let first = driver.targets()["t0"];
        let leading = |rect: Rect| if side { rect.y0 } else { rect.x0 };
        assert!(leading(first) < leading(clip), "{first:?} in {clip:?}");
        let mut at = first.center();
        if side {
            at.y = clip.y0 + 9.0;
        } else {
            at.x = clip.x0 + 9.0;
        }
        assert!(first.contains(at), "{at:?} outside {first:?}");
        let offset = |driver: &mut Driver| {
            let strip = driver.widget_mut::<Scrollable>().unwrap();
            if side {
                strip.offset_y()
            } else {
                strip.offset_x()
            }
        };
        let start = Instant::now();
        with_monotonic_time(start, || driver.hover_at(at.x, at.y));
        let mut intermediate = false;
        for ms in (16..=800).step_by(16) {
            with_monotonic_time(start + Duration::from_millis(ms), || {
                driver.poll_frame().unwrap();
                let tile = driver.targets()["t0"];
                let scroll = offset(&mut driver);
                assert!(
                    tile.contains(at),
                    "lost {at:?} at {ms}ms in {tile:?}, scroll {scroll}"
                );
                if ms < 200 {
                    assert_eq!(scroll, 22.0);
                }
                intermediate |= scroll > 0.0 && scroll < 22.0;
            });
        }
        let shown = driver.targets()["t0"];
        assert!(
            leading(shown) >= leading(clip),
            "{first:?} -> {shown:?}, clip {clip:?}, offset {}",
            offset(&mut driver)
        );
        assert!(intermediate, "expected a glide");
        assert_eq!(driver.drawn_tooltip().unwrap().0, "Tile 0");
        with_monotonic_time(start + Duration::from_secs(1), || {
            driver.press_and_hold_at(at.x, at.y);
            assert!(driver.root_widget().has_held_press());
            driver.release_here();
        });
    }
}

#[test]
fn a_moving_shelf_names_the_tile_currently_under_the_pointer() {
    use tilo_process_services::time::testing::with_monotonic_time;

    let mut driver = shelf_driver(Theme::dark().with_reduce_motion(false));
    let first = driver.targets()["t1"].center();
    driver.hover_at(first.x, first.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let start = Instant::now();
    // Stop just inside the next face. As the wave catches up a
    // neighbour may reach the pointer without another mouse event.
    let next = driver.targets()["t2"];
    let point = Point::new(next.x1 - 2.0, next.center().y);
    with_monotonic_time(start, || driver.hover_at(point.x, point.y));
    for ms in [16, 32, 48, 64, 96, 144, 240, 400] {
        with_monotonic_time(start + Duration::from_millis(ms), || {
            driver.poll_frame().unwrap();
            let tiles = driver.targets();
            if let Some(i) = (0..5).find(|i| tiles[&format!("t{i}")].contains(point)) {
                let (label, _) = driver.drawn_tooltip().expect("the shelf remains named");
                assert_eq!(label, format!("Tile {i}"), "at {ms} ms");
            }
        });
    }
}

#[test]
fn resting_on_a_dock_tile_names_it_promptly_without_followup_motion() {
    use tilo_process_services::time::testing::with_monotonic_time;

    let mut driver = crowded_shelf_with(Theme::light().with_reduce_motion(true));
    let tile = driver.targets()["t2"];
    let point = tile.center();
    let start = Instant::now();
    with_monotonic_time(start, || driver.hover_at(point.x, point.y));
    assert!(driver.drawn_tooltip().is_none());
    let wake = driver.next_frame().expect("a single wake for discovery");
    assert!(wake > start + Duration::from_millis(100));
    assert!(wake < start + Duration::from_millis(250));
    with_monotonic_time(wake, || {
        assert!(driver.poll_frame().unwrap());
    });
    // Reduced motion still permits a fade. Its first frame is transparent.
    with_monotonic_time(wake + Duration::from_millis(200), || {
        driver.poll_frame().unwrap();
        let (name, chip) = driver.drawn_tooltip().expect("resting label");
        assert_eq!(name, "Tile 2");
        assert!(chip.y1 + 10.0 <= tile.y0, "{chip:?} against {tile:?}");
        assert!(driver.next_frame().is_none());
    });
}

#[test]
fn a_dock_label_survives_crossing_the_gap_but_not_parking_in_it() {
    use tilo_process_services::time::testing::with_monotonic_time;

    for reduced in [false, true] {
        let mut driver = crowded_shelf_with(Theme::dark().with_reduce_motion(reduced));
        driver.relayout();
        let start = driver.targets()["t2"].center();
        driver.hover_at(start.x, start.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let label = |d: &Driver| d.drawn_tooltip().map(|(text, _)| text.to_owned());
        assert_eq!(label(&driver).as_deref(), Some("Tile 2"));
        let left = driver.targets()["t2"];
        let right = driver.targets()["t3"];
        let gap = f64::midpoint(left.x1, right.x0);
        assert!(left.x1 < right.x0, "{left:?} {right:?}");
        let begin = Instant::now();
        let at = |ms| begin + Duration::from_millis(ms);
        with_monotonic_time(begin, || {
            driver.hover_at(gap, start.y);
            assert_eq!(label(&driver).as_deref(), Some("Tile 2"));
        });
        with_monotonic_time(at(25), || {
            driver.hover_at(right.center().x, start.y);
            assert_eq!(label(&driver).as_deref(), Some("Tile 3"));
        });
        if reduced {
            // With stationary icons the host should sleep until one deadline,
            // even if more pointer samples arrive in the same gutter.
            with_monotonic_time(at(40), || driver.hover_at(gap, start.y));
            let wake = driver.next_frame().expect("the gap has an expiry");
            assert!(wake > at(40) && wake < at(240));
            with_monotonic_time(at(60), || driver.hover_at(gap + 0.1, start.y));
            assert_eq!(driver.next_frame(), Some(wake));
            with_monotonic_time(wake, || {
                driver.poll_frame().unwrap();
                assert!(driver.drawn_tooltip().is_none());
                assert!(driver.next_frame().is_none());
            });
        } else {
            // Moving off the strip starts the exit immediately. The driver
            // reports what was painted, including the departing caption.
            with_monotonic_time(at(40), || {
                driver.hover_at(right.center().x, 4.0);
                assert_eq!(label(&driver).as_deref(), Some("Tile 3"));
                assert!(driver.next_frame().is_some());
            });
            with_monotonic_time(at(60), || {
                driver.poll_frame().expect("the caption animates out");
                assert_eq!(label(&driver).as_deref(), Some("Tile 3"));
            });
            with_monotonic_time(at(260), || {
                driver.poll_frame().expect("finish the exit");
                assert!(driver.drawn_tooltip().is_none());
            });
            assert!(settle(&mut driver, &mut Vec::new()));
            assert!(driver.drawn_tooltip().is_none());
        }
    }
}

#[test]
fn a_wheel_moves_the_dock_under_a_stationary_pointer() {
    let mut driver = crowded_shelf();
    let home = driver.targets()["t2"];
    let point = home.center();
    driver.hover_at(point.x, point.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!(driver.targets()["t2"].height() > home.height());
    driver.scroll(0.0, -2.0);
    driver.scroll(0.0, -2.0);
    assert!(settle(&mut driver, &mut Vec::new()));
    let offset = driver
        .with_widget_mut(|lane: &mut Scrollable| lane.offset_x())
        .unwrap();
    assert!(
        offset > Metrics::BASE.wheel_line * 3.0,
        "both notches accumulate: {offset}"
    );
    assert!(
        driver.targets().iter().any(|(name, rect)| name != "t2"
            && rect.contains(point)
            && rect.height() > home.height()),
        "the tile now under the pointer grows"
    );
}

#[test]
fn a_resting_pointer_names_the_arriving_shortcut_after_a_wheel_scroll() {
    for reduced in [false, true] {
        let mut driver = crowded_shelf_with(Theme::dark().with_reduce_motion(reduced));
        let rest = driver.targets();
        let point = rest["t2"].center();
        let travel = rest["t6"].center().x - point.x;
        driver.hover_at(point.x, point.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(driver.drawn_tooltip().unwrap().0, "Tile 2");
        // Finish on a face, not in the gutter between two shortcuts.
        driver.scroll(0.0, -travel / f64::from(Metrics::BASE.wheel_line));
        assert!(settle(&mut driver, &mut Vec::new()));
        let tile = driver.targets()["t6"];
        assert!(tile.contains(point), "{tile:?} should cover {point:?}");
        let (label, chip) = driver.drawn_tooltip().expect("the new tile is named");
        assert_eq!(label, "Tile 6");
        // The short test window may flip the chip below a raised face.
        assert!(
            chip.y1 <= tile.y0 || chip.y0 >= tile.y1,
            "{chip:?} overlaps {tile:?}"
        );
        assert!((chip.center().x - tile.center().x).abs() <= 1.0);
    }
}

#[test]
fn scrolling_a_lit_shortcut_out_of_view_lets_the_shelf_sleep() {
    use tilo_process_services::time::testing::with_monotonic_time;

    for theme in [Theme::light(), Theme::dark()] {
        let mut driver = crowded_shelf_with(theme.with_reduce_motion(false));
        let at = driver.targets()["t2"].center();
        driver.hover_at(at.x, at.y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let face = driver.targets()["t2"];
        // Reverse the highlight, then scroll away before it can catch up.
        with_monotonic_time(Instant::now(), || {
            driver.hover_at(face.x0 + 3., at.y);
            driver.hover_at(face.x1 - 3., at.y);
            assert!(driver.next_frame().is_some());
            driver.send(&WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(-420., 0.)),
                phase: TouchPhase::Moved,
            });
        });
        assert!(driver.targets()["t2"].x1 < 0.);
        assert!(settle(&mut driver, &mut Vec::new()));
        driver.hover_at(4., 4.);
        assert!(settle(&mut driver, &mut Vec::new()));
    }
}

#[test]
fn trackpad_drift_does_not_reverse_a_crowded_shelf() {
    let mut driver = crowded_shelf();
    let point = driver.targets()["t2"].center();
    driver.hover_at(point.x, point.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    let stroke = |x, y| WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta: MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(x, y)),
        phase: TouchPhase::Moved,
    };
    let offset = |driver: &mut Driver| driver.widget_mut::<Scrollable>().unwrap().offset_x();
    driver.send(&stroke(1.0, -60.0));
    assert_eq!(offset(&mut driver), 60.0);
    driver.send(&stroke(-40.0, 2.0));
    assert_eq!(offset(&mut driver), 100.0);
    driver.send(&stroke(-2.0, 36.0));
    assert_eq!(offset(&mut driver), 64.0);
}

#[test]
fn new_mail_while_pressing_a_tile_preserves_its_press_and_settles() {
    use tilo_ui_app::widget::{ButtonProps, ButtonRole};
    use tilo_ui_base::component::{Event, Fired, Intent};
    use tilo_ui_base::icons::Icon;
    for role in [ButtonRole::Tile, ButtonRole::Plain] {
        for reduced in [false, true] {
            let taps: tilo_ui_base::Intents<Fired> = tilo_ui_base::Intents::default();
            let mail = |count| ButtonProps {
                role: Some(role),
                label: format!("Mail, {count} new"),
                description: Some(format!("Mail, {count} new")),
                icon: Some(Icon::Mail),
                icon_only: true,
                count: Some(count),
                press: Event::View(Intent::new(&taps, "mail", "press")),
                ..Default::default()
            };
            let mut host = Driver::for_root(
                tilo_ui_app::State::new(),
                <Button as Described>::from_props("mail", mail(3)),
                (56, 56),
                Theme::light().with_reduce_motion(reduced),
            );
            host.relayout();
            let rest = host.targets()["mail"];
            let at = rest.center();
            host.press_and_hold_at(at.x, at.y);
            assert!(host.root_widget().has_held_press());
            assert!(host.root_mut::<Button>().set_props(mail(12)));
            host.relayout();
            assert_eq!(host.targets()["mail"], rest);
            assert!(host.root_widget().has_held_press());
            let mut alert = mail(12);
            alert.description = Some("Mail, 12 new, needs attention".into());
            alert.alert = true;
            assert!(host.root_mut::<Button>().set_props(alert));
            host.relayout();
            assert_eq!(host.targets()["mail"], rest);
            assert!(host.root_widget().has_held_press());
            assert_eq!(
                host.root_mut::<Button>().why_disabled(),
                Some("Mail, 12 new, needs attention")
            );
            host.release_here();
            assert_eq!(taps.take().len(), 1);
            assert!(
                settle(&mut host, &mut Vec::new()),
                "the dock idles after the update"
            );
            assert!(host.root_mut::<Button>().set_props(mail(0)));
            host.relayout();
            assert_eq!(host.targets()["mail"], rest);
            assert!(host.root_mut::<Button>().shows_count(None, false));
            assert_eq!(
                host.root_mut::<Button>().why_disabled(),
                Some("Mail, 0 new")
            );
            let painted = |host: &Driver| {
                host.root_widget()
                    .test_rects()
                    .iter()
                    .any(|(name, _)| name == "count")
            };
            assert_eq!(painted(&host), !reduced);
            // A new delivery during the exit owns the corner immediately.
            assert!(host.root_mut::<Button>().set_props(mail(1)));
            host.relayout();
            assert!(settle(&mut host, &mut Vec::new()));
            assert!(painted(&host));
            assert!(host.root_mut::<Button>().set_props(mail(0)));
            host.relayout();
            assert!(settle(&mut host, &mut Vec::new()));
            assert!(!painted(&host));
            assert_eq!(host.targets()["mail"], rest);
            assert!(!host.root_widget().has_held_press());
        }
    }
}

#[test]
fn plain_mail_keeps_the_counter_corner_and_exposes_the_icon_as_it_rises() {
    let mail = |count| ButtonProps {
        role: Some(ButtonRole::Plain),
        icon: Some(Icon::Mail),
        label: format!("Mail, {count} new"),
        count: Some(count),
        ..tile_props(ControlSize::Small)
    };
    let item = Magnify::from_props(
        "item",
        MagnifyProps {
            scale: Some(1.45),
            zoom: 0.65,
            body: Some(Box::new(<Button as Described>::from_props("mail", mail(9)))),
            ..Default::default()
        },
    );
    let mut host = Driver::for_root(
        tilo_ui_app::State::new(),
        Row::new().push(Box::new(item)),
        (400, 220),
        Theme::dark().with_reduce_motion(false),
    );
    let geometry = |host: &mut Driver| {
        let button = host.widget_mut::<Button>().unwrap();
        let parts: BTreeMap<_, _> = button.test_rects().into_iter().collect();
        let count = parts["count"];
        assert_eq!(count.intersect(button.get_rect()), count);
        (button.get_rect(), parts["icon"], count)
    };
    host.relayout();
    let (rest, icon, single) = geometry(&mut host);
    assert!(single.height() >= 12.0, "{single:?}");
    for n in [10, 128] {
        assert!(host.widget_mut::<Button>().unwrap().set_props(mail(n)));
        host.relayout();
        let (face, glyph, badge) = geometry(&mut host);
        assert_eq!((face, glyph), (rest, icon));
        assert_eq!(badge.x1, single.x1);
        assert_eq!(badge.y0, single.y0);
        assert!(badge.x0 < single.x0);
    }
    let before = geometry(&mut host);
    let at = rest.center();
    host.hover_at(at.x, at.y);
    assert!(settle(&mut host, &mut Vec::new()));
    let (_, grown, badge) = geometry(&mut host);
    assert!(grown.height() > icon.height());
    assert_eq!(badge.size(), before.2.size());
    assert!(badge.y1 <= grown.y0, "{badge:?} covers {grown:?}");
    host.hover_at(395., 215.);
    assert!(settle(&mut host, &mut Vec::new()));
    assert_eq!(geometry(&mut host), before);
}

#[test]
fn a_minimized_app_keeps_live_counts_clear_of_the_picture_and_icon() {
    let props = |count, dot| ButtonProps {
        role: Some(ButtonRole::Tile),
        icon: Some(Icon::Mail),
        count,
        dot,
        ..tile_props(ControlSize::Large)
    };
    let mail = Button::from_props("mail", props(None, false));
    let tile = Magnify::from_props(
        "item",
        MagnifyProps {
            tile: Some("mail".into()),
            scale: Some(1.15),
            destination: Some("inbox".into()),
            body: Some(Box::new(mail)),
            ..Default::default()
        },
    );
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        Row::new().push(Box::new(tile)),
        (240, 100),
        Theme::light().with_reduce_motion(false),
    );
    driver.hover_at(220., 80.);
    assert!(settle(&mut driver, &mut Vec::new()));
    let slot = driver.targets()["mail"];
    let empty = driver.render_rgba();
    for (count, dot) in [
        (Some(3), false),
        (Some(130), false),
        (None, true),
        (None, false),
    ] {
        assert_eq!(
            driver.with_widget_mut(|button: &mut Button| button.set_props(props(count, dot))),
            Some(true)
        );
        driver.relayout();
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(driver.targets()["mail"], slot);
        let pixels = driver.render_rgba();
        assert!(pixels == driver.render_rgba(), "a cached count moved");
        let mut rows = 0;
        for (y, (before, after)) in empty
            .chunks_exact(960)
            .zip(pixels.chunks_exact(960))
            .enumerate()
        {
            if before == after {
                continue;
            }
            rows += 1;
            assert!(
                y >= tilo_ui_base::num::usize_of_f64(slot.y0 + slot.height() * 0.59),
                "count covers picture"
            );
            let right = tilo_ui_base::num::usize_of_f64(slot.center().x + 1.0) * 4;
            assert!(before[right..] == after[right..], "count covers app mark");
        }
        if count.is_some() {
            assert!(rows >= 12, "only {rows} pixels high");
        } else if dot {
            assert!(rows >= 6);
        } else {
            assert_eq!(rows, 0);
        }
    }
}

#[test]
fn the_mail_counter_leaves_more_of_the_enlarged_icon_visible() {
    fn sizes(widget: &dyn Widget) -> Option<(Rect, Rect)> {
        if let Some((_, count)) = widget
            .test_rects()
            .into_iter()
            .find(|(name, _)| name == "count")
        {
            return Some((widget.get_rect(), count));
        }
        widget.children().into_iter().find_map(sizes)
    }
    // At the largest setting a long count and a dot both stay at their
    // readable resting size while the shortcut grows underneath them.
    for (scale, count, capped) in [
        (1.45, Some(3), false),
        (2.0, Some(150), true),
        (2.0, None, true),
    ] {
        let mail = <Button as Described>::from_props(
            "mail",
            ButtonProps {
                role: Some(ButtonRole::Tile),
                icon: Some(Icon::Mail),
                count,
                dot: count.is_none(),
                ..tile_props(ControlSize::Large)
            },
        );
        let item = Magnify::from_props(
            "item",
            MagnifyProps {
                tile: Some("mail".into()),
                scale: Some(scale),
                zoom: 0.65,
                body: Some(Box::new(mail)),
                ..Default::default()
            },
        );
        let mut host = Driver::for_root(
            tilo_ui_app::State::new(),
            Row::new().push(Box::new(item)),
            (400, 220),
            Theme::light().with_reduce_motion(false),
        );
        host.relayout();
        let (rest, badge) = sizes(host.root_widget()).unwrap();
        let at = rest.center();
        host.hover_at(at.x, at.y);
        assert!(settle(&mut host, &mut Vec::new()));
        let (grown, counter) = sizes(host.root_widget()).unwrap();
        assert!(grown.height() > rest.height());
        if capped {
            assert_eq!(counter.size(), badge.size());
        } else {
            assert!(counter.height() > badge.height());
        }
        assert!(counter.height() / grown.height() < badge.height() / rest.height());
        assert_eq!(counter.intersect(grown), counter);
        host.hover_at(395., 215.);
        assert!(settle(&mut host, &mut Vec::new()));
        assert_eq!(sizes(host.root_widget()), Some((rest, badge)));
    }
}

#[test]
fn switching_active_tiles_changes_only_paint_and_settles() {
    for (theme, animates) in [
        (Theme::light(), true),
        (Theme::dark(), true),
        (Theme::light().with_reduce_motion(true), false),
        (Theme::high_contrast(), false),
    ] {
        let high_contrast = theme.tokens.colors.palette.high_contrast;
        let props = |active| MagnifyProps {
            active,
            tile: Some("folder".into()),
            ..Default::default()
        };
        let item = Magnify::from_props(
            "item",
            MagnifyProps {
                body: Some(Box::new(Button::icon_only("files", Icon::Folder, "Files"))),
                ..props(false)
            },
        );
        let mut driver = Driver::for_root(
            tilo_ui_app::State::new(),
            Row::new().push(Box::new(item)),
            (240, 100),
            theme,
        );
        driver.hover_at(220., 80.);
        assert!(settle(&mut driver, &mut Vec::new()));
        let start = driver.targets()["files"];
        let idle = driver.render_rgba();
        for active in [true, false] {
            assert_eq!(
                driver.with_widget_mut(|item: &mut Magnify| item.set_props(props(active))),
                Some(true)
            );
            driver.relayout();
            assert_eq!(
                driver.with_widget_mut(|item: &mut Magnify| Widget::needs_animation_frame(item)),
                Some(animates)
            );
            assert!(settle(&mut driver, &mut Vec::new()));
            assert_eq!(driver.targets()["files"], start);
            let frame = driver.render_rgba();
            assert_eq!(frame != idle, active);
            if active && !high_contrast {
                // The focus light belongs below the icon's midpoint.
                // Contrast themes deliberately outline the whole face.
                let middle = tilo_ui_base::num::usize_of_f64(start.center().y);
                assert!(frame[..middle * 240 * 4] == idle[..middle * 240 * 4]);
            }
        }
    }
}

/// The small end of the zoom slider and a crowded shelf both leave
/// very little travel. Check the painted plate below the raised icon.
#[test]
fn small_magnification_keeps_a_hover_cue_until_the_artwork_can_rise() {
    use tilo_ui_base::num::usize_of_f64;

    for theme in [Theme::dark(), Theme::light()] {
        let hover = |zoom| {
            let item = Magnify::from_props(
                "item",
                MagnifyProps {
                    tile: Some("mail".into()),
                    zoom,
                    body: Some(Box::new(
                        Button::icon_only("mail", Icon::Mail, "Mail")
                            .role(ButtonRole::Tile)
                            .control_size(ControlSize::Large),
                    )),
                    ..Default::default()
                },
            );
            let mut driver = Driver::for_root(
                tilo_ui_app::State::new(),
                Row::new().push(Box::new(item)),
                (240, 140),
                theme.clone(),
            );
            driver.hover_at(210., 110.);
            assert!(settle(&mut driver, &mut Vec::new()));
            let rest = driver.targets()["mail"];
            let idle = driver.render_rgba_transparent();
            let point = rest.center();
            driver.hover_at(point.x, point.y);
            assert!(settle(&mut driver, &mut Vec::new()));
            let tile = driver.targets()["mail"];
            let x = usize_of_f64(tile.center().x);
            let y = usize_of_f64(tile.y1 - 1.);
            let alpha = driver.render_rgba_transparent()[4 * (240 * y + x) + 3];
            driver.hover_at(210., 110.);
            assert!(settle(&mut driver, &mut Vec::new()));
            assert!(driver.render_rgba_transparent() == idle);
            alpha
        };
        let fixed = hover(0.0);
        let small = hover(0.05);
        let full = hover(0.65);
        assert!(fixed > small && small > full, "{fixed} {small} {full}");
    }
}

#[test]
fn a_fixed_tile_tracks_light_without_moving_and_reduced_motion_keeps_a_stationary_cue() {
    check_stationary_hover(None);
}

#[test]
fn a_minimized_window_highlights_its_frame_even_without_magnification() {
    check_stationary_hover(Some("mail-window"));
}

fn check_stationary_hover(destination: Option<&str>) {
    for theme in [
        Theme::dark(),
        Theme::dark().with_reduce_motion(true),
        Theme::high_contrast().with_reduce_motion(true),
        Theme::light().with_high_contrast().with_reduce_motion(true),
    ] {
        let reduced = theme.motion().reduced();
        let icon = Button::from_props(
            "tile",
            ButtonProps {
                role: Some(ButtonRole::Tile),
                icon: Some(Icon::Mail),
                ..tile_props(ControlSize::Large)
            },
        );
        let item = Magnify::from_props(
            "item",
            MagnifyProps {
                tile: Some("mail".into()),
                destination: destination.map(str::to_owned),
                zoom: if reduced { 0.65 } else { 0.0 },
                body: Some(Box::new(icon)),
                ..Default::default()
            },
        );
        let mut driver = Driver::for_root(
            tilo_ui_app::State::new(),
            Row::new().push(Box::new(item)),
            (240, 120),
            theme,
        );
        driver.hover_at(210., 90.);
        assert!(settle(&mut driver, &mut Vec::new()));
        let rest = driver.targets()["tile"];
        let idle = driver.render_rgba();
        let x = |fraction: f64| rest.x0 + rest.width() * fraction;
        driver.hover_at(x(0.2), rest.center().y);
        assert!(settle(&mut driver, &mut Vec::new()));
        let left = driver.render_rgba();
        // A fast traverse should carry the highlight across the face,
        // without displacing the button or the live preview.
        let start = Instant::now();
        let mut frame = |ms| {
            tilo_process_services::time::testing::with_monotonic_time(
                start + Duration::from_millis(ms),
                || {
                    if ms == 0 {
                        driver.hover_at(x(0.8), rest.center().y);
                    }
                    driver.poll_frame().unwrap();
                    assert_eq!(driver.targets()["tile"], rest);
                    driver.render_rgba()
                },
            )
        };
        let first = frame(0);
        let midway = frame(24);
        let right = frame(500);
        assert!(left == first, "light jumped across the tile on input");
        assert_eq!(midway == first, reduced);
        assert_eq!(midway == right, reduced);
        assert!(left != idle, "hover must remain visible");
        if destination.is_some() {
            // A live preview may cover the well. Feedback must reach the
            // window frame itself, above the app badge.
            let rows = left.chunks_exact(240 * 4).zip(idle.chunks_exact(240 * 4));
            assert!(rows.enumerate().any(|(y, (a, b))| {
                f64::from(u32::try_from(y).unwrap()) < rest.center().y && a != b
            }));
        }
        assert_eq!(left == right, reduced);
        if !reduced {
            // Reverse across the face before the outgoing reflection fades.
            // At the same frame time its pixels must stay where they were.
            let exit = start + Duration::from_millis(600);
            tilo_process_services::time::testing::with_monotonic_time(exit, || {
                driver.hover_at(210., 90.);
                assert!(driver.render_rgba() != idle, "light vanished on exit");
            });
            let back = exit + Duration::from_millis(16);
            tilo_process_services::time::testing::with_monotonic_time(back, || {
                driver.poll_frame().unwrap();
                let fading = driver.render_rgba();
                assert!(fading != idle && fading != right);
                driver.hover_at(x(0.2), rest.center().y);
                assert!(driver.render_rgba() == fading, "returning light jumped");
            });
        }
        driver.hover_at(210., 90.);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert!(driver.render_rgba() == idle);
    }
}

#[test]
fn a_centered_dock_keeps_the_drawn_shortcut_when_a_preview_comes_and_goes() {
    use tilo_ui_app::widget::arrange::{Distribute, Part, Row as Shelf};
    use tilo_ui_base::motion::{frame_now, note_source};

    fn dock_row(root: &mut Shelf) -> &mut Shelf {
        root.child_mut(0)
            .and_then(|row| row.as_any_mut())
            .and_then(|row| row.downcast_mut::<Shelf>())
            .expect("dock row")
    }
    let face = |key: &str, preview: bool| {
        Box::new(Magnify::from_props(
            key,
            MagnifyProps {
                growth: None,
                active: false,
                keep: None,
                destination: preview.then(|| "plan".to_owned()),
                preview: None,
                scale: Some(1.25),
                tile: Some("notes".to_owned()),
                zoom: 0.0,
                axis: None,
                body: Some(Box::new(Button::icon_only(key, Icon::X, key))),
            },
        ))
    };
    for (at, reduced) in [
        (Distribute::Center, false),
        (Distribute::End, false),
        (Distribute::Center, true),
    ] {
        let shelf = Shelf::row().push(face("notes", false));
        let root = Shelf::row()
            .fill_width()
            .distribute(at)
            .push(Box::new(shelf));
        let theme = if reduced {
            Theme::light().with_reduce_motion(true)
        } else {
            Theme::dark()
        };
        let mut driver = Driver::for_root(tilo_ui_app::State::new(), root, (600, 140), theme);
        driver.relayout();
        let drawn = |driver: &mut Driver, now| {
            dock_row(driver.widget_mut::<Shelf>().expect("band")).drawn(now)
        };
        let start = frame_now();
        let original = drawn(&mut driver, start)[0].rect;
        note_source(MotionSource::Pointer);
        driver
            .with_widget_mut(|shelf: &mut Shelf| {
                dock_row(shelf).insert(1, Part::new(face("restore", true)));
            })
            .expect("add preview");
        let first = drawn(&mut driver, start);
        if !reduced {
            driver.click_at(original.center().x, original.center().y);
            assert_eq!(
                driver
                    .focused_access_node()
                    .and_then(|node| node.name)
                    .as_deref(),
                Some("notes"),
                "the visible shortcut owns the press while the preview arrives"
            );
        }
        assert!(settle(&mut driver, &mut Vec::new()));
        let full = drawn(&mut driver, frame_now());
        assert!(
            full[0].rect.x0 < original.x0 - 10.0,
            "{at:?}: {original:?} to {full:?}"
        );
        if reduced {
            assert_eq!(first, full);
            continue;
        }
        assert_eq!(first[0].rect, original);
        let restore = frame_now();
        note_source(MotionSource::Pointer);
        assert_eq!(
            driver.with_widget_mut(|shelf: &mut Shelf| dock_row(shelf).remove(1)),
            Some(true)
        );
        let leaving = drawn(&mut driver, restore);
        assert_eq!(leaving[0].rect, full[0].rect);
        assert!(leaving[1].leaving);
        assert_eq!(leaving[1].rect, full[1].rect);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(drawn(&mut driver, frame_now())[0].rect, original);
    }
}

#[test]
fn a_floating_docks_rim_moves_with_the_running_apps_and_reverses_in_place() {
    use tilo_process_services::time::testing::with_monotonic_time;
    use tilo_ui_app::widget::arrange::{Distribute, Part, Row as Shelf};
    use tilo_ui_base::motion::note_source;

    let face = |id: &str| {
        Box::new(Magnify::from_props(
            id,
            MagnifyProps {
                growth: None,
                active: false,
                keep: None,
                destination: None,
                preview: None,
                scale: Some(1.25),
                tile: Some(id.to_owned()),
                zoom: 0.0,
                axis: None,
                body: Some(Box::new(Button::icon_only(id, Icon::X, id))),
            },
        ))
    };
    let width = |driver: &Driver| {
        let (width, _) = driver.device_size();
        driver
            .render_rgba_transparent()
            .chunks_exact(width as usize * 4)
            .map(|line| line.chunks_exact(4).filter(|px| px[3] > 128).count())
            .max()
            .unwrap()
    };
    for theme in [
        Theme::dark(),
        Theme::light(),
        Theme::light().with_reduce_motion(true),
    ] {
        let reduced = theme.motion().reduced();
        let shelf = Shelf::row().push(face("notes")).push(face("mail"));
        let chrome = ChromeBody::from_props(
            "dock",
            ChromeProps {
                name: Some("Dock".to_owned()),
                shape: Some(ChromeShape::Rounded),
                edge: Some(ChromeEdge::Bottom),
                material: None,
                over: None,
                reserve: true,
                bare: false,
                selected: false,
                body: Some(Box::new(shelf)),
            },
        );
        let root = Shelf::row()
            .fill_width()
            .distribute(Distribute::Center)
            .push(Box::new(chrome));
        let mut driver = Driver::for_root(tilo_ui_app::State::new(), root, (480, 120), theme);
        driver.relayout();
        let initial = width(&driver);
        let change = |driver: &mut Driver, add: bool| {
            note_source(MotionSource::Pointer);
            driver
                .with_widget_mut(|dock: &mut ChromeBody| {
                    let row = tilo_ui_base::widget::Decorator::inner_mut(dock)
                        .child_mut()
                        .and_then(|child| child.as_any_mut())
                        .and_then(|item| item.downcast_mut::<Shelf>())
                        .expect("running apps");
                    if add {
                        row.insert(2, Part::new(face("tasks")));
                    } else {
                        assert!(row.remove(2));
                    }
                })
                .expect("floating dock");
        };
        let start = Instant::now();
        with_monotonic_time(start, || change(&mut driver, true));
        let first = width(&driver);
        if reduced {
            assert!(first > initial + 20, "{initial} to {first}");
            continue;
        }
        assert_eq!(initial, first);
        with_monotonic_time(start + Duration::from_millis(52), || {
            driver.relayout();
            let mid = width(&driver);
            assert!(mid > initial && mid < initial + 50, "{initial} to {mid}");
            change(&mut driver, false);
            assert_eq!(width(&driver), mid);
        });
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(width(&driver), initial);
    }
}

#[test]
fn a_lone_shortcut_keeps_its_target_while_the_tray_fades_and_reverses() {
    use tilo_process_services::time::testing::with_monotonic_time;

    let coverage = |driver: &Driver| {
        driver
            .render_rgba_transparent()
            .chunks_exact(4)
            .map(|pixel| u64::from(pixel[3]))
            .sum::<u64>()
    };
    for reduced in [false, true] {
        let mut driver = Driver::new_with_theme(
            tilo_ui_app::State::new(),
            Box::new(bottom_shelf(Box::new(scaled_dock(0.55, 1, Some(1.2))))),
            (150, 110),
            Theme::dark().with_reduce_motion(reduced),
        );
        driver.relayout();
        let target = driver.targets()["t0"];
        let full = coverage(&driver);
        let change = |driver: &mut Driver, bare: bool| {
            driver
                .with_widget_mut(|dock: &mut ChromeBody| {
                    assert!(dock.set_props(ChromeProps {
                        shape: Some(ChromeShape::Rounded),
                        reserve: true,
                        bare,
                        ..Default::default()
                    }));
                })
                .expect("dock");
            assert_eq!(driver.targets()["t0"], target);
        };
        let start = Instant::now();
        with_monotonic_time(start, || {
            change(&mut driver, true);
            if reduced {
                assert!(coverage(&driver) < full);
            } else {
                assert_eq!(coverage(&driver), full);
            }
        });
        with_monotonic_time(start + Duration::from_millis(50), || {
            driver.relayout();
            let mid = coverage(&driver);
            assert!(mid > 0 && mid < full);
            change(&mut driver, false);
            assert_eq!(coverage(&driver), if reduced { full } else { mid });
        });
        assert!(settle(&mut driver, &mut Vec::new()));
        assert_eq!(coverage(&driver), full);
        change(&mut driver, true);
        assert!(settle(&mut driver, &mut Vec::new()));
        assert!(coverage(&driver) < full);
        driver.click_at(target.center().x, target.center().y);
        assert_eq!(
            driver
                .focused_access_node()
                .and_then(|node| node.name)
                .as_deref(),
            Some("Tile 0")
        );
    }
}

#[test]
fn the_glass_dock_has_one_lit_edge_above_a_smooth_face() {
    use tilo_ui_base::num::usize_of_f64;

    let mut driver = shelf_driver(Theme::dark());
    driver
        .with_widget_mut(|dock: &mut ChromeBody| {
            assert!(dock.set_props(ChromeProps {
                shape: Some(ChromeShape::Rounded),
                material: Some(ChromeMaterial::Glass),
                reserve: true,
                ..Default::default()
            }));
        })
        .unwrap();
    let band = Widget::get_rect(driver.widget_mut::<ChromeBody>().unwrap());
    let (width, _) = driver.device_size();
    let pixels = driver.render_rgba();
    // Sample the flat span, away from rounded corners and the tiles.
    let x = usize_of_f64(band.center().x);
    let green = |y: f64| pixels[4 * (usize_of_f64(y) * width as usize + x) + 1];
    for (edge, inward) in [(band.y0, 1.), (band.y1 - 1., -1.)] {
        let rim = green(edge);
        let next = green(edge + inward);
        let face = green(edge + 2. * inward);
        assert!(rim > next, "missing edge at {edge}: {rim}, {next}, {face}");
        assert!(
            next.abs_diff(face) < 10,
            "double edge at {edge}: {rim}, {next}, {face}"
        );
    }
}

#[test]
fn fitting_a_dock_under_a_still_pointer_keeps_its_new_thickness_on_exit() {
    use tilo_ui_app::widget::arrange::{Distribute, Row as Shelf};

    let tray = bottom_shelf(Box::new(scaled_dock(0.6, 1, Some(1.0))));
    let root = Shelf::row()
        .fill_width()
        .distribute(Distribute::Center)
        .push(Box::new(tray));
    let mut driver = Driver::for_root(
        tilo_ui_app::State::new(),
        root,
        (480, 150),
        Theme::dark().with_reduce_motion(false),
    );
    driver.relayout();
    let band = |d: &mut Driver| Widget::get_rect(d.widget_mut::<ChromeBody>().unwrap()).height();
    let initial = band(&mut driver);
    let at = driver.targets()["t0"].center();
    driver.hover_at(at.x, at.y);
    assert!(settle(&mut driver, &mut Vec::new()));
    driver
        .with_widget_mut(|tile: &mut Magnify| {
            assert!(tile.set_props(MagnifyProps {
                tile: Some("app-0".to_owned()),
                scale: Some(1.4),
                zoom: 0.6,
                ..Default::default()
            }));
        })
        .unwrap();
    assert!(settle(&mut driver, &mut Vec::new()));
    let fitted = band(&mut driver);
    let raised = driver.targets()["t0"].height();
    driver.hover_at(470., 135.);
    assert!(settle(&mut driver, &mut Vec::new()));
    assert!(raised > driver.targets()["t0"].height() + 4.);
    assert!(
        fitted > initial + 4.,
        "the tray resized from {initial} to {fitted}"
    );
    assert_eq!(band(&mut driver), fitted);
}
