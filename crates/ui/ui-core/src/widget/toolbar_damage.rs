//! What a toolbar repaints: the commands, separators and More button whose
//! face changed (a label, a toggle, a hover, the focus ring), not the row.
//! Hosted controls say what of them changed themselves.

use std::hash::{Hash, Hasher};

use vello::kurbo::{Affine, Rect, Vec2};
use vello::peniko::Color;

use super::{Target, Toolbar, ToolbarItem};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{scroll_copy::Piece, scroll_copy::Showing, scroll_copy::Since};

pub(super) type BarShown = Showing<BarLook>;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct BarLook {
    rect: Rect,
    colors: [Color; 4],
}

fn bits(rect: Rect) -> [u64; 4] {
    [rect.x0, rect.y0, rect.x1, rect.y1].map(f64::to_bits)
}

impl Toolbar {
    /// Each command, separator and the More button, by where it stands and what its face shows.
    fn pieces(&self) -> Vec<Piece> {
        let face = |target: Target, hasher: &mut rustc_hash::FxHasher| {
            (
                self.pointer.hovered() == Some(target),
                self.hover_level(target).to_bits(),
                self.pointer.pressed() == Some(target),
                self.focused && self.focus == Some(target) && !self.menu.is_open(),
            )
                .hash(hasher);
        };
        let mut pieces = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            let Some(rect) = self
                .item_rects
                .get(index)
                .copied()
                .filter(|rect| !rect.is_zero_area())
            else {
                continue;
            };
            let mut hasher = rustc_hash::FxHasher::default();
            bits(rect).hash(&mut hasher);
            match item {
                ToolbarItem::Button(command) => {
                    (
                        &command.label,
                        command.icon,
                        command
                            .swatch
                            .map(|color| color.components.map(f32::to_bits)),
                        command.glyph.map(|paint| paint as usize),
                        command.active,
                        command.is_enabled(),
                        command.dot,
                        &command.accessible_name,
                        &command.shortcut,
                        command.labelled,
                        self.item_menu.as_ref().is_some_and(|(i, _)| *i == index),
                    )
                        .hash(&mut hasher);
                    face(Target::Item(index), &mut hasher);
                }
                ToolbarItem::Separator => self.separator_shown(index).hash(&mut hasher),
                ToolbarItem::Spacer | ToolbarItem::Element(_) => continue,
            }
            pieces.push(Piece {
                key: u64::try_from(index).unwrap_or(u64::MAX - 1),
                rect,
                paint: hasher.finish(),
            });
        }
        if self.has_overflow() {
            let mut hasher = rustc_hash::FxHasher::default();
            bits(self.overflow_rect).hash(&mut hasher);
            self.overflow_expanded().hash(&mut hasher);
            face(Target::Overflow, &mut hasher);
            pieces.push(Piece {
                key: u64::MAX,
                rect: self.overflow_rect,
                paint: hasher.finish(),
            });
        }
        pieces
    }

    /// Whether the bar paints other than the frame on screen: a hover, a press or the focus moved,
    /// a command's face changed, or the commands stand elsewhere (folded into More, or out of it).
    pub(super) fn shows_anew(&self) -> bool {
        self.shown
            .presented()
            .is_none_or(|shown| shown.look.rect != self.rect || shown.pieces != self.pieces())
    }

    pub(super) fn note_shown(&self, transform: Affine, theme: &Theme) {
        let pieces = self.pieces();
        let colors = &theme.tokens.colors;
        self.shown.note(Showing {
            scroll: Vec2::ZERO,
            clip: self.rect,
            transform: tilo_ui_base::scroll_copy::on_screen(transform),
            look: BarLook {
                rect: self.rect,
                colors: [
                    colors.surfaces.content,
                    colors.text_primary,
                    theme.text_dim,
                    colors.intent.accent_ink,
                ],
            },
            overlays: Vec::new(),
            pieces,
            fixed: Vec::new(),
        });
    }

    pub(super) fn collect_shown_damage(&self, regions: &mut Vec<Rect>) {
        if self.shown.damage(self, regions) == Since::Repaint {
            regions.push(self.rect);
        }
        for item in &self.items {
            if let ToolbarItem::Element(element) = item {
                element.collect_damage(regions);
            }
        }
    }
}
