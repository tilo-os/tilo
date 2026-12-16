//! The pill that takes a reader back to where they want to be, over a conversation they have scrolled
//! away from.

use vello::kurbo::Rect;

use tilo_ui_base::icons::Icon;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_controls::{widget::Button, widget::ButtonFace, widget::ButtonRole};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jump {
    Unread,
    Present,
}

/// How many ways back a list keeps a width for ([`Jump::slot`] names each one).
pub const JUMPS: usize = 2;

/// Where a pill `width` wide and `height` tall stands in `area`: against the trailing edge, a
/// `gutter` in, half a control's height above the foot. A conversation and the list that draws its
/// rows place the same way back with this, so the pill stands in one place wherever it is drawn.
#[must_use]
pub fn pill_rect(area: Rect, gutter: f64, width: f64, height: f64) -> Rect {
    // The pill floats over the rows it covers, so it keeps the width its words need even where
    // that is wider than the list: it carries a surface of its own rather than cutting what it
    // says to fit. Its trailing edge stays the gutter in from the list's.
    Rect::new(
        area.x1 - gutter - width,
        (area.y1 - gutter / 2.0 - height).max(area.y0),
        (area.x1 - gutter).max(area.x0),
        (area.y1 - gutter / 2.0).max(area.y0),
    )
}

impl Jump {
    /// Both ways back, in the order [`Jump::slot`] keeps their widths.
    pub const ALL: [Self; JUMPS] = [Self::Unread, Self::Present];

    #[must_use]
    pub fn label(self) -> String {
        t(match self {
            Self::Unread => "conversation-jump-unread",
            Self::Present => "conversation-jump-present",
        })
    }

    #[must_use]
    pub const fn icon(self) -> Icon {
        match self {
            Self::Unread => Icon::ArrowUp,
            Self::Present => Icon::ArrowDown,
        }
    }

    /// The width the pill needs to show this way back whole: the face's padding, its icon and the
    /// gap beside it, and the words set as the face sets them.
    #[must_use]
    pub fn width(self, text: &mut TextRenderer, theme: &Theme) -> f64 {
        ButtonFace::new(Rect::ZERO, &self.label())
            .icon(self.icon())
            .intrinsic_width(text, theme)
    }

    /// Where this way back's width stands in what a list keeps for the pill.
    #[must_use]
    pub const fn slot(self) -> usize {
        match self {
            Self::Unread => 0,
            Self::Present => 1,
        }
    }
}

/// The pill as it is drawn: which way back, whether the pointer is on it, and where it sits.
///
/// A conversation places one at the foot of its reading area, against the trailing edge, as wide as
/// its words need: it floats over the rows it covers, so it carries a surface of its own rather
/// than cutting what it says to fit.
#[derive(Clone, Debug, PartialEq)]
pub struct JumpFace {
    jump: Jump,
    label: String,
    rect: Rect,
    hovered: bool,
    focused: bool,
}

impl JumpFace {
    #[must_use]
    pub fn new(jump: Jump, rect: Rect) -> Self {
        Self {
            jump,
            label: jump.label(),
            rect,
            hovered: false,
            focused: false,
        }
    }

    #[must_use]
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    /// The keyboard's focus, or a reader's: the ring a control wears while it is the one to press.
    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn paint(&self, paint: &mut PaintCtx<'_>) {
        // The pill floats over the conversation's words, so it stands on a surface of its own: the
        // shadow that lifts it off them and the ground its own words are read against.
        let panel = tilo_ui_base::chrome::paint_panel(
            paint.scene,
            paint.transform,
            self.rect,
            paint.theme,
            1.0,
        );
        let face = ButtonFace::new(self.rect, &self.label)
            .icon(self.jump.icon())
            .role(ButtonRole::Plain)
            .hovered(self.hovered)
            .focused(self.focused);
        Button::paint(
            paint.scene,
            paint.transform,
            paint.text,
            &panel.theme,
            &face,
        );
    }
}

/// One of the conversation's labels in the shell's language (the `conversation-` keys of the
/// toolkit's catalogue).
fn t(key: &str) -> String {
    tilo_ui_base::i18n::widget_format(key, &[])
}
