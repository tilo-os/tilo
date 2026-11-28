//! A label that opens a menu of choices, on the plain button face: a window bar's location with
//! choices and a segmented control folded to its chosen segment both draw it.

use vello::Scene;
use vello::kurbo::{Affine, Rect};

use super::location_label::LocationLabel;
use tilo_ui_base::icons::Icon;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;

/// The side of the icon a location or a picker leads or trails with.
pub const LOCATION_ICON_PX: f64 = tilo_ui_base::tokens::Metrics::BASE.icon_control as f64;

#[derive(Clone, Copy, Debug, Default)]
pub struct LocationLift {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
}

pub fn picker_width(label_w: f64, theme: &Theme) -> f64 {
    let pad = f64::from(theme.tokens.spacing.s2);
    let gap = f64::from(theme.tokens.spacing.s1);
    pad * 2.0 + label_w.ceil() + gap + LOCATION_ICON_PX
}

#[derive(Clone, Debug)]
pub struct PickerText<'a> {
    shown: &'a str,
    ink: vello::peniko::Color,
    word: Option<String>,
}

impl<'a> PickerText<'a> {
    pub fn new(shown: &'a str, ink: vello::peniko::Color) -> Self {
        Self {
            shown,
            ink,
            word: None,
        }
    }

    #[must_use]
    pub fn trailing(mut self, word: Option<String>) -> Self {
        self.word = word;
        self
    }
}

/// A label that opens a menu of choices (a location with choices, the
/// folded views): the label (elided at the end) and a trailing chevron, on
/// the plain button face the bar's buttons lift with, as wide as they need
/// and never wider than `rect`. Returns the face's rect, which the menu
/// hangs from.
pub fn paint_picker(
    scene: &mut Scene,
    transform: Affine,
    (tr, theme): (&mut TextRenderer, &Theme),
    text: PickerText<'_>,
    rect: Rect,
    lift: LocationLift,
    words: Option<&mut Vec<crate::window_toolbar::BarLabel>>,
) -> Rect {
    let pad = f64::from(theme.tokens.spacing.s2);
    let gap = f64::from(theme.tokens.spacing.s1);
    let spare = (rect.width() - pad * 2.0 - gap - LOCATION_ICON_PX).max(0.0);
    let label = LocationLabel::measure(tr, theme, text.shown, text.word, spare);
    let label_w = label.width.min(spare);
    let face_rect = Rect::new(
        rect.x0,
        rect.y0,
        (rect.x0 + pad * 2.0 + label_w + gap + LOCATION_ICON_PX).min(rect.x1),
        rect.y1,
    );
    let face = tilo_ui_controls::widget::ButtonFace::new(face_rect, "")
        .role(tilo_ui_controls::widget::ButtonRole::Plain)
        .control_size(tilo_ui_controls::widget::ControlSize::Small)
        .hovered(lift.hovered)
        .pressed(lift.pressed)
        .focused(lift.focused);
    tilo_ui_controls::widget::Button::paint(scene, transform, tr, theme, &face);
    let y = rect.center().y - label.height / 2.0;
    label.paint(
        scene,
        transform,
        (tr, theme),
        (face_rect.x0 + pad, y),
        text.ink,
    );
    if let Some(words) = words {
        words.push(label.bar_label("BarPicker", face_rect.x0 + pad, y));
    }
    let chevron_x = face_rect.x0 + pad + label_w + gap;
    tilo_ui_base::icons::draw_icon(
        scene,
        transform,
        Rect::new(
            chevron_x,
            rect.center().y - LOCATION_ICON_PX / 2.0,
            chevron_x + LOCATION_ICON_PX,
            rect.center().y + LOCATION_ICON_PX / 2.0,
        ),
        Icon::ChevronDown,
        theme.tokens.colors.text_dim,
        tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
    );
    face_rect
}
