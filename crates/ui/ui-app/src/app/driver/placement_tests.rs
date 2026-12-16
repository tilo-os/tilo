//! A host's own relayout places the tree where its frames do: under the row of window-bar parts
//! a window outside a Tilo session keeps over the app.
use super::*;
use crate::widget::{Column, Spacer};

/// The tops the widgets whose test ids start `row-` stand at, in order.
fn tops(driver: &Driver) -> Vec<f64> {
    fn walk(node: &crate::headless::InspectionNode, out: &mut Vec<f64>) {
        if node
            .test_id
            .as_deref()
            .is_some_and(|id| id.starts_with("row-"))
        {
            out.push(node.rect[1]);
        }
        node.children.iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    walk(&driver.inspection().root, &mut out);
    out
}

/// Rows under a part bar taller than a list's overscan, placed again outside a frame: they stand
/// under the bar where the frame put them, not the bar's height up the window, where a list as
/// tall as its rows would take the window's band a bar's height down its rows.
#[test]
fn a_tree_placed_again_under_a_part_bar_stands_where_its_frame_put_it() {
    let column = Column::new()
        .push(Box::new(Spacer::fixed(20.0).with_id("row-0")))
        .push(Box::new(Spacer::fixed(20.0).with_id("row-1")));
    let mut driver = Driver::new_with_controlled_inputs(
        crate::State::new(),
        Box::new(column),
        (390, 480),
        Theme::light(),
        tilo_ui_base::font_catalog::fixture_renderer(),
        tilo_ui_base::permissions::MemberId::person("fixture-user"),
    );
    driver.app.layout.part_bar_inset = 60.0;
    driver.app.layout.layout_dirty = true;
    for _ in 0..8 {
        let _ = driver.poll_frame();
    }
    let framed = tops(&driver);
    assert!(
        framed.len() == 2 && framed[0] >= 60.0,
        "the frame stands the rows under the bar: {framed:?}"
    );
    driver.relayout();
    assert_eq!(
        tops(&driver),
        framed,
        "placed again under the part bar, the rows stand where the frame put them"
    );
}
