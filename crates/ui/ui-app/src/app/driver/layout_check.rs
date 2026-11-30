//! What a layout check reads off a driven app beside its frame: what its frames built and what a
//! capture still waits for.

use super::Driver;
use tilo_ui_base::widget::Widget;

impl Driver {
    /// Layout nodes the app's frames built since it was made: every node of each tree a frame
    /// built again, and each node a change carried out in place mounted. A frame that kept its
    /// tree builds none.
    #[must_use]
    pub fn layout_nodes_built(&self) -> u64 {
        self.app.layout.frames.nodes_built
    }

    /// The widgets waiting on work whose completion will replace a placeholder
    /// ([`Widget::has_pending_visual_work`]) that none of their children explains, each as its path
    /// of names from the app's root: what a capture waits for that asks for no frame of its own.
    #[must_use]
    pub fn pending_visual_work(&self) -> Vec<String> {
        fn visit(widget: &dyn Widget, path: &mut Vec<String>, out: &mut Vec<String>) {
            let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(widget) else {
                return;
            };
            if !widget.has_pending_visual_work() {
                return;
            }
            path.push(widget.name().to_owned());
            let before = out.len();
            let mut see = |child: &dyn Widget| visit(child, path, out);
            // A decorator's child is what it stands for, not what that widget holds: the sample
            // that waits is named by its own type, never by the pane around it.
            if !widget.for_each_layout_child(&mut see) {
                widget.for_each_child(&mut see);
            }
            if out.len() == before {
                let detail = widget.animation_detail().unwrap_or_default();
                out.push(format!(
                    "{} <{}>: {detail}",
                    path.join("/"),
                    widget.concrete_type_name()
                ));
            }
            path.pop();
        }
        let mut out = Vec::new();
        visit(self.app.root_widget.as_ref(), &mut Vec::new(), &mut out);
        out
    }
}
