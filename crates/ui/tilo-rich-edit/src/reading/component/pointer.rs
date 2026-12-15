//! Text and paper have the same tap targets. A drag, a held finger or a
//! secondary click selects a passage instead of activating the page underneath.
use super::{Band, MouseButton, Reading, ReadingMode, Value};
use vello::kurbo::Point;

#[derive(Clone, Copy)]
pub(super) struct Press {
    button: MouseButton,
    start: Point,
    word: Option<Band>,
}

impl Reading {
    pub(super) fn cancel_press(&mut self) {
        self.pressed = None;
        self.dirty |= !self.drawn.is_empty();
        self.drawn.clear();
    }

    pub(super) fn begin_press(&mut self, button: MouseButton) -> bool {
        let start = self.cursor;
        if !self.rect.contains(start) {
            return false;
        }
        let word = if self.selected.is_none() {
            None
        } else {
            self.word_at(start)
        };
        if button == MouseButton::Right && word.is_none() {
            return false;
        }
        self.cancel_gesture();
        self.cancel_press();
        self.pressed = Some(Press {
            button,
            start,
            word,
        });
        if button == MouseButton::Right {
            self.drawn.extend(word);
            self.dirty = true;
        }
        true
    }

    pub(super) fn move_press(&mut self, at: Point) {
        self.cursor = at;
        let Some(press) = self.pressed else { return };
        if self.drawn.is_empty()
            && press.start.distance(at) < tilo_ui_base::gesture::MULTI_CLICK_DIST
        {
            return;
        }
        let Some(anchor) = press.word else {
            // Moving away from blank paper cancels its tap.
            self.cancel_press();
            return;
        };
        // A space between words keeps the last endpoint in either direction.
        let passage = match self.word_at(at) {
            Some(to) => self.passage(anchor, to),
            None if self.drawn.is_empty() => vec![anchor],
            None => return,
        };
        if self.drawn != passage {
            self.drawn = passage;
            self.dirty = true;
        }
    }

    pub(super) fn release_press(&mut self, button: MouseButton) -> bool {
        let Some(press) = self.pressed.filter(|p| p.button == button) else {
            return false;
        };
        self.pressed = None;
        if !self.rect.contains(self.cursor) {
            self.cancel_press();
            return true;
        }
        if !self.drawn.is_empty() {
            let ranges = self
                .drawn
                .drain(..)
                .flat_map(|band| {
                    [band.block, band.start, band.end]
                        .map(|n| Value::Int(i64::try_from(n).unwrap_or(0)))
                })
                .collect();
            self.dirty = true;
            self.selected.fire(Some(Value::List(ranges)));
            return true;
        }
        let x = press.start.x - self.rect.center().x;
        if x.abs() < self.rect.width() / 6.0 {
            if self.immersive && self.paper.is_some() {
                self.toggle_controls.set(!self.toggle_controls.get());
                self.dirty = true;
            }
        } else if self.mode != ReadingMode::Continuous {
            self.advance(x);
        }
        true
    }
}
