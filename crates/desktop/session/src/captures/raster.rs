//! The markup editor's picture: the marks a person drew, rasterised onto the screenshot.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "picture pixels and a width in pixels, far from the integers' limits"
)]
//!
//! The editor is the capture studio's tilo view (`apps/tl/captures`), and its marks are its
//! record. This is the one part that stays here: turning the marks and the picture into the
//! pixels a file or the clipboard keeps, for a screenshot whose plot is laid out in the
//! picture's own pixels.

use std::sync::Arc;

use ui::vello::kurbo::Point;

/// How a mark is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tool {
    Pen,
    Highlighter,
    Arrow,
    Rectangle,
    Redact,
}

impl Tool {
    /// The tool a stroke's record names, or none for a word no tool has.
    pub(crate) fn of(tool: &str) -> Option<Self> {
        Some(match tool.trim().to_ascii_lowercase().as_str() {
            "" | "pen" => Self::Pen,
            "highlighter" => Self::Highlighter,
            "arrow" => Self::Arrow,
            "rectangle" => Self::Rectangle,
            "redact" => Self::Redact,
            _ => return None,
        })
    }
}

/// One mark, in the picture's own pixels.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stroke {
    pub tool: Tool,
    pub colour: [u8; 4],
    pub width_px: f64,
    pub points: Vec<Point>,
}

/// The picture with its marks on it, as a file or the clipboard keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MarkupExport {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// `original` with every stroke drawn on it, in the picture's own pixels.
pub(crate) fn flatten(
    original: &[u8],
    width: u32,
    height: u32,
    strokes: &[Stroke],
) -> MarkupExport {
    let mut rgba = original.to_vec();
    for stroke in strokes {
        raster_stroke(&mut rgba, width, height, stroke);
    }
    MarkupExport {
        width,
        height,
        rgba: Arc::from(rgba),
    }
}

/// The stroke an action names, in the picture's own pixels: its shape, ink, width and points.
/// The tool's own colour and width stand where the action names none, as the toolbar has them.
pub(crate) fn stroke_of(
    shape: Option<&str>,
    color: Option<&str>,
    width: Option<f32>,
    points: Option<&[String]>,
) -> Option<Stroke> {
    let tool = Tool::of(shape?)?;
    let points: Vec<Point> = points
        .unwrap_or_default()
        .iter()
        .filter_map(|point| point_of(point))
        .collect();
    if points.is_empty() {
        return None;
    }
    let (width_px, alpha) = match tool {
        Tool::Highlighter => (18.0, 92),
        Tool::Redact => (0.0, 255),
        Tool::Pen | Tool::Arrow | Tool::Rectangle => (4.0, 255),
    };
    let mut ink = match tool {
        // What a redaction covers with: the tool picks its own ink.
        Tool::Redact => [18, 18, 22, 255],
        _ => color.and_then(ink_of).unwrap_or([244, 84, 92, 255]),
    };
    ink[3] = alpha;
    Some(Stroke {
        tool,
        colour: ink,
        width_px: width
            .filter(|width| width.is_finite() && *width >= 0.0)
            .map_or(width_px, f64::from),
        points,
    })
}

/// The ink a record names, as `#rrggbb` or `#rrggbbaa`.
pub(crate) fn ink_of(ink: &str) -> Option<[u8; 4]> {
    let hex = ink.trim().strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |range: std::ops::Range<usize>| u8::from_str_radix(hex.get(range)?, 16).ok();
    Some([
        byte(0..2)?,
        byte(2..4)?,
        byte(4..6)?,
        if hex.len() == 8 { byte(6..8)? } else { 255 },
    ])
}

/// One of an action's points, as `x,y` in the picture's own pixels.
fn point_of(point: &str) -> Option<Point> {
    let (x, y) = point.split_once(',')?;
    Some(Point::new(x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Draw `stroke` into `rgba`: a stamp of its ink along every segment, or the box a redaction
/// covers.
fn raster_stroke(rgba: &mut [u8], width: u32, height: u32, stroke: &Stroke) {
    if stroke.points.is_empty() || width == 0 || height == 0 {
        return;
    }
    if stroke.tool == Tool::Redact {
        if stroke.points.len() < 2 {
            return;
        }
        let start = stroke.points[0];
        let end = *stroke.points.last().unwrap_or(&start);
        let min_x = start.x.min(end.x).floor().clamp(0.0, f64::from(width)) as u32;
        let max_x = (start.x.max(end.x).ceil().max(0.0) as u32)
            .saturating_add(1)
            .min(width);
        let min_y = start.y.min(end.y).floor().clamp(0.0, f64::from(height)) as u32;
        let max_y = (start.y.max(end.y).ceil().max(0.0) as u32)
            .saturating_add(1)
            .min(height);
        for y in min_y..max_y {
            for x in min_x..max_x {
                let i = (y as usize * width as usize + x as usize) * 4;
                rgba[i..i + 4].copy_from_slice(&stroke.colour);
                rgba[i + 3] = 255;
            }
        }
        return;
    }
    let radius = stroke.width_px / 2.0;
    let mut stamp = |center: Point| {
        let min_x = (center.x - radius).floor().max(0.0) as u32;
        let max_x = (center.x + radius).ceil().min(f64::from(width - 1)) as u32;
        let min_y = (center.y - radius).floor().max(0.0) as u32;
        let max_y = (center.y + radius).ceil().min(f64::from(height - 1)) as u32;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let dx = f64::from(x) + 0.5 - center.x;
                let dy = f64::from(y) + 0.5 - center.y;
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
                let i = (y as usize * width as usize + x as usize) * 4;
                let a = f32::from(stroke.colour[3]) / 255.0;
                for channel in 0..3 {
                    rgba[i + channel] = (f32::from(stroke.colour[channel]) * a
                        + f32::from(rgba[i + channel]) * (1.0 - a))
                        .round() as u8;
                }
                rgba[i + 3] = 255;
            }
        }
    };
    stamp(stroke.points[0]);
    let segments: Vec<(Point, Point)> = if stroke.tool == Tool::Arrow && stroke.points.len() > 1 {
        let start = stroke.points[0];
        let end = *stroke.points.last().unwrap_or(&start);
        let mut segments = vec![(start, end)];
        if let Some((left, right)) = arrow_head(start, end, stroke.width_px) {
            segments.extend([(left, end), (end, right)]);
        }
        segments
    } else if stroke.tool == Tool::Rectangle && stroke.points.len() > 1 {
        let points = rectangle_points(
            stroke.points[0],
            *stroke.points.last().unwrap_or(&stroke.points[0]),
        );
        vec![
            (points[0], points[1]),
            (points[1], points[2]),
            (points[2], points[3]),
            (points[3], points[0]),
        ]
    } else {
        stroke
            .points
            .windows(2)
            .map(|pair| (pair[0], pair[1]))
            .collect()
    };
    for (a, b) in segments {
        let distance = a.distance(b);
        let steps = (distance / radius.max(0.75)).ceil().max(1.0) as u32;
        for step in 1..=steps {
            let t = f64::from(step) / f64::from(steps);
            stamp(Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
        }
    }
}

/// The two ends of an arrow's head, or none for a distance too short to point.
fn arrow_head(start: Point, end: Point, width_px: f64) -> Option<(Point, Point)> {
    let delta = end - start;
    let distance = delta.hypot();
    if distance < 0.5 {
        return None;
    }
    let unit = delta / distance;
    let perpendicular = ui::vello::kurbo::Vec2::new(-unit.y, unit.x);
    let length = (14.0 + width_px * 1.5).min(distance * 0.45);
    let base = end - unit * length;
    let spread = perpendicular * (length * 0.52);
    Some((base + spread, base - spread))
}

/// The four corners of the box between `start` and `end`, clockwise from its top left.
fn rectangle_points(start: Point, end: Point) -> [Point; 4] {
    let x0 = start.x.min(end.x);
    let x1 = start.x.max(end.x);
    let y0 = start.y.min(end.y);
    let y1 = start.y.max(end.y);
    [
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ]
}
