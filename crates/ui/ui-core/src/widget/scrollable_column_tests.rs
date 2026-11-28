//! A column laid out inside a scroll view: its gaps count in the scrolled content, a horizontal
//! view keeps its cross axis stretched, and a bare leading text keeps its box and paints.

use std::collections::HashMap;

use taffy::{NodeId, TaffyTree};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_controls::widget::{Column, Container, Text};
use vello::Scene;
use vello::kurbo::{Affine, Point};
use vello_encoding::DrawTag;

use super::Scrollable;

fn lay_out(root: &mut dyn Widget) -> (TaffyTree<()>, NodeId) {
    let theme = Theme::dark();
    let mut taffy = TaffyTree::<()>::new();
    let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
    let mut tr = TextRenderer::new();
    let node = root.build_layout(&mut taffy, &theme, &mut node_map);
    taffy
        .compute_layout_with_measure(
            node,
            taffy::Size {
                width: taffy::AvailableSpace::Definite(800.0),
                height: taffy::AvailableSpace::Definite(600.0),
            },
            |known, available, node_id, _, _| {
                if let Some(&ptr) = node_map.get(&node_id) {
                    unsafe { (*ptr).measure(known, available, &mut tr) }
                } else {
                    taffy::Size::ZERO
                }
            },
        )
        .unwrap();
    root.apply_layout(&taffy, node, Point::new(0.0, 0.0));
    (taffy, node)
}

fn glyph_count(root: &mut dyn Widget) -> usize {
    let theme = Theme::dark();
    let mut tr = TextRenderer::new();
    let presence = tilo_ui_base::presence::PresenceCtx::default();
    let mut scene = Scene::new();
    // Draw through the column's cached-draw path (the buggy one) — that's where the leading Text was
    // dropped.
    root.draw(&mut tilo_ui_base::draw::DrawCtx::new(
        &mut scene,
        Affine::IDENTITY,
        &mut tr,
        &theme,
        presence.draw_env(),
    ));
    scene
        .encoding()
        .draw_tags
        .iter()
        .filter(|t| matches!(**t, DrawTag::IMAGE) || **t == DrawTag::COLOR)
        .count()
}

tilo_test_env::scenario! {
    /// A column inside a scroll view: what it measures is what scrolls, and what it holds paints.
    fn a_column_in_a_scroll_view_scrolls_what_it_measures;

    phase the_gaps_count_in_the_scrolled_height_and_a_horizontal_view_stretches_across;
    {
        fn intrinsic_column_gap_contributes_to_scrollable_content_height() {
        use tilo_ui_base::widget::ScrollAxis;

        let inner = Column::new()
            .with_intrinsic_height()
            .with_no_padding()
            .with_gap(20.0)
            .push(Box::new(
                Container::new().with_no_padding().with_height(30.0),
            ))
            .push(Box::new(
                Container::new().with_no_padding().with_height(30.0),
            ))
            .push(Box::new(
                Container::new().with_no_padding().with_height(30.0),
            ));
        let mut scroll = Scrollable::new(ScrollAxis::Vertical)
            .with_height(50.0)
            .with_child(Box::new(inner));

        let (taffy, scroll_node) = lay_out(&mut scroll);

        let inner = scroll.children()[0];
        let inner_node = taffy.children(scroll_node).unwrap()[0];
        assert_eq!(scroll.get_rect().height(), 50.0);
        assert_eq!(taffy.layout(inner_node).unwrap().size.height, 130.0);
        assert_eq!(inner.get_rect().height(), 130.0);
        assert_eq!(inner.children()[2].get_rect().y0, 100.0);
        assert_eq!(scroll.max_offset_y(), 80.0);
    }


    fn horizontal_scrollable_keeps_cross_axis_stretch() {
        use tilo_ui_base::widget::ScrollAxis;

        let mut scroll = Scrollable::new(ScrollAxis::Horizontal)
            .with_height(50.0)
            .with_child(Box::new(
                Container::new().with_no_padding().with_width(1_200.0),
            ));

        let _ = lay_out(&mut scroll);

        assert_eq!(scroll.get_rect().height(), 50.0);
        assert_eq!(scroll.children()[0].get_rect().height(), 50.0);
    }

        intrinsic_column_gap_contributes_to_scrollable_content_height();
        horizontal_scrollable_keeps_cross_axis_stretch();
    }

    phase a_leading_text_in_a_scrolled_column_is_drawn;
    {
        /// The settings scenario: a bare leading `Text` (NOT wrapped in a
        /// Row or Container) at the head of an intrinsic-height Column hosted
        /// inside a `Scrollable`. This is the exact shape Settings worked
        /// around by wrapping every heading in a background Container. The
        /// leading Text must resolve a non-degenerate rect through the measure
        /// pass.
        fn bare_leading_text_in_scrolled_intrinsic_column() {
        use tilo_ui_base::widget::ScrollAxis;
        let inner = Column::new()
            .with_intrinsic_height()
            .push(Box::new(Text::new("Section Heading")))
            .push(Box::new(
                Container::new()
                    .with_background()
                    .with_child(Box::new(Text::new("Row one"))),
            ))
            .push(Box::new(Text::new("Another Heading")))
            .push(Box::new(
                Container::new()
                    .with_background()
                    .with_child(Box::new(Text::new("Row two"))),
            ));
        let mut scroll = Scrollable::new(ScrollAxis::Vertical).with_child(Box::new(inner));
        let _ = lay_out(&mut scroll);

        let inner_col = &scroll.children()[0];
        let lead = inner_col.children()[0];
        let r = lead.get_rect();
        assert!(
            r.width() > 1.0 && r.height() > 1.0,
            "bare leading Text in a scrolled intrinsic Column collapsed: {r:?}"
        );

        // And it must actually paint.
        let fills = glyph_count(&mut scroll);
        assert!(fills >= 3, "expected headings + rows to paint; got {fills}");
    }

        bare_leading_text_in_scrolled_intrinsic_column();
    }
}
