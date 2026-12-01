//! A header action the row lays out before its own face is known: one measured at nothing still
//! stands as a control a person presses, or names itself in the row's overflow. It is never
//! dropped from the row and from its menu both.

use super::*;
use taffy::Style;
use tilo_ui_app::widget::Button;

/// A header action that measures nothing, as one laid out before its label's metrics are read
/// does: it stands for a button, so the row treats it as one that folds, never as a control the
/// row keeps at any cost.
struct Unmeasured {
    button: Button,
}

impl Unmeasured {
    fn new() -> Self {
        Self {
            button: Button::new("file", "File"),
        }
    }
}

impl Widget for Unmeasured {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        taffy.widget_leaf(Style::default(), node_map, self)
    }

    fn measure(
        &mut self,
        _known: taffy::Size<Option<f32>>,
        _available: taffy::Size<taffy::AvailableSpace>,
        _text: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> taffy::Size<f32> {
        taffy::Size::ZERO
    }

    fn children(&self) -> Vec<&dyn Widget> {
        vec![&self.button]
    }

    fn accessibility(&self) -> Option<AccessNode> {
        self.button.accessibility()
    }

    fn name(&self) -> &'static str {
        "Unmeasured"
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// Whether the window draws a control reading `name` with room on the row.
fn drawn(harness: &Driver, name: &str) -> bool {
    harness.a11y_nodes().into_iter().any(|(_, node)| {
        node.label() == Some(name)
            && node
                .bounds()
                .is_some_and(|bounds| bounds.x1 - bounds.x0 > 0.5 && bounds.y1 - bounds.y0 > 0.5)
    })
}

fn shell() -> NavShell {
    NavShell::new()
        .content(TestLeaf::fill("content").boxed().0)
        .sidebar(TestLeaf::fill("sidebar").boxed().0)
        .sidebar_header("Notes", vec![Box::new(Unmeasured::new())])
}

#[test]
fn a_header_action_measured_at_nothing_stands_or_names_itself_in_the_overflow() {
    let (width, height) = (629, 636);
    let mut harness = harness(shell(), width, height, Theme::light());
    settle(&mut harness, width, height);
    assert!(
        drawn(&harness, "File") || drawn(&harness, "More actions"),
        "the row's action stands, or its overflow names it: the window reads {:?}",
        harness
            .a11y_nodes()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(|label| {
                let room = node.bounds().map_or("nowhere".to_owned(), |bounds| {
                    format!("{}x{}", bounds.x1 - bounds.x0, bounds.y1 - bounds.y0)
                });
                format!("{label:?} {room}")
            }))
            .collect::<Vec<_>>()
    );
}
