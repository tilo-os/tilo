//! The editor's data model: media bin, tracks, clips, project.
//!
//! `#[derive(Model)]` stores the project in the resource field by field, with media, tracks,
//! clips and markers keyed by their own ids, so members' edits merge per field. The
//! editing math (split, trim, move, ripple) lives here behind unit tests; the verbs
//! (the app's actions) run it.

use serde::{Deserialize, Serialize};
use tilo_resource::{self, Id, Identified, Keyed, Model, Ordered};
use uuid::Uuid;

use crate::curve::Curve;
use crate::media;
use crate::param::{ClipAnimation, Interp, Param};

pub type MediaId = Uuid;
pub type TrackId = Uuid;
pub type ClipId = Uuid;
pub type MarkerId = Uuid;

/// Smallest clip we allow a trim/split to produce, in seconds. Stops a
/// drag from collapsing a clip to a zero-width sliver that can't be
/// grabbed again.
pub const MIN_CLIP: f64 = 0.10;

pub use crate::angles::{CutSides, Side, SidePlacement};

/// Per-clip colour + blend filters, normalised so the sliders run 0..1 and a fresh clip is
/// the identity: `brightness`/`contrast`/`saturation` at 0.5 = unchanged, 0 = none, 1 =
/// doubled (one slider widget fits them all).
///
/// Render parameters only: the model stores them, the preview applies them, and they
/// replicate field by field.
fn half_default() -> f64 {
    0.5
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct Filters {
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    /// Exposure in 0..1 (0.5 = 0 EV, 0.0 = -2 EV, 1.0 = +2 EV).
    #[serde(default = "half_default")]
    pub exposure: f64,
    /// White-balance colour temperature in 0..1 (0.5 = neutral, <0.5 cool, >0.5 warm).
    #[serde(default = "half_default")]
    pub temperature: f64,
    /// White-balance green/magenta tint in 0..1 (0.5 = neutral).
    #[serde(default = "half_default")]
    pub tint: f64,
    /// Highlight recovery/boost in 0..1 (0.5 = neutral).
    #[serde(default = "half_default")]
    pub highlights: f64,
    /// Shadow lift/crush in 0..1 (0.5 = neutral).
    #[serde(default = "half_default")]
    pub shadows: f64,
    /// Direct lens vignette amount in 0..1 (0.0 = off).
    #[serde(default)]
    pub vignette: f64,
}

impl Default for Filters {
    fn default() -> Self {
        // 0.5 is the neutral midpoint of every grading slider; vignette starts at 0.
        Self {
            brightness: 0.5,
            contrast: 0.5,
            saturation: 0.5,
            exposure: 0.5,
            temperature: 0.5,
            tint: 0.5,
            highlights: 0.5,
            shadows: 0.5,
            vignette: 0.0,
        }
    }
}

impl Filters {
    /// Identity filters leave the frame untouched.
    pub fn is_identity(&self) -> bool {
        (self.brightness - 0.5).abs() < 1e-6
            && (self.contrast - 0.5).abs() < 1e-6
            && (self.saturation - 0.5).abs() < 1e-6
            && (self.exposure - 0.5).abs() < 1e-6
            && (self.temperature - 0.5).abs() < 1e-6
            && (self.tint - 0.5).abs() < 1e-6
            && (self.highlights - 0.5).abs() < 1e-6
            && (self.shadows - 0.5).abs() < 1e-6
            && self.vignette.abs() < 1e-6
    }
    /// Map a 0..1 slider value to a multiplier in roughly 0..2 (0.5→1.0).
    pub fn gain(v: f64) -> f64 {
        (v.clamp(0.0, 1.0) * 2.0).max(0.0)
    }
    /// Map a 0..1 exposure slider to a linear gain (0.5 → 1.0, 0.0 → 0.25, 1.0 → 4.0).
    pub fn exposure_gain(v: f64) -> f64 {
        2.0_f64.powf((v.clamp(0.0, 1.0) - 0.5) * 4.0)
    }
}

/// A stackable per-clip image effect, applied to the frame *after* the base
/// colour grade ([`Filters`]). Unlike the grade (three fixed axes), effects are
/// an ordered list the user builds: add, remove and reorder. `amount` is the
/// effect's intensity in 0..1 (1 = full).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct ClipEffect {
    /// Immutable instance identity. Unlike the kind, this distinguishes two
    /// copies of the same effect and survives reordering, so a resource/action
    /// can target the exact durable stack entry rather than a mutable index.
    #[model(readonly)]
    pub id: Uuid,
    pub kind: EffectKind,
    pub amount: f64,
}

impl ClipEffect {
    pub fn new(kind: EffectKind) -> Self {
        Self {
            id: tilo_resource::fresh_uuid(),
            kind,
            amount: kind.default_amount(),
        }
    }
}

/// The kinds of stackable effect a clip can carry. Each transforms the graded
/// colour; the preview and the (guarded) export apply them in list order.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Model, tilo_resource::JsonSchema,
)]
pub enum EffectKind {
    Grayscale,
    Sepia,
    Invert,
    Warm,
    Cool,
    Vignette,
    Blur,
    Sharpen,
    DropShadow,
    LumaKey,
}

impl EffectKind {
    pub const ALL: [EffectKind; 10] = [
        EffectKind::Grayscale,
        EffectKind::Sepia,
        EffectKind::Invert,
        EffectKind::Warm,
        EffectKind::Cool,
        EffectKind::Vignette,
        EffectKind::Blur,
        EffectKind::Sharpen,
        EffectKind::DropShadow,
        EffectKind::LumaKey,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            EffectKind::Grayscale => "grayscale",
            EffectKind::Sepia => "sepia",
            EffectKind::Invert => "invert",
            EffectKind::Warm => "warm",
            EffectKind::Cool => "cool",
            EffectKind::Vignette => "vignette",
            EffectKind::Blur => "blur",
            EffectKind::Sharpen => "sharpen",
            EffectKind::DropShadow => "drop_shadow",
            EffectKind::LumaKey => "luma_key",
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            EffectKind::Grayscale => "video-editor-effect-grayscale",
            EffectKind::Sepia => "video-editor-effect-sepia",
            EffectKind::Invert => "video-editor-effect-invert",
            EffectKind::Warm => "video-editor-effect-warm",
            EffectKind::Cool => "video-editor-effect-cool",
            EffectKind::Vignette => "video-editor-effect-vignette",
            EffectKind::Blur => "video-editor-effect-blur",
            EffectKind::Sharpen => "video-editor-effect-sharpen",
            EffectKind::DropShadow => "video-editor-effect-drop-shadow",
            EffectKind::LumaKey => "video-editor-effect-luma-key",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        Some(match s.trim().to_lowercase().as_str() {
            "grayscale" | "greyscale" | "grey" | "gray" | "b&w" => EffectKind::Grayscale,
            "sepia" => EffectKind::Sepia,
            "invert" | "negative" => EffectKind::Invert,
            "warm" => EffectKind::Warm,
            "cool" => EffectKind::Cool,
            "vignette" => EffectKind::Vignette,
            "blur" | "gaussian_blur" | "gaussian blur" => EffectKind::Blur,
            "sharpen" | "unsharp" => EffectKind::Sharpen,
            "drop_shadow" | "dropshadow" | "drop shadow" | "shadow" => EffectKind::DropShadow,
            "luma_key" | "lumakey" | "luma key" | "matte" => EffectKind::LumaKey,
            _ => return None,
        })
    }
    /// A sensible default intensity when the effect is first added.
    pub fn default_amount(self) -> f64 {
        match self {
            EffectKind::Vignette => 0.5,
            EffectKind::Blur => 0.35,
            EffectKind::Sharpen => 0.4,
            EffectKind::DropShadow => 0.55,
            EffectKind::LumaKey => 0.25,
            _ => 0.8,
        }
    }
}

/// Where a clip's picture lands inside the project frame.
///
/// The identity is the aspect-fit ("contain") placement, so a clip never touched renders as
/// before. Everything is **frame-relative** rather than pixels, so a resolution change
/// rescales a composition instead of breaking it.
///
/// Order, source to screen: crop the source, translate the anchor to the origin, scale,
/// rotate, offset by `pos`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct Transform {
    /// Horizontal scale about the anchor. 1.0 = the aspect-fit size.
    pub scale_x: f64,
    /// Vertical scale about the anchor.
    pub scale_y: f64,
    /// Offset in frame widths / heights. `(0, 0)` is centred; `(0.25, 0)`
    /// is a quarter of the frame to the right. Y grows downward, matching
    /// the frame's pixel coordinates.
    pub pos_x: f64,
    pub pos_y: f64,
    /// Clockwise rotation in degrees about the anchor.
    pub rotation: f64,
    /// The point of the source that scale and rotation pivot around and
    /// that `pos` places, in normalised source coordinates. `(0.5, 0.5)`
    /// is the centre.
    pub anchor_x: f64,
    pub anchor_y: f64,
    /// Fraction of the source cut off each edge before it is placed.
    /// Cropping removes picture; it does not move or resize what remains.
    pub crop_left: f64,
    pub crop_right: f64,
    pub crop_top: f64,
    pub crop_bottom: f64,
    /// Rounded corner radius as a fraction of the layer's shorter displayed
    /// edge (`0.0` = sharp rectangle, `0.025` ≈ 18 px on a 720p window).
    #[serde(default)]
    pub corner_radius: f64,
    /// Soft elevation shadow opacity behind the layer's rounded frame (`0.0` = off).
    #[serde(default)]
    pub shadow_opacity: f64,
    /// Softness of the elevation shadow as a fraction of the frame height.
    #[serde(default = "default_shadow_blur")]
    pub shadow_blur: f64,
    /// Vertical offset of the elevation shadow as a fraction of the frame height.
    #[serde(default = "default_shadow_offset_y")]
    pub shadow_offset_y: f64,
    /// Architectural hairline border width along the rounded frame, as a fraction
    /// of the frame height (`0.0` = off).
    #[serde(default)]
    pub border_width: f64,
    /// Straight RGBA colour of the hairline border.
    #[serde(default = "default_border_color")]
    pub border_color: [f64; 4],
    /// 3D perspective pitch around the horizontal X axis, in degrees (-45..45).
    #[serde(default)]
    pub tilt_x: f64,
    /// 3D perspective yaw around the vertical Y axis, in degrees (-45..45).
    #[serde(default)]
    pub tilt_y: f64,
}

fn default_shadow_blur() -> f64 {
    0.035
}

fn default_shadow_offset_y() -> f64 {
    0.012
}

fn default_border_color() -> [f64; 4] {
    [1.0, 1.0, 1.0, 0.14]
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            scale_x: 1.0,
            scale_y: 1.0,
            pos_x: 0.0,
            pos_y: 0.0,
            rotation: 0.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            crop_left: 0.0,
            crop_right: 0.0,
            crop_top: 0.0,
            crop_bottom: 0.0,
            corner_radius: 0.0,
            shadow_opacity: 0.0,
            shadow_blur: default_shadow_blur(),
            shadow_offset_y: default_shadow_offset_y(),
            border_width: 0.0,
            border_color: default_border_color(),
            tilt_x: 0.0,
            tilt_y: 0.0,
        }
    }
}

impl Transform {
    /// True when this transform is the plain aspect-fit — the compositor
    /// can then take its original path and the inspector can show
    /// "untransformed".
    pub fn is_identity(&self) -> bool {
        (self.scale_x - 1.0).abs() < 1e-9
            && (self.scale_y - 1.0).abs() < 1e-9
            && self.pos_x.abs() < 1e-9
            && self.pos_y.abs() < 1e-9
            && self.rotation.abs() < 1e-9
            && (self.anchor_x - 0.5).abs() < 1e-9
            && (self.anchor_y - 0.5).abs() < 1e-9
            && !self.is_cropped()
            && self.corner_radius.abs() < 1e-9
            && self.shadow_opacity.abs() < 1e-9
            && self.border_width.abs() < 1e-9
    }

    pub fn is_cropped(&self) -> bool {
        self.crop_left.abs() > 1e-9
            || self.crop_right.abs() > 1e-9
            || self.crop_top.abs() > 1e-9
            || self.crop_bottom.abs() > 1e-9
    }

    /// The visible source rect after cropping, as `(left, top, right,
    /// bottom)` in normalised source coordinates. Crops that would meet or
    /// cross are clamped so the rect always has area — a fully cropped-away
    /// clip would just be an invisible layer, and a degenerate rect would
    /// make the shader's inside-test meaningless.
    pub fn crop_rect(&self) -> (f64, f64, f64, f64) {
        let l = self.crop_left.clamp(0.0, 1.0);
        let t = self.crop_top.clamp(0.0, 1.0);
        let r = (1.0 - self.crop_right).clamp(0.0, 1.0);
        let b = (1.0 - self.crop_bottom).clamp(0.0, 1.0);
        // Keep at least a sliver in each axis.
        let (l, r) = if r - l < 1e-4 {
            (l.min(1.0 - 1e-4), l.min(1.0 - 1e-4) + 1e-4)
        } else {
            (l, r)
        };
        let (t, b) = if b - t < 1e-4 {
            (t.min(1.0 - 1e-4), t.min(1.0 - 1e-4) + 1e-4)
        } else {
            (t, b)
        };
        (l, t, r, b)
    }

    /// A picture-in-picture placement: `scale` of the frame, tucked into a
    /// corner with `inset` (in frame widths) of margin. `corner` is
    /// `(x, y)` each in `-1..1`, so `(1, -1)` is top-right.
    pub fn pip(scale: f64, corner: (f64, f64), inset: f64) -> Self {
        let s = scale.clamp(0.02, 1.0);
        // The half-extent of the scaled clip in frame units, plus the
        // margin, is how far from the centre its centre must sit.
        let off = (0.5 - s * 0.5 - inset).max(0.0);
        Self {
            scale_x: s,
            scale_y: s,
            pos_x: corner.0.clamp(-1.0, 1.0) * off,
            pos_y: corner.1.clamp(-1.0, 1.0) * off,
            ..Self::default()
        }
    }

    /// Camera zoom-to-rect: scales and pans a full-frame source so the
    /// normalised sub-rectangle `(left, top, right, bottom)` (in `0..=1`)
    /// fills the output frame uniformly.
    pub fn zoom_to_rect(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        let w = (right - left).abs().max(1e-4);
        let h = (bottom - top).abs().max(1e-4);
        let scale = (1.0 / w).min(1.0 / h);
        let cx = (left + right) * 0.5;
        let cy = (top + bottom) * 0.5;
        Self {
            scale_x: scale,
            scale_y: scale,
            pos_x: (0.5 - cx) * scale,
            pos_y: (0.5 - cy) * scale,
            ..Self::default()
        }
    }

    /// Inverse of `zoom_to_rect`: scales and positions the full source so it
    /// sits inside the normalised target viewport rectangle `(left, top, right, bottom)`.
    pub fn fit_into_rect(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        let w = (right - left).abs().clamp(1e-4, 1.0);
        let h = (bottom - top).abs().clamp(1e-4, 1.0);
        let cx = (left + right) * 0.5;
        let cy = (top + bottom) * 0.5;
        Self {
            scale_x: w,
            scale_y: h,
            pos_x: cx - 0.5,
            pos_y: cy - 0.5,
            ..Self::default()
        }
    }
}

/// `rate` is a multiplier on real time: 2.0 occupies half as long on the timeline, which is
/// why [`Clip::duration`] divides by it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct Speed {
    pub rate: f64,
    /// Play the source window backwards. The clip still occupies the same
    /// stretch of timeline; it just reads from the out-point down.
    pub reverse: bool,
}

impl Default for Speed {
    fn default() -> Self {
        Self {
            rate: 1.0,
            reverse: false,
        }
    }
}

/// Slowest and fastest rate the model accepts. Below the floor a clip's
/// timeline length explodes; above the ceiling the source is skipped so
/// coarsely that the result is noise.
pub const MIN_SPEED: f64 = 0.05;
pub const MAX_SPEED: f64 = 20.0;

impl Speed {
    pub fn new(rate: f64, reverse: bool) -> Self {
        Self {
            rate: rate.clamp(MIN_SPEED, MAX_SPEED),
            reverse,
        }
    }
    /// The rate, guaranteed usable as a divisor.
    pub fn rate(&self) -> f64 {
        if self.rate.is_finite() {
            self.rate.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        }
    }
    pub fn is_normal(&self) -> bool {
        !self.reverse && (self.rate() - 1.0).abs() < 1e-9
    }
    pub fn signed(&self) -> f64 {
        if self.reverse {
            -self.rate()
        } else {
            self.rate()
        }
    }
    /// How the rate reads in a caption: its number (`2`, `0.5`), and whether it plays
    /// backwards. The app says the words, in the window's language.
    pub fn shown(&self) -> (String, bool) {
        let r = self.rate();
        let n = if (r - r.round()).abs() < 1e-6 {
            format!("{}", r.round() as i64)
        } else {
            format!("{r:.2}")
        };
        (n, self.reverse)
    }
}

/// A colour key: the layer stops contributing wherever its picture is close enough — in
/// *chroma*, not brightness — to [`Self::color`].
///
/// Chroma rather than RGB distance is what lets a real green screen work: one cloth's lit
/// and shadowed parts differ enormously in brightness and barely in hue.
///
/// The key runs on the **source** picture, before the grade and the effect chain, so
/// grading a keyed clip does not re-open the matte.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct ChromaKey {
    pub enabled: bool,
    /// The colour to remove, in 0..1 RGB. Only its chroma is used; its
    /// brightness is ignored, which is why a swatch sampled off a lit patch
    /// of screen still keys the shadowed corners.
    pub color: [f64; 3],
    /// Chroma distance that is fully removed, 0..1. Nothing is keyed at 0.
    pub tolerance: f64,
    /// Width of the soft edge past `tolerance`, in the same units. This is
    /// what gives hair and motion blur a partial matte rather than a
    /// staircase.
    pub softness: f64,
    /// How much of the key colour is pulled back out of what survives,
    /// 0..1. Green bouncing off a subject near the screen tints
    /// them; this removes that tint without touching their brightness.
    pub spill: f64,
}

/// The colours a keyer is usually pointed at, offered as swatches. A real
/// plate is keyed by sampling it, but a plausible starting point beats an
/// empty colour well.
pub const KEY_PRESETS: [(&str, [f64; 3]); 3] = [
    ("Green", [0.06, 0.72, 0.20]),
    ("Blue", [0.06, 0.22, 0.72]),
    ("Magenta", [0.72, 0.06, 0.55]),
];

impl Default for ChromaKey {
    fn default() -> Self {
        Self {
            enabled: false,
            color: KEY_PRESETS[0].1,
            tolerance: 0.22,
            softness: 0.10,
            spill: 0.5,
        }
    }
}

impl ChromaKey {
    /// Whether this key actually removes anything. A key that is switched
    /// off, or one whose tolerance has been wound to zero, is not doing
    /// work — the compositor can skip it and the inspector says so.
    pub fn is_active(&self) -> bool {
        self.enabled && self.tolerance > 1e-6
    }

    /// BT.709 chroma of an RGB triple as `(cb, cr)`, each in -0.5..0.5.
    /// Mirrored by the shader's `chroma()` so the two cannot drift.
    pub fn chroma(rgb: [f64; 3]) -> (f64, f64) {
        let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        ((rgb[2] - y) / 1.8556, (rgb[0] - y) / 1.5748)
    }

    /// Below this brightness a pixel's hue stops meaning anything — the
    /// chroma left in near-black is noise — so the normalisation stops
    /// dividing and lets those pixels fall out of the key rather than
    /// amplifying their noise into it.
    pub const DARK_FLOOR: f64 = 0.06;

    /// Chroma normalised by brightness.
    ///
    /// Plain Cb/Cr scale with exposure, so an absolute chroma distance keys the lit cloth and
    /// keeps the shadowed part. Dividing by luma removes the exposure term, so one tolerance
    /// covers the whole cloth.
    pub fn norm_chroma(rgb: [f64; 3]) -> (f64, f64) {
        let y = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).max(Self::DARK_FLOOR);
        let (cb, cr) = Self::chroma(rgb);
        (cb / y, cr / y)
    }

    /// How far `rgb` sits from the key colour in the space the matte is
    /// cut in. `tolerance` and `softness` are measured in these units, so
    /// this is the number to reason about when choosing either.
    pub fn distance(&self, rgb: [f64; 3]) -> f64 {
        let (pb, pr) = Self::norm_chroma(rgb);
        let (kb, kr) = Self::norm_chroma(self.color);
        ((pb - kb).powi(2) + (pr - kr).powi(2)).sqrt()
    }

    /// How much of a pixel survives this key: 0 = removed, 1 = kept.
    ///
    /// The CPU twin of the shader's keyer, so a matte can be reasoned about
    /// — and tested — without a device.
    pub fn coverage(&self, rgb: [f64; 3]) -> f64 {
        if !self.is_active() {
            return 1.0;
        }
        let d = self.distance(rgb);
        let lo = self.tolerance.max(0.0);
        let hi = lo + self.softness.max(0.0);
        if d <= lo {
            return 0.0;
        }
        if d >= hi {
            return 1.0;
        }
        let u = (d - lo) / (hi - lo);
        u * u * (3.0 - 2.0 * u)
    }

    /// Pull `spill` of the key colour's chroma back out of `rgb`, leaving
    /// its brightness alone. The CPU twin of the shader's `despill`.
    pub fn despilled(&self, rgb: [f64; 3]) -> [f64; 3] {
        let amount = self.spill.clamp(0.0, 1.0);
        if !self.is_active() || amount <= 1e-6 {
            return rgb;
        }
        let (kb, kr) = Self::chroma(self.color);
        let klen = (kb * kb + kr * kr).sqrt();
        if klen < 1e-6 {
            return rgb;
        }
        let (ub, ur) = (kb / klen, kr / klen);
        let (pb, pr) = Self::chroma(rgb);
        // Only the component pointing *at* the key is spill; a pixel whose
        // chroma leans the other way is left alone.
        let along = pb * ub + pr * ur;
        if along <= 0.0 {
            return rgb;
        }
        let cb = pb - amount * along * ub;
        let cr = pr - amount * along * ur;
        let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let r = y + 1.5748 * cr;
        let b = y + 1.8556 * cb;
        let g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
        [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
    }
}

/// The shape a [`Mask`] cuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize, Model)]
pub enum MaskShape {
    /// No mask at all — the layer covers wherever its picture lands.
    #[default]
    None,
    Rect,
    Ellipse,
}

impl MaskShape {
    pub const ALL: [MaskShape; 3] = [MaskShape::None, MaskShape::Rect, MaskShape::Ellipse];

    pub fn as_str(self) -> &'static str {
        match self {
            MaskShape::None => "none",
            MaskShape::Rect => "rect",
            MaskShape::Ellipse => "ellipse",
        }
    }
    /// The catalogue message for the shape, painted on its segment.
    pub fn message(self) -> &'static str {
        match self {
            MaskShape::None => "video-editor-mask-off",
            MaskShape::Rect => "video-editor-mask-rect",
            MaskShape::Ellipse => "video-editor-mask-ellipse",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "rect" | "rectangle" | "box" => MaskShape::Rect,
            "ellipse" | "oval" | "circle" => MaskShape::Ellipse,
            _ => MaskShape::None,
        }
    }
    /// Index the shader switches on.
    pub fn index(self) -> u32 {
        match self {
            MaskShape::None => 0,
            MaskShape::Rect => 1,
            MaskShape::Ellipse => 2,
        }
    }
}

/// A feathered shape that limits where a layer contributes.
///
/// **Frame** space, not the layer's own: `x`/`y` are offsets from the frame centre and
/// `w`/`h` fractions of the frame, like [`Transform::pos_x`]. That composes with the
/// transform instead of being confounded by it, so a layer can be moved behind a stationary
/// hole and a feather keeps its width however the layer is scaled.
///
/// [`Mask::over`] seeds one onto a transform's on-screen box, for the mask *on* a picture.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct Mask {
    pub shape: MaskShape,
    /// Centre, as an offset from the frame centre in frame widths/heights.
    pub x: f64,
    pub y: f64,
    /// Full width and height, as fractions of the frame.
    pub w: f64,
    pub h: f64,
    /// Clockwise rotation of the shape, degrees.
    pub rotation: f64,
    /// Softness of the edge, 0..1 of the shape's own half-extent.
    pub feather: f64,
    /// Keep the outside instead of the inside — a hole rather than a window.
    pub invert: bool,
}

impl Default for Mask {
    fn default() -> Self {
        Self {
            shape: MaskShape::None,
            x: 0.0,
            y: 0.0,
            w: 0.6,
            h: 0.6,
            rotation: 0.0,
            feather: 0.12,
            invert: false,
        }
    }
}

impl Mask {
    pub fn is_active(&self) -> bool {
        self.shape != MaskShape::None
    }

    /// Crisp zero-feather clip-rect mask in normalised frame coordinates `(left, top, right, bottom)`.
    pub fn clip_rect(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        let w = (right - left).clamp(0.0, 1.0);
        let h = (bottom - top).clamp(0.0, 1.0);
        Self {
            shape: MaskShape::Rect,
            x: (left + right) * 0.5 - 0.5,
            y: (top + bottom) * 0.5 - 0.5,
            w,
            h,
            rotation: 0.0,
            feather: 0.0,
            invert: false,
        }
    }

    /// For a source of aspect `src_aspect` inside a frame of aspect `frame_aspect`. This is
    /// what makes "round off my picture-in-picture" one click.
    pub fn over(
        shape: MaskShape,
        transform: &Transform,
        src_aspect: f64,
        frame_aspect: f64,
    ) -> Self {
        // The aspect-fit ("contain") occupancy the compositor places at the
        // identity transform, mirrored from `composite.wgsl`.
        let (mut ox, mut oy) = (1.0_f64, 1.0_f64);
        if src_aspect > 0.0 && frame_aspect > 0.0 {
            if src_aspect > frame_aspect {
                oy = frame_aspect / src_aspect;
            } else {
                ox = src_aspect / frame_aspect;
            }
        }
        let (l, t, r, b) = transform.crop_rect();
        Self {
            shape,
            x: transform.pos_x,
            y: transform.pos_y,
            w: (ox * transform.scale_x.abs() * (r - l)).clamp(0.02, 4.0),
            h: (oy * transform.scale_y.abs() * (b - t)).clamp(0.02, 4.0),
            rotation: transform.rotation,
            ..Self::default()
        }
    }

    /// How much of the frame point `(u, v)` — in 0..1 frame coordinates —
    /// this mask keeps. The CPU twin of the shader's `mask_cover`.
    pub fn coverage(&self, u: f64, v: f64, frame_aspect: f64) -> f64 {
        if !self.is_active() {
            return 1.0;
        }
        let fa = if frame_aspect > 1e-6 {
            frame_aspect
        } else {
            1.0
        };
        let dx = u - 0.5 - self.x;
        let dy = v - 0.5 - self.y;
        // Rotate in aspect-corrected space so a rotated shape is not sheared.
        let (ax, ay) = (dx * fa, dy);
        let ang = -self.rotation.to_radians();
        let (ca, sa) = (ang.cos(), ang.sin());
        let (rx, ry) = (ax * ca - ay * sa, ax * sa + ay * ca);
        let hw = (self.w * 0.5 * fa).abs().max(1e-6);
        let hh = (self.h * 0.5).abs().max(1e-6);
        let (qx, qy) = (rx / hw, ry / hh);
        // A feather of zero would make the edge a step, which aliases; the
        // floor keeps it one narrow band wide instead.
        let f = self.feather.clamp(1e-3, 1.0);
        let edge = |t: f64| {
            let u = ((t - (1.0 - f)) / f).clamp(0.0, 1.0);
            1.0 - u * u * (3.0 - 2.0 * u)
        };
        let inside = match self.shape {
            MaskShape::Rect => edge(qx.abs()) * edge(qy.abs()),
            MaskShape::Ellipse => edge((qx * qx + qy * qy).sqrt()),
            MaskShape::None => 1.0,
        };
        if self.invert { 1.0 - inside } else { inside }
    }
}

/// A named point of interest, at a time. Timeline markers hang off the
/// project in absolute seconds; clip markers hang off a clip in clip-local
/// seconds so they travel with the footage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct Marker {
    #[model(readonly)]
    pub id: Uuid,
    /// Seconds. Absolute for a project marker, clip-local for a clip one.
    pub t: f64,
    #[model(label)]
    pub name: String,
    /// Palette slot, resolved to a real colour by the theme — the model
    /// never stores raw RGB, so markers restyle with the OS.
    pub palette: u8,
    /// Optional free-text note.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl Marker {
    pub fn new(t: f64, name: impl Into<String>, palette: u8) -> Self {
        Self {
            id: tilo_resource::fresh_uuid(),
            t,
            name: name.into(),
            palette,
            note: String::new(),
        }
    }
}

/// Horizontal placement of a title's lines within its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Model)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl TextAlign {
    pub const ALL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];
    pub fn as_str(self) -> &'static str {
        match self {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
        }
    }
    /// The catalogue message for the alignment, painted on its segment.
    pub fn message(self) -> &'static str {
        match self {
            TextAlign::Left => "video-editor-align-left",
            TextAlign::Center => "video-editor-align-centre",
            TextAlign::Right => "video-editor-align-right",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "left" => TextAlign::Left,
            "right" => TextAlign::Right,
            _ => TextAlign::Center,
        }
    }
}

/// A title: the text of a text source and how it is set.
///
/// Sizes are fractions of the **frame height**, so a title composed against 1080p still reads
/// on 4K. The colour is stored explicitly, being authored content rather than chrome.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct TextSource {
    pub content: String,
    /// Cap height as a fraction of the frame height. 0.1 ≈ 108px at 1080p.
    pub size: f64,
    /// Straight (non-premultiplied) sRGB in 0..1, plus alpha.
    pub color: [f64; 4],
    pub align: TextAlign,
    /// Font family. Empty means "the system's default sans", which is what
    /// a box with no fonts installed can actually honour.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub font: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// Opacity of a backing plate behind the text, 0 = none.
    /// When `plate_padding > 0`, draws a tight rounded plate around the text
    /// block; otherwise covers the full frame.
    #[serde(default)]
    pub backdrop: f64,
    /// Optional explicit font weight (400 regular, 500 medium, 600 semibold,
    /// 700 bold). `0` falls back to `bold` (700 when true, 400 when false).
    #[serde(default)]
    pub weight: u16,
    /// Letter-spacing in `em` (e.g. `-0.035` for tight display headlines,
    /// `0.06` for spaced mono kickers).
    #[serde(default)]
    pub tracking: f64,
    /// Line-height multiplier (`<= 0.0` defaults to `1.25`).
    #[serde(default)]
    pub line_height: f64,
    /// Straight RGBA colour of the backdrop or backing plate (defaults to black).
    #[serde(default = "default_backdrop_color")]
    pub backdrop_color: [f64; 4],
    /// Padding around the text block when drawing a fitted backing plate, as a
    /// fraction of the frame height (`0.0` = full-frame backdrop).
    #[serde(default)]
    pub plate_padding: f64,
    /// Corner radius of the fitted backing plate, as a fraction of the frame height.
    #[serde(default = "default_plate_radius")]
    pub plate_radius: f64,
}

fn default_backdrop_color() -> [f64; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

fn default_plate_radius() -> f64 {
    0.012
}

impl Default for TextSource {
    fn default() -> Self {
        Self {
            content: String::new(),
            size: 0.12,
            color: [1.0, 1.0, 1.0, 1.0],
            align: TextAlign::Center,
            font: String::new(),
            bold: true,
            italic: false,
            backdrop: 0.0,
            weight: 0,
            tracking: 0.0,
            line_height: 0.0,
            backdrop_color: default_backdrop_color(),
            plate_padding: 0.0,
            plate_radius: default_plate_radius(),
        }
    }
}

impl TextSource {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }
    /// A cache key covering everything that changes the rasterised picture.
    /// The frame size is the caller's to add.
    pub fn raster_key(&self) -> String {
        format!(
            "{}|{:.5}|{:?}|{}|{}|{}|{}|{:.4}|{}|{:.4}|{:.4}|{:?}|{:.4}|{:.4}",
            self.content,
            self.size,
            self.color,
            self.align.as_str(),
            self.font,
            self.bold,
            self.italic,
            self.backdrop,
            self.weight,
            self.tracking,
            self.line_height,
            self.backdrop_color,
            self.plate_padding,
            self.plate_radius,
        )
    }
}

/// A vector/geometric motion-graphics shape rasterised directly by the compositor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct ShapeSource {
    /// `"rect"`, `"circle"`, `"triangle"`, `"pill"`, `"bar"`, or `"ring"`.
    #[serde(default = "default_shape_kind")]
    pub kind: String,
    /// Straight sRGB + alpha fill colour in 0..1.
    #[serde(default = "default_shape_fill")]
    pub fill: [f64; 4],
    /// Straight sRGB + alpha stroke colour in 0..1.
    #[serde(default = "default_shape_stroke")]
    pub stroke: [f64; 4],
    /// Stroke width as a fraction of frame height (`0.0` = no stroke).
    #[serde(default)]
    pub stroke_width: f64,
    /// Corner radius as a fraction of the shape's shorter side (`0.0` = sharp).
    #[serde(default = "default_shape_radius")]
    pub corner_radius: f64,
    /// Project WGSL. A `shader_custom` generator defines
    /// `fn custom_shader(uv: vec2<f32>, px: vec2<u32>, t: f32, primary: vec3<f32>, accent: vec3<f32>, fa: f32, grain: f32) -> vec3<f32>`.
    /// A `shader_custom_overlay` defines `custom_overlay` with an extra `base: vec3<f32>`
    /// after `t` (the RGB underneath), returning straight RGBA as `vec4<f32>`.
    /// Both can call `sample_backdrop(uv)` at normalized frame coordinates.
    #[serde(default)]
    pub shader_wgsl: String,
}

fn default_shape_kind() -> String {
    "rect".to_owned()
}

fn default_shape_fill() -> [f64; 4] {
    [0.88, 0.24, 0.20, 1.0]
}

fn default_shape_stroke() -> [f64; 4] {
    [1.0, 1.0, 1.0, 1.0]
}

fn default_shape_radius() -> f64 {
    0.04
}

impl Default for ShapeSource {
    fn default() -> Self {
        Self {
            kind: default_shape_kind(),
            fill: default_shape_fill(),
            stroke: default_shape_stroke(),
            stroke_width: 0.0,
            corner_radius: default_shape_radius(),
            shader_wgsl: String::new(),
        }
    }
}

impl ShapeSource {
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            ..Self::default()
        }
    }

    pub fn raster_key(&self) -> String {
        format!(
            "shape|{}|{:?}|{:?}|{:.4}|{:.4}|{}",
            self.kind,
            self.fill,
            self.stroke,
            self.stroke_width,
            self.corner_radius,
            self.shader_wgsl.len()
        )
    }
}

/// What a piece of source media is. Drives the bin icon, whether it
/// lands on a video or audio track by default, and which inspector
/// controls (opacity vs. volume) apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Model)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    /// A title. Its picture is rasterised from the item's [`TextSource`]
    /// rather than decoded from a file, so it has no path to hydrate.
    Text,
    /// A Bauhaus geometric motion-graphics shape, rasterised from [`ShapeSource`].
    Shape,
}

impl MediaKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Video => "video",
            MediaKind::Audio => "audio",
            MediaKind::Image => "image",
            MediaKind::Text => "text",
            MediaKind::Shape => "shape",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "audio" => MediaKind::Audio,
            "image" => MediaKind::Image,
            "text" => MediaKind::Text,
            "shape" => MediaKind::Shape,
            _ => MediaKind::Video,
        }
    }
    pub fn is_visual(self) -> bool {
        matches!(
            self,
            MediaKind::Video | MediaKind::Image | MediaKind::Text | MediaKind::Shape
        )
    }
    /// Is this media's picture generated from the document rather than
    /// decoded from bytes? A generated source is never "un-hydrated" — it
    /// is always available, on any peer, with no decoder.
    pub fn is_generated(self) -> bool {
        matches!(self, MediaKind::Text | MediaKind::Shape)
    }
    pub fn message(self) -> &'static str {
        match self {
            MediaKind::Video => "video-editor-kind-video",
            MediaKind::Audio => "video-editor-kind-audio",
            MediaKind::Image => "video-editor-kind-image",
            MediaKind::Text => "video-editor-kind-title",
            MediaKind::Shape => "video-editor-kind-shape",
        }
    }
}

/// A track is a horizontal row of the timeline. Video tracks stack above audio tracks;
/// `index` orders within a kind (V1 below V2, A1 above A2).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Model, tilo_resource::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    Video,
    Audio,
}

impl TrackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "audio" => TrackKind::Audio,
            _ => TrackKind::Video,
        }
    }
}

/// Edit-point transition applied at a clip's head. `None` is a hard cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Model)]
pub enum Transition {
    None,
    CrossDissolve,
    FadeIn,
    DipToBlack,
    Wipe,
    DipToWhite,
    WipeRight,
    WipeUp,
    WipeDown,
    SlideLeft,
    SlideRight,
    ZoomIn,
}

impl Transition {
    pub const ALL: [Transition; 12] = [
        Transition::None,
        Transition::CrossDissolve,
        Transition::FadeIn,
        Transition::DipToBlack,
        Transition::DipToWhite,
        Transition::Wipe,
        Transition::WipeRight,
        Transition::WipeUp,
        Transition::WipeDown,
        Transition::SlideLeft,
        Transition::SlideRight,
        Transition::ZoomIn,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Transition::None => "none",
            Transition::CrossDissolve => "dissolve",
            Transition::FadeIn => "fade",
            Transition::DipToBlack => "dip",
            Transition::DipToWhite => "dip_white",
            Transition::Wipe => "wipe",
            Transition::WipeRight => "wipe_right",
            Transition::WipeUp => "wipe_up",
            Transition::WipeDown => "wipe_down",
            Transition::SlideLeft => "slide_left",
            Transition::SlideRight => "slide_right",
            Transition::ZoomIn => "zoom",
        }
    }
    /// The catalogue message for the transition, painted on its segment.
    pub fn message(self) -> &'static str {
        match self {
            Transition::None => "video-editor-transition-cut",
            Transition::CrossDissolve => "video-editor-transition-dissolve",
            Transition::FadeIn => "video-editor-transition-fade",
            Transition::DipToBlack => "video-editor-transition-dip",
            Transition::DipToWhite => "video-editor-transition-dip-white",
            Transition::Wipe => "video-editor-transition-wipe",
            Transition::WipeRight => "video-editor-transition-wipe-right",
            Transition::WipeUp => "video-editor-transition-wipe-up",
            Transition::WipeDown => "video-editor-transition-wipe-down",
            Transition::SlideLeft => "video-editor-transition-slide-left",
            Transition::SlideRight => "video-editor-transition-slide-right",
            Transition::ZoomIn => "video-editor-transition-zoom",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "dissolve" => Transition::CrossDissolve,
            "fade" => Transition::FadeIn,
            "dip" => Transition::DipToBlack,
            "dip_white" => Transition::DipToWhite,
            "wipe" | "wipe_left" => Transition::Wipe,
            "wipe_right" => Transition::WipeRight,
            "wipe_up" => Transition::WipeUp,
            "wipe_down" => Transition::WipeDown,
            "slide_left" | "slide" => Transition::SlideLeft,
            "slide_right" => Transition::SlideRight,
            "zoom" | "zoom_in" => Transition::ZoomIn,
            _ => Transition::None,
        }
    }
}

/// An imported source clip sitting in the media bin. `duration` is the
/// full source length; clips reference a sub-range of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct MediaItem {
    #[model(readonly)]
    pub id: MediaId,
    #[model(label)]
    pub name: String,
    pub kind: MediaKind,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// Palette slot (0..N) used to tint the bin thumbnail and timeline
    /// clip body. Resolved to a real `Color` from the active theme — the
    /// model never stores raw RGB so theming stays OS-controlled.
    pub palette: u8,
    /// Workspace-relative path to the source bytes on the P2P FUSE
    /// (`/var/workspace/<path>`), or the content reference a source imported
    /// from the workspace's content store is read by. This — not the bytes —
    /// is what the CRDT replicates; the decode path hydrates the bytes on
    /// demand. See [`crate::media`] for the boundary.
    pub path: String,
    /// The title's text and styling, for a [`MediaKind::Text`] item. `None`
    /// for every decoded source — a title is the one media whose picture
    /// comes out of the document instead of out of a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextSource>,
    /// The vector shape definition for a [`MediaKind::Shape`] item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<ShapeSource>,
    /// Whether a *picture* source also carries a sound track, so the mixer can find it: a
    /// video file lands on a video track, and reading only audio tracks made a talking-head
    /// clip silent in the preview and in the export.
    ///
    /// False for a still and for a sound-only file, which land on an audio track. Also false
    /// for a container the probe does not parse: "no sound track was found", not "there is
    /// none".
    #[serde(default)]
    pub has_audio: bool,
}

impl Default for MediaItem {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            name: String::new(),
            kind: MediaKind::Video,
            has_audio: false,
            duration: 0.0,
            width: 0,
            height: 0,
            fps: 30.0,
            palette: 0,
            path: String::new(),
            text: None,
            shape: None,
        }
    }
}

impl MediaItem {
    /// Resolve this item's bytes through the FUSE-media boundary, reporting
    /// where they live and whether they're hydrated. The one place a
    /// reference becomes a (possibly-local) file.
    pub fn source(&self) -> media::MediaSource {
        media::resolve(&self.path)
    }
}

impl Track {
    /// A track's mix is inside the range a fader and a panner can reach.
    pub(crate) fn valid(&self) -> Result<(), tilo_resource::Refusal> {
        if !(MIN_GAIN_DB..=MAX_GAIN_DB).contains(&self.gain_db) {
            return Err(tilo_resource::Refusal::new(format!(
                "a track's gain is between {MIN_GAIN_DB} and {MAX_GAIN_DB} dB"
            )));
        }
        if !(-1.0..=1.0).contains(&self.pan) {
            return Err(tilo_resource::Refusal::new(
                "a track's pan is between -1 and 1",
            ));
        }
        Ok(())
    }
}

/// A track instance in the timeline.
#[allow(
    clippy::struct_excessive_bools,
    reason = "Track holds four independent timeline toggle states: muted, locked, solo, ducking"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Model)]
#[model(check = Track::valid)]
pub struct Track {
    #[model(readonly)]
    pub id: TrackId,
    #[model(label)]
    pub name: String,
    pub kind: TrackKind,
    pub index: u32,
    pub muted: bool,
    pub locked: bool,
    /// Solo: while any track is soloed, only soloed tracks of that kind are
    /// heard/seen. Defaults false, and `#[serde(default)]` so a project
    /// written before solo existed still loads.
    #[serde(default)]
    pub solo: bool,
    /// The track's fader, in **decibels**, `0.0` being unity.
    ///
    /// Decibels rather than a fraction because a linear fader puts -6 dB half way along and
    /// crushes the useful range into the top fifth. Defaults to `0.0` with `#[serde(default)]`,
    /// so a project written before faders existed loads at unity.
    #[serde(default)]
    pub gain_db: f64,
    /// Where the track sits across the stereo field: `-1` hard left, `0`
    /// centre, `+1` hard right. Defaults to centre for the same reason.
    #[serde(default)]
    pub pan: f64,
    /// 3-band EQ preset: `""`/`"flat"`, `"voice"`, `"music_bed"`, `"broadcast"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub eq_preset: String,
    /// Auto-duck this track by -12 dB whenever another audio/dialogue track is active.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ducking: bool,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            name: String::new(),
            kind: TrackKind::Video,
            index: 1,
            muted: false,
            locked: false,
            solo: false,
            gain_db: 0.0,
            pan: 0.0,
            eq_preset: String::new(),
            ducking: false,
        }
    }
}

/// The quietest fader position, below which the track is **off** rather than
/// merely quiet. -60 dB is a thousandth of full scale: past it nothing is
/// audible under anything else, and a fader that crawled on toward -∞ would
/// spend most of its travel on differences nobody can hear.
pub const MIN_GAIN_DB: f64 = -60.0;

/// **+12 dB is four times unity.** A fader with no ceiling can destroy a mix by accident, and
/// +12 is where the shells land: it is the most a recorded signal usefully takes. Above unity
/// has to be reachable, since a voiceover under music is unmixable if the only direction is
/// down.
pub const MAX_GAIN_DB: f64 = 12.0;

/// A fader position as a linear amplitude multiplier.
///
/// At or below [`MIN_GAIN_DB`] this is exactly `0.0`: the bottom of the track
/// is silence, not a very small number, so a track turned all the way down
/// contributes nothing at all rather than a rounding error.
pub fn db_to_linear(db: f64) -> f64 {
    if !db.is_finite() || db <= MIN_GAIN_DB {
        return 0.0;
    }
    10f64.powf(db / 20.0)
}

pub fn linear_to_db(gain: f64) -> f64 {
    if gain <= 0.0 {
        return MIN_GAIN_DB;
    }
    (20.0 * gain.log10()).max(MIN_GAIN_DB)
}

impl Track {
    /// This track's fader as a linear multiplier, clamped to the range the
    /// control offers. A value outside it can only arrive from a peer running
    /// a build with a different ceiling, and honouring it would let one
    /// member hear a mix nobody else can reach.
    pub fn gain(&self) -> f64 {
        db_to_linear(self.gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB))
    }

    /// The pan matrix: what this track's signal is multiplied by in each channel.
    ///
    /// The **0 dB pan law**: the channel panned toward stays at unity and the other is
    /// attenuated. A constant-power law would make the ends 3 dB louder than the centre, and a
    /// law that can raise a level can turn a mix just under full scale into one that clips.
    /// The price is that a hard-panned mono source is about 3 dB quieter than a centred one.
    ///
    /// On stereo material this acts as a balance.
    pub fn pan_gains(&self) -> (f64, f64) {
        let p = self.pan.clamp(-1.0, 1.0);
        (1.0 - p.max(0.0), 1.0 + p.min(0.0))
    }

    /// How the fader reads on screen: `"0.0 dB"`, `"+4.5 dB"`, `"-12.0 dB"`,
    /// and `"-∞"` at the bottom stop, where the track is off.
    pub fn gain_words(&self) -> String {
        let db = self.gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        if db <= MIN_GAIN_DB {
            return "-∞ dB".into();
        }
        format!("{db:+.1} dB")
    }

    /// How the pan reads: `"C"` at centre, `"L40"` / `"R25"` either side —
    /// the notation every shell uses, and shorter than any sentence.
    pub fn pan_words(&self) -> String {
        let p = self.pan.clamp(-1.0, 1.0);
        let n = (p.abs() * 100.0).round();
        if n < 0.5 {
            return "C".into();
        }
        if p < 0.0 {
            format!("L{n:.0}")
        } else {
            format!("R{n:.0}")
        }
    }

    /// Whether this track is anywhere other than unity and centre — what a
    /// summary line has to mention and a resting track does not.
    pub fn mix_is_set(&self) -> bool {
        self.gain_db.abs() > 1e-9 || self.pan.abs() > 1e-9
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Model)]
pub struct Clip {
    #[model(readonly)]
    pub id: ClipId,
    pub track: TrackId,
    pub media: MediaId,
    /// Timeline position of the clip's left edge, seconds.
    pub start: f64,
    /// Source in-point, seconds into the media.
    pub in_point: f64,
    /// Source out-point, seconds into the media.
    pub out_point: f64,
    pub opacity: f64,
    pub volume: f64,
    /// Per-clip stereo pan (`-1` hard left, `0` centre, `+1` hard right), summed with track pan.
    #[serde(default)]
    pub pan: f64,
    pub transition: Transition,
    pub palette: u8,
    /// Per-clip colour grade. Identity by default.
    #[serde(default)]
    pub filters: Filters,
    /// Tone curves, applied straight after the three grade axes. The
    /// straight line by default, which is why an untouched clip binds no
    /// lookup table at all — see [`crate::curve`].
    #[serde(default, skip_serializing_if = "Curve::is_identity")]
    pub curves: Curve,
    /// Fade-in length in seconds (audio ramp / video dip from black at the
    /// head). 0 = no fade.
    #[serde(default)]
    pub fade_in: f64,
    /// Fade-out length in seconds at the tail. 0 = no fade.
    #[serde(default)]
    pub fade_out: f64,
    /// Length of this clip's incoming transition, seconds. `0.0` means "use
    /// the default" — read it through [`Clip::transition_len`], never raw, so
    /// a clip written before the field existed still gets a sensible ramp
    /// instead of an instant cut.
    #[serde(default)]
    pub transition_duration: f64,
    /// Ordered stack of image effects applied after the base grade.
    #[serde(default)]
    pub effects: Ordered<ClipEffect>,
    /// Where the picture lands in the frame: crop, scale, rotation,
    /// position, anchor. Identity is the aspect-fit the compositor has
    /// always drawn, so an untouched clip is pixel-identical to before.
    #[serde(default)]
    pub transform: Transform,
    /// Playback rate and direction. Normal by default.
    #[serde(default)]
    pub speed: Speed,
    /// Colour key. Disabled by default.
    #[serde(default)]
    pub key: ChromaKey,
    /// Shape mask limiting where this layer contributes.
    #[serde(default)]
    pub mask: Mask,
    /// Keyframe curves. A parameter with a curve here ignores its constant
    /// field — see [`Clip::param_at`], the one api every reader goes
    /// through.
    #[serde(default, skip_serializing_if = "ClipAnimation::is_empty")]
    pub anim: ClipAnimation,
    /// Markers pinned to this clip, in clip-local seconds.
    #[serde(default)]
    pub markers: Keyed<Marker>,
    /// Which **link group** this clip belongs to. Two clips carrying the same id are one
    /// shot's picture and sound, which move, trim, split, delete and re-time together.
    ///
    /// A shared group id rather than "my partner is clip X": a pointer has to be repaired when
    /// one half is deleted, and in a resource two people edit that repair is a conflict. A group
    /// id degrades safely — one member is indistinguishable from unlinked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Uuid>,
    /// True when this picture clip's own sound has been split off onto an audio clip, so the
    /// mixer must not also read it here.
    ///
    /// Not the same question as "am I linked": unlinking would then double the sound, and
    /// linking a music bed to a shot must not silence the shot. Only splitting the sound off
    /// moves where it comes from.
    ///
    /// False in every project written before linked audio existed, which is why those still
    /// play.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sound_split: bool,
    /// Unlinking clears **this**, not [`Self::link`], so the group survives as a resource of
    /// what came from one placement: that is what answers "is this shot's sound already on
    /// the timeline". Clearing the id instead offered "Split off audio" again on an unlinked
    /// clip and made a duplicate.
    ///
    /// Defaults true, so a clip with no group behaves as it always did.
    #[serde(default = "yes_default", skip_serializing_if = "is_true")]
    pub link_follows: bool,
}

/// `serde(default)` for a `bool` that defaults to true.
pub(crate) fn yes_default() -> bool {
    true
}

/// `skip_serializing_if` for a `bool` that defaults to true.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's `skip_serializing_if` hands the field over by reference"
)]
fn is_true(b: &bool) -> bool {
    *b
}

/// `skip_serializing_if` for a `bool` that defaults to false.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's `skip_serializing_if` hands the field over by reference"
)]
fn is_false(b: &bool) -> bool {
    !*b
}

impl Default for Clip {
    /// A blank clip, chiefly so callers can write `..Default::default()`
    /// and stop having to change every literal when the model grows.
    fn default() -> Self {
        Self {
            id: Uuid::nil(),
            track: Uuid::nil(),
            media: Uuid::nil(),
            start: 0.0,
            in_point: 0.0,
            out_point: 0.0,
            opacity: 1.0,
            volume: 1.0,
            pan: 0.0,
            transition: Transition::None,
            palette: 0,
            filters: Filters::default(),
            curves: Curve::default(),
            fade_in: 0.0,
            fade_out: 0.0,
            transition_duration: 0.0,
            effects: Ordered::new(),
            transform: Transform::default(),
            speed: Speed::default(),
            key: ChromaKey::default(),
            mask: Mask::default(),
            anim: ClipAnimation::default(),
            markers: Keyed::new(),
            link: None,
            link_follows: true,
            sound_split: false,
        }
    }
}

pub const DEFAULT_TRANSITION_SECS: f64 = 0.6;

/// How close a keyframe has to be to an instant to count as sitting *on*
/// it: half a frame at 60fps. One constant so "is there a key here",
/// "remove the key here" and "re-shape the key here" can never disagree
/// about which key they mean.
pub const KEY_TOL: f64 = 1.0 / 60.0;

impl Clip {
    /// The effective length of this clip's incoming transition: its own
    /// `transition_duration` when set, else [`DEFAULT_TRANSITION_SECS`], and
    /// never longer than the clip itself — a ramp cannot outlast the footage
    /// it ramps into.
    pub fn transition_len(&self) -> f64 {
        let want = if self.transition_duration > 0.0 {
            self.transition_duration
        } else {
            DEFAULT_TRANSITION_SECS
        };
        want.min(self.duration()).max(0.0)
    }

    /// The length of the *source* window this clip reads, seconds. Speed
    /// does not change it — a 4-second window is 4 seconds of footage
    /// however fast it is played.
    pub fn source_span(&self) -> f64 {
        (self.out_point - self.in_point).max(0.0)
    }

    /// On-timeline length, seconds.
    ///
    /// Speed divides it: play a 4-second window at 2× and it occupies 2
    /// seconds of timeline. At the default rate of 1.0 this is exactly the
    /// source window, so nothing that predates speed changes behaviour.
    pub fn duration(&self) -> f64 {
        self.source_span() / self.speed.rate()
    }
    /// Timeline position of the clip's right edge, seconds.
    pub fn end(&self) -> f64 {
        self.start + self.duration()
    }
    /// True inside the half-open timeline span. A saved edit, an accumulated
    /// duration and a frame index can put the same cut a few ULPs apart.
    /// Treat a tie at either edge as belonging to the incoming clip.
    pub fn covers(&self, t: f64) -> bool {
        let reached = |edge: f64| {
            t >= edge || (edge.is_finite() && edge - t <= 8.0 * f64::EPSILON * edge.abs().max(1.0))
        };
        reached(self.start) && !reached(self.end())
    }

    /// Append an effect of `kind` (at its default intensity) to the stack.
    pub fn add_effect(&mut self, kind: EffectKind) {
        self.effects.push(ClipEffect::new(kind));
    }

    /// The current index of one immutable effect instance.
    pub fn effect_index(&self, id: Uuid) -> Option<usize> {
        self.effects.iter().position(|effect| effect.id == id)
    }

    /// Remove the named effect instance. A stale id is a no-op rather than a
    /// chance to remove whichever row slid into its old position.
    pub fn remove_effect_id(&mut self, id: Uuid) -> bool {
        let Some(index) = self.effect_index(id) else {
            return false;
        };
        self.remove_effect(index);
        true
    }

    /// Move the named effect instance one slot toward the beginning/end of
    /// the stack. Its animation curve names it by id, so it moves along.
    pub fn move_effect_id(&mut self, id: Uuid, up: bool) -> bool {
        let Some(index) = self.effect_index(id) else {
            return false;
        };
        let target = if up {
            index.checked_sub(1)
        } else {
            (index + 1 < self.effects.len()).then_some(index + 1)
        };
        let Some(target) = target else {
            return false;
        };
        self.effects.swap(index, target);
        true
    }
    /// Remove the effect at `idx` (no-op if out of range).
    pub fn remove_effect(&mut self, idx: usize) {
        if idx < self.effects.len() {
            let removed = self.effects.remove(idx);
            self.anim.forget_effect(removed.id);
        }
    }

    pub fn clear_effects(&mut self) {
        self.effects.clear();
        self.anim.clear_effect_slots();
    }

    /// Envelope gain in 0..1 from the fade-in / fade-out ramps at timeline
    /// time `t`. 1.0 in the clip's steady middle; ramps linearly across the
    /// `fade_in`/`fade_out` regions. Used by both the preview (video dip)
    /// and the (guarded) audio mix.
    pub fn envelope(&self, t: f64) -> f64 {
        let into = t - self.start;
        let dur = self.duration();
        if dur <= 0.0 {
            return 1.0;
        }
        let mut g: f64 = 1.0;
        if self.fade_in > 1e-6 && into < self.fade_in {
            g = g.min((into / self.fade_in).clamp(0.0, 1.0));
        }
        if self.fade_out > 1e-6 {
            let from_end = dur - into;
            if from_end < self.fade_out {
                g = g.min((from_end / self.fade_out).clamp(0.0, 1.0));
            }
        }
        g.clamp(0.0, 1.0)
    }

    /// The constant this parameter falls back to when it has no curve.
    ///
    /// `EffectAmount` past the end of the stack has no constant either;
    /// the caller treats `None` as "there is nothing to drive".
    pub fn param_const(&self, param: Param) -> Option<f64> {
        Some(match param {
            Param::Opacity => self.opacity,
            Param::Volume => self.volume,
            Param::Brightness => self.filters.brightness,
            Param::Contrast => self.filters.contrast,
            Param::Saturation => self.filters.saturation,
            Param::ScaleX => self.transform.scale_x,
            Param::ScaleY => self.transform.scale_y,
            Param::PosX => self.transform.pos_x,
            Param::PosY => self.transform.pos_y,
            Param::Rotation => self.transform.rotation,
            Param::TiltX => self.transform.tilt_x,
            Param::TiltY => self.transform.tilt_y,
            Param::KeyTolerance => self.key.tolerance,
            Param::KeySoftness => self.key.softness,
            Param::KeySpill => self.key.spill,
            Param::MaskX => self.mask.x,
            Param::MaskY => self.mask.y,
            Param::MaskW => self.mask.w,
            Param::MaskH => self.mask.h,
            Param::MaskRotation => self.mask.rotation,
            Param::MaskFeather => self.mask.feather,
            Param::CurveMix => self.curves.mix,
            Param::AnchorX => self.transform.anchor_x,
            Param::AnchorY => self.transform.anchor_y,
            Param::CropLeft => self.transform.crop_left,
            Param::CropRight => self.transform.crop_right,
            Param::CropTop => self.transform.crop_top,
            Param::CropBottom => self.transform.crop_bottom,
            Param::CornerRadius => self.transform.corner_radius,
            Param::ShadowOpacity => self.transform.shadow_opacity,
            Param::BorderWidth => self.transform.border_width,
            Param::Exposure => self.filters.exposure,
            Param::Temperature => self.filters.temperature,
            Param::Tint => self.filters.tint,
            Param::Highlights => self.filters.highlights,
            Param::Shadows => self.filters.shadows,
            Param::Vignette => self.filters.vignette,
            Param::AudioPan => self.pan,
            Param::EffectAmount(id) => self.effects.iter().find(|e| e.id == id)?.amount,
        })
    }

    /// The write-side twin of [`Self::param_const`]. Silently ignores an `EffectAmount` past
    /// the end of the stack, as reading one returns `None`.
    ///
    /// This writes the constant only; a caller editing an *animated* parameter wants
    /// [`Self::set_key_at`], or the curve overrides what it wrote.
    pub fn set_param_const(&mut self, param: Param, v: f64) {
        match param {
            Param::Opacity => self.opacity = v,
            Param::Volume => self.volume = v,
            Param::Brightness => self.filters.brightness = v,
            Param::Contrast => self.filters.contrast = v,
            Param::Saturation => self.filters.saturation = v,
            Param::ScaleX => self.transform.scale_x = v,
            Param::ScaleY => self.transform.scale_y = v,
            Param::PosX => self.transform.pos_x = v,
            Param::PosY => self.transform.pos_y = v,
            Param::Rotation => self.transform.rotation = v,
            Param::TiltX => self.transform.tilt_x = v.clamp(-45.0, 45.0),
            Param::TiltY => self.transform.tilt_y = v.clamp(-45.0, 45.0),
            Param::KeyTolerance => self.key.tolerance = v,
            Param::KeySoftness => self.key.softness = v,
            Param::KeySpill => self.key.spill = v,
            Param::MaskX => self.mask.x = v,
            Param::MaskY => self.mask.y = v,
            Param::MaskW => self.mask.w = v,
            Param::MaskH => self.mask.h = v,
            Param::MaskRotation => self.mask.rotation = v,
            Param::MaskFeather => self.mask.feather = v,
            Param::CurveMix => self.curves.mix = v,
            Param::AnchorX => self.transform.anchor_x = v,
            Param::AnchorY => self.transform.anchor_y = v,
            Param::CropLeft => self.transform.crop_left = v,
            Param::CropRight => self.transform.crop_right = v,
            Param::CropTop => self.transform.crop_top = v,
            Param::CropBottom => self.transform.crop_bottom = v,
            Param::CornerRadius => self.transform.corner_radius = v,
            Param::ShadowOpacity => self.transform.shadow_opacity = v,
            Param::BorderWidth => self.transform.border_width = v,
            Param::Exposure => self.filters.exposure = v,
            Param::Temperature => self.filters.temperature = v,
            Param::Tint => self.filters.tint = v,
            Param::Highlights => self.filters.highlights = v,
            Param::Shadows => self.filters.shadows = v,
            Param::Vignette => self.filters.vignette = v,
            Param::AudioPan => self.pan = v,
            Param::EffectAmount(id) => {
                if let Some(e) = self.effects.find_mut(&key(id)) {
                    e.amount = v;
                }
            }
        }
    }

    /// Keying it when it is animated and writing its constant when it is not: what a slider
    /// drag calls, and why keying a parameter once turns every later drag into a new
    /// keyframe.
    pub fn set_param_at(&mut self, param: Param, playhead: f64, v: f64) {
        if self.anim.is_animated(param) {
            let interp = self.key_interp_at(param, playhead).unwrap_or_default();
            self.set_key_at(param, playhead, v, interp);
        } else {
            self.set_param_const(param, v);
        }
    }

    /// **The one api.** The value of `param` at absolute time `playhead`: the curve if there
    /// is one, else the constant. Every reader — compositor, mixer, export, inspector — comes
    /// through here.
    pub fn param_at(&self, param: Param, playhead: f64) -> f64 {
        let local = playhead - self.start;
        self.anim
            .sample(param, local)
            .or_else(|| self.param_const(param))
            .unwrap_or(0.0)
    }

    /// Write a keyframe for `param` at absolute timeline time `playhead`.
    /// The first key on a parameter is planted at its current value unless
    /// `value` says otherwise, so keying does not jump the picture.
    pub fn set_key_at(&mut self, param: Param, playhead: f64, value: f64, interp: Interp) {
        let local = playhead - self.start;
        self.anim.ensure(param).set_key(local, value, interp);
    }

    pub fn remove_key_at(&mut self, param: Param, playhead: f64) -> bool {
        let local = playhead - self.start;
        let Some(track) = self.anim.track_mut(param) else {
            return false;
        };
        let gone = track.remove_key_near(local, KEY_TOL);
        if gone && track.keys.is_empty() {
            self.anim.clear(param);
        }
        gone
    }

    /// Whether `param` has a key sitting on `playhead` (within
    /// [`KEY_TOL`]). This is what tells a keyframe control apart from
    /// "animated, but the playhead is between keys" — three states the UI
    /// has to keep distinct, so it goes through one predicate.
    pub fn has_key_at(&self, param: Param, playhead: f64) -> bool {
        let local = playhead - self.start;
        self.anim
            .track(param)
            .is_some_and(|t| t.keys.iter().any(|k| (k.t - local).abs() <= KEY_TOL))
    }

    pub fn key_interp_at(&self, param: Param, playhead: f64) -> Option<Interp> {
        let local = playhead - self.start;
        self.anim
            .track(param)?
            .keys
            .iter()
            .find(|k| (k.t - local).abs() <= KEY_TOL)
            .map(|k| k.interp)
    }

    pub fn set_interp_at(&mut self, param: Param, playhead: f64, interp: Interp) -> bool {
        let local = playhead - self.start;
        let Some(track) = self.anim.track_mut(param) else {
            return false;
        };
        let Some(k) = track
            .keys
            .iter_mut()
            .find(|k| (k.t - local).abs() <= KEY_TOL)
        else {
            return false;
        };
        k.interp = interp;
        true
    }

    /// **Absolute timeline seconds**, sorted and deduplicated across parameters: the callers
    /// are the timeline and the playhead, which work in timeline time, and two parameters
    /// keyed together are one instant.
    pub fn key_times(&self) -> Vec<f64> {
        let mut out: Vec<f64> = self
            .anim
            .tracks
            .iter()
            .flat_map(|t| t.keys.iter().map(|k| self.start + k.t))
            .collect();
        out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        out.dedup_by(|a, b| (*a - *b).abs() <= KEY_TOL);
        out
    }

    /// The first key strictly after `playhead`, absolute. `None` at or past
    /// the last one — navigation stops at the end rather than wrapping,
    /// because a wrap reads as "nothing happened" when there is one key.
    pub fn next_key_after(&self, playhead: f64) -> Option<f64> {
        self.key_times()
            .into_iter()
            .find(|t| *t > playhead + KEY_TOL)
    }

    /// The last key strictly before `playhead`, absolute.
    pub fn prev_key_before(&self, playhead: f64) -> Option<f64> {
        self.key_times()
            .into_iter()
            .rev()
            .find(|t| *t < playhead - KEY_TOL)
    }

    /// The grade at `playhead`, with any animated axis substituted in.
    pub fn filters_at(&self, playhead: f64) -> Filters {
        if self.anim.is_empty() {
            return self.filters;
        }
        Filters {
            brightness: self.param_at(Param::Brightness, playhead),
            contrast: self.param_at(Param::Contrast, playhead),
            saturation: self.param_at(Param::Saturation, playhead),
            exposure: self.param_at(Param::Exposure, playhead),
            temperature: self.param_at(Param::Temperature, playhead),
            tint: self.param_at(Param::Tint, playhead),
            highlights: self.param_at(Param::Highlights, playhead),
            shadows: self.param_at(Param::Shadows, playhead),
            vignette: self.param_at(Param::Vignette, playhead),
        }
    }

    /// With an animated [`Param::CurveMix`] substituted in: the shapes are static, and only
    /// how much of them lands is a curve of its own.
    ///
    /// The result is [`Curve::normalised`] whatever the source, so a peer cannot hand the bake
    /// a spline with points out of order.
    pub fn curves_at(&self, playhead: f64) -> Curve {
        let mut c = self.curves.normalised();
        if !self.anim.is_empty() {
            c.mix = self.param_at(Param::CurveMix, playhead).clamp(0.0, 1.0);
        }
        c
    }

    /// The geometry at `playhead`, with every animatable transform, anchor, crop,
    /// and framing parameter evaluated.
    pub fn transform_at(&self, playhead: f64) -> Transform {
        if self.anim.is_empty() {
            return self.transform;
        }
        Transform {
            scale_x: self.param_at(Param::ScaleX, playhead),
            scale_y: self.param_at(Param::ScaleY, playhead),
            pos_x: self.param_at(Param::PosX, playhead),
            pos_y: self.param_at(Param::PosY, playhead),
            rotation: self.param_at(Param::Rotation, playhead),
            tilt_x: self.param_at(Param::TiltX, playhead).clamp(-45.0, 45.0),
            tilt_y: self.param_at(Param::TiltY, playhead).clamp(-45.0, 45.0),
            anchor_x: self.param_at(Param::AnchorX, playhead),
            anchor_y: self.param_at(Param::AnchorY, playhead),
            crop_left: self.param_at(Param::CropLeft, playhead),
            crop_right: self.param_at(Param::CropRight, playhead),
            crop_top: self.param_at(Param::CropTop, playhead),
            crop_bottom: self.param_at(Param::CropBottom, playhead),
            corner_radius: self.param_at(Param::CornerRadius, playhead),
            shadow_opacity: self.param_at(Param::ShadowOpacity, playhead),
            border_width: self.param_at(Param::BorderWidth, playhead),
            ..self.transform
        }
    }

    /// The colour key at `playhead`, with any animated axis substituted in.
    /// `enabled` and the key colour are not animatable — a key that
    /// switched itself on mid-shot, or drifted hue, is a re-key rather than
    /// an animation.
    pub fn key_at(&self, playhead: f64) -> ChromaKey {
        if self.anim.is_empty() {
            return self.key;
        }
        ChromaKey {
            tolerance: self.param_at(Param::KeyTolerance, playhead),
            softness: self.param_at(Param::KeySoftness, playhead),
            spill: self.param_at(Param::KeySpill, playhead),
            ..self.key
        }
    }

    /// The mask at `playhead`. Everything geometric animates — a mask that
    /// tracks a moving subject is the whole point — while `shape` and
    /// `invert` stay static, since neither has an in-between value.
    pub fn mask_at(&self, playhead: f64) -> Mask {
        if self.anim.is_empty() {
            return self.mask;
        }
        Mask {
            x: self.param_at(Param::MaskX, playhead),
            y: self.param_at(Param::MaskY, playhead),
            w: self.param_at(Param::MaskW, playhead),
            h: self.param_at(Param::MaskH, playhead),
            rotation: self.param_at(Param::MaskRotation, playhead),
            feather: self.param_at(Param::MaskFeather, playhead),
            ..self.mask
        }
    }

    /// The effect stack at `playhead`, with animated intensities applied.
    pub fn effects_at(&self, playhead: f64) -> Vec<ClipEffect> {
        if self.anim.is_empty() {
            return self.effects.to_vec();
        }
        self.effects
            .iter()
            .map(|e| ClipEffect {
                id: e.id,
                kind: e.kind,
                amount: self.param_at(Param::EffectAmount(e.id), playhead),
            })
            .collect()
    }

    /// Forward, the distance into the clip is multiplied by the rate and added to the
    /// in-point; reversed, it is subtracted from the out-point. The result stays inside
    /// `[in, out]`: past either end a clip shows its edge frame.
    pub fn source_time(&self, playhead: f64) -> f64 {
        let into = (playhead - self.start).max(0.0);
        let travelled = into * self.speed.rate();
        let raw = if self.speed.reverse {
            self.out_point - travelled
        } else {
            self.in_point + travelled
        };
        raw.clamp(
            self.in_point.min(self.out_point),
            self.out_point.max(self.in_point),
        )
        .max(0.0)
    }

    /// Set the speed, keeping the clip's **source window** and therefore
    /// re-timing its on-timeline length. Returns the new timeline length.
    pub fn set_speed(&mut self, rate: f64, reverse: bool) -> f64 {
        self.speed = Speed::new(rate, reverse);
        self.duration()
    }

    /// Add a marker at absolute timeline time `t`, stored clip-local.
    /// Ignored when `t` is outside the clip.
    pub fn add_marker(&mut self, t: f64, name: impl Into<String>, palette: u8) -> Option<Uuid> {
        if !self.covers(t) {
            return None;
        }
        let m = Marker::new((t - self.start).max(0.0), name, palette);
        let id = m.id;
        self.markers.push(m);
        self.markers
            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        Some(id)
    }

    pub fn remove_marker(&mut self, id: Uuid) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.id != id);
        self.markers.len() != before
    }
}

/// The whole editable project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Model)]
pub struct Project {
    pub name: String,
    pub fps: f64,
    pub width: u32,
    pub height: u32,
    /// A blank project has to start at some shape, and 1920×1080 at 30 is the least
    /// surprising; but a project never told its format is not one told 16:9. Without this flag
    /// [`Self::adopt_format`] would either never adopt a clip's shape — how vertical footage
    /// ended up letterboxed — or override a format just set by hand.
    #[serde(default)]
    pub format_explicit: bool,
    /// Timeline **in** mark, in absolute seconds: where a render of the
    /// timeline starts. `None` is the head of the timeline.
    #[serde(default)]
    pub mark_in: Option<f64>,
    /// Timeline **out** mark. `None` is the end of the timeline.
    #[serde(default)]
    pub mark_out: Option<f64>,
    pub media: Keyed<MediaItem>,
    pub tracks: Keyed<Track>,
    pub clips: Keyed<Clip>,
    /// Timeline markers, in absolute seconds, kept sorted by time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Keyed<Marker>,
    /// Master bus fader in dB (0.0 = unity).
    #[serde(default)]
    pub master_gain_db: f64,
    /// Soft-knee master bus limiter preventing harsh digital clipping.
    #[serde(default, skip_serializing_if = "is_false")]
    pub master_limiter: bool,
}

/// The low stop keeps a frame big enough for the even-dimension rounding an H.264 encoder
/// needs, and the high stop is 8K, past which one frame's readback buffer is hundreds of
/// megabytes. Outside the pair a value is clamped rather than refused.
pub const MIN_FRAME: u32 = 16;
pub const MAX_FRAME: u32 = 8192;
/// The slowest and fastest project rate. One frame per second is a legitimate
/// timelapse; 240 is the fastest rate any consumer camera shoots.
pub const MIN_FPS: f64 = 1.0;
pub const MAX_FPS: f64 = 240.0;

impl Project {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            fps: 30.0,
            width: 1920,
            height: 1080,
            format_explicit: false,
            mark_in: None,
            mark_out: None,
            media: Keyed::new(),
            tracks: Keyed::new(),
            clips: Keyed::new(),
            markers: Keyed::new(),
            master_gain_db: 0.0,
            master_limiter: false,
        }
    }

    /// Set the frame size, clamped to what can be encoded and rendered, and
    /// rounded to even dimensions (every H.264 encoder requires them, and
    /// `output_dims` would otherwise round the aspect back off by half a
    /// pixel). Marks the format as deliberately chosen.
    pub fn set_frame_size(&mut self, width: u32, height: u32) {
        let even = |v: u32| {
            let v = v.clamp(MIN_FRAME, MAX_FRAME);
            v - (v & 1)
        };
        self.width = even(width);
        self.height = even(height);
        self.format_explicit = true;
    }

    /// Set the project rate, clamped to a rate that can be played back.
    pub fn set_fps(&mut self, fps: f64) {
        self.fps = if fps.is_finite() {
            fps.clamp(MIN_FPS, MAX_FPS)
        } else {
            self.fps
        };
        self.format_explicit = true;
    }

    pub fn aspect(&self) -> f64 {
        if self.height > 0 {
            f64::from(self.width) / f64::from(self.height)
        } else {
            16.0 / 9.0
        }
    }

    /// What a blank project does when its first clip lands, so vertical, square or 4K footage
    /// is not letterboxed into a frame nobody chose.
    pub fn adopt_format(&mut self, m: &MediaItem) -> bool {
        if self.format_explicit || m.width == 0 || m.height == 0 {
            return false;
        }
        self.set_frame_size(m.width, m.height);
        // A container that did not say what rate it was shot at leaves the
        // project's own rate alone: 0 fps is not a timeline anyone can edit.
        if m.fps > 0.0 {
            self.set_fps(m.fps);
        }
        true
    }

    /// Mark **in** at `t`. An in mark at or past the out mark would describe
    /// an empty render, so it drops the out mark rather than silently
    /// producing a zero-frame file.
    pub fn set_mark_in(&mut self, t: f64) {
        let t = t.max(0.0);
        self.mark_in = Some(t);
        if self.mark_out.is_some_and(|o| o <= t) {
            self.mark_out = None;
        }
    }

    /// Mark **out** at `t`, on the same rule as [`Self::set_mark_in`].
    pub fn set_mark_out(&mut self, t: f64) {
        let t = t.max(0.0);
        self.mark_out = Some(t);
        if self.mark_in.is_some_and(|i| i >= t) {
            self.mark_in = None;
        }
    }

    pub fn clear_marks(&mut self) {
        self.mark_in = None;
        self.mark_out = None;
    }

    pub fn has_marks(&self) -> bool {
        self.mark_in.is_some() || self.mark_out.is_some()
    }

    /// The span a render covers: the marks when they describe a real span,
    /// and the whole timeline otherwise. One api, so the export, the
    /// estimate and the on-screen band cannot disagree about what will be
    /// rendered.
    pub fn export_range(&self) -> (f64, f64) {
        // `duration()` keeps the editor's ruler at least one second wide.
        // That UI minimum is not footage: a shorter cut must not acquire a
        // black/silent tail in its exported file. Keep the empty-project
        // fallback, but otherwise stop at the actual last clip edge.
        let dur = self
            .clips
            .iter()
            .map(Clip::end)
            .reduce(f64::max)
            .unwrap_or_else(|| self.duration())
            .max(0.0);
        let a = self.mark_in.unwrap_or(0.0).clamp(0.0, dur);
        let b = self.mark_out.map_or(dur, |o| o.clamp(0.0, dur));
        if b > a { (a, b) } else { (0.0, dur) }
    }

    /// How long a render of this project runs — the marked span, or the whole
    /// timeline when nothing is marked.
    pub fn export_duration(&self) -> f64 {
        let (a, b) = self.export_range();
        (b - a).max(0.0)
    }

    /// Drop a marker at absolute time `t`. Kept sorted so the timeline can
    /// walk them in order and "next marker" is a scan, not a sort.
    pub fn add_marker(&mut self, t: f64, name: impl Into<String>, palette: u8) -> MarkerId {
        let m = Marker::new(t.max(0.0), name, palette);
        let id = m.id;
        self.markers.push(m);
        self.markers
            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        id
    }

    pub fn marker(&self, id: MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    pub fn marker_mut(&mut self, id: MarkerId) -> Option<&mut Marker> {
        self.markers.find_mut(&key(id))
    }

    pub fn remove_marker(&mut self, id: MarkerId) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.id != id);
        self.markers.len() != before
    }

    /// Every marker in the project on one absolute timeline: the project's
    /// own, plus each clip's rebased onto where that clip sits. What the
    /// ruler draws.
    pub fn all_markers(&self) -> Vec<(f64, &Marker, Option<ClipId>)> {
        let mut out: Vec<(f64, &Marker, Option<ClipId>)> =
            self.markers.iter().map(|m| (m.t, m, None)).collect();
        for c in &self.clips {
            for m in &c.markers {
                out.push((c.start + m.t, m, Some(c.id)));
            }
        }
        out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        out
    }

    /// The next / previous marked instant after / before `t`, in absolute
    /// seconds, across **every** marker — the project's own and each
    /// clip's, rebased onto where its clip sits. `None` past the last (or
    /// before the first) rather than wrapping, so the playhead never silently
    /// teleports.
    pub fn next_marker_at(&self, t: f64) -> Option<f64> {
        self.all_markers()
            .into_iter()
            .map(|(at, _, _)| at)
            .filter(|at| *at > t + 1e-4)
            .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    }

    pub fn prev_marker_at(&self, t: f64) -> Option<f64> {
        self.all_markers()
            .into_iter()
            .map(|(at, _, _)| at)
            .filter(|at| *at < t - 1e-4)
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
    }

    pub fn media(&self, id: MediaId) -> Option<&MediaItem> {
        self.media.iter().find(|m| m.id == id)
    }
    pub fn track(&self, id: TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }
    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }
    /// The clip `id`, to change. Found through [`Keyed::find_mut`], so a
    /// copy of the project remembers which clips changed and the edits
    /// submitted from it compare only those, not every clip.
    pub fn clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.clips.find_mut(&key(id))
    }

    /// Every track in `tracks` brought **down** by `db`, as whole-track writes.
    ///
    /// Every track moves by the same number, which makes this a trim rather than a re-mix: a
    /// mix is a sum, and scaling every layer of a sum scales the sum by that factor, so the
    /// balance stays where the person mixing put it. Moving only the tracks caught over would
    /// change the balance and would not even guarantee the sum fits — two tracks at two-thirds
    /// each are over without either being over alone.
    ///
    /// `db` at or below zero writes nothing. A track that lands on [`MIN_GAIN_DB`] is off,
    /// which can only make the sum quieter: "at or under the target", never over.
    pub fn tracks_trimmed_by(&self, tracks: &[TrackId], db: f64) -> Vec<Track> {
        if !db.is_finite() || db <= 0.0 {
            return Vec::new();
        }
        let mut seen: Vec<TrackId> = Vec::new();
        let mut out = Vec::new();
        for id in tracks {
            if seen.contains(id) {
                continue;
            }
            seen.push(*id);
            let Some(t) = self.track(*id) else { continue };
            let mut next = t.clone();
            next.gain_db = (t.gain_db - db).clamp(MIN_GAIN_DB, MAX_GAIN_DB);
            out.push(next);
        }
        out
    }

    /// Tracks in vertical display order, top → bottom: video tracks
    /// (highest index first), then audio tracks (lowest index first).
    /// This matches every NLE's "video above, audio below" convention.
    pub fn display_tracks(&self) -> Vec<&Track> {
        let mut video: Vec<&Track> = self
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .collect();
        video.sort_by_key(|t| std::cmp::Reverse(t.index));
        let mut audio: Vec<&Track> = self
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .collect();
        audio.sort_by_key(|a| a.index);
        video.into_iter().chain(audio).collect()
    }

    /// Clips on `track`, sorted left-to-right by start.
    pub fn clips_on(&self, track: TrackId) -> Vec<&Clip> {
        let mut v: Vec<&Clip> = self.clips.iter().filter(|c| c.track == track).collect();
        v.sort_by(|a, b| {
            a.start
                .partial_cmp(&b.start)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        v
    }

    /// Total timeline length = the furthest clip end (min 1s so an empty
    /// project still has a ruler to look at).
    pub fn duration(&self) -> f64 {
        self.clips
            .iter()
            .map(Clip::end)
            .fold(0.0_f64, f64::max)
            .max(1.0)
    }

    /// The video clip visible at timeline time `t`: the one on the
    /// highest video track (largest index) whose span covers `t`. This
    /// is what the preview canvas renders.
    pub fn top_video_clip_at(&self, t: f64) -> Option<&Clip> {
        let mut best: Option<(&Clip, u32)> = None;
        for c in &self.clips {
            let Some(track) = self.track(c.track) else {
                continue;
            };
            if track.kind != TrackKind::Video {
                continue;
            }
            if !c.covers(t) {
                continue;
            }
            if best.is_none_or(|(_, idx)| track.index > idx) {
                best = Some((c, track.index));
            }
        }
        best.map(|(c, _)| c)
    }

    /// Append a clip referencing `media`'s full length at timeline `start`
    /// on `track`. Returns the new clip id. Inherits the media's palette.
    pub fn add_clip(&mut self, track: TrackId, media: MediaId, start: f64) -> Option<ClipId> {
        let m = self.media(media)?.clone();
        let id = tilo_resource::fresh_uuid();
        self.clips.push(Clip {
            id,
            track,
            media,
            start: start.max(0.0),
            in_point: 0.0,
            out_point: m.duration,
            opacity: 1.0,
            volume: 1.0,
            pan: 0.0,
            transition: Transition::None,
            palette: m.palette,
            filters: Filters::default(),
            fade_in: 0.0,
            fade_out: 0.0,
            transition_duration: 0.0,
            effects: Ordered::new(),
            ..Default::default()
        });
        Some(id)
    }

    /// Split the clip at timeline time `at`. The left part keeps the id
    /// and is shortened; a fresh right part is appended. Returns the new
    /// right-hand clip id, or `None` if `at` isn't strictly inside the
    /// clip (nothing to split).
    pub fn split_clip(&mut self, id: ClipId, at: f64) -> Option<ClipId> {
        let clip = self.clip(id)?.clone();
        if at <= clip.start + MIN_CLIP || at >= clip.end() - MIN_CLIP {
            return None;
        }
        // Seconds into the clip on the timeline, and where that lands in
        // the source — which is not the same distance once the clip is
        // sped up, slowed down or reversed.
        let offset = at - clip.start;
        let split_src = clip.source_time(at);
        let full = clip.duration();
        let mut right = clip.clone();
        right.id = tilo_resource::fresh_uuid();
        right.start = at;
        // Reversed, the tail of the timeline is the *head* of the source,
        // so the cut moves the out-point rather than the in-point.
        if clip.speed.reverse {
            right.out_point = split_src;
            if let Some(left) = self.clip_mut(id) {
                left.in_point = split_src;
                left.fade_out = 0.0;
            }
        } else {
            right.in_point = split_src;
            if let Some(left) = self.clip_mut(id) {
                left.out_point = split_src;
                left.fade_out = 0.0;
            }
        }
        // A head transition belongs to the new cut, not the right half.
        right.transition = Transition::None;
        // The fade-in stays with the head (left); the fade-out belongs to
        // the tail (right). Each half keeps the relevant ramp only.
        right.fade_in = 0.0;
        // Curves and markers are clip-local, so each half keeps what falls
        // inside it, rebased — and the value at the cut is preserved on
        // both sides, so splitting a ramp does not change the picture.
        right.anim = clip.anim.sliced(offset, full);
        right.markers = clip
            .markers
            .iter()
            .filter(|m| m.t >= offset)
            .map(|m| Marker {
                t: m.t - offset,
                ..m.clone()
            })
            .collect();
        if let Some(left) = self.clip_mut(id) {
            left.anim = clip.anim.sliced(0.0, offset);
            left.markers.retain(|m| m.t < offset);
        }
        let new_id = right.id;
        self.clips.push(right);
        Some(new_id)
    }

    pub fn move_clip(&mut self, id: ClipId, new_start: f64) {
        if let Some(c) = self.clip_mut(id) {
            c.start = new_start.max(0.0);
        }
    }

    /// Move a clip to `track` *and* `new_start` in one step — a vertical drag
    /// across tracks. Rejected (leaving the clip untouched) when the target
    /// track doesn't exist, is locked, or carries the wrong kind for the
    /// clip's media: a video clip only ever lands on a video track, audio on
    /// audio. Returns whether the move happened.
    pub fn move_clip_to(&mut self, id: ClipId, track: TrackId, new_start: f64) -> bool {
        if !self.can_place(id, track) {
            return false;
        }
        if let Some(c) = self.clip_mut(id) {
            c.track = track;
            c.start = new_start.max(0.0);
            return true;
        }
        false
    }

    /// The kind of the track it already sits on, and only failing that the kind of media it
    /// references.
    ///
    /// The track comes first because one source can be placed as two clips: the audio half of
    /// a linked pair references a video file and lives on an audio track, and deriving its kind
    /// from the media would refuse to let it move along its own track. Falls back to video so a
    /// broken clip still has a home.
    pub fn clip_kind(&self, id: ClipId) -> TrackKind {
        if let Some(kind) = self
            .clip(id)
            .and_then(|c| self.track(c.track))
            .map(|t| t.kind)
        {
            return kind;
        }
        self.media_kind_of(id)
    }

    pub fn media_kind_of(&self, id: ClipId) -> TrackKind {
        self.clip(id)
            .and_then(|c| self.media(c.media))
            .map_or(TrackKind::Video, |m| {
                if m.kind.is_visual() {
                    TrackKind::Video
                } else {
                    TrackKind::Audio
                }
            })
    }

    /// Every clip in `id`'s link group, itself included, in a settled order
    /// (by start, then by id) so two peers agree about it.
    ///
    /// A clip with no link, or whose group has lost every other member, is a
    /// group of one — which is exactly how a half-deleted pair degrades.
    pub fn link_group(&self, id: ClipId) -> Vec<ClipId> {
        let Some(clip) = self.clip(id) else {
            return Vec::new();
        };
        let Some(link) = clip.link else {
            return vec![id];
        };
        // A clip whose link no longer follows is a group of one for every
        // purpose that moves clips about — the group id survives only so the
        // editor can still tell "its sound is on the timeline, unlinked" from
        // "its sound is gone". See `group_members`.
        if !clip.link_follows {
            return vec![id];
        }
        let mut v: Vec<(f64, ClipId)> = self
            .clips
            .iter()
            .filter(|c| c.link == Some(link) && c.link_follows)
            .map(|c| (c.start, c.id))
            .collect();
        v.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        v.into_iter().map(|(_, c)| c).collect()
    }

    /// The *other* clips linked to `id`. Empty when nothing is linked to it.
    pub fn link_partners(&self, id: ClipId) -> Vec<ClipId> {
        let mut v = self.link_group(id);
        v.retain(|c| *c != id);
        v
    }

    pub fn is_linked(&self, id: ClipId) -> bool {
        !self.link_partners(id).is_empty()
    }

    /// Everything that came from the same placement as `id`, **including clips whose link no
    /// longer follows**, and excluding `id` itself.
    ///
    /// [`Self::link_partners`] answers "what moves when this moves"; this answers "what came
    /// from here". After an unlink they differ, which is what lets the editor offer to re-link
    /// a sound clip still on the timeline rather than split off a second copy.
    pub fn group_members(&self, id: ClipId) -> Vec<ClipId> {
        let Some(link) = self.clip(id).and_then(|c| c.link) else {
            return Vec::new();
        };
        self.clips
            .iter()
            .filter(|c| c.link == Some(link) && c.id != id)
            .map(|c| c.id)
            .collect()
    }

    /// The sound clip this picture clip's audio was split onto, if it is
    /// still on the timeline — linked or merely unlinked.
    pub fn detached_sound(&self, id: ClipId) -> Option<ClipId> {
        self.group_members(id)
            .into_iter()
            .find(|p| self.clip_kind(*p) == TrackKind::Audio)
    }

    /// Refused, changing nothing, for fewer than two clips that exist: linking a clip to itself
    /// is not a state the rest of the editor should have to recognise. The id is minted here,
    /// so the clips a caller dispatches carry it on the wire rather than re-rolling it.
    pub fn link_clips(&mut self, ids: &[ClipId]) -> Option<Uuid> {
        let mut live: Vec<ClipId> = Vec::new();
        for id in ids {
            if self.clip(*id).is_some() && !live.contains(id) {
                live.push(*id);
            }
        }
        if live.len() < 2 {
            return None;
        }
        let link = tilo_resource::fresh_uuid();
        for id in &live {
            if let Some(c) = self.clip_mut(*id) {
                c.link = Some(link);
                // Linking is the act of making edits follow again.
                c.link_follows = true;
            }
        }
        Some(link)
    }

    /// A group left holding one member is left alone: it already reads as unlinked, and
    /// clearing it would be a write nobody asked for.
    /// Take `ids` out of their group entirely — id and following both.
    ///
    /// Different from [`Self::unlink_clips`]: an unlink means "stop moving together" and keeps
    /// the group, so the editor can still find the sound a shot was split from. This is for a
    /// clip that was never part of that placement — the tail of a cut — which would otherwise
    /// claim its sound is on the timeline when that sound belongs to the head.
    pub fn detach_from_group(&mut self, ids: &[ClipId]) {
        for id in ids {
            if let Some(c) = self.clip_mut(*id) {
                c.link = None;
                c.link_follows = true;
            }
        }
    }

    pub fn unlink_clips(&mut self, ids: &[ClipId]) -> Vec<ClipId> {
        let mut changed = Vec::new();
        for id in ids {
            // The group id stays. Clearing it made an unlinked picture clip
            // indistinguishable from one whose sound half had been deleted,
            // so the editor offered to split the sound off again and made a
            // duplicate audio clip.
            if let Some(c) = self.clip_mut(*id)
                && c.link.is_some()
                && std::mem::replace(&mut c.link_follows, false)
            {
                changed.push(*id);
            }
        }
        changed
    }

    /// The same source, the same `start`, trim window and rate. `None` when the picture clip is
    /// gone or the two are already linked. The pair shares a freshly minted group id, so
    /// neither half points at the other.
    pub fn add_linked_audio(&mut self, video_clip: ClipId, audio_track: TrackId) -> Option<ClipId> {
        let mut audio = self.clip(video_clip)?.clone();
        let link = tilo_resource::fresh_uuid();
        audio.id = tilo_resource::fresh_uuid();
        audio.track = audio_track;
        audio.link = Some(link);
        // The sound carries the shot's timing and level, not its picture: a
        // grade, a mask, a key, a geometry and an opacity ramp all describe
        // frames the audio half never draws, and carrying them would make the
        // two halves disagree about what an "identical" clip is.
        audio.filters = Filters::default();
        audio.curves = Curve::default();
        audio.effects = Ordered::new();
        audio.transform = Transform::default();
        audio.key = ChromaKey::default();
        audio.mask = Mask::default();
        audio.opacity = 1.0;
        audio.transition = Transition::None;
        audio.transition_duration = 0.0;
        audio.anim = ClipAnimation::default();
        // The sound now comes from here, so this clip is the one that carries
        // it — never a clip whose own sound was split off somewhere else.
        audio.sound_split = false;
        let id = audio.id;
        self.clips.push(audio);
        if let Some(v) = self.clip_mut(video_clip) {
            v.link = Some(link);
            // Durable, and deliberately not undone by unlinking: the sound has
            // moved to a clip of its own, and reading it from both would play
            // the shot twice.
            v.sound_split = true;
        }
        Some(id)
    }

    /// The heads stay in the group they were in and the tails become a group of their own:
    /// four clips in one group would make dragging the second half drag the first. A tail with
    /// no sibling is left unlinked rather than in a group of one.
    pub fn split_linked(&mut self, id: ClipId, at: f64) -> Vec<(ClipId, ClipId)> {
        let group = self.link_group(id);
        self.split_group(&group, at)
    }

    /// [`Self::split_linked`] over an explicit set of clips — what a caller
    /// that has already dropped the members a track lock forbids editing hands
    /// in, so a link cannot be used to cut through a locked track.
    pub fn split_group(&mut self, ids: &[ClipId], at: f64) -> Vec<(ClipId, ClipId)> {
        let mut pairs = Vec::new();
        for gid in ids {
            if let Some(rid) = self.split_clip(*gid, at) {
                pairs.push((*gid, rid));
            }
        }
        let tails: Vec<ClipId> = pairs.iter().map(|(_, r)| *r).collect();
        if tails.len() < 2 {
            self.detach_from_group(&tails);
        } else {
            self.link_clips(&tails);
        }
        pairs
    }

    pub fn delete_linked(&mut self, id: ClipId) -> Vec<ClipId> {
        let group = self.link_group(id);
        self.clips.retain(|c| !group.contains(&c.id));
        group
    }

    /// Ripple-delete every clip in `id`'s link group, closing the gap on each
    /// clip's own track. Returns the ids removed and the ids that shifted.
    ///
    /// Deleted last-first so each remaining clip's start is still valid while
    /// the earlier ones are there — the same order a multi-clip ripple uses.
    pub fn ripple_delete_linked(&mut self, id: ClipId) -> (Vec<ClipId>, Vec<ClipId>) {
        let group = self.link_group(id);
        let mut moved: Vec<ClipId> = Vec::new();
        for gid in group.iter().rev() {
            for m in self.ripple_delete(*gid) {
                if !moved.contains(&m) {
                    moved.push(m);
                }
            }
        }
        moved.retain(|m| !group.contains(m));
        (group, moved)
    }

    /// Trim the head of `id` and of every clip linked to it by the *same*
    /// amount — the amount `id` itself could actually take after clamping.
    /// Returns that amount.
    pub fn trim_in_linked(&mut self, id: ClipId, delta: f64) -> f64 {
        let also = self.link_partners(id);
        self.trim_in_with(id, delta, &also)
    }

    /// [`Self::trim_in_linked`] over an explicit set of followers.
    pub fn trim_in_with(&mut self, id: ClipId, delta: f64, also: &[ClipId]) -> f64 {
        let applied = self.trim_in(id, delta);
        if applied != 0.0 {
            for other in also {
                if *other != id {
                    self.trim_in(*other, applied);
                }
            }
        }
        applied
    }

    /// [`Self::trim_in_linked`] for the tail.
    pub fn trim_out_linked(&mut self, id: ClipId, delta: f64) -> f64 {
        let also = self.link_partners(id);
        self.trim_out_with(id, delta, &also)
    }

    /// [`Self::trim_out_linked`] over an explicit set of followers.
    pub fn trim_out_with(&mut self, id: ClipId, delta: f64, also: &[ClipId]) -> f64 {
        let applied = self.trim_out(id, delta);
        if applied != 0.0 {
            for other in also {
                if *other != id {
                    self.trim_out(*other, applied);
                }
            }
        }
        applied
    }

    /// Speed is the one field where following the link is not a convenience: change the
    /// picture's rate and not the sound's and the two drift apart for the rest of the shot,
    /// which nothing on screen explains.
    pub fn set_speed_linked(&mut self, id: ClipId, rate: f64, reverse: bool) {
        let group = self.link_group(id);
        self.set_speed_group(&group, rate, reverse);
    }

    /// [`Self::set_speed_linked`] over an explicit set of clips.
    pub fn set_speed_group(&mut self, ids: &[ClipId], rate: f64, reverse: bool) {
        for gid in ids {
            if let Some(c) = self.clip_mut(*gid) {
                c.set_speed(rate, reverse);
            }
        }
    }

    /// Deliberately asks the link rather than [`Clip::sound_split`]: the flag says the sound
    /// left the picture, not that the clip it left for still exists. Deleting the audio track
    /// takes every sound half with it, and a rule reading the flag would leave every shot
    /// permanently silent with no way back.
    ///
    /// True for every clip in a project saved before linked audio existed, which is how those
    /// get a sound clip at all.
    pub fn can_split_audio(&self, id: ClipId) -> bool {
        let Some(clip) = self.clip(id) else {
            return false;
        };
        if self.clip_kind(id) != TrackKind::Video {
            return false;
        }
        // Asked of the *placement*, not the link: a shot whose sound was
        // split off and then unlinked still has that sound on the timeline,
        // and offering to split it again would make a second copy.
        if self.detached_sound(id).is_some() {
            return false;
        }
        self.media(clip.media)
            .is_some_and(|m| m.kind.is_visual() && m.has_audio)
    }

    /// Whether any track of `kind` is soloed. While one is, the others of that
    /// kind are silenced/hidden — the standard NLE rule, scoped per kind so
    /// soloing a video track does not mute the audio bed.
    pub fn any_solo(&self, kind: TrackKind) -> bool {
        self.tracks.iter().any(|t| t.kind == kind && t.solo)
    }

    /// The single query the preview, the audio path and the export ask: mute and solo
    /// interact, and duplicating the rule is how they drift apart. Solo wins — while anything
    /// of that kind is soloed a non-soloed track is silent, and a soloed track is heard even
    /// if also muted.
    pub fn track_audible(&self, track: TrackId) -> bool {
        let Some(t) = self.track(track) else {
            return false;
        };
        if self.any_solo(t.kind) {
            return t.solo;
        }
        !t.muted
    }

    /// [`Self::track_audible`] for the track a clip sits on.
    pub fn clip_audible(&self, id: ClipId) -> bool {
        self.clip(id).is_some_and(|c| self.track_audible(c.track))
    }

    /// Whether `track` refuses edits. A missing track counts as locked: there
    /// is nothing there to edit.
    pub fn track_locked(&self, track: TrackId) -> bool {
        self.track(track).is_none_or(|t| t.locked)
    }

    pub fn clip_editable(&self, id: ClipId) -> bool {
        self.clip(id).is_some_and(|c| !self.track_locked(c.track))
    }

    /// Whether clip `id` may be placed on `track`: the track must exist, be
    /// unlocked, match the clip's kind, and the clip must not already be
    /// pinned to a locked track of its own.
    pub fn can_place(&self, id: ClipId, track: TrackId) -> bool {
        if !self.clip_editable(id) {
            return false;
        }
        let Some(t) = self.track(track) else {
            return false;
        };
        !t.locked && t.kind == self.clip_kind(id)
    }

    /// The first unlocked track of `kind`, preferring `near` when it already
    /// qualifies — the "sensible track" a paste or a duplicate lands on.
    pub fn placement_track(&self, kind: TrackKind, near: Option<TrackId>) -> Option<TrackId> {
        if let Some(t) = near.and_then(|id| self.track(id))
            && t.kind == kind
            && !t.locked
        {
            return Some(t.id);
        }
        self.display_tracks()
            .into_iter()
            .find(|t| t.kind == kind && !t.locked)
            .map(|t| t.id)
    }

    /// Drag the in handle by `delta` seconds: positive removes source from the head (the clip
    /// shrinks from the left and its start moves right), negative reveals more. Reversed
    /// playback removes the source's out-point. Clamped to the source bounds, keeping at least
    /// `MIN_CLIP`.
    ///
    /// Returns the delta *actually* applied, in source seconds: a caller trimming several clips
    /// at once has to hand the rest the amount the first one really moved, or the halves drift
    /// apart by exactly the difference — the desync a link exists to prevent.
    pub fn trim_in(&mut self, id: ClipId, delta: f64) -> f64 {
        let media_dur = self
            .clip(id)
            .and_then(|c| self.media(c.media))
            .map_or(0.0, |m| m.duration);
        let mut applied = 0.0;
        if let Some(c) = self.clip_mut(id) {
            let max_delta = (c.out_point - c.in_point) - MIN_CLIP; // can't cross out
            let min_delta = if c.speed.reverse {
                c.out_point - media_dur.max(c.out_point)
            } else {
                -c.in_point
            };
            let d = delta.clamp(min_delta, max_delta);
            applied = d;
            if c.speed.reverse {
                c.out_point -= d;
            } else {
                c.in_point += d;
            }
            // `d` is source seconds; the timeline start moves by however
            // long those seconds take to play, which the rate decides.
            let on_timeline = d / c.speed.rate();
            c.start += on_timeline;
            // Curves are anchored to the clip's start, so pulling the head
            // in has to rebase them or the animation slides off the frames
            // it was drawn against.
            if !c.anim.is_empty() {
                c.anim = c.anim.sliced(on_timeline, c.duration() + on_timeline);
            }
            c.markers.retain(|m| m.t >= on_timeline);
            for m in &mut c.markers {
                m.t -= on_timeline;
            }
        }
        applied
    }

    /// Drag the right (out) handle by `delta` seconds. Clamped so the
    /// clip stays within the source length and keeps at least `MIN_CLIP`.
    /// Returns the delta actually applied, for the same reason
    /// [`Self::trim_in`] does.
    pub fn trim_out(&mut self, id: ClipId, delta: f64) -> f64 {
        let media_dur = self
            .clip(id)
            .and_then(|c| self.media(c.media))
            .map(|m| m.duration);
        if let (Some(c), Some(media_dur)) = (self.clip_mut(id), media_dur) {
            if c.speed.reverse {
                let applied = delta.clamp(MIN_CLIP - (c.out_point - c.in_point), c.in_point);
                c.in_point -= applied;
                applied
            } else {
                let max_out = media_dur;
                let min_out = c.in_point + MIN_CLIP;
                let before = c.out_point;
                c.out_point = (c.out_point + delta).clamp(min_out, max_out);
                c.out_point - before
            }
        } else {
            0.0
        }
    }

    pub fn delete_clip(&mut self, id: ClipId) {
        self.clips.retain(|c| c.id != id);
    }

    /// Delete a clip and close the gap: every later clip *on the same
    /// track* shifts left by the deleted clip's duration, so there's no
    /// hole where it was. Returns the ids of the clips that moved (so the
    /// caller can replicate exactly those through the CRDT) — empty if the
    /// clip didn't exist.
    pub fn ripple_delete(&mut self, id: ClipId) -> Vec<ClipId> {
        let Some(clip) = self.clip(id).cloned() else {
            return Vec::new();
        };
        let gap = clip.duration();
        let track = clip.track;
        let after = clip.start;
        self.clips.retain(|c| c.id != id);
        // Picked first and changed by position, so only the clips that
        // shift are handed out to change.
        let shifting: Vec<usize> = self
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| c.track == track && c.start >= after - 1e-9)
            .map(|(at, _)| at)
            .collect();
        let mut moved = Vec::with_capacity(shifting.len());
        for at in shifting {
            if let Some(c) = self.clips.at_mut(at) {
                c.start = (c.start - gap).max(0.0);
                moved.push(c.id);
            }
        }
        moved
    }

    /// Candidate snap targets (seconds) a dragged clip edge should magnetise
    /// to: the playhead, plus the start/end of every *other* clip. The
    /// caller picks the nearest within a pixel threshold. `exclude` skips
    /// the clip being dragged so it never snaps to itself.
    pub fn snap_candidates(&self, exclude: ClipId, playhead: f64) -> Vec<f64> {
        let mut out = vec![0.0, playhead];
        for c in &self.clips {
            if c.id == exclude {
                continue;
            }
            out.push(c.start);
            out.push(c.end());
        }
        out
    }

    /// Snap `t` to the nearest candidate within `tol` seconds, else return
    /// `t` unchanged. Pure helper so the snapping is unit-testable.
    pub fn snap_to_candidates(t: f64, candidates: &[f64], tol: f64) -> f64 {
        let mut best: Option<(f64, f64)> = None; // (candidate, distance)
        for &c in candidates {
            let d = (c - t).abs();
            if d <= tol && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((c, d));
            }
        }
        best.map_or(t, |(c, _)| c)
    }

    /// Keeping its trim window, filters and fades. The source clip is unchanged.
    ///
    /// Independent includes *unlinked*: carrying the group over would tie the copy to the clip
    /// it came from, so dragging the original would drag the copy. A caller pasting a linked
    /// pair re-links the copies afterwards.
    pub fn paste_clip(&mut self, mut clip: Clip, track: TrackId, start: f64) -> ClipId {
        clip.id = tilo_resource::fresh_uuid();
        clip.track = track;
        clip.start = start.max(0.0);
        clip.link = None;
        let id = clip.id;
        self.clips.push(clip);
        id
    }

    /// Ripple-trim a clip's out-point by `delta` source seconds and shift every later clip
    /// on the same track by the resulting timeline duration change.
    pub fn ripple_trim_out(&mut self, id: ClipId, delta: f64) -> Vec<ClipId> {
        let Some((track, before_end)) = self.clip(id).map(|c| (c.track, c.end())) else {
            return Vec::new();
        };
        let applied = self.trim_out(id, delta);
        if applied.abs() < 1e-9 {
            return Vec::new();
        }
        let Some(after_end) = self.clip(id).map(Clip::end) else {
            return Vec::new();
        };
        let shift = after_end - before_end;
        let shifting: Vec<usize> = self
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| c.id != id && c.track == track && c.start >= before_end - 1e-4)
            .map(|(i, _)| i)
            .collect();
        let mut moved = Vec::with_capacity(shifting.len());
        for at in shifting {
            if let Some(c) = self.clips.at_mut(at) {
                c.start = (c.start + shift).max(0.0);
                moved.push(c.id);
            }
        }
        moved
    }

    /// Roll-edit the cut point between two abutting clips on the same track by `delta` timeline seconds.
    pub fn roll_trim(&mut self, left: ClipId, right: ClipId, delta: f64) -> bool {
        let (Some(l), Some(r)) = (self.clip(left).cloned(), self.clip(right).cloned()) else {
            return false;
        };
        if l.track != r.track || (l.end() - r.start).abs() > 0.05 {
            return false;
        }
        let src_delta_l = delta * l.speed.rate();
        let src_delta_r = delta * r.speed.rate();
        let applied_l = self.trim_out(left, src_delta_l);
        if applied_l.abs() < 1e-9 {
            return false;
        }
        let _ = self.trim_in(right, src_delta_r);
        true
    }

    /// Slip a clip's source window (`in_point` and `out_point`) by `delta` source seconds
    /// without changing its timeline position or duration.
    pub fn slip_clip(&mut self, id: ClipId, delta: f64) -> f64 {
        let media_dur = self
            .clip(id)
            .and_then(|c| self.media(c.media))
            .map_or(0.0, |m| m.duration);
        let Some(c) = self.clip_mut(id) else {
            return 0.0;
        };
        let min_delta = -c.in_point;
        let max_delta = (media_dur - c.out_point).max(0.0);
        let applied = delta.clamp(min_delta, max_delta);
        c.in_point += applied;
        c.out_point += applied;
        applied
    }
}

/// The id a clip, track, source or marker is stored and published under.
pub fn key(id: Uuid) -> Id {
    Id::from_raw(id.to_string())
}

/// A source in the bin sorts by its name.
impl Identified for MediaItem {
    fn id(&self) -> Id {
        key(self.id)
    }
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.name.cmp(&other.name)
    }
}

/// An effect is where it was put in its clip's stack.
impl Identified for ClipEffect {
    fn id(&self) -> Id {
        key(self.id)
    }
}

/// A track sorts by its place in the timeline.
impl Identified for Track {
    fn id(&self) -> Id {
        key(self.id)
    }
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.index
            .cmp(&other.index)
            .then_with(|| self.name.cmp(&other.name))
    }
}

/// A clip sorts by where it sits in time.
impl Identified for Clip {
    fn id(&self) -> Id {
        key(self.id)
    }
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.start
            .total_cmp(&other.start)
            .then_with(|| self.in_point.total_cmp(&other.in_point))
    }
}

/// A timeline marker sorts by its time.
impl Identified for Marker {
    fn id(&self) -> Id {
        key(self.id)
    }
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.t.total_cmp(&other.t)
    }
}

#[cfg(test)]
mod key_and_mask_tests {
    use super::*;
    use crate::param::{Interp, Param};

    const GREEN: [f64; 3] = [0.06, 0.72, 0.20];

    fn keyer() -> ChromaKey {
        ChromaKey {
            enabled: true,
            ..ChromaKey::default()
        }
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::too_many_lines,
            reason = "merged scenario: each former test is a labelled case block with its own fixture"
        )]
        #[expect(
            clippy::float_cmp,
            reason = "the value is stored, clamped to a literal bound, or a fully-in/fully-out coverage of exactly 0 or 1"
        )]
        fn keys_and_masks_cover_animate_and_despill;

        phase chroma_key_removes_the_key_hue_with_soft_edges_and_despill;
        {
            {
                let off = ChromaKey::default();
                assert!(!off.enabled);
                assert_eq!(
                    off.coverage(GREEN),
                    1.0,
                    "a key that is off keeps its own colour"
                );
                // On, but wound to zero tolerance: still nothing, and it says so.
                let zero = ChromaKey {
                    enabled: true,
                    tolerance: 0.0,
                    ..ChromaKey::default()
                };
                assert!(!zero.is_active());
                assert_eq!(zero.coverage(GREEN), 1.0);
            }
            {
                let k = keyer();
                assert_eq!(
                    k.coverage(GREEN),
                    0.0,
                    "the colour being keyed is removed outright"
                );
                for keep in [[0.9, 0.5, 0.15], [0.8, 0.1, 0.7], [0.1, 0.2, 0.9]] {
                    assert_eq!(k.coverage(keep), 1.0, "{keep:?} is nothing like the key");
                }
            }
            {
                let k = keyer();
                for gain in [0.2_f64, 0.35, 0.6, 1.0, 1.35] {
                    let shade = [
                        (GREEN[0] * gain).clamp(0.0, 1.0),
                        (GREEN[1] * gain).clamp(0.0, 1.0),
                        (GREEN[2] * gain).clamp(0.0, 1.0),
                    ];
                    assert_eq!(
                        k.coverage(shade),
                        0.0,
                        "green at {gain}× exposure is still the same green: {shade:?}",
                    );
                }
                // And an RGB-distance keyer would have kept the dark one: prove the
                // shades really are far apart in plain RGB, so the invariance above
                // is the keyer's doing and not an accident of the numbers.
                let dark = [GREEN[0] * 0.2, GREEN[1] * 0.2, GREEN[2] * 0.2];
                let rgb_gap: f64 = GREEN
                    .iter()
                    .zip(&dark)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(
                    rgb_gap > 0.3,
                    "the two shades are {rgb_gap:.2} apart in RGB"
                );
            }
            {
                let k = keyer();
                assert_eq!(
                    k.coverage([0.0, 0.0, 0.0]),
                    1.0,
                    "black is not a colour to key on"
                );
                let almost = [GREEN[0] * 0.02, GREEN[1] * 0.02, GREEN[2] * 0.02];
                assert!(
                    k.coverage(almost) > 0.0,
                    "a near-black pixel is not confidently green: {almost:?}",
                );
            }
            {
                // A green diluted halfway toward grey: near the key but not on it.
                let edge = [
                    GREEN[0].midpoint(0.5),
                    GREEN[1].midpoint(0.5),
                    GREEN[2].midpoint(0.5),
                ];
                // Place the band around wherever that colour actually falls, read
                // off the keyer itself rather than recomputed here — a test that
                // re-derives the distance would pass while the keyer was wrong.
                let d = keyer().distance(edge);
                assert!(d > 0.05, "the diluted green is off the key: {d:.3}");
                let hard = ChromaKey {
                    tolerance: d * 0.5,
                    softness: 0.0,
                    ..keyer()
                };
                let soft = ChromaKey {
                    tolerance: d * 0.5,
                    softness: d,
                    ..keyer()
                };
                assert_eq!(
                    hard.coverage(edge),
                    1.0,
                    "with no softness the edge is a step"
                );
                let partial = soft.coverage(edge);
                assert!(
                    partial > 0.0 && partial < 1.0,
                    "softness must give the edge a partial matte, got {partial}",
                );
                assert_eq!(
                    soft.coverage([0.5, 0.5, 0.5]),
                    1.0,
                    "neutral grey is nowhere near"
                );
            }
            {
                let k = ChromaKey {
                    spill: 1.0,
                    ..keyer()
                };
                let tinted = [0.62, 0.58, 0.36];
                let clean = k.despilled(tinted);
                let luma = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                assert!(
                    (luma(clean) - luma(tinted)).abs() < 0.02,
                    "brightness is left alone: {:.3} → {:.3}",
                    luma(tinted),
                    luma(clean),
                );
                let toward_key = |c: [f64; 3]| {
                    let (kb, kr) = ChromaKey::chroma(k.color);
                    let n = (kb * kb + kr * kr).sqrt();
                    let (pb, pr) = ChromaKey::chroma(c);
                    (pb * kb + pr * kr) / n
                };
                assert!(
                    toward_key(clean) < toward_key(tinted) - 1e-3,
                    "the key hue is reduced: {:.4} → {:.4}",
                    toward_key(tinted),
                    toward_key(clean),
                );
            }
            {
                let k = ChromaKey {
                    spill: 1.0,
                    ..keyer()
                };
                let magenta = [0.7, 0.1, 0.6];
                assert_eq!(k.despilled(magenta), magenta);
            }
        }

        phase masks_cover_shape_feather_invert_move_and_rotate;
        {
            {
                let m = Mask::default();
                assert!(!m.is_active());
                for (u, v) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)] {
                    assert_eq!(m.coverage(u, v, 16.0 / 9.0), 1.0);
                }
            }
            {
                let m = Mask {
                    shape: MaskShape::Ellipse,
                    w: 0.5,
                    h: 0.5,
                    feather: 0.1,
                    ..Mask::default()
                };
                assert!(
                    (m.coverage(0.5, 0.5, 1.0) - 1.0).abs() < 1e-9,
                    "dead centre is kept"
                );
                assert_eq!(
                    m.coverage(0.02, 0.02, 1.0),
                    0.0,
                    "a frame corner is outside it"
                );
                assert_eq!(m.coverage(0.98, 0.5, 1.0), 0.0, "so is the far edge");
            }
            {
                let base = Mask {
                    w: 0.8,
                    h: 0.8,
                    feather: 0.02,
                    ..Mask::default()
                };
                let rect = Mask {
                    shape: MaskShape::Rect,
                    ..base
                };
                let ellipse = Mask {
                    shape: MaskShape::Ellipse,
                    ..base
                };
                // Just inside the box's corner: inside the rect, outside the ellipse
                // (the ellipse's radius there is sqrt(2) of its half-extent).
                let (u, v) = (0.5 + 0.36, 0.5 + 0.36);
                assert!(rect.coverage(u, v, 1.0) > 0.9, "the rect keeps its corner");
                assert_eq!(ellipse.coverage(u, v, 1.0), 0.0, "the ellipse does not");
            }
            {
                let sharp = Mask {
                    shape: MaskShape::Ellipse,
                    w: 0.6,
                    h: 0.6,
                    feather: 0.001,
                    ..Mask::default()
                };
                let soft = Mask {
                    feather: 0.6,
                    ..sharp
                };
                let (u, v) = (0.5 + 0.3 * 0.8, 0.5);
                assert!(
                    (sharp.coverage(u, v, 1.0) - 1.0).abs() < 1e-6,
                    "unfeathered, still fully inside"
                );
                let ramped = soft.coverage(u, v, 1.0);
                assert!(
                    ramped > 0.0 && ramped < 1.0,
                    "feathered, the same point is part-way through the edge: {ramped}",
                );
            }
            {
                let m = Mask {
                    shape: MaskShape::Ellipse,
                    w: 0.5,
                    h: 0.5,
                    feather: 0.1,
                    ..Mask::default()
                };
                let holed = Mask { invert: true, ..m };
                assert!((m.coverage(0.5, 0.5, 1.0) + holed.coverage(0.5, 0.5, 1.0) - 1.0).abs() < 1e-9);
                assert_eq!(
                    holed.coverage(0.5, 0.5, 1.0),
                    0.0,
                    "the centre is now the hole"
                );
                assert_eq!(
                    holed.coverage(0.02, 0.02, 1.0),
                    1.0,
                    "and the corner is kept"
                );
            }
            {
                let centred = Mask {
                    shape: MaskShape::Ellipse,
                    w: 0.3,
                    h: 0.3,
                    ..Mask::default()
                };
                let right = Mask { x: 0.3, ..centred };
                assert_eq!(
                    right.coverage(0.5, 0.5, 1.0),
                    0.0,
                    "the centre is no longer inside"
                );
                assert!(
                    right.coverage(0.8, 0.5, 1.0) > 0.9,
                    "but the point it moved to is"
                );
            }
            {
                let fa = 16.0 / 9.0;
                let tall = Mask {
                    shape: MaskShape::Rect,
                    w: 0.12,
                    h: 0.8,
                    feather: 0.02,
                    ..Mask::default()
                };
                let turned = Mask {
                    rotation: 90.0,
                    ..tall
                };
                // A point out along the frame's x axis: outside the upright sliver,
                // inside it once the sliver is laid on its side. The distance is
                // scaled by the frame aspect so it matches the shape's own units.
                let u = 0.5 + 0.3 / fa;
                assert_eq!(
                    tall.coverage(u, 0.5, fa),
                    0.0,
                    "outside the narrow upright bar"
                );
                assert!(
                    turned.coverage(u, 0.5, fa) > 0.9,
                    "inside it once turned on its side"
                );
                assert_eq!(turned.coverage(0.5, 0.5 + 0.3, fa), 0.0);
            }
            {
                let t = Transform::pip(0.3, (1.0, -1.0), 0.04);
                let m = Mask::over(MaskShape::Ellipse, &t, 16.0 / 9.0, 16.0 / 9.0);
                assert_eq!(m.shape, MaskShape::Ellipse);
                assert!(
                    (m.x - t.pos_x).abs() < 1e-9,
                    "centred on where the picture went"
                );
                assert!((m.y - t.pos_y).abs() < 1e-9);
                assert!((m.w - 0.3).abs() < 1e-6, "and sized to it: {}", m.w);
                assert!((m.h - 0.3).abs() < 1e-6);
                // The middle of the inset picture is inside the fitted mask, and the
                // middle of the frame — where a default mask would have gone — is not.
                assert!(m.coverage(0.5 + m.x, 0.5 + m.y, 16.0 / 9.0) > 0.9);
                assert_eq!(m.coverage(0.5, 0.5, 16.0 / 9.0), 0.0);
            }
            {
                let m = Mask::over(MaskShape::Rect, &Transform::default(), 1.0, 16.0 / 9.0);
                assert!(
                    (m.w - 9.0 / 16.0).abs() < 1e-6,
                    "pillarboxed to the source's aspect: {}",
                    m.w
                );
                assert!((m.h - 1.0).abs() < 1e-6, "and full height");
            }
        }

        phase key_and_mask_parameters_animate_through_their_named_fields;
        {
            {
                let c = keyed_clip();
                assert_eq!(c.key_at(3.0), c.key);
                assert_eq!(c.mask_at(3.0), c.mask);
            }
            {
                let mut c = keyed_clip();
                // Clip-local 0 and 4 — the clip starts at timeline 2.0.
                c.set_key_at(Param::MaskX, 2.0, -0.4, Interp::Linear);
                c.set_key_at(Param::MaskX, 6.0, 0.4, Interp::Linear);
                assert!(
                    (c.mask_at(2.0).x + 0.4).abs() < 1e-9,
                    "at the head it is left"
                );
                assert!(c.mask_at(4.0).x.abs() < 1e-9, "half way it is centred");
                assert!(
                    (c.mask_at(6.0).x - 0.4).abs() < 1e-9,
                    "at the tail it is right"
                );
                // The shape and the invert flag are not animatable and must survive.
                assert_eq!(c.mask_at(4.0).shape, MaskShape::Ellipse);
                // And nothing else on the mask drifted.
                assert!((c.mask_at(4.0).w - c.mask.w).abs() < 1e-9);
            }
            {
                let mut c = keyed_clip();
                c.set_key_at(Param::KeyTolerance, 2.0, 0.0, Interp::Linear);
                c.set_key_at(Param::KeyTolerance, 6.0, 0.5, Interp::Linear);
                assert!(
                    !c.key_at(2.0).is_active(),
                    "at the head the key removes nothing"
                );
                assert!((c.key_at(4.0).tolerance - 0.25).abs() < 1e-9);
                assert!(c.key_at(6.0).is_active(), "by the tail it is keying");
                // The key colour is not a curve and must come through untouched.
                assert_eq!(c.key_at(4.0).color, c.key.color);
                assert!(c.key_at(4.0).enabled);
            }
            {
                let mut c = keyed_clip();
                for (p, v) in [
                    (Param::KeyTolerance, 0.31),
                    (Param::KeySoftness, 0.17),
                    (Param::KeySpill, 0.62),
                    (Param::MaskX, -0.22),
                    (Param::MaskY, 0.44),
                    (Param::MaskW, 0.71),
                    (Param::MaskH, 1.3),
                    (Param::MaskRotation, 37.0),
                    (Param::MaskFeather, 0.09),
                ] {
                    c.set_param_const(p, v);
                    assert_eq!(
                        c.param_const(p),
                        Some(v),
                        "{p:?} round-trips through its field"
                    );
                    assert!(
                        (c.param_at(p, 5.0) - v).abs() < 1e-12,
                        "{p:?} reads back at the playhead"
                    );
                }
                // The writes landed on the right structures, not on each other.
                assert!((c.key.tolerance - 0.31).abs() < 1e-12);
                assert!((c.mask.rotation - 37.0).abs() < 1e-12);
            }
        }
    }

    fn keyed_clip() -> Clip {
        Clip {
            id: Uuid::new_v4(),
            start: 2.0,
            in_point: 0.0,
            out_point: 6.0,
            key: ChromaKey {
                enabled: true,
                tolerance: 0.2,
                softness: 0.1,
                spill: 0.4,
                ..ChromaKey::default()
            },
            mask: Mask {
                shape: MaskShape::Ellipse,
                ..Mask::default()
            },
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {

    use crate::param::{Interp, Param};

    /// A one-clip project: a 20s source placed whole at t=0.
    fn speed_fixture() -> (Project, ClipId) {
        let mut p = Project::new("s");
        let mid = Uuid::new_v4();
        p.media.push(MediaItem {
            id: mid,
            name: "v.mp4".into(),
            kind: MediaKind::Video,
            duration: 20.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            ..Default::default()
        });
        let tid = Uuid::new_v4();
        p.tracks.push(Track {
            id: tid,
            name: "V1".into(),
            index: 1,
            ..Default::default()
        });
        let cid = p.add_clip(tid, mid, 0.0).expect("media exists");
        (p, cid)
    }

    tilo_test_env::scenario! {
        #[allow(
            clippy::too_many_lines,
            reason = "merged scenario: each former test is a labelled case block with its own fixture"
        )]
        #[expect(
            clippy::float_cmp,
            reason = "the value is stored, clamped to a literal bound, or a fully-in/fully-out coverage of exactly 0 or 1"
        )]
        fn a_clip_keeps_exact_values_through_speed_keys_trims_and_effects;

        phase clip_speed_maps_source_time_and_survives_splits_and_trims;
        {
            {
                let (mut p, cid) = speed_fixture();
                let c = p.clip_mut(cid).unwrap();
                assert!(
                    ((c.duration()) - (20.0)).abs() < 1e-9,
                    "normal speed is the source window"
                );
                assert!(
                    ((c.set_speed(2.0, false)) - (10.0)).abs() < 1e-9,
                    "2x halves the timeline length"
                );
                assert!(
                    ((c.source_span()) - (20.0)).abs() < 1e-9,
                    "but the source window is untouched"
                );
                assert!(
                    ((c.set_speed(0.5, false)) - (40.0)).abs() < 1e-9,
                    "and half speed doubles it"
                );
                assert!(
                    ((c.end()) - (40.0)).abs() < 1e-9,
                    "which moves the clip's right edge"
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.in_point = 2.0;
                    c.out_point = 12.0;
                }
                let at = |p: &Project, t: f64| p.clip(cid).unwrap().source_time(t);
                assert!(
                    ((at(&p, 0.0)) - (2.0)).abs() < 1e-9,
                    "the head shows the in-point"
                );
                assert!(
                    ((at(&p, 3.0)) - (5.0)).abs() < 1e-9,
                    "and 3s in is 3s of source"
                );

                p.clip_mut(cid).unwrap().set_speed(2.0, false);
                assert!(
                    ((at(&p, 0.0)) - (2.0)).abs() < 1e-9,
                    "the head is still the in-point"
                );
                assert!(
                    ((at(&p, 3.0)) - (8.0)).abs() < 1e-9,
                    "but at 2x, 3s in is 6s of source"
                );

                p.clip_mut(cid).unwrap().set_speed(1.0, true);
                assert!(
                    ((at(&p, 0.0)) - (12.0)).abs() < 1e-9,
                    "reversed, the head shows the out-point"
                );
                assert!(
                    ((at(&p, 3.0)) - (9.0)).abs() < 1e-9,
                    "and it walks back through the source"
                );
                assert!(
                    ((at(&p, 100.0)) - (2.0)).abs() < 1e-9,
                    "held at the in-point rather than running past it"
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.in_point = 4.0;
                    c.out_point = 6.0;
                    c.set_speed(4.0, false);
                }
                let c = p.clip(cid).unwrap();
                assert!(
                    ((c.duration()) - (0.5)).abs() < 1e-9,
                    "a 2s window at 4x is half a second"
                );
                assert!(
                    ((c.source_time(0.49)) - (5.96)).abs() < 1e-9,
                    "still inside the window"
                );
                assert!(
                    ((c.source_time(9.0)) - (6.0)).abs() < 1e-9,
                    "and past the end it holds the out-point"
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.out_point = 12.0;
                    c.set_speed(3.0, false);
                }
                // 12s of source at 3x is 4s of timeline; split at 1s in.
                assert!(
                    ((p.clip(cid).unwrap().duration()) - (4.0)).abs() < 1e-9,
                    "p.clip(cid).unwrap().duration() is {}, want {}",
                    p.clip(cid).unwrap().duration(),
                    4.0
                );
                let right = p.split_clip(cid, 1.0).expect("inside the clip");
                let left = p.clip(cid).unwrap();
                let right = p.clip(right).unwrap();
                assert!(
                    ((left.out_point) - (3.0)).abs() < 1e-9,
                    "one timeline second at 3x is three source seconds"
                );
                assert!(
                    ((right.in_point) - (3.0)).abs() < 1e-9,
                    "and the tail picks up exactly there"
                );
                assert!(
                    ((right.start) - (1.0)).abs() < 1e-9,
                    "right.start is {}, want {}",
                    right.start,
                    1.0
                );
                assert!(
                    (left.duration() + right.duration() - 4.0).abs() < 1e-9,
                    "the halves still add up to the original length",
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.in_point = 0.0;
                    c.out_point = 8.0;
                    c.set_speed(1.0, true);
                }
                // Reversed, the timeline runs 8 → 0 through the source.
                let right = p.split_clip(cid, 2.0).expect("inside the clip");
                let left = p.clip(cid).unwrap();
                let right = p.clip(right).unwrap();
                assert!(
                    ((left.in_point) - (6.0)).abs() < 1e-9,
                    "the head half plays source 8 → 6"
                );
                assert!(
                    ((left.out_point) - (8.0)).abs() < 1e-9,
                    "left.out_point is {}, want {}",
                    left.out_point,
                    8.0
                );
                assert!(
                    ((right.out_point) - (6.0)).abs() < 1e-9,
                    "and the tail picks up at 6 going down"
                );
                assert!(
                    ((right.in_point) - (0.0)).abs() < 1e-9,
                    "right.in_point is {}, want {}",
                    right.in_point,
                    0.0
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.start = 10.0;
                    c.in_point = 0.0;
                    c.out_point = 8.0;
                    c.set_speed(2.0, false);
                }
                // Pull the in-point 2 source-seconds later. At 2x that is one
                // timeline second, so the clip's left edge moves by one, not two.
                p.trim_in(cid, 2.0);
                let c = p.clip(cid).unwrap();
                assert!(
                    ((c.in_point) - (2.0)).abs() < 1e-9,
                    "c.in_point is {}, want {}",
                    c.in_point,
                    2.0
                );
                assert!(
                    ((c.start) - (11.0)).abs() < 1e-9,
                    "the left edge moved by the timeline seconds trimmed away"
                );
                assert!(((c.duration()) - (3.0)).abs() < 1e-9, "6s of source at 2x");
            }
            {
                assert_eq!(Speed::new(0.0, false).rate(), MIN_SPEED);
                assert_eq!(Speed::new(1e9, false).rate(), MAX_SPEED);
                assert_eq!(Speed::new(2.0, false).shown(), ("2".to_owned(), false));
                assert_eq!(Speed::new(0.5, true).shown(), ("0.50".to_owned(), true));
                assert!(Speed::default().is_normal());
                assert_eq!(Speed::new(2.0, true).signed(), -2.0);
            }
        }

        phase animated_parameters_are_clip_relative_and_read_through_one_api;
        {
            {
                let (mut p, cid) = speed_fixture();
                p.clip_mut(cid).unwrap().opacity = 0.4;
                assert_eq!(
                    p.clip(cid).unwrap().param_at(Param::Opacity, 3.0),
                    0.4,
                    "with no curve, the field is the value at every instant",
                );
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.set_key_at(Param::Opacity, 0.0, 0.0, Interp::Linear);
                    c.set_key_at(Param::Opacity, 10.0, 1.0, Interp::Linear);
                }
                let c = p.clip(cid).unwrap();
                assert_eq!(c.param_at(Param::Opacity, 0.0), 0.0, "now the curve wins");
                assert!((c.param_at(Param::Opacity, 5.0) - 0.5).abs() < 1e-9);
                assert_eq!(c.opacity, 0.4, "and the constant is still there underneath");
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.set_key_at(Param::Opacity, 0.0, 0.0, Interp::Linear);
                    c.set_key_at(Param::Opacity, 4.0, 1.0, Interp::Linear);
                }
                let before = p.clip(cid).unwrap().param_at(Param::Opacity, 2.0);
                p.move_clip(cid, 30.0);
                let after = p.clip(cid).unwrap().param_at(Param::Opacity, 32.0);
                assert!(
                    ((before) - (after)).abs() < 1e-9,
                    "the same point in the clip has the same value"
                );
                assert!((before - 0.5).abs() < 1e-9);
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.out_point = 8.0;
                    c.set_key_at(Param::Opacity, 0.0, 0.0, Interp::Linear);
                    c.set_key_at(Param::Opacity, 8.0, 1.0, Interp::Linear);
                }
                let at_cut = p.clip(cid).unwrap().param_at(Param::Opacity, 3.0);
                let right = p.split_clip(cid, 3.0).expect("inside");
                assert!(
                    (p.clip(cid).unwrap().param_at(Param::Opacity, 3.0) - at_cut).abs() < 1e-9,
                    "the head half ends on the value it had at the cut",
                );
                assert!(
                    (p.clip(right).unwrap().param_at(Param::Opacity, 3.0) - at_cut).abs() < 1e-9,
                    "and the tail half starts on it",
                );
                // And each half still animates rather than freezing.
                let tail = p.clip(right).unwrap();
                assert!(
                    tail.param_at(Param::Opacity, 7.0) > at_cut,
                    "the tail keeps rising"
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.filters.brightness = 0.3;
                    c.transform.scale_x = 0.8;
                    c.set_key_at(Param::Brightness, 0.0, 0.1, Interp::Linear);
                    c.set_key_at(Param::Brightness, 4.0, 0.9, Interp::Linear);
                    c.set_key_at(Param::ScaleX, 0.0, 1.0, Interp::Hold);
                    c.set_key_at(Param::ScaleX, 4.0, 2.0, Interp::Linear);
                }
                let c = p.clip(cid).unwrap();
                assert!(
                    (c.filters_at(2.0).brightness - 0.5).abs() < 1e-9,
                    "the graded axis animates"
                );
                assert_eq!(
                    c.filters_at(2.0).contrast,
                    0.5,
                    "an unkeyed axis keeps its constant",
                );
                assert_eq!(c.transform_at(2.0).scale_x, 1.0, "a held key does not ramp");
                assert_eq!(c.transform_at(4.0).scale_x, 2.0);
                assert_eq!(
                    c.transform_at(2.0).scale_y,
                    1.0,
                    "an unkeyed channel is its constant"
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                let orphan = Uuid::from_u128(7);
                let vignette = {
                    let c = p.clip_mut(cid).unwrap();
                    c.add_effect(EffectKind::Vignette);
                    let vignette = c.effects[0].id;
                    c.set_key_at(Param::EffectAmount(vignette), 0.0, 0.0, Interp::Linear);
                    c.set_key_at(Param::EffectAmount(vignette), 4.0, 1.0, Interp::Linear);
                    // A curve on an effect the stack does not have.
                    c.set_key_at(Param::EffectAmount(orphan), 0.0, 0.5, Interp::Linear);
                    vignette
                };
                let c = p.clip(cid).unwrap();
                let mid = c.effects_at(2.0);
                assert_eq!(mid.len(), 1, "the orphan curve adds no effect");
                assert!(
                    (mid[0].amount - 0.5).abs() < 1e-9,
                    "the real one animates: {mid:?}"
                );
                assert_eq!(
                    c.param_const(Param::EffectAmount(orphan)),
                    None,
                    "and has no constant either"
                );

                // Reordering the stack keeps each curve on its own effect;
                // removing an effect takes its curve with it.
                let c = p.clip_mut(cid).unwrap();
                c.add_effect(EffectKind::Vignette);
                let second = c.effects[1].id;
                c.set_key_at(Param::EffectAmount(second), 0.0, 0.25, Interp::Linear);
                assert!(c.move_effect_id(second, true));
                assert_eq!(c.effects[0].id, second);
                let moved = c.effects_at(2.0);
                assert!((moved[0].amount - 0.25).abs() < 1e-9, "{moved:?}");
                assert!((moved[1].amount - 0.5).abs() < 1e-9, "{moved:?}");
                assert!(c.remove_effect_id(vignette));
                assert!(!c.anim.is_animated(Param::EffectAmount(vignette)));
                assert!(c.anim.is_animated(Param::EffectAmount(second)));
            }
            {
                let (mut p, cid) = speed_fixture();
                let c = p.clip_mut(cid).unwrap();
                // Nothing keyed: not animated anywhere.
                assert!(!c.anim.is_animated(Param::Opacity));
                assert!(!c.has_key_at(Param::Opacity, 2.0));
                // Keyed at 2s: animated, and the key is *on* 2s.
                c.set_key_at(Param::Opacity, 2.0, 0.4, Interp::Linear);
                assert!(c.anim.is_animated(Param::Opacity));
                assert!(c.has_key_at(Param::Opacity, 2.0));
                // 5s is animated but between keys — the third, distinct state.
                assert!(!c.has_key_at(Param::Opacity, 5.0));
                // Half a frame away still counts as on the key; a whole frame does not.
                assert!(c.has_key_at(Param::Opacity, 2.0 + KEY_TOL * 0.9));
                assert!(!c.has_key_at(Param::Opacity, 2.0 + 0.1));
            }
            {
                let (mut p, cid) = speed_fixture();
                let c = p.clip_mut(cid).unwrap();
                c.start = 10.0;
                c.set_key_at(Param::Opacity, 12.0, 0.5, Interp::Linear);
                c.set_key_at(Param::Brightness, 12.0, 0.7, Interp::Linear);
                c.set_key_at(Param::Opacity, 16.0, 1.0, Interp::Linear);
                assert_eq!(c.key_times(), vec![12.0, 16.0], "absolute, sorted, deduped");
                assert_eq!(c.next_key_after(10.0), Some(12.0));
                assert_eq!(c.next_key_after(12.0), Some(16.0));
                assert_eq!(
                    c.next_key_after(16.0),
                    None,
                    "navigation stops, never wraps"
                );
                assert_eq!(c.prev_key_before(16.0), Some(12.0));
                assert_eq!(c.prev_key_before(12.0), None);
            }
            {
                let (mut p, cid) = speed_fixture();
                let c = p.clip_mut(cid).unwrap();
                c.set_key_at(Param::PosX, 3.0, 0.25, Interp::Linear);
                assert_eq!(c.key_interp_at(Param::PosX, 3.0), Some(Interp::Linear));
                assert_eq!(c.key_interp_at(Param::PosX, 9.0), None, "no key, no shape");
                assert!(c.set_interp_at(Param::PosX, 3.0, Interp::Ease));
                assert_eq!(c.key_interp_at(Param::PosX, 3.0), Some(Interp::Ease));
                assert!(
                    !c.set_interp_at(Param::PosX, 9.0, Interp::Hold),
                    "nothing there to re-shape"
                );
                // Re-shaping must not disturb the value the key holds.
                assert!(
                    ((c.param_at(Param::PosX, 3.0)) - (0.25)).abs() < 1e-9,
                    "c.param_at(Param::PosX, 3.0) is {}, want {}",
                    c.param_at(Param::PosX, 3.0),
                    0.25
                );
            }
        }

        phase clip_add_split_and_trim_respect_the_source_window;
        {
            {
                let (p, _m, _t, cid) = project_with_clip();
                let c = p.clip(cid).unwrap();
                assert_eq!(c.in_point, 0.0);
                assert_eq!(c.out_point, 20.0);
                assert_eq!(c.duration(), 20.0);
                assert_eq!(c.end(), 20.0);
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip();
                let right = p.split_clip(cid, 8.0).unwrap();
                let left = p.clip(cid).unwrap();
                let right = p.clip(right).unwrap();
                assert!((left.end() - 8.0).abs() < 1e-9);
                assert!((right.start - 8.0).abs() < 1e-9);
                assert!((left.out_point - right.in_point).abs() < 1e-9);
                assert!((left.duration() + right.duration() - 20.0).abs() < 1e-9);
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip();
                assert!(p.split_clip(cid, 0.0).is_none());
                assert!(p.split_clip(cid, 25.0).is_none());
                assert_eq!(p.clips.len(), 1);
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip();
                p.trim_in(cid, 3.0);
                let c = p.clip(cid).unwrap();
                assert!((c.in_point - 3.0).abs() < 1e-9);
                assert!((c.start - 3.0).abs() < 1e-9);
                // right edge unchanged
                assert!((c.end() - 20.0).abs() < 1e-9);
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip();
                p.trim_out(cid, 50.0); // way past the 20s source
                let c = p.clip(cid).unwrap();
                assert!((c.out_point - 20.0).abs() < 1e-9);
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip();
                p.trim_in(cid, 1000.0);
                let c = p.clip(cid).unwrap();
                assert!(c.duration() >= MIN_CLIP - 1e-9);
            }
        }

        phase fades_and_effect_stacks_edit_with_stable_ids;
        {
            {
                let (mut p, _m, _t, cid) = project_with_clip(); // [0,20]
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.fade_in = 2.0;
                    c.fade_out = 4.0;
                }
                let c = p.clip(cid).unwrap();
                assert!(c.envelope(0.0) < 0.01, "silent at the very head");
                assert!(
                    (c.envelope(1.0) - 0.5).abs() < 1e-6,
                    "half through a 2s fade-in"
                );
                assert!((c.envelope(10.0) - 1.0).abs() < 1e-6, "full in the middle");
                assert!(
                    (c.envelope(18.0) - 0.5).abs() < 1e-6,
                    "half through a 4s fade-out"
                );
                assert!(c.envelope(20.0) < 0.01, "silent at the tail");
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip(); // [0,20]
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.fade_in = 2.0;
                    c.fade_out = 3.0;
                }
                let right = p.split_clip(cid, 8.0).unwrap();
                let left = p.clip(cid).unwrap();
                let right = p.clip(right).unwrap();
                assert!((left.fade_in - 2.0).abs() < 1e-9, "head keeps fade-in");
                assert_eq!(left.fade_out, 0.0, "head loses tail fade");
                assert_eq!(right.fade_in, 0.0, "tail loses head fade");
                assert!((right.fade_out - 3.0).abs() < 1e-9, "tail keeps fade-out");
            }
            {
                let (mut p, _m, _t, cid) = project_with_clip();
                let c = p.clip_mut(cid).unwrap();
                assert!(c.effects.is_empty(), "a fresh clip has no effects");
                c.add_effect(EffectKind::Grayscale);
                c.add_effect(EffectKind::Sepia);
                c.add_effect(EffectKind::Invert);
                let kinds = |c: &Clip| c.effects.iter().map(|e| e.kind).collect::<Vec<_>>();
                assert_eq!(
                    kinds(c),
                    vec![EffectKind::Grayscale, EffectKind::Sepia, EffectKind::Invert]
                );
                assert!((c.effects[0].amount - EffectKind::Grayscale.default_amount()).abs() < 1e-9);
                // Reorder: move Invert (idx 2) up.
                let invert = c.effects[2].id;
                assert!(c.move_effect_id(invert, true));
                assert_eq!(
                    kinds(c),
                    vec![EffectKind::Grayscale, EffectKind::Invert, EffectKind::Sepia]
                );
                c.remove_effect(0);
                assert_eq!(kinds(c), vec![EffectKind::Invert, EffectKind::Sepia]);
                // Out-of-range moves / removes are no-ops.
                let (head, tail) = (c.effects[0].id, c.effects[1].id);
                assert!(!c.move_effect_id(head, true));
                assert!(!c.move_effect_id(tail, false));
                c.remove_effect(9);
                assert_eq!(kinds(c), vec![EffectKind::Invert, EffectKind::Sepia]);
            }
        }
    }

    tilo_test_env::scenario! {
        fn the_timeline_marks_orders_places_and_mutes_its_clips;

        phase markers_merge_navigate_and_split_with_their_clips;
        {
            {
                let (mut p, cid) = speed_fixture();
                p.clip_mut(cid).unwrap().start = 10.0;
                p.add_marker(5.0, "intro", 1);
                p.add_marker(1.0, "slate", 2);
                assert_eq!(
                    p.markers
                        .iter()
                        .map(|m| m.name.as_str())
                        .collect::<Vec<_>>(),
                    vec!["slate", "intro"],
                    "project markers are kept in time order",
                );
                // A clip marker is stored clip-local but reads back absolute.
                p.clip_mut(cid)
                    .unwrap()
                    .add_marker(13.0, "beat", 3)
                    .expect("inside the clip");
                assert!(
                    ((p.clip(cid).unwrap().markers[0].t) - (3.0)).abs() < 1e-9,
                    "stored relative to the clip"
                );
                let all = p.all_markers();
                let times: Vec<f64> = all.iter().map(|(t, _, _)| *t).collect();
                assert_eq!(
                    times,
                    vec![1.0, 5.0, 13.0],
                    "and merges onto one absolute timeline"
                );
                assert_eq!(all[2].2, Some(cid), "carrying which clip it belongs to");
            }
            {
                let (mut p, cid) = speed_fixture();
                assert!(
                    p.clip_mut(cid)
                        .unwrap()
                        .add_marker(999.0, "nope", 0)
                        .is_none(),
                    "a marker past the clip is not silently pinned to its end",
                );
                assert!(p.clip(cid).unwrap().markers.is_empty());
            }
            {
                let mut p = Project::new("m");
                p.add_marker(2.0, "a", 0);
                p.add_marker(8.0, "b", 0);
                assert_eq!(p.next_marker_at(0.0), Some(2.0));
                assert_eq!(p.next_marker_at(2.0), Some(8.0), "strictly after");
                assert_eq!(p.next_marker_at(8.0), None, "no wrap at the end");
                assert_eq!(p.prev_marker_at(8.0), Some(2.0));
                assert_eq!(p.prev_marker_at(0.0), None, "nor at the start");
            }
            {
                let (mut p, cid) = speed_fixture();
                p.clip_mut(cid).unwrap().out_point = 10.0;
                for (t, name) in [(2.0, "early"), (7.0, "late")] {
                    p.clip_mut(cid)
                        .unwrap()
                        .add_marker(t, name, 0)
                        .expect("inside");
                }
                let right = p.split_clip(cid, 5.0).expect("inside");
                assert_eq!(
                    p.clip(cid)
                        .unwrap()
                        .markers
                        .iter()
                        .map(|m| m.name.as_str())
                        .collect::<Vec<_>>(),
                    vec!["early"],
                );
                let tail = p.clip(right).unwrap();
                assert_eq!(tail.markers.len(), 1);
                assert_eq!(tail.markers[0].name, "late");
                assert!(
                    ((tail.markers[0].t) - (2.0)).abs() < 1e-9,
                    "rebased onto the tail's own start"
                );
            }
            {
                let (mut p, cid) = speed_fixture();
                p.add_marker(4.0, "act two", 1);
                {
                    let c = p.clip_mut(cid).unwrap();
                    c.start = 0.0;
                    c.add_marker(9.0, "beat", 2);
                }
                // The clip marker is stored clip-local but navigates absolutely.
                assert_eq!(p.next_marker_at(0.0), Some(4.0));
                assert_eq!(
                    p.next_marker_at(4.0),
                    Some(9.0),
                    "a clip marker is a destination too"
                );
                assert_eq!(p.next_marker_at(9.0), None);
                assert_eq!(p.prev_marker_at(9.0), Some(4.0));
                assert_eq!(p.prev_marker_at(4.0), None);
            }
        }

        phase transforms_and_filters_default_to_the_identity;
        {
            {
                let t = Transform::default();
                assert!(t.is_identity());
                assert!(!t.is_cropped());
                assert_eq!(t.crop_rect(), (0.0, 0.0, 1.0, 1.0), "nothing cropped away");
                let pip = Transform::pip(0.25, (1.0, -1.0), 0.05);
                assert!(!pip.is_identity());
                assert!(pip.pos_x > 0.0 && pip.pos_y < 0.0, "top-right: {pip:?}");
                assert!((pip.scale_x - 0.25).abs() < 1e-9);
            }
            {
                let t = Transform {
                    crop_left: 0.8,
                    crop_right: 0.8,
                    ..Transform::default()
                };
                let (l, _, r, _) = t.crop_rect();
                assert!(
                    r > l,
                    "a fully cropped rect would make the inside-test meaningless: {l}..{r}"
                );
            }
            {
                assert!(Filters::default().is_identity());
                assert!(
                    (Filters::gain(0.5) - 1.0).abs() < 1e-9,
                    "0.5 slider = unity gain"
                );
                assert!(Filters::gain(0.0) < 1e-9);
                assert!((Filters::gain(1.0) - 2.0).abs() < 1e-9);
            }
        }

        phase timeline_edits_order_ripple_snap_and_paste;
        {
            {
                let (mut p, mid, _t, _cid) = project_with_clip();
                let t2 = Track {
                    id: Uuid::new_v4(),
                    name: "V2".into(),
                    kind: TrackKind::Video,
                    index: 2,
                    muted: false,
                    locked: false,
                    solo: false,
                    gain_db: 0.0,
                    pan: 0.0,
                    ..Default::default()
                };
                let t2id = t2.id;
                p.tracks.push(t2);
                let over = p.add_clip(t2id, mid, 0.0).unwrap();
                let top = p.top_video_clip_at(5.0).unwrap();
                assert_eq!(top.id, over, "V2 clip must win over V1 at the same time");
            }
            {
                let mut p = Project::new("t");
                for (name, kind, index) in [
                    ("V1", TrackKind::Video, 1),
                    ("V2", TrackKind::Video, 2),
                    ("A1", TrackKind::Audio, 1),
                    ("A2", TrackKind::Audio, 2),
                ] {
                    p.tracks.push(Track {
                        id: Uuid::new_v4(),
                        name: name.into(),
                        kind,
                        index,
                        muted: false,
                        locked: false,
                        solo: false,
                        gain_db: 0.0,
                        pan: 0.0,
                        ..Default::default()
                    });
                }
                let order: Vec<&str> = p.display_tracks().iter().map(|t| t.name.as_str()).collect();
                assert_eq!(order, vec!["V2", "V1", "A1", "A2"]);
            }
            {
                let (mut p, mid, tid, first) = project_with_clip();
                // first occupies [0,20]. Place two more after it.
                let second = p.add_clip(tid, mid, 20.0).unwrap();
                let third = p.add_clip(tid, mid, 40.0).unwrap();
                let first_dur = p.clip(first).unwrap().duration();
                let moved = p.ripple_delete(first);
                assert!(moved.contains(&second) && moved.contains(&third));
                assert!((p.clip(second).unwrap().start - (20.0 - first_dur)).abs() < 1e-9);
                assert!((p.clip(third).unwrap().start - (40.0 - first_dur)).abs() < 1e-9);
                assert_eq!(p.clips.len(), 2);
            }
            {
                let (p, _m, _t, cid) = project_with_clip();
                // Candidates include 0.0 and the clip end (20.0) and playhead 7.0.
                let cands = p.snap_candidates(Uuid::new_v4(), 7.0);
                // 19.9 is within 0.2 of the 20.0 clip end → snaps.
                assert!((Project::snap_to_candidates(19.9, &cands, 0.2) - 20.0).abs() < 1e-9);
                // 7.1 snaps to the playhead at 7.0.
                assert!((Project::snap_to_candidates(7.1, &cands, 0.2) - 7.0).abs() < 1e-9);
                // 12.0 is far from every candidate → unchanged.
                assert!((Project::snap_to_candidates(12.0, &cands, 0.2) - 12.0).abs() < 1e-9);
                let excl = p.snap_candidates(cid, 7.0);
                assert!((Project::snap_to_candidates(19.9, &excl, 0.2) - 19.9).abs() < 1e-9);
            }
            {
                let (mut p, _m, tid, cid) = project_with_clip();
                let src = p.clip(cid).unwrap().clone();
                let pasted = p.paste_clip(src, tid, 30.0);
                assert_ne!(pasted, cid, "pasted clip gets a fresh id");
                assert!((p.clip(pasted).unwrap().start - 30.0).abs() < 1e-9);
                p.clip_mut(pasted).unwrap().opacity = 0.1;
                assert!((p.clip(cid).unwrap().opacity - 1.0).abs() < 1e-9);
            }
        }

        phase moving_and_placing_clips_respects_kind_and_locks;
        {
            {
                let (mut p, _m, v1, cid) = project_with_clip();
                let (v2, _a1) = extra_tracks(&mut p);
                assert!(
                    p.move_clip_to(cid, v2, 3.5),
                    "a video clip lands on another video track"
                );
                let c = p.clip(cid).unwrap();
                assert_eq!(c.track, v2, "the clip now belongs to the target track");
                assert!((c.start - 3.5).abs() < 1e-9, "and moved to the drop time");
                assert!(p.clips_on(v1).is_empty(), "it left the source track");
                assert_eq!(p.clips_on(v2).len(), 1);
            }
            {
                let (mut p, _m, v1, cid) = project_with_clip();
                let (_v2, a1) = extra_tracks(&mut p);
                assert!(
                    !p.move_clip_to(cid, a1, 2.0),
                    "a video clip cannot land on an audio track"
                );
                let c = p.clip(cid).unwrap();
                assert_eq!(c.track, v1, "the clip stayed where it was");
                assert!(
                    (c.start - 0.0).abs() < 1e-9,
                    "and did not move in time either"
                );
            }
            {
                let (mut p, _m, v1, cid) = project_with_clip();
                let (v2, _a1) = extra_tracks(&mut p);
                // Locked destination.
                p.tracks.iter_mut().find(|t| t.id == v2).unwrap().locked = true;
                assert!(
                    !p.move_clip_to(cid, v2, 4.0),
                    "a locked track refuses a drop"
                );
                assert_eq!(p.clip(cid).unwrap().track, v1);
                // Locked source: even an unlocked destination refuses.
                p.tracks.iter_mut().find(|t| t.id == v2).unwrap().locked = false;
                p.tracks.iter_mut().find(|t| t.id == v1).unwrap().locked = true;
                assert!(
                    !p.move_clip_to(cid, v2, 4.0),
                    "a clip on a locked track cannot be moved off it"
                );
                assert_eq!(p.clip(cid).unwrap().track, v1);
            }
            {
                let (mut p, _m, v1, cid) = project_with_clip();
                assert!(p.clip_editable(cid));
                p.tracks.iter_mut().find(|t| t.id == v1).unwrap().locked = true;
                assert!(
                    !p.clip_editable(cid),
                    "a clip on a locked track is not editable"
                );
                assert!(p.track_locked(v1));
                assert!(
                    p.track_locked(Uuid::new_v4()),
                    "a missing track is treated as locked"
                );
            }
            {
                let (mut p, _m, v1, _cid) = project_with_clip();
                let (v2, a1) = extra_tracks(&mut p);
                assert_eq!(
                    p.placement_track(TrackKind::Video, Some(v2)),
                    Some(v2),
                    "an eligible hint wins"
                );
                assert_eq!(
                    p.placement_track(TrackKind::Audio, Some(v2)),
                    Some(a1),
                    "a kind-mismatched hint falls back to a track of the right kind",
                );
                // Locking every video track leaves nowhere to place a video clip.
                for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Video) {
                    t.locked = true;
                }
                assert_eq!(p.placement_track(TrackKind::Video, Some(v1)), None);
            }
        }

        phase track_mute_solo_and_clip_kind_decide_audibility;
        {
            {
                let (mut p, _m, v1, _cid) = project_with_clip();
                let (v2, a1) = extra_tracks(&mut p);
                // Nothing muted or soloed: everything plays.
                assert!(p.track_audible(v1) && p.track_audible(v2) && p.track_audible(a1));
                p.tracks.iter_mut().find(|t| t.id == v1).unwrap().muted = true;
                assert!(!p.track_audible(v1), "a muted track is silent");
                assert!(p.track_audible(v2), "its neighbours are not");
                // Solo the other video track: the muted one stays silent, and so does
                // every other video track — but the audio bed is untouched, because
                // solo is scoped per kind.
                p.tracks.iter_mut().find(|t| t.id == v2).unwrap().solo = true;
                assert!(p.any_solo(TrackKind::Video));
                assert!(!p.any_solo(TrackKind::Audio));
                assert!(p.track_audible(v2), "the soloed track plays");
                assert!(
                    !p.track_audible(v1),
                    "a non-soloed track of that kind does not"
                );
                assert!(p.track_audible(a1), "audio is unaffected by a video solo");
            }
            {
                let (mut p, _m, v1, _cid) = project_with_clip();
                {
                    let t = p.tracks.iter_mut().find(|t| t.id == v1).unwrap();
                    t.muted = true;
                    t.solo = true;
                }
                assert!(
                    p.track_audible(v1),
                    "soloing a muted track plays it, and keeps the mute flag for when solo is released",
                );
                assert!(p.track(v1).unwrap().muted, "the mute flag is preserved");
            }
            {
                let (mut p, _m, v1, cid) = project_with_clip();
                assert!(p.clip_audible(cid));
                p.tracks.iter_mut().find(|t| t.id == v1).unwrap().muted = true;
                assert!(!p.clip_audible(cid));
            }
            {
                let (p, _m, _v1, cid) = project_with_clip();
                assert_eq!(p.clip_kind(cid), TrackKind::Video);
            }
        }
    }

    use super::*;

    fn project_with_clip() -> (Project, MediaId, TrackId, ClipId) {
        let mut p = Project::new("t");
        let m = MediaItem {
            id: Uuid::new_v4(),
            name: "src".into(),
            kind: MediaKind::Video,
            duration: 20.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            palette: 0,
            path: media::workspace_path("src.mov"),
            ..Default::default()
        };
        let mid = m.id;
        p.media.push(m);
        let t = Track {
            id: Uuid::new_v4(),
            name: "V1".into(),
            kind: TrackKind::Video,
            index: 1,
            muted: false,
            locked: false,
            solo: false,
            gain_db: 0.0,
            pan: 0.0,
            ..Default::default()
        };
        let tid = t.id;
        p.tracks.push(t);
        let cid = p.add_clip(tid, mid, 0.0).unwrap();
        (p, mid, tid, cid)
    }

    /// A second video track and an audio track alongside the fixture's V1.
    fn extra_tracks(p: &mut Project) -> (TrackId, TrackId) {
        let v2 = Track {
            id: Uuid::new_v4(),
            name: "V2".into(),
            kind: TrackKind::Video,
            index: 2,
            muted: false,
            locked: false,
            solo: false,
            gain_db: 0.0,
            pan: 0.0,
            ..Default::default()
        };
        let a1 = Track {
            id: Uuid::new_v4(),
            name: "A1".into(),
            kind: TrackKind::Audio,
            index: 1,
            muted: false,
            locked: false,
            solo: false,
            gain_db: 0.0,
            pan: 0.0,
            ..Default::default()
        };
        let (v, a) = (v2.id, a1.id);
        p.tracks.push(v2);
        p.tracks.push(a1);
        (v, a)
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    fn shot() -> (Project, ClipId, TrackId) {
        let mut p = Project::new("interview");
        let media = Uuid::new_v4();
        p.media.push(MediaItem {
            id: media,
            name: "Interview_A.mp4".into(),
            kind: MediaKind::Video,
            duration: 30.0,
            has_audio: true,
            width: 1920,
            height: 1080,
            fps: 30.0,
            ..Default::default()
        });
        let v1 = Uuid::new_v4();
        p.tracks.push(Track {
            id: v1,
            name: "V1".into(),
            kind: TrackKind::Video,
            index: 1,
            ..Default::default()
        });
        let a1 = Uuid::new_v4();
        p.tracks.push(Track {
            id: a1,
            name: "A1".into(),
            kind: TrackKind::Audio,
            index: 1,
            ..Default::default()
        });
        let cid = p.add_clip(v1, media, 2.0).expect("place the picture");
        {
            let c = p.clip_mut(cid).expect("the clip");
            c.in_point = 4.0;
            c.out_point = 14.0;
            c.filters.saturation = 0.8;
        }
        (p, cid, a1)
    }

    /// The pair, already split.
    fn pair() -> (Project, ClipId, ClipId) {
        let (mut p, vid, a1) = shot();
        let aid = p.add_linked_audio(vid, a1).expect("split the sound off");
        (p, vid, aid)
    }

    tilo_test_env::scenario! {
        fn a_linked_shot_is_one_group_through_every_edit;

        phase linking_and_splitting_sound_forms_a_two_clip_group;
        {
            // Unlinking must not offer to split the sound off a second time: the sound clip is
            // still on the timeline, and splitting again makes a duplicate.
            {
                let (mut p, vid, aid) = pair();
                assert!(
                    !p.can_split_audio(vid),
                    "a linked shot has nothing to split",
                );

                p.unlink_clips(&[vid, aid]);
                assert!(!p.is_linked(vid), "the two no longer move together");
                assert!(
                    !p.can_split_audio(vid),
                    "its sound is on the timeline, unlinked — offering the split \
             again makes a duplicate of a clip the user can see",
                );
                assert_eq!(
                    p.detached_sound(vid),
                    Some(aid),
                    "and the editor can name it, which is what it offers to re-link",
                );

                let group = p.link_clips(&[vid, aid]).expect("two clips do link");
                assert!(p.is_linked(vid) && p.is_linked(aid));
                assert_eq!(p.clip(vid).expect("picture").link, Some(group));

                // Recovery still works: delete the sound and the split comes back,
                // or a shot whose audio track was removed would be silent forever.
                p.unlink_clips(&[vid, aid]);
                p.clips.retain(|c| c.id != aid);
                assert_eq!(p.detached_sound(vid), None);
                assert!(
                    p.can_split_audio(vid),
                    "with its sound gone, the shot must be offered one again",
                );
            }
            {
                let (p, vid, aid) = pair();
                let v = p.clip(vid).expect("picture");
                let a = p.clip(aid).expect("sound");
                assert_ne!(vid, aid, "the sound is its own clip, not the same one");
                assert_eq!(
                    a.media, v.media,
                    "both halves read the one source; the bin does not grow a copy"
                );
                assert!((a.start - v.start).abs() < 1e-9, "they start together");
                assert!((a.in_point - v.in_point).abs() < 1e-9);
                assert!((a.out_point - v.out_point).abs() < 1e-9);
                assert_eq!(
                    p.track(a.track).map(|t| t.kind),
                    Some(TrackKind::Audio),
                    "the sound lands on an audio track, which is what makes it \
             sliddable, levellable and cuttable on its own",
                );
                assert_eq!(v.link, a.link, "one shared group id");
                assert!(v.link.is_some());
                assert!(
                    v.sound_split,
                    "the picture must stop carrying the sound the audio clip now has",
                );
                assert!(
                    !a.sound_split,
                    "the sound half is where the sound comes from",
                );
                assert!(
                    a.filters.is_identity(),
                    "a grade describes frames the sound half never draws: {:?}",
                    a.filters,
                );
            }
            {
                // The whole reason it is a shared id rather than "my partner is clip
                // X": no dangling reference to repair, and no repair to conflict over.
                let (mut p, vid, aid) = pair();
                assert!(p.is_linked(vid) && p.is_linked(aid));
                assert_eq!(p.link_partners(vid), vec![aid]);
                p.delete_clip(aid);
                assert!(
                    !p.is_linked(vid),
                    "a group with one member is a clip, not a link",
                );
                assert!(p.link_partners(vid).is_empty());
                assert!(
                    p.clip(vid)
                        .expect("the picture is still there")
                        .link
                        .is_some(),
                    "and nothing had to be written to repair it",
                );
            }
            {
                let (mut p, vid, aid) = pair();
                assert_eq!(
                    p.link_clips(&[vid]),
                    None,
                    "one clip is not a link, and asking must change nothing",
                );
                let changed = p.unlink_clips(&[vid, aid]);
                assert_eq!(changed.len(), 2, "both halves changed: {changed:?}");
                // Two ordinary clips: nothing follows anything.
                assert!(!p.is_linked(vid) && !p.is_linked(aid));
                assert!(p.link_partners(vid).is_empty() && p.link_partners(aid).is_empty());
                // The group id survives the break, which is what still lets the
                // editor find the sound this shot was split from. Asserting
                // `link.is_none()` here used to stand in for "unlinked" — it was the
                // representation, not the claim, and keeping the id is what stops a
                // second copy of the sound being offered.
                assert!(p.clip(vid).expect("picture").link.is_some());
                assert_eq!(p.detached_sound(vid), Some(aid));
                // …and back again, on a fresh group id.
                let group = p.link_clips(&[vid, aid]).expect("two clips do link");
                assert_eq!(p.clip(vid).expect("picture").link, Some(group));
                assert_eq!(p.clip(aid).expect("sound").link, Some(group));
            }
            {
                let (p, vid, _a1) = shot();
                assert!(
                    p.can_split_audio(vid),
                    "a project made before links existed has to be able to get one",
                );
                let (mut p, vid, aid) = pair();
                assert!(
                    !p.can_split_audio(vid),
                    "not while a linked clip is already carrying that sound: it would \
             be heard twice",
                );
                assert!(!p.can_split_audio(aid), "and never off a sound clip");
                // Losing the sound half -- deleting the track it sits on takes every
                // one of them -- has to be recoverable, or every shot on the timeline
                // is permanently silent with nothing offering a way back.
                p.delete_clip(aid);
                assert!(
                    p.clip(vid).expect("picture").sound_split,
                    "the flag stays: the sound really did leave the picture",
                );
                assert!(
                    p.can_split_audio(vid),
                    "…but the clip it left for is gone, so the offer has to come back",
                );
            }
            {
                // The sound half references a *video* file. Reading its track kind off
                // the media would call it a video clip, and `can_place` would then
                // refuse to let it move along the track it is already on.
                let (p, vid, aid) = pair();
                assert_eq!(p.clip_kind(aid), TrackKind::Audio);
                assert_eq!(
                    p.media_kind_of(aid),
                    TrackKind::Video,
                    "the source really is a picture; it is the placement that differs",
                );
                assert_eq!(p.clip_kind(vid), TrackKind::Video);
                let a_track = p.clip(aid).expect("sound").track;
                assert!(
                    p.can_place(aid, a_track),
                    "the sound half must be able to move along its own track",
                );
                assert!(
                    !p.can_place(vid, a_track),
                    "and a picture clip still may not land on an audio track",
                );
            }
        }

        phase linked_halves_split_trim_retime_delete_and_paste_together;
        {
            {
                // Four clips in one group would make dragging the second half of the
                // shot drag the first half with it.
                let (mut p, vid, aid) = pair();
                let was = p.clip(vid).expect("picture").link;
                let pairs = p.split_linked(vid, 6.0);
                assert_eq!(pairs.len(), 2, "both tracks were cut: {pairs:?}");
                let tails: Vec<ClipId> = pairs.iter().map(|(_, t)| *t).collect();
                let tail_link = p.clip(tails[0]).expect("a tail").link;
                assert!(tail_link.is_some());
                assert_ne!(tail_link, was, "the tails are not in the heads' group");
                assert_eq!(
                    p.clip(tails[1]).expect("the other tail").link,
                    tail_link,
                    "but they are in each other's",
                );
                assert_eq!(
                    p.clip(vid).expect("head").link,
                    was,
                    "the heads keep theirs"
                );
                assert_eq!(p.clip(aid).expect("head").link, was);
                assert_eq!(p.link_group(tails[0]).len(), 2);
                assert_eq!(p.link_group(vid).len(), 2);
            }
            {
                let (mut p, vid, _aid) = pair();
                // Only the picture is offered to the cut (a locked sound track, say).
                let pairs = p.split_group(&[vid], 6.0);
                assert_eq!(pairs.len(), 1);
                let tail = pairs[0].1;
                assert!(
                    !p.is_linked(tail),
                    "a tail with no sibling must not stay in the group it was cut from",
                );
                // And it must not have inherited the head's *placement* either, or it
                // would be told its sound is already on the timeline and never be
                // offered one.
                assert!(
                    p.group_members(tail).is_empty(),
                    "the tail carries the head's group: {:?}",
                    p.group_members(tail),
                );
            }
            {
                // The halves do not have to hold identical windows -- a user can slide
                // the sound. Handing the follower the *raw* delta would move it by
                // more than the clip that was actually dragged, and the two would come
                // out of a single drag desynced by exactly the difference.
                let (mut p, vid, aid) = pair();
                p.clip_mut(vid).expect("picture").in_point = 1.0;
                p.clip_mut(aid).expect("sound").in_point = 6.0;
                let applied = p.trim_in_linked(vid, -5.0);
                assert!(
                    (applied - -1.0).abs() < 1e-9,
                    "the picture could only give back 1s of head: {applied}",
                );
                assert!((p.clip(vid).expect("picture").in_point - 0.0).abs() < 1e-9);
                assert!(
                    (p.clip(aid).expect("sound").in_point - 5.0).abs() < 1e-9,
                    "the sound took the same 1s, not the 5s that was asked for",
                );
            }
            {
                // The one field where drifting apart is not cosmetic: the gap grows
                // with every second of the shot and nothing on screen says why.
                let (mut p, vid, aid) = pair();
                p.set_speed_linked(vid, 2.0, true);
                let v = p.clip(vid).expect("picture");
                let a = p.clip(aid).expect("sound");
                assert_eq!(a.speed, v.speed, "both halves play at one rate");
                assert!((a.speed.rate() - 2.0).abs() < 1e-9);
                assert!(a.speed.reverse);
                assert!(
                    (a.duration() - v.duration()).abs() < 1e-9,
                    "so they still cover the same stretch of timeline",
                );
            }
            {
                let (mut p, vid, aid) = pair();
                let (v_track, a_track) = (
                    p.clip(vid).expect("picture").track,
                    p.clip(aid).expect("sound").track,
                );
                let media = p.clip(vid).expect("picture").media;
                let after_v = p.add_clip(v_track, media, 20.0).expect("a later picture");
                let after_a = p.add_clip(a_track, media, 20.0).expect("a later sound");
                let gap = p.clip(vid).expect("picture").duration();

                let (removed, moved) = p.ripple_delete_linked(vid);
                assert_eq!(removed.len(), 2, "both halves went: {removed:?}");
                assert!(p.clip(vid).is_none() && p.clip(aid).is_none());
                assert!(
                    moved.contains(&after_v) && moved.contains(&after_a),
                    "{moved:?}"
                );
                for later in [after_v, after_a] {
                    assert!(
                        (p.clip(later).expect("later clip").start - (20.0 - gap)).abs() < 1e-9,
                        "the gap has to close on the sound track as well as the picture one",
                    );
                }

                let (mut p, vid, aid) = pair();
                assert_eq!(p.delete_linked(vid).len(), 2);
                assert!(
                    p.clip(aid).is_none(),
                    "half a shot left behind is the surprise"
                );
            }
            {
                // Carrying the group over would tie the copy to the original, so
                // dragging the original would drag the copy across the timeline.
                let (mut p, vid, _aid) = pair();
                let clip = p.clip(vid).expect("picture").clone();
                let track = clip.track;
                let copy = p.paste_clip(clip, track, 30.0);
                assert!(p.clip(copy).expect("the copy").link.is_none());
                assert!(!p.is_linked(copy));
            }
            {
                // Motion-design camera helpers: zoom_to_rect, fit_into_rect, and clip_rect.
                let z = Transform::zoom_to_rect(0.25, 0.25, 0.75, 0.75);
                assert!((z.scale_x - 2.0).abs() < 1e-9);
                assert!((z.scale_y - 2.0).abs() < 1e-9);
                assert!(z.pos_x.abs() < 1e-9 && z.pos_y.abs() < 1e-9);

                let f = Transform::fit_into_rect(0.1, 0.2, 0.7, 0.6);
                assert!((f.scale_x - 0.6).abs() < 1e-9);
                assert!((f.scale_y - 0.4).abs() < 1e-9);
                assert!((f.pos_x - (-0.1)).abs() < 1e-9);
                assert!((f.pos_y - (-0.1)).abs() < 1e-9);

                let m = Mask::clip_rect(0.0, 0.2, 1.0, 0.8);
                assert_eq!(m.shape, MaskShape::Rect);
                assert!((m.w - 1.0).abs() < 1e-9);
                assert!((m.h - 0.6).abs() < 1e-9);
                assert!(m.feather.abs() < 1e-9);
            }
        }
    }
}
