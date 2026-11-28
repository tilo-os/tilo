//! An emoji drawn as a glyph: a Unicode emoji sized to its box, or a workspace emoji's picture.

use vello::kurbo::{Point, Rect};
use vello::peniko::Color;

use tilo_ui_base::num::f32_of_f64;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::TextStyle;

/// The decoded picture of a workspace emoji, when `emoji` names one the
/// window's workspace has and it is decoded.
pub fn custom_picture(emoji: &str) -> Option<vello::peniko::ImageData> {
    let name = tilo_actions::custom_emoji_name(emoji)?;
    tilo_ui_base::workspace_emoji::emoji().image(name)
}

/// Draw `emoji` in `rect`: a workspace emoji's picture, its `:name:` in
/// `style` and `ink` while it has none, or the Unicode emoji centred and
/// sized to the rect.
pub fn paint_emoji(ctx: &mut PaintCtx<'_>, rect: Rect, emoji: &str, style: &TextStyle, ink: Color) {
    if tilo_actions::custom_emoji_name(emoji).is_some() {
        if let Some(picture) = custom_picture(emoji) {
            let side = rect.width().min(rect.height());
            tilo_ui_base::image_store::paint_image_contain(
                ctx.scene,
                ctx.transform,
                Rect::from_center_size(rect.center(), (side, side)),
                &picture,
                0.0,
            );
        } else {
            let (w, h) = ctx.text.measure_style(emoji, None, style);
            ctx.text(
                emoji,
                style,
                ink,
                Point::new(
                    rect.center().x - f64::from(w) / 2.0,
                    rect.center().y - f64::from(h) / 2.0,
                ),
                None,
            );
        }
        return;
    }
    let size = f32_of_f64((rect.height().min(rect.width()) * 0.82).max(8.0));
    let mut glyph = style.clone();
    glyph.size = size;
    glyph.line_height = size;
    glyph.scaling = tilo_ui_base::text_render::TextScaling::Resolved;
    let (w, h) = ctx.text.measure_style(emoji, None, &glyph);
    ctx.text(
        emoji,
        &glyph,
        ctx.theme.tokens.colors.text_primary,
        Point::new(
            rect.center().x - f64::from(w) / 2.0,
            rect.center().y - f64::from(h) / 2.0,
        ),
        None,
    );
}
