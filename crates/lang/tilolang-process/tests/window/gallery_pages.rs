//! The gallery's charts pages, its states page and its radio buttons, reached as a person reaches
//! them (the sidebar's row, picked), at a laptop's width and a phone's: every chart is laid out with
//! room of its own, none over another, and is sent to the web page as its own figure; each state
//! sample is the control drawn still and inert; a radio group chooses through the action its radio
//! performs.

use crate::change_marks::TestApp;
use tilolang_process::window::app::TlApp;
use ui::a11y::{Action, Role};
use ui::composition::page::Page;
use ui::composition::{Composed, Composition};
use ui::headless::Driver;

use super::gallery_html::{nodes, row, shows, until};

/// Each charts page and the charts it shows.
const CHARTS: [(&str, &[&str]); 3] = [
    (
        "Trends and series",
        &[
            "CartesianPlot",
            "CategoryChart",
            "CandlestickChart",
            "RangeChart",
        ],
    ),
    (
        "Shares and shapes",
        &[
            "DistributionChart",
            "PolarAreaChart",
            "RadarChart",
            "FunnelChart",
            "Heatmap",
            "PieChart",
        ],
    ),
    (
        "Flows and trees",
        &["SunburstChart", "Treemap", "SankeyChart", "ChordChart"],
    ),
];

/// A laptop's window and a phone's.
const SIZES: [(u32, u32); 2] = [(1280, 800), (390, 844)];

/// The control named `name` that `composition` offers assistive technology, as a widget path and
/// the target its press goes to.
fn offered(composition: &Composition, role: Role, name: &str) -> Option<(String, Option<String>)> {
    fn find<'a>(
        access: &'a ui::a11y::AccessNode,
        role: Role,
        name: &str,
    ) -> Option<&'a ui::a11y::AccessNode> {
        if access.role == role && access.name.as_deref() == Some(name) && !access.state.hidden {
            return Some(access);
        }
        access
            .children
            .iter()
            .find_map(|child| find(child, role, name))
    }
    nodes(composition).into_iter().find_map(|node| {
        let target = find(node.semantics.as_ref()?, role, name)?
            .action_target
            .clone();
        let widget = node
            .path
            .split_once('#')
            .map_or(node.path.as_str(), |(widget, _)| widget);
        Some((widget.to_owned(), target))
    })
}

/// Press what `composition` offers as `widget` and `target`, as a person's press does.
fn press(harness: &mut Driver, (widget, target): (String, Option<String>), what: &str) {
    harness
        .perform_semantic_named(&widget, target.as_deref(), &Action::Activate)
        .unwrap_or_else(|refused| panic!("a press on {what} is taken: {refused}"));
}

/// Pick `place` in the sidebar, as a person does, and wait for it to show: on a phone, where a
/// page stands over the places, they go Back to them first.
fn pick(harness: &mut Driver, place: &str) -> Composition {
    let composition = until(
        harness,
        "the sidebar lists its places, or Back to them",
        |composition| {
            row(composition, place).is_some()
                || offered(composition, Role::Button, "Back").is_some()
        },
    );
    if row(&composition, place).is_none() {
        let back = offered(&composition, Role::Button, "Back").expect("Back to the places");
        press(harness, back, "Back");
    }
    let composition = until(harness, "the sidebar lists its places", |composition| {
        row(composition, place).is_some()
    });
    let picked = row(&composition, place).unwrap_or_else(|| panic!("the sidebar lists {place}"));
    let target = picked
        .semantics
        .as_ref()
        .and_then(|access| access.action_target.clone());
    let widget = picked
        .path
        .split_once('#')
        .map_or(picked.path.as_str(), |(widget, _)| widget)
        .to_owned();
    press(harness, (widget, target), &format!("{place}'s row"));
    until(
        harness,
        &format!("{place} shows once picked"),
        |composition| shows(composition, place),
    )
}

fn rect(node: &Composed) -> ui::kurbo::Rect {
    let [x, y, width, height] = node.rect;
    ui::kurbo::Rect::new(x, y, x + width, y + height)
}

/// The nodes of `composition` that are `widget`.
/// The radio group that asks how the report is sent.
fn report_group(composition: &Composition) -> Option<&Composed> {
    named(composition, "RadioGroup").into_iter().find(|group| {
        group
            .semantics
            .as_ref()
            .is_some_and(|access| access.name.as_deref() == Some("Send the report by"))
    })
}

/// The radios a radio group offers, as assistive technology reads them: one widget draws them
/// all, so they are its semantics' children, not widgets of their own.
fn radios_of(group: &Composed) -> Vec<&ui::a11y::AccessNode> {
    group
        .semantics
        .iter()
        .flat_map(|access| &access.children)
        .filter(|access| access.role == Role::RadioButton)
        .collect()
}

fn named<'a>(composition: &'a Composition, widget: &str) -> Vec<&'a Composed> {
    nodes(composition)
        .into_iter()
        .filter(|node| node.widget == widget)
        .collect()
}

#[test]
fn every_chart_has_room_of_its_own_at_any_width() {
    crate::support::installed("gallery");
    for size in SIZES {
        let mut app = TestApp::<TlApp>::drive_at("custom", size).expect("the scenario stages");
        let harness = app.harness();
        for (place, charts) in CHARTS {
            let _ = pick(harness, place);
            let composition = until(
                harness,
                &format!("{place} lays out its charts at {size:?}"),
                |composition| {
                    charts
                        .iter()
                        .all(|chart| !named(composition, chart).is_empty())
                },
            );
            let mut laid: Vec<(String, ui::kurbo::Rect)> = Vec::new();
            for chart in charts {
                for node in named(&composition, chart) {
                    let at = rect(node);
                    assert!(
                        at.width() >= 120.0 && at.height() >= 80.0,
                        "{place} at {size:?}: {} stands at {at:?}, too small to read",
                        node.path
                    );
                    assert!(
                        at.x1 <= f64::from(size.0) + 0.5,
                        "{place} at {size:?}: {} runs past the window's edge: {at:?}",
                        node.path
                    );
                    laid.push((node.path.clone(), at));
                }
            }
            for (at, (path, one)) in laid.iter().enumerate() {
                for (other_path, other) in laid.iter().skip(at + 1) {
                    let shared = one.intersect(*other);
                    assert!(
                        shared.width() <= 0.5 || shared.height() <= 0.5,
                        "{place} at {size:?}: {path} and {other_path} overlap"
                    );
                }
            }
            let html = Page::new().render(&composition);
            for chart in charts {
                assert!(
                    html.contains(&format!("data-w=\"{chart}\"")),
                    "{place} at {size:?}: the page is sent the {chart}"
                );
            }
        }
    }
}

#[test]
fn the_states_page_draws_each_control_still_in_its_state() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("states", (1280, 800)).expect("the scenario stages");
    let harness = app.harness();
    let composition = pick(harness, "States");
    // Each sample is a picture of the control drawn in its state: on a page too, with nothing in
    // it to press or type into.
    let samples = named(&composition, "InState");
    assert!(
        samples.len() >= 40,
        "the page shows each control at rest, hovered, pressed and focused: {} samples",
        samples.len()
    );
    assert!(
        samples
            .iter()
            .all(|sample| sample.picture.is_some() && sample.children.is_empty()),
        "every sample is a picture of its paint"
    );
    let html = Page::new().render(&composition);
    assert!(
        html.matches("data-w=\"InState\"").count() >= samples.len(),
        "the page is sent every sample"
    );
    // A sample is a picture of a control, not one to use: what it would say to assistive
    // technology is hidden, and with it from the keyboard's walk.
    let samples: Vec<_> = ui::headless::test_support::semantic_nodes(harness)
        .into_iter()
        .filter(|(_, node)| node.role == Role::Button && node.name.as_deref() == Some("Save"))
        .collect();
    assert!(
        samples.len() >= 5,
        "the primary button's samples are in the tree"
    );
    assert!(
        samples
            .iter()
            .all(|(_, node)| node.state.hidden && !node.state.focusable),
        "no sample button is offered to assistive technology or the keyboard: {samples:?}"
    );
}

#[test]
fn a_radio_group_chooses_by_its_radios() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("controls", (1280, 800)).expect("the scenario stages");
    let harness = app.harness();
    let composition = pick(harness, "Controls");
    let groups = named(&composition, "RadioGroup");
    assert_eq!(groups.len(), 2, "the controls page shows two radio groups");
    // Named, not counted: the walk of the page's parts gives no order between siblings.
    let report = report_group(&composition).expect("the controls page asks how to send the report");
    let group = report.path.clone();
    let radios: Vec<(Option<String>, Option<bool>, bool)> = radios_of(report)
        .into_iter()
        .map(|access| {
            (
                access.action_target.clone(),
                access.state.checked,
                access.state.disabled,
            )
        })
        .collect();
    assert_eq!(
        radios.len(),
        3,
        "the report's group offers three radios: {:#?}",
        report.semantics
    );
    assert_eq!(radios[0].1, Some(true), "the first is chosen");
    assert!(radios[2].2, "the third cannot be chosen");
    let html = Page::new().render(&composition);
    assert!(
        html.matches("type=\"radio\"").count() >= 5,
        "the page gives each radio an input of its own"
    );
    let second = radios[1]
        .0
        .clone()
        .expect("a radio is acted on by its target");
    harness
        .perform_semantic_named(&group, Some(&second), &Action::Activate)
        .unwrap_or_else(|refused| panic!("the second radio is chosen: {refused}"));
    let _ = until(harness, "the second radio shows chosen", |composition| {
        report_group(composition).is_some_and(|group| {
            radios_of(group)
                .get(1)
                .is_some_and(|access| access.state.checked == Some(true))
        })
    });
}

/// Whether `point` stands in `rect`, a `Composed`'s `[x, y, width, height]`.
fn holds(rect: [f64; 4], (x, y): (f64, f64)) -> bool {
    let [left, top, width, height] = rect;
    (left..=left + width).contains(&x) && (top..=top + height).contains(&y)
}

/// Every scroller in `composition` that has an offset to read.
fn scrollers(composition: &Composition) -> Vec<&Composed> {
    nodes(composition)
        .into_iter()
        .filter(|node| node.widget == "Scrollable" && node.scroll.is_some())
        .collect()
}

/// The scroller that shows the page's content at `point`: the one under the pointer whose
/// content is taller than its viewport.
fn content_scroller_at(composition: &Composition, point: (f64, f64)) -> Option<&Composed> {
    scrollers(composition).into_iter().find(|node| {
        holds(node.rect, point)
            && node
                .scroll
                .is_some_and(|[_, content, viewport]| content > viewport + 1.0)
    })
}

/// Every scroller of `composition` with its box and offset, for a failure to say what stood
/// where.
fn describe(composition: &Composition) -> String {
    scrollers(composition)
        .iter()
        .map(|node| {
            let (path, rect, scroll) = (&node.path, node.rect, node.scroll);
            format!("{path} rect={rect:?} scroll={scroll:?}")
        })
        .collect::<Vec<_>>()
        .join("\n  ")
}

/// The wheel over a long page's content moves it: the harness hands the window the wheel a real
/// one gets, at the pointer it last saw, and the page under it scrolls. The next page the sidebar
/// picks opens at its top, not where the person left the one before it.
#[test]
fn the_wheel_over_the_page_scrolls_its_content_and_the_next_page_opens_at_its_top() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("controls", (1280, 800)).expect("the scenario stages");
    let harness = app.harness();
    let composition = pick(harness, "Controls");
    // The content column's right edge: over the page, not the sidebar.
    let point = (1270.0, 400.0);
    let page = content_scroller_at(&composition, point).unwrap_or_else(|| {
        panic!(
            "the page's content scrolls under {point:?}:\n  {}",
            describe(&composition)
        )
    });
    let path = page.path.clone();
    let start = page.scroll.expect("its offset")[0];
    assert!(
        start.abs() < f64::EPSILON,
        "the page starts at its top, not at {start}:\n  {}",
        describe(&composition)
    );
    harness.hover_at(point.0, point.1);
    harness.scroll(0.0, -3.0);
    let composition = until(
        harness,
        "the wheel moves the page's content",
        |composition| {
            scrollers(composition).into_iter().any(|node| {
                node.path == path && node.scroll.is_some_and(|[offset, ..]| offset > 0.0)
            })
        },
    );
    let offset = scrollers(&composition)
        .into_iter()
        .find(|node| node.path == path)
        .and_then(|node| node.scroll)
        .expect("the page's scroller")[0];
    assert!(offset > 0.0, "the wheel moves the page's content: {offset}");

    let composition = pick(harness, "Feedback");
    let next = content_scroller_at(&composition, point).unwrap_or_else(|| {
        panic!(
            "the next page's content scrolls under {point:?}:\n  {}",
            describe(&composition)
        )
    });
    let offset = next.scroll.expect("its offset")[0];
    assert!(
        offset.abs() < f64::EPSILON,
        "the next page opens at its top, not at {offset}:\n  {}",
        describe(&composition)
    );
}

/// Each page the walk visits in turn, and a heading only that page shows.
const VISITS: [(&str, &str); 6] = [
    ("Basics", "Rich text and a quote"),
    ("Controls", "Boxes and switches"),
    ("Feedback", "Toolbar"),
    ("States", "Primary button"),
    ("Backlog", "Add an item to the backlog"),
    ("Release board", "Doing"),
];

#[test]
fn one_window_shows_each_page_it_is_switched_to_in_turn() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("custom", (1280, 800)).expect("the scenario stages");
    let harness = app.harness();
    for (place, heading) in VISITS {
        let _ = pick(harness, place);
        let _ = until(
            harness,
            &format!("{place}, once picked, shows {heading:?}"),
            |composition| shows(composition, heading),
        );
    }
}

/// Every section of `composition`'s page, leftmost first: where the page's content starts.
fn sections_x(composition: &Composition) -> f64 {
    nodes(composition)
        .into_iter()
        .filter(|node| node.widget == "Section")
        .map(|node| node.rect[0])
        .fold(f64::INFINITY, f64::min)
}

/// The Places page stands at the page's inset as every other page does, and its canvas shows
/// whole every place the page puts on it: a person sees the sample without panning for it.
#[test]
fn the_places_page_starts_at_the_inset_and_shows_its_canvas_whole() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("basics", (1280, 800)).expect("the scenario stages");
    let harness = app.harness();
    let inset = sections_x(&pick(harness, "Data"));
    let places = pick(harness, "Places");
    let canvas_x = sections_x(&places);
    assert!(
        inset.is_finite() && (canvas_x - inset).abs() < 0.5,
        "Places' sections start at {canvas_x}, every other page's at {inset}"
    );
    let all = nodes(&places);
    let canvas = all
        .iter()
        .find(|node| {
            node.widget == "Map"
                && node
                    .semantics
                    .as_ref()
                    .and_then(|access| access.name.as_deref())
                    == Some("Places")
        })
        .expect("the page shows its canvas");
    let [cx, cy, cw, ch] = canvas.rect;
    let mut cards = Vec::new();
    let mut pending: Vec<&Composed> = canvas.children.iter().collect();
    while let Some(node) = pending.pop() {
        if matches!(node.widget.as_str(), "Card" | "Place" | "WindowFrame") {
            cards.push(node);
        }
        pending.extend(&node.children);
    }
    assert_eq!(
        cards.len(),
        4,
        "the canvas holds its four places: {:?}",
        cards.iter().map(|node| &node.widget).collect::<Vec<_>>()
    );
    for card in cards {
        let [x, y, w, h] = card.rect;
        assert!(
            x >= cx - 0.5 && y >= cy - 0.5 && x + w <= cx + cw + 0.5 && y + h <= cy + ch + 0.5,
            "{} at {:?} stands whole inside the canvas at {:?}",
            card.widget,
            card.rect,
            canvas.rect
        );
    }
}

/// How light the frame drawn last is within `rect`, from 0 (black) to 1 (white).
fn lightness(harness: &Driver, [x, y, w, h]: [f64; 4]) -> f64 {
    let (width, _) = harness.device_size();
    let scale = f64::from(width) / f64::from(harness.viewport().0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixels"
    )]
    let at = |value: f64| (value * scale).round() as usize;
    let rgba = harness.render_rgba();
    let pixels: Vec<&[u8]> = rgba.chunks_exact(4).collect();
    let (mut sum, mut count) = (0.0, 0.0);
    for row in pixels.chunks_exact(width as usize).skip(at(y)).take(at(h)) {
        for pixel in row.iter().skip(at(x)).take(at(w)) {
            sum += 0.2126 * f64::from(pixel[0])
                + 0.7152 * f64::from(pixel[1])
                + 0.0722 * f64::from(pixel[2]);
            count += 255.0;
        }
    }
    sum / count
}

/// Places, open in the light, turns dark when the session tells the window so, as it tells a
/// window it shows: its page, its canvas and its map of the world all draw dark.
#[test]
fn places_open_in_the_light_turns_dark_whole_when_the_session_says_so() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("basics", (1280, 1600)).expect("the scenario stages");
    let harness = app.harness();
    let tell = |harness: &mut Driver, theme: &ui::Theme| {
        let message = ui::floating_surface::FloatingSurfaceHostMessage::appearance_with_theme(
            &tilo_ui_base::WindowAppearance::default(),
            theme,
            None,
        );
        harness.app_mut().test_deliver_host_message(message);
        harness.settle_for_capture(tilo_process_services::time::Duration::from_millis(600));
    };
    tell(harness, &ui::Theme::light());
    let places = pick(harness, "Places");
    let map = |name: &str| {
        nodes(&places)
            .into_iter()
            .find(|node| {
                node.widget == "Map"
                    && node
                        .semantics
                        .as_ref()
                        .and_then(|access| access.name.as_deref())
                        == Some(name)
            })
            .unwrap_or_else(|| panic!("the page shows the map {name:?}"))
            .rect
    };
    let regions = [
        ("page", [0.0, 0.0, 1280.0, 1600.0]),
        ("canvas", map("Places")),
        ("world", map("Berlin")),
    ];
    let light = regions.map(|(name, rect)| (name, lightness(harness, rect)));
    tell(harness, &ui::Theme::dark());
    let dark = regions.map(|(name, rect)| (name, lightness(harness, rect)));
    for ((name, before), (_, after)) in light.iter().zip(&dark) {
        assert!(
            *before > 0.5 && *after < 0.5,
            "{name} draws light then dark: {light:?} then {dark:?}"
        );
    }
}

/// The person's Reduce transparency reaches a window the session tells it to: the window frame's
/// pill on the Places canvas stops sampling what lies below it. A window whose frames are drawn on
/// the CPU draws so too.
#[test]
fn a_window_told_reduce_transparency_samples_no_backdrop() {
    crate::support::installed("gallery");
    let mut app = TestApp::<TlApp>::drive_at("basics", (1280, 800)).expect("the scenario stages");
    let harness = app.harness();
    let _ = pick(harness, "Places");
    let seen = |harness: &mut Driver, reduce: bool| {
        let theme = ui::Theme::light().with_reduce_transparency(reduce);
        let window = tilo_ui_base::WindowAppearance::default();
        let told = ui::floating_surface::FloatingSurfaceHostMessage::appearance_with_theme(
            &window, &theme, None,
        );
        harness.app_mut().test_deliver_host_message(told);
        harness.settle_for_capture(tilo_process_services::time::Duration::from_millis(600));
        let (width, height) = harness.device_size();
        let mut renderer = tilo_ui_base::offscreen::OffscreenRenderer::new(width, height);
        drop(harness.render_rgba_with(&mut renderer, ui::vello::peniko::Color::WHITE));
        renderer.backdrop_stats().substituted
    };
    assert_eq!(seen(harness, false), 1, "the pill samples the canvas");
    assert_eq!(seen(harness, true), 0, "not under Reduce transparency");
    harness.app_mut().draw_without_backdrops();
    assert_eq!(seen(harness, false), 0, "nor drawn on the CPU");
}
