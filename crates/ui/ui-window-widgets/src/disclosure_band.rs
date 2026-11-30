//! [`DisclosureBand`] — any content that opens and closes in place in a column on the
//! disclosure motion (`motion::Disclosure`), as a banner does: it unrolls from its top
//! while what follows moves down with its edge, and when its view stops building it the
//! column rolls it up.

use std::collections::HashMap;

use taffy::style_helpers::{auto, length, percent};
use taffy::{NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Affine, Point, Rect};

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{
    widget::BandMotion, widget::Element, widget::TaffyTreeExt, widget::Widget, widget::layout_rect,
};
use tilo_ui_controls::widget::floating_surface::DetachedContent;

#[path = "disclosure_band_component.rs"]
mod component;
pub use component::DisclosureBandProps;

/// Content a view builds only while it is open (a tile's details under
/// it, a row's section), in a column as a band
/// ([`tilo_ui_base::widget::Disclosing::Band`]).
///
/// Built after its window has shown, it arrives: its box opens from the
/// top over its content while the widgets after it in its column move down
/// with its edge. When its view stops building it, the column draws it
/// leaving from its last paint. A key's result lands at once, and under
/// reduced motion its height lands while its content fades.
///
/// Its `key` is its identity across rebuilds: a band built again with the
/// same key goes on from the one it replaces (at rest stays at rest,
/// opening goes on opening), while one with another key arrives as the
/// other leaves, so switching from one section to another reads as one
/// closing and the other opening.
///
/// While it moves it stands out of its column's layout and takes no input;
/// its content is laid out across its slot in a tree of its own. At rest
/// the column lays it out like any other child.
pub struct DisclosureBand {
    child: Element,
    key: String,
    node: Option<NodeId>,
    child_node: Option<NodeId>,
    detached: Option<(DetachedContent, f64)>,
    built: bool,
    rect: Rect,
    layout_dirty: bool,
    dirty: bool,
    band: BandMotion,
}

impl DisclosureBand {
    /// `child` as a band known across rebuilds by `key`.
    pub fn new(key: impl Into<String>, child: Element) -> Self {
        Self {
            child,
            key: key.into(),
            node: None,
            child_node: None,
            detached: None,
            built: false,
            rect: Rect::ZERO,
            layout_dirty: true,
            dirty: true,
            band: BandMotion::new(true),
        }
    }

    /// The content it shows.
    #[must_use]
    pub fn child(&self) -> &dyn Widget {
        self.child.as_ref()
    }

    /// Its identity among the motions a rebuild leaves: never one a
    /// banner's text could name.
    fn carry_key(&self) -> String {
        format!("disclosure band\u{1f}{}", self.key)
    }

    fn hosting_changed(&self) -> bool {
        self.built && self.child_node.is_some() != self.band.in_flow(true)
    }

    fn style(&self) -> Style {
        Style {
            display: if self.band.in_flow(true) {
                taffy::Display::Flex
            } else {
                taffy::Display::None
            },
            flex_direction: taffy::FlexDirection::Column,
            flex_shrink: 0.0,
            size: Size {
                width: percent(1.0_f32),
                height: auto(),
            },
            min_size: Size {
                width: length(0.0_f32),
                height: auto(),
            },
            ..Default::default()
        }
    }

    fn place_detached(&mut self, text: &mut TextRenderer, theme: &Theme) {
        let slot = self.band.laid_rect;
        let width = slot.width();
        let stale = match &self.detached {
            Some((_, laid)) => (laid - width).abs() > 0.25 || self.child.is_layout_dirty(),
            None => true,
        };
        if stale {
            let content = DetachedContent::lay_out_across(self.child.as_mut(), theme, width, text);
            self.detached = Some((content, width));
        }
        let Some((content, _)) = &self.detached else {
            return;
        };
        self.child
            .apply_layout(&content.taffy, content.node, slot.origin());
        let height = content.size().1.ceil();
        self.band.laid_rect = Rect::new(slot.x0, slot.y0, slot.x1, slot.y0 + height);
    }
}

impl Widget for DisclosureBand {
    tilo_ui_base::described!();

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let changed = self.child.update(state, path);
        if self.band.layout_moved(true) {
            tilo_ui_base::widget::note_layout_moved();
        }
        changed
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.band.motion = theme.motion();
        let key = self.carry_key();
        self.band.build_keyed(&key);
        self.band.laid_in_flow = self.band.in_flow(true);
        self.built = true;
        let children = if self.band.laid_in_flow {
            self.detached = None;
            let child = self.child.build_layout(taffy, theme, node_map);
            self.child_node = Some(child);
            vec![child]
        } else {
            self.child_node = None;
            Vec::new()
        };
        let node = taffy.parent_node(self.style(), &children);
        node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        self.node = Some(node);
        node
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = if self.band.laid_in_flow {
            layout_rect(taffy, node, origin)
        } else {
            Rect::ZERO
        };
        if rect != self.rect {
            self.rect = rect;
            self.dirty = true;
        }
        if !self.band.laid_in_flow {
            self.band.unplaced = true;
            return;
        }
        self.band.laid_rect = self.rect;
        if let Some(child) = self.child_node {
            self.child.apply_layout(taffy, child, self.rect.origin());
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.band.motion = theme.motion();
        if !self.band.in_motion() {
            if self.rect.width() <= 0.0 {
                return;
            }
            let mut painted = self.band.take_painted();
            self.child
                .draw_child(&mut painted, Affine::IDENTITY, text, theme, &env);
            self.band.show_at_rest(painted, scene, transform);
            return;
        }
        if self.band.land_unplaced(true) {
            self.layout_dirty = true;
            return;
        }
        if !self.band.laid_in_flow && self.band.laid_rect.width() > 0.0 {
            self.place_detached(text, theme);
        }
        if self.band.laid_rect.width() <= 0.0 {
            return;
        }
        let mut painted = self.band.take_painted();
        self.child
            .draw_child(&mut painted, Affine::IDENTITY, text, theme, &env);
        self.band.show_moving(painted, scene, transform);
    }

    fn needs_animation_frame(&self) -> bool {
        self.band.needs_frame(true) || self.child.needs_animation_frame()
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if self.band.in_motion() {
            regions.push(self.band.laid_rect);
        } else if self.needs_redraw() || self.needs_animation_frame() {
            regions.push(self.rect);
        }
    }

    fn marks(&self) -> tilo_ui_base::widget::Marks {
        tilo_ui_base::widget::Marks::BAND
    }

    fn note_placement(&mut self, placement: tilo_ui_base::widget::Placement) {
        self.band.note_placement(placement);
    }

    fn place_disclosing(&mut self, slot: Rect) {
        self.band.place(slot);
    }

    fn paint_bounds(&self) -> Rect {
        self.band.paint_bounds(self.rect)
    }

    fn disclosing(&self) -> Option<tilo_ui_base::widget::Disclosing> {
        self.band.disclosing()
    }

    /// At rest only: on its way it takes no input, as the band its column
    /// draws leaving takes none.
    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        let Some(node) = self.child_node.filter(|_| self.band.laid_in_flow) else {
            return;
        };
        tilo_ui_base::widget::route_to_children(
            std::slice::from_mut(&mut self.child),
            &[node],
            event,
            ctx,
        );
    }

    fn children(&self) -> Vec<&dyn Widget> {
        vec![self.child.as_ref()]
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![self.child.as_mut()]
    }

    /// Dirty when it should join or leave the layout; its content counts
    /// only while the layout places it.
    fn is_layout_dirty(&self) -> bool {
        self.layout_dirty
            || self.band.layout_moved(true)
            || (self.band.laid_in_flow && self.child.is_layout_dirty())
    }

    fn layout_needs_measure(&self) -> bool {
        self.is_layout_dirty()
    }

    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn take_structure_dirty(&mut self) -> bool {
        let own = std::mem::take(&mut self.band.structure_dirty) || self.hosting_changed();
        tilo_ui_base::widget::defaults::take_structure_dirty(self.children_mut()) || own
    }

    /// Coming to rest in its column, or setting off from it, the band mounts its content under its
    /// own node or lets go of it there ([`Self::remount_children`]): the rest of the window keeps
    /// its tree. What its content changes in place it carries out in place while the column lays
    /// it out; on its way, its content is laid out in a tree of its own, which the host does not
    /// hold.
    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        use tilo_ui_base::widget::StructureChange;
        let own = std::mem::take(&mut self.band.structure_dirty) || self.hosting_changed();
        let child = self.child.take_structure_change();
        if self.node.is_none() || (self.child_node.is_none() && child.rebuilds()) {
            return StructureChange::of(own || child.rebuilds());
        }
        if own {
            StructureChange::Children.join(child)
        } else {
            child
        }
    }

    fn remount_children(&mut self, remount: &mut tilo_ui_base::widget::Remount<'_>) -> bool {
        let in_flow = self.band.in_flow(true);
        if self.child_node.is_some() == in_flow {
            return self.child_node.is_none() || self.child.remount_children(remount);
        }
        let Some(node) = self.node else {
            return false;
        };
        self.band.laid_in_flow = in_flow;
        if let Some(left) = self.child_node.take() {
            remount.unmount(left);
        }
        let children = if in_flow {
            self.detached = None;
            let child = remount.mount(node, self.child.as_mut());
            self.child_node = Some(child);
            vec![child]
        } else {
            Vec::new()
        };
        remount.taffy().set_style(node, self.style()).is_ok()
            && remount.set_children(node, &children).is_ok()
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
            || self.band.in_motion()
            || (self.child.needs_redraw() || self.child.needs_animation_frame())
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.child.mark_drawn();
    }

    fn name(&self) -> &'static str {
        "DisclosureBand"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }
}

impl Drop for DisclosureBand {
    fn drop(&mut self) {
        let key = self.carry_key();
        self.band.leave(key, self.rect, true);
    }
}
