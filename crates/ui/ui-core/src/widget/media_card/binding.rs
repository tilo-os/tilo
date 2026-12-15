//! Printed jackets for portrait cards without publisher artwork.
//! The art follows the title across devices and the palette follows the theme.

use super::{MediaArt, MediaMetrics, PaintCtx, TextRenderer, TextStyle};
use tilo_ui_base::num::{f32_of_f64, f64_of_usize};
use tilo_ui_base::tokens::colors::{PresenceHue, mix8};
use vello::kurbo::{BezPath, Circle, Point, Rect, RoundedRect};
use vello::peniko::{BlendMode, Brush, Color, Fill, Gradient};

/// Fit the type before abbreviating a long title. Keep short titles large.
fn typeset(
    text: &mut TextRenderer,
    title: &str,
    w: f64,
    height: f64,
) -> (TextStyle, Vec<String>, f64) {
    let width = f32_of_f64(w * 0.80);
    let heading = |scale| {
        TextStyle::new(f32_of_f64(w * scale))
            .with_family(tilo_ui_base::text_render::FontChoice::Serif)
            .with_line_height(1.18)
            .strong()
    };
    for scale in [0.125, 0.103, 0.085] {
        let style = heading(scale);
        let leading = MediaMetrics::line(text, &style);
        let lines = text.wrap_lines(title, &style, width);
        if leading * f64_of_usize(lines.len()) <= height
            && lines
                .iter()
                .all(|line| text.measure_style(line, None, &style).0 <= width)
        {
            return (style, lines, leading);
        }
    }
    let style = heading(0.071);
    let leading = MediaMetrics::line(text, &style);
    let count = (1..=6)
        .rev()
        .find(|&n| f64_of_usize(n) * leading <= height)
        .unwrap_or(1);
    let lines = text.clamp_to_lines(title, &style, width, count);
    (style, lines, leading)
}

/// Keep the entire cover visible, aligned with the foot of the shelf.
pub(super) fn fit(slot: Rect, art: MediaArt<'_>) -> Rect {
    let MediaArt::Image(image) = art else {
        return slot;
    };
    let scale = (slot.width() / f64::from(image.width.max(1)))
        .min(slot.height() / f64::from(image.height.max(1)));
    let width = f64::from(image.width) * scale;
    let height = f64::from(image.height) * scale;
    Rect::from_origin_size(
        (slot.center().x - width * 0.5, slot.y1 - height),
        (width, height),
    )
}

pub(super) fn paint(
    ctx: &mut PaintCtx<'_>,
    art: Rect,
    radius: f64,
    title: &str,
    author: Option<&str>,
    menu: f64,
) {
    let colors = &ctx.theme.tokens.colors;
    let hue = PresenceHue::of_identity(title);
    let dye = colors.presence.hue(hue);
    let cloth = mix8(colors.surfaces.raised, dye, 0.39);
    let ink = colors.ink_on(cloth, ctx.theme.text_primary, 7.0);
    let w = art.width();
    let h = art.height();
    let x = art.x0 + w * 0.535;
    let jacket = RoundedRect::from_rect(art, radius);
    ctx.scene.push_layer(
        Fill::NonZero,
        BlendMode::default(),
        1.0,
        ctx.transform,
        &jacket,
    );
    ctx.scene
        .fill(Fill::NonZero, ctx.transform, cloth, None, &art);
    let accent = colors.presence.hue(PresenceHue::from_slot(hue.slot() + 5));
    landscape(ctx, art, title, cloth, dye, accent, ink);
    // A shadow in the hinge and a narrow highlight along the curved spine.
    let edge = mix8(cloth, ink, 0.45);
    let wash = Gradient::new_linear(art.origin(), Point::new(art.x0 + w * 0.09, art.y0))
        .with_stops([
            (0.0_f32, mix8(cloth, ink, 0.20)),
            (0.34, cloth),
            (0.57, mix8(cloth, dye, 0.5)),
            (0.75, edge),
            (1.0, cloth),
        ]);
    ctx.scene.fill(
        Fill::NonZero,
        ctx.transform,
        &Brush::Gradient(wash),
        None,
        &Rect::new(art.x0, art.y0, art.x0 + w * 0.09, art.y1),
    );
    // A thumbnail has room for a monogram. The row carries the title and byline.
    let Some(author) = author else {
        let initials = tilo_ui_base::widget::initials_for_name(title);
        let style = TextStyle::new(f32_of_f64(w * 0.30))
            .with_family(tilo_ui_base::text_render::FontChoice::Serif)
            .strong();
        let (width, height) = ctx.text.measure_style(&initials, None, &style);
        ctx.text(
            &initials,
            &style,
            ink,
            Point::new(
                x - f64::from(width) * 0.5,
                art.y0 + h * 0.35 - f64::from(height) * 0.5,
            ),
            None,
        );
        ctx.scene.pop_layer();
        return;
    };
    let top = (h * 0.10).max(menu);
    let bottom = h * 0.53;
    let (heading, lines, leading) = typeset(ctx.text, title, w, bottom - top);
    let mut y = art.y0 + (top + bottom - leading * f64_of_usize(lines.len())) * 0.5;
    for line in lines {
        let (length, _) = ctx.text.measure_style(&line, None, &heading);
        ctx.text(
            &line,
            &heading,
            ink,
            Point::new(x - f64::from(length) * 0.5, y),
            None,
        );
        y += leading;
    }
    let byline = TextStyle::new(f32_of_f64(w * 0.068)).with_letter_spacing(f32_of_f64(w * 0.002));
    let author = ctx
        .text
        .elide_to_width_style(author, f32_of_f64(w * 0.79), &byline);
    let (length, _) = ctx.text.measure_style(&author, None, &byline);
    ctx.text(
        &author,
        &byline,
        ink,
        Point::new(x - f64::from(length) * 0.5, art.y0 + h * 0.55),
        None,
    );
    ctx.scene.pop_layer();
}

/// A small print in three planes. Vary the composition separately from the dye
/// so two books of the same colour remain distinguishable on a shelf.
fn landscape(
    ctx: &mut PaintCtx<'_>,
    art: Rect,
    title: &str,
    cloth: Color,
    dye: Color,
    accent: Color,
    ink: Color,
) {
    let seed = title
        .bytes()
        .fold(0_u32, |v, b| v.rotate_left(5) ^ u32::from(b));
    let mirror = seed & 4 != 0;
    let point = |x: f64, y: f64| {
        Point::new(
            art.x0 + art.width() * if mirror { 1.0 - x } else { x },
            art.y0 + art.height() * y,
        )
    };
    let sun_x = 0.50 + f64::from((seed >> 3) % 25) * 0.01;
    let sun = Circle::new(point(sun_x, 0.735), art.width() * 0.15);
    ctx.scene.fill(
        Fill::NonZero,
        ctx.transform,
        mix8(cloth, accent, 0.74),
        None,
        &sun,
    );
    if seed & 256 != 0 {
        let moon = Circle::new(point(sun_x - 0.052, 0.71), art.width() * 0.133);
        ctx.scene
            .fill(Fill::NonZero, ctx.transform, cloth, None, &moon);
        for (x, y) in [(0.23, 0.665), (0.37, 0.69), (0.79, 0.65), (0.85, 0.70)] {
            ctx.scene.fill(
                Fill::NonZero,
                ctx.transform,
                ink,
                None,
                &Circle::new(point(x, y), art.width() * 0.006),
            );
        }
    }
    for (layer, color) in [
        mix8(cloth, dye, 0.60),
        mix8(dye, ink, 0.21),
        mix8(dye, ink, 0.61),
    ]
    .into_iter()
    .enumerate()
    {
        let mut path = BezPath::new();
        path.move_to(point(0.0, 1.0));
        let offset = f64_of_usize(layer) * 0.08;
        let y = 0.75 + offset;
        match seed % 4 {
            0 => {
                path.line_to(point(0.0, y));
                path.line_to(point(0.28 + offset * 0.5, y - 0.108));
                path.line_to(point(0.65 - offset * 0.45, y + 0.026));
                path.line_to(point(0.87, y - 0.06));
                path.line_to(point(1.0, y));
            }
            1 => {
                path.line_to(point(0.0, y + 0.06));
                path.curve_to(
                    point(0.32, y - 0.26 + offset),
                    point(0.6, y + 0.20),
                    point(1.0, y - 0.02),
                );
            }
            2 => {
                path.line_to(point(0.0, y));
                for i in 0..10 {
                    let x = f64::from(i) * 0.1;
                    let top = y - 0.012 * f64::from((i * 7 + seed % 9) % 9);
                    path.line_to(point(x, top));
                    path.line_to(point(x + 0.10, top));
                }
            }
            _ => {
                path.line_to(point(0.0, y));
                for i in 0..5 {
                    let x = f64::from(i) * 0.2;
                    path.quad_to(point(x + 0.10, y + 0.065), point(x + 0.20, y));
                }
            }
        }
        path.line_to(point(1.0, 1.0));
        path.close_path();
        ctx.scene
            .fill(Fill::NonZero, ctx.transform, color, None, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jacket_type_keeps_the_byline_clear_and_fits_the_whole_title_when_possible() {
        let mut text = tilo_ui_base::font_catalog::fixture_renderer();
        let title = "A Natural History of the North Atlantic Coast and Its Many Islands";
        let (_, lines, _) = typeset(&mut text, title, 147.0, 70.0);
        assert_eq!(lines.join(" "), title);
        for title in [
            title,
            "DieDonaudampfschifffahrtsgesellschaft",
            "風の中の島々",
        ] {
            let (style, lines, leading) = typeset(&mut text, title, 112.0, 45.0);
            assert!(!lines.is_empty());
            assert!(leading * f64_of_usize(lines.len()) <= 45.0);
            for line in lines {
                assert!(text.measure_style(&line, None, &style).0 <= 90.0, "{line}");
            }
        }
    }
}
