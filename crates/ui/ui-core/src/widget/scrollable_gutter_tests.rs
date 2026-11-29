//! The bar's gutter across the passes of one layout.
use super::test_support::*;

use std::collections::HashMap;
use taffy::{NodeId, TaffyTree};

use super::Scrollable;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::{widget::Column, widget::Text};

/// A parent sizing itself to its content lays the view out in a box other than the one it gets.
#[test]
fn a_gutter_needed_only_in_a_box_measured_on_the_way_is_given_back() {
    let mut lines = Column::new().with_intrinsic_height();
    for i in 0..4 {
        lines = lines.push(Box::new(Text::new(&format!("line {i}"))));
    }
    let mut scroll = Scrollable::new_vertical().with_child(Box::new(lines));
    let mut taffy = TaffyTree::<()>::new();
    let mut nodes: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = scroll.build_layout(&mut taffy, &Theme::dark(), &mut nodes);

    assert!(
        pass(&mut scroll, &mut taffy, node, &nodes, 20.0),
        "the short box overflows: a gutter"
    );
    assert!(
        !pass(&mut scroll, &mut taffy, node, &nodes, 300.0),
        "the content fits the box it gets, so its bar's gutter is given back"
    );
}

/// A page that overflows lays its content inside the bar's trailing gutter: no field, focus ring
/// or card's edge ever stands under the bar. Content that fits keeps the whole width it is given,
/// as the test above gives the gutter back.
#[test]
fn a_page_that_overflows_lays_its_content_inside_the_bar_s_gutter() {
    let mut lines = Column::new().with_intrinsic_height();
    for i in 0..20 {
        lines = lines.push(Box::new(Text::new(&format!("line {i}"))));
    }
    let mut scroll = Scrollable::new_vertical().with_child(Box::new(lines));
    let mut taffy = TaffyTree::<()>::new();
    let mut nodes: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = scroll.build_layout(&mut taffy, &Theme::dark(), &mut nodes);

    assert!(
        pass(&mut scroll, &mut taffy, node, &nodes, 40.0),
        "the page overflows its box: the bar takes the trailing gutter"
    );
    assert!(
        scroll.vbar_active(),
        "the bar is there, in the gutter it took"
    );
    let child = scroll
        .child_node
        .expect("the page's content stands in a node");
    let content = taffy
        .layout(child)
        .expect("the content is laid out")
        .size
        .width;
    let gutter = scroll.content_gutter;
    assert!(
        (content + gutter - 400.0).abs() < 0.5,
        "the content ends where the gutter starts: it stands {content} wide with {gutter} free \
         in the 400 the view holds"
    );
}

/// A page whose edge fades says so where it goes on: the foot fades while there is more below it,
/// and the fade ends at the edge the page has reached.
#[test]
fn a_page_that_fades_its_edges_names_the_one_it_goes_on_under() {
    use tilo_ui_base::surface::ContentEdge;
    let mut lines = Column::new().with_intrinsic_height();
    for i in 0..20 {
        lines = lines.push(Box::new(Text::new(&format!("line {i}"))));
    }
    let mut scroll = Scrollable::new_vertical()
        .with_edge_fade()
        .with_child(Box::new(lines));
    let mut taffy = TaffyTree::<()>::new();
    let mut nodes: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let node = scroll.build_layout(&mut taffy, &Theme::dark(), &mut nodes);

    assert!(
        pass(&mut scroll, &mut taffy, node, &nodes, 40.0),
        "the page overflows"
    );
    assert_eq!(
        scroll.faded_edges(),
        vec![ContentEdge::Bottom],
        "the foot is the only edge with more under it"
    );
    scroll.scroll_by(0.0, f32::MAX);
    assert_eq!(
        scroll.faded_edges(),
        vec![ContentEdge::Top],
        "at its foot the page says what is above it, and nothing below"
    );
}
