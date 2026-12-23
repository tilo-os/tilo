//! Choosing another tab of a window cross-fades its content: the content the tab showed stays
//! drawn under the one that comes, fading to nothing over the shared motion, and is let go once
//! the swap has played. A second choice mid-fade goes from the content the person saw, never from
//! a ghost behind it. Reduced motion swaps in one frame.
//!
//! What a person sees is what is read: the shell's own frame, composited as the desktop composites
//! it, at the frames between the choice of one tab and the next. The frame's pixels are the stored
//! 8-bit values the renderer blends, and the mix a cross-fade makes is read there.

#![cfg(target_os = "linux")]
#![allow(
    clippy::too_many_lines,
    reason = "the tests walk one flow end to end: a window, its tabs, and the frames between"
)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "test fixtures: a frame's pixels are an array the display's size indexes"
)]

use tilolang_runtime::{ResourceRef, Value};
use tilolang_tilo::host::Host;

use tilo_process_services::time::{Duration, Instant};
use ui::inspection::InspectionNode;
use ui::vello::kurbo::Rect;

use crate::shell_staged::{SHELL, StagedWindow, ada};

/// The scenario staged here: a window of three searches, the first in front.
const SCENARIO: &str = "a window of several searches";
/// The strip that window is, as the scenario names it: the row's strip named "Searches".
const STRIP: &str = "s-r-Main-Searches";

const WINDOW: (u32, u32) = (1280, 800);
const FRAME: Duration = Duration::from_millis(16);
/// How far above the rest a pixel has to change to count as another colour.
const SHOWN: u8 = 8;

fn staged(reduced: bool) -> StagedWindow {
    let mut theme = tilo_ui_base::Theme::dark();
    theme.reduce_motion = reduced;
    searches(theme)
}

/// The scenario starts each search with the same two matches. Give the
/// other searches distinct matches so the fade measures the rows that
/// changed as well as the ink in the heading.
fn searches(theme: tilo_ui_base::Theme) -> StagedWindow {
    let mut window = StagedWindow::staged(SCENARIO, WINDOW, theme);
    let host = window.instance.host().unwrap();
    let book = host.root_of("so.tilo.notes").unwrap();
    let Value::List(notes) = host.runtime().read(&book, "notes").unwrap() else {
        panic!("notes")
    };
    let meta = host.package(SHELL).unwrap().meta;
    let ty = &meta
        .types
        .iter()
        .find(|t| t.name == "LayoutRef")
        .unwrap()
        .id;
    let refs = host.store().resources_of(ty).unwrap();
    for (key, title) in [
        ("m-p-1-0", "Monday"),
        ("m-p-1-1", "Tuesday"),
        ("m-p-2-0", "Monday"),
        ("m-p-2-1", "Interviews"),
    ] {
        let note = notes
            .iter()
            .map(crate::fixtures::target)
            .find(|at| host.runtime().read(at, "title").unwrap() == Value::text(title))
            .expect("meeting note");
        let row = refs
            .iter()
            .map(|id| ResourceRef::parse_id(id, ty.clone()).unwrap())
            .find(|at| host.runtime().read(at, "key").unwrap() == Value::text(key))
            .expect("search result");
        for (field, text) in [("address", note.id_string()), ("title", title.to_owned())] {
            host.store()
                .set_register(
                    &row,
                    &crate::fixtures::field_id(&meta, "LayoutRef", field),
                    tilolang_runtime::store::Scalar::Text(text),
                    "search",
                    &ada(),
                )
                .unwrap();
        }
    }
    window.instance.store_moved();
    window
}

/// The window as it is drawn now, composited as the desktop composites it: its pixels, `WINDOW`
/// wide.
fn shown_pixels(
    window: &StagedWindow,
    frames: &mut tilo_ui_base::offscreen::OffscreenRenderer,
) -> Vec<u8> {
    window
        .harness
        .render_rgba_with(frames, ui::vello::peniko::Color::TRANSPARENT)
}

/// A frame the test reads the shell's scene through: the GPU's own compositor, over the backdrop
/// the shell's chrome needs.
fn frames() -> tilo_ui_base::offscreen::OffscreenRenderer {
    tilo_ui_base::offscreen::OffscreenRenderer::new(WINDOW.0, WINDOW.1)
}

/// A pixel counts as changed when any of its channels moved by more than [`SHOWN`].
fn moved(a: [u8; 4], b: [u8; 4]) -> bool {
    (0..4).any(|channel| a[channel].abs_diff(b[channel]) > SHOWN)
}

/// The index of the pixel at `x`, `y` in a frame `WINDOW` wide.
fn at(x: u32, y: u32) -> usize {
    let width = usize::try_from(WINDOW.0).unwrap_or(1);
    (usize::try_from(y).unwrap_or(0) * width + usize::try_from(x).unwrap_or(0)) * 4
}

/// The pixel at `x`, `y` in `frame`.
fn pixel(frame: &[u8], x: u32, y: u32) -> [u8; 4] {
    let at = at(x, y);
    let mut rgba = [0_u8; 4];
    rgba.copy_from_slice(&frame[at..at + 4]);
    rgba
}

/// How far the bar's one row motion has come at `at`, as the strip itself says.
fn row_progress(window: &StagedWindow, at: Instant) -> Option<f64> {
    tilo_process_services::time::testing::with_monotonic_time(at, || {
        with_strip(window, ui::widget::tabs::TabBar::layout_progress).flatten()
    })
}

/// What the window's strip of several places says, from the bar in its tree that carries more than
/// one tab: the one bar a window's places stand in.
fn with_strip<R>(
    window: &StagedWindow,
    read: impl FnOnce(&ui::widget::tabs::TabBar) -> R,
) -> Option<R> {
    fn find<R>(
        widget: &dyn tilo_ui_base::widget::Widget,
        read: &mut dyn FnMut(&ui::widget::tabs::TabBar) -> Option<R>,
    ) -> Option<R> {
        if let Some(bar) = widget
            .as_any()
            .and_then(|any| any.downcast_ref::<ui::widget::tabs::TabBar>())
            && bar.tab_count() > 1
        {
            return read(bar);
        }
        for child in widget.children() {
            if let Some(at) = find(child, read) {
                return Some(at);
            }
        }
        let mut found = None;
        widget.for_each_layout_child(&mut |child| {
            if found.is_none() {
                found = find(child, read);
            }
        });
        found
    }
    let mut read = Some(read);
    find(window.harness.root_widget(), &mut |bar| {
        read.take().map(|read| read(bar))
    })
}

/// The bar's tabs as the strip lays them out, by index: the rect each pill stands in.
fn bar_tabs(window: &StagedWindow) -> Vec<Rect> {
    let mut out: Vec<(usize, Rect)> = window
        .harness
        .targets()
        .into_iter()
        .filter_map(|(name, rect)| {
            let index = name.strip_prefix("window_tab:")?.parse().ok()?;
            Some((index, rect))
        })
        .collect();
    out.sort_by_key(|(index, _)| *index);
    out.into_iter().map(|(_, rect)| rect).collect()
}

/// The colour at (`x`, `y`) in `frame`.
fn rgb(frame: &[u8], x: u32, y: u32) -> [u8; 3] {
    let at = at(x, y);
    [frame[at], frame[at + 1], frame[at + 2]]
}

/// The bar's ground at a tab's place: the pixels above its pill, which the bar paints.
fn ground_at(frame: &[u8], pill: Rect) -> [u8; 3] {
    rgb(
        frame,
        pill.x0.midpoint(pill.x1) as u32,
        (pill.y0.floor() as u32).saturating_sub(3),
    )
}

/// How far `colour` stands from `ground`: the strongest channel, in levels.
fn contrast(colour: [u8; 3], ground: [u8; 3]) -> u8 {
    (0..3)
        .map(|channel| colour[channel].abs_diff(ground[channel]))
        .max()
        .unwrap_or(0)
}

/// The ground a box stands on and the furthest any pixel in it stands from that ground: the box's
/// most common colour is what the control inside it is painted over, and a glyph's ink is what
/// stands off it. A box of one ground has no mark in it.
fn box_mark(frame: &[u8], box_: (u32, u32, u32, u32)) -> (u8, [u8; 3]) {
    let (x0, y0, x1, y1) = box_;
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for y in y0..y1 {
        for x in x0..x1 {
            *counts.entry(rgb(frame, x, y)).or_default() += 1;
        }
    }
    let Some((&ground, _)) = counts.iter().max_by_key(|(_, count)| **count) else {
        return (0, [0, 0, 0]);
    };
    let mut mark = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            mark = mark.max(contrast(rgb(frame, x, y), ground));
        }
    }
    (mark, ground)
}

/// The body a window's tabs swap, as the frame lays it out: the content under the window's one
/// bar, and so the rect the swap paints. It is read from the window itself, never inferred from
/// what stands around it. The window here is the strip of several places, whose bar carries more
/// than one tab.
fn window_body(window: &StagedWindow) -> Rect {
    // The strip of several places, by the tabs its window's tree holds: the frame in the tree
    // whose bar carries more than one of them.
    let tree = window.instance.root_tree().expect("the window's tree");
    let which = tree
        .of_kind("ui.WindowFrame")
        .iter()
        .position(|frame| frame.of_kind("ui.TabItem").len() > 1)
        .expect("the strip of several places stands");
    let mut bodies_of_frames = Vec::new();
    bodies_by_frame(&window.harness.inspection().root, &mut bodies_of_frames);
    *bodies_of_frames
        .get(which)
        .expect("the frame the tree names lays out")
}

/// The rectangle `node` stands in.
fn node_rect(node: &InspectionNode) -> Rect {
    let [x, y, width, height] = node.rect;
    Rect::new(x, y, x + width, y + height)
}

/// The body `node` holds through a swap, when it is one.
fn swapped_body(node: &InspectionNode) -> Option<Rect> {
    if node.widget == "Swapped" {
        return Some(node_rect(node));
    }
    node.children.iter().find_map(swapped_body)
}

/// Every window frame's body under `node`, in frame order.
fn bodies_by_frame(node: &InspectionNode, out: &mut Vec<Rect>) {
    if node.widget == "WindowFrame"
        && let Some(body) = swapped_body(node)
    {
        out.push(body);
    }
    for child in &node.children {
        bodies_by_frame(child, out);
    }
}

/// What the window's view says its swap stands at now, as the two pages' shares: the view's own
/// reading, for the test to hold the frames it samples to the fade it plays.
fn fade_of(window: &StagedWindow, at: Instant, body: Rect) -> Option<(f32, f32)> {
    tilo_process_services::time::testing::with_monotonic_time(at, || {
        fade_at(
            window.harness.root_widget(),
            body,
            tilo_process_services::time::now(),
        )
    })
}

/// What the swap that draws `body` stands at now: the shell holds a view that swaps for each of
/// its parts (the band over the windows among them), so the window's own is the one laid out where
/// its body stands. A container draws some of what it shows without routing it as an ordinary
/// child (a pane, a window's parts), so the walk takes every child a frame lays out.
fn fade_at(
    widget: &dyn tilo_ui_base::widget::Widget,
    body: Rect,
    at: Instant,
) -> Option<(f32, f32)> {
    if let Some(swapped) = widget
        .as_any()
        .and_then(|any| any.downcast_ref::<tilo_ui_window_widgets::Swapped>())
    {
        let rect = tilo_ui_base::widget::Widget::get_rect(swapped);
        let stands = (rect.x0 - body.x0).abs() < 1.0
            && (rect.y0 - body.y0).abs() < 1.0
            && (rect.x1 - body.x1).abs() < 1.0
            && (rect.y1 - body.y1).abs() < 1.0;
        if stands || swapped.is_swapping() {
            return swapped.opacities(at);
        }
    }
    for child in widget.children() {
        if let Some(fade) = fade_at(child, body, at) {
            return Some(fade);
        }
    }
    let mut found = None;
    widget.for_each_layout_child(&mut |child| {
        if found.is_none() {
            found = fade_at(child, body, at);
        }
    });
    if found.is_some() {
        return found;
    }
    let mut hosted = None;
    widget.for_each_hosted_child(&mut |child| {
        if hosted.is_none() {
            hosted = fade_at(child, body, at);
        }
    });
    hosted
}

/// The pixels of `body` where `from` and `to` differ: the content one tab shows that the other
/// does not.
fn changed_content(from: &[u8], to: &[u8], body: Rect) -> Vec<usize> {
    let mut out = Vec::new();
    for y in rows(body) {
        for x in columns(body) {
            if moved(pixel(from, x, y), pixel(to, x, y)) {
                out.push(at(x, y) / 4);
            }
        }
    }
    out
}

/// The rows of `body`, clipped to the display.
fn rows(body: Rect) -> std::ops::Range<u32> {
    let start = body.y0.floor().max(0.0) as u32;
    let end = body.y1.ceil().max(0.0) as u32;
    start..end.min(WINDOW.1)
}

/// The columns of `body`, clipped to the display.
fn columns(body: Rect) -> std::ops::Range<u32> {
    let start = body.x0.floor().max(0.0) as u32;
    let end = body.x1.ceil().max(0.0) as u32;
    start..end.min(WINDOW.0)
}

/// How many of `pixels` are drawn as neither `from`'s nor `to`'s colour: the content between two
/// tabs, only drawn while one fades into the other.
fn blended(frame: &[u8], from: &[u8], to: &[u8], pixels: &[usize]) -> usize {
    let pixel = |whole: &[u8], at: usize| {
        let mut rgba = [0_u8; 4];
        rgba.copy_from_slice(&whole[at * 4..at * 4 + 4]);
        rgba
    };
    pixels
        .iter()
        .filter(|at| {
            let now = pixel(frame, **at);
            moved(now, pixel(from, **at)) && moved(now, pixel(to, **at))
        })
        .count()
}

/// The names the window's tabs carry, in front-to-back order: the first window's tabs are the
/// strip this test chooses in.
fn tab_names(window: &StagedWindow) -> Vec<String> {
    let tree = window.instance.root_tree().expect("the window's tree");
    tree.of_kind("ui.TabItem")
        .into_iter()
        .filter_map(
            |tab| match tab.props.get("name").or_else(|| tab.props.get("title")) {
                Some(Value::Text(name)) => Some(name.clone()),
                _ => None,
            },
        )
        .collect()
}

/// Show `place` in the strip, as the session writes it when the person chooses that tab.
fn show_place(window: &StagedWindow, place: &str) {
    let host: Host = window.instance.host().expect("the shell's host");
    let package = host.package(SHELL).expect("the shell's package");
    let meta = &package.meta;
    let ty = meta
        .types
        .iter()
        .find(|declared| declared.name == "LayoutStrip")
        .expect("the layout's strip type")
        .id
        .clone();
    let strip = host
        .store()
        .resources_of(&ty)
        .expect("the layout's strips")
        .into_iter()
        .map(|id| ResourceRef::parse_id(&id, ty.clone()).expect("a strip"))
        .find(|at| {
            host.runtime()
                .read(at, "key")
                .is_ok_and(|key| key == Value::text(STRIP))
        })
        .unwrap_or_else(|| panic!("the scenario holds the strip {STRIP:?}"));
    host.store()
        .set_register(
            &strip,
            &crate::fixtures::field_id(meta, "LayoutStrip", "active"),
            tilolang_runtime::store::Scalar::Text(place.to_owned()),
            "show",
            &ada(),
        )
        .expect("the person's choice reaches the layout");
    let read = host.runtime().read(
        &strip,
        &crate::fixtures::field_id(meta, "LayoutStrip", "active"),
    );
    assert_eq!(
        read.as_ref().ok(),
        Some(&Value::text(place)),
        "the layout holds the tab chosen: {read:?} of {strip:?}"
    );
}

/// The person chooses the tab at `at`: they press the pill, which a change of the layout follows.
/// The write reaches the shell's views over the frames after it, as the session's does.
fn choose(window: &mut StagedWindow, at: Instant, place: &str) {
    tilo_process_services::time::testing::with_monotonic_time(at, || {
        tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
        show_place(window, place);
    });
    // The session wrote the layout: the window reads again what it showed of it, over the
    // frames the patches take to arrive, all at the instant the person chose.
    window.instance.store_moved();
    for _ in 0..8 {
        window.frame_at(at);
        let shows = window
            .instance
            .root_tree()
            .expect("the window's tree")
            .of_kind("ui.Swapped")
            .into_iter()
            .any(|view| view.props.get("shown") == Some(&Value::text(place)));
        if shows {
            return;
        }
    }
    panic!("the view shows the tab chosen: {place:?}");
}

/// Frames of `window` at the live clock until its schedule owes none: nothing of the window is
/// moving, so what follows reads a shell at rest — no motion of the swap, and none of the
/// widgets under it either. Waiting on the schedule rather than on a time is what makes the
/// frames after a choice the swap's own.
fn come_to_rest(window: &mut StagedWindow) {
    let mut quiet = 0_u32;
    for _ in 0..600 {
        if window.harness.frame_owed() || window.instance.pending() {
            quiet = 0;
        } else {
            quiet = quiet.saturating_add(1);
            // Two frames with nothing owed: what the last patch brought has landed.
            if quiet >= 2 {
                return;
            }
        }
        window.frame_at(tilo_process_services::time::now());
    }
    panic!(
        "the window comes to rest (frame owed: {}, instance pending: {}, blockers: {:?}, work: {:?}, motions: {:?}, redraw: {:?}, demand: {:?})",
        window.harness.frame_owed(),
        window.instance.pending(),
        window.harness.capture_blockers(),
        window.harness.queued_work_sources(),
        window.harness.wanting_motions(),
        window.harness.redraw_sources(),
        window.harness.frame_requesters()
    );
}

/// Frames of `window` at the live clock until its swap has landed, the clock let to pass as a
/// window's does: the window drawn as a person sees it once the motion is over.
fn settle(window: &mut StagedWindow) {
    come_to_rest(window);
}

/// How far apart the samples of a fade stand: fine enough to stand in its middle, and to cover
/// the frames the choice takes to reach the view and the motion that follows.
const SAMPLE: Duration = Duration::from_millis(4);

/// How far apart the frames of the middle of the swap stand: the swap springs most of the way in
/// its first few milliseconds, so its middle is finer than a frame.
const MIDDLE: Duration = Duration::from_micros(500);

/// Frames of `window` from `start` through the swap, each with the instant it was read at.
fn sampled(window: &mut StagedWindow, start: Instant) -> Vec<(Instant, Vec<u8>)> {
    let mut canvas = frames();
    let mut frames = Vec::new();
    for step in 1..=70 {
        let at = start + SAMPLE * step;
        window.frame_at(at);
        frames.push((at, shown_pixels(window, &mut canvas)));
    }
    frames
}

#[test]
fn choosing_another_tab_draws_the_content_it_showed_out_over_the_motion() {
    let start = tilo_process_services::time::now();
    let mut window = staged(false);
    let mut canvas = frames();
    come_to_rest(&mut window);
    let body = window_body(&window);
    let names = tab_names(&window);
    assert!(names.len() >= 3, "the window shows its tabs: {names:?}");
    let before = shown_pixels(&window, &mut canvas);
    choose(&mut window, start, "p-1");
    let shows_chosen = |window: &StagedWindow| {
        window
            .instance
            .root_tree()
            .expect("the window's tree")
            .of_kind("ui.Swapped")
            .into_iter()
            .any(|node| node.props.get("shown") == Some(&Value::text("p-1")))
    };
    assert!(shows_chosen(&window), "the view shows the tab chosen");

    // The frames between, close enough together to stand in the middle of the fade: what stood
    // where the two tabs' content differs is drawn partly in one colour and partly in the other,
    // and by the end it is the colour that came.
    let played = start + Duration::from_secs(1);
    let held_on = sampled(&mut window, start);
    window.frame_at(played);
    let after = shown_pixels(&window, &mut canvas);
    let content = changed_content(&before, &after, body);
    assert!(
        content.len() > 1_000,
        "the two tabs show different content: {} pixels",
        content.len()
    );
    let held_for = |frame: &[u8]| {
        content
            .iter()
            .filter(|at| {
                let mut was = [0_u8; 4];
                let mut now = [0_u8; 4];
                was.copy_from_slice(&before[**at * 4..**at * 4 + 4]);
                now.copy_from_slice(&frame[**at * 4..**at * 4 + 4]);
                !moved(was, now)
            })
            .count()
    };
    let held: Vec<usize> = held_on.iter().map(|(_, frame)| held_for(frame)).collect();
    let most = held.iter().copied().max().unwrap_or(0);
    assert!(
        most > content.len() / 6,
        "the content it showed is drawn under the one that comes while it fades: {held:?} of {}",
        content.len()
    );
    let least = held.iter().copied().min().unwrap_or(usize::MAX);
    assert!(
        least < content.len() / 20,
        "the content that went fades away over the frames: {held:?} of {}",
        content.len()
    );
    assert_eq!(
        held_for(&after),
        0,
        "the content that went has faded to nothing"
    );
    assert!(shows_chosen(&window));
}

#[test]
fn a_second_choice_mid_fade_goes_from_the_content_the_person_saw() {
    let start = tilo_process_services::time::now();
    let mut window = staged(false);
    let mut canvas = frames();
    come_to_rest(&mut window);
    let body = window_body(&window);
    let before = shown_pixels(&window, &mut canvas);
    choose(&mut window, start, "p-1");
    window.frame_at(start + FRAME * 2);
    // While the first swap plays, the person chooses a third: the ghost of the first cannot
    // stand behind the one drawn in front.
    choose(&mut window, start + FRAME * 3, "p-2");
    settle(&mut window);
    let after = shown_pixels(&window, &mut canvas);
    let content = changed_content(&before, &after, body);
    assert!(
        content.len() > 1_000,
        "the third tab shows content of its own: {} pixels",
        content.len()
    );
    assert!(
        window
            .instance
            .root_tree()
            .expect("the window's tree")
            .of_kind("ui.Swapped")
            .into_iter()
            .any(|node| node.props.get("shown") == Some(&Value::text("p-2"))),
        "the newest tab stands"
    );
    // The window comes to rest on the newest tab alone: nothing of the tabs it passed through is
    // drawn any more, and a frame later is the same frame.
    settle(&mut window);
    assert_eq!(
        changed_content(&after, &shown_pixels(&window, &mut canvas), body).len(),
        0,
        "the newest tab stands, and the swap has played"
    );
}

/// How much of the content `from` showed still stands in `frame`, over `pixels`: 1 while it is
/// whole, 0 once only `to` is drawn, about half in the middle of a fade. Each pixel's colour is
/// read as how far it has gone from `to` back toward `from`, so ink of the content that came,
/// drawn past the old colour, never counts as the old one fading.
fn old_strength(frame: &[u8], from: &[u8], to: &[u8], pixels: &[usize]) -> f64 {
    let pixel = |whole: &[u8], at: usize| {
        let mut rgba = [0_u8; 4];
        rgba.copy_from_slice(&whole[at * 4..at * 4 + 4]);
        rgba
    };
    let mut sum = 0.0;
    let mut counted = 0_u32;
    for at in pixels {
        let (was, now, came) = (pixel(from, *at), pixel(frame, *at), pixel(to, *at));
        let mut span = 0.0;
        let mut kept = 0.0;
        for channel in 0..3 {
            let whole = f64::from(was[channel]) - f64::from(came[channel]);
            span += whole * whole;
            kept += whole * (f64::from(now[channel]) - f64::from(came[channel]));
        }
        if span <= 0.0 {
            continue;
        }
        sum += (kept / span).clamp(0.0, 1.0);
        counted = counted.saturating_add(1);
    }
    if counted == 0 {
        0.0
    } else {
        sum / f64::from(counted)
    }
}

/// The display the staged shell draws on: a scenario names the windows it holds, not the screen
/// their row is measured on, so a test that reads geometry stages it as a part is told of its
/// output.
fn stage_screen(window: &StagedWindow) {
    let host = window.instance.host().expect("the shell's host");
    crate::fixtures::set_reading(
        &host,
        "session:screen",
        &serde_json::json!({
            "output": 0,
            "connector": "HEADLESS-1",
            "name": "Built-in",
            "x": 0,
            "y": 0,
            "width": WINDOW.0,
            "height": WINDOW.1,
            "scale": 1.0,
            "primary": true
        }),
    );
}

/// How far a channel may stand from the mix, of the 255 a stored value has: the renderer blends
/// the frame's own 8-bit values, so the mix is read there.
const MIX: f64 = 0.02 * 255.0;

/// One pixel a frame's mix is read at: how far it stands from the linear mix, where it is, and
/// the colour each of the three frames drew there.
type MixedPixel = (f64, u32, u32, [u8; 3], [u8; 3], [u8; 3]);

/// What a frame's mix was read as: the share of the way across, the furthest pixel off it and
/// where, how many channels are off, the box they stand in, the furthest of them, and how they
/// fall across the body.
type MixRead = (
    f64,
    f64,
    (u32, u32),
    usize,
    (u32, u32, u32, u32),
    Vec<MixedPixel>,
    [[usize; 4]; 4],
);

/// The share `t` of the way from `before` to `after` the `frame` stands at, read off the pixels
/// where the two differ, and the furthest any pixel of `body` stands from the mix of the two at
/// that share: a true cross-fade mixes the two pages, whatever translucency their grounds have.
/// Every pixel of the body is read, with no mask.
fn mix_of(frame: &[u8], before: &[u8], after: &[u8], content: &[usize], body: Rect) -> MixRead {
    let mut num = 0.0;
    let mut den = 0.0;
    for at in content {
        for channel in 0..3 {
            let was = f64::from(before[at * 4 + channel]);
            let came = f64::from(after[at * 4 + channel]);
            let now = f64::from(frame[at * 4 + channel]);
            num += (came - was) * (now - was);
            den += (came - was) * (came - was);
        }
    }
    let t = if den > 0.0 {
        (num / den).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let mut worst: f64 = 0.0;
    let mut worst_at = (0_u32, 0_u32);
    let mut over = 0_usize;
    let mut box_ = (u32::MAX, u32::MAX, 0_u32, 0_u32);
    let mut samples: Vec<MixedPixel> = Vec::new();
    let mut grid = [[0_usize; 4]; 4];
    let span =
        |range: std::ops::Range<u32>| f64::from(range.end.saturating_sub(range.start)).max(1.0);
    let (span_x, span_y) = (span(columns(body)), span(rows(body)));
    for y in rows(body) {
        for x in columns(body) {
            let at = at(x, y);
            let cell = (
                ((f64::from(x.saturating_sub(columns(body).start)) / span_x) * 4.0) as usize,
                ((f64::from(y.saturating_sub(rows(body).start)) / span_y) * 4.0) as usize,
            );
            for channel in 0..3 {
                let was = f64::from(before[at + channel]);
                let came = f64::from(after[at + channel]);
                let now = f64::from(frame[at + channel]);
                let off = (now - (was + t * (came - was))).abs();
                if off > MIX {
                    over = over.saturating_add(1);
                    box_ = (box_.0.min(x), box_.1.min(y), box_.2.max(x), box_.3.max(y));
                    grid[cell.1.min(3)][cell.0.min(3)] += 1;
                    let rgb = |whole: &[u8]| [whole[at], whole[at + 1], whole[at + 2]];
                    samples.push((off, x, y, rgb(before), rgb(frame), rgb(after)));
                    samples.sort_by(|a, b| b.0.total_cmp(&a.0));
                    samples.truncate(8);
                }
                if off > worst {
                    worst = off;
                    worst_at = (x, y);
                }
            }
        }
    }
    (t, worst, worst_at, over, box_, samples, grid)
}

/// A tab choice leaves the chosen tab's content in the window's body, drawn: the window shows
/// the place chosen, and its body stands on its own ground where it did — no tab ever paints a
/// bare window surface.
#[test]
fn choosing_a_tab_paints_the_content_it_chose() {
    let start = tilo_process_services::time::now();
    let mut window = staged(false);
    let mut canvas = frames();
    come_to_rest(&mut window);
    let body = window_body(&window);
    assert!(window.shows("Results for quarterly plan"));
    assert!(window.shows("Q3 plan"));
    let before = shown_pixels(&window, &mut canvas);
    choose(&mut window, start, "p-1");
    settle(&mut window);
    assert!(window.shows("Results for standups"));
    assert!(window.shows("Monday") && window.shows("Tuesday"));
    assert!(!window.shows("Q3 plan"));
    let after = shown_pixels(&window, &mut canvas);
    let content = changed_content(&before, &after, body);
    assert!(
        content.len() > 1_000,
        "the tab chosen shows its own content: {} pixels",
        content.len()
    );
    assert!(
        window
            .instance
            .root_tree()
            .expect("the window's tree")
            .of_kind("ui.Swapped")
            .into_iter()
            .any(|view| view.props.get("shown") == Some(&Value::text("p-1"))),
        "the window's view says which tab it shows"
    );
    // The swap stands in the frame drawn, at the body it drew before the choice.
    let after_body = window_body(&window);
    assert!(
        (after_body.x0 - body.x0).abs() < 1.0
            && (after_body.y0 - body.y0).abs() < 1.0
            && (after_body.x1 - body.x1).abs() < 1.0,
        "the window's body stands where it did: {after_body:?} of {body:?}"
    );
    let corner = (columns(body).start, rows(body).start);
    assert!(
        !moved(
            pixel(&after, corner.0, corner.1),
            pixel(&before, corner.0, corner.1)
        ),
        "the body is painted, not the window's bare surface: {:?} of {:?}",
        pixel(&after, corner.0, corner.1),
        pixel(&before, corner.0, corner.1)
    );
}

#[test]
fn the_midpoint_of_a_tab_swap_in_both_themes() {
    let start = tilo_process_services::time::now();
    let out = captures();
    std::fs::create_dir_all(&out).expect("the captures' directory");
    for (name, theme) in [
        ("fade-dark", tilo_ui_base::Theme::dark()),
        ("fade-light", tilo_ui_base::Theme::light()),
    ] {
        // One window, taken through a swap and back: the two tabs' content settled, and then the
        // frames of the way back, where the one the person leaves fades out under the one they
        // choose.
        let mut window = searches(theme);
        let mut canvas = frames();
        stage_screen(&window);
        // The shell comes to rest before anything is read: a widget of its own still moving
        // would be a second change in the frames the swap is read from.
        come_to_rest(&mut window);
        let body = window_body(&window);
        assert!(
            body.width() > 600.0,
            "the window stands full, not a sliver: {body:?}"
        );
        let first = shown_pixels(&window, &mut canvas);
        let bar_old = bar_tabs(&window);
        let save = |stage: &str, pixels: &[u8]| {
            image::save_buffer(
                out.join(format!("{name}-{stage}.png")),
                pixels,
                WINDOW.0,
                WINDOW.1,
                image::ColorType::Rgba8,
            )
            .expect("save the sampled tab frame");
        };
        save("old", &first);
        choose(&mut window, start, "p-1");
        settle(&mut window);
        let second = shown_pixels(&window, &mut canvas);
        let bar_new = bar_tabs(&window);
        save("new", &second);
        let content = changed_content(&first, &second, body);
        assert!(
            content.len() > 1_000,
            "the two tabs show different content: {} pixels",
            content.len()
        );
        // The window paints the body it says it does: the pixels at its own edge are the
        // window's, and what stands beside it is not. A window drawn narrower than the room it
        // reports is a sliver, whatever the wallpaper's own colour is.
        let edge = body.y0.midpoint(body.y1) as u32;
        let last = columns(body).end.saturating_sub(2);
        let beside = columns(body).end.saturating_add(8);
        assert!(
            moved(pixel(&second, last, edge), pixel(&second, beside, edge)),
            "the window paints to its own edge: {body:?}"
        );

        // The frames of the way back, read as they are drawn: the one nearest halfway across the
        // fade has the content the window showed drawn about half as strongly as it stood, under
        // the one that comes, and that frame is the capture. The choice runs one frame only, so
        // the frames that follow are the fade and not a motion spent before they begin.
        let back = tilo_process_services::time::now();
        tilo_process_services::time::testing::with_monotonic_time(back, || {
            tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
            show_place(&window, "p-0");
        });
        window.instance.store_moved();
        // The frames the write takes to reach the window, as a person's choice does: the tree
        // holds the tab chosen before the frames after it are read, all at the instant chosen.
        let shows = |window: &StagedWindow| {
            window
                .instance
                .root_tree()
                .expect("the window's tree")
                .of_kind("ui.Swapped")
                .into_iter()
                .any(|node| node.props.get("shown") == Some(&Value::text("p-0")))
        };
        for _ in 0..8 {
            window.frame_at(back);
            if shows(&window) {
                break;
            }
        }
        assert!(shows(&window), "the view shows the tab chosen");
        // The chosen tab's content is in the tree the frame draws and painted in its body: the
        // body stands on its own ground where both pages do, not on the window's bare surface.
        let chosen = shown_pixels(&window, &mut canvas);
        let corner = (columns(body).start, rows(body).start);
        assert!(
            !moved(
                pixel(&chosen, corner.0, corner.1),
                pixel(&first, corner.0, corner.1)
            ),
            "the chosen tab's body paints: {:?} where the body's ground stood {:?}",
            pixel(&chosen, corner.0, corner.1),
            pixel(&first, corner.0, corner.1)
        );
        let failed = window
            .instance
            .host()
            .expect("the shell's host")
            .runtime()
            .take_view_failures();
        assert!(failed.is_empty(), "a view failed: {failed:?}");
        let strength = |frame: &[u8]| old_strength(frame, &second, &first, &content);
        let mut best: Option<(f64, Vec<u8>)> = None;
        let mut best_row: Option<f64> = None;
        let mut seen = Vec::new();
        for step in 1..=140 {
            // The fade is read on the clock the test keeps, a sample apart, not at the pace the
            // CPU takes to draw a frame: a frame costs more than the swap, and the live clock
            // would step over its middle.
            window.frame_at(back + MIDDLE * step);
            let frame = shown_pixels(&window, &mut canvas);
            let there = strength(&frame);
            // The view's own share of the fade: the page coming in, which is what the pixels of
            // a frame stand at. A frame the view is not swapping in has none.
            let fade = fade_of(&window, back + MIDDLE * step, body);
            let Some((_, incoming)) = fade else {
                continue;
            };
            let incoming = f64::from(incoming);
            seen.push(((there * 100.0).round() / 100.0, incoming));
            if incoming <= 0.02 {
                continue;
            }
            if incoming >= 0.98 {
                break;
            }
            if best
                .as_ref()
                .is_none_or(|(closest, _)| (incoming - 0.5).abs() < (closest - 0.5).abs())
            {
                best_row = row_progress(&window, back + MIDDLE * step);
                best = Some((incoming, frame));
            }
            if best.is_some() && incoming > 0.8 {
                break;
            }
        }
        let (there, capture) = best.expect("frames of the way back");
        // Save exactly the pixels checked below. Rendering every candidate again
        // would start a fresh GPU renderer at each half-millisecond step.
        save("mid", &capture);
        assert!(
            (0.2..=0.8).contains(&there),
            "the capture stands mid-fade, the page coming in about half drawn: {there:.2}, of \
             {seen:?}"
        );
        let (mix, worst, worst_at, over, box_, samples, grid) =
            mix_of(&capture, &second, &first, &content, body);
        eprintln!(
            "mix {mix:.3} over {over} channels bbox {box_:?} worst {worst:.3} at {worst_at:?} \
             grid {grid:?} samples {samples:?}"
        );
        assert!(
            (0.2..=0.8).contains(&mix),
            "the capture stands at the middle of the fade: {mix:.2} of the way from one tab to \
             the other"
        );
        assert_eq!(
            over, 0,
            "the body is the linear mix of the two tabs at {mix:.2}: {over} channels of it are \
             not, the furthest {worst:.4} away at {worst_at:?}, in {box_:?}"
        );
        // The tab strip moves as one: every tab's place at the middle frame stands on the one
        // eased path from where it stood to where it stands, within a pixel.
        assert_eq!(bar_old.len(), bar_new.len(), "the bar keeps its tabs");
        let band_y = ((bar_old[0].y0 + 8.0) as u32, (bar_old[0].y1 - 6.0) as u32);
        let ground = ground_at(&first, bar_old[0]);
        let ink_in = |frame: &[u8], x0: u32, x1: u32, ground: [u8; 3]| -> Option<f64> {
            // Measure the leading edge of the title. Scanning by height first
            // can pick the close glyph above a lowercase letter instead.
            for x in x0..x1 {
                for y in band_y.0..band_y.1 {
                    if contrast(rgb(frame, x, y), ground) > 80 {
                        return Some(f64::from(x));
                    }
                }
            }
            None
        };
        let lerp = |was: f64, now: f64, t: f64| was + (now - was) * t;
        // Skip the magnifier so its edge cannot stand in for moving title ink.
        let title_inset = 30.0;
        let ink_old: Vec<Option<f64>> = bar_old
            .iter()
            .map(|r| {
                ink_in(
                    &first,
                    (r.x0 + title_inset) as u32,
                    (r.x1 - 8.0) as u32,
                    ground,
                )
            })
            .collect();
        let ink_new: Vec<Option<f64>> = bar_new
            .iter()
            .map(|r| {
                ink_in(
                    &second,
                    (r.x0 + title_inset) as u32,
                    (r.x1 - 8.0) as u32,
                    ground,
                )
            })
            .collect();
        // Read the motion clock independently from the pixels, then check the
        // leading ink of each moving title against the same eased path.
        // The capture is on the way back, from bar_new to bar_old. The
        // interpolation below names bar_old first.
        let row_t = 1.0 - best_row.expect("the tab row is moving at the midpoint");
        assert!((0.0..1.0).contains(&row_t), "row progress {row_t}");
        let mut moving = 0;
        for i in 0..bar_old.len() {
            let (Some(was), Some(now)) = (ink_old[i], ink_new[i]) else {
                continue;
            };
            if (now - was).abs() <= 4.0 {
                continue;
            }
            moving += 1;
            let on = lerp(was, now, row_t);
            let window = ((on - 3.0).max(0.0) as u32, (on + 4.0) as u32);
            let mid = ink_in(&capture, window.0, window.1, ground)
                .unwrap_or_else(|| panic!("tab {i} title expected at {on}, {row_t} from {was} to {now}, old {bar_old:?} new {bar_new:?}"));
            assert!(
                (mid - on).abs() <= 1.0,
                "tab {i} stands on the one eased path: {mid} of {on}, {row_t} from {was} to {now}"
            );
        }
        assert!(moving > 0, "a tab title moves with its pill");
        // Exactly one close control stands in the bar: the tab the selection arrives at shows the
        // one it has, riding the pill as it is drawn, and the tab it leaves gives its close up
        // with its pill, so the bar never shows two.
        let (chips, stands) = with_strip(&window, |bar| {
            (bar.close_rects().to_vec(), bar.tab_rects().to_vec())
        })
        .expect("the strip of several places stands");
        let mut inks = Vec::new();
        let mut closes = vec![false; bar_old.len()];
        for (i, (old, new)) in bar_old.iter().zip(&bar_new).enumerate() {
            let drawn = Rect::new(
                lerp(old.x0, new.x0, row_t),
                old.y0,
                lerp(old.x1, new.x1, row_t),
                old.y1,
            );
            let (Some(chip), Some(stood)) = (chips.get(i), stands.get(i)) else {
                continue;
            };
            if chip.area() <= 0.0 {
                continue;
            }
            // The chip keeps the inset it holds at the target on the pill as it is drawn.
            let (dx, dy) = (drawn.x1 - stood.x1, drawn.y0 - stood.y0);
            let chip = Rect::new(chip.x0 + dx, chip.y0 + dy, chip.x1 + dx, chip.y1 + dy);
            let (mark, ground) = box_mark(
                &capture,
                (
                    chip.x0 as u32,
                    chip.y0 as u32,
                    chip.x1 as u32,
                    chip.y1 as u32,
                ),
            );
            inks.push((i, mark, ground, chip));
            closes[i] = mark > 20;
        }
        assert_eq!(
            closes.iter().filter(|stood| **stood).count(),
            1,
            "one close control stands in the bar: {inks:?}"
        );
        // The underline's alpha follows its pill: the line at a pill's foot carries the same
        // strength as the pill's own fill, over the ground either stands on.
        let mut checked = 0;
        for i in 0..bar_old.len() {
            let (old, new) = (bar_old[i], bar_new[i]);
            let drawn = Rect::new(
                lerp(old.x0, new.x0, row_t),
                old.y0,
                lerp(old.x1, new.x1, row_t),
                old.y1,
            );
            let fill_at = |frame: &[u8], r: Rect| {
                rgb(
                    frame,
                    (r.x0 + 6.0) as u32,
                    (r.y0 + (r.y1 - r.y0) / 2.0) as u32,
                )
            };
            let line_at = |frame: &[u8], r: Rect| {
                rgb(
                    frame,
                    r.x0.midpoint(r.x1) as u32,
                    (r.y1.floor() as u32).saturating_sub(2),
                )
            };
            let (go, go_old, go_new) = (
                ground_at(&capture, drawn),
                ground_at(&first, old),
                ground_at(&second, new),
            );
            let (fill_old, fill_new) = (fill_at(&first, old), fill_at(&second, new));
            let (line_old, line_new) = (line_at(&first, old), line_at(&second, new));
            // The state that carried the selection is the reference it faded from.
            let fill_span =
                |a: [u8; 3], b: [u8; 3]| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap_or(0);
            let (fill_ref, line_ref) = if fill_span(fill_old, go_old) >= fill_span(fill_new, go_new)
            {
                (fill_old, line_old)
            } else {
                (fill_new, line_new)
            };
            let strength = |colour: [u8; 3], ref_: [u8; 3], ground: [u8; 3]| -> Option<f64> {
                let (c, was) = (
                    f64::from(colour[0]) - f64::from(ground[0]),
                    f64::from(ref_[0]) - f64::from(ground[0]),
                );
                (was.abs() > 6.0).then(|| (c / was).clamp(0.0, 1.0))
            };
            let Some(fill) = strength(fill_at(&capture, drawn), fill_ref, go) else {
                continue;
            };
            let Some(line) = strength(line_at(&capture, drawn), line_ref, go) else {
                continue;
            };
            if (0.05..=0.95).contains(&fill) {
                assert!(
                    (line - fill).abs() <= 0.15,
                    "tab {i}'s underline fades with its pill: line {line:.2}, fill {fill:.2}"
                );
                checked += 1;
            }
        }
        assert!(checked > 0, "a tab's selection fades under the frame");
    }
    for name in ["fade-dark", "fade-light"] {
        for of in ["old", "new", "mid"] {
            let path = out.join(format!("{name}-{of}.png"));
            assert!(
                std::fs::metadata(&path).is_ok_and(|held| held.len() > 0),
                "the {of} capture is written: {}",
                path.display()
            );
        }
    }
}

/// Where the captures are written: the directory the check names (`TILO_SHELL_TAB_SHOTS`), or
/// else beside the test's built binary, as the other shots are, since a source tree read from a
/// test may be read-only.
fn captures() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("TILO_SHELL_TAB_SHOTS") {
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
        .join("shell-tab-fade-shot")
}

#[test]
fn reduced_motion_swaps_the_tabs_in_one_frame() {
    let start = tilo_process_services::time::now();
    let mut window = staged(true);
    let mut canvas = frames();
    come_to_rest(&mut window);
    let body = window_body(&window);
    let before = shown_pixels(&window, &mut canvas);
    choose(&mut window, start, "p-1");
    // The frames after the layout has settled on the tab chosen: the frame the new content
    // finds its place in is not a fade, and nothing between the tabs is drawn after it.
    let mut frames = Vec::new();
    for step in 7..12 {
        window.frame_at(start + FRAME * step);
        frames.push(shown_pixels(&window, &mut canvas));
    }
    let played = start + Duration::from_secs(1);
    window.frame_at(played);
    let after = shown_pixels(&window, &mut canvas);
    let content = changed_content(&before, &after, body);
    assert!(
        content.len() > 1_000,
        "the tab that came shows its content: {} pixels",
        content.len()
    );
    // Every frame since the choice is one colour or the other: nothing draws between them.
    for (at, frame) in frames.iter().enumerate() {
        let between = blended(frame, &before, &after, &content);
        assert!(
            between <= content.len() / 100,
            "reduced motion draws nothing between the two tabs, at step {}: {between} of {}",
            at + 7,
            content.len()
        );
    }
}

#[test]
fn a_late_clock_reading_leaves_the_search_tabs_in_place_and_the_desktop_idle() {
    let mut window = staged(true);
    come_to_rest(&mut window);
    let tabs = bar_tabs(&window);
    assert_eq!(tabs.len(), 3);
    let host = window.instance.host().unwrap();
    for clock in ["9:59 AM", "10:00 AM", "", "10:01 AM"] {
        crate::fixtures::set_reading(
            &host,
            "session:time",
            &serde_json::json!({"clock": clock, "clock_widest": "12:58 PM"}),
        );
        window.exchange();
        come_to_rest(&mut window);
        assert_eq!(bar_tabs(&window), tabs);
        if clock.is_empty() {
            assert!(!window.shows("10:00 AM"));
        } else {
            assert!(window.shows(clock), "the new minute is visible");
        }
    }
}

#[test]
fn the_strip_asks_for_the_pointed_and_keyboard_chosen_places() {
    let mut window = staged(true);
    come_to_rest(&mut window);
    let tabs = bar_tabs(&window);
    assert_eq!(tabs.len(), 3);
    let _ = window.called.take_calls();
    let pill = tabs[1];
    window
        .harness
        .click_at(pill.x0.midpoint(pill.x1), pill.y0.midpoint(pill.y1));
    window.exchange();
    accept_activation(&mut window, "p-1");
    assert!(window.shows("Results for standups"));
    assert!(window.shows("Monday") && window.shows("Tuesday"));
    assert!(!window.shows("Q3 plan"));
    window.harness.key("ArrowRight");
    window.exchange();
    accept_activation(&mut window, "p-2");
    assert!(window.shows("Results for monday"));
    assert!(window.shows("Monday") && window.shows("Interviews"));
    assert!(!window.shows("Tuesday"));
    assert!(!window.shows("Results for standups"));
}

/// The offscreen shell records the call instead of running a session. Only
/// mirror the layout write after one activation of the exact requested place.
fn accept_activation(window: &mut StagedWindow, expected: &str) {
    let calls = window.called.take_calls();
    let [(action, args)] = calls.as_slice() else {
        panic!("expected one tab activation")
    };
    assert_eq!(action, "activate");
    let [(field, value)] = args.as_slice() else {
        panic!("expected a place")
    };
    assert_eq!(field, "place");
    let place = crate::fixtures::target(value);
    assert_eq!(place.ty, "so.tilo.session#Place");
    let id = place.id_string();
    let key = id.strip_prefix("shell:place:").expect("a shell place");
    assert_eq!(key, expected);
    choose(window, tilo_process_services::time::now(), key);
    settle(window);
}

#[test]
fn a_search_tab_opens_its_app_rendered_result_on_one_press() {
    let mut window = staged(true);
    let _ = window.called.take_calls();
    window.press("Q3 plan");
    let calls = window.called.take_calls();
    let shows: Vec<_> = calls.iter().filter(|(name, _)| name == "show").collect();
    assert_eq!(shows.len(), 1, "one search result opens once: {calls:?}");
    assert!(shows[0].1.iter().any(|(field, value)| {
        field == "place" && crate::fixtures::target(value).id_string() == "shell:place:p-0"
    }));
}
