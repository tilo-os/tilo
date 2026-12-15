// Timeline frame compositor.
//
// One dispatch of `cs_layer` composites ONE layer of the timeline stack
// over the accumulation buffer: it samples the layer's source picture
// (or synthesises the representative fill when no source resolved),
// applies the colour grade, runs the stackable effect chain, then blends
// the result over what is already there using the layer's coverage —
// uniform alpha times an optional geometric wipe mask.
//
// Layers are dispatched bottom-to-top and the buffers ping-pong, so a
// dissolve is not a special case: the outgoing clip is simply the layer
// underneath, and the incoming clip's alpha does the mixing.
//
// The finished accumulation is read back directly; there is no separate
// present pass.

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const MAX_EFFECTS: i32 = 8;

// `sign` returns 0 at 0, which would erase the direction of an axis whose
// scale underflows. This keeps a direction either way.
fn sign_nz(v: f32) -> f32 {
    if (v < 0.0) {
        return -1.0;
    }
    return 1.0;
}

struct Params {
    // x: frame width, y: frame height, z: has_prev, w: has_texture
    frame: vec4<f32>,
    // x: brightness gain, y: contrast gain, z: saturation gain, w: alpha
    grade: vec4<f32>,
    // xyz: representative palette colour, w: effect count
    palette: vec4<f32>,
    // x: source width, y: source height, z: wipe enabled, w: wipe direction
    src: vec4<f32>,
    // x: wipe progress, y: wipe softness, z/w unused
    wipe: vec4<f32>,
    // x: scale x, y: scale y, z: position x, w: position y
    // Position is in frame widths / heights; scale multiplies the
    // aspect-fit size. A negative scale mirrors that axis.
    xform_a: vec4<f32>,
    // x: rotation in radians (clockwise), y/z: anchor in source uv,
    // w: 1 when the source texture's own alpha is meaningful
    xform_b: vec4<f32>,
    // The visible source rect after cropping: x/y left,top — z/w right,bottom
    crop: vec4<f32>,
    // Colour key — x: active, y: tolerance, z: softness, w: spill
    key_a: vec4<f32>,
    // xyz: the key colour in RGB, w: unused
    key_b: vec4<f32>,
    // Shape mask — x: shape (0 off, 1 rect, 2 ellipse),
    // y/z: centre offset from the frame centre, w: rotation in radians
    mask_a: vec4<f32>,
    // x/y: full extent as a fraction of the frame, z: feather, w: invert
    mask_b: vec4<f32>,
    // Tone curve — x: 1 when this layer has a baked table, y: which row of
    // the LUT texture is this layer's, z: hairline border width (frame height fraction), w: unused.
    lut: vec4<f32>,
    // Layer framing — x: corner radius (fraction of shorter displayed edge),
    // y: elevation shadow opacity, z: shadow blur (frame height fraction),
    // w: shadow vertical offset (frame height fraction).
    frame_style: vec4<f32>,
    // Hairline border straight RGBA.
    border_color: vec4<f32>,
    // Extended colour grading — x: exposure_gain, y: temperature (-0.16..0.16),
    // z: tint (-0.12..0.12), w: direct vignette (0..1).
    grade_ext: vec4<f32>,
    // Tonal recovery + transition flash — x: highlights (-0.3..0.3),
    // y: shadows (-0.3..0.3), z: dip_white (0..1), w: unused.
    tone_ext: vec4<f32>,
    // 3D perspective + live procedural shader — x: tilt_x rad (pitch),
    // y: tilt_y rad (yaw), z: shader_mode (0 off, 1 mesh, 2 grid_3d, 3 bauhaus_kinetic,
    // 4 studio_ember, 5 editorial_paper, 6 calm_wallpaper, 7 custom_wgsl, 8 custom_overlay),
    // w: clip-local time in seconds.
    persp_3d: vec4<f32>,
    // per effect — x: kind, y: amount
    effects: array<vec4<f32>, 8>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var prev_tex: texture_2d<f32>;
@group(0) @binding(2) var src_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var dst: texture_storage_2d<rgba8unorm, write>;
// One row per layer, 256 entries across. A curve and a 1D LUT are the same
// thing here: whatever filled the row, this reads it the same way.
@group(0) @binding(5) var lut_tex: texture_2d<f32>;

// Matches `preview::Rgb::graded` exactly: exposure, brightness, white balance
// (temperature/tint), contrast pivot around mid-grey, highlights/shadows tonal
// lift, saturation, and optional direct lens vignette.
fn grade_rgb(c: vec3<f32>, bright: f32, contrast: f32, sat: f32, uv: vec2<f32>) -> vec3<f32> {
    let b = bright * p.grade_ext.x;
    let temp = p.grade_ext.y;
    let tint = p.grade_ext.z;
    var x = c * b + vec3<f32>(temp + tint * 0.5, -tint, -temp + tint * 0.5);
    x = (x - vec3<f32>(0.5)) * contrast + vec3<f32>(0.5);
    let l_pre = clamp(dot(x, LUMA), 0.0, 1.0);
    let sh_w = (1.0 - l_pre) * (1.0 - l_pre);
    let hi_w = l_pre * l_pre;
    x = x + vec3<f32>(p.tone_ext.y * sh_w + p.tone_ext.x * hi_w);
    let l = dot(x, LUMA);
    x = vec3<f32>(l) + (x - vec3<f32>(l)) * sat;
    if (p.grade_ext.w > 1e-4) {
        let d = length(uv - vec2<f32>(0.5)) / 0.70710678;
        x = mix(x, vec3<f32>(0.0), clamp(p.grade_ext.w, 0.0, 1.0) * smoothstep(0.35, 1.0, d));
    }
    return clamp(x, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Push a colour through this layer's baked tone curve.
//
// The table already has the curve's `mix` folded into it (see
// `curve::Curve::bake`), so there is no blend term here — a curve at half
// strength is a table that is half way to the identity ramp.
//
// Between two entries the lookup interpolates rather than snapping to the
// nearer one: 256 entries over a smooth gradient would otherwise band
// visibly, and the CPU mirror in `Curve::apply` is continuous.
fn apply_lut(c: vec3<f32>) -> vec3<f32> {
    if (p.lut.x < 0.5) {
        return c;
    }
    let row = i32(p.lut.y + 0.5);
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0;
    let lo = vec3<i32>(floor(x));
    let hi = min(lo + vec3<i32>(1), vec3<i32>(255));
    let f = x - floor(x);
    let r = mix(textureLoad(lut_tex, vec2<i32>(lo.x, row), 0).r,
                textureLoad(lut_tex, vec2<i32>(hi.x, row), 0).r, f.x);
    let g = mix(textureLoad(lut_tex, vec2<i32>(lo.y, row), 0).g,
                textureLoad(lut_tex, vec2<i32>(hi.y, row), 0).g, f.y);
    let b = mix(textureLoad(lut_tex, vec2<i32>(lo.z, row), 0).b,
                textureLoad(lut_tex, vec2<i32>(hi.z, row), 0).b, f.z);
    return vec3<f32>(r, g, b);
}

// Matches `preview::apply_effect`, except Vignette — which here is a real
// spatial falloff from the frame centre instead of the flat dim a single
// representative colour was forced into.
fn apply_effect(c: vec3<f32>, kind: f32, amount: f32, uv: vec2<f32>) -> vec3<f32> {
    let a = clamp(amount, 0.0, 1.0);
    let k = i32(kind + 0.5);
    var o = c;
    if (k == 0) {
        let l = dot(c, LUMA);
        o = mix(c, vec3<f32>(l), a);
    } else if (k == 1) {
        let s = vec3<f32>(
            dot(c, vec3<f32>(0.393, 0.769, 0.189)),
            dot(c, vec3<f32>(0.349, 0.686, 0.168)),
            dot(c, vec3<f32>(0.272, 0.534, 0.131)),
        );
        o = mix(c, s, a);
    } else if (k == 2) {
        o = mix(c, vec3<f32>(1.0) - c, a);
    } else if (k == 3) {
        o = c + vec3<f32>(a * 0.16, a * 0.04, -a * 0.16);
    } else if (k == 4) {
        o = c + vec3<f32>(-a * 0.16, a * 0.04, a * 0.16);
    } else if (k == 5) {
        // Distance to the frame centre, normalised so a corner is 1.
        let d = length(uv - vec2<f32>(0.5)) / 0.70710678;
        o = mix(c, vec3<f32>(0.0), a * smoothstep(0.35, 1.0, d));
    }
    return clamp(o, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The deterministic stand-in drawn when a layer has no source texture —
// hermetic screenshots, and references whose bytes have not hydrated.
// Two bands over the clip's palette colour, matching the CPU reference
// in `preview::render_rgba`.
fn representative(uv: vec2<f32>, base: vec3<f32>) -> vec3<f32> {
    var c = mix(base, vec3<f32>(0.0), 0.18);
    if (uv.y < 0.5) {
        c = mix(c, mix(base, vec3<f32>(1.0), 0.18), 0.55);
    }
    if (uv.y >= 0.62 && uv.y < 0.72) {
        c = mix(c, mix(base, vec3<f32>(0.0), 0.15), 0.6);
    }
    return c;
}

// BT.709 chroma of an RGB triple, each component in -0.5..0.5. Mirrors
// `ChromaKey::chroma` on the host, which is what makes the CPU matte and
// this one the same matte.
fn chroma(c: vec3<f32>) -> vec2<f32> {
    let y = dot(c, LUMA);
    return vec2<f32>((c.b - y) / 1.8556, (c.r - y) / 1.5748);
}

// Chroma normalised by brightness. Plain Cb/Cr scale with exposure, so a
// shadowed patch of one green screen would sit far from a lit patch of the
// same cloth; dividing by luma removes that term and lets one tolerance
// cover the whole screen. Below `DARK_FLOOR` the division stops, because
// the chroma left in near-black is noise and amplifying it would key it.
// Mirrors `ChromaKey::norm_chroma` on the host.
const DARK_FLOOR: f32 = 0.06;

fn norm_chroma(c: vec3<f32>) -> vec2<f32> {
    return chroma(c) / max(dot(c, LUMA), DARK_FLOOR);
}

// How much of `c` survives the colour key: 0 removed, 1 kept. Distance is
// measured in normalised chroma only, so the lit and the shadowed parts of
// one green screen key identically — which an RGB distance cannot do.
fn key_cover(c: vec3<f32>) -> f32 {
    if (p.key_a.x < 0.5) {
        return 1.0;
    }
    let d = length(norm_chroma(c) - norm_chroma(p.key_b.rgb));
    let lo = max(p.key_a.y, 0.0);
    let hi = lo + max(p.key_a.z, 0.0);
    if (d <= lo) {
        return 0.0;
    }
    if (d >= hi) {
        return 1.0;
    }
    let u = (d - lo) / (hi - lo);
    return u * u * (3.0 - 2.0 * u);
}

// Pull the key colour's chroma back out of what survived, leaving its
// brightness alone: the green bounced onto a subject standing near the
// screen goes, and the subject's exposure does not move.
fn despill(c: vec3<f32>) -> vec3<f32> {
    let amount = clamp(p.key_a.w, 0.0, 1.0);
    if (p.key_a.x < 0.5 || amount <= 1e-6) {
        return c;
    }
    let k = chroma(p.key_b.rgb);
    let klen = length(k);
    if (klen < 1e-6) {
        return c;
    }
    let u = k / klen;
    let pc = chroma(c);
    // Only the component pointing *at* the key is spill; chroma leaning
    // the other way is left alone.
    let along = dot(pc, u);
    if (along <= 0.0) {
        return c;
    }
    let q = pc - amount * along * u;
    let y = dot(c, LUMA);
    let r = y + 1.5748 * q.y;
    let b = y + 1.8556 * q.x;
    let g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
}

// How much of the frame point `uv` the shape mask keeps. The mask lives in
// frame space, so it composes with the layer transform rather than being
// carried by it — a layer can move behind a stationary hole.
fn mask_cover(uv: vec2<f32>, fa: f32) -> f32 {
    let shape = i32(p.mask_a.x + 0.5);
    if (shape == 0) {
        return 1.0;
    }
    let d = uv - vec2<f32>(0.5) - p.mask_a.yz;
    // Rotate in aspect-corrected space, or a rotated shape comes out sheared.
    let a = vec2<f32>(d.x * fa, d.y);
    let ang = -p.mask_a.w;
    let ca = cos(ang);
    let sn = sin(ang);
    let r = vec2<f32>(a.x * ca - a.y * sn, a.x * sn + a.y * ca);
    let half_ = vec2<f32>(max(abs(p.mask_b.x) * 0.5 * fa, 1e-6),
                          max(abs(p.mask_b.y) * 0.5, 1e-6));
    let q = r / half_;
    // A feather of zero would make the edge a hard step, which aliases; the
    // floor keeps it one narrow band wide instead.
    let f = clamp(p.mask_b.z, 1e-3, 1.0);
    var inside = 0.0;
    if (shape == 1) {
        inside = (1.0 - smoothstep(1.0 - f, 1.0, abs(q.x)))
               * (1.0 - smoothstep(1.0 - f, 1.0, abs(q.y)));
    } else {
        inside = 1.0 - smoothstep(1.0 - f, 1.0, length(q));
    }
    if (p.mask_b.w > 0.5) {
        return 1.0 - inside;
    }
    return inside;
}

// A travelling soft edge. Returns how much of the incoming layer is
// revealed at `uv`; the edge overshoots both ends by the feather width so
// progress 0 hides everything and progress 1 reveals everything.
fn wipe_mask(uv: vec2<f32>, dir: f32, progress: f32, soft: f32) -> f32 {
    let d = i32(dir + 0.5);
    var axis = uv.x;
    if (d == 1) {
        axis = 1.0 - uv.x;
    } else if (d == 2) {
        axis = uv.y;
    } else if (d == 3) {
        axis = 1.0 - uv.y;
    }
    let s = max(soft, 0.0005);
    let edge = progress * (1.0 + 2.0 * s) - s;
    return 1.0 - smoothstep(edge - s, edge + s, axis);
}

// Fast deterministic hash for subtle cinema film grain.
fn hash12(p_in: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p_in.xyx) * 0.1031);
    p3 = p3 + vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

// 4x4 Bayer ordered dither threshold in [0, 1) for kinetic Bauhaus surfaces.
fn bayer4(px: vec2<u32>) -> f32 {
    let x = px.x & 3u;
    let y = px.y & 3u;
    let idx = y * 4u + x;
    var m = 0.0;
    if (idx == 0u) { m = 0.0; }
    else if (idx == 1u) { m = 8.0; }
    else if (idx == 2u) { m = 2.0; }
    else if (idx == 3u) { m = 10.0; }
    else if (idx == 4u) { m = 12.0; }
    else if (idx == 5u) { m = 4.0; }
    else if (idx == 6u) { m = 14.0; }
    else if (idx == 7u) { m = 6.0; }
    else if (idx == 8u) { m = 3.0; }
    else if (idx == 9u) { m = 11.0; }
    else if (idx == 10u) { m = 1.0; }
    else if (idx == 11u) { m = 9.0; }
    else if (idx == 12u) { m = 15.0; }
    else if (idx == 13u) { m = 7.0; }
    else if (idx == 14u) { m = 13.0; }
    else { m = 5.0; }
    return (m + 0.5) / 16.0;
}

// Read the composite below the current layer in normalized frame coordinates.
// The sampler is bilinear and clamps to the edge. Never expose an earlier
// frame's accumulation when this is the bottom layer.
fn sample_backdrop(uv: vec2<f32>) -> vec3<f32> {
    if (p.frame.z < 0.5) {
        return vec3<f32>(0.0);
    }
    return textureSampleLevel(prev_tex, samp, uv, 0.0).rgb;
}

// __CUSTOM_SHADER_DEFS__

// Time-animated procedural studio backdrops evaluated live per frame on the GPU.
fn eval_procedural_shader(
    uv: vec2<f32>,
    px: vec2<u32>,
    mode: i32,
    t: f32,
    primary: vec3<f32>,
    accent: vec3<f32>,
    fa: f32,
) -> vec3<f32> {
    let p_iso = vec2<f32>((uv.x - 0.5) * fa, uv.y - 0.5);
    let grain = (hash12(vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(t * 17.3, t * 9.7)) - 0.5) * 0.022;

    if (mode == 1) {
        // Living organic 4-orb studio mesh gradient.
        let base_dark = primary * 0.55;
        let c1 = vec2<f32>(0.55 * sin(t * 0.55), 0.30 * cos(t * 0.42));
        let c2 = vec2<f32>(-0.50 * cos(t * 0.38 + 1.2), -0.28 * sin(t * 0.51));
        let c3 = vec2<f32>(0.35 * cos(t * 0.65 + 2.4), -0.35 * cos(t * 0.33));
        let w1 = exp(-dot(p_iso - c1, p_iso - c1) * 2.1);
        let w2 = exp(-dot(p_iso - c2, p_iso - c2) * 2.4);
        let w3 = exp(-dot(p_iso - c3, p_iso - c3) * 3.0);
        let warm = vec3<f32>(accent.r * 0.85 + 0.12, accent.g * 0.65 + 0.06, accent.b * 0.95 + 0.05);
        let cool = vec3<f32>(primary.r * 1.35 + 0.04, primary.g * 1.45 + 0.06, primary.b * 1.85 + 0.14);
        var col = base_dark + accent * (w1 * 0.48) + cool * (w2 * 0.42) + warm * (w3 * 0.22);
        let sweep = exp(-pow((uv.x * 0.8 + uv.y * 0.4 - fract(t * 0.09) * 1.8 + 0.3), 2.0) * 14.0);
        col = col + vec3<f32>(0.10, 0.12, 0.16) * sweep;
        let vig = 1.0 - smoothstep(0.45, 1.25, length(p_iso));
        col = col * (0.72 + 0.28 * vig) + vec3<f32>(grain);
        return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (mode == 2) {
        // Animated 3D perspective architectural horizon grid.
        let horizon = 0.44;
        let sky = mix(primary * 0.45, primary * 1.15, clamp(uv.y / horizon, 0.0, 1.0));
        let h_glow = exp(-pow((uv.y - horizon) * 8.5, 2.0));
        var col = sky + accent * (h_glow * 0.42);
        if (uv.y > horizon) {
            let depth = max(uv.y - horizon, 0.008);
            let gx = (uv.x - 0.5) * fa / depth;
            let gz = 0.75 / depth + t * 1.15;
            let line_x = 1.0 - smoothstep(0.0, 0.055, abs(fract(gx * 0.85 + 0.5) - 0.5));
            let line_z = 1.0 - smoothstep(0.0, 0.055, abs(fract(gz * 0.85 + 0.5) - 0.5));
            let grid = max(line_x, line_z) * smoothstep(0.0, 0.18, depth) * (1.0 - smoothstep(0.35, 0.65, depth) * 0.35);
            let floor_base = mix(primary * 0.85, primary * 0.32, clamp((uv.y - horizon) / (1.0 - horizon), 0.0, 1.0));
            col = floor_base + accent * (grid * 0.55 + h_glow * 0.45);
        }
        return clamp(col + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (mode == 3) {
        // Living Bauhaus ordered-dithered wave surface.
        let wave = 0.5 + 0.24 * sin(p_iso.x * 2.8 + t * 0.95) * cos(p_iso.y * 2.4 - t * 0.65)
                       + 0.16 * sin((p_iso.x - p_iso.y) * 3.6 + t * 1.25);
        let radial = 1.0 - clamp(length(p_iso) * 0.72, 0.0, 1.0);
        let field = clamp(wave * 0.68 + radial * 0.32, 0.0, 1.0);
        let thr = bayer4(px / vec2<u32>(2u, 2u));
        let lo = primary * 0.62;
        let hi = mix(primary * 1.45, accent, 0.38);
        var col = select(lo, hi, field > thr);
        col = col + vec3<f32>(grain * 0.5);
        return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (mode == 4) {
        // Warm obsidian + ember studio softbox (Monody / editorial hardware feel).
        let base_obs = primary * 0.75;
        let key_c = vec2<f32>(0.42 + 0.08 * sin(t * 0.35), -0.26 + 0.06 * cos(t * 0.28));
        let fill_c = vec2<f32>(-0.58 + 0.05 * cos(t * 0.22), 0.34);
        let key_w = exp(-dot(p_iso - key_c, p_iso - key_c) * 1.45);
        let fill_w = exp(-dot(p_iso - fill_c, p_iso - fill_c) * 1.9);
        var col = base_obs + accent * (key_w * 0.34) + vec3<f32>(0.18, 0.11, 0.08) * (fill_w * 0.22);
        let vig = 1.0 - smoothstep(0.48, 1.32, length(p_iso));
        col = col * (0.68 + 0.32 * vig) + vec3<f32>(grain * 1.15);
        return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (mode == 5) {
        // Warm archival editorial paper with subtle tactile fiber grain & drafting rules.
        let paper = primary;
        let drift = vec2<f32>(0.14 * sin(t * 0.18), 0.08 * cos(t * 0.14));
        let warmth = exp(-dot(p_iso - drift, p_iso - drift) * 1.2);
        let gx = 1.0 - smoothstep(0.0, 0.004, abs(fract(uv.x * 16.0) - 0.5));
        let gy = 1.0 - smoothstep(0.0, 0.004, abs(fract(uv.y * 9.0) - 0.5));
        let rules = max(gx, gy) * 0.045;
        let fiber = (hash12(vec2<f32>(f32(px.x), f32(px.y))) - 0.5) * 0.024;
        var col = mix(paper * 0.94, paper * 1.03, warmth) - vec3<f32>(rules) + vec3<f32>(fiber);
        let vig = 1.0 - smoothstep(0.62, 1.42, length(p_iso));
        col = col * (0.90 + 0.10 * vig);
        return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (mode == 6) {
        // Calm atmospheric blurred desktop wallpaper (zero neon, zero grid).
        let o1 = vec2<f32>(-0.38 + 0.09 * sin(t * 0.22), -0.22 + 0.07 * cos(t * 0.19));
        let o2 = vec2<f32>(0.45 + 0.08 * cos(t * 0.17), 0.28 + 0.06 * sin(t * 0.24));
        let o3 = vec2<f32>(0.05, -0.45);
        let w1 = exp(-dot(p_iso - o1, p_iso - o1) * 1.15);
        let w2 = exp(-dot(p_iso - o2, p_iso - o2) * 1.25);
        let w3 = exp(-dot(p_iso - o3, p_iso - o3) * 1.6);
        let sage = mix(primary, vec3<f32>(0.24, 0.30, 0.28), 0.45);
        let sand = mix(accent, vec3<f32>(0.68, 0.56, 0.44), 0.35);
        var col = primary * 0.85 + sage * (w1 * 0.38) + sand * (w2 * 0.28) + accent * (w3 * 0.18);
        let vig = 1.0 - smoothstep(0.55, 1.38, length(p_iso));
        col = col * (0.82 + 0.18 * vig) + vec3<f32>(grain * 0.8);
        return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    } else {
        // Per-project custom WGSL shader hook (compiled dynamically for `shader_custom`).
        return clamp(/* generator */ primary + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));
    }
}

// Per-project custom overlay / transition hook (`shader_custom_overlay`):
// receives `base` (accumulated frame underneath) and returns straight RGBA.
fn eval_custom_overlay(
    uv: vec2<f32>,
    px: vec2<u32>,
    t: f32,
    base: vec3<f32>,
    primary: vec3<f32>,
    accent: vec3<f32>,
    fa: f32,
) -> vec4<f32> {
    let grain = (hash12(vec2<f32>(f32(px.x), f32(px.y)) + vec2<f32>(t * 17.3, t * 9.7)) - 0.5) * 0.022;
    return /* overlay */ vec4<f32>(0.0);
}

// Exact signed distance to a rounded rectangle centred at the origin,
// with half-extents `b` and corner radius `r`, in isotropic frame-height units.
fn sd_rounded_box(pt: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(pt) - b + vec2<f32>(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

@compute @workgroup_size(8, 8)
fn cs_layer(@builtin(global_invocation_id) gid: vec3<u32>) {
    let w = u32(p.frame.x);
    let h = u32(p.frame.y);
    if (gid.x >= w || gid.y >= h) {
        return;
    }
    let px = vec2<i32>(i32(gid.x), i32(gid.y));
    let uv = (vec2<f32>(f32(gid.x), f32(gid.y)) + 0.5) / vec2<f32>(f32(w), f32(h));

    var base = vec3<f32>(0.0, 0.0, 0.0);
    if (p.frame.z > 0.5) {
        base = textureLoad(prev_tex, px, 0).rgb;
    }

    var cov = clamp(p.grade.w, 0.0, 1.0);
    let fa = f32(w) / f32(h);

    // Aspect-fit ("contain") the source into the project frame. That is the
    // placement at the identity transform, and everything the transform
    // does is relative to it. With no source texture there is no aspect to
    // fit, so the layer's stand-in fill covers the frame — but it is still
    // placed by the transform, so a picture-in-picture reads as one even
    // before its bytes arrive.
    var occupy = vec2<f32>(1.0, 1.0);
    if (p.frame.w > 0.5) {
        let sa = max(p.src.x, 1.0) / max(p.src.y, 1.0);
        if (sa > fa) {
            occupy.y = fa / sa;
        } else {
            occupy.x = sa / fa;
        }
    }

    // Invert the transform to find which source texel lands on this pixel.
    // Forward it reads: move the anchor to the origin, scale, rotate (2D + optional 3D
    // perspective pitch/yaw), offset by pos — so undoing it runs the other way.
    var q = uv - vec2<f32>(0.5) - p.xform_a.zw;
    let qa_in = vec2<f32>(q.x * fa, q.y);
    let tilt_x = p.persp_3d.x;
    let tilt_y = p.persp_3d.y;
    var qa = qa_in;
    var sheen_3d = 0.0;
    if (abs(tilt_x) > 1e-4 || abs(tilt_y) > 1e-4) {
        let cx = cos(tilt_x);
        let sx = sin(tilt_x);
        let cy = cos(tilt_y);
        let sy = sin(tilt_y);
        // Plane basis R_y(yaw) * R_x(pitch)
        let u_ax = vec3<f32>(cy, 0.0, -sy);
        let v_ax = vec3<f32>(sy * sx, cx, cy * sx);
        let n_ax = vec3<f32>(sy * cx, -sx, cy * cx);
        let focal = 2.15;
        let ray_o = vec3<f32>(0.0, 0.0, -focal);
        let ray_d = vec3<f32>(qa_in.x, qa_in.y, focal);
        let nd = dot(ray_d, n_ax);
        if (abs(nd) < 1e-4) {
            cov = 0.0;
        } else {
            let t_hit = dot(-ray_o, n_ax) / nd;
            if (t_hit <= 0.05) {
                cov = 0.0;
            } else {
                let hit = ray_o + ray_d * t_hit;
                qa = vec2<f32>(dot(hit, u_ax), dot(hit, v_ax));
                // Soft studio glass specular highlight moving subtly across tilted 3D windows.
                let spec_band = exp(-pow((qa.x * 0.9 - qa.y * 0.7 - 0.15 * sin(p.persp_3d.w * 0.9)), 2.0) * 6.0);
                sheen_3d = spec_band * clamp((abs(tilt_x) + abs(tilt_y)) * 0.55, 0.0, 0.16);
            }
        }
    }
    // Rotate in aspect-corrected space, or a square would come out a
    // parallelogram on a non-square frame.
    let ang = -p.xform_b.x;
    let ca = cos(ang);
    let sn = sin(ang);
    let qr = vec2<f32>(qa.x * ca - qa.y * sn, qa.x * sn + qa.y * ca);
    q = vec2<f32>(qr.x / fa, qr.y);

    // A scale of zero collapses the layer to nothing: there is no texel to
    // sample, so it simply contributes none.
    let denom = occupy * p.xform_a.xy;
    if (abs(denom.x) < 1e-6 || abs(denom.y) < 1e-6) {
        cov = 0.0;
    }
    let fit = q / vec2<f32>(sign_nz(denom.x) * max(abs(denom.x), 1e-6),
                            sign_nz(denom.y) * max(abs(denom.y), 1e-6))
        + p.xform_b.yz;

    // Layer framing: rounded corners, elevation shadow (plus any DropShadow effect),
    // and architectural hairline.
    let n_fx = min(i32(p.palette.w + 0.5), MAX_EFFECTS);
    var extra_shadow = 0.0;
    for (var si = 0; si < n_fx; si = si + 1) {
        if (i32(p.effects[si].x + 0.5) == 8) {
            extra_shadow = max(extra_shadow, clamp(p.effects[si].y, 0.0, 1.0));
        }
    }
    let corner_r_frac = clamp(p.frame_style.x, 0.0, 0.5);
    let shadow_op = clamp(max(p.frame_style.y, extra_shadow), 0.0, 1.0);
    let border_w = max(p.lut.z, 0.0);
    let has_framing = corner_r_frac > 1e-5 || shadow_op > 1e-5 || border_w > 1e-5;
    let px_h = 1.0 / max(f32(h), 1.0);
    let aa = px_h * 0.85;

    var sd_box = -1.0;
    var layer_shape_cov = 1.0;
    if (has_framing && abs(denom.x) >= 1e-6 && abs(denom.y) >= 1e-6) {
        let disp_w = abs(denom.x) * fa;
        let disp_h = abs(denom.y);
        let crop_center = vec2<f32>((p.crop.x + p.crop.z) * 0.5, (p.crop.y + p.crop.w) * 0.5);
        let crop_half_uv = vec2<f32>((p.crop.z - p.crop.x) * 0.5, (p.crop.w - p.crop.y) * 0.5);
        let box_half = vec2<f32>(crop_half_uv.x * disp_w, crop_half_uv.y * disp_h);
        let p_local = vec2<f32>((fit.x - crop_center.x) * disp_w, (fit.y - crop_center.y) * disp_h);
        let min_side = min(box_half.x, box_half.y) * 2.0;
        let radius = corner_r_frac * min_side;
        sd_box = sd_rounded_box(p_local, box_half, radius);

        if (shadow_op > 1e-5) {
            let s_blur = max(p.frame_style.z, px_h * 2.0);
            let s_off = p.frame_style.w;
            let sd_s = sd_rounded_box(p_local - vec2<f32>(0.0, s_off), box_half, radius);
            let s_falloff = exp(-max(sd_s, 0.0) * 2.6 / s_blur)
                          * smoothstep(s_blur * 2.2, -s_blur * 0.25, sd_s);
            var shadow_cov = shadow_op * s_falloff * clamp(p.grade.w, 0.0, 1.0);
            shadow_cov = shadow_cov * mask_cover(uv, fa);
            if (p.src.z > 0.5) {
                shadow_cov = shadow_cov * wipe_mask(uv, p.src.w, p.wipe.x, p.wipe.y);
            }
            base = mix(base, vec3<f32>(0.0), clamp(shadow_cov, 0.0, 1.0));
        }

        if (corner_r_frac > 1e-5 || border_w > 1e-5) {
            layer_shape_cov = 1.0 - smoothstep(-aa, aa, sd_box);
        }
    }

    // Outside the source, or outside the crop rect, the layer contributes
    // nothing — so lower layers, or the letterbox black, stay visible.
    if (fit.x < p.crop.x || fit.x > p.crop.z || fit.y < p.crop.y || fit.y > p.crop.w) {
        cov = 0.0;
    } else if (has_framing) {
        cov = cov * layer_shape_cov;
    }

    var col: vec3<f32>;
    let clamped_fit = clamp(fit, vec2<f32>(0.0), vec2<f32>(1.0));
    let shader_mode = i32(p.persp_3d.z + 0.5);
    if (shader_mode == 8) {
        let ov = eval_custom_overlay(
            uv,
            gid.xy,
            p.persp_3d.w,
            base,
            p.palette.rgb,
            p.border_color.rgb,
            fa,
        );
        col = clamp(ov.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
        cov = cov * clamp(ov.a, 0.0, 1.0);
    } else if (shader_mode > 0) {
        col = eval_procedural_shader(
            uv,
            gid.xy,
            shader_mode,
            p.persp_3d.w,
            p.palette.rgb,
            p.border_color.rgb,
            fa,
        );
    } else if (p.frame.w > 0.5) {
        let texel = textureSampleLevel(src_tex, samp, clamped_fit, 0.0);
        col = texel.rgb;
        // Spatial effects (6 = Gaussian blur, 7 = Unsharp sharpen) sample neighbours from src_tex.
        for (var fi = 0; fi < n_fx; fi = fi + 1) {
            let fk = i32(p.effects[fi].x + 0.5);
            let fa_amt = clamp(p.effects[fi].y, 0.0, 1.0);
            if (fk == 6 && fa_amt > 1e-4) {
                let rad = vec2<f32>(fa_amt * 12.0 / max(p.src.x, 1.0), fa_amt * 12.0 / max(p.src.y, 1.0));
                var acc = col * 0.25;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(rad.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.125;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(-rad.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.125;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(0.0, rad.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.125;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(0.0, -rad.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.125;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(rad.x, rad.y) * 0.7, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.0625;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(-rad.x, rad.y) * 0.7, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.0625;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(rad.x, -rad.y) * 0.7, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.0625;
                acc = acc + textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(-rad.x, -rad.y) * 0.7, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb * 0.0625;
                col = acc;
            } else if (fk == 7 && fa_amt > 1e-4) {
                let step_uv = vec2<f32>(1.5 / max(p.src.x, 1.0), 1.5 / max(p.src.y, 1.0));
                let blur_nb = (
                    textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(step_uv.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb +
                    textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(-step_uv.x, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb +
                    textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(0.0, step_uv.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb +
                    textureSampleLevel(src_tex, samp, clamp(clamped_fit + vec2<f32>(0.0, -step_uv.y), vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb
                ) * 0.25;
                col = clamp(col + (col - blur_nb) * (fa_amt * 2.2), vec3<f32>(0.0), vec3<f32>(1.0));
            }
        }
        // Only sources that actually carry alpha (a title, shape, or image with
        // transparency) are cut by it. Decoded video whose alpha channel is
        // left at zero would otherwise vanish entirely.
        if (p.xform_b.w > 0.5) {
            cov = cov * clamp(texel.a, 0.0, 1.0);
        }
    } else {
        col = representative(clamped_fit, p.palette.rgb);
    }

    // The keyer runs on the source picture, before anything is graded onto
    // it: that is the order a keyer sits in on a real shell, and it is why
    // grading a keyed clip afterwards cannot re-open the matte.
    cov = cov * key_cover(col);
    col = despill(col);
    // Optional LumaKey effect (index 9): removes dark pixels below threshold.
    for (var li = 0; li < n_fx; li = li + 1) {
        if (i32(p.effects[li].x + 0.5) == 9) {
            let thresh = clamp(p.effects[li].y, 0.0, 1.0);
            let l = dot(col, LUMA);
            cov = cov * smoothstep(thresh * 0.75, thresh + 0.08, l);
        }
    }

    col = grade_rgb(col, p.grade.x, p.grade.y, p.grade.z, uv);
    // The curve is the fine half of the same grade, so it runs with it —
    // after the coarse axes and before the look effects, which are
    // applied to a graded picture rather than being part of the grade.
    col = apply_lut(col);
    for (var i = 0; i < n_fx; i = i + 1) {
        col = apply_effect(col, p.effects[i].x, p.effects[i].y, uv);
    }
    if (p.tone_ext.z > 1e-4) {
        col = mix(col, vec3<f32>(1.0), clamp(p.tone_ext.z, 0.0, 1.0));
    }
    if (sheen_3d > 1e-4) {
        col = clamp(col + vec3<f32>(sheen_3d), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (border_w > 1e-5 && has_framing) {
        let inner = smoothstep(-border_w - aa, -border_w + aa, sd_box);
        let border_a = clamp(inner * p.border_color.a, 0.0, 1.0);
        col = mix(col, p.border_color.rgb, border_a);
    }
    // The shape mask is the last thing to cut coverage before the
    // transition's own: it limits where this layer lands in the frame,
    // whatever the layer's picture turned out to be.
    cov = cov * mask_cover(uv, fa);
    if (p.src.z > 0.5) {
        cov = cov * wipe_mask(uv, p.src.w, p.wipe.x, p.wipe.y);
    }

    textureStore(dst, px, vec4<f32>(mix(base, col, cov), 1.0));
}
