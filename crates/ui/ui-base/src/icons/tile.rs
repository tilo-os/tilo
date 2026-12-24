//! Layered application marks on a dock tile. Shared by dock buttons and app previews.
//! Native and web use the same paths. A regular toolbar keeps its line icons.
mod apps;
mod calendar;
pub mod preview;

use std::fmt::Write as _;
use std::sync::OnceLock;

use super::{Affine, BezPath, Color, Fill, Icon, Rect, RoundedRect, Scene, path_from_d};

use crate::ColorCompat;

fn tile_hue(identity: &str) -> crate::tokens::colors::PresenceHue {
    use crate::tokens::colors::PresenceHue;
    match identity {
        "panel-top" | "messages-square" | "layout-dashboard" | "box" | "columns-2" | "zap"
        | "eye" | "layout-grid" | "bookmark" | "book-open" | "film" | "play" | "user-plus"
        | "command" | "keyboard" | "scan-line" | "list-video" | "sparkles" => PresenceHue::Violet,
        "laptop" | "user" | "folder" | "folder-open" | "cloud-sun" | "cloud" | "globe"
        | "printer" | "send" => PresenceHue::Sky,
        "sd-card"
        | "list-ordered"
        | "git-branch"
        | "shield"
        | "users"
        | "monitor"
        | "picture-in-picture-2"
        | "rss"
        | "pen-tool"
        | "archive" => PresenceHue::Orange,
        "plug" | "text-cursor" | "activity" | "shield-check" | "cpu" | "map-pin" | "bot"
        | "fingerprint" | "lock" | "screen-share" | "chart-pie" | "list" | "square-pen" => {
            PresenceHue::Teal
        }
        "notebook" | "sticky-note" => PresenceHue::Amber,
        "kanban" | "app-window" | "truck" | "monitor-smartphone" | "database" | "upload"
        | "key" | "sun" | "message-circle" | "file-search" | "file-text" | "mail" | "inbox"
        | "file-code" | "code" | "store" | "shopping-bag" | "history" | "hard-drive" | "gauge"
        | "timer" => PresenceHue::Blue,
        "trophy" | "layers" | "message-square" | "table" => PresenceHue::Green,
        _ => PresenceHue::of_identity(identity),
    }
}

/// Gamut mapping each colour is expensive. Share the palette between
/// docks and frames, including while the pointer moves along the run.
fn tile_stops(
    hue: crate::tokens::colors::PresenceHue,
    dark: bool,
    identity: &str,
) -> [vello::peniko::Color; 3] {
    use crate::tokens::colors::PresencePalette;
    use std::sync::OnceLock;
    static VIVID: OnceLock<[PresencePalette; 3]> = OnceLock::new();
    static LIGHT: OnceLock<[PresencePalette; 3]> = OnceLock::new();
    static DARK: OnceLock<[PresencePalette; 3]> = OnceLock::new();
    // Paper illustrations keep their colour at night. A small amber tile
    // needs a warm shadow: mapping yellow to low lightness turns it brown.
    if identity == "sparkles" {
        return if dark {
            [(105, 168, 247), (83, 83, 214), (86, 47, 163)]
        } else {
            [(119, 194, 255), (87, 106, 238), (104, 59, 204)]
        }
        .map(|(r, g, b)| Color::from_rgb8(r, g, b));
    }
    if matches!(identity, "git-branch" | "shield") {
        return if dark {
            [(255, 155, 89), (222, 83, 45), (169, 49, 32)]
        } else {
            [(255, 172, 96), (247, 100, 51), (200, 53, 29)]
        }
        .map(|(r, g, b)| Color::from_rgb8(r, g, b));
    }
    if matches!(identity, "circle-play" | "file-pdf") {
        return [CORAL, [222, 39, 63, 255], [170, 20, 43, 255]]
            .map(|[r, g, b, a]| Color::from_rgba8(r, g, b, a));
    }
    if matches!(identity, "notebook" | "sticky-note") {
        return if dark {
            [(255, 201, 61), (244, 153, 27), (202, 96, 19)]
        } else {
            [(255, 220, 91), (255, 177, 32), (229, 120, 16)]
        }
        .map(|(r, g, b)| Color::from_rgb8(r, g, b));
    }
    if matches!(identity, "settings" | "hash" | "camera" | "clock") {
        // Neutral housings keep the instruments' small coloured details legible.
        let stops = match identity {
            "settings" => [(178, 193, 217), (111, 131, 162), (64, 79, 110)],
            "camera" => [(153, 147, 208), (94, 88, 157), (55, 47, 99)],
            "clock" => [(78, 90, 124), (38, 48, 80), (20, 25, 49)],
            _ => [(90, 109, 140), (53, 68, 92), (34, 42, 60)],
        };
        return stops.map(|(r, g, b)| Color::from_rgb8(r, g, b));
    }
    static NIGHT: OnceLock<[PresencePalette; 3]> = OnceLock::new();
    let ramps = if dark && illustrated(identity) {
        NIGHT.get_or_init(|| [0.71, 0.56, 0.46].map(|l| PresencePalette::new(l, 0.16)))
    } else if dark {
        DARK.get_or_init(|| [0.56, 0.46, 0.36].map(|l| PresencePalette::new(l, 0.16)))
    } else if crate::icons::tile::illustrated(identity) {
        VIVID.get_or_init(|| [0.78, 0.64, 0.54].map(|l| PresencePalette::new(l, 0.17)))
    } else {
        LIGHT.get_or_init(|| [0.92, 0.82, 0.72].map(|l| PresencePalette::new(l, 0.16)))
    };
    ramps.each_ref().map(|ramp| ramp.hue(hue))
}

/// The same middle stop used on the app badge, for its window miniature.
#[must_use]
pub fn miniature_ink(theme: &crate::theme::Theme, identity: &str) -> Color {
    let colors = &theme.tokens.colors;
    if theme.colors_are_forced() || colors.palette.high_contrast {
        colors.text_primary
    } else {
        tile_stops(tile_hue(identity), colors.palette.dark, identity)[1]
    }
}

/// CSS gradient stops shared by the live dock and app thumbnails.
pub fn write_stops(out: &mut String, identity: &str) {
    let hue = tile_hue(identity);
    let stops = |dark| {
        tile_stops(hue, dark, identity).map(|color| {
            let c = color.to_rgba8();
            format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
        })
    };
    for (i, (light, dark)) in stops(false).into_iter().zip(stops(true)).enumerate() {
        let _ = write!(out, "--tile-{i}:light-dark({light},{dark});");
    }
}

/// A soft pool of reflected colour on the dock, between the icon and
/// its running mark. Keep the gradient inside the untransformed tile so
/// adjacent controls never need extra damage or a backdrop sample.
pub fn reflection(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    theme: &crate::theme::Theme,
    identity: &str,
    toward_edge: vello::kurbo::Vec2,
    growth: f64,
) {
    if theme.reduce_transparency
        || theme.colors_are_forced()
        || theme.tokens.colors.palette.high_contrast
    {
        return;
    }
    let dark = theme.tokens.colors.palette.dark;
    let [_, middle, _] = tile_stops(tile_hue(identity), dark, identity);
    let lift = crate::num::f32_of_f64(growth.clamp(0.0, 1.0));
    let alpha = if dark { 0.42 } else { 0.28 } + 0.16 * lift;
    let pool = vello::peniko::Gradient::new_radial((0.0, 0.0), 1.0)
        .with_stops([middle.with_alpha(alpha), middle.with_alpha(0.0)].as_slice());
    pool_at_edge(scene, transform, rect, toward_edge, 0.22, &pool);
}

/// The active app's accent. Keep it at the base of the artwork, with
/// no outline left behind the sides of the icon as it lifts.
pub fn selection(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    theme: &crate::theme::Theme,
    toward_edge: vello::kurbo::Vec2,
    opacity: f32,
) {
    let accent = theme.tokens.colors.intent.accent;
    let alpha = opacity
        * if theme.tokens.colors.palette.dark {
            0.40
        } else {
            0.24
        };
    let pool = vello::peniko::Gradient::new_radial((0.0, 0.0), 1.0).with_stops([
        (0.0_f32, accent.with_alpha(alpha)),
        (0.48, accent.with_alpha(alpha * 0.84)),
        (1.0, accent.with_alpha(0.0)),
    ]);
    pool_at_edge(scene, transform, rect, toward_edge, 0.20, &pool);
}

fn pool_at_edge(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    toward_edge: vello::kurbo::Vec2,
    depth: f64,
    pool: &vello::peniko::Gradient,
) {
    let side = rect.width().min(rect.height());
    if side <= 0.0 {
        return;
    }
    let along = side * 0.5;
    let across = side * depth;
    let center = rect.center() + toward_edge * (along - across);
    let scale = if toward_edge.x == 0.0 {
        Affine::scale_non_uniform(along, across)
    } else {
        Affine::scale_non_uniform(across, along)
    };
    scene.fill(
        Fill::NonZero,
        transform * Affine::translate(center.to_vec2()) * scale,
        pool,
        None,
        &vello::kurbo::Circle::new((0.0, 0.0), 1.0),
    );
}

/// Paint the tile behind an app mark. Growth lifts the contact shadow
/// while the pointer moves along a dock. Static previews use zero.
pub fn background(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    theme: &crate::theme::Theme,
    identity: &str,
    growth: f64,
) {
    lit_background(scene, transform, rect, theme, identity, growth, (0.32, 0.0));
}

/// Paint the same face with its existing shoulder light centred at a
/// fraction of the face. A dock can move the light without moving the mark.
pub fn lit_background(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    theme: &crate::theme::Theme,
    identity: &str,
    growth: f64,
    light_at: (f64, f64),
) {
    let colors = &theme.tokens.colors;
    let ground = colors.surfaces.base;
    let hue = tile_hue(identity);
    let body = crate::icons::tile::surface(rect);
    let face = body.rect();
    let radius = body.radii().top_left;
    let elevation = &theme.tokens.elevation;
    if theme.colors_are_forced() || colors.palette.high_contrast {
        scene.fill(vello::peniko::Fill::NonZero, transform, ground, None, &body);
        scene.stroke(
            &vello::kurbo::Stroke::new(1.0),
            transform,
            colors.border_standard,
            None,
            &body,
        );
    } else {
        let mut shade = elevation.contact;
        let lift = crate::num::f32_of_f64(growth.min(1.0));
        shade.blur *= 1.0 + lift;
        shade.offset_y *= 1.0 + lift;
        crate::surface::shadow(scene, transform, face, radius, &shade);
        // A continuous highlight across the upper shoulder, with
        // deeper colour at the foot. Preserve the theme's ink contrast.
        let [top, middle, bottom] = tile_stops(hue, colors.palette.dark, identity);
        let gradient = vello::peniko::Gradient::new_linear(
            (face.x0, face.y0),
            (face.x0 + face.width() * 0.28, face.y1),
        )
        .with_stops([top, middle, bottom].as_slice());
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            &gradient,
            None,
            &body,
        );
        // As the tile lifts, catch light on its upper shoulder. The
        // illustration sits above this pass so its ink stays saturated.
        if lift > 0.0 && !theme.reduce_transparency {
            let light = colors.media.ink;
            let gleam = vello::peniko::Gradient::new_radial(
                (
                    face.x0 + face.width() * light_at.0,
                    face.y0 + face.height() * light_at.1,
                ),
                crate::num::f32_of_f64(face.width() * 0.76),
            )
            .with_stops([light.with_alpha(0.33 * lift), light.with_alpha(0.0)].as_slice());
            scene.fill(Fill::NonZero, transform, &gleam, None, &body);
        }
        let rim = vello::peniko::Gradient::new_linear((face.x0, face.y0), (face.x0, face.y1))
            .with_stops(
                [
                    elevation
                        .glass_inner
                        .color
                        .with_alpha_factor(2.0 + 3.0 * lift),
                    colors.overlay_border_subtle,
                ]
                .as_slice(),
            );
        scene.stroke(
            &vello::kurbo::Stroke::new(1.0),
            transform,
            &rim,
            None,
            &crate::surface::edge_outline(face, radius),
        );
    }
}

/// The colored square and the feedback drawn over it share this contour.
/// The parent offsets its centre to leave space for the running indicator.
#[must_use]
pub fn surface(rect: Rect) -> RoundedRect {
    let side = rect.width().min(rect.height());
    let inset = (side * 0.055).min(3.0) + (side * 0.05).min(3.0);
    let face = Rect::from_center_size(rect.center(), (side, side)).inset(-inset);
    face.to_rounded_rect(face.width() * 0.255)
}

type Layer = ([u8; 4], &'static str);

// The illustrations have their own paper and ink. The surrounding color
// comes from the theme, so these stay recognizable on both day and night tiles.
const PAPER: [u8; 4] = [255, 255, 255, 255];
const FOLD: [u8; 4] = [219, 233, 255, 255];
const SHADE: [u8; 4] = [19, 36, 89, 75];
const INK: [u8; 4] = [37, 61, 125, 210];
const SKY: [u8; 4] = [60, 137, 246, 255];

const LAUNCHER: &[Layer] = &[
    (SHADE, "M2 6Q2 3 5 3H8Q11 3 11 6V12H5Q2 12 2 9Z"),
    (
        SHADE,
        "M13 14H19Q22 14 22 17V20Q22 23 19 23H16Q13 23 13 20Z",
    ),
    (PAPER, "M2 5Q2 2 5 2H8Q11 2 11 5V11H5Q2 11 2 8Z"),
    (FOLD, "M13 5Q13 2 16 2H19Q22 2 22 5V8Q22 11 19 11H13Z"),
    (FOLD, "M2 16Q2 13 5 13H11V19Q11 22 8 22H5Q2 22 2 19Z"),
    (
        PAPER,
        "M13 13H19Q22 13 22 16V19Q22 22 19 22H16Q13 22 13 19Z",
    ),
];
const WRITER: &[Layer] = &[
    (SHADE, "M3 3H18V23H3Z"),
    (PAPER, "M3 3Q3 1 5 1H14L18 5V20Q18 22 16 22H5Q3 22 3 20Z"),
    (FOLD, "M14 1L18 5H14Z"),
    (INK, "M6 6H11V8H6ZM6 10H15V11H6ZM6 13H12V14H6ZM6 16H9V17H6Z"),
    (SHADE, "M10 22L11 17L20 8L23 11L14 21Z"),
    ([255, 185, 58, 255], "M11 16L19 8L22 11L14 19L10 20Z"),
    (INK, "M10 20L10.6 17.5L12.5 19.4Z"),
    (PAPER, "M19 8L20 7Q21 6 22 7L23 8Q24 9 23 10L22 11Z"),
];
const NOTES: &[Layer] = &[
    (
        SHADE,
        "M2 6Q2 3 5 3H19Q22 3 22 6V20Q22 23 19 23H5Q2 23 2 20Z",
    ),
    ([255, 222, 146, 255], "M2 7H22V19Q22 22 19 22H5Q2 22 2 19Z"),
    (PAPER, "M2 5Q2 2 5 2H19Q22 2 22 5V15L16 21H5Q2 21 2 18Z"),
    ([255, 235, 163, 255], "M2 5Q2 2 5 2H19Q22 2 22 5V7H2Z"),
    (
        INK,
        "M6 2A1 1 0 0 1 8 2V5A1 1 0 0 1 6 5ZM16 2A1 1 0 0 1 18 2V5A1 1 0 0 1 16 5Z",
    ),
    (
        INK,
        "M6 9H18A.8 .8 0 0 1 18 10.6H6A.8 .8 0 0 1 6 9ZM6 12.5H14A.8 .8 0 0 1 14 14.1H6A.8 .8 0 0 1 6 12.5ZM6 16H11A.8 .8 0 0 1 11 17.6H6A.8 .8 0 0 1 6 16Z",
    ),
    (SHADE, "M14 21L16 16L22 15L16 21Z"),
    (GOLD, "M16 21V17Q16 15 18 15H22Z"),
];
const MAIL: &[Layer] = &[
    (
        SHADE,
        "M1 8Q1 5 4 5H20Q23 5 23 8V18Q23 21 20 21H4Q1 21 1 18Z",
    ),
    (
        [169, 205, 255, 255],
        "M1 7Q1 4 4 4H20Q23 4 23 7V17Q23 20 20 20H4Q1 20 1 17Z",
    ),
    (FOLD, "M1 7L12 14L23 7V16L12 9L1 16Z"),
    (
        PAPER,
        "M1.5 18.7L10 11Q12 9 14 11L22.5 18.7Q21.8 20 20 20H4Q2.2 20 1.5 18.7Z",
    ),
    ([44, 113, 229, 205], "M1 6H23V8L14 15Q12 16.5 10 15L1 8Z"),
    (
        PAPER,
        "M1 6Q1.5 4 4 4H20Q22.5 4 23 6L14 12.8Q12 14.3 10 12.8Z",
    ),
];
const CHAT: &[Layer] = &[
    (
        SHADE,
        "M6 15Q6 8 15 8T24 15Q24 19 21 21L22 24L16 22Q6 22 6 15Z",
    ),
    (
        [152, 251, 204, 255],
        "M6 14Q6 7 15 7T24 14Q24 18 21 20L22 23L16 21Q6 21 6 14Z",
    ),
    (
        SHADE,
        "M0 11C0 .5 20 .5 20 11Q20 19 9 19L2 21L4 17Q0 15 0 11Z",
    ),
    (PAPER, "M0 9C0 -2 20 -2 20 9Q20 17 9 17L2 19L4 15Q0 13 0 9Z"),
    (
        [18, 145, 83, 255],
        "M4 9A1.5 1.5 0 1 0 7 9A1.5 1.5 0 1 0 4 9ZM8.5 9A1.5 1.5 0 1 0 11.5 9A1.5 1.5 0 1 0 8.5 9ZM13 9A1.5 1.5 0 1 0 16 9A1.5 1.5 0 1 0 13 9Z",
    ),
];
const FOLDER: &[Layer] = &[
    (SHADE, "M0 9H24L23 20Q23 23 20 23H4Q1 23 1 20Z"),
    (NAVY, "M1 5Q1 2 4 2H8Q9 2 10 3L12 5H20Q23 5 23 8V18H1Z"),
    (GOLD, "M3 9Q3 7 5 7L18 4Q20 3.5 20 5.5V13H3Z"),
    ([167, 212, 255, 255], "M3 9Q3 7 5 7H19Q21 7 21 9V16H3Z"),
    (SHADE, "M1 12H9L13 8H23V18H1Z"),
    (
        PAPER,
        "M0 13Q0 11 2 11H9Q10 11 11 10L12 9Q13 8 14 8H22Q24 8 24 10L23 19Q23 22 20 22H4Q1 22 1 19Z",
    ),
    (FOLD, "M1 19Q14 19 23.5 12L23 19Q23 22 20 22H4Q1 22 1 19Z"),
];

const TASKS: &[Layer] = &[
    (
        SHADE,
        "M3 6Q3 3 6 3H18Q21 3 21 6V20Q21 23 18 23H6Q3 23 3 20Z",
    ),
    (
        PAPER,
        "M3 5Q3 2 6 2H18Q21 2 21 5V19Q21 22 18 22H6Q3 22 3 19Z",
    ),
    (
        [0, 151, 131, 255],
        "M4 7.5A3.5 3.5 0 1 0 11 7.5A3.5 3.5 0 1 0 4 7.5Z",
    ),
    (PAPER, "M5 7.5L6 6.5L7 7.5L9 5.5L10 6.5L7 9.5Z"),
    (
        [248, 128, 55, 255],
        "M4.5 16A3 3 0 1 0 10.5 16A3 3 0 1 0 4.5 16ZM6 16A1.5 1.5 0 1 1 9 16A1.5 1.5 0 1 1 6 16Z",
    ),
    (
        INK,
        "M13 6.5H18A1 1 0 0 1 18 8.5H13A1 1 0 0 1 13 6.5ZM13 15H18A1 1 0 0 1 18 17H13A1 1 0 0 1 13 15Z",
    ),
];
const CALENDAR: &[Layer] = &[
    (
        SHADE,
        "M1 6Q1 3 4 3H20Q23 3 23 6V20Q23 23 20 23H4Q1 23 1 20Z",
    ),
    (
        PAPER,
        "M1 6Q1 3 4 3H20Q23 3 23 6V18Q23 21 20 21H4Q1 21 1 18Z",
    ),
    ([247, 75, 90, 255], "M1 6Q1 3 4 3H20Q23 3 23 6V8H1Z"),
    (PAPER, "M6 1H8V6H6ZM16 1H18V6H16Z"),
    (
        INK,
        "M5 10H8V13H5ZM10.5 10H13.5V13H10.5ZM16 10H19V13H16ZM5 15H8V18H5ZM16 15H19V18H16Z",
    ),
    ([247, 75, 90, 255], "M10 14.5H14V18.5H10Z"),
];
const MUSIC: &[Layer] = &[(
    PAPER,
    "M8 5L21 2V16C21 20 14 21 14 17C14 15 16 14 19 14V7L10 9V19C10 23 2 24 2 20C2 17 5 16 8 16Z",
)];
const PHOTOS: &[Layer] = &[
    (SHADE, "M1 6L20 3L23 20L4 23Z"),
    (PAPER, "M1 5L20 2L23 19L4 22Z"),
    (SKY, "M3.5 7L18.5 4.5L20.5 16L5.5 18.5Z"),
    ([255, 222, 96, 255], "M6 10A2 2 0 1 0 10 10A2 2 0 1 0 6 10Z"),
    ([16, 158, 121, 255], "M5.5 18.5L10 12L13 14L17 8L20.5 16Z"),
    ([99, 221, 165, 255], "M5.5 18.5L10 12L16 16.75Z"),
];
const TERMINAL: &[Layer] = &[
    (
        FOLD,
        "M0 6Q0 3 3 3H21Q24 3 24 6V18Q24 21 21 21H3Q0 21 0 18Z",
    ),
    ([23, 32, 52, 255], "M1 7H23V18Q23 20 21 20H3Q1 20 1 18Z"),
    (
        [109, 240, 191, 255],
        "M4 10L5.5 8.5L10.5 13L5.5 18L4 16.5L7.5 13Z",
    ),
    (PAPER, "M12 16H19V18H12Z"),
];

const NIGHT_INK: [u8; 4] = [27, 38, 67, 255];
const CORAL: [u8; 4] = [250, 75, 76, 255];
const SUN: [u8; 4] = [255, 196, 49, 255];

const WEATHER: &[Layer] = &[
    (SUN, "M10 8A6.5 6.5 0 1 0 23 8A6.5 6.5 0 1 0 10 8Z"),
    ([255, 237, 152, 255], "M11 8Q12 1 19 3Q13 4 11 8Z"),
    (
        SHADE,
        "M5 22C-1 22 -1 13 5 13C6 4 18 5 18 13C25 13 25 22 19 22Z",
    ),
    (
        PAPER,
        "M5 21C-1 21 -1 12 5 12C6 3 18 4 18 12C25 12 25 21 19 21Z",
    ),
    (FOLD, "M3 20Q14 20 21 13Q26 19 19 21H5Z"),
];

const CLOCK: &[Layer] = &[
    (PAPER, "M0 12A12 12 0 1 0 24 12A12 12 0 1 0 0 12Z"),
    (
        INK,
        "M11.3 1H12.7V3.5H11.3ZM11.3 20.5H12.7V23H11.3ZM1 11.3H3.5V12.7H1ZM20.5 11.3H23V12.7H20.5Z",
    ),
    // Both hands point north at rest. Rotate around the enamel pin.
    (NIGHT_INK, "M10.8 12V6.5A1.2 1.2 0 0 1 13.2 6.5V12Z"),
    (NIGHT_INK, "M11.15 12V3.4A.85.85 0 0 1 12.85 3.4V12Z"),
    (
        CORAL,
        "M10.4 12A1.6 1.6 0 1 0 13.6 12A1.6 1.6 0 1 0 10.4 12Z",
    ),
];

const CALCULATOR: &[Layer] = &[
    (FOLD, "M2 3Q2 1 4 1H20Q22 1 22 3V6Q22 8 20 8H4Q2 8 2 6Z"),
    (INK, "M17 3H19V6H17Z"),
    (
        PAPER,
        "M2 12.5A2.5 2.5 0 1 0 7 12.5A2.5 2.5 0 1 0 2 12.5ZM9.5 12.5A2.5 2.5 0 1 0 14.5 12.5A2.5 2.5 0 1 0 9.5 12.5ZM2 20A2.5 2.5 0 1 0 7 20A2.5 2.5 0 1 0 2 20ZM9.5 20A2.5 2.5 0 1 0 14.5 20A2.5 2.5 0 1 0 9.5 20Z",
    ),
    (
        SUN,
        "M17 12.5A2.5 2.5 0 0 1 22 12.5V20A2.5 2.5 0 0 1 17 20Z",
    ),
];

const CONTACTS: &[Layer] = &[
    (INK, "M3 3H22Q24 3 24 5V9H3Z"),
    (SKY, "M3 9H24V15H3Z"),
    (FOLD, "M3 15H24V19Q24 21 22 21H3Z"),
    (
        SHADE,
        "M1 6Q1 3 4 3H17Q20 3 20 6V20Q20 23 17 23H4Q1 23 1 20Z",
    ),
    (
        PAPER,
        "M1 5Q1 2 4 2H17Q20 2 20 5V19Q20 22 17 22H4Q1 22 1 19Z",
    ),
    (
        INK,
        "M7 9A3.5 3.5 0 1 0 14 9A3.5 3.5 0 1 0 7 9ZM4.5 18C4.5 12 16.5 12 16.5 18Z",
    ),
];

const MAPS: &[Layer] = &[
    (PAPER, "M0 7L8 4L16 7L24 4V20L16 23L8 20L0 23Z"),
    (
        [136, 224, 160, 255],
        "M1 8L7 6V14L1 16ZM17 15L23 13V19L17 21Z",
    ),
    (FOLD, "M8 6L16 9V21L8 18Z"),
    (SKY, "M0 18L8 15L16 12L24 9V12L16 15L8 18L0 21Z"),
    (SHADE, "M8 18Q8 16 13 16Q18 16 18 18Q18 20 13 20Q8 20 8 18Z"),
    (
        CORAL,
        "M13 18C10 14 6 11 6 7A7 7 0 1 1 20 7C20 11 16 14 13 18Z",
    ),
    (PAPER, "M10 7A3 3 0 1 0 16 7A3 3 0 1 0 10 7Z"),
];

const CAMERA: &[Layer] = &[
    (
        FOLD,
        "M0 8Q0 5 3 5H6L8 2H16L18 5H21Q24 5 24 8V18Q24 21 21 21H3Q0 21 0 18Z",
    ),
    (PAPER, "M0 8Q0 5 3 5H6L8 2H16L18 5H21Q24 5 24 8V10H0Z"),
    (NIGHT_INK, "M5 13A7 7 0 1 0 19 13A7 7 0 1 0 5 13Z"),
    (SKY, "M7.5 13A4.5 4.5 0 1 0 16.5 13A4.5 4.5 0 1 0 7.5 13Z"),
    (INK, "M9 13A3 3 0 1 0 15 13A3 3 0 1 0 9 13Z"),
    (PAPER, "M8.5 11A1.6 1.6 0 1 0 11.7 11A1.6 1.6 0 1 0 8.5 11Z"),
    (CORAL, "M19 6.5H22V8.5H19Z"),
];

const SETTINGS: &[Layer] = &[
    (SHADE, "M1 13A11 11 0 1 0 23 13A11 11 0 1 0 1 13Z"),
    (
        PAPER,
        "M10 0H14L15 3L17 4L20 2.8L22 5L20.5 8L21 10L24 10.5V14L21 15L20 17L21.5 20L19 22L16 20.5L14 21L13.5 24H10L9 21L7 20L4 21.5L2 19L3.5 16L3 14L0 13.5V10L3 9L4 7L2.5 4L5 2L8 3.5L9 3Z",
    ),
    (INK, "M5 12A7 7 0 1 0 19 12A7 7 0 1 0 5 12Z"),
    (FOLD, "M7 12A5 5 0 1 0 17 12A5 5 0 1 0 7 12Z"),
    (NIGHT_INK, "M9 12A3 3 0 1 0 15 12A3 3 0 1 0 9 12Z"),
];

const GOLD: [u8; 4] = [255, 201, 63, 255];
const MINT: [u8; 4] = [34, 204, 154, 255];
const NAVY: [u8; 4] = [24, 38, 72, 255];

const SHEET: &[Layer] = &[
    (SHADE, "M2 6H22V22H2Z"),
    (
        PAPER,
        "M2 5Q2 3 4 3H20Q22 3 22 5V19Q22 21 20 21H4Q2 21 2 19Z",
    ),
    (MINT, "M2 5Q2 3 4 3H20Q22 3 22 5V8H2Z"),
    (INK, "M4 10H9V12H4ZM4 14H9V16H4ZM4 18H9V19H4Z"),
    (
        MINT,
        "M11 10H15V12H11ZM17 10H20V12H17ZM11 14H15V16H11ZM17 14H20V16H17ZM11 18H15V19H11Z",
    ),
];
const SLIDES: &[Layer] = &[
    (INK, "M11 16H13V21H18V23H6V21H11Z"),
    (
        PAPER,
        "M1 5Q1 3 3 3H21Q23 3 23 5V16Q23 18 21 18H3Q1 18 1 16Z",
    ),
    (SKY, "M4 10H7V15H4ZM8 7H11V15H8Z"),
    (CORAL, "M13 10A4 4 0 0 0 21 10H17V6A4 4 0 0 0 13 10Z"),
    (GOLD, "M18 5V9H22A4 4 0 0 0 18 5Z"),
];
const READER: &[Layer] = &[
    (SHADE, "M1 5H23V22L12 23L1 22Z"),
    (FOLD, "M1 4Q6 2 12 5V22Q7 19 1 20Z"),
    (PAPER, "M12 5Q18 2 23 4V20Q17 19 12 22Z"),
    (CORAL, "M16 3L20 2V13L18 11L16 13Z"),
    (INK, "M3 7L10 8V10L3 9ZM3 11L10 12V14L3 13Z"),
];
const VIDEO: &[Layer] = &[
    (NAVY, "M1 6H23V19Q23 21 21 21H3Q1 21 1 19Z"),
    (PAPER, "M1 4Q1 2 3 2H21Q23 2 23 4V8H1ZM9 10L17 14L9 19Z"),
    (INK, "M2 8L6 2H10L6 8ZM11 8L15 2H19L15 8Z"),
];
const CODE: &[Layer] = &[
    (
        NAVY,
        "M1 5Q1 3 3 3H21Q23 3 23 5V19Q23 21 21 21H3Q1 21 1 19Z",
    ),
    (
        PAPER,
        "M7 7L9 9L5 12L9 15L7 17L2 12ZM17 7L22 12L17 17L15 15L19 12L15 9Z",
    ),
    (GOLD, "M13 5H15L11 19H9Z"),
];
const BROWSER: &[Layer] = &[
    (FOLD, "M1 12A11 11 0 1 1 23 12A11 11 0 1 1 1 12"),
    (SKY, "M3 12A9 9 0 1 1 21 12A9 9 0 1 1 3 12"),
    (PAPER, "M5 19L10 10L19 5L14 14Z"),
    (CORAL, "M10 10L19 5L14 14Z"),
];
const STORE: &[Layer] = &[
    (PAPER, "M4 7H20L22 20Q22 22 20 22H4Q2 22 2 20Z"),
    (FOLD, "M14 7H20L22 20Q22 22 20 22H14Z"),
    (PAPER, "M7 7V6A5 5 0 0 1 17 6V7H15V6A3 3 0 0 0 9 6V7Z"),
    (SKY, "M11 10H13V13H16V15H13V18H11V15H8V13H11Z"),
];
const FEEDS: &[Layer] = &[
    (
        PAPER,
        "M2 2A20 20 0 0 1 22 22H18A16 16 0 0 0 2 6ZM2 9A13 13 0 0 1 15 22H11A9 9 0 0 0 2 13Z",
    ),
    (FOLD, "M2 19A3 3 0 1 1 8 19A3 3 0 1 1 2 19"),
];
const AGENT: &[Layer] = &[
    (GOLD, "M10 3A2 2 0 1 1 14 3V7H10Z"),
    (NAVY, "M0 11H24V17H0Z"),
    (
        PAPER,
        "M2 10Q2 6 6 6H18Q22 6 22 10V17Q22 21 18 21H6Q2 21 2 17Z",
    ),
    (
        NAVY,
        "M5 12Q5 10 7 10H17Q19 10 19 12V15Q19 17 17 17H7Q5 17 5 15Z",
    ),
    (MINT, "M8 12H10V15H8ZM14 12H16V15H14Z"),
];
const INVITE: &[Layer] = &[
    (
        PAPER,
        "M3 7A5 5 0 1 1 13 7A5 5 0 1 1 3 7M0 21Q0 14 8 14Q16 14 16 21Z",
    ),
    (GOLD, "M18 6H21V10H25V13H21V17H18V13H14V10H18Z"),
];
// The main star is offset to leave the two smaller glints clear at compact sizes.
const ASSISTANT: &[Layer] = &[
    (SHADE, "M10 5Q12 13 20 14Q12 16 10 24Q8 16 0 14Q8 13 10 5Z"),
    (
        PAPER,
        "M9 4Q10 1 11 4C12 9 14 11 19 12Q22 13 19 14C14 15 12 17 11 22Q10 25 9 22C8 17 6 15 1 14Q-2 13 1 12C6 11 8 9 9 4Z",
    ),
    (FOLD, "M10 13L19 14C14 15 12 17 11 22Q10 25 9 22Z"),
    (PAPER, "M19 0Q20 4 24 5Q20 6 19 10Q18 6 14 5Q18 4 19 0Z"),
    (
        GOLD,
        "M20 17Q21 20 24 21Q21 22 20 24Q19 22 16 21Q19 20 20 17Z",
    ),
];
const MESSAGES: &[Layer] = &[
    (SHADE, "M12 3C-1 3 -2 15 5 19L3 24L10 22C26 24 29 3 12 3Z"),
    (PAPER, "M12 2C-1 2 -2 14 5 18L3 23L10 21C26 23 29 2 12 2Z"),
    (
        SKY,
        "M5 12A1.5 1.5 0 1 0 8 12A1.5 1.5 0 1 0 5 12ZM10.5 12A1.5 1.5 0 1 0 13.5 12A1.5 1.5 0 1 0 10.5 12ZM16 12A1.5 1.5 0 1 0 19 12A1.5 1.5 0 1 0 16 12Z",
    ),
];
const CAPTURES: &[Layer] = &[
    (
        PAPER,
        "M0 9V4Q0 1 3 1H9V4H3V9ZM15 1H21Q24 1 24 4V9H21V4H15ZM0 15H3V20H9V23H3Q0 23 0 20ZM21 15H24V20Q24 23 21 23H15V20H21Z",
    ),
    (SHADE, "M6 13A6 6 0 1 0 18 13A6 6 0 1 0 6 13Z"),
    (PAPER, "M6 12A6 6 0 1 0 18 12A6 6 0 1 0 6 12Z"),
    (CORAL, "M8 12A4 4 0 1 0 16 12A4 4 0 1 0 8 12Z"),
];
const REQUEST: &[Layer] = &[
    (SHADE, "M0 12L24 2L15 24L10 17L7 20V15Z"),
    (FOLD, "M7 13L24 1L8 20Z"),
    (PAPER, "M0 10L24 1L7 14ZM10 16L24 1L16 23Z"),
    (INK, "M8 20L10 16L12 18Z"),
];
const USAGE: &[Layer] = &[
    (SHADE, "M11 3A10.5 10.5 0 1 0 21.5 13.5H11Z"),
    (PAPER, "M11 2A10.5 10.5 0 1 0 21.5 12.5H11Z"),
    (GOLD, "M13 0V10.5H23.5A10.5 10.5 0 0 0 13 0Z"),
    (MINT, "M11 12.5L18.4 19.9Q21.5 17 21.5 12.5Z"),
];
const SCRATCH: &[Layer] = &[
    (SHADE, "M2 4H22V16L15 23H2Z"),
    (PAPER, "M2 4Q2 2 4 2H20Q22 2 22 4V15L15 22H4Q2 22 2 20Z"),
    (FOLD, "M6 22L16 15L15 22Z"),
    (GOLD, "M15 22V17Q15 15 17 15H22Z"),
    (INK, "M5 7H18V9H5ZM5 12H13V14H5Z"),
];
const SNIPPETS: &[Layer] = &[
    (FOLD, "M1 6Q1 3 4 3H20V18Q20 21 17 21H4Q1 21 1 18Z"),
    (PAPER, "M1 5Q1 2 4 2H20V15Q20 18 17 18H4Q1 18 1 15Z"),
    (
        INK,
        "M8 5L10 7L6 10L10 13L8 15L3 10ZM14 5L19 10L14 15L12 13L16 10L12 7Z",
    ),
    (GOLD, "M14 18L21 11L24 14L17 21L13 22Z"),
];
const LOGS: &[Layer] = &[
    (
        NAVY,
        "M0 5Q0 2 3 2H21Q24 2 24 5V19Q24 22 21 22H3Q0 22 0 19Z",
    ),
    (MINT, "M3 6H6V9H3ZM3 11H6V14H3Z"),
    (GOLD, "M3 16H6V19H3Z"),
    (FOLD, "M8 6H21V8H8ZM8 11H16V13H8ZM8 16H19V18H8Z"),
];
const INSPECT: &[Layer] = &[
    (
        NAVY,
        "M1 4Q1 1 4 1H17Q20 1 20 4V18Q20 21 17 21H4Q1 21 1 18Z",
    ),
    (
        MINT,
        "M4 5H7V8H4ZM9 5H12V8H9ZM14 5H17V8H14ZM4 10H7V13H4ZM4 15H7V18H4Z",
    ),
    (PAPER, "M16 17L19 14L24 20L21 23Z"),
    (PAPER, "M8 14A6.5 6.5 0 1 0 21 14A6.5 6.5 0 1 0 8 14Z"),
    (SKY, "M10.5 14A4 4 0 1 0 18.5 14A4 4 0 1 0 10.5 14Z"),
];
const STREAM: &[Layer] = &[
    (SHADE, "M1 13A11 11 0 1 0 23 13A11 11 0 1 0 1 13Z"),
    (PAPER, "M1 12A11 11 0 1 0 23 12A11 11 0 1 0 1 12Z"),
    (CORAL, "M9 5.5L19 12L9 18.5Z"),
];
const VIDEOS: &[Layer] = &[
    (
        NAVY,
        "M0 5Q0 2 3 2H21Q24 2 24 5V19Q24 22 21 22H3Q0 22 0 19Z",
    ),
    (FOLD, "M3 6H21V8H3ZM3 11H11V13H3ZM3 16H9V18H3Z"),
    (GOLD, "M14 10L22 15L14 20Z"),
];
const PLAYBACK: &[Layer] = &[
    (SHADE, "M5 4Q5 1 8 3L22 13L8 23Q5 25 5 22Z"),
    (PAPER, "M5 3Q5 0 8 2L22 12L8 22Q5 24 5 21Z"),
    (FOLD, "M5 21L22 12L8 22Q5 24 5 21Z"),
];
const BACKUPS: &[Layer] = &[
    (SHADE, "M2 6H22V20Q22 23 19 23H5Q2 23 2 20Z"),
    (FOLD, "M2 6H22V19Q22 22 19 22H5Q2 22 2 19Z"),
    (SHADE, "M2 7H22V11H2Z"),
    (PAPER, "M0 5Q0 2 3 2H21Q24 2 24 5V7Q24 9 22 9H2Q0 9 0 7Z"),
    (
        INK,
        "M8 15Q8 13.5 9.5 13.5H14.5Q16 13.5 16 15Q16 16.5 14.5 16.5H9.5Q8 16.5 8 15Z",
    ),
];
const ACTIVITY: &[Layer] = &[
    (PAPER, "M4 5A10 10 0 1 1 2 15L5 14A7 7 0 1 0 6 8L10 11H1V2Z"),
    (GOLD, "M11 7H13V12L17 14L16 16L11 13Z"),
];
const PEN: &[Layer] = &[
    (NAVY, "M1 4L4 1L13 10L10 13Z"),
    (PAPER, "M5 12L12 5L20 9L23 23L9 20Z"),
    (GOLD, "M5 12L12 5L14 7L7 14Z"),
    (INK, "M12 14A2 2 0 1 1 16 14L23 23L14 16A2 2 0 0 1 12 14Z"),
];
const VAULT: &[Layer] = &[
    (FOLD, "M5 12V8A7 7 0 1 1 19 8V12H16V8A4 4 0 1 0 8 8V12Z"),
    (
        GOLD,
        "M3 12Q3 10 5 10H19Q21 10 21 12V20Q21 22 19 22H5Q3 22 3 20Z",
    ),
    (NAVY, "M10 15A2 2 0 1 1 14 15L13 16V19H11V16Z"),
];
const PRINT: &[Layer] = &[
    (PAPER, "M5 2H19V10H5Z"),
    (NAVY, "M1 10Q1 8 3 8H21Q23 8 23 10V18H1Z"),
    (MINT, "M17 10H21V12H17Z"),
    (FOLD, "M5 14H19V22H5Z"),
    (INK, "M7 16H17V17H7ZM7 19H14V20H7Z"),
];
const DISK: &[Layer] = &[
    (FOLD, "M1 14L5 3H19L23 14V20H1Z"),
    (
        NAVY,
        "M1 15Q1 13 3 13H21Q23 13 23 15V19Q23 21 21 21H3Q1 21 1 19Z",
    ),
    (MINT, "M16 17A2 2 0 1 1 20 17A2 2 0 1 1 16 17"),
    (INK, "M6 6H18V8H6Z"),
];
const SHARE_SCREEN: &[Layer] = &[
    (PAPER, "M1 6Q1 4 3 4H21Q23 4 23 6V18H1ZM7 20H17V22H7Z"),
    (SKY, "M5 15Q5 8 13 8V5L20 10L13 15V12Q8 12 5 15Z"),
];
const SPEED: &[Layer] = &[
    (FOLD, "M2 19A11 11 0 1 1 22 19Z"),
    (NAVY, "M5 17A8 8 0 1 1 19 17Z"),
    (CORAL, "M10 16L19 5L14 17Z"),
    (PAPER, "M10 16A2 2 0 1 1 14 16A2 2 0 1 1 10 16"),
];
const KEYS: &[Layer] = &[
    (
        NAVY,
        "M0 7Q0 5 2 5H22Q24 5 24 7V18Q24 20 22 20H2Q0 20 0 18Z",
    ),
    (
        PAPER,
        "M3 8H6V10H3ZM8 8H11V10H8ZM13 8H16V10H13ZM18 8H21V10H18ZM3 12H6V14H3ZM8 12H11V14H8ZM13 12H16V14H13ZM18 12H21V14H18ZM6 16H18V18H6Z",
    ),
];

fn layers(icon: &str) -> &'static [Layer] {
    match icon {
        "panel-top" => apps::SHELL,
        "sd-card" => apps::IMAGER,
        "laptop" => apps::LAPTOP,
        "plug" => apps::ACCOUNTS,
        "truck" => apps::MIGRATIONS,
        "user" => apps::SETUP,
        "trophy" => apps::POKER,
        "app-window" => apps::WINDOW,
        "monitor-smartphone" => apps::DEVICES,
        "database" => apps::DATABASE,
        "git-branch" => apps::GIT,
        "columns-2" => apps::COMPARE,
        "cpu" => apps::CHIP,
        "box" => apps::CONTAINERS,
        "activity" => apps::MONITOR,
        "key" => apps::PASSWORDS,
        "shield-check" => apps::AUTHENTICATOR,
        "shield" => apps::FIREWALL,
        "zap" => apps::SHORTCUTS,
        "layers" => apps::CARDS,
        "upload" => apps::PUBLISH,
        "file-pdf" => apps::PDF,
        "sun" => apps::TODAY,
        "eye" => apps::VIEWS,
        "table" => SHEET,
        "monitor" | "picture-in-picture-2" => SLIDES,
        "bookmark" | "book-open" => READER,
        "film" => VIDEO,
        "play" => PLAYBACK,
        "list-video" => VIDEOS,
        "circle-play" => STREAM,
        "file-search" => INSPECT,
        "list" => LOGS,
        "square-pen" => SNIPPETS,
        "sticky-note" => SCRATCH,
        "chart-pie" => USAGE,
        "send" => REQUEST,
        "scan-line" => CAPTURES,
        "message-circle" => MESSAGES,
        "file-code" | "code" => CODE,
        "globe" => BROWSER,
        "store" | "shopping-bag" => STORE,
        "rss" => FEEDS,
        "bot" => AGENT,
        "user-plus" => INVITE,
        "history" => ACTIVITY,
        "sparkles" => ASSISTANT,
        "archive" => BACKUPS,
        "pen-tool" => PEN,
        "fingerprint" | "lock" => VAULT,
        "printer" => PRINT,
        "hard-drive" => DISK,
        "screen-share" => SHARE_SCREEN,
        "gauge" | "timer" => SPEED,
        "command" | "keyboard" => KEYS,
        "clock" => CLOCK,
        "cloud-sun" | "cloud" => WEATHER,
        "users" => CONTACTS,
        "settings" => SETTINGS,
        "map-pin" => MAPS,
        "camera" => CAMERA,
        "hash" => CALCULATOR,
        "calendar" => CALENDAR,
        "list-checks" => TASKS,
        "music" => MUSIC,
        "image" => PHOTOS,
        "terminal" | "square-terminal" => TERMINAL,
        "layout-grid" => LAUNCHER,
        "notebook" => NOTES,
        "file-text" => WRITER,
        "mail" => MAIL,
        "message-square" => CHAT,
        "messages-square" => apps::DISCUSSION,
        "kanban" => apps::BOARD,
        "list-ordered" => apps::COUNTER,
        "layout-dashboard" => apps::GALLERY,
        "text-cursor" => apps::TYPESET,
        "folder" | "folder-open" => FOLDER,
        _ => &[],
    }
}

/// Whether this glyph has a light foreground made for a saturated surface.
pub fn illustrated(name: &str) -> bool {
    !layers(name).is_empty()
}

/// Returns false for a glyph without an illustrated variant.
pub fn paint(scene: &mut Scene, transform: Affine, rect: Rect, icon: Icon) -> bool {
    paint_with_day(scene, transform, rect, icon, 0)
}

/// Draw the device day on a calendar leaf when the host supplies one.
pub fn paint_with_day(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    icon: Icon,
    day: i64,
) -> bool {
    paint_with_time(scene, transform, rect, icon, day, None)
}

#[derive(Clone, Copy)]
enum Face {
    Plain,
    Calendar(u8),
    Clock(u16),
    Moving(Icon, f64),
}

impl Face {
    fn for_tile(icon: Icon, day: i64, minute: Option<i64>) -> Self {
        match icon {
            Icon::LayoutGrid
            | Icon::Folder
            | Icon::FolderOpen
            | Icon::MessageSquare
            | Icon::Mail
            | Icon::FileText => Self::Moving(icon, 0.),
            Icon::Calendar => u8::try_from(day)
                .ok()
                .filter(|day| (1..=31).contains(day))
                .map_or(Self::Plain, Self::Calendar),
            Icon::Clock => {
                // Without a live reading, keep the familiar ten past ten pose.
                let minute = minute
                    .and_then(|m| u16::try_from(m).ok())
                    .filter(|m| *m < 1440)
                    .unwrap_or(610);
                Self::Clock(minute % 720)
            }
            _ => Self::Plain,
        }
    }

    // Offsets are in the same 24-unit coordinates as the art. Keep the
    // fixed backing still and carry the shadows with their moving layers.
    fn offset(self, layer: usize) -> Option<(f64, f64)> {
        let Self::Moving(icon, _) = self else {
            return None;
        };
        match (icon, layer) {
            (Icon::LayoutGrid, 0 | 2) => Some((-1., -1.)),
            (Icon::LayoutGrid, 1 | 5) => Some((1., 1.)),
            (Icon::LayoutGrid, 3) => Some((1., -1.)),
            (Icon::LayoutGrid, 4) => Some((-1., 1.)),
            // Fan two sheets out of the pocket, leaving their feet tucked in.
            (Icon::Folder | Icon::FolderOpen, 2) => Some((-1., -3.)),
            (Icon::Folder | Icon::FolderOpen, 3) => Some((1., -1.5)),
            (Icon::MessageSquare, 2..=4) => Some((0., -1.5)),
            (Icon::Mail, 4 | 5) => Some((0., -2.)),
            (Icon::FileText, 4..=7) => Some((1., -2.)),
            _ => None,
        }
    }

    fn rotation(self, layer: usize) -> Option<f64> {
        let Self::Clock(minute) = self else {
            return None;
        };
        match layer {
            2 => Some(f64::from(minute) * 0.5),
            3 => Some(f64::from(minute % 60) * 6.0),
            _ => None,
        }
    }
}

/// Draw the day or wall time supplied by the host without polling the clock.
pub fn paint_with_time(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    icon: Icon,
    day: i64,
    minute: Option<i64>,
) -> bool {
    paint_interactive(scene, transform, rect, icon, day, minute, 0.)
}

/// Only these marks need to track hover and keyboard focus inside the tile.
pub fn has_motion(icon: Icon) -> bool {
    matches!(Face::for_tile(icon, 0, None), Face::Moving(..))
}

/// Draw a live tile with its current control feedback. The paths stay
/// cached through motion, including while the pointer reverses direction.
pub fn paint_interactive(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    icon: Icon,
    day: i64,
    minute: Option<i64>,
    opening: f64,
) -> bool {
    let mark = layers(icon.name());
    if mark.is_empty() {
        return false;
    }
    paint_layers(
        scene,
        transform,
        rect,
        icon,
        mark.iter(),
        Artwork::Tile(match Face::for_tile(icon, day, minute) {
            Face::Moving(icon, _) => Face::Moving(icon, opening.clamp(0., 1.)),
            face => face,
        }),
    );
    true
}

enum Artwork {
    Preview,
    Tile(Face),
}

fn paint_layers(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    icon: Icon,
    mark: impl Iterator<Item = &'static Layer>,
    artwork: Artwork,
) {
    let preview = matches!(artwork, Artwork::Preview);
    // Parse only the marks we paint, once. The same glyph can be a dock
    // shortcut and a thumbnail in a document at the same time.
    type Shapes = Vec<(Color, BezPath)>;
    static PATHS: [[OnceLock<Shapes>; Icon::ALL.len()]; 2] =
        [const { [const { OnceLock::new() }; Icon::ALL.len()] }; 2];
    let paths = PATHS[usize::from(preview)][icon as usize].get_or_init(|| {
        mark.map(|([r, g, b, a], d)| (Color::from_rgba8(*r, *g, *b, *a), path_from_d(d)))
            .collect()
    });
    let scale = if preview {
        rect.width().min(rect.height()) / 24.0
    } else {
        surface(rect).rect().width() / 32.0
    };
    let center = rect.center();
    let local = transform
        .pre_translate(center.to_vec2())
        .pre_scale(scale)
        .pre_translate((-12., -12.).into());
    let face = match artwork {
        Artwork::Tile(face) => face,
        Artwork::Preview => Face::Plain,
    };
    for (i, (color, path)) in page(paths, face).iter().enumerate() {
        let at = face.rotation(i).map_or(local, |degrees| {
            local * Affine::rotate_about(degrees.to_radians(), (12., 12.))
        });
        let at = if let Face::Moving(_, open) = face
            && open > 0.
            && let Some((x, y)) = face.offset(i)
        {
            at.pre_translate((x * open, y * open).into())
        } else {
            at
        };
        scene.fill(Fill::NonZero, at, *color, None, path);
    }
    if let Face::Calendar(day) = face {
        calendar::paint(scene, local, day);
    }
}

// Keep the paper, binding and header. The printed date replaces the grid.
fn page<T>(layers: &[T], face: Face) -> &[T] {
    if matches!(face, Face::Calendar(_)) {
        &layers[..4]
    } else {
        layers
    }
}

/// The button still supplies its accessible name and its high-contrast glyph.
pub fn write_svg(out: &mut String, icon: Icon) {
    write_svg_with_day(out, icon, 0);
}

/// Write the same dated calendar leaf as the native tile.
pub fn write_svg_with_day(out: &mut String, icon: Icon, day: i64) {
    write_svg_with_time(out, icon, day, None);
}

/// Write the same time and date artwork as the native tile.
pub fn write_svg_with_time(out: &mut String, icon: Icon, day: i64, minute: Option<i64>) {
    let mark = layers(icon.name());
    if mark.is_empty() {
        return;
    }
    let face = Face::for_tile(icon, day, minute);
    write_layers(out, page(mark, face).iter(), face);
}

fn write_layers(out: &mut String, mark: impl Iterator<Item = &'static Layer>, face: Face) {
    out.push_str(r#"<svg class="tile-mark" viewBox="0 0 24 24" aria-hidden="true">"#);
    for (i, ([r, g, b, a], d)) in mark.enumerate() {
        out.push_str("<path ");
        if let Some((x, y)) = face.offset(i) {
            let _ = write!(out, r#"data-pane style="--pane-shift:{x}px {y}px" "#);
        }
        if let Some(degrees) = face.rotation(i) {
            let _ = write!(out, r#"transform="rotate({degrees} 12 12)" "#);
        }
        let _ = write!(out, "fill=\"#{r:02x}{g:02x}{b:02x}{a:02x}\" d=\"{d}\"/>");
    }
    if let Face::Calendar(day) = face {
        calendar::write_svg(out, day);
    }
    out.push_str("</svg>");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_hands_follow_local_minutes_and_ignore_missing_readings() {
        let render = |minute| {
            let mut svg = String::new();
            write_svg_with_time(&mut svg, Icon::Clock, 0, minute);
            svg
        };
        let resting = render(None);
        assert_eq!(resting, render(Some(-1)));
        assert_eq!(resting, render(Some(1440)));
        assert_eq!(render(Some(720)), render(Some(0)));
        let half_past_three = render(Some(210));
        assert!(half_past_three.contains("rotate(105 12 12)"));
        assert!(half_past_three.contains("rotate(180 12 12)"));
        assert_eq!(half_past_three, render(Some(930)));
    }

    #[test]
    fn calendar_days_share_the_tile_and_keep_invalid_dates_undated() {
        let render = |icon, day| {
            let mut svg = String::new();
            write_svg_with_day(&mut svg, icon, day);
            svg
        };
        let grid = render(Icon::Calendar, 0);
        for day in [-1, 32, 257] {
            assert_eq!(render(Icon::Calendar, day), grid);
        }
        assert_eq!(render(Icon::Mail, 24), render(Icon::Mail, 0));
        let mut leaves = std::collections::HashSet::from([grid]);
        let mut scene = Scene::new();
        for day in 1..=31 {
            assert!(leaves.insert(render(Icon::Calendar, day)));
            assert!(paint_with_day(
                &mut scene,
                Affine::IDENTITY,
                Rect::new(0., 0., 40., 40.),
                Icon::Calendar,
                day
            ));
        }
    }

    #[test]
    fn native_and_web_have_the_same_marks_and_leave_other_apps_their_glyph() {
        let mut scene = Scene::new();
        let mut marks = std::collections::HashMap::new();
        for package in [
            "lang.board",
            "lang.counter",
            "lang.gallery",
            "lang.discussion",
            "calculator",
            "console",
            "typst-editor",
            "osk",
            "lock",
            "migrate",
            "onboarding",
            "poker",
            "windows",
            "shell",
            "device",
            "connected-accounts",
            "imager",
            "devices",
            "remote",
            "db-client",
            "git-client",
            "diffmerge",
            "chip-design",
            "containers",
            "monitor",
            "passwords",
            "totp",
            "firewall",
            "cards",
            "publisher",
            "pdf-viewer",
            "lang.today",
            "lang.views",
            "speed-test",
            "snippets",
            "video-editor",
            "tube",
            "playback",
            "disk-usage",
            "disks",
            "api-tester",
            "captures",
            "messages",
            "scratchpad",
            "logs",
            "hex-editor",
            "assistant",
            "backups",
            "activity",
            "ebook",
            "canvas",
            "notes",
            "word-processor",
            "file-explorer",
            "terminal",
            "settings",
            "store",
            "calendar",
            "tasks",
            "mail",
            "contacts",
            "chat",
            "sheets",
            "slides",
            "code-editor",
            "music",
            "video",
            "photos",
            "camera",
            "maps",
            "weather",
            "feeds",
            "clocks",
            "print-centre",
            "shortcuts",
            "browser",
        ] {
            let icon = crate::icons::app_glyph(package, None);
            assert!(illustrated(icon.name()), "{package} lost its artwork");
            let mut svg = String::new();
            write_svg(&mut svg, icon);
            if let Some(other) = marks.insert(svg, package) {
                panic!("{package} and {other} have identical dock artwork");
            }
        }
        assert!(!illustrated("plus"));
        for icon in Icon::ALL {
            let illustrated = illustrated(icon.name());
            let mut svg = String::new();
            write_svg(&mut svg, icon);
            assert_eq!(svg.contains("tile-mark"), illustrated);
            assert_eq!(
                svg.contains("data-pane"),
                has_motion(icon),
                "{}",
                icon.name()
            );
            assert_eq!(
                paint(
                    &mut scene,
                    Affine::IDENTITY,
                    Rect::new(0., 0., 40., 40.),
                    icon
                ),
                illustrated
            );
        }
    }
}
