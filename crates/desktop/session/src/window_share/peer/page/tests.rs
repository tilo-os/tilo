//! A recorded Chromium viewport received in a differently shaped well. Check the scene's
//! actual pixels together with the text a reader gets, through updates and a broken stream.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "the fixture, layout and recorded pixels are assertions"
)]

use std::collections::HashMap;
use std::rc::Rc;

use tilo_desktop_model::WorkspaceId;
use tilo_live::page::PageObject;
use tilo_live::share::Control;
use tilo_ui_base::a11y::Role;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::taffy::{AvailableSpace, TaffyTree};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::{DrawChild as _, Widget as _};
use tilo_ui_webview::paint::stream::wire::Payload;
use tilo_ui_webview::paint::stream::{Frame, Item, Point, ROOT, snapshot};
use ui::widget::window_well::{WellContent, Wells, WindowWell, install};
use vello::kurbo::{Affine, Rect};
use vello::peniko::Color;

use super::super::{PeerStreamStart, PeerSurface, StreamState, WhyEnded};

fn received() -> PeerSurface {
    let start = PeerStreamStart::announced(
        &Control::Page {
            tab: 9,
            app_id: "so.tilo.browser".into(),
            width: 800,
            height: 600,
        },
        neighbour_wire::peer_handle(&[1; 32]),
        "Laptop",
        "Example",
        true,
    )
    .expect("a page announcement");
    PeerSurface::new(&start, 42, WorkspaceId::nil())
}

fn object(sequence: u64, payload: &Payload) -> PageObject {
    PageObject {
        sequence,
        whole: matches!(payload, Payload::Key(_)),
        timestamp_us: 0,
        payload: payload.encode().expect("page payload"),
    }
}

fn recorded(state: &str, seq: u64) -> Frame {
    let path = format!(
        "{}/../../platform/paint-stream/tests/fixtures/layers.{state}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let json = std::fs::read_to_string(path).expect("recorded page");
    let doc = serde_json::from_str(&json).expect("snapshot");
    let mut frame = snapshot::convert(&doc, Point { x: 800.0, y: 600.0 }, seq).expect("frame");
    // Without the engine's resource cache the publisher omits unresolved images.
    for layer in frame.layers.values_mut() {
        layer
            .items
            .retain(|item| !matches!(item, Item::Image { .. }));
    }
    frame
}

fn mounted(tile: &PeerSurface) -> WindowWell {
    let page = Rc::clone(tile.page.as_ref().expect("the page announced"));
    let wells = Wells::new().with_content(move |key| {
        (key == "42" && page.shown()).then(|| Rc::clone(&page) as Rc<dyn WellContent>)
    });
    let _installed = install(wells.for_part("1"));
    let mut well = WindowWell::new("42");
    let mut taffy = TaffyTree::<()>::new();
    let node = well.build_layout(&mut taffy, &Theme::dark(), &mut HashMap::new());
    let definite = AvailableSpace::Definite(400.0);
    tilo_ui_base::widget::solve_test_layout(&mut taffy, node, Some((definite, definite)))
        .expect("the square well");
    well.apply_layout(&taffy, node, vello::kurbo::Point::ZERO);
    assert_eq!(well.get_rect(), Rect::new(0.0, 0.0, 400.0, 400.0));
    well
}

fn painted(well: &mut WindowWell, theme: &Theme) -> Vec<u8> {
    let mut scene = vello::Scene::new();
    let mut text = TextRenderer::new();
    well.draw_child(
        &mut scene,
        Affine::IDENTITY,
        &mut text,
        theme,
        &PresenceCtx::default().draw_env(),
    );
    // The session collects damage after the scene was built. A well that has already
    // forgotten the change here leaves yesterday's pixels behind a fresh control tree.
    let mut damage = Vec::new();
    well.collect_damage(&mut damage);
    assert_eq!(damage, [well.get_rect()]);
    well.mark_drawn();
    assert!(!well.needs_redraw(), "the host has submitted this change");
    tilo_ui_base::offscreen::render_picture(&scene, 400, 400, Color::BLACK).expect("drawn page")
}

fn pixel(image: &[u8], x: usize, y: usize) -> &[u8] {
    let at = 4 * (y * 400 + x);
    &image[at..at + 3]
}

#[test]
fn a_well_shows_only_the_visible_text_and_pixels_and_scrolls_with_the_sender() {
    let mut tile = received();
    let mut well = mounted(&tile);
    let top = recorded("top", 1);
    let scrolled = recorded("scrolled", 2);
    assert!(well.accessibility_shared().is_none());
    assert!(!tile.read().writable);
    assert!(tile.push_page(&object(1, &Payload::Key(top.clone()))));
    assert!(well.needs_redraw());
    let first = painted(&mut well, &Theme::dark());
    assert!(!well.needs_redraw());
    // At half scale the 800 by 600 page is centred from y=50 to y=350.
    assert_eq!(pixel(&first, 250, 60), [255, 102, 0], "orange header");
    assert_ne!(pixel(&first, 250, 10), [255, 102, 0], "letterbox");
    let doc = well.accessibility().expect("received page");
    assert_eq!(doc.role, Role::Document);
    assert!(doc.state.read_only && !doc.state.focusable);
    assert!(
        doc.name
            .as_deref()
            .is_some_and(|name| name.contains("Laptop"))
    );
    let alpha = doc
        .children
        .iter()
        .find(|node| node.name.as_deref() == Some("Alpha"))
        .expect("sidebar visible");
    assert_eq!(alpha.role, Role::StaticText);
    let bounds = alpha.bounds.expect("text has the same placement").to_rect();
    assert!((bounds.x0 - 13.0).abs() < 1.0 && (bounds.y0 - 88.0).abs() < 1.0);
    assert!(
        !doc.children
            .iter()
            .any(|node| matches!(node.name.as_deref(), Some("Lima" | "Sixteen")))
    );
    let scroll = object(2, &Payload::Patches(vec![top.diff(&scrolled)]));
    assert!(tile.push_page(&scroll) && well.needs_redraw());
    let second = painted(&mut well, &Theme::light());
    assert_eq!(pixel(&second, 250, 60), [255, 102, 0], "sticky header");
    assert_ne!(
        pixel(&first, 190, 100),
        pixel(&second, 190, 100),
        "the page moved"
    );
    let doc = well.accessibility().expect("scrolled page");
    assert!(
        !doc.children
            .iter()
            .any(|node| node.name.as_deref() == Some("Alpha"))
    );
    assert!(
        doc.children
            .iter()
            .any(|node| node.name.as_deref() == Some("Action"))
    );
    tile.end(WhyEnded::SenderStopped);
    assert!(
        well.needs_redraw(),
        "the removed frame also damages its well"
    );
    let gone = painted(&mut well, &Theme::light());
    assert_ne!(pixel(&gone, 250, 60), [255, 102, 0], "the header is gone");
}

#[test]
fn a_lost_page_is_replaced_with_a_fresh_masked_one_and_stop_empties_the_well() {
    let mut tile = received();
    let well = mounted(&tile);
    let first = object(7, &Payload::Key(recorded("top", 1)));
    assert!(tile.push_page(&first));
    assert!(well.accessibility_shared().is_some());
    assert!(
        tile.push_page(&PageObject {
            whole: false,
            sequence: 8,
            timestamp_us: 0,
            payload: vec![255]
        }),
        "the bad payload retires the old frame"
    );
    assert!(well.accessibility_shared().is_none());
    assert_eq!(tile.read().state, StreamState::Started);
    assert!(tile.next_wake().is_some());
    assert!(matches!(
        tile.take_outgoing().as_slice(),
        [Control::Keyframe { tab: 9, seq: 7 }]
    ));

    let mut frame = recorded("password", 3);
    // Bring the filled field back into view.
    frame.layers.get_mut(&ROOT).expect("root").scroll.y = 0.0;
    let mut wrong_group = object(9, &Payload::Key(frame));
    wrong_group.whole = false;
    assert!(
        !tile.push_page(&wrong_group),
        "the header contradicts the keyframe"
    );
    assert!(well.accessibility_shared().is_none());
    wrong_group.whole = true;
    assert!(tile.push_page(&wrong_group));
    assert!(tile.next_wake().is_none());
    assert_eq!(tile.read().state, StreamState::Pictured);
    let doc = well.accessibility().expect("recovered page");
    assert!(
        doc.children
            .iter()
            .any(|node| node.name.as_deref() == Some("••••••"))
    );
    assert!(
        !doc.nodes()
            .iter()
            .any(|node| node.name.as_deref().is_some_and(|s| s.contains("secret")))
    );
    tile.end(WhyEnded::SenderStopped);
    assert!(well.accessibility_shared().is_none());
    assert!(!tile.push_page(&first), "a late key cannot reopen the page");
    assert!(
        well.accessibility()
            .expect("empty well")
            .children
            .is_empty()
    );
}
