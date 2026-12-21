//! Printed jackets for portrait cards without publisher artwork.
//! The art follows the title across devices and the palette follows the theme.

use super::{MediaArt, MediaMetrics, PaintCtx, TextRenderer, TextStyle};
use tilo_ui_base::num::{f32_of_f64, f64_of_usize};
use tilo_ui_base::tokens::colors::{PresenceHue, mix8};
use vello::kurbo::{Affine, BezPath, Circle, Ellipse, Point, Rect, RoundedRect, Shape, Stroke};
use vello::peniko::{BlendMode, Brush, Color, Fill, Gradient};

/// Let the first letters influence the design as much as the last ones.
fn design(title: &str) -> u32 {
    let seed = title
        .bytes()
        .fold(0_u32, |v, b| v.rotate_left(5) ^ u32::from(b));
    seed ^ (seed >> 16)
}

/// Fit the type before abbreviating a long title. Keep short titles large.
fn typeset(
    text: &mut TextRenderer,
    title: &str,
    w: f64,
    height: f64,
) -> (TextStyle, Vec<String>, f64) {
    let width = f32_of_f64(w * 0.80);
    // Jacket type scales with the physical cover. The card's caption below
    // remains live UI text at the reader's preferred scale.
    let classic = design(title) & 1024 == 0;
    let heading = |scale| {
        let style = TextStyle::content(f32_of_f64(w * scale)).with_line_height(1.15);
        if classic {
            style.with_family(tilo_ui_base::text_render::FontChoice::Serif)
        } else {
            style.strong()
        }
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
    let print = Jacket::new(ctx.theme, title);
    let Jacket { cloth, ink, .. } = print;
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
    print.illustrate(ctx, art);
    // A translucent hinge carries the illustration all the way around the
    // spine. The highlight stays on the raised edge in either theme.
    let shade = ctx.theme.tokens.elevation.contact.color;
    let wash = Gradient::new_linear(art.origin(), Point::new(art.x0 + w * 0.09, art.y0))
        .with_stops([
            (0.0_f32, shade.with_alpha(0.20)),
            (0.23, colors.light.with_alpha(0.18)),
            (0.47, shade.with_alpha(0.03)),
            (0.65, shade.with_alpha(0.24)),
            (0.78, colors.light.with_alpha(0.13)),
            (1.0, colors.light.with_alpha(0.0)),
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
        let style = TextStyle::content(f32_of_f64(w * 0.30))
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
    let byline =
        TextStyle::content(f32_of_f64(w * 0.068)).with_letter_spacing(f32_of_f64(w * 0.002));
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

struct Jacket {
    seed: u32,
    cloth: Color,
    dye: Color,
    ink: Color,
    accent: Color,
}

impl Jacket {
    fn new(theme: &super::Theme, title: &str) -> Self {
        let colors = &theme.tokens.colors;
        let hue = PresenceHue::of_identity(title);
        let dye = colors.presence.hue(hue);
        let seed = design(title);
        let saturation = 0.23 + f32_of_f64(f64::from((seed >> 12) % 4) * 0.10);
        let cloth = mix8(colors.surfaces.raised, dye, saturation);
        let ink = colors.ink_on(cloth, theme.text_primary, 7.0);
        let shift = if seed & (1 << 17) == 0 { 3 } else { 5 };
        let accent = colors
            .presence
            .hue(PresenceHue::from_slot(hue.slot() + shift));

        Self {
            seed,
            cloth,
            dye,
            ink,
            accent,
        }
    }

    fn illustrate(&self, ctx: &mut impl Print, art: Rect) {
        let Self {
            seed,
            cloth,
            dye,
            ink,
            accent,
        } = *self;
        match seed % 7 {
            4 if seed & (1 << 17) == 0 => botanical(ctx, art, accent, dye, ink),
            4 => botanical(ctx, art, dye, accent, ink),
            5 if seed & 1024 != 0 => sunrise(ctx, art, cloth, dye, accent),
            5 => orbits(ctx, art, dye, accent, ink),
            6 => arcade(ctx, art, cloth, dye, accent),
            _ => landscape(ctx, art, seed, cloth, dye, accent, ink),
        }
    }
}

/// Keep the jacket illustration identical on the shelf, in lists and in a browser.
/// The native painter draws the original curves directly without allocating SVG.
trait Print {
    fn transform(&self) -> Affine;
    fn solid(&mut self, transform: Affine, color: Color, shape: &impl Shape);
    fn outline(&mut self, width: f64, transform: Affine, color: Color, shape: &impl Shape);
}
impl Print for PaintCtx<'_> {
    fn transform(&self) -> Affine {
        self.transform
    }
    fn solid(&mut self, transform: Affine, color: Color, shape: &impl Shape) {
        self.scene
            .fill(Fill::NonZero, transform, color, None, shape);
    }
    fn outline(&mut self, width: f64, transform: Affine, color: Color, shape: &impl Shape) {
        self.scene
            .stroke(&Stroke::new(width), transform, color, None, shape);
    }
}

mod web;
pub(crate) use web::write_jacket;

/// Draw the lower illustration in units of cover width, centred on the
/// fore-edge side of the hinge. The jacket itself clips the bleed.

fn print_transform(ctx: &impl Print, art: Rect) -> Affine {
    ctx.transform()
        * Affine::translate((art.x0 + art.width() * 0.535, art.y1))
        * Affine::scale(art.width())
}

fn botanical(ctx: &mut impl Print, art: Rect, dye: Color, accent: Color, ink: Color) {
    let transform = print_transform(ctx, art);
    let stem = mix8(dye, ink, 0.45);
    for (x, y, size) in [
        (-0.31, -0.24, 0.10),
        (0.29, -0.19, 0.13),
        (-0.03, -0.37, 0.16),
    ] {
        let mut branch = BezPath::new();
        branch.move_to((x, y));
        branch.quad_to((x * 0.6, y * 0.5), (x * 0.7, 0.04));
        ctx.outline(0.009, transform, stem, &branch);
        for side in [-1.0, 1.0] {
            let leaf = Ellipse::new(
                (x * 0.75 + side * 0.055, y * 0.34),
                (0.085, 0.035),
                -side * 0.8,
            );
            ctx.solid(transform, stem, &leaf);
        }
        let bloom = transform * Affine::translate((x, y)) * Affine::scale(size);
        for i in 0..8 {
            let petal = Ellipse::new((0.0, -0.51), (0.23, 0.5), 0.0);
            let rotate = Affine::rotate(f64::from(i) * std::f64::consts::FRAC_PI_4);
            ctx.solid(bloom * rotate, dye, &petal);
        }
        ctx.solid(bloom, accent, &Circle::new(Point::ORIGIN, 0.34));
    }
}

fn sunrise(ctx: &mut impl Print, art: Rect, cloth: Color, dye: Color, accent: Color) {
    let transform = print_transform(ctx, art) * Affine::translate((0.08, 0.02));
    let ray = mix8(cloth, dye, 0.64);
    let mut fan = BezPath::new();
    for i in 0..15 {
        let start = std::f64::consts::PI * f64::from(i) / 15.0;
        let end = start + std::f64::consts::PI / 30.0;
        fan.move_to(Point::ORIGIN);
        fan.line_to((start.cos() * 0.54, -start.sin() * 0.54));
        fan.line_to((end.cos() * 0.54, -end.sin() * 0.54));
        fan.close_path();
    }
    ctx.solid(transform, ray, &fan);
    ctx.solid(transform, accent, &Circle::new(Point::ORIGIN, 0.24));
}

fn orbits(ctx: &mut impl Print, art: Rect, dye: Color, accent: Color, ink: Color) {
    let transform = print_transform(ctx, art) * Affine::translate((-0.15, 0.07));
    let line = mix8(dye, ink, 0.37);
    for (r, angle) in [
        (0.23, -2.0_f64),
        (0.34, -0.65),
        (0.46, -2.25),
        (0.57, -1.15),
    ] {
        ctx.outline(0.006, transform, line, &Circle::new(Point::ORIGIN, r));
        let planet = Circle::new((r * angle.cos(), r * angle.sin()), r * 0.115);
        ctx.solid(transform, if r > 0.5 { accent } else { line }, &planet);
    }
    ctx.solid(transform, dye, &Circle::new(Point::ORIGIN, 0.16));
}

fn arcade(ctx: &mut impl Print, art: Rect, cloth: Color, dye: Color, accent: Color) {
    let transform = print_transform(ctx, art);
    for (i, color) in [dye, cloth, dye, cloth, accent].into_iter().enumerate() {
        let radius = 0.43 - 0.062 * f64_of_usize(i);
        let arch = RoundedRect::new(
            -radius,
            -0.53 + 0.062 * f64_of_usize(i),
            radius,
            0.4,
            radius,
        );
        ctx.solid(transform, color, &arch);
    }
}

/// A small print in three planes. Vary the composition separately from the dye
/// so two books of the same colour remain distinguishable on a shelf.
fn landscape(
    ctx: &mut impl Print,
    art: Rect,
    seed: u32,
    cloth: Color,
    dye: Color,
    accent: Color,
    ink: Color,
) {
    let mirror = seed & 4 != 0;
    let point = |x: f64, y: f64| {
        Point::new(
            art.x0 + art.width() * if mirror { 1.0 - x } else { x },
            art.y0 + art.height() * y,
        )
    };
    let sun_x = 0.50 + f64::from((seed >> 3) % 25) * 0.01;
    let sun = Circle::new(point(sun_x, 0.735), art.width() * 0.15);
    ctx.solid(ctx.transform(), mix8(cloth, accent, 0.74), &sun);
    if seed & 256 != 0 {
        let moon = Circle::new(point(sun_x - 0.052, 0.71), art.width() * 0.133);
        ctx.solid(ctx.transform(), cloth, &moon);
        for (x, y) in [(0.23, 0.665), (0.37, 0.69), (0.79, 0.65), (0.85, 0.70)] {
            ctx.solid(
                ctx.transform(),
                ink,
                &Circle::new(point(x, y), art.width() * 0.006),
            );
        }
    }
    for (layer, color) in (0_u32..).zip([
        mix8(cloth, dye, 0.60),
        mix8(dye, ink, 0.21),
        mix8(dye, ink, 0.61),
    ]) {
        let mut path = BezPath::new();
        path.move_to(point(0.0, 1.0));
        let offset = f64::from(layer) * 0.08;
        let y = 0.79 + offset * 0.9;
        match seed % 7 {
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
                    let height = seed.rotate_left(i * 3 + layer) & 7;
                    let top = y - 0.010 * f64::from(height);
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
        ctx.solid(ctx.transform(), color, &path);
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
        // Enlarging the surrounding interface must not push the printed
        // title into the byline or truncate it while the cover stays put.
        text.set_text_scale(2.0);
        let (_, enlarged, leading) = typeset(&mut text, title, 147.0, 70.0);
        assert_eq!(enlarged.join(" "), title);
        assert!(leading * f64_of_usize(enlarged.len()) <= 70.0);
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
