//! A watched page is drawn from the other device's display list, as a read-only window.
//! The renderer and the accessibility tree use the same placement. Neither the shell nor
//! the web engine on this device receives a URL to navigate or a way to send input back.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use tilo_live::page::PageObject;
use tilo_session_core::desktop::i18n::t_args;
use tilo_ui_base::a11y::{AccessNode, AccessState, Role, SharedAccessNode};
use tilo_ui_base::draw::DrawCtx;
use tilo_ui_webview::paint::stream::wire::{Payload, Viewer};
use tilo_ui_webview::paint::stream::{Frame, Item, intersect};
use tilo_ui_webview::paint::{PageCanvas, PageRenderer};
use ui::widget::window_well::WellContent;
use vello::kurbo::{Affine, Rect, Vec2};
use vello::peniko::Fill;

#[cfg(test)]
mod tests;

/// A reader gets the runs in the visible viewport, in paint order. A large document with
/// many more runs offscreen costs no more nodes than a single screen.
const TEXT_RUNS: usize = 512;

pub(super) struct PageStream {
    name: String,
    viewer: RefCell<Viewer>,
    renderer: RefCell<PageRenderer>,
    named: RefCell<Option<(Rect, SharedAccessNode)>>,
    revision: Cell<u64>,
}

impl PageStream {
    pub(super) fn new(title: &str, sharer: &str) -> Rc<Self> {
        let name = if sharer.is_empty() {
            title.to_owned()
        } else {
            t_args(
                "peer-window-name",
                &[("window", title.into()), ("device", sharer.into())],
            )
        };
        Rc::new(Self {
            name,
            viewer: RefCell::default(),
            renderer: RefCell::default(),
            named: RefCell::default(),
            revision: Cell::default(),
        })
    }

    pub(super) fn apply(&self, object: &PageObject) -> bool {
        let mut viewer = self.viewer.borrow_mut();
        let changed = match Payload::decode(&object.payload) {
            Ok(payload) if object.whole == matches!(payload, Payload::Key(_)) => {
                viewer.apply(payload)
            }
            _ => viewer.lose(),
        };
        if changed {
            self.revision.set(self.revision.get().wrapping_add(1));
            self.named.take();
            if viewer.is_lost() {
                self.renderer.take();
            }
        }
        changed
    }

    pub(super) fn lost(&self) -> bool {
        self.viewer.borrow().is_lost()
    }

    pub(super) fn shown(&self) -> bool {
        self.viewer.borrow().frame().is_some()
    }

    /// Clear even a reference a well still holds during the pass that ended this share.
    pub(super) fn end(&self) {
        self.viewer.borrow_mut().clear();
        self.renderer.take();
        self.named.take();
        self.revision.set(self.revision.get().wrapping_add(1));
    }
}

/// Fit the publisher's whole viewport in the well without cropping or distorting it.
fn placement(frame: &Frame, rect: Rect, transform: Affine) -> Option<Affine> {
    let width = f64::from(frame.viewport.x);
    let height = f64::from(frame.viewport.y);
    let scale = (rect.width() / width).min(rect.height() / height);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Some(
        transform
            .pre_translate(rect.center().to_vec2())
            .pre_scale(scale)
            .pre_translate(Vec2::new(-width / 2.0, -height / 2.0)),
    )
}

impl WellContent for PageStream {
    fn revision(&self) -> u64 {
        self.revision.get()
    }

    fn draw(&self, rect: Rect, ctx: &mut DrawCtx<'_>) {
        let viewer = self.viewer.borrow();
        let Some(frame) = viewer.frame() else { return };
        let (scene, transform, text, theme, _) = ctx.parts();
        let Some(at) = placement(frame, rect, transform) else {
            return;
        };
        scene.fill(
            Fill::NonZero,
            transform,
            theme.tokens.colors.surfaces.base,
            None,
            &rect,
        );
        let blobs = |hash: &[u8; 32]| viewer.blob(hash);
        let mut canvas = PageCanvas {
            scene,
            transform: at,
            text,
            blobs: &blobs,
        };
        self.renderer.borrow_mut().draw(&mut canvas, frame);
    }

    fn accessibility(&self, rect: Rect) -> SharedAccessNode {
        if let Some((at, named)) = self.named.borrow().as_ref()
            && *at == rect
        {
            return named.clone();
        }
        let mut named = SharedAccessNode {
            node: AccessNode::new(Role::Document)
                .with_name(self.name.clone())
                .with_bounds(rect)
                .with_state(AccessState::new().read_only(true)),
            children: Vec::new(),
        };
        let viewer = self.viewer.borrow();
        let Some(frame) = viewer.frame() else {
            return named;
        };
        let Some(at) = placement(frame, rect, Affine::IDENTITY) else {
            return named;
        };
        frame.visible_items(|item, offset, clip, _opacity| {
            let Item::Text { text, rect, .. } = item else {
                return;
            };
            if named.children.len() >= TEXT_RUNS || text.trim().is_empty() {
                return;
            }
            let shown = intersect(clip, rect.translate(offset.x, offset.y));
            let bounds = Rect::from_origin_size(
                (f64::from(shown.x), f64::from(shown.y)),
                (f64::from(shown.w), f64::from(shown.h)),
            );
            named.children.push(Arc::new(
                AccessNode::new(Role::StaticText)
                    .with_name(text.trim().to_owned())
                    .with_bounds(at.transform_rect_bbox(bounds)),
            ));
        });
        self.named.replace(Some((rect, named.clone())));
        named
    }
}
