//! The page a device may show. The wire receiver applies deltas to a frame. A viewer also
//! checks that the frame can actually be painted and keeps its images by digest. Losing a
//! delta retires the previous frame until the publisher supplies a whole page again.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::wire::{MAX_BLOB_BYTES, MAX_PAYLOAD_BYTES, Payload, Receiver};
use crate::{Anchor, BlobRef, Frame, Item, LayerId, Point, ROOT, Rect, intersect};

/// The most layers a renderer descends through for a single item. A page is a tree, so
/// no layer can occur twice, either under itself or under two parents.
const MAX_DEPTH: usize = 128;
/// Keep the frame within the viewport carried by a page announcement
/// (`tilo_live::share::MAX_VIEW_SIDE`), even when a patch resizes it.
const MAX_VIEW_SIDE: f32 = 8192.0;
/// At its queue bound the publisher starts over with a whole frame.
pub const MAX_PATCHES: usize = 64;
/// Images can return later in the same page without their bytes being sent again. Keep
/// the most recent ones, bounded both for photographs and for very small icons.
const IMAGE_BYTES: usize = 8 * MAX_PAYLOAD_BYTES;
const IMAGES: usize = 256;

/// A receiver and its bounded, verified image store for one watched page. A failure
/// retires that page until its host supplies another whole frame.
#[derive(Default)]
pub struct Viewer {
    receiver: Receiver,
    images: HashMap<[u8; 32], Arc<Vec<u8>>>,
    order: VecDeque<[u8; 32]>,
    bytes: usize,
}

impl Viewer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one decoded object of this page. True when the viewer should repaint, including
    /// for an image that completed an earlier frame, or the loss of the page.
    pub fn apply(&mut self, payload: Payload) -> bool {
        let shown = self.frame().is_some();
        match &payload {
            Payload::Key(frame) if self.frame() == Some(frame) => return false,
            // Even a still page may only send images after its key. If that key went
            // missing there may be no later delta to reveal the gap.
            Payload::Blob { .. } | Payload::Patches(_) if !shown => return self.lose(),
            Payload::Patches(patches) => {
                if patches.is_empty() {
                    return false;
                }
                if patches.len() > MAX_PATCHES {
                    return self.lose();
                }
            }
            Payload::Blob { .. } | Payload::Key(_) => {}
        }
        if let Some((hash, bytes)) = self.receiver.apply(payload) {
            return self.put_image(hash, bytes);
        }
        if self.receiver.is_lost() || !self.receiver.frame().is_some_and(Frame::paintable) {
            self.lose();
            return shown;
        }
        true
    }

    /// No frame or image of this share survives its end.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A payload could not be decoded or a delta did not apply. A restart must provide
    /// a whole frame. Whether the viewer had anything on screen to take away.
    pub fn lose(&mut self) -> bool {
        let shown = self.frame().is_some();
        self.clear();
        self.receiver.lose();
        shown
    }

    #[must_use]
    pub const fn is_lost(&self) -> bool {
        self.receiver.is_lost()
    }

    #[must_use]
    pub const fn frame(&self) -> Option<&Frame> {
        self.receiver.frame()
    }

    #[must_use]
    pub fn blob(&self, hash: &[u8; 32]) -> Option<Arc<Vec<u8>>> {
        self.images.get(hash).cloned()
    }

    fn put_image(&mut self, hash: [u8; 32], bytes: Vec<u8>) -> bool {
        if bytes.is_empty()
            || bytes.len() > MAX_BLOB_BYTES
            || self.images.contains_key(&hash)
            || !self.frame().is_some_and(|frame| {
                frame
                    .blobs()
                    .any(|image| matches!(image, BlobRef::Hash(h) if h == &hash))
            })
            || blake3::hash(&bytes).as_bytes() != &hash
        {
            return false;
        }
        self.bytes = self.bytes.saturating_add(bytes.len());
        self.images.insert(hash, Arc::new(bytes));
        self.order.push_back(hash);
        while self.bytes > IMAGE_BYTES || self.order.len() > IMAGES {
            let Some(expired) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.images.remove(&expired) {
                self.bytes = self.bytes.saturating_sub(removed.len());
            }
        }
        true
    }
}

/// One step of drawing a viewport. A layer's opacity applies to the group as a whole.
/// A renderer that flattens layers can instead use [`Frame::visible_items`].
#[derive(Clone, Copy)]
pub enum PaintOp<'a> {
    Push {
        clip: Rect,
        opacity: f32,
    },
    Draw {
        item: &'a Item,
        offset: Point,
        clip: Rect,
        opacity: f32,
    },
    Pop,
}

impl Frame {
    fn paintable(&self) -> bool {
        if !(1.0..=MAX_VIEW_SIDE).contains(&self.viewport.x)
            || !(1.0..=MAX_VIEW_SIDE).contains(&self.viewport.y)
        {
            return false;
        }
        // A series of small insertions must not build a page larger than the largest
        // whole frame a new viewer could receive. Counting takes no second byte buffer.
        if !postcard::experimental::serialized_size(self).is_ok_and(|size| size < MAX_PAYLOAD_BYTES)
        {
            return false;
        }
        let mut seen = HashSet::new();
        let mut stack = vec![(ROOT, ROOT, 0_usize)];
        while let Some((id, parent, depth)) = stack.pop() {
            let Some(layer) = self.layers.get(&id) else {
                return false;
            };
            if depth > MAX_DEPTH
                || !seen.insert(id)
                || layer.parent != parent
                || !layer.opacity.is_finite()
                || ![layer.origin, layer.scroll, layer.size]
                    .iter()
                    .all(|p| p.x.is_finite() && p.y.is_finite())
            {
                return false;
            }
            for item in &layer.items {
                if let Item::Layer(child) = item {
                    stack.push((*child, id, depth.saturating_add(1)));
                } else if !valid_item(item) {
                    return false;
                }
            }
        }
        seen.len() == self.layers.len()
    }

    /// Walk visible items in paint order. The offset takes an item's own coordinates to the
    /// viewport. The clip already intersects the viewport and every enclosing clipping layer.
    /// Opacity includes the containing layers. No unresolved resource URL is ever visited.
    pub fn visible_items<'a>(&'a self, mut visit: impl FnMut(&'a Item, Point, Rect, f32)) {
        self.paint_order(|op| {
            if let PaintOp::Draw {
                item,
                offset,
                clip,
                opacity,
            } = op
            {
                visit(item, offset, clip, opacity);
            }
        });
    }

    /// Draw only the items on screen, grouping clipped or translucent layers. Resolve each
    /// layer once, including on a frame that did not arrive through a [`Viewer`].
    pub fn paint_order<'a>(&'a self, mut visit: impl FnMut(PaintOp<'a>)) {
        let viewport = Rect::new(0.0, 0.0, self.viewport.x, self.viewport.y);
        self.visible_in(
            ROOT,
            View {
                origin: Point::default(),
                clip: viewport,
                opacity: 1.0,
                depth: 0,
            },
            &mut HashSet::new(),
            &mut visit,
        );
    }

    fn visible_in<'a>(
        &'a self,
        id: LayerId,
        parent: View,
        seen: &mut HashSet<LayerId>,
        visit: &mut impl FnMut(PaintOp<'a>),
    ) {
        if parent.depth > MAX_DEPTH || !seen.insert(id) {
            return;
        }
        let Some(layer) = self.layers.get(&id) else {
            return;
        };
        let base = if id == ROOT || layer.anchor == Anchor::Viewport {
            Point::default()
        } else {
            parent.origin
        };
        let x = base.x + layer.origin.x;
        let y = base.y + layer.origin.y;
        let clip = if layer.clips {
            intersect(parent.clip, Rect::new(x, y, layer.size.x, layer.size.y))
        } else {
            parent.clip
        };
        let opacity = parent.opacity * layer.opacity.clamp(0.0, 1.0);
        if clip.w <= 0.0 || clip.h <= 0.0 || opacity <= 0.0 {
            return;
        }
        let grouped = layer.clips || layer.opacity < 1.0;
        if grouped {
            visit(PaintOp::Push {
                clip,
                opacity: layer.opacity.clamp(0.0, 1.0),
            });
        }
        let origin = Point {
            x: x - layer.scroll.x,
            y: y - layer.scroll.y,
        };
        let here = View {
            origin,
            clip,
            opacity,
            depth: parent.depth.saturating_add(1),
        };
        for item in &layer.items {
            match item {
                Item::Layer(child) => self.visible_in(*child, here, seen, visit),
                Item::Image {
                    blob: BlobRef::Url(_),
                    ..
                } => {}
                Item::Text { color, font, .. } if color.0[3] == 0 || font.size <= 0.0 => {}
                _ => {
                    if let Some(rect) = item.rect() {
                        let shown = intersect(clip, rect.translate(origin.x, origin.y));
                        if shown.w > 0.0 && shown.h > 0.0 {
                            visit(PaintOp::Draw {
                                item,
                                offset: origin,
                                clip,
                                opacity,
                            });
                        }
                    }
                }
            }
        }
        if grouped {
            visit(PaintOp::Pop);
        }
    }
}

#[derive(Clone, Copy)]
struct View {
    origin: Point,
    clip: Rect,
    opacity: f32,
    depth: usize,
}

fn finite(r: Rect) -> bool {
    [r.x, r.y, r.w, r.h].into_iter().all(f32::is_finite)
}

fn valid_item(item: &Item) -> bool {
    item.rect().is_some_and(finite)
        && match item {
            Item::Fill { radius, .. } => radius.is_finite(),
            Item::Border { radius, widths, .. } => {
                radius.is_finite() && widths.iter().all(|w| w.is_finite())
            }
            Item::Text { font, .. } => font.size.is_finite() && font.size >= 0.0,
            Item::Image { blob, .. } => matches!(blob, BlobRef::Hash(_)),
            Item::Vector {
                view_box, shapes, ..
            } => finite(*view_box) && shapes.iter().all(|s| s.stroke_width.is_finite()),
            Item::Layer(_) => false,
        }
}
