//! A painted surface's retained button is operated through the accessibility child walk, and
//! the route the walk takes reads back as it was written.
use std::cell::Cell;
use std::rc::Rc;
use tilo_ui_base::a11y_child_route::*;

use tilo_ui_app::widget::{Button, TextInput};
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use tilo_ui_window_widgets::Embedded;
use vello::kurbo::Rect;

struct Painter {
    button: Embedded<Button>,
    rect: Rect,
}

impl Widget for Painter {
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        taffy.fill_leaf(node_map, self)
    }

    fn apply_layout(
        &mut self,
        taffy: &taffy::TaffyTree<()>,
        node: taffy::NodeId,
        origin: vello::kurbo::Point,
    ) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        let at = Rect::new(40.0, 60.0, 200.0, 60.0);
        self.button.layout(at, theme, text);
        self.button.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            scene,
            transform,
            text,
            theme,
            env.clone(),
        ));
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &str {
        "Painter"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Some(
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Group)
                .with_name("Painted"),
        )
    }

    fn children(&self) -> Vec<&dyn Widget> {
        vec![self.button.widget()]
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![self.button.widget_mut()]
    }

    fn lays_out_child(&self, _child_index: usize) -> bool {
        true
    }
}

struct PaintedFields {
    fields: Vec<Embedded<TextInput>>,
    rect: Rect,
}

impl Widget for PaintedFields {
    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        _theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<taffy::NodeId, *mut dyn Widget>,
    ) -> taffy::NodeId {
        taffy.fill_leaf(node_map, self)
    }

    fn apply_layout(
        &mut self,
        taffy: &taffy::TaffyTree<()>,
        node: taffy::NodeId,
        origin: vello::kurbo::Point,
    ) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        for (index, field) in self.fields.iter_mut().enumerate() {
            #[allow(
                clippy::cast_precision_loss,
                reason = "a test fixture places a handful of fields"
            )]
            let top = 40.0 + index as f64 * 40.0;
            let at = Rect::new(40.0, top, 320.0, top + 28.0);
            field.layout(at, theme, text);
            field.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                scene,
                transform,
                text,
                theme,
                env.clone(),
            ));
        }
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn name(&self) -> &str {
        "PaintedFields"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        Some(
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Group)
                .with_name("Painted fields"),
        )
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.fields
            .iter()
            .map(|field| field.widget() as &dyn Widget)
            .collect()
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.fields
            .iter_mut()
            .map(|field| field.widget_mut() as &mut dyn Widget)
            .collect()
    }

    fn lays_out_child(&self, _child_index: usize) -> bool {
        true
    }
}

tilo_test_env::scenario! {
    fn a_child_route_is_walked_and_reads_back;

    phase a_painted_surfaces_retained_button_is_operated_through_the_walk;
    {
        let pressed = Rc::new(Cell::new(0));
        let button = Button::new("play", "Play").on_open({
            let pressed = Rc::clone(&pressed);
            move || pressed.set(pressed.get() + 1)
        });
        let painter = Painter {
            button: Embedded::new(button),
            rect: Rect::ZERO,
        };
        let mut harness = tilo_ui_app::headless::Driver::for_root(
            tilo_ui_app::State::new(),
            painter,
            (400, 300),
            tilo_ui_base::theme::Theme::dark(),
        );
        harness.relayout();
        let update = harness.a11y_tree_update();
        let (id, node) = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Play"))
            .expect("the button is exported");
        let bounds = node.bounds().expect("where it is drawn");
        assert!(bounds.x0 >= 40.0 && bounds.y0 >= 60.0, "{bounds:?}");
        harness
            .perform_a11y_action(*id, &tilo_ui_base::a11y::Action::Activate)
            .expect("the walk routes to the button");
        assert_eq!(pressed.get(), 1);
    }

    phase a_route_reads_back_as_written;
    {
        let plain = encode(&[2, 0], None);
        assert_eq!(plain, "tilo.child:2/0");
        assert!(matches!(decode(&plain), Some((path, Inner::Widget)) if path == [2, 0]));
        let semantic = encode(&[1], Some("menu:item:3"));
        assert!(
            matches!(decode(&semantic), Some((path, Inner::Semantic("menu:item:3"))) if path == [1])
        );
        let keyed = encode(&[0, 4], Some(&keys(&[7, 9])));
        assert!(
            matches!(decode(&keyed), Some((path, Inner::Keys(keys))) if path == [0, 4] && keys == [7, 9])
        );
        assert!(decode("tilo.child:").is_none());
        assert!(decode("music.page-widget.play").is_none());
    }

    phase a_routed_fields_text_run_has_its_own_id;
    {
        let fields = (0..16)
            .map(|index| {
                Embedded::new(TextInput::local().with_initial_value(&format!("field {index}")))
            })
            .collect();
        let painter = PaintedFields {
            fields,
            rect: Rect::ZERO,
        };
        let mut harness = tilo_ui_app::headless::Driver::for_root(
            tilo_ui_app::State::new(),
            painter,
            (800, 600),
            tilo_ui_base::theme::Theme::dark(),
        );
        harness.relayout();
        let update = harness.a11y_tree_update();
        // Every routed field's run must be a node of its own. Take one whose
        // synthetic id has bit 62 set: a run addressed by a single tag would share
        // that id instead.
        let (field_id, field) = update
            .nodes
            .iter()
            .find(|(id, node)| {
                node.role() == tilo_ui_base::accesskit::Role::TextInput
                    && id.0 & (1u64 << 62) != 0
            })
            .expect("a routed field in the text-run bit's half");
        let run_id = field
            .children()
            .iter()
            .copied()
            .find(|child| {
                update.nodes.iter().any(|(id, node)| {
                    id == child && node.role() == tilo_ui_base::accesskit::Role::TextRun
                })
            })
            .expect("the field exports its run as a child");
        assert_ne!(
            *field_id, run_id,
            "a routed field's run has its own id, never the field's"
        );
        // Focus has no layout node of the field to sit on, so it sits on the
        // widget the field is routed from. A run that resolved to nothing would
        // leave it at the root: an unresolved id is answered with success and no
        // effect, so the outcome is what says the route was found.
        let owner_id = update
            .nodes
            .iter()
            .find(|(_, node)| node.children().contains(field_id))
            .map(|(id, _)| *id)
            .expect("the field is routed from a laid-out widget");
        harness
            .perform_a11y_action(run_id, &tilo_ui_base::a11y::Action::Focus)
            .expect("the run is in the frame");
        assert_eq!(
            harness.a11y_tree_update().focus,
            owner_id,
            "focusing a field's run reaches the field's route"
        );
    }
}
