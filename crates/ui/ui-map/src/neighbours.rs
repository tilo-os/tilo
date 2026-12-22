//! When the opening pair cannot be read together, use the free space
//! under the visible card to offer the other one at reading size.
use super::{
    Map, MapPinProps, MeasureConstraint, Rect, Size, WidgetLayoutError, f32_of, opening_camera,
};
use std::{cell::Cell, collections::HashMap, rc::Rc};
use tilo_ui_base::{
    icons::Icon,
    widget::{Element, ManualContext},
};
use tilo_ui_controls::widget::Button;

/// Leave a row for the trip back, even when the taller card just fits.
/// The regular camera inset still applies on both sides of the card.
pub(super) fn visit_camera(
    place: super::PinPlace,
    available: Size<f32>,
) -> Option<super::MapCamera> {
    let mut room = available;
    room.height -= 72.;
    opening_camera(place, room).or_else(|| opening_camera(place, available))
}

pub(super) struct Neighbours {
    labels: [String; 2],
    left: usize,
    visible: Cell<Option<(usize, Rect)>>,
    request: Cell<Option<usize>>,
}

fn pair(pins: &[MapPinProps]) -> Option<([&str; 2], usize)> {
    let [a, b] = pins else { return None };
    if pins
        .iter()
        .any(|p| !p.grows || p.leaving || p.height.is_none())
    {
        return None;
    }
    // Stacked and overlapping cards have no horizontal jump to make room for.
    let (left, right) = if a.x <= b.x { (a, b) } else { (b, a) };
    if left.x?.saturating_add(left.width?) > right.x? {
        return None;
    }
    let labels = [a.name.as_deref()?.trim(), b.name.as_deref()?.trim()];
    if labels.contains(&"") || labels[0] == labels[1] {
        return None;
    }
    Some((labels, usize::from(a.x > b.x)))
}

impl Neighbours {
    pub(super) fn new(pins: &[MapPinProps]) -> Option<Rc<Self>> {
        let (labels, left) = pair(pins)?;
        Some(Rc::new(Self {
            labels: labels.map(str::to_owned),
            left,
            visible: Cell::default(),
            request: Cell::default(),
        }))
    }

    pub(super) fn matches(current: Option<&Self>, pins: &[MapPinProps]) -> bool {
        current.map(|p| ([p.labels[0].as_str(), p.labels[1].as_str()], p.left)) == pair(pins)
    }

    pub(super) fn buttons(self: &Rc<Self>) -> [Element; 2] {
        [0, 1].map(|i| {
            let (id, icon) = if i == self.left {
                ("canvas-left", Icon::ChevronLeft)
            } else {
                ("canvas-right", Icon::ChevronRight)
            };
            let pair = Rc::clone(self);
            Button::new(id, &self.labels[i])
                .with_icon(icon)
                .on_click(move || {
                    if pair.visible.get().is_some_and(|(target, _)| target == i) {
                        pair.request.set(Some(i));
                    }
                })
                .into_widget()
        })
    }

    pub(super) fn shown(&self) -> Option<(usize, Rect)> {
        self.visible.get()
    }

    pub(super) fn contains(&self, local: vello::kurbo::Point) -> bool {
        self.visible.get().is_some_and(|(_, r)| r.contains(local))
    }

    pub(super) fn place(
        &self,
        cx: &mut ManualContext<'_>,
        keys: &[String],
        laid: &HashMap<String, Rect>,
    ) -> Result<(), WidgetLayoutError> {
        self.visible.set(None);
        let mut buttons = [Rect::ZERO; 2];
        let room = cx.available();
        let width = f64::from(room.width);
        if let [a, b] = keys
            && let (Some(&a), Some(&b)) = (laid.get(a), laid.get(b))
        {
            let cards = [a, b];
            for (i, rect) in buttons.iter_mut().enumerate() {
                let here = cards[1 - i];
                let other = cards[i];
                // A sliver of the second card isn't a usable view. Offer
                // the same trip as when it is entirely beyond the edge,
                // but only for a side-by-side pair with a clear gutter.
                let left = i == self.left;
                let clipped = if left {
                    other.x0 < 0. && other.x1 <= here.x0
                } else {
                    other.x1 > width && other.x0 >= here.x1
                };
                if !clipped
                    || width < 160.
                    || here.x0 < 0.
                    || here.x1 > width
                    || here.y1 < 44.
                    || here.y1 + 68. > f64::from(room.height)
                {
                    continue;
                }
                // Keep the lower leading corner clear for the launcher.
                let start = if here.y1 + 144. > f64::from(room.height) {
                    88.
                } else {
                    12.
                };
                let max = (width * 0.72).min(352.).min(width - start - 12.);
                if max < 88. {
                    continue;
                }
                let size = cx
                    .measure_child(
                        keys.len() + i,
                        Size {
                            width: MeasureConstraint::AtMost(f32_of(max)),
                            height: MeasureConstraint::Exact(44.),
                        },
                    )?
                    .size;
                let w = f64::from(size.width).clamp(88., max);
                let x = if left { here.x0 } else { here.x1 - w };
                let x = x.clamp(start, (width - w - 12.).max(start));
                *rect = Rect::from_origin_size((x, here.y1 + 12.), (w, 44.));
                self.visible.set(Some((i, *rect)));
            }
        }
        for (i, rect) in buttons.into_iter().enumerate() {
            cx.place(keys.len() + i, rect)?;
        }
        Ok(())
    }
}

impl Map {
    pub(super) fn enable_neighbour(&mut self) {
        let Some(pair) = &self.neighbours else { return };
        let active = pair.shown().map(|(i, _)| i);
        let count = self.pins.len();
        let Some(region) = self.region_mut() else {
            return;
        };
        for i in 0..2 {
            if let Some(button) = region
                .child_mut(count + i)
                .and_then(|child| child.as_any_mut())
                .and_then(|child| child.downcast_mut::<Button>())
            {
                button.set_enabled(active == Some(i));
            }
        }
    }

    pub(super) fn visit_neighbour(&mut self) {
        if let Some(i) = self
            .neighbours
            .as_ref()
            .and_then(|pair| pair.request.take())
            && let Some((_, place, _)) = self.pins.get(i)
            && let Some(camera) = visit_camera(
                *place,
                Size {
                    width: f32_of(self.rect.width()),
                    height: f32_of(self.rect.height()),
                },
            )
        {
            self.navigate(camera);
        }
    }
}
