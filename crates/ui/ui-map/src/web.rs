//! Co-located Web (semantic HTML + SVG + slippy-tile) renderer for [`Map`].

use std::fmt::Write as _;

use tilo_ui_base::component::{WebRender, WebRenderCtx};
use tilo_ui_base::page_css::escape;

use crate::{Map, MapMarkerKind, MapProps, MapTrackTone};

/// Project `(lat, lon)` in degrees into Web Mercator tile space `(x, y)` at `zoom`.
fn project_mercator(lat: f64, lon: f64, zoom: f64) -> (f64, f64) {
    let n = 2.0_f64.powf(zoom);
    let clamped_lat = lat.clamp(-85.0511, 85.0511).to_radians();
    let x = (lon + 180.0) / 360.0 * n;
    let y =
        (1.0 - (clamped_lat.tan() + 1.0 / clamped_lat.cos()).ln() / std::f64::consts::PI) * 0.5 * n;
    (x, y)
}

impl WebRender for Map {
    fn render_web(props: MapProps, ctx: &mut WebRenderCtx<'_>, out: &mut String) {
        let name = props.name.as_deref().unwrap_or("Map");
        let is_world = props.world || props.latitude.is_some() || props.basemap.is_some();
        let center_lat = props
            .latitude
            .unwrap_or_else(|| props.markers.first().map(|m| m.latitude).unwrap_or(52.3676));
        let center_lon = props
            .longitude
            .unwrap_or_else(|| props.markers.first().map(|m| m.longitude).unwrap_or(4.9041));
        // `props.zoom` uses the native map's camera scale where 1.0 = 1_048_576 world px (slippy z12).
        // Convert to Web Mercator slippy tile zoom (256px tiles) using the same formula as `tile_zoom()`.
        let camera_zoom = props.zoom.unwrap_or(5.3).max(0.0005);
        let zoom = (1_048_576.0 * camera_zoom / 256.0).log2().clamp(1.0, 19.0);
        let tile_z = zoom.round() as i64;
        let (cx, cy) = project_mercator(center_lat, center_lon, zoom);

        let ground_cls = if props.ground { " ground" } else { "" };
        if is_world {
            let _ = write!(
                out,
                r#"<div class="w-map world{ground_cls}" role="region" aria-label="{}" data-lat="{center_lat:.5}" data-lon="{center_lon:.5}" data-zoom="{zoom:.2}""#,
                escape(name)
            );
        } else {
            let _ = write!(
                out,
                r#"<div class="w-map canvas{ground_cls}" data-w="Map" tabindex="0" role="region" aria-label="{}" data-zoom="{}""#,
                escape(name),
                props.zoom.unwrap_or(1.0)
            );
            if props.contain_pins {
                out.push_str(" data-fixed");
            }
            for event in ["press", "frame", "seen", "context", "resize", "drop"] {
                if ctx.has_event(event) {
                    let _ = write!(out, " data-{event}");
                }
            }
        }
        ctx.write_key_attr(out);
        if let Some(bm) = props.basemap.as_deref() {
            let _ = write!(out, " data-basemap=\"{}\"", escape(bm));
        }
        if is_world && ctx.has_event("press") {
            ctx.write_event_attrs("press", out);
        }
        out.push('>');

        if is_world {
            // Cartographic graticule grid (always visible underneath so offline/loading never shows a dead void)
            out.push_str(
            "<svg class=\"w-map-grid\" viewBox=\"0 0 100 100\" preserveAspectRatio=\"none\" aria-hidden=\"true\">\
             <defs><pattern id=\"tilo-map-grid\" width=\"10\" height=\"10\" patternUnits=\"userSpaceOnUse\">\
             <path d=\"M 10 0 L 0 0 0 10\" fill=\"none\" stroke=\"currentColor\" stroke-opacity=\"0.08\" stroke-width=\"0.35\"/>\
             </pattern></defs><rect width=\"100\" height=\"100\" fill=\"url(#tilo-map-grid)\"/></svg>",
        );

            // Slippy-map tile layer for world maps when basemap template is given
            let template = props
                .basemap
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("https://tile.openstreetmap.org/%z/%x/%y.png");
            let max_tile = (1_i64 << tile_z.clamp(0, 19)) - 1;
            let (tcx, tcy) = project_mercator(center_lat, center_lon, tile_z as f64);
            let base_x = tcx.floor() as i64;
            let base_y = tcy.floor() as i64;
            let frac_x = tcx - base_x as f64;
            let frac_y = tcy - base_y as f64;
            out.push_str("<div class=\"w-map-tiles\" aria-hidden=\"true\">");
            for dy in -1_i64..=1 {
                for dx in -2_i64..=2 {
                    let tx = (base_x + dx).rem_euclid(max_tile + 1);
                    let ty = base_y + dy;
                    if ty < 0 || ty > max_tile {
                        continue;
                    }
                    let url = template
                        .replace("%z", &tile_z.to_string())
                        .replace("%x", &tx.to_string())
                        .replace("%y", &ty.to_string());
                    let left_px = ((dx as f64 - frac_x) * 256.0).round();
                    let top_px = ((dy as f64 - frac_y) * 256.0).round();
                    let _ = write!(
                        out,
                        "<img class=\"w-map-tile\" src=\"{}\" alt=\"\" loading=\"lazy\" decoding=\"async\" \
                         style=\"transform:translate(calc(50% + {left_px}px), calc(50% + {top_px}px))\">",
                        escape(&url)
                    );
                }
            }
            out.push_str("</div>");
        }

        // Convert world (lat, lon) to percentage inside a nominal 800x520 viewport (256px/tile)
        let to_pct = |lat: f64, lon: f64| -> (f64, f64) {
            let (px, py) = project_mercator(lat, lon, zoom);
            let x_pct = 50.0 + (px - cx) * 256.0 / 8.0;
            let y_pct = 50.0 + (py - cy) * 256.0 / 5.2;
            (x_pct, y_pct)
        };

        // Route / track polylines
        if !props.tracks.is_empty() {
            out.push_str(
                "<svg class=\"w-map-tracks\" viewBox=\"0 0 100 100\" preserveAspectRatio=\"none\" aria-hidden=\"true\">",
            );
            for track in &props.tracks {
                if track.points.len() < 4 {
                    continue;
                }
                let tone = match track.tone.unwrap_or_default() {
                    MapTrackTone::Route => "route",
                    MapTrackTone::Walk => "walk",
                    MapTrackTone::Transit => "transit",
                    MapTrackTone::Quiet => "quiet",
                };
                let sw = track.width.unwrap_or(3.0).clamp(1.0, 10.0) * 0.28;
                let dash = if track.dashed {
                    " stroke-dasharray=\"1.6 1.2\""
                } else {
                    ""
                };
                let mut pts = String::new();
                for pair in track.points.chunks_exact(2) {
                    let (xp, yp) = to_pct(pair[0], pair[1]);
                    let _ = write!(pts, "{xp:.2},{yp:.2} ");
                }
                let _ = write!(
                    out,
                    "<polyline class=\"w-map-track tone-{tone}\" points=\"{}\" stroke-width=\"{sw:.2}\"{dash} fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                    pts.trim_end()
                );
            }
            out.push_str("</svg>");
        }

        // World markers positioned at projected coordinates
        if !props.markers.is_empty() {
            out.push_str("<div class=\"w-map-markers\">");
            for marker in &props.markers {
                let (xp, yp) = to_pct(marker.latitude, marker.longitude);
                let sel = if marker.selected { " selected" } else { "" };
                let kind_cls = match marker.kind {
                    Some(MapMarkerKind::Current) => " kind-self",
                    Some(MapMarkerKind::Start) => " kind-start",
                    Some(MapMarkerKind::End) => " kind-end",
                    Some(MapMarkerKind::Poi) => " kind-saved",
                    _ => " kind-place",
                };
                let label = marker.name.as_deref().unwrap_or(&marker.key);
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-map-marker{kind_cls}{sel}\" \
                     style=\"left:{xp:.2}%;top:{yp:.2}%\" title=\"{}\" aria-label=\"{}\" \
                     data-a=\"fire\" data-ev=\"marker\" data-k=\"{}\" data-val=\"{}\">",
                    escape(label),
                    escape(label),
                    escape(ctx.key()),
                    escape(label)
                );
                out.push_str("<span class=\"w-map-dot\"></span>");
                if marker.label || marker.selected {
                    let _ = write!(out, "<span class=\"w-map-plate\">{}</span>", escape(label));
                }
                out.push_str("</button>");
            }
            out.push_str("</div>");
        }

        if !props.pins.is_empty() || !is_world {
            out.push_str(r#"<div class="w-map-pins">"#);
            if let [x, y, w, h] = props.outline.as_slice() {
                let _ = write!(
                    out,
                    r#"<div class="w-map-outline" style="left:{x}px;top:{y}px;width:{w}px;height:{h}px"></div>"#
                );
            }
            let mut pins = props.pins.iter();
            ctx.visit_items("pins", |item| {
                let Some(pin) = pins.next() else { return };
                debug_assert_eq!(pin.key, item.key());
                if let (Some(lat), Some(lon)) = (pin.latitude, pin.longitude) {
                    let (xp, yp) = to_pct(lat, lon);
                    let _ = write!(out, r#"<div class="w-map-pin geo" style="left:{xp:.2}%;top:{yp:.2}%""#);
                } else {
                    let band = if pin.band {
                        tilo_ui::widget::canvas_place::PLACE_BAND as i64
                    } else { 0 };
                    let x = pin.x.unwrap_or_default();
                    let y = pin.y.unwrap_or_default().saturating_sub(band);
                    let width = pin.width.unwrap_or(360).max(1);
                    let height = pin.height.unwrap_or(1).max(1).saturating_add(band);
                    out.push_str(r#"<div class="w-map-pin canvas-pin" style="position:absolute;"#);
                    if props.contain_pins {
                        let _ = write!(out, "left:clamp(0px,{x}px,100% - {width}px);top:clamp(0px,{y}px,100% - {height}px);width:min({width}px,100%);max-height:100%;");
                    } else {
                        let _ = write!(out, "left:{x}px;top:{y}px;width:{width}px;");
                    }
                    if pin.height.is_some() {
                        let prop = if pin.hug { "max-height" } else { "height" };
                        let _ = write!(out, "{prop}:{height}px;");
                    }
                    out.push('"');
                }
                item.write_key_attr(out);
                let _ = write!(out, r#" data-item="{}""#,escape(pin.item.as_deref().unwrap_or(&pin.key)));
                if pin.leaving {
                    out.push_str(" inert");
                } else if pin.grows {
                    out.push_str(" data-grows");
                }
                out.push('>');
                if item.has_part("body") {
                    item.render_part("body", out);
                } else if let Some(name) = &pin.name {
                    out.push_str(&escape(name));
                }
                if ctx.has_event("resize") && pin.item.is_some() && !pin.leaving {
                    if pin.latitude.is_none() || pin.longitude.is_none() {
                        out.push_str(r#"<div class="w-pin-grip" data-axis="x"></div><div class="w-pin-grip" data-axis="y"></div>"#);
                    }
                    out.push_str(r#"<div class="w-pin-grip"></div>"#);
                }
                out.push_str("</div>");
            });
            out.push_str("</div>");
        }
        if is_world {
            let _ = write!(
                out,
                "<div class=\"w-map-coords\">{center_lat:.4}, {center_lon:.4} · z{tile_z}</div>"
            );
        } else if props.pins.is_empty() && props.markers.is_empty() {
            if let Some(hint) = props.hint.as_deref().filter(|s| !s.is_empty()) {
                let _ = write!(out, "<div class=\"w-map-empty\">{}</div>", escape(hint));
            }
        }
        out.push_str("</div>");
    }
}
