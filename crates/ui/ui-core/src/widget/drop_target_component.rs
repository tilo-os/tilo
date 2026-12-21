//! [`DropTarget`](super::DropTarget) as a described component.

use tilo_ui_base::widget::Element;
use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::PartViews,
    component::ResourceId,
};

use super::DropTarget;

/// A view that takes what another view dragged to it: a chat composer takes an attachment, a
/// dock takes a resource. A drag over it draws the toolkit's drop line, and letting go inside
/// it reports what the drag carried.
///
/// It takes a resource dragged out of any [`ui.DragSource`](super::DragSource), a run's item
/// ([`ui.DragItem`](super::DragItem)), and the device files a source of this same window stands
/// for — a file manager's entry let go on a folder's row, even while the desktop carries it.
/// A file dragged in from another application is not taken here, so it is never silently
/// swallowed (`ui.DropZone` and a window's own `drop` are for those).
#[derive(Component, Default)]
#[component(name = "DropTarget", role = "Group")]
pub struct DropTargetProps {
    /// What it draws.
    #[component(part(default))]
    pub content: Option<Element>,
    /// A resource was dropped on it: carries the resource the drag carried, as its address,
    /// and where inside the target it was let go — its x, then its y, in the target's own
    /// logical pixels. The view decides what to do with it — a composer attaches it to the
    /// draft, a canvas places it where it was dropped, a shell puts what it holds back there.
    #[component(event(value = ResourceId, at = Vec<i64>))]
    pub drop: Event,
    /// Device files a source of this window stood for were dropped on it: carries their paths,
    /// and where inside the target they were let go, as `drop` says it. A folder's row moves
    /// them into its folder.
    #[component(event(value = Vec<String>, at = Vec<i64>))]
    pub drop_files: Event,
    /// A drag has rested on it while still held: no value. It fires once per drag, after the drag
    /// has stayed on the target for a moment, so a view can open what the target stands for — a
    /// folder's row opens its folder under the pointer carrying a file, and the person lets go
    /// inside it.
    #[component(event)]
    pub hover: Event,
    /// Fill the height of the room it is given rather than standing as tall as what it holds: a
    /// gap between windows, so a tab carried into it at any height lands.
    pub fill_height: bool,
    /// For an edge lane, the addresses of the resources it can receive. A matching
    /// drag reveals a guide before it enters the lane. Empty keeps a regular target.
    #[component(data)]
    pub guide_for: Vec<String>,
    /// Anchor the guide to the bottom or right rim of the lane. By default
    /// it opens inward from the top or left rim.
    pub guide_end: bool,
    /// Space before the guide in logical pixels. The entire lane still accepts drops.
    pub guide_before: f64,
    /// Space after the guide in logical pixels. The entire lane still accepts drops.
    pub guide_after: f64,
}

impl Described for DropTarget {
    type Props = DropTargetProps;

    fn from_props(key: &str, props: DropTargetProps) -> Self {
        let DropTargetProps {
            content,
            drop,
            drop_files,
            hover,
            fill_height,
            guide_for,
            guide_end,
            guide_before,
            guide_after,
        } = props;
        let empty = || {
            Box::new(tilo_ui_base::widget::Spacer::token(
                tilo_ui_base::tokens::SpacingStep::S0,
            )) as Element
        };
        let child = content.unwrap_or_else(empty);
        let mut target = if fill_height {
            Self::filling(key, child, drop)
        } else {
            Self::new(key, child, drop)
        };
        target.guide_for = guide_for;
        target.guide_end = guide_end;
        target.guide_insets = (guide_before.max(0.0), guide_after.max(0.0));
        target.with_files(drop_files).with_spring(hover)
    }

    fn set_props(&mut self, props: DropTargetProps) -> bool {
        let DropTargetProps {
            content,
            drop,
            drop_files,
            hover,
            fill_height,
            guide_for,
            guide_end,
            guide_before,
            guide_after,
        } = props;
        // How tall the target stands is how it is built, not something it changes in place.
        if fill_height != self.fills_height() {
            return false;
        }
        self.guide_for = guide_for;
        self.guide_end = guide_end;
        self.guide_insets = (guide_before.max(0.0), guide_after.max(0.0));
        self.set_content(content, drop, drop_files);
        self.set_spring(hover);
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "content").then_some(self as &mut dyn PartViews)
    }
}
