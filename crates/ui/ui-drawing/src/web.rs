//! Co-located Web (semantic HTML + SVG) renderers for every described component in
//! `tilo-ui-drawing`.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::diff_grid::{DiffGrid, DiffGridProps};
use crate::drawing::{Anchor, Drawing, DrawingProps, Ink, Meaning, Shape, Weight};
use crate::graph_canvas::{GraphCanvas, GraphCanvasProps};
use crate::hex_grid::{HexGrid, HexGridProps};

fn ink_css(ink: Ink) -> &'static str {
    match ink {
        Ink::Accent => "var(--tilo-accent)",
        Ink::Ink => "var(--tilo-text)",
        Ink::Muted => "var(--tilo-text-dim)",
        Ink::Track => "var(--tilo-track, var(--tilo-border))",
        Ink::Success => "var(--tilo-success)",
        Ink::Warning => "var(--tilo-warning)",
        Ink::Danger => "var(--tilo-danger)",
        Ink::Info => "var(--tilo-info)",
        Ink::Base => "var(--tilo-bg, var(--tilo-ground))",
        Ink::Surface => "var(--tilo-surface, var(--tilo-raised))",
        Ink::Sidebar => "var(--tilo-sidebar)",
        Ink::MediaGround => "var(--tilo-media-ground)",
        Ink::MediaInk => "var(--tilo-media-ink)",
        Ink::MediaGuide => "var(--tilo-media-guide)",
        Ink::MediaSheen => "var(--tilo-media-sheen)",
    }
}

fn weight_px(w: Weight) -> f64 {
    match w {
        Weight::Hairline => 1.0,
        Weight::Regular => 2.2,
        Weight::Strong => 4.0,
    }
}

fn anchor_svg(a: Anchor) -> &'static str {
    match a {
        Anchor::Start => "start",
        Anchor::Middle => "middle",
        Anchor::End => "end",
    }
}

impl WebRender for DiffGrid {
    fn render_web(props: DiffGridProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-diff-grid\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        let rows = props.left.len().max(props.right.len());
        let kinds: Vec<char> = props.kinds.chars().collect();
        for i in 0..rows {
            let k = kinds.get(i).copied().unwrap_or(' ');
            let cls = match k {
                '+' => "w-diff-row add",
                '-' => "w-diff-row del",
                '~' => "w-diff-row mod",
                _ => "w-diff-row",
            };
            let l = props.left.get(i).map_or("", String::as_str);
            let r = props.right.get(i).map_or("", String::as_str);
            let _ = write!(
                out,
                "<div class=\"{cls}\"><pre>{}</pre><pre>{}</pre></div>",
                escape(l),
                escape(r)
            );
        }
        out.push_str("</div>");
    }
}

impl WebRender for Drawing {
    fn render_web(props: DrawingProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let h = props.height.unwrap_or(48.0).max(1.0);
        let w = props.width.unwrap_or(h).max(1.0);
        let short = w.min(h);
        // Use the same pace as a native reading. Direct manipulation and
        // meshes need the latest sampled geometry on the very next frame.
        let duration = props.motion.over(ctx.theme().motion()).base();
        let direct = (props.meaning == Meaning::Chart && ctx.has_event("drag"))
            || ["pointer", "drag_at", "pan_at", "pen", "wheel", "pinch"]
                .iter()
                .any(|event| ctx.has_event(event));
        let animate = !duration.is_zero()
            && !direct
            && !props
                .shapes
                .iter()
                .any(|shape| matches!(shape, Shape::Mesh { .. }));
        out.push_str(r#"<div class="w-drawing""#);
        if props.meaning == Meaning::Chart {
            out.push_str(" data-chart");
        }
        if props.meaning == Meaning::Decoration {
            out.push_str(r#" aria-hidden="true""#);
        } else {
            out.push_str(r#" role="img""#);
        }
        out.push_str(r#" style=""#);
        if animate {
            let _ = write!(out, "--reading-time:{}ms;", duration.as_millis());
        }
        if props.width.is_some() {
            let _ = write!(out, "width:{w}px;height:{h}px;flex:none;");
        }
        if props.enabled
            && let Some(cursor) = props.cursor
        {
            use tilo_ui_base::widget::Cursor;
            let css = match cursor {
                Cursor::Default => "default",
                Cursor::Grab => "grab",
                Cursor::Grabbing => "grabbing",
                Cursor::Pointer => "pointer",
                Cursor::Move => "move",
                Cursor::Text => "text",
                Cursor::NotAllowed => "not-allowed",
                Cursor::Crosshair => "crosshair",
                Cursor::ResizeHorizontal => "ew-resize",
                Cursor::ResizeVertical => "ns-resize",
            };
            let _ = write!(out, "cursor:{css}");
        }
        out.push('"');
        if animate {
            out.push_str(" data-reading");
        }
        if ctx.has_event("hover") {
            out.push_str(" data-hover");
        }
        if props.enabled {
            for event in [
                "drag_start",
                "drag",
                "drag_end",
                "drag_cancel",
                "press_at",
                "drag_at",
                "release_at",
            ] {
                if ctx.has_event(event) {
                    let _ = write!(out, " data-{}", event.replace('_', "-"));
                }
            }
        }
        ctx.write_key_attr(out);
        if let Some(theme) = props.theme.as_deref() {
            let lower = theme.to_ascii_lowercase();
            if lower.contains("light") {
                out.push_str(" data-theme=\"light\"");
            } else if lower.contains("dark") {
                out.push_str(" data-theme=\"dark\"");
            }
        }
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        if props.enabled && ctx.has_event("press") {
            ctx.write_event_attrs("press", out);
        }
        let _ = write!(
            out,
            "><svg class=\"w-drawing-svg\" viewBox=\"0 0 {w:.1} {h:.1}\" width=\"100%\" style=\"max-width:{w:.0}px;aspect-ratio:{w:.1}/{h:.1}\">"
        );
        for (idx, shape) in props.shapes.iter().enumerate() {
            match shape {
                Shape::Rect {
                    x,
                    y,
                    w: rw,
                    h: rh,
                    round,
                    fill,
                    stroke,
                    weight,
                } => {
                    let rx = (rw * w).min(rh * h) * round.clamp(0.0, 0.5);
                    let fill_css = fill.map_or("none", ink_css);
                    let stroke_css = stroke.map_or("none", ink_css);
                    let sw = weight_px(*weight);
                    let _ = write!(
                        out,
                        "<rect data-idx=\"{idx}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{rx:.1}\" fill=\"{fill_css}\" stroke=\"{stroke_css}\" stroke-width=\"{sw:.1}\"/>",
                        x * w,
                        y * h,
                        rw * w,
                        rh * h
                    );
                }
                Shape::Ellipse {
                    cx,
                    cy,
                    rx,
                    ry,
                    fill,
                    stroke,
                    weight,
                } => {
                    let fill_css = fill.map_or("none", ink_css);
                    let stroke_css = stroke.map_or("none", ink_css);
                    let sw = weight_px(*weight);
                    let _ = write!(
                        out,
                        "<ellipse data-idx=\"{idx}\" cx=\"{:.1}\" cy=\"{:.1}\" rx=\"{:.1}\" ry=\"{:.1}\" fill=\"{fill_css}\" stroke=\"{stroke_css}\" stroke-width=\"{sw:.1}\"/>",
                        cx * w,
                        cy * h,
                        rx * w,
                        ry * h
                    );
                }
                Shape::Arc {
                    cx,
                    cy,
                    radius,
                    from,
                    to,
                    stroke,
                    weight,
                } => {
                    let r = radius * short;
                    let cpx = cx * w;
                    let cpy = cy * h;
                    // One SVG arc with equal endpoints draws nothing. Keep
                    // the same two segments throughout a reading, including
                    // across half a turn, so CSS can interpolate the path.
                    let sweep = (to - from).clamp(-1.0, 1.0);
                    let forward = u8::from(sweep >= 0.0);
                    let at = |turn: f64| {
                        let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
                        (cpx + r * sin, cpy - r * cos)
                    };
                    let (x0, y0) = at(*from);
                    let (xm, ym) = at(from + sweep / 2.0);
                    let (x1, y1) = at(from + sweep);
                    let _ = write!(
                        out,
                        "<path data-idx=\"{idx}\" d=\"M{x0:.1} {y0:.1} A{r:.1} {r:.1} 0 0 {forward} {xm:.1} {ym:.1} A{r:.1} {r:.1} 0 0 {forward} {x1:.1} {y1:.1}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.1}\" stroke-linecap=\"round\"/>",
                        ink_css(*stroke),
                        weight_px(*weight)
                    );
                }
                Shape::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    stroke,
                    weight,
                } => {
                    let _ = write!(
                        out,
                        "<path data-idx=\"{idx}\" d=\"M{:.1} {:.1} L{:.1} {:.1}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.1}\" stroke-linecap=\"round\"/>",
                        x1 * w,
                        y1 * h,
                        x2 * w,
                        y2 * h,
                        ink_css(*stroke),
                        weight_px(*weight)
                    );
                }
                Shape::Path {
                    points,
                    closed,
                    fill,
                    stroke,
                    weight,
                    wash,
                    shade,
                    ..
                } => {
                    if points.len() < 4 {
                        continue;
                    }
                    let mut path_data = String::new();
                    for (i, pair) in points.chunks_exact(2).enumerate() {
                        let cmd = if i == 0 { "M" } else { "L" };
                        let _ = write!(path_data, "{cmd}{:.1} {:.1} ", pair[0] * w, pair[1] * h);
                    }
                    if *closed {
                        path_data.push('Z');
                    }
                    let fill_css = fill.map_or("none", ink_css);
                    let stroke_css = stroke.map_or("none", ink_css);
                    let sw = weight_px(*weight);
                    let fo = if *wash {
                        0.18
                    } else if let Some(sh) = shade {
                        sh.clamp(0.15, 1.0)
                    } else {
                        1.0
                    };
                    let _ = write!(
                        out,
                        "<path data-idx=\"{idx}\" d=\"{}\" fill=\"{fill_css}\" fill-opacity=\"{fo:.2}\" stroke=\"{stroke_css}\" stroke-width=\"{sw:.1}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                        path_data.trim_end()
                    );
                }
                Shape::Text {
                    x,
                    y,
                    text,
                    ink,
                    anchor,
                    strong,
                    ..
                } => {
                    let fw = if *strong { "600" } else { "400" };
                    let _ = write!(
                        out,
                        "<text data-idx=\"{idx}\" x=\"{:.1}\" y=\"{:.1}\" fill=\"{}\" text-anchor=\"{}\" dominant-baseline=\"central\" font-size=\"12\" font-weight=\"{fw}\">{}</text>",
                        x * w,
                        y * h,
                        ink_css(*ink),
                        anchor_svg(*anchor),
                        escape(text)
                    );
                }
                Shape::Area {
                    x,
                    y,
                    w: rw,
                    h: rh,
                    round,
                    colour,
                    stroke_colour,
                    stroke_width,
                } => {
                    let rx = (rw * w).min(rh * h) * round.clamp(0.0, 0.5);
                    let f = if colour.is_empty() {
                        "none"
                    } else {
                        colour.as_str()
                    };
                    let s = if stroke_colour.is_empty() {
                        "none"
                    } else {
                        stroke_colour.as_str()
                    };
                    let sw = (stroke_width * short).max(0.0);
                    let _ = write!(
                        out,
                        "<rect data-idx=\"{idx}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" rx=\"{rx:.1}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{sw:.1}\"/>",
                        x * w,
                        y * h,
                        rw * w,
                        rh * h,
                        escape(f),
                        escape(s)
                    );
                }
                Shape::Oval {
                    cx,
                    cy,
                    rx,
                    ry,
                    colour,
                    stroke_colour,
                    stroke_width,
                } => {
                    let f = if colour.is_empty() {
                        "none"
                    } else {
                        colour.as_str()
                    };
                    let s = if stroke_colour.is_empty() {
                        "none"
                    } else {
                        stroke_colour.as_str()
                    };
                    let sw = (stroke_width * short).max(0.0);
                    let _ = write!(
                        out,
                        "<ellipse data-idx=\"{idx}\" cx=\"{:.1}\" cy=\"{:.1}\" rx=\"{:.1}\" ry=\"{:.1}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{sw:.1}\"/>",
                        cx * w,
                        cy * h,
                        rx * w,
                        ry * h,
                        escape(f),
                        escape(s)
                    );
                }
                Shape::Stroke {
                    points,
                    colour,
                    width,
                } => {
                    if points.len() < 4 {
                        continue;
                    }
                    let mut d = String::new();
                    for (i, pair) in points.chunks_exact(2).enumerate() {
                        let cmd = if i == 0 { "M" } else { "L" };
                        let _ = write!(d, "{cmd}{:.1} {:.1} ", pair[0] * w, pair[1] * h);
                    }
                    let sw = (width * short).max(1.0);
                    let _ = write!(
                        out,
                        "<path data-idx=\"{idx}\" d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{sw:.1}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                        d.trim_end(),
                        escape(colour)
                    );
                }
                Shape::Label {
                    x,
                    y,
                    text,
                    colour,
                    size,
                    anchor,
                    strong,
                    italic,
                    ..
                } => {
                    let fs = (size * h).clamp(8.0, 96.0);
                    let fw = if *strong { "600" } else { "400" };
                    let fi = if *italic {
                        " font-style=\"italic\""
                    } else {
                        ""
                    };
                    let c = if colour.is_empty() {
                        "var(--ink)"
                    } else {
                        colour.as_str()
                    };
                    let _ = write!(
                        out,
                        "<text data-idx=\"{idx}\" x=\"{:.1}\" y=\"{:.1}\" fill=\"{}\" text-anchor=\"{}\" dominant-baseline=\"central\" font-size=\"{fs:.1}\" font-weight=\"{fw}\"{fi}>{}</text>",
                        x * w,
                        y * h,
                        escape(c),
                        anchor_svg(*anchor),
                        escape(text)
                    );
                }
                Shape::Picture {
                    x,
                    y,
                    w: pw,
                    h: ph,
                    src,
                } => {
                    if src.starts_with("http")
                        || src.starts_with("data:image/")
                        || src.starts_with('/')
                    {
                        let _ = write!(
                            out,
                            "<image data-idx=\"{idx}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" href=\"{}\" preserveAspectRatio=\"xMidYMid slice\"/>",
                            x * w,
                            y * h,
                            pw * w,
                            ph * h,
                            escape(src)
                        );
                    }
                }
                Shape::Mesh { cells, fill } => {
                    let f = ink_css(*fill);
                    for cell in cells.chunks_exact(9) {
                        let op = cell[8].clamp(0.15, 1.0);
                        let _ = write!(
                            out,
                            "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"{f}\" fill-opacity=\"{op:.2}\" stroke=\"var(--bg)\" stroke-opacity=\"0.15\" stroke-width=\"0.5\"/>",
                            cell[0] * w,
                            cell[1] * h,
                            cell[2] * w,
                            cell[3] * h,
                            cell[4] * w,
                            cell[5] * h,
                            cell[6] * w,
                            cell[7] * h
                        );
                    }
                }
            }
        }
        out.push_str("</svg></div>");
    }
}

impl WebRender for GraphCanvas {
    fn render_web(props: GraphCanvasProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let cols = usize::try_from(props.columns.unwrap_or(3).max(1)).unwrap_or(1);
        let col_w = props.column_width.unwrap_or(200.0).max(100.0);
        out.push_str("<div class=\"w-graph-canvas\"");
        ctx.write_key_attr(out);
        out.push('>');
        if let Some(t) = props.title.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<div class=\"w-chart-title\">{}</div>", escape(t));
        }
        let mut coords: std::collections::BTreeMap<&str, (f64, f64)> =
            std::collections::BTreeMap::new();
        for (i, node) in props.nodes.iter().enumerate() {
            #[allow(
                clippy::cast_precision_loss,
                reason = "graph node grid layout coordinates"
            )]
            let (col_idx, row_idx) = ((i % cols) as f64, (i / cols) as f64);
            let nx = node.x.unwrap_or(col_idx * (col_w + 40.0) + 20.0);
            let ny = node.y.unwrap_or(row_idx * 100.0 + 20.0);
            coords.insert(node.id.as_str(), (nx, ny));
        }
        out.push_str("<div class=\"w-graph-stage\">");
        if !props.connections.is_empty() {
            out.push_str("<svg class=\"w-graph-edges\" aria-hidden=\"true\">");
            for conn in &props.connections {
                if let (Some(&(x1, y1)), Some(&(x2, y2))) =
                    (coords.get(conn.from.as_str()), coords.get(conn.to.as_str()))
                {
                    let sx = x1 + col_w * 0.5;
                    let sy = y1 + 28.0;
                    let tx = x2 + col_w * 0.5;
                    let ty = y2 + 28.0;
                    let mx = (sx + tx) * 0.5;
                    let _ = write!(
                        out,
                        "<path d=\"M{sx:.1} {sy:.1} C{mx:.1} {sy:.1}, {mx:.1} {ty:.1}, {tx:.1} {ty:.1}\" fill=\"none\" stroke=\"var(--accent)\" stroke-opacity=\"0.6\" stroke-width=\"2\"/>"
                    );
                }
            }
            out.push_str("</svg>");
        }
        for node in &props.nodes {
            let (nx, ny) = coords.get(node.id.as_str()).copied().unwrap_or((0.0, 0.0));
            let _ = write!(
                out,
                "<div class=\"w-graph-node\" style=\"left:{nx:.0}px;top:{ny:.0}px;width:{col_w:.0}px\" data-k=\"{}\">{}</div>",
                escape(&node.id),
                escape(&node.id)
            );
        }
        out.push_str("</div></div>");
    }
}

impl WebRender for HexGrid {
    fn render_web(props: HexGridProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-hex-grid\"");
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push_str("><pre class=\"w-code-pre\"><code>");
        for (i, row) in props.rows.iter().take(64).enumerate() {
            let _ = writeln!(out, "{:08x}  {}", i * 16, escape(row));
        }
        out.push_str("</code></pre></div>");
    }
}
