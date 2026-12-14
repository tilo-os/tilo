//! Decode exactly what the web view queued for the session. The text, layout and
//! scroll position under test must come from the received frame.

use std::collections::HashMap;
use tilo_ui_webview::paint;
use tilo_ui_webview::paint::stream::wire::{Payload, Receiver};
use tilo_ui_webview::paint::stream::{BlobRef, Item};
use tilo_webview::SharedEngine;

/// What the share's outbox handed over, held as the device showing the window holds it.
#[derive(Default)]
pub(super) struct Handed {
    pub(super) receiver: Receiver,
    /// The first whole frame of a new subscription, before any patches repair it.
    pub(super) first_y: Option<f32>,
    pub(super) payloads: usize,
    pub(super) wholes: usize,
    /// The size of the newest whole frame, encoded.
    pub(super) whole_bytes: usize,
    pub(super) largest: usize,
    /// The images that came, by content hash, with their size.
    pub(super) images: HashMap<[u8; 32], usize>,
    /// The size of a payload the app said is larger than a share hands over, of which only the
    /// start came.
    pub(super) too_large: Option<usize>,
}

impl Handed {
    /// Take what the app would send its session now.
    pub(super) fn take(&mut self) {
        for frame in paint::take_share_frames() {
            if !frame.complete() {
                self.too_large = Some(frame.of);
                continue;
            }
            self.payloads = self.payloads.saturating_add(1);
            self.largest = self.largest.max(frame.payload.len());
            let payload = Payload::decode(&frame.payload).expect("a payload the outbox encoded");
            if let Payload::Key(key) = &payload {
                if self.wholes == 0 {
                    self.first_y = key.root().map(|root| root.scroll.y);
                }
                self.wholes = self.wholes.saturating_add(1);
                self.whole_bytes = frame.payload.len();
            }
            if let Some((hash, bytes)) = self.receiver.apply(payload) {
                self.images.insert(hash, bytes.len());
            }
        }
    }

    pub(super) fn scroll_y(&self) -> Option<f32> {
        self.receiver.frame()?.root().map(|root| root.scroll.y)
    }

    /// The text of the page the receiver holds, line by line.
    pub(super) fn texts(&self) -> Vec<String> {
        self.receiver
            .frame()
            .map(|frame| {
                frame
                    .layers
                    .values()
                    .flat_map(|layer| &layer.items)
                    .filter_map(|item| match item {
                        Item::Text { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The images the held page names and nothing brought.
    pub(super) fn images_missing(&self) -> usize {
        self.receiver.frame().map_or(0, |frame| {
            frame
                .blobs()
                .filter(|blob| match blob {
                    BlobRef::Hash(hash) => !self.images.contains_key(hash),
                    BlobRef::Url(_) => true,
                })
                .count()
        })
    }

    /// The texts of `expected` the held page does not carry.
    pub(super) fn missing(&self, expected: &[String]) -> Vec<String> {
        let texts = self.texts();
        expected
            .iter()
            .filter(|want| !texts.iter().any(|text| text.contains(want.as_str())))
            .cloned()
            .collect()
    }
}

/// How large the page is, whatever the share carried of it: its whole frame as the engine holds
/// it, encoded, and the images that frame names.
pub(super) fn page_size(engine: &SharedEngine) -> serde_json::Value {
    let Some(Payload::Key(frame)) = engine
        .take_paint_stream(true)
        .into_iter()
        .find(|payload| matches!(payload, Payload::Key(_)))
    else {
        return serde_json::Value::Null;
    };
    let whole = paint::stream::encode(&Payload::Key(frame.clone())).map_or(0, |bytes| bytes.len());
    let images: Vec<usize> = frame
        .blobs()
        .filter_map(|blob| match blob {
            BlobRef::Hash(hash) => engine.paint_blob(hash).map(|bytes| bytes.len()),
            BlobRef::Url(_) => None,
        })
        .collect();
    serde_json::json!({
        "whole_bytes": whole,
        "items": frame.layers.values().map(|layer| layer.items.len()).sum::<usize>(),
        "layers": frame.layers.len(),
        "images": images.len(),
        "image_bytes": images.iter().sum::<usize>(),
        "largest_image": images.iter().max().copied().unwrap_or(0),
    })
}

/// Most items of a page the probe prints.
const MAX_ITEMS: usize = 6000;

/// What arrived, item by item, each in the page's viewport: what the suite compares with the
/// engine's own layout.
pub(super) fn items(handed: &Handed) -> Vec<serde_json::Value> {
    let Some(frame) = handed.receiver.frame() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, layer) in &frame.layers {
        let Some((offset, _)) = frame.layer_to_viewport(*id) else {
            continue;
        };
        for item in &layer.items {
            if out.len() >= MAX_ITEMS {
                return out;
            }
            let Some(rect) = item.rect() else {
                continue;
            };
            let rect = rect.translate(offset.x, offset.y);
            let key = item.key();
            let mut said = serde_json::json!({
                "node": key.node,
                "part": key.part,
                "r": [rect.x, rect.y, rect.w, rect.h],
            });
            let more = match item {
                Item::Text {
                    text, font, color, ..
                } => serde_json::json!({
                    "k": "text",
                    "text": text,
                    "family": font.family,
                    "class": paint::font_class(&font.family).name(),
                    "size": font.size,
                    "weight": font.weight,
                    "italic": font.italic,
                    "color": color.0,
                }),
                Item::Fill { color, radius, .. } => {
                    serde_json::json!({"k": "fill", "color": color.0, "radius": radius})
                }
                Item::Border {
                    widths,
                    colors,
                    radius,
                    ..
                } => serde_json::json!({
                    "k": "border",
                    "widths": widths,
                    "color": colors[0].0,
                    "radius": radius,
                }),
                Item::Image { .. } => serde_json::json!({"k": "image"}),
                Item::Vector { shapes, .. } => {
                    serde_json::json!({"k": "vector", "shapes": shapes.len()})
                }
                Item::Layer(_) => continue,
            };
            if let (Some(said), Some(more)) = (said.as_object_mut(), more.as_object()) {
                said.extend(more.clone());
            }
            out.push(said);
        }
    }
    out
}
