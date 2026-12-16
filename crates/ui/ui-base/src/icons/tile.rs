//! Layered application marks on a dock tile. Only icon-only tile buttons opt in.
//! Native and web use the same paths. A regular toolbar keeps its line icons.
use std::fmt::Write as _;
use std::sync::OnceLock;

use super::{Affine, BezPath, Color, Fill, Icon, Rect, RoundedRect, Scene, path_from_d};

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
    (
        SHADE,
        "M2 6Q2 3 5 3H8Q11 3 11 6V12H5Q2 12 2 9ZM13 15Q13 14 14 14H19Q22 14 22 17V20Q22 23 19 23H16Q13 23 13 20Z",
    ),
    (PAPER, "M2 5Q2 2 5 2H8Q11 2 11 5V11H5Q2 11 2 8Z"),
    (FOLD, "M13 5Q13 2 16 2H19Q22 2 22 5V8Q22 11 19 11H13Z"),
    (FOLD, "M2 16Q2 13 5 13H11V19Q11 22 8 22H5Q2 22 2 19Z"),
    (
        PAPER,
        "M13 13H19Q22 13 22 16V19Q22 22 19 22H16Q13 22 13 19Z",
    ),
];
const NOTES: &[Layer] = &[
    (
        SHADE,
        "M3 5Q3 3 5 3H19Q21 3 21 5V21Q21 23 19 23H5Q3 23 3 21Z",
    ),
    (
        PAPER,
        "M3 4Q3 2 5 2H19Q21 2 21 4V20Q21 22 19 22H5Q3 22 3 20Z",
    ),
    ([255, 228, 142, 255], "M3 4Q3 2 5 2H19Q21 2 21 4V7H3Z"),
    (INK, "M7 1H8.5V5H7ZM15.5 1H17V5H15.5Z"),
    (INK, "M6 10H18V11.5H6ZM6 13.5H18V15H6ZM6 17H14V18.5H6Z"),
];
const MAIL: &[Layer] = &[
    (
        SHADE,
        "M1 8Q1 5 4 5H20Q23 5 23 8V18Q23 21 20 21H4Q1 21 1 18Z",
    ),
    (
        FOLD,
        "M1 7Q1 4 4 4H20Q23 4 23 7V17Q23 20 20 20H4Q1 20 1 17Z",
    ),
    (PAPER, "M2 19L12 10L22 19Q21 20 20 20H4Q3 20 2 19Z"),
    (SKY, "M1 6H23V8L13.5 15Q12 16 10.5 15L1 8Z"),
    (
        PAPER,
        "M1 6Q1.5 4 4 4H20Q22.5 4 23 6L13.5 13Q12 14 10.5 13Z",
    ),
];
const CHAT: &[Layer] = &[
    (
        SHADE,
        "M7 12Q7 9 10 9H20Q23 9 23 12V18Q23 21 20 21V23L15 21H10Q7 21 7 18Z",
    ),
    (
        [172, 248, 219, 255],
        "M7 11Q7 8 10 8H20Q23 8 23 11V17Q23 20 20 20V22L15 20H10Q7 20 7 17Z",
    ),
    (
        SHADE,
        "M1 8Q1 4 5 4H15Q19 4 19 8V14Q19 18 15 18H9L4 21V18Q1 17 1 14Z",
    ),
    (
        PAPER,
        "M1 6Q1 2 5 2H15Q19 2 19 6V12Q19 16 15 16H9L4 19V16Q1 15 1 12Z",
    ),
    ([19, 144, 91, 255], "M5 7H15V8.7H5ZM5 10.5H12V12.2H5Z"),
];
const FOLDER: &[Layer] = &[
    (
        INK,
        "M1 6Q1 3 4 3H9L12 6H20Q23 6 23 9V18Q23 21 20 21H4Q1 21 1 18Z",
    ),
    (FOLD, "M4 9Q4 7 6 7H18Q20 7 20 9V15H4Z"),
    (
        SHADE,
        "M1 12Q1 10 3 10H21Q23 10 23 12V19Q23 22 20 22H4Q1 22 1 19Z",
    ),
    (
        PAPER,
        "M1 12Q1 10 3 10H21Q23 10 23 12V18Q23 21 20 21H4Q1 21 1 18Z",
    ),
    (FOLD, "M1 18L23 13V18Q23 21 20 21H4Q1 21 1 18Z"),
];

fn layers(icon: &str) -> &'static [Layer] {
    match icon {
        "layout-grid" => LAUNCHER,
        "file-text" | "notebook" => NOTES,
        "mail" => MAIL,
        "message-square" | "messages-square" => CHAT,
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
    let mark = layers(icon.name());
    if mark.is_empty() {
        return false;
    }
    static PATHS: [OnceLock<Vec<BezPath>>; Icon::ALL.len()] =
        [const { OnceLock::new() }; Icon::ALL.len()];
    let paths =
        PATHS[icon as usize].get_or_init(|| mark.iter().map(|(_, d)| path_from_d(d)).collect());
    let scale = surface(rect).rect().width() / 32.0;
    let center = rect.center();
    let local = transform
        .pre_translate(center.to_vec2())
        .pre_scale(scale)
        .pre_translate((-12., -12.).into());
    for (([r, g, b, a], _), path) in mark.iter().zip(paths) {
        scene.fill(
            Fill::NonZero,
            local,
            Color::from_rgba8(*r, *g, *b, *a),
            None,
            path,
        );
    }
    true
}

/// The button still supplies its accessible name and its high-contrast glyph.
pub fn write_svg(out: &mut String, icon: Icon) {
    let mark = layers(icon.name());
    if mark.is_empty() {
        return;
    }
    out.push_str(r#"<svg class="tile-mark" viewBox="0 0 24 24" aria-hidden="true">"#);
    for ([r, g, b, a], d) in mark {
        let _ = write!(
            out,
            "<path fill=\"#{r:02x}{g:02x}{b:02x}{a:02x}\" d=\"{d}\"/>"
        );
    }
    out.push_str("</svg>");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_and_web_have_the_same_marks_and_leave_other_apps_their_glyph() {
        let mut scene = Scene::new();
        for icon in [
            Icon::LayoutGrid,
            Icon::Mail,
            Icon::FileText,
            Icon::Folder,
            Icon::MessageSquare,
            Icon::Settings,
        ] {
            let illustrated = icon != Icon::Settings;
            let mut svg = String::new();
            write_svg(&mut svg, icon);
            assert_eq!(svg.contains("tile-mark"), illustrated);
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
