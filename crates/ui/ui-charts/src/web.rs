//! Co-located Web (semantic HTML + crisp SVG) renderers for all 19 described charts and stat
//! components in `tilo-ui-charts`.
//!
//! Auto-discovered by `tilo-component-scan` alongside Native (`impl Described for W`), consuming
//! the exact same typed `*Props` structs.

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;
use tilo_ui_base::widget::Tone;

use crate::candlestick_chart::{CandlestickChart, CandlestickChartProps};
use crate::cartesian_plot::{CartesianPlot, CartesianPlotProps};
use crate::category_chart::{BarChartProps, CategoryChart, CategoryLayout};
use crate::chart::{Chart, ChartProps, Sparkline, TrendFill, TrendRange, TrendStyle, trend_path};
use crate::distribution_chart::{DistributionChart, DistributionChartProps};
use crate::funnel_chart::{FunnelChart, FunnelChartProps};
use crate::heatmap::{Heatmap, HeatmapProps};
use crate::histogram::{HistogramChart, HistogramProps};
use crate::pie_chart::{PieChart, PieChartProps};
use crate::polar_area_chart::{PolarAreaChart, PolarAreaChartProps};
use crate::radar_chart::{RadarChart, RadarChartProps};
use crate::range_chart::{RangeChart, RangeChartProps};
use crate::{
    ChordChart, ChordChartProps, SankeyChart, SankeyChartProps, StatGroup, StatGroupProps,
    StatTile, StatTileProps, SunburstChart, SunburstChartProps, Treemap, TreemapProps, Trend,
};

fn chart_wrap_open(cls: &str, title: Option<&str>, ctx: &WebRenderCtx<'_>, out: &mut String) {
    chart_wrap_with_label(cls, title, None, ctx, out);
}

fn chart_wrap_with_label(
    cls: &str,
    title: Option<&str>,
    fallback: Option<&str>,
    ctx: &WebRenderCtx<'_>,
    out: &mut String,
) {
    let _ = write!(out, "<div class=\"w-chart {cls}\" role=\"img\"");
    ctx.write_key_attr(out);
    if let Some(t) = title.filter(|s| !s.is_empty()).or(fallback) {
        let _ = write!(out, " aria-label=\"{}\"", escape(t));
    }
    out.push('>');
    if let Some(t) = title.filter(|s| !s.is_empty()) {
        let _ = write!(out, "<div class=\"w-chart-title\">{}</div>", escape(t));
    }
}

fn chart_empty(msg: Option<&str>, out: &mut String) {
    let text = msg.filter(|s| !s.is_empty()).unwrap_or("Nothing to show");
    let _ = write!(
        out,
        "<div class=\"w-chart-empty\">{}</div></div>",
        escape(text)
    );
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{:.0}", v)
    } else {
        format!("{v:.1}")
    }
}

fn sparkline_svg(
    samples: &[f64],
    max_override: Option<f64>,
    style: TrendStyle,
    color: &str,
    out: &mut String,
) {
    use vello::kurbo::{PathEl, Rect};
    let range = TrendRange::samples(samples, max_override);
    let dot = style.leading_dot.unwrap_or_default().clamp(0.0, 12.0);
    let pad = dot.max(3.0);
    let plot = Rect::new(dot, pad, 120.0 - dot, 32.0 - pad);
    let points = Sparkline::points(plot, samples, range);
    let Some(last) = points.last() else { return };
    // Use the native projection and curve. Round only at serialization,
    // keeping large histories small enough for frequently updated views.
    let mut line = String::new();
    for segment in trend_path(&points, style.curve).elements() {
        match segment {
            PathEl::MoveTo(p) => {
                let _ = write!(line, "M{:.1} {:.1}", p.x, p.y);
            }
            PathEl::LineTo(p) => {
                let _ = write!(line, "L{:.1} {:.1}", p.x, p.y);
            }
            PathEl::CurveTo(a, b, p) => {
                let _ = write!(
                    line,
                    "C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
                    a.x, a.y, b.x, b.y, p.x, p.y
                );
            }
            PathEl::QuadTo(a, p) => {
                let _ = write!(line, "Q{:.1} {:.1} {:.1} {:.1}", a.x, a.y, p.x, p.y);
            }
            PathEl::ClosePath => line.push('Z'),
        }
    }
    out.push_str(r#"<svg class="w-sparkline" viewBox="0 0 120 32" preserveAspectRatio="none" aria-hidden="true">"#);
    if style.fill != TrendFill::None && samples.len() > 1 {
        let _ = write!(
            out,
            r#"<path d="{line}V32H{dot:.1}Z" fill="{color}" fill-opacity="0.14"/>"#
        );
    }
    let width = style.line_width;
    let _ = write!(
        out,
        r#"<path d="{line}" fill="none" stroke="{color}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    if dot > 0.0 {
        // Round line caps stay circular even on a wide, shallow SVG.
        let _ = write!(
            out,
            r#"<path d="M{:.1} {:.1}h0" stroke="{color}" stroke-width="{}" stroke-linecap="round"/>"#,
            last.x,
            last.y,
            dot * 2.0
        );
    }
    out.push_str("</svg>");
}

// ── Sparkline ───────────────────────────────────────────────────────────────

impl WebRender for Sparkline {
    fn render_web(
        props: <Self as tilo_ui_base::component::Described>::Props,
        ctx: &mut WebRenderCtx<'_>,
        out: &mut String,
    ) {
        let color = match props.tone {
            Some(Tone::Success) => "var(--tilo-success)",
            Some(Tone::Warning) => "var(--tilo-warning)",
            Some(Tone::Danger) => "var(--tilo-danger, #ef4444)",
            Some(Tone::Info) => "var(--tilo-info)",
            _ => "var(--tilo-accent)",
        };
        out.push_str("<div class=\"w-sparkline-wrap\" role=\"img\"");
        if props.expanded {
            out.push_str(" data-expanded");
        }
        ctx.write_key_attr(out);
        if let Some(l) = props.label.as_deref() {
            let _ = write!(out, " aria-label=\"{}\"", escape(l));
        }
        out.push('>');
        sparkline_svg(
            &props.samples,
            props.max,
            TrendStyle::inline(
                props.filled.unwrap_or(true),
                props.smooth,
                props.leading_dot,
            ),
            color,
            out,
        );
        out.push_str("</div>");
    }
}

// ── StatTile & StatGroup ────────────────────────────────────────────────────

fn render_stat_tile_props(props: &StatTileProps, ctx: &WebRenderCtx<'_>, out: &mut String) {
    let hero = if props.hero { " hero" } else { "" };
    let sel = if props.selected { " selected" } else { "" };
    let interactive = ctx.has_event("activate") || !props.activate.is_none();
    let tag = if interactive { "button" } else { "div" };
    let _ = write!(out, "<{tag}");
    if interactive {
        out.push_str(" type=\"button\"");
    }
    let _ = write!(out, " class=\"w-stat-tile{hero}{sel}\"");
    if props.key.is_empty() {
        ctx.write_key_attr(out);
    } else {
        let _ = write!(out, " data-k=\"{}\"", escape(&props.key));
    }
    if interactive {
        ctx.write_event_attrs("activate", out);
    }
    out.push('>');
    let _ = write!(
        out,
        "<div class=\"w-stat-label\">{}</div>",
        escape(&props.label)
    );
    out.push_str("<div class=\"w-stat-val-row\">");
    let _ = write!(
        out,
        "<span class=\"w-stat-val\">{}</span>",
        escape(&props.value)
    );
    if let Some(unit) = props.unit.as_deref().filter(|s| !s.is_empty()) {
        let _ = write!(out, "<span class=\"w-stat-unit\">{}</span>", escape(unit));
    }
    if let Some(change) = props.change.as_deref().filter(|s| !s.is_empty()) {
        let trend_cls = match props.trend {
            Some(Trend::Up) => " trend-up",
            Some(Trend::Down) => " trend-down",
            Some(Trend::Flat) | None => "",
        };
        let _ = write!(
            out,
            "<span class=\"w-stat-change{trend_cls}\">{}</span>",
            escape(change)
        );
    }
    out.push_str("</div>");
    if let Some(note) = props.note.as_deref().filter(|s| !s.is_empty()) {
        let _ = write!(out, "<div class=\"w-stat-note\">{}</div>", escape(note));
    }
    if !props.samples.is_empty() {
        sparkline_svg(
            &props.samples,
            None,
            TrendStyle::READING,
            "var(--tilo-accent)",
            out,
        );
    }
    let _ = write!(out, "</{tag}>");
}

impl WebRender for StatTile {
    fn render_web(props: StatTileProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        render_stat_tile_props(&props, ctx, out);
    }
}

impl WebRender for StatGroup {
    fn render_web(props: StatGroupProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        out.push_str("<div class=\"w-stat-group\"");
        ctx.write_key_attr(out);
        out.push('>');
        if ctx.has_part("tiles") || ctx.has_part("") {
            ctx.render_part("tiles", out);
        } else {
            for tile in &props.tiles {
                render_stat_tile_props(tile, ctx, out);
            }
        }
        out.push_str("</div>");
    }
}

// ── PieChart ────────────────────────────────────────────────────────────────

impl WebRender for PieChart {
    fn render_web(props: PieChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_with_label(
            "w-pie-chart",
            props.title.as_deref(),
            props.total.as_deref(),
            ctx,
            out,
        );
        let positive: Vec<_> = props
            .slices
            .iter()
            .enumerate()
            .filter(|(_, s)| s.value.is_finite() && s.value > 0.0)
            .collect();
        let sum: f64 = positive.iter().map(|(_, s)| s.value).sum();
        if positive.is_empty() || sum <= 0.0 {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        out.push_str("<div class=\"w-pie-body\">");
        out.push_str(
            "<svg class=\"w-pie-svg\" viewBox=\"0 0 180 180\" width=\"160\" height=\"160\">",
        );
        let cx = 90.0_f64;
        let cy = 90.0_f64;
        let r_out = 76.0_f64;
        let r_in = if props.ring { 48.0 } else { 0.0 };
        let mut angle = -std::f64::consts::FRAC_PI_2;
        let value = |slice: &crate::pie_chart::PiePart| {
            let size = if slice.display.is_empty() {
                format!(
                    "{}{}",
                    fmt_num(slice.value),
                    props.unit.as_deref().unwrap_or("")
                )
            } else {
                slice.display.clone()
            };
            escape(&format!(
                "{size} ({})",
                crate::pie_chart::share_text(slice.value, sum)
            ))
        };
        for &(i, slice) in &positive {
            let sweep = (slice.value / sum) * std::f64::consts::TAU;
            let color = ctx.chart_color(i);
            let _ = write!(
                out,
                "<g><title>{} {}</title>",
                escape(&slice.label),
                value(slice)
            );
            if positive.len() == 1 {
                let _ = write!(
                    out,
                    "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r_out}\" fill=\"{color}\"/>"
                );
                if props.ring {
                    let _ = write!(
                        out,
                        "<circle cx=\"{cx}\" cy=\"{cy}\" r=\"{r_in}\" fill=\"var(--tilo-ground)\"/>"
                    );
                }
            } else {
                let a0 = angle;
                let a1 = angle + sweep;
                let large = i32::from(sweep > std::f64::consts::PI);
                let x0 = cx + r_out * a0.cos();
                let y0 = cy + r_out * a0.sin();
                let x1 = cx + r_out * a1.cos();
                let y1 = cy + r_out * a1.sin();
                if props.ring {
                    let ix1 = cx + r_in * a1.cos();
                    let iy1 = cy + r_in * a1.sin();
                    let ix0 = cx + r_in * a0.cos();
                    let iy0 = cy + r_in * a0.sin();
                    let _ = write!(
                        out,
                        "<path d=\"M {x0:.2} {y0:.2} A {r_out} {r_out} 0 {large} 1 {x1:.2} {y1:.2} \
                         L {ix1:.2} {iy1:.2} A {r_in} {r_in} 0 {large} 0 {ix0:.2} {iy0:.2} Z\" fill=\"{color}\"/>"
                    );
                } else {
                    let _ = write!(
                        out,
                        "<path d=\"M {cx} {cy} L {x0:.2} {y0:.2} A {r_out} {r_out} 0 {large} 1 {x1:.2} {y1:.2} Z\" fill=\"{color}\"/>"
                    );
                }
            }
            out.push_str("</g>");
            angle += sweep;
        }
        if props.ring
            && let Some(total) = props.total.as_deref().filter(|s| !s.is_empty())
        {
            let _ = write!(
                out,
                "<text x=\"{cx}\" y=\"{cy}\" text-anchor=\"middle\" dominant-baseline=\"central\" \
                 fill=\"var(--tilo-text)\" font-size=\"13\" font-weight=\"600\">{}</text>",
                escape(total)
            );
        }
        out.push_str("</svg>");
        if props.hide_legend {
            out.push_str("</div></div>");
            return;
        }
        out.push_str("<div class=\"w-chart-legend\">");
        for (i, slice) in positive {
            let color = ctx.chart_color(i);
            let _ = write!(
                out,
                "<div class=\"w-legend-row\"><span class=\"w-legend-swatch\" style=\"background:{color}\"></span>\
                 <span class=\"w-legend-label\">{}</span><span class=\"w-legend-val\">{}</span></div>",
                escape(&slice.label),
                value(slice)
            );
        }
        out.push_str("</div></div></div>");
    }
}

// ── Chart (Line / Area) ─────────────────────────────────────────────────────

impl WebRender for Chart {
    fn render_web(props: ChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-line-chart", props.title.as_deref(), ctx, out);
        if props.series.is_empty() || props.series.iter().all(|s| s.values.is_empty()) {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let w = 440.0_f64;
        let h = props.height.unwrap_or(180.0).clamp(100.0, 360.0);
        let pad_l = 36.0;
        let pad_r = 12.0;
        let pad_t = 12.0;
        let pad_b = 24.0;
        let pw = w - pad_l - pad_r;
        let ph = h - pad_t - pad_b;
        let max_v = props
            .max
            .unwrap_or_else(|| {
                props
                    .series
                    .iter()
                    .flat_map(|s| s.values.iter().copied())
                    .fold(1.0_f64, f64::max)
            })
            .max(1e-6);
        let _ = write!(out, "<svg class=\"w-chart-svg\" viewBox=\"0 0 {w} {h}\">");
        for step in 0..=3 {
            let y = pad_t + ph * (f64::from(step) / 3.0);
            let _ = write!(
                out,
                "<line x1=\"{pad_l}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"var(--tilo-border)\" stroke-dasharray=\"2 3\"/>",
                w - pad_r
            );
        }
        for (si, series) in props.series.iter().enumerate() {
            if series.values.is_empty() {
                continue;
            }
            let color = ctx.chart_color(si);
            let n = series.values.len();
            let mut pts = String::new();
            for (i, &v) in series.values.iter().enumerate() {
                let x = if n > 1 {
                    pad_l + pw * (i as f64 / (n - 1) as f64)
                } else {
                    pad_l + pw / 2.0
                };
                let y = pad_t + ph * (1.0 - (v / max_v).clamp(0.0, 1.0));
                if i > 0 {
                    pts.push(' ');
                }
                let _ = write!(pts, "{x:.1},{y:.1}");
            }
            if props.area && n > 1 {
                let base_y = pad_t + ph;
                let _ = write!(
                    out,
                    "<polygon points=\"{pad_l:.1},{base_y:.1} {pts} {:.1},{base_y:.1}\" fill=\"{color}\" fill-opacity=\"0.15\"/>",
                    pad_l + pw
                );
            }
            let _ = write!(
                out,
                "<polyline points=\"{pts}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
            );
        }
        out.push_str("</svg>");
        if props.series.len() > 1 {
            out.push_str("<div class=\"w-chart-legend inline\">");
            for (i, s) in props.series.iter().enumerate() {
                if !s.label.is_empty() {
                    let _ = write!(
                        out,
                        "<span class=\"w-legend-row\"><span class=\"w-legend-swatch\" style=\"background:{}\"></span>{}</span>",
                        ctx.chart_color(i),
                        escape(&s.label)
                    );
                }
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
}

// ── CategoryChart (BarChart) ────────────────────────────────────────────────

impl WebRender for CategoryChart {
    fn render_web(props: BarChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-bar-chart", props.title.as_deref(), ctx, out);
        if props.bars.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let max_v = props
            .bars
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .fold(1.0_f64, f64::max)
            .max(1e-6);
        let horizontal = matches!(props.layout, Some(CategoryLayout::Percent));
        let unit = props.unit.as_deref().unwrap_or("");
        if horizontal {
            out.push_str("<div class=\"w-hbar-list\">");
            let n = props
                .categories
                .len()
                .max(props.bars.iter().map(|s| s.values.len()).max().unwrap_or(0));
            for ci in 0..n {
                let label = props.categories.get(ci).map(String::as_str).unwrap_or("");
                let val = props
                    .bars
                    .first()
                    .and_then(|s| s.values.get(ci))
                    .copied()
                    .unwrap_or(0.0);
                let pct = (val / max_v * 100.0).clamp(0.0, 100.0);
                let _ = write!(
                    out,
                    "<div class=\"w-hbar-row\"><span class=\"w-hbar-label\">{}</span>\
                     <div class=\"w-hbar-track\"><div class=\"w-hbar-fill\" style=\"width:{pct:.1}%;background:{}\"></div></div>\
                     <span class=\"w-hbar-val\">{}{}</span></div>",
                    escape(label),
                    ctx.chart_color(ci),
                    fmt_num(val),
                    escape(unit)
                );
            }
            out.push_str("</div>");
        } else {
            let n_cats = props
                .categories
                .len()
                .max(props.bars.iter().map(|s| s.values.len()).max().unwrap_or(0))
                .max(1);
            let w = 440.0_f64;
            let h = 180.0_f64;
            let pad_b = 26.0;
            let ph = h - pad_b - 12.0;
            let group_w = (w - 24.0) / n_cats as f64;
            let n_series = props.bars.len().max(1);
            let bar_w = (group_w * 0.72 / n_series as f64).clamp(6.0, 36.0);
            let _ = write!(out, "<svg class=\"w-chart-svg\" viewBox=\"0 0 {w} {h}\">");
            for ci in 0..n_cats {
                let gx = 12.0 + ci as f64 * group_w + (group_w - bar_w * n_series as f64) / 2.0;
                for (si, series) in props.bars.iter().enumerate() {
                    let val = series.values.get(ci).copied().unwrap_or(0.0).max(0.0);
                    let bh = (val / max_v * ph).clamp(1.0, ph);
                    let bx = gx + si as f64 * bar_w;
                    let by = 12.0 + ph - bh;
                    let _ = write!(
                        out,
                        "<rect x=\"{bx:.1}\" y=\"{by:.1}\" width=\"{:.1}\" height=\"{bh:.1}\" rx=\"3\" fill=\"{}\"/>",
                        (bar_w - 2.0).max(2.0),
                        ctx.chart_color(si)
                    );
                }
                if let Some(cat) = props.categories.get(ci) {
                    let lx = 12.0 + ci as f64 * group_w + group_w / 2.0;
                    let _ = write!(
                        out,
                        "<text x=\"{lx:.1}\" y=\"{:.1}\" text-anchor=\"middle\" fill=\"var(--tilo-text-dim)\" font-size=\"10\">{}</text>",
                        h - 6.0,
                        escape(cat)
                    );
                }
            }
            out.push_str("</svg>");
        }
        out.push_str("</div>");
    }
}

// ── CartesianPlot ───────────────────────────────────────────────────────────

impl WebRender for CartesianPlot {
    fn render_web(props: CartesianPlotProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-cartesian-plot", props.title.as_deref(), ctx, out);
        if props.points.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let w = 440.0_f64;
        let h = 200.0_f64;
        let pad = 28.0;
        let pw = w - pad * 2.0;
        let ph = h - pad * 2.0;
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for s in &props.points {
            for &x in &s.x {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
            for &y in &s.y {
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
        let dx = (max_x - min_x).max(1e-6);
        let dy = (max_y - min_y).max(1e-6);
        let _ = write!(out, "<svg class=\"w-chart-svg\" viewBox=\"0 0 {w} {h}\">");
        for (si, s) in props.points.iter().enumerate() {
            let color = ctx.chart_color(si);
            let mut pts = String::new();
            for (&x, &y) in s.x.iter().zip(&s.y) {
                let px = pad + ((x - min_x) / dx) * pw;
                let py = pad + ph - ((y - min_y) / dy) * ph;
                if !pts.is_empty() {
                    pts.push(' ');
                }
                let _ = write!(pts, "{px:.1},{py:.1}");
                let _ = write!(
                    out,
                    "<circle cx=\"{px:.1}\" cy=\"{py:.1}\" r=\"3\" fill=\"{color}\"/>"
                );
            }
            if !pts.is_empty() {
                let _ = write!(
                    out,
                    "<polyline points=\"{pts}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.75\"/>"
                );
            }
        }
        out.push_str("</svg></div>");
    }
}

// ── HistogramChart ──────────────────────────────────────────────────────────

impl WebRender for HistogramChart {
    fn render_web(props: HistogramProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-histogram", props.title.as_deref(), ctx, out);
        if props.samples.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let bins = props.bins.unwrap_or(10).clamp(2, 40) as usize;
        let min_v = props.samples.iter().copied().fold(f64::INFINITY, f64::min);
        let max_v = props
            .samples
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let span = (max_v - min_v).max(1e-6);
        let mut counts = vec![0usize; bins];
        for &v in &props.samples {
            let idx = (((v - min_v) / span) * bins as f64).floor() as usize;
            counts[idx.min(bins - 1)] += 1;
        }
        let max_c = counts.iter().copied().max().unwrap_or(1).max(1) as f64;
        let w = 420.0_f64;
        let h = 160.0_f64;
        let bw = (w - 20.0) / bins as f64;
        let _ = write!(out, "<svg class=\"w-chart-svg\" viewBox=\"0 0 {w} {h}\">");
        for (i, &c) in counts.iter().enumerate() {
            let bh = (c as f64 / max_c) * (h - 20.0);
            let x = 10.0 + i as f64 * bw;
            let y = h - 10.0 - bh;
            let _ = write!(
                out,
                "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{:.1}\" height=\"{bh:.1}\" rx=\"2\" fill=\"var(--tilo-accent)\"/>",
                (bw - 2.0).max(2.0)
            );
        }
        out.push_str("</svg></div>");
    }
}

// ── CandlestickChart ────────────────────────────────────────────────────────

impl WebRender for CandlestickChart {
    fn render_web(props: CandlestickChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-candlestick-chart", props.title.as_deref(), ctx, out);
        if props.candles.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let w = 440.0_f64;
        let h = 180.0_f64;
        let min_p = props
            .candles
            .iter()
            .map(|c| c.low)
            .fold(f64::INFINITY, f64::min);
        let max_p = props
            .candles
            .iter()
            .map(|c| c.high)
            .fold(f64::NEG_INFINITY, f64::max);
        let span = (max_p - min_p).max(1e-6);
        let step = (w - 24.0) / props.candles.len() as f64;
        let y_of = |p: f64| 12.0 + (1.0 - (p - min_p) / span) * (h - 24.0);
        let _ = write!(out, "<svg class=\"w-chart-svg\" viewBox=\"0 0 {w} {h}\">");
        for (i, c) in props.candles.iter().enumerate() {
            let cx = 12.0 + i as f64 * step + step / 2.0;
            let up = c.close >= c.open;
            let color = if up { "#22c55e" } else { "#ef4444" };
            let yh = y_of(c.high);
            let yl = y_of(c.low);
            let y1 = y_of(c.open.max(c.close));
            let y2 = y_of(c.open.min(c.close));
            let bw = (step * 0.6).clamp(3.0, 18.0);
            let _ = write!(
                out,
                "<line x1=\"{cx:.1}\" y1=\"{yh:.1}\" x2=\"{cx:.1}\" y2=\"{yl:.1}\" stroke=\"{color}\" stroke-width=\"1.5\"/>\
                 <rect x=\"{:.1}\" y=\"{y1:.1}\" width=\"{bw:.1}\" height=\"{:.1}\" rx=\"1\" fill=\"{color}\"/>",
                cx - bw / 2.0,
                (y2 - y1).max(2.0)
            );
        }
        out.push_str("</svg></div>");
    }
}

// ── Heatmap ─────────────────────────────────────────────────────────────────

impl WebRender for Heatmap {
    fn render_web(props: HeatmapProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-heatmap", props.title.as_deref(), ctx, out);
        if props.cells.is_empty() {
            chart_empty(None, out);
            return;
        }
        let max_v = props
            .cells
            .iter()
            .map(|c| c.value.abs())
            .fold(1.0_f64, f64::max)
            .max(1e-6);
        let cols = props.columns.len().max(1);
        let _ = write!(
            out,
            "<div class=\"w-heatmap-grid\" style=\"grid-template-columns:repeat({cols}, minmax(18px, 1fr))\">"
        );
        for cell in &props.cells {
            let alpha = (cell.value / max_v).clamp(0.08, 1.0);
            let _ = write!(
                out,
                "<div class=\"w-heatmap-cell\" style=\"opacity:{alpha:.2}\" title=\"{} / {}: {}\"></div>",
                escape(&cell.row),
                escape(&cell.column),
                fmt_num(cell.value)
            );
        }
        out.push_str("</div></div>");
    }
}

// ── FunnelChart ─────────────────────────────────────────────────────────────

impl WebRender for FunnelChart {
    fn render_web(props: FunnelChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-funnel-chart", props.title.as_deref(), ctx, out);
        if props.stages.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let max_v = props
            .stages
            .iter()
            .map(|s| s.value)
            .fold(1.0_f64, f64::max)
            .max(1e-6);
        out.push_str("<div class=\"w-funnel-stages\">");
        for (i, stage) in props.stages.iter().enumerate() {
            let pct = (stage.value / max_v * 100.0).clamp(8.0, 100.0);
            let _ = write!(
                out,
                "<div class=\"w-funnel-row\"><div class=\"w-funnel-bar\" style=\"width:{pct:.1}%;background:{}\">\
                 <span>{}</span><span>{}</span></div></div>",
                ctx.chart_color(i),
                escape(&stage.label),
                fmt_num(stage.value)
            );
        }
        out.push_str("</div></div>");
    }
}

// ── RangeChart ──────────────────────────────────────────────────────────────

impl WebRender for RangeChart {
    fn render_web(props: RangeChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-range-chart", props.title.as_deref(), ctx, out);
        if props.ranges.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let min_v = props
            .ranges
            .iter()
            .map(|r| r.start)
            .fold(f64::INFINITY, f64::min);
        let max_v = props
            .ranges
            .iter()
            .map(|r| r.end)
            .fold(f64::NEG_INFINITY, f64::max);
        let span = (max_v - min_v).max(1e-6);
        out.push_str("<div class=\"w-range-list\">");
        for (i, r) in props.ranges.iter().enumerate() {
            let left = ((r.start - min_v) / span * 100.0).clamp(0.0, 100.0);
            let width = ((r.end - r.start) / span * 100.0).clamp(2.0, 100.0 - left);
            let _ = write!(
                out,
                "<div class=\"w-range-row\"><span class=\"w-range-label\">{}</span>\
                 <div class=\"w-range-track\"><div class=\"w-range-bar\" style=\"left:{left:.1}%;width:{width:.1}%;background:{}\"></div></div></div>",
                escape(&r.label),
                ctx.chart_color(i)
            );
        }
        out.push_str("</div></div>");
    }
}

// ── DistributionChart ───────────────────────────────────────────────────────

impl WebRender for DistributionChart {
    fn render_web(props: DistributionChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-distribution-chart", props.title.as_deref(), ctx, out);
        if props.samples.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let min_v = props
            .samples
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .fold(f64::INFINITY, f64::min);
        let max_v = props
            .samples
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .fold(f64::NEG_INFINITY, f64::max);
        let span = (max_v - min_v).max(1e-6);
        out.push_str("<div class=\"w-range-list\">");
        for (i, s) in props.samples.iter().enumerate() {
            if s.values.is_empty() {
                continue;
            }
            let mut sorted = s.values.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let q1 = sorted[sorted.len() / 4];
            let q3 = sorted[(sorted.len() * 3 / 4).min(sorted.len() - 1)];
            let left = ((q1 - min_v) / span * 100.0).clamp(0.0, 100.0);
            let width = ((q3 - q1) / span * 100.0).clamp(3.0, 100.0 - left);
            let _ = write!(
                out,
                "<div class=\"w-range-row\"><span class=\"w-range-label\">{}</span>\
                 <div class=\"w-range-track\"><div class=\"w-range-bar\" style=\"left:{left:.1}%;width:{width:.1}%;background:{}\"></div></div></div>",
                escape(&s.label),
                ctx.chart_color(i)
            );
        }
        out.push_str("</div></div>");
    }
}

// ── PolarAreaChart ──────────────────────────────────────────────────────────

impl WebRender for PolarAreaChart {
    fn render_web(props: PolarAreaChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-polar-chart", props.title.as_deref(), ctx, out);
        if props.areas.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let max_v = props
            .areas
            .iter()
            .map(|a| a.value)
            .fold(1.0_f64, f64::max)
            .max(1e-6);
        let n = props.areas.len();
        let sweep = std::f64::consts::TAU / n as f64;
        let cx = 90.0_f64;
        let cy = 90.0_f64;
        out.push_str(
            "<svg class=\"w-pie-svg\" viewBox=\"0 0 180 180\" width=\"160\" height=\"160\">",
        );
        for (i, area) in props.areas.iter().enumerate() {
            let r = (area.value / max_v).clamp(0.1, 1.0) * 76.0;
            let a0 = -std::f64::consts::FRAC_PI_2 + i as f64 * sweep;
            let a1 = a0 + sweep;
            let x0 = cx + r * a0.cos();
            let y0 = cy + r * a0.sin();
            let x1 = cx + r * a1.cos();
            let y1 = cy + r * a1.sin();
            let _ = write!(
                out,
                "<path d=\"M {cx} {cy} L {x0:.2} {y0:.2} A {r:.2} {r:.2} 0 0 1 {x1:.2} {y1:.2} Z\" fill=\"{}\" fill-opacity=\"0.8\"/>",
                ctx.chart_color(i)
            );
        }
        out.push_str("</svg></div>");
    }
}

// ── RadarChart ──────────────────────────────────────────────────────────────

impl WebRender for RadarChart {
    fn render_web(props: RadarChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-radar-chart", props.title.as_deref(), ctx, out);
        if props.axes.len() < 3 || props.series.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let cx = 100.0_f64;
        let cy = 100.0_f64;
        let r = 72.0_f64;
        let n = props.axes.len();
        out.push_str(
            "<svg class=\"w-pie-svg\" viewBox=\"0 0 200 200\" width=\"180\" height=\"180\">",
        );
        for ring in [0.33, 0.66, 1.0] {
            let mut pts = String::new();
            for i in 0..n {
                let a =
                    -std::f64::consts::FRAC_PI_2 + (i as f64 / n as f64) * std::f64::consts::TAU;
                let x = cx + r * ring * a.cos();
                let y = cy + r * ring * a.sin();
                if i > 0 {
                    pts.push(' ');
                }
                let _ = write!(pts, "{x:.1},{y:.1}");
            }
            let _ = write!(
                out,
                "<polygon points=\"{pts}\" fill=\"none\" stroke=\"var(--tilo-border)\"/>"
            );
        }
        for (si, s) in props.series.iter().enumerate() {
            let color = ctx.chart_color(si);
            let mut pts = String::new();
            for (i, axis) in props.axes.iter().enumerate() {
                let v = s.values.get(i).copied().unwrap_or(0.0);
                let frac = (v / axis.max.max(1e-6)).clamp(0.0, 1.0);
                let a =
                    -std::f64::consts::FRAC_PI_2 + (i as f64 / n as f64) * std::f64::consts::TAU;
                let x = cx + r * frac * a.cos();
                let y = cy + r * frac * a.sin();
                if i > 0 {
                    pts.push(' ');
                }
                let _ = write!(pts, "{x:.1},{y:.1}");
            }
            let _ = write!(
                out,
                "<polygon points=\"{pts}\" fill=\"{color}\" fill-opacity=\"0.22\" stroke=\"{color}\" stroke-width=\"1.75\"/>"
            );
        }
        out.push_str("</svg></div>");
    }
}

// ── Treemap, SunburstChart, SankeyChart, ChordChart ─────────────────────────

impl WebRender for Treemap {
    fn render_web(props: TreemapProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-treemap", props.title.as_deref(), ctx, out);
        if props.parts.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        let sum: f64 = props
            .parts
            .iter()
            .map(|p| p.value.max(0.0))
            .sum::<f64>()
            .max(1e-6);
        out.push_str("<div class=\"w-treemap-grid\">");
        for (i, part) in props.parts.iter().enumerate() {
            let flex = (part.value.max(0.0) / sum * 100.0).max(6.0);
            let _ = write!(
                out,
                "<div class=\"w-treemap-tile\" style=\"flex:{flex:.1} 1 {flex:.1}%;background:{}\">\
                 <span>{}</span><span>{}</span></div>",
                ctx.chart_color(i),
                escape(&part.label),
                fmt_num(part.value)
            );
        }
        out.push_str("</div></div>");
    }
}

impl WebRender for SunburstChart {
    fn render_web(props: SunburstChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let slices = props
            .parts
            .into_iter()
            .filter(|p| p.parent.is_empty())
            .map(|p| crate::pie_chart::PiePart {
                label: p.label,
                value: p.value,
                display: String::new(),
            })
            .collect();
        PieChart::render_web(
            PieChartProps {
                slices,
                title: props.title,
                empty: props.empty,
                ring: true,
                total: props.total,
                ..PieChartProps::default()
            },
            ctx,
            out,
        );
    }
}

impl WebRender for SankeyChart {
    fn render_web(props: SankeyChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        chart_wrap_open("w-sankey-chart", props.title.as_deref(), ctx, out);
        if props.links.is_empty() {
            chart_empty(props.empty.as_deref(), out);
            return;
        }
        out.push_str("<div class=\"w-flow-list\">");
        for (i, link) in props.links.iter().enumerate() {
            let src = props
                .nodes
                .iter()
                .find(|n| n.id == link.source)
                .map(|n| n.label.as_str())
                .unwrap_or(&link.source);
            let dst = props
                .nodes
                .iter()
                .find(|n| n.id == link.target)
                .map(|n| n.label.as_str())
                .unwrap_or(&link.target);
            let _ = write!(
                out,
                "<div class=\"w-flow-row\"><span class=\"w-legend-swatch\" style=\"background:{}\"></span>\
                 <span>{} → {}</span><span class=\"w-legend-val\">{}</span></div>",
                ctx.chart_color(i),
                escape(src),
                escape(dst),
                fmt_num(link.value)
            );
        }
        out.push_str("</div></div>");
    }
}

impl WebRender for ChordChart {
    fn render_web(props: ChordChartProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        SankeyChart::render_web(
            SankeyChartProps {
                nodes: props.nodes,
                links: props.links,
                title: props.title,
                empty: props.empty,
            },
            ctx,
            out,
        );
    }
}
