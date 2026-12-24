//! The web page's stylesheet and theme custom properties (`--tilo-*`), shared by the UI toolkit's
//! page renderer (`tilo-ui::composition::page`) and the runtime's own web pages without pulling
//! the full widget toolkit into the runtime.

use std::fmt::Write as _;

use vello::peniko::Color;

use crate::theme::Theme;
use crate::tokens::colors::{Colors, ON_FILL_MIN_CONTRAST, VISIBLE_STEP_MIN_CONTRAST};

fn rgba(color: Color) -> String {
    let [r, g, b, a] = {
        let rgba = color.to_rgba8();
        [rgba.r, rgba.g, rgba.b, rgba.a]
    };
    format!("rgba({r},{g},{b},{:.3})", f32::from(a) / 255.0)
}

fn wallpaper_css(theme: &Theme) -> String {
    use crate::part_paint::wallpaper::{GroundLight, ground_stops};
    let Some(light) = GroundLight::for_theme(theme) else {
        let (near, far) = ground_stops(theme);
        return format!(
            "linear-gradient(to bottom right,{},{})",
            rgba(near),
            rgba(far)
        );
    };
    let mut css = format!(
        "radial-gradient(ellipse {}% {}% at {}% {}%",
        light.radii.0 * 100.0,
        light.radii.1 * 100.0,
        light.center.0 * 100.0,
        light.center.1 * 100.0,
    );
    for (position, color) in light.stops {
        let _ = write!(css, ",{} {:.2}%", rgba(color), position * 100.0);
    }
    css.push(')');
    css
}

fn shadows(layers: &[crate::tokens::Shadow]) -> String {
    layers
        .iter()
        .rev()
        .flat_map(|layer| {
            let outline = layer
                .outline
                .map(|o| format!("0 0 0 {}px {}", o.width, rgba(o.color)));
            let blur = format!(
                "0 {}px {}px {}",
                layer.offset_y,
                layer.blur,
                rgba(layer.color)
            );
            outline.into_iter().chain(Some(blur))
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// `text` safe in an element's content and in a quoted attribute.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// One language label and a browser-local copy action for a complete code
/// listing, shared by the hosted page and the browser's reading view.
pub fn write_code_header(out: &mut String, language: Option<&str>) {
    use crate::i18n::widget_text;
    use crate::icons::{Icon, glyph_svg};

    let wrap = escape(&widget_text("block-editor-wrap-code"));
    let label = language
        .map(str::trim)
        .filter(|lang| !lang.is_empty())
        .map_or_else(|| widget_text("block-kind-code-short"), str::to_owned);
    let _ = write!(
        out,
        concat!(
            r#"<div class="w-code-head"><span class="w-code-lang" dir="auto">{}</span>"#,
            r#"<button type="button" class="w-btn plain icon-only w-code-wrap" "#,
            r#"aria-pressed="false" aria-label="{wrap}" title="{wrap}">{wrap_icon}</button>"#,
            r#"<button type="button" class="w-btn plain small w-code-copy" data-copy-code="1" "#,
            r#"data-copy-done="{}" data-copy-failure="{}" aria-label="{}">"#,
            r#"{}{}<span role="status">{}</span></button></div>"#,
        ),
        escape(&label),
        escape(&widget_text("block-editor-code-copied")),
        escape(&widget_text("block-editor-copy-failed")),
        escape(&widget_text("block-editor-copy-code-hint")),
        glyph_svg(Icon::Copy),
        glyph_svg(Icon::Check),
        escape(&widget_text("widget-copy")),
        wrap = wrap,
        wrap_icon = glyph_svg(Icon::WrapText),
    );
}

/// Render a fact in a property list, whether delivered as a typed row or a
/// live child of the list. Only public, explicitly copyable values get a button.
pub fn write_property(out: &mut String, label: &str, value: &str, copyable: bool) {
    use crate::i18n::widget_text;
    use crate::icons::{Icon, glyph_svg};

    let label = escape(label);
    let value = escape(value);
    let _ = write!(
        out,
        r#"<div class="w-prop-row"><dt>{label}</dt><dd>{value}"#
    );
    if copyable && !value.is_empty() {
        let copy = escape(&widget_text("widget-copy"));
        let _ = write!(
            out,
            concat!(
                r#"<button type="button" class="w-btn plain icon-only w-prop-copy" "#,
                r#"data-copy-text="{}" data-copy-done="{}" data-copy-failure="{}" "#,
                r#"aria-label="{} {}" title="{}">{}{}<span role="status"></span></button>"#,
            ),
            value,
            escape(&widget_text("block-editor-code-copied")),
            escape(&widget_text("block-editor-copy-failed")),
            copy,
            label,
            copy,
            glyph_svg(Icon::Copy),
            glyph_svg(Icon::Check),
        );
    }
    out.push_str("</dd></div>");
}

/// Let the browser elide the stem of a single-line path while keeping
/// the extension visible. Both pieces remain in reading and copy order.
#[must_use]
pub fn path_label(text: &str) -> String {
    file_label(text, 1)
}

/// Offer a second line at a natural break near the middle of the stem.
/// The browser decides whether both pieces fit together. The final piece
/// keeps the suffix beside the stem, even when the row must elide it.
#[must_use]
pub fn wrapping_path_label(text: &str) -> String {
    file_label(text, 2)
}

/// Reserve the final row of a wrapped filename for its tail and extension.
#[must_use]
pub fn file_label(text: &str, lines: usize) -> String {
    let Some((stem, ext)) = text.rsplit_once('.') else {
        return escape(text);
    };
    if stem.is_empty() || ext.is_empty() || ext.contains(['/', '\\']) {
        return escape(text);
    }
    let (prefix, rest) = if lines > 1 {
        let target = text.len() - text.len().div_ceil(lines);
        let word_target = if lines == 2 { stem.len() / 2 } else { target };
        crate::text_break::line_break_opportunities(text)
            .map(|(offset, _)| offset)
            .filter(|&offset| offset > 0 && offset < stem.len())
            // The suffix has its own reserved space. Keep the first half
            // short enough to avoid cutting both lines on a narrow card.
            .min_by_key(|offset| offset.abs_diff(word_target))
            .or_else(|| {
                // A camera or export name can be one long word. Keep
                // the split near the middle even for an unbroken stem.
                crate::text_break::grapheme_indices(stem)
                    .filter(|(offset, _)| *offset > 0)
                    .min_by_key(|(offset, _)| {
                        let distance = offset.abs_diff(target);
                        let field = crate::text_break::filename_boundary(stem, *offset);
                        distance + if field { 0 } else { text.len() / 6 }
                    })
                    .map(|(offset, _)| offset)
            })
            .and_then(|offset| stem.split_at_checked(offset))
            .unwrap_or(("", stem))
    } else {
        ("", stem)
    };
    let path = format!(
        r#"<span class="w-path"><span>{}</span><span>.{}</span></span>"#,
        escape(rest),
        escape(ext)
    );
    if prefix.is_empty() {
        return path;
    }
    if lines > 2 {
        // A break opportunity adds no characters to the copied filename.
        let mut fields = String::new();
        let mut start = 0;
        for (at, _) in crate::text_break::grapheme_indices(prefix) {
            if crate::text_break::filename_boundary(prefix, at) {
                fields.push_str(&escape(prefix.get(start..at).unwrap_or_default()));
                fields.push_str("<wbr>");
                start = at;
            }
        }
        fields.push_str(&escape(prefix.get(start..).unwrap_or_default()));
        return format!(r#"<span class="w-path-stack"><span>{fields}</span>{path}</span>"#);
    }
    format!(
        r#"<span class="w-path-lines"><span>{}</span>{path}</span>"#,
        escape(prefix)
    )
}

/// Compute `steps` of surface lift on `ground` that all keep `ON_FILL_MIN_CONTRAST` against
/// `wanted` ink, scaling the lift step down until every state stays legible.
#[must_use]
pub fn lifts_under_label<const N: usize>(
    colors: &Colors,
    ground: Color,
    wanted: Color,
    steps: [f32; N],
) -> ([Color; N], Color) {
    let ink = colors.ink_on(ground, wanted, ON_FILL_MIN_CONTRAST);
    let mut share = 1.0;
    loop {
        let lifts = steps.map(|t| colors.lift_on(ground, t * share));
        if lifts
            .iter()
            .all(|lift| crate::a11y::contrast_ratio(ink, *lift) >= ON_FILL_MIN_CONTRAST)
        {
            return (lifts, ink);
        }
        if share < 0.2 {
            let ink = colors.ink_on_any(&lifts, wanted, ON_FILL_MIN_CONTRAST);
            return (lifts, ink);
        }
        share *= 0.75;
    }
}

/// A tinted key between a digit and the solid primary action. Resolve
/// one legend against all three faces so it stays steady through a press.
#[must_use]
pub fn operator_key_colors(colors: &Colors) -> ([Color; 3], Color) {
    let faces =
        [0.5, 1.0, 1.5].map(|step| colors.lift_tinted_on(colors.surfaces.content, step, 0.12));
    let ink = colors.ink_on_any(&faces, colors.intent.accent_ink, ON_FILL_MIN_CONTRAST);
    (faces, ink)
}

/// Secondary button face colors `(fill, edge, ink)` for `theme` in the rest/hovered/pressed state:
/// shared between the native secondary button face and [`theme_css`].
#[must_use]
pub fn secondary_face_colors(
    theme: &Theme,
    hovered: bool,
    pressed: bool,
) -> (Color, Option<Color>, Color) {
    let colors = &theme.tokens.colors;
    let ground = colors.surfaces.content;
    let seen = |face: Color| crate::a11y::contrast_ratio(face, ground) >= VISIBLE_STEP_MIN_CONTRAST;
    let raised = if colors.palette.high_contrast || seen(colors.surfaces.raised) {
        colors.surfaces.raised
    } else {
        [1.0, 1.5, 2.0, 2.5, 3.0]
            .into_iter()
            .map(|steps| colors.lift_on(ground, steps))
            .find(|face| seen(*face))
            .unwrap_or_else(|| colors.lift_on(ground, 3.0))
    };
    let ([rest, hover, active], ink) =
        lifts_under_label(colors, raised, colors.text_primary, [0.0, 0.5, 1.0]);
    let ink = colors.ink_on_any(&[rest, hover, active], ink, ON_FILL_MIN_CONTRAST);
    let fill = if pressed {
        active
    } else if hovered {
        hover
    } else {
        rest
    };
    let edge = if colors.palette.high_contrast {
        Some(crate::chrome::panel_border(theme))
    } else {
        Some(crate::surface::edge_on_ground(rest, ground))
    };
    (fill, edge, ink)
}

/// The theme as the page's custom properties (`--tilo-*`): its colours, its type roles, its
/// corners, its motion, and the `color-scheme` the browser draws its own parts in.
#[must_use]
pub fn theme_css(theme: &Theme) -> String {
    use crate::tokens::typography::TextRole;
    let colors = &theme.tokens.colors;
    let look = if theme.document.is_dark() {
        "dark"
    } else {
        "light"
    };
    // The pointer's tints, as the app answers it on each ground it stands on.
    let tint = |ground, hover, pressed| {
        rgba(
            crate::chrome::selection_tier_on(
                theme,
                crate::chrome::SelectionState {
                    hover,
                    pressed,
                    ..crate::chrome::SelectionState::default()
                },
                ground,
            )
            .fill,
        )
    };
    let content = colors.surfaces.content;
    let mut type_roles = String::new();
    for (name, role) in [
        ("large-title", TextRole::LargeTitle),
        ("title", TextRole::Title),
        ("heading", TextRole::Heading),
        ("subheading", TextRole::Subheading),
        ("body", TextRole::Body),
        ("label", TextRole::Label),
        ("caption", TextRole::Caption),
        ("code", TextRole::Code),
    ] {
        let style = theme.tokens.typography.style(role);
        let weight = match style.weight {
            crate::text_render::TextWeight::Regular => 400,
            crate::text_render::TextWeight::Medium => 500,
            crate::text_render::TextWeight::Semibold => 600,
            crate::text_render::TextWeight::Bold => 700,
        };
        let _ = write!(
            type_roles,
            "--tilo-{name}-size:{}px;--tilo-{name}-leading:{};--tilo-{name}-weight:{weight};--tilo-{name}-tracking:{:.3}em;",
            style.size,
            style.line_height,
            style.letter_spacing / style.size.max(1.0)
        );
    }
    let motion = theme.motion();
    let fast = motion.tokens().durations.fast();
    let (_, settle) = crate::motion::ControlChange::SHOW.css_entrance(motion, |p| p);
    let (panel_time, panel_curve) = crate::motion::PanelSlide::SPEC.css_entrance(motion, |p| p);
    let appear = crate::motion::Appear::SPEC;
    let (appear_time, appear_curve, appear_props, held_curve, held_rise) = if motion.still()
        || motion.reduced()
    {
        let (time, curve) = appear.css_entrance(motion, |p| p);
        (time, curve.clone(), "opacity", curve, 0.0)
    } else {
        let (time, opacity) = appear.css_entrance(motion, |p| crate::motion::Appear::arriving(p).0);
        let (_, transform) = appear.css_entrance(motion, |p| crate::motion::Appear::arriving(p).1);
        let (_, held) = appear.css_entrance(motion, crate::motion::Appear::holding);
        (
            time,
            format!("{opacity},{transform}"),
            "opacity,transform",
            held,
            crate::motion::Appear::HELD_RISE,
        )
    };
    let motion_props = format!(
        "--tilo-fade:{}ms;--tilo-move:{}ms;--tilo-settle:{settle};--tilo-panel-time:{}ms;--tilo-panel-curve:{panel_curve};--tilo-appear-time:{}ms;--tilo-appear-curve:{appear_curve};--tilo-appear-props:{appear_props};--tilo-held-curve:{held_curve};--tilo-held-rise:{held_rise}px;",
        motion.fade(fast).as_millis(),
        motion.fast().as_millis(),
        panel_time.as_millis(),
        appear_time.as_millis(),
    );
    let tokens = &theme.tokens;
    let inset = f64::from(tokens.spacing.s2);
    let line = f64::from(theme.text(TextRole::Body).line_height_px());
    let ground = crate::chrome::panel_ground(theme);
    let success = colors.ink_on_any(
        &[ground],
        colors.semantic.success,
        crate::tokens::colors::SMALL_TEXT_MIN_CONTRAST,
    );
    let warning = colors.ink_on_any(
        &[ground],
        colors.semantic.warning,
        crate::tokens::colors::SMALL_TEXT_MIN_CONTRAST,
    );
    let info = colors.ink_on_any(
        &[ground],
        colors.semantic.info,
        crate::tokens::colors::SMALL_TEXT_MIN_CONTRAST,
    );
    let danger = colors.ink_on_any(
        &[ground],
        colors.semantic.danger,
        crate::tokens::colors::SMALL_TEXT_MIN_CONTRAST,
    );
    let (secondary_rest, face_edge, _) = secondary_face_colors(theme, false, false);
    let (secondary_hover, _, _) = secondary_face_colors(theme, true, false);
    let (held, _, _) = secondary_face_colors(theme, false, true);
    let wash = |tone: Color| {
        let l = crate::color::Oklch::from_color(secondary_rest).l;
        let t = crate::color::Oklch::from_color(tone);
        crate::color::oklch(l, 0.035, t.h)
    };
    let success_wash = wash(colors.semantic.success);
    let warning_wash = wash(colors.semantic.warning);
    let info_wash = wash(colors.semantic.info);
    let danger_wash = wash(colors.semantic.danger);
    let field_edge = crate::surface::edge_on(colors.surfaces.raised);
    let mut presence_props = String::new();
    for (i, color) in colors.presence.colors.iter().enumerate() {
        let _ = write!(presence_props, "--tilo-presence-{i}:{};", rgba(*color));
        let _ = write!(
            presence_props,
            "--tilo-series-{i}:{};",
            rgba(colors.presence.series(i))
        );
    }
    let lift = shadows(&crate::surface::floating_lift(theme));
    let window = shadows(&[tokens.elevation.window]);
    let wallpaper = wallpaper_css(theme);
    let glass = theme.chrome_material(crate::tokens::ChromeMaterial::Glass);
    // CSS blur cannot limit the luminance of the sampled wallpaper as
    // the native compositor does. Keep at least the theme's material tint.
    let min_tint = f32::from(colors.surfaces.material.to_rgba8().a) / 255.0;
    let glass_tint = glass.tint().max(min_tint);
    let glass_filter = if glass.translucent() && glass_tint < 1.0 {
        format!("blur({}px) saturate({})", glass.blur(), glass.saturation())
    } else {
        "none".to_owned()
    };
    let shelf = crate::chrome::shell::shelf_light(theme, &glass).map_or_else(
        || "--tilo-shelf-stops:transparent,transparent;--tilo-shelf-lit:transparent;--tilo-shelf-bounced:transparent;".to_owned(),
        |light| {
            let [lit, _, bounced] = light.rim.map(rgba);
            let stops = light.face.map(rgba).join(",");
            format!(
                "--tilo-shelf-stops:{stops};--tilo-shelf-lit:{lit};--tilo-shelf-bounced:{bounced};"
            )
        },
    );
    let desktop = format!(
        "--tilo-wallpaper:{wallpaper};--tilo-window-radius:{}px;--tilo-window-lift:{window};--tilo-window-edge:{};--tilo-window-focus:{};--tilo-scrim:{};--tilo-glass:{};--tilo-glass-filter:{glass_filter};{shelf}",
        tokens.radii.tile,
        rgba(theme.window_edge()),
        rgba(theme.window_focus_on_content()),
        rgba(
            colors
                .surfaces
                .scrim
                .multiply_alpha(colors.surfaces.scrim_strength)
        ),
        rgba(ground.multiply_alpha(glass_tint)),
    );
    let mut icons = String::new();
    for (name, edge) in [
        ("sm", tokens.metrics.icon_sm),
        ("md", tokens.metrics.icon_md),
        ("lg", tokens.metrics.icon_lg),
        ("preview", 2.0 * tokens.metrics.icon_lg),
    ] {
        let stroke =
            f64::from(tokens.icon_stroke_px) * crate::icons::optical_stroke_factor(f64::from(edge));
        let _ = write!(
            icons,
            "--tilo-icon-{name}:{edge}px;--tilo-icon-{name}-stroke:{stroke:.3}px;"
        );
    }
    let floating = format!(
        "{icons}--tilo-floating-ground:{};--tilo-floating-radius:{}px;--tilo-menu-rule:{};--tilo-icon-stroke:{}px;--tilo-floating-lift:{lift};--tilo-material:{};--tilo-material-blur:{}px;",
        rgba(ground),
        f64::from(tokens.radii.panel),
        rgba(crate::surface::edge_on(ground)),
        theme.tokens.icon_stroke_px,
        rgba(colors.surfaces.material),
        colors.surfaces.material_blur_px,
    );
    let (count, digits) = crate::surface::tile_counter_colors(theme, colors.intent.accent);
    let (alert, _) = crate::surface::tile_counter_colors(theme, colors.semantic.warning);
    let media = format!(
        "--tilo-media-ground:{};--tilo-media-ink:{};--tilo-media-guide:{};--tilo-media-sheen:{};--tilo-tile-count:{};--tilo-tile-alert:{};--tilo-tile-digits:{};",
        rgba(colors.media.scrim),
        rgba(colors.media.ink),
        rgba(colors.media.guide),
        rgba(colors.media.sheen()),
        rgba(count),
        rgba(alert),
        rgba(digits),
    );
    let [close, minimize, zoom] = colors.window_lights.map(rgba);
    let semantic_props = format!(
        "--tilo-window-close:{close};--tilo-window-minimize:{minimize};--tilo-window-zoom:{zoom};--tilo-success:{};--tilo-success-wash:{};--tilo-warning:{};--tilo-warning-wash:{};--tilo-info:{};--tilo-info-wash:{};--tilo-danger:{};--tilo-danger-wash:{};--tilo-on-state:{};--tilo-on-state-mark:{};--tilo-value-fill:{};--tilo-value-track:{};--tilo-slider-track:{};--tilo-field-bg:{};--tilo-font-mono:\"SF Mono\",Menlo,Consolas,\"Noto Sans Mono\",\"DejaVu Sans Mono\",\"Liberation Mono\",\"Droid Sans Mono\",\"Tilo Code\",ui-monospace,monospace;--tilo-font-serif:Georgia,\"Iowan Old Style\",\"Palatino Linotype\",serif;",
        rgba(success),
        rgba(success_wash),
        rgba(warning),
        rgba(warning_wash),
        rgba(info),
        rgba(info_wash),
        rgba(danger),
        rgba(danger_wash),
        rgba(colors.intent.on_state),
        rgba(colors.intent.on_state_mark),
        rgba(colors.intent.value_fill),
        rgba(colors.intent.value_track),
        rgba(colors.empty_value_track_on(colors.surfaces.content)),
        rgba(colors.surfaces.raised),
    );
    let tok_props = if look == "dark" {
        "--tilo-tok-kw:#c4b5fd;--tilo-tok-str:#6ee7b7;--tilo-tok-com:#8b95a8;--tilo-tok-num:#fbbf24;--tilo-tok-ty:#5eead4;--tilo-tok-fn:#93c5fd;--tilo-tok-attr:#f0abfc;"
    } else {
        "--tilo-tok-kw:#6d28d9;--tilo-tok-str:#047857;--tilo-tok-com:#64748b;--tilo-tok-num:#b45309;--tilo-tok-ty:#0f766e;--tilo-tok-fn:#1d4ed8;--tilo-tok-attr:#9333ea;"
    };
    let ([operator, over, down], legend) = operator_key_colors(colors);
    let keys = format!(
        "--tilo-operator:{};--tilo-operator-hover:{};--tilo-operator-press:{};--tilo-operator-ink:{};",
        rgba(operator),
        rgba(over),
        rgba(down),
        rgba(legend),
    );
    let menu_props = format!(
        "{floating}{media}{tok_props}{keys}--tilo-face-edge:{};--tilo-field-edge:{};--tilo-held:{};--tilo-secondary-hover:{};--tilo-secondary-press:{};--tilo-menu-row:{}px;--tilo-menu-inset:{inset}px;--tilo-menu-pad:{}px;--tilo-menu-icon:{}px;--tilo-menu-gap:{}px;--tilo-floating-edge:{};{semantic_props}{presence_props}",
        face_edge.map_or_else(|| "transparent".to_owned(), rgba),
        rgba(field_edge),
        rgba(held),
        rgba(secondary_hover),
        rgba(held),
        (line + f64::from(tokens.spacing.s2)).max(f64::from(tokens.metrics.menu_row_height)),
        f64::from(tokens.spacing.s3) - inset,
        tokens.metrics.icon_sm,
        tokens.spacing.s2,
        rgba(crate::chrome::panel_border(theme)),
    );
    format!(
        ":root{{color-scheme:{look};{motion_props}{desktop}{menu_props}--tilo-hover:{};--tilo-press:{};--tilo-selected:{};--tilo-selected-hover:{};--tilo-selection-tint:{};--tilo-base:{};--tilo-ground:{};--tilo-sidebar:{};--tilo-inspector:{};--tilo-content-edge:{};--tilo-raised:{};--tilo-overlay:{};--tilo-text:{};--tilo-text-dim:{};--tilo-text-tertiary:{};--tilo-border:{};--tilo-focus:{};--tilo-accent:{};--tilo-accent-ink:{};--tilo-accent-hover:{};--tilo-accent-pressed:{};--tilo-on-accent:{};--tilo-radius:{:.1}px;--tilo-control-radius:{}px;--tilo-item-radius:{}px;{type_roles}}}",
        tint(content, true, false),
        tint(content, false, true),
        rgba(colors.intent.selection),
        rgba(colors.intent.selection_hover),
        rgba(colors.intent.selection_tint),
        rgba(colors.surfaces.base),
        rgba(colors.surfaces.content),
        rgba(colors.surfaces.sidebar),
        rgba(colors.surfaces.inspector),
        rgba(colors.surfaces.content_edge),
        rgba(colors.surfaces.raised),
        rgba(colors.surfaces.overlay),
        rgba(theme.text_primary),
        rgba(theme.text_dim),
        rgba(theme.text_tertiary),
        rgba(theme.border_standard),
        rgba(theme.border_focus),
        rgba(colors.intent.accent),
        rgba(colors.intent.accent_ink),
        rgba(colors.intent.accent_hover),
        rgba(colors.intent.accent_pressed),
        rgba(colors.intent.on_accent),
        theme.radius_standard,
        theme.tokens.radii.control,
        theme.tokens.radii.detail,
    )
}

/// The page's own stylesheet: the shared components' styles every rendered view takes its looks
/// from, by role, in the theme's properties ([`theme_css`]).
///
/// `text-rendering:geometricPrecision` keeps the faces' advances unhinted, as the app sets them.
/// Under it Chromium floors the face's ascent: a 13 px label (ascent 12.61) stands its baseline
/// 1 px above the app's, while 12, 14, 16 and 20 px land on the app's row.
pub const PAGE_CSS: &str = concat!(
    include_str!("slider.css"),
    include_str!("page.css"),
    include_str!("switch.css"),
    include_str!("code_header.css")
);

/// Stylesheet for the unified semantic web component renderers (`impl WebRender for W` across
/// `crates/ui/*`), driven exclusively by `--tilo-*` custom properties from [`theme_css`].
pub const WEB_COMPONENTS_CSS: &str = concat!(
    include_str!("slider.css"),
    include_str!("web_components.css"),
    include_str!("switch.css"),
    include_str!("code_header.css")
);
