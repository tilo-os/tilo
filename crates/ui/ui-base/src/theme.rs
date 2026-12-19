use crate::theme_document::ThemeIcons;
pub use crate::theme_document::{
    LookDesign, MotionCurve, PresetDesign, THEME_SCHEMA_VERSION, ThemeDocument, ThemeMaterial,
    ThemeMotion, ThemeShape, ThemeType, ThemeWeight, ThemeWeights,
};
pub use crate::theme_layers::{
    APPEARANCE_SECTION, AccessibilityLayer, ContentSurface, DARK_THEME_KEY, DENSITY_KEY,
    DISTRIBUTION_DEFAULTS_KEY, DISTRIBUTION_DEFAULTS_SCHEMA_VERSION, DISTRIBUTION_LAYER_ID,
    DistributionDefaults, DistributionPolicy, FinishLayer, LIGHT_THEME_KEY, MODE_KEY, PIN_DENSITY,
    PIN_EMPHASIS, PIN_MATERIAL, PIN_MOTION, PIN_PALETTE, PIN_PRESENCE, PIN_SHAPE, PIN_TYPE,
    PINNABLE, THEME_PACKAGE_KEY, TRANSLUCENCY_KEY, ThemeLayerStack, UI_FACE_KEY,
    WORKSPACE_TEMPERATURES_KEY, resolve_theme_layers, user_document,
    workspace_temperature_override,
};
#[cfg(feature = "model")]
pub use crate::theme_record::{
    Ink as ThemeInk, Presence as ThemePresence, Status as ThemeStatus,
    StatusTone as ThemeStatusTone, Surfaces as ThemeSurfaces, ThemeRecord, admit_document,
};
pub use crate::tokens::contrast::{ContrastFinding, ContrastFloor, Role as ContrastRole};
use crate::tokens::{Colors, PresenceHue, Tokens};
pub use settings_model::day_schedule::{AUTOMATIC_MODE, is_automatic as is_automatic_mode};
pub use settings_model::theme::{Look, Preset, THEMES_KEY, ThemeDensity};
use vello::peniko::Color;

fn mix_spring(
    a: crate::tokens::SpringParams,
    b: crate::tokens::SpringParams,
    t: f32,
) -> crate::tokens::SpringParams {
    crate::tokens::SpringParams {
        stiffness: a.stiffness + (b.stiffness - a.stiffness) * t,
        damping: a.damping + (b.damping - a.damping) * t,
        mass: a.mass + (b.mass - a.mass) * t,
    }
}

/// `1` leaves the stock springs.
fn apply_motion_character(motion: &mut crate::tokens::Motion, character: f32) {
    let stock = motion.springs;
    let calm = (1.0 - character).clamp(0.0, 1.0);
    let lively = (character - 1.0).clamp(0.0, 1.0);
    motion.springs.snappy = mix_spring(
        mix_spring(stock.snappy, stock.subtle, calm),
        stock.bouncy,
        lively,
    );
    motion.springs.bouncy = mix_spring(stock.bouncy, stock.snappy, calm);
}

fn border_ink(colors: &Colors, ink: crate::tokens::BorderInk) -> Option<Color> {
    match ink {
        crate::tokens::BorderInk::Hairline => None,
        crate::tokens::BorderInk::Standard => Some(colors.border_standard),
        crate::tokens::BorderInk::Strong => Some(colors.text_tertiary),
    }
}

fn clamp_to(value: f32, band: &std::ops::RangeInclusive<f32>) -> f32 {
    value.clamp(*band.start(), *band.end())
}

fn colors_of(document: &ThemeDocument, you: PresenceHue) -> Colors {
    let mut colors =
        Colors::of_palette(&document.palette, document.emphasis, document.presence, you);
    let floating = document.material.floating.usable();
    colors.set_material(floating.blur(), floating.tint());
    colors
}

/// Every token `document` produces, with values outside a role's usable band clamped.
fn tokens_of(document: &ThemeDocument, you: PresenceHue) -> Tokens {
    let mut tokens = Tokens::around(colors_of(document, you));
    tokens.radii = crate::tokens::Radii::from_window_radius(clamp_to(
        document.shape.window_radius,
        &ThemeShape::USABLE,
    ));
    // Proportional on every step; `Metrics` stay at their defaults, so a gutter
    // preference never shrinks a pointer target.
    tokens.spacing = crate::tokens::Spacing::BASE
        .scaled(clamp_to(document.density.spacing, &ThemeDensity::USABLE));
    tokens.typography.set_face(&document.type_.face);
    tokens.typography.set_reading_face(&document.type_.reading);
    tokens
        .typography
        .set_ground(crate::text_render::TextGround::of(
            tokens.colors.surfaces.content,
        ));
    tokens.typography.distinct_letters = document.type_.distinguishes_letters();
    let size = clamp_to(document.type_.base_size, &ThemeType::USABLE) / ThemeType::BASE_SIZE;
    tokens.typography.scale = tokens.typography.scale.scaled(size);
    let weights = document.type_.weights;
    tokens.typography.set_hierarchy(
        clamp_to(document.type_.contrast, &ThemeType::CONTRAST_ADMITTED),
        [
            weights.body.text_weight(),
            weights.label.text_weight(),
            weights.heading.text_weight(),
        ],
    );
    let character = clamp_to(document.motion.character, &ThemeMotion::ADMITTED);
    apply_motion_character(&mut tokens.motion, character);
    tokens.motion_character = character;
    match document.motion.curve {
        MotionCurve::Spring => {}
        MotionCurve::Eased => tokens.motion = tokens.motion.eased(),
        MotionCurve::None => tokens.motion.still = true,
    }
    tokens.motion = tokens.motion.with_duration_scale(clamp_to(
        document.motion.duration_scale,
        &ThemeMotion::DURATION_ADMITTED,
    ));
    let roles = document.material.roles().usable();
    tokens.finishes = if document.palette.high_contrast {
        roles.opaque()
    } else {
        roles
    };
    tokens.border = document.shape.border;
    tokens.depth = document.depth;
    let outline = crate::tokens::Outline {
        width: if document.shape.border.outlines() {
            document.shape.border.width
        } else {
            1.0
        },
        color: border_ink(&tokens.colors, document.shape.border.ink)
            .unwrap_or(tokens.colors.text_tertiary),
    };
    tokens.elevation = tokens.elevation.with_depth(document.depth, outline);
    tokens.border_color = border_ink(&tokens.colors, document.shape.border.ink)
        .filter(|_| document.shape.border.outlines());
    if let Some(ink) = tokens.border_color {
        tokens.elevation.floating_edge = ink;
    }
    // The pointer's answer is the document's response role.
    tokens.response =
        document
            .response
            .unwrap_or(if matches!(document.motion.curve, MotionCurve::None) {
                crate::tokens::Response::STILL
            } else {
                crate::tokens::Response::STOCK
            });
    tokens.icon_stroke_px = document
        .icons
        .map_or(crate::icons::LUCIDE_DEFAULT_STROKE_PX as f32, |icons| {
            clamp_to(icons.stroke, &ThemeIcons::STROKE_ADMITTED)
        });
    tokens.selector = if document.palette.high_contrast {
        crate::tokens::SelectorFinish::OPAQUE
    } else {
        let selector = document.material.selector;
        crate::tokens::SelectorFinish {
            rim_span: clamp_to(
                selector.rim_span,
                &crate::tokens::SelectorFinish::RIM_SPAN_ADMITTED,
            ),
            rim_alpha: clamp_to(
                selector.rim_alpha,
                &crate::tokens::SelectorFinish::RIM_ALPHA_ADMITTED,
            ),
            hover_alpha: clamp_to(
                selector.hover_alpha,
                &crate::tokens::SelectorFinish::HOVER_ALPHA_ADMITTED,
            ),
            ..selector
        }
    };
    tokens
}

/// How many pages wide a pane is before a document's text grows
/// ([`Theme::document_zoom`]): a page then fills about two fifths of it.
pub const DOCUMENT_PAGES: f64 = 2.6;
/// The most a document's text grows in a wide pane: body text from 14 px to 21 px, about
/// what the same page reads at on a laptop held at arm's length against a shell display
/// across the shell.
pub const MAX_DOCUMENT_ZOOM: f32 = 1.5;

#[derive(Debug)]
pub struct Theme {
    pub name: String,
    pub document: ThemeDocument,
    pub tokens: Tokens,
    pub border_standard: Color,
    pub border_focus: Color,
    pub text_primary: Color,
    pub text_dim: Color,
    pub text_tertiary: Color,
    pub status_success: Color,
    pub radius_standard: f64,
    pub padding_standard: f32,
    pub gap_standard: f32,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
    /// `1.0` = default.
    pub text_scale: f32,
    /// The "make everything bigger" knob — spacing, radii, and type scale together,
    /// distinct from [`Theme::text_scale`] (type only).
    pub ui_scale: f32,
    /// Width of an insertion caret in logical pixels.
    pub caret_width: f64,
    pub forced_colors: bool,
    /// The shape of the surface the window is drawn on, in the coordinates of the scene
    /// being drawn, when its host says: rounded at the radius the compositor draws the
    /// window with, square while it is drawn edge to edge.
    pub surface: Option<SurfaceShape>,
}

// Written out rather than derived: a derived `eq` is `#[inline]`, so every app whose
// generic toolkit code compares themes (a tree view's or an embedded view's layout)
// compiled its own copy of this comparison, about 7 KB each.
impl PartialEq for Theme {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            name,
            document,
            tokens,
            border_standard,
            border_focus,
            text_primary,
            text_dim,
            text_tertiary,
            status_success,
            radius_standard,
            padding_standard,
            gap_standard,
            reduce_motion,
            reduce_transparency,
            text_scale,
            ui_scale,
            caret_width,
            forced_colors,
            surface,
        } = self;
        *name == other.name
            && *document == other.document
            && *tokens == other.tokens
            && *border_standard == other.border_standard
            && *border_focus == other.border_focus
            && *text_primary == other.text_primary
            && *text_dim == other.text_dim
            && *text_tertiary == other.text_tertiary
            && *status_success == other.status_success
            && *radius_standard == other.radius_standard
            && *padding_standard == other.padding_standard
            && *gap_standard == other.gap_standard
            && *reduce_motion == other.reduce_motion
            && *reduce_transparency == other.reduce_transparency
            && *text_scale == other.text_scale
            && *ui_scale == other.ui_scale
            && *caret_width == other.caret_width
            && *forced_colors == other.forced_colors
            && *surface == other.surface
    }
}

impl Clone for Theme {
    /// Out of line: a derived clone is inlined, with the token tables it copies, so every
    /// app that cloned a theme compiled one of its own.
    #[inline(never)]
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            document: self.document.clone(),
            tokens: self.tokens.clone(),
            border_standard: self.border_standard,
            border_focus: self.border_focus,
            text_primary: self.text_primary,
            text_dim: self.text_dim,
            text_tertiary: self.text_tertiary,
            status_success: self.status_success,
            radius_standard: self.radius_standard,
            padding_standard: self.padding_standard,
            gap_standard: self.gap_standard,
            reduce_motion: self.reduce_motion,
            reduce_transparency: self.reduce_transparency,
            text_scale: self.text_scale,
            ui_scale: self.ui_scale,
            caret_width: self.caret_width,
            forced_colors: self.forced_colors,
            surface: self.surface,
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

/// Every shipped theme, so an assertion about "a theme's surfaces" covers all of them.
#[cfg(any(test, feature = "test-support"))]
pub const ALL_PRESETS_FOR_TEST: &[fn() -> Theme] = &[
    Theme::dark,
    Theme::light,
    || Theme::preset(Preset::PaperDark),
    || Theme::preset(Preset::PaperLight),
    || Theme::preset(Preset::MossDark),
    || Theme::preset(Preset::MossLight),
    || Theme::preset(Preset::DuskDark),
    || Theme::preset(Preset::DuskLight),
    || Theme::preset(Preset::MonoDark),
    || Theme::preset(Preset::MonoLight),
    Theme::high_contrast,
    || Theme::preset(Preset::HighContrastLight),
    || crate::theme_document::finish_theme("glass"),
    || crate::theme_document::finish_theme("glass-light"),
    || crate::theme_document::finish_theme("block"),
    || crate::theme_document::finish_theme("block-light"),
    || crate::theme_document::finish_theme("pixelated"),
    || crate::theme_document::finish_theme("liquid-glass"),
    || crate::theme_document::finish_theme("liquid-glass-light"),
];

/// Polled by [`crate::app::App`] once per frame and reconciled against the live theme.
#[derive(Clone, Debug)]
pub struct AppearanceIntent {
    pub base_theme: Theme,
    pub high_contrast: bool,
    pub reduce_motion: bool,
    pub text_scale: f32,
    pub ui_scale: f32,
}

thread_local! {
    /// The host's own light or dark, for an appearance the person left open
    /// ([`install_host_scheme`]).
    static HOST_SCHEME: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Have every theme this process resolves fall back to the host's own `dark` where the person
/// left the appearance open: no mode, or Automatic. A page installs its browser's answer before
/// its first frame, so it draws and it says "in use" one reading; a computer running Tilo installs
/// nothing and keeps its dark start and Automatic's day/night schedule.
pub fn install_host_scheme(dark: Option<bool>) {
    HOST_SCHEME.with(|scheme| scheme.set(dark));
}

/// The host's own light or dark, as [`install_host_scheme`] set it, or `None` where it named none.
#[must_use]
pub fn host_scheme() -> Option<bool> {
    HOST_SCHEME.with(std::cell::Cell::get)
}

/// [`install_host_scheme`] for as long as the guard lives, then the answer the process had: a
/// test shares its thread with the tests beside it, and a host inside a host scopes its own.
#[must_use]
pub fn scoped_host_scheme(dark: Option<bool>) -> HostSchemeScope {
    let previous = host_scheme();
    install_host_scheme(dark);
    HostSchemeScope { previous }
}

/// Puts back the host's scheme [`scoped_host_scheme`] found.
pub struct HostSchemeScope {
    previous: Option<bool>,
}

impl Drop for HostSchemeScope {
    fn drop(&mut self) {
        install_host_scheme(self.previous);
    }
}

/// Which polarities an appearance draws, as the person set it and the host answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawn {
    Dark,
    Light,
    /// Automatic's day/night schedule, which draws each in turn.
    Both,
}

impl Drawn {
    /// The one polarity `dark` names.
    #[must_use]
    pub fn of(dark: bool) -> Self {
        if dark { Self::Dark } else { Self::Light }
    }

    /// Whether `dark` is drawn, now or later today.
    #[must_use]
    pub fn dark(self) -> bool {
        matches!(self, Self::Dark | Self::Both)
    }

    /// Whether light is drawn, now or later today.
    #[must_use]
    pub fn light(self) -> bool {
        matches!(self, Self::Light | Self::Both)
    }
}

/// The polarities the surfaces draw from an appearance whose mode is `mode` (the settings key
/// `appearance.mode`), on a host that answers `host` to "light or dark, when the person left it
/// open".
///
/// `dark` and `light` are the person's own choice and are drawn alone. Automatic is the
/// system's: the day/night schedule, which draws each in turn — except on a page, whose Automatic
/// is the browser's light or dark, the one the host answers. An appearance naming no mode draws
/// the host's answer, and wherever the host names none, the dark a computer running Tilo starts
/// with. Every surface asks this one function, and [`Theme::configured_from`] draws the same
/// answer, so what is shown cannot part from what is drawn.
#[must_use]
pub fn drawn(mode: Option<&str>, host: Option<bool>) -> Drawn {
    match mode {
        Some("light") => Drawn::Light,
        Some("dark") => Drawn::Dark,
        Some(mode) if settings_model::day_schedule::is_automatic(mode) => {
            host.map_or(Drawn::Both, Drawn::of)
        }
        // A mode this build does not know draws the stock dark theme.
        Some(_) => Drawn::Dark,
        None => Drawn::of(host.unwrap_or(true)),
    }
}

/// `settings` with the host's light or dark in place of an appearance the person left open —
/// no mode, or Automatic — so the theme layers below draw what [`drawn`] says is drawn. A host
/// naming no scheme leaves the document as it is, so Automatic keeps its schedule and no mode is
/// written on the person's behalf.
fn with_host_scheme(
    mut settings: serde_json::Map<String, serde_json::Value>,
    host: Option<bool>,
) -> serde_json::Map<String, serde_json::Value> {
    let Some(host) = host else {
        return settings;
    };
    let appearance = settings
        .entry(APPEARANCE_SECTION)
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let Some(appearance) = appearance.as_object_mut() else {
        return settings;
    };
    let open = appearance
        .get(MODE_KEY)
        .and_then(serde_json::Value::as_str)
        .is_none_or(settings_model::day_schedule::is_automatic);
    if open {
        appearance.insert(
            MODE_KEY.into(),
            serde_json::Value::from(if host { "dark" } else { "light" }),
        );
    }
    settings
}

/// The local wall-clock moment the day/night schedule is evaluated at, read through the
/// toolkit clock.
#[must_use]
pub fn local_moment() -> settings_model::day_schedule::LocalMoment {
    let local = crate::clock::local_now();
    settings_model::day_schedule::LocalMoment {
        day_of_year: u16::try_from(local.day_of_year()).unwrap_or(1),
        minute_of_day: u16::try_from(
            i32::from(local.hour())
                .saturating_mul(60)
                .saturating_add(i32::from(local.minute())),
        )
        .unwrap_or(0),
        utc_offset_minutes: local.offset().seconds().div_euclid(60),
    }
}

impl Theme {
    fn derive_palettes(tokens: &mut Tokens) {
        tokens.terminal_palette = crate::tokens::TerminalPalette::from_colors(&tokens.colors);
        tokens.syntax = crate::tokens::SyntaxPalette::from_colors(&tokens.colors);
    }

    /// The theme `document` describes, worn by `you`.
    fn built(document: ThemeDocument, you: PresenceHue) -> Self {
        let tokens = Self::derived(&document, you);
        Self::assembled(document, tokens)
    }

    fn derived(document: &ThemeDocument, you: PresenceHue) -> Tokens {
        let mut tokens = tokens_of(document, you);
        Self::derive_palettes(&mut tokens);
        tokens
    }

    fn assembled(document: ThemeDocument, tokens: Tokens) -> Self {
        let c = &tokens.colors;
        Self {
            name: document.name.clone(),
            border_standard: c.border_standard,
            border_focus: c.border_focus,
            text_primary: c.text_primary,
            text_dim: c.text_dim,
            text_tertiary: c.text_tertiary,
            status_success: c.semantic.success,
            radius_standard: f64::from(tokens.radii.control),
            padding_standard: tokens.spacing.s3,
            gap_standard: tokens.spacing.s3,
            reduce_motion: false,
            reduce_transparency: false,
            text_scale: 1.0,
            ui_scale: 1.0,
            caret_width: 2.0,
            forced_colors: document.palette.high_contrast,
            surface: None,
            document,
            tokens,
        }
    }

    /// Why `document` is not a theme this build can show, as the person or the theme's
    /// author reads it: the schema, an out-of-band role, or a surface shader that is not
    /// a surface shader.
    #[must_use]
    pub fn refusal(document: &ThemeDocument) -> Option<String> {
        // A surface shader's own compile error first: the structural check below only
        // knows that one is wrong, not where.
        let material = &document.material;
        for (role, finish) in [
            ("window", Some(&material.window)),
            ("control", Some(&material.control)),
            ("floating", Some(&material.floating)),
            ("bar", material.bar.as_ref()),
        ] {
            if let Some(finish) = finish
                && finish.set() == crate::part_paint::builtin::shader_set()
                && let Err(reason) = finish.shader().validate()
            {
                return Some(format!("material.{role}: {reason}"));
            }
        }
        document.validate().err().map(str::to_owned)
    }

    /// The theme a document describes, or `None` for one this build does not admit
    /// ([`Self::refusal`], which names why).
    #[must_use]
    pub fn from_document(document: &ThemeDocument) -> Option<Self> {
        if Self::refusal(document).is_some() {
            return None;
        }
        Some(Self::built(document.clone(), PresenceHue::Blue))
    }

    #[must_use]
    pub fn preset(preset: Preset) -> Self {
        static DERIVED: [std::sync::OnceLock<(ThemeDocument, Tokens)>; Preset::ALL.len()] =
            [const { std::sync::OnceLock::new() }; Preset::ALL.len()];
        let Some(slot) = Preset::ALL
            .iter()
            .position(|shipped| *shipped == preset)
            .and_then(|index| DERIVED.get(index))
        else {
            return Self::built(preset.document(), PresenceHue::Blue);
        };
        let (document, tokens) = slot.get_or_init(|| {
            let document = preset.document();
            let tokens = Self::derived(&document, PresenceHue::Blue);
            (document, tokens)
        });
        Self::assembled(document.clone(), tokens.clone())
    }

    /// The default: Tilo, dark.
    pub fn dark() -> Self {
        Self::preset(Preset::Dark)
    }

    pub fn light() -> Self {
        Self::preset(Preset::Light)
    }

    /// Black ground under near-white ink, every text pairing at WCAG AAA.
    pub fn high_contrast() -> Self {
        Self::preset(Preset::HighContrast)
    }

    /// Ink tiers on the content surface — the window ground every app paints on.
    pub fn on_content(&self) -> crate::tokens::OnSurface {
        self.tokens.colors.on_content()
    }

    /// The ground of `region` (HIG §9.2): `surfaces.content`, `surfaces.sidebar` or
    /// `surfaces.inspector`. The framework paints it ([`crate::surface::region`]); a
    /// caller reads it to measure against.
    #[must_use]
    pub fn region(&self, region: crate::surface::Region) -> Color {
        let s = &self.tokens.colors.surfaces;
        match region {
            crate::surface::Region::Content => s.content,
            crate::surface::Region::Sidebar => s.sidebar,
            crate::surface::Region::Inspector => s.inspector,
        }
    }

    /// This theme as seen by a widget on `ground`: a region tier, a raised well,
    /// a document's paper. `surfaces.raised` stays off the ground
    /// ([`crate::tokens::Colors::raised_on`]), so a control's face never sinks into a
    /// lighter panel.
    #[must_use]
    pub fn on_ground(&self, ground: Color) -> Self {
        let mut theme = self.clone();
        if ground == self.tokens.colors.surfaces.content {
            return theme;
        }
        let on = self.tokens.colors.on_surface(ground);
        let c = &mut theme.tokens.colors;
        c.surfaces.raised = c.raised_on(ground);
        c.surfaces.content = ground;
        c.text_primary = on.ink;
        c.text_dim = on.ink_dim;
        c.text_tertiary = on.ink_tertiary;
        c.intent.selection = c.selected_on(ground);
        c.intent.selection_hover = c.lift_on(ground, 0.5);
        c.intent.value_fill = crate::tokens::colors::value_fill_on(
            c.intent.accent_ink,
            ground,
            c.empty_value_track_on(ground),
        );
        c.intent.value_track = crate::tokens::colors::value_track_on(
            c.surfaces.raised,
            ground,
            &[
                c.intent.value_fill,
                c.semantic.success,
                c.semantic.warning,
                c.semantic.danger,
            ],
        );
        let ground_dark = crate::color::relative_luminance(ground) < Self::POLARITY_LUMINANCE;
        if ground_dark != c.palette.dark && matches!(c.emphasis, crate::tokens::Emphasis::Inverted)
        {
            // The same construction the palette uses on its own ground: primary ink as
            // the fill, hover 12 % of the way back toward the ground, the ground as the
            // label.
            c.intent.accent = on.ink;
            c.intent.accent_hover = crate::tokens::colors::over(on.ink, ground, 0.12);
            c.intent.accent_pressed = crate::tokens::colors::over(on.ink, ground, 0.24);
            c.intent.on_accent = ground;
        }
        theme
            .tokens
            .typography
            .set_ground(crate::text_render::TextGround::of(ground));
        theme.refresh_colour_shortcuts();
        theme
    }

    const POLARITY_LUMINANCE: f64 = 0.179;

    /// [`Self::on_ground`] for one of the window's regions.
    #[must_use]
    pub fn in_region(&self, region: crate::surface::Region) -> Self {
        self.on_ground(self.region(region))
    }

    /// [`Self::on_content`] for any surface a widget actually paints on — a document's
    /// paper, a tinted placeholder box, a chart panel.
    pub fn on_surface(&self, surface: Color) -> crate::tokens::OnSurface {
        self.tokens.colors.on_surface(surface)
    }

    /// [`Self::on_surface`] against a caller-chosen contrast floor.
    pub fn on_surface_at(&self, surface: Color, min_ratio: f64) -> crate::tokens::OnSurface {
        self.tokens.colors.on_surface_at(surface, min_ratio)
    }

    /// See [`crate::tokens::Colors::window_edge`] for why it's derived from the shell
    /// ground rather than a constant.
    pub fn window_edge(&self) -> Color {
        self.tokens.colors.window_edge()
    }

    /// The focused edge painted inside a window must contrast with its content.
    pub fn window_focus_on_content(&self) -> Color {
        let colors = &self.tokens.colors;
        colors.ink_on(
            colors.surfaces.content,
            colors.window_edge_focused(),
            crate::tokens::colors::NON_TEXT_MIN_CONTRAST,
        )
    }

    /// The same theme in a workspace whose temperature is `hue` (OKLCH degrees). Only the
    /// neutral material's hue moves — never its chroma, so a palette with chroma 0 (the
    /// default dark) shows no temperature at all, and the light palette, pure grey until
    /// now, takes its chroma at this hue.
    #[must_use]
    pub fn with_neutral_hue(mut self, hue: f32) -> Self {
        if !hue.is_finite() || self.document.palette.chroma <= 0.0 {
            return self;
        }
        self.document.palette.hue = Some(hue.rem_euclid(360.0));
        self.recolour();
        self
    }

    /// The person's own colour becomes their focus ring, text caret and text-selection
    /// tint, painted at this theme's presence lightness and chroma.
    #[must_use]
    pub fn with_your_colour(mut self, hue: PresenceHue) -> Self {
        if self.tokens.colors.you != hue {
            self.tokens.colors.you = hue;
            self.recolour();
        }
        self
    }

    /// The same theme on the high-contrast palette of its polarity: shape, density, type
    /// and motion stay, the person keeps their colour, and content surfaces are asked to
    /// force their colours.
    #[must_use]
    pub fn with_high_contrast(mut self) -> Self {
        if self.document.palette.high_contrast {
            return self;
        }
        self.document = self.document.in_high_contrast();
        self.name.clone_from(&self.document.name);
        self.forced_colors = true;
        self.recolour();
        self
    }

    fn recolour(&mut self) {
        self.tokens.colors = colors_of(&self.document, self.tokens.colors.you);
        self.refresh_colour_shortcuts();
    }

    fn refresh_colour_shortcuts(&mut self) {
        Self::derive_palettes(&mut self.tokens);
        let c = &self.tokens.colors;
        self.border_standard = c.border_standard;
        self.border_focus = c.border_focus;
        self.text_primary = c.text_primary;
        self.text_dim = c.text_dim;
        self.text_tertiary = c.text_tertiary;
        self.status_success = c.semantic.success;
    }

    /// Reads the person's settings ([`crate::settings_source::load`]), whose appearance section
    /// Settings, the shell and agents change.
    pub fn configured() -> Self {
        Self::configured_from(&crate::settings_source::load())
    }

    /// [`Theme::configured`] from an explicit settings document, with the host's own light or dark
    /// ([`host_scheme`]) in place of an appearance the person left open.
    pub fn configured_from(settings: &serde_json::Map<String, serde_json::Value>) -> Self {
        Self::configured_with(settings, None)
    }

    /// [`Theme::configured_from`] with `applied` drawn in place of the theme the appearance's mode
    /// names: the document of a theme package the person applied and this device has installed,
    /// which the caller loads through [`crate::theme_bundle::load_from`] so the package's painter
    /// sets are the ones that draw. `None` on a device without the package: the mode's theme shows.
    pub fn configured_with(
        settings: &serde_json::Map<String, serde_json::Value>,
        applied: Option<ThemeDocument>,
    ) -> Self {
        let text = serde_json::Value::Object(with_host_scheme(settings.clone(), host_scheme()))
            .to_string();
        let reduce_motion_override = tilo_process::environment::environment()
            .accessibility
            .reduce_motion;
        Self::configured_with_applied(&text, applied, reduce_motion_override)
    }

    #[cfg(test)]
    fn configured_from_text(text: &str, reduce_motion_override: bool) -> Self {
        Self::configured_with_applied(text, None, reduce_motion_override)
    }

    fn configured_with_applied(
        text: &str,
        applied: Option<ThemeDocument>,
        reduce_motion_override: bool,
    ) -> Self {
        let mut stack =
            crate::theme_layers::ThemeLayerStack::from_settings_json(text, local_moment());
        if applied.is_some() {
            stack.user_theme = applied;
        }
        // Hosts apply text and UI scale on top of this theme (`App::rebuild_theme`).
        // Reduced motion is either source: the person's switch in Settings (the file), or
        // the host override — the compositor is itself a UI host, so an explicitly
        // reduced-motion session must not keep full-shell transitions running even when
        // settings.json has not been written yet.
        let file = stack.accessibility;
        let admitted = file.validate().is_ok();
        stack.accessibility = crate::theme_layers::AccessibilityLayer {
            high_contrast: admitted && file.high_contrast,
            forced_colors: admitted && file.forced_colors,
            thick_caret: admitted && file.thick_caret,
            reduce_transparency: admitted && file.reduce_transparency,
            hyperlegible: admitted && file.hyperlegible,
            distinct_letters: file.distinct_letters.filter(|_| admitted),
            text_scale: 1.0,
            ui_scale: 1.0,
            reduce_motion: reduce_motion_override || (admitted && file.reduce_motion),
            ..crate::theme_layers::AccessibilityLayer::default()
        };
        resolve_theme_layers(&stack)
    }

    /// The accessibility comforts the person chose in this process's settings document
    /// (the installed source, else the settings file), with what the launcher requested
    /// ([`tilo_process::environment::environment()`]) on top: high contrast, text size, interface scale
    /// and reduced motion.
    #[must_use]
    pub fn configured_accessibility() -> crate::theme_layers::AccessibilityLayer {
        Self::configured_comforts().or_default()
    }

    /// [`Self::configured_accessibility`], saying which comforts the document names at
    /// all: a host keeps its own value for one it does not.
    #[must_use]
    pub fn configured_comforts() -> ConfiguredComforts {
        let document = serde_json::Value::Object(crate::settings_source::load());
        Self::comforts_in(
            &document,
            tilo_process::environment::environment().accessibility,
        )
    }

    /// [`Self::configured_comforts`] of an explicit settings document and launch request.
    /// The launcher's request is a floor for contrast and motion (it can add them, never
    /// take them away) and gives the scales until the document names its own: the
    /// document is the person's current choice, the request a copy of it from when the
    /// window opened.
    #[must_use]
    pub fn comforts_in(
        document: &serde_json::Value,
        requested: tilo_process::environment::AccessibilityInputs,
    ) -> ConfiguredComforts {
        let stack = crate::theme_layers::ThemeLayerStack::from_settings_json(
            &document.to_string(),
            local_moment(),
        );
        let admitted = stack.accessibility.materialize().ok();
        let appearance = document.get("appearance");
        let named = |key: &str| {
            admitted.is_some()
                && appearance.is_some_and(|section| {
                    section.get(key).is_some()
                        || section
                            .get(crate::theme_layers::ACCESSIBILITY_LAYER_KEY)
                            .is_some_and(|layer| layer.get(key).is_some())
                })
        };
        let file = admitted.unwrap_or_default();
        let flag = |key: &str, chosen: bool, floor: bool| {
            if named(key) {
                Some(chosen || floor)
            } else {
                floor.then_some(true)
            }
        };
        let scale = |key: &str, chosen: f32, launched: Option<f32>| {
            if named(key) {
                Some(chosen)
            } else {
                launched.filter(|value| value.is_finite())
            }
        };
        ConfiguredComforts {
            high_contrast: flag("high_contrast", file.high_contrast, requested.high_contrast),
            reduce_motion: flag("reduce_motion", file.reduce_motion, requested.reduce_motion),
            text_scale: scale("text_scale", file.text_scale, requested.text_scale),
            ui_scale: scale("ui_scale", file.ui_scale, requested.ui_scale),
            layer: file,
        }
    }

    /// The user's theme in a settings document, if it names one this build admits.
    pub fn from_settings_json(text: &str) -> Option<Self> {
        Self::from_settings_json_at(text, local_moment())
    }

    /// [`Self::from_settings_json`] at an explicit local moment: automatic mode is the
    /// light theme by day and the dark theme by night, on the schedule night light shares
    /// (`settings_model::day_schedule`).
    pub fn from_settings_json_at(
        text: &str,
        moment: settings_model::day_schedule::LocalMoment,
    ) -> Option<Self> {
        let settings: serde_json::Value = serde_json::from_str(text).ok()?;
        let document = crate::theme_layers::user_document(&settings, moment)?;
        Self::from_document(&document)
    }

    /// The day/night schedule an automatic appearance in `document` follows, or `None`
    /// when the mode is fixed.
    pub fn automatic_schedule_from(
        document: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<settings_model::day_schedule::Scheduled> {
        let mode = document
            .get("appearance")?
            .get(settings_model::day_schedule::MODE_KEY)?
            .as_str()?;
        settings_model::day_schedule::is_automatic(mode)
            .then(|| settings_model::day_schedule::Scheduled::from_settings(document))
    }

    /// Every theme Tilo ships, by the name [`Theme::named`] resolves.
    pub const ALL: [&'static str; 12] = [
        Preset::Dark.name(),
        Preset::Light.name(),
        Preset::PaperDark.name(),
        Preset::PaperLight.name(),
        Preset::MossDark.name(),
        Preset::MossLight.name(),
        Preset::DuskDark.name(),
        Preset::DuskLight.name(),
        Preset::MonoDark.name(),
        Preset::MonoLight.name(),
        Preset::HighContrast.name(),
        Preset::HighContrastLight.name(),
    ];

    /// A shipped theme by id or name, loosely ([`Preset::find`]), so the same lookup
    /// serves a picker, the persisted preference and the `--shots` theme override.
    pub fn named(name: &str) -> Option<Self> {
        Preset::find(name).map(Self::preset)
    }

    /// The motion widgets may play: the motion tokens with reduced motion applied. Every
    /// motion decision reads this, never `reduce_motion` alongside raw durations, so the
    /// rule lives in one place.
    #[must_use]
    pub fn motion(&self) -> crate::tokens::EffectiveMotion {
        crate::tokens::EffectiveMotion::new(self.tokens.motion, self.reduce_motion)
    }

    #[must_use]
    pub fn with_reduce_motion(mut self, on: bool) -> Self {
        self.reduce_motion = on;
        self
    }

    /// The finish `role` is painted in: the theme's, made opaque under reduced
    /// transparency (a flat finish stays flat, a theme's own set keeps drawing opaque),
    /// and the toolkit's own under forced colours, whose guarantees are not a theme's set
    /// to keep.
    #[must_use]
    pub fn finish(&self, role: crate::tokens::SurfaceRole) -> &crate::tokens::Finish {
        let finish = self.tokens.finishes.of(role);
        if self.forced_colors {
            finish.forced()
        } else if self.reduce_transparency {
            finish.opaque()
        } else {
            finish
        }
    }

    /// The finish the shell's chrome — its bar and its dock — is made of, as the person
    /// chose it ([`crate::tokens::ChromeMaterial`]): the bar's own body (the stock
    /// themes' glass), the theme's glass (its bar material, else its floating material,
    /// so a theme without a bar material still gives the glass style something to be), or
    /// that glass with nothing showing through and every light off it.
    #[must_use]
    pub fn chrome_material(
        &self,
        material: crate::tokens::ChromeMaterial,
    ) -> crate::tokens::Finish {
        use crate::tokens::{ChromeMaterial, SurfaceRole};
        let finishes = &self.tokens.finishes;
        let glass = finishes.bar.as_ref().unwrap_or(&finishes.floating).clone();
        let glass = if self.forced_colors {
            glass.forced().clone()
        } else if self.reduce_transparency {
            glass.opaque().clone()
        } else {
            glass
        };
        match material {
            ChromeMaterial::Bar => self.finish(SurfaceRole::Bar).clone(),
            ChromeMaterial::Glass => glass,
            ChromeMaterial::Calm => glass.with_translucency(0.0),
        }
    }

    /// The painter set drawing `role`'s parts: its finish's.
    #[must_use]
    pub fn painter(&self, role: crate::tokens::SurfaceRole) -> &crate::part_paint::PainterSet {
        self.finish(role).set()
    }

    /// This theme with `set` drawing `role`'s parts, with none of its parameters stated.
    pub fn with_painter_set(
        mut self,
        role: crate::tokens::SurfaceRole,
        set: crate::part_paint::PainterSet,
    ) -> Result<Self, &'static str> {
        let finish = crate::tokens::Finish::new(set, std::iter::empty::<(String, f32)>())?;
        let finishes = &mut self.tokens.finishes;
        match role {
            crate::tokens::SurfaceRole::Window => finishes.window = finish,
            crate::tokens::SurfaceRole::Control => finishes.control = finish,
            crate::tokens::SurfaceRole::Floating => finishes.floating = finish,
            crate::tokens::SurfaceRole::Bar => finishes.bar = Some(finish),
        }
        Ok(self)
    }

    #[must_use]
    pub fn with_reduce_transparency(mut self, on: bool) -> Self {
        self.reduce_transparency = on;
        self
    }

    /// `1.0` = unchanged.
    #[must_use]
    pub fn with_text_scale(mut self, factor: f32) -> Self {
        let factor = factor.clamp(
            settings_model::appearance::TEXT_SCALE_MIN,
            settings_model::appearance::TEXT_SCALE_MAX,
        );
        self.regrow_icons(self.text_scale, factor);
        self.text_scale = factor;
        self.multiply_type_sizes(factor);
        self
    }

    fn regrow_icons(&mut self, from: f32, to: f32) {
        use crate::tokens::Metrics;
        let factor = Metrics::icon_growth(to) / Metrics::icon_growth(from);
        if (factor - 1.0).abs() > f32::EPSILON {
            self.tokens.metrics = self.tokens.metrics.with_icons_scaled(factor);
        }
    }

    fn multiply_type_sizes(&mut self, factor: f32) {
        self.tokens.typography.scale = self.tokens.typography.scale.scaled(factor);
    }

    /// This theme with the accessibility text scale taken back out: type at its 1× sizes
    /// (glyphs too), everything else unchanged. For content whose size is the document's
    /// own (a slide's text, laid out at the slide's size and then scaled as a whole),
    /// which must not grow a second time with the reader's text setting.
    #[must_use]
    pub fn at_unit_text_scale(&self) -> Self {
        let mut theme = self.clone();
        if (theme.text_scale - 1.0).abs() > f32::EPSILON {
            theme.multiply_type_sizes(1.0 / theme.text_scale);
            theme.regrow_icons(theme.text_scale, 1.0);
            theme.text_scale = 1.0;
        }
        theme
    }

    /// How much larger a document draws its text in a pane `width` wide, whose page
    /// (reading column and its gutters) is `page` wide at this theme's size: `1.0` until
    /// the pane is [`DOCUMENT_PAGES`] pages wide, then growing with the pane up to
    /// [`MAX_DOCUMENT_ZOOM`], in steps of a sixteenth so resizing a window re-sets the
    /// text about once per pixel of type size rather than every frame. A laptop or phone
    /// window is never wide enough to grow it.
    #[must_use]
    pub fn document_zoom(width: f64, page: f64) -> f32 {
        if !(width.is_finite() && page.is_finite() && page > 0.0) {
            return 1.0;
        }
        let zoom = (width / (page * DOCUMENT_PAGES)).clamp(1.0, f64::from(MAX_DOCUMENT_ZOOM));
        crate::num::f32_of_f64((zoom * 16.0).floor() / 16.0)
    }

    /// This theme with its type grown by `zoom` on top of the reader's own text scale
    /// ([`Theme::document_zoom`]); `1.0` is this theme.
    #[must_use]
    pub fn with_document_zoom(&self, zoom: f32) -> Self {
        if (zoom - 1.0).abs() <= f32::EPSILON {
            return self.clone();
        }
        let scale = self.text_scale * zoom;
        self.at_unit_text_scale().with_text_scale(scale)
    }

    /// `1.0` = unchanged.
    #[must_use]
    pub fn with_ui_scale(mut self, factor: f32) -> Self {
        let factor = factor.clamp(0.5, 3.0);
        self.ui_scale = factor;
        self.multiply_dimensions(factor);
        self.multiply_type_sizes(factor);
        self.radius_standard = f64::from(self.tokens.radii.control);
        self.padding_standard = self.tokens.spacing.s3;
        self.gap_standard = self.tokens.spacing.s3;
        self
    }

    /// The same theme at `density` (`crate::tokens::Density`): compact scales the spacing
    /// rhythm by 0.75 and shortens rows to 28 / 44 / 52; control heights and text stay.
    #[must_use]
    pub fn with_density(mut self, density: crate::tokens::Density) -> Self {
        let from = self.tokens.density;
        if from == density {
            return self;
        }
        // Undo the old factor, then apply the new one: dividing first keeps a round trip
        // exact.
        let (undo, apply) = (from.rhythm_factor(), density.rhythm_factor());
        let r = &mut self.tokens.spacing.rhythm;
        for gap in [
            &mut r.tight,
            &mut r.related,
            &mut r.sibling,
            &mut r.section,
            &mut r.group,
        ] {
            *gap = *gap / undo * apply;
        }
        let (was, now) = (from.rows(), density.rows());
        let m = &mut self.tokens.metrics;
        m.row_single = m.row_single / was.single * now.single;
        m.row_double = m.row_double / was.double * now.double;
        m.row_avatar = m.row_avatar / was.avatar * now.avatar;
        self.tokens.density = density;
        self
    }

    fn multiply_dimensions(&mut self, factor: f32) {
        self.tokens.spacing = self.tokens.spacing.scaled(factor);
        self.tokens.metrics = self.tokens.metrics.scaled(factor);

        let r = &mut self.tokens.radii;
        r.tile *= factor;
        r.panel *= factor;
        r.control *= factor;
        r.item *= factor;
        r.detail *= factor;
    }

    /// Replace factors already baked into an effective component snapshot. Its metadata
    /// must describe the supplied values; public builders remain cumulative.
    #[must_use]
    pub fn with_component_scales(mut self, text_scale: f32, ui_scale: f32) -> Self {
        let text_scale = if text_scale.is_finite() {
            text_scale.clamp(0.5, 4.0)
        } else {
            1.0
        };
        let ui_scale = if ui_scale.is_finite() {
            ui_scale.clamp(0.5, 3.0)
        } else {
            1.0
        };
        let ui_ratio = ui_scale / self.ui_scale;
        self.multiply_type_sizes(text_scale / self.text_scale * ui_ratio);
        self.multiply_dimensions(ui_ratio);
        self.regrow_icons(self.text_scale, text_scale);
        self.radius_standard *= f64::from(ui_ratio);
        self.padding_standard *= ui_ratio;
        self.gap_standard *= ui_ratio;
        self.text_scale = text_scale;
        self.ui_scale = ui_scale;
        self
    }

    /// This theme as reached by `pointer`: under a coarse pointer, a finger's, every control's
    /// height ([`crate::tokens::Metrics::min_pointer_target`], the bar control's and the bar's)
    /// is at least the target a finger reaches surely, grown by the UI scale. A control sized
    /// from these draws its face, takes its presses and reports its square as one rect, and the
    /// layout gives it that room, so two controls' press areas never overlap. A fine pointer
    /// keeps the theme's own metrics.
    #[must_use]
    pub fn for_pointer(mut self, pointer: crate::interaction::InteractionEnvironment) -> Self {
        if pointer.supports_hover() {
            return self;
        }
        let target = pointer.minimum_target() * self.ui_scale;
        let metrics = &mut self.tokens.metrics;
        for height in [
            &mut metrics.min_pointer_target,
            &mut metrics.bar_control_height,
            &mut metrics.bar_height,
        ] {
            *height = height.max(target);
        }
        self
    }

    /// [`crate::tokens::Metrics::text_growth`] of this theme's [`Theme::text_scale`]: how
    /// much a text-sized extent grows, never below 1.
    #[must_use]
    pub fn text_growth(&self) -> f32 {
        crate::tokens::Metrics::text_growth(self.text_scale)
    }

    /// The one factor the responsive shells multiply an authored, text-sized breakpoint
    /// or pane width by: `ui_scale × text_growth()`.
    #[must_use]
    pub fn responsive_scale(&self) -> f64 {
        f64::from(self.ui_scale) * f64::from(self.text_growth())
    }

    /// UI scale first so it grows the whole system, then text scale layers additional
    /// type growth on top.
    #[must_use]
    pub fn with_a11y(
        self,
        settings: &crate::a11y::A11ySettings,
        text_scale: f32,
        ui_scale: f32,
    ) -> Self {
        let base = if settings.high_contrast {
            self.with_high_contrast()
        } else {
            self
        };
        base.with_ui_scale(ui_scale)
            .with_text_scale(text_scale)
            .with_reduce_motion(settings.reduce_motion)
    }
}

/// The comforts a settings document names ([`Theme::configured_comforts`]): `None` where
/// it names none, which leaves the host's own value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfiguredComforts {
    pub high_contrast: Option<bool>,
    pub reduce_motion: Option<bool>,
    pub text_scale: Option<f32>,
    pub ui_scale: Option<f32>,
    pub layer: crate::theme_layers::AccessibilityLayer,
}

impl ConfiguredComforts {
    /// The layer with every comfort the document leaves unnamed at its default.
    #[must_use]
    pub fn or_default(self) -> crate::theme_layers::AccessibilityLayer {
        crate::theme_layers::AccessibilityLayer {
            high_contrast: self.high_contrast.unwrap_or(false),
            reduce_motion: self.reduce_motion.unwrap_or(false),
            text_scale: self.text_scale.unwrap_or(1.0),
            ui_scale: self.ui_scale.unwrap_or(1.0),
            ..self.layer
        }
    }
}

/// What the host showing a window knows about where, and for whom, it is shown: the
/// temperature of the workspace the window is in and the colour of the person sitting at
/// it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowAppearance {
    /// The workspace's temperature (OKLCH degrees), `None` while it has none: a grey
    /// wallpaper, or no shell.
    pub workspace_hue: Option<f32>,
    pub your_colour: Option<PresenceHue>,
    /// How round the host draws the window's corners, in logical pixels: the theme's
    /// window radius (`radii.tile`) while the window stands framed among others, 0 while
    /// it is drawn edge to edge (a maximized window filling its display).
    pub corner_radius: Option<f32>,
}

/// The surface a window's content is drawn on, as the scene being drawn sees it: its
/// bounds and the radius of each of its corners, 0 where a corner is square.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceShape {
    pub bounds: vello::kurbo::Rect,
    pub radii: vello::kurbo::RoundedRectRadii,
}

impl SurfaceShape {
    #[must_use]
    pub fn rounded(bounds: vello::kurbo::Rect, radius: f64) -> Self {
        Self {
            bounds,
            radii: vello::kurbo::RoundedRectRadii::from_single_radius(radius.max(0.0)),
        }
    }

    #[must_use]
    pub fn is_rounded(&self) -> bool {
        let r = self.radii;
        [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
            .into_iter()
            .any(|radius| radius > 0.0)
    }

    /// The shape where `transform` takes it: its bounds' box, and radii scaled by the
    /// transform's scale.
    #[must_use]
    pub fn transformed(&self, transform: vello::kurbo::Affine) -> Self {
        let scale = transform.determinant().abs().sqrt();
        let r = self.radii;
        Self {
            bounds: transform.transform_rect_bbox(self.bounds),
            radii: vello::kurbo::RoundedRectRadii::new(
                r.top_left * scale,
                r.top_right * scale,
                r.bottom_right * scale,
                r.bottom_left * scale,
            ),
        }
    }

    /// The shape as a widget that draws with `transform` sees it, in its own coordinates:
    /// the inverse of [`Self::transformed`].
    #[must_use]
    pub fn seen_through(&self, transform: vello::kurbo::Affine) -> Self {
        if transform.determinant().abs() <= f64::EPSILON {
            return *self;
        }
        self.transformed(transform.inverse())
    }
}

impl Theme {
    /// This theme as the window `appearance` describes sees it: the workspace's
    /// temperature on the neutrals (nothing on a palette with chroma 0, nothing while
    /// there is no temperature) and the person's colour as focus ring, caret and
    /// selection.
    #[must_use]
    pub fn in_window(self, appearance: &WindowAppearance) -> Self {
        let theme = match appearance.workspace_hue {
            Some(hue) => self.with_neutral_hue(hue),
            None => self,
        };
        match appearance.your_colour {
            Some(hue) => theme.with_your_colour(hue),
            None => theme,
        }
    }
}

/// The neutral temperature a workspace takes from its wallpaper (RGBA8 pixels): the
/// image's dominant hue, or `None` for a wallpaper with none (a grey photograph, a
/// missing file), which leaves the material neutral. Only the hue is taken — the material
/// never gains chroma from a wallpaper.
#[must_use]
pub fn workspace_hue(wallpaper_rgba: &[u8]) -> Option<f32> {
    crate::color::dominant_hue(wallpaper_rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::a11y::contrast_ratio;
    use crate::color::Oklch;
    use crate::color_compat::ColorCompat;
    use crate::tokens::Emphasis;

    /// The appearance section's `themes`, holding `document` as the person's theme `id`.
    fn own_themes(id: &str, document: &ThemeDocument) -> serde_json::Value {
        let mut themes = tilo_resource::Collection::<ThemeRecord>::default();
        themes.push(
            tilo_resource::Id::from_raw(id),
            ThemeRecord::from_document(document),
        );
        tilo_resource::Model::to_json(&themes)
    }

    fn quiet_ocean(spacing: f32) -> ThemeDocument {
        let mut doc = Preset::MossDark.document();
        doc.id = "quiet-ocean".into();
        doc.name = "Quiet ocean".into();
        doc.palette.hue = Some(220.0);
        doc.density.spacing = spacing;
        doc.type_.face = "Inter".into();
        doc
    }

    tilo_test_env::scenario! {
        /// The shipped themes: what they resolve to and how they read.
        /// Each phase was a test of its own and builds its own fixture.
        fn the_shipped_themes_are_legible_on_every_ground;

        phase a_preset_is_the_theme_its_document_builds;
        {
            for preset in Preset::ALL {
                let fresh = Theme::built(preset.document(), PresenceHue::Blue);
                assert_eq!(Theme::preset(preset), fresh, "{}", preset.id());
                assert_eq!(Theme::preset(preset), fresh, "{} again", preset.id());
            }
        }

        phase every_control_fill_reads_on_its_ground_and_is_never_the_text_colour;
        // Every control fill in every shipped theme, on every ground a control stands on,
        // clears the non-text contrast floor there and is never the text colour; and a
        // control's face (an unchecked box, a button, a track) is a surface that body text
        // reads on, never ink.
        {
            use crate::a11y::contrast_ratio;
            use crate::color::Oklch;
            use crate::tokens::colors::{NON_TEXT_MIN_CONTRAST, composite};
            let lab = |c: Color| {
                let o = Oklch::from_color(c);
                let h = f64::from(o.h).to_radians();
                (
                    f64::from(o.l),
                    f64::from(o.c) * h.cos(),
                    f64::from(o.c) * h.sin(),
                )
            };
            let distance = |a: Color, b: Color| {
                let ((l1, a1, b1), (l2, a2, b2)) = (lab(a), lab(b));
                ((l1 - l2).powi(2) + (a1 - a2).powi(2) + (b1 - b2).powi(2)).sqrt()
            };
            for preset in Preset::ALL {
                let base = Theme::preset(preset);
                let s = &base.tokens.colors.surfaces;
                for (ground_name, ground) in [
                    ("content", s.content),
                    ("sidebar", s.sidebar),
                    ("inspector", s.inspector),
                    ("raised", s.raised),
                    ("overlay", composite(s.overlay, s.content)),
                ] {
                    let theme = base.on_ground(ground);
                    let c = &theme.tokens.colors;
                    let ink = c.text_primary;
                    for (token, fill) in [
                        ("value_fill", c.intent.value_fill),
                        ("on_state", c.intent.on_state),
                    ] {
                        let ratio = contrast_ratio(fill, ground);
                        assert!(
                            ratio >= NON_TEXT_MIN_CONTRAST - 0.01,
                            "{}: {token} reaches only {ratio:.2}:1 on the {ground_name} ground",
                            base.name
                        );
                        assert!(
                            distance(fill, ink) >= 0.08,
                            "{}: {token} {fill:?} is the text colour {ink:?} on the {ground_name} ground",
                            base.name
                        );
                    }
                    let track = contrast_ratio(c.intent.value_fill, c.empty_value_track_on(ground));
                    assert!(
                        track >= NON_TEXT_MIN_CONTRAST - 0.01,
                        "{}: value_fill reaches only {track:.2}:1 on the empty track on the {ground_name} ground",
                        base.name
                    );
                    assert!(
                        distance(c.intent.value_fill, c.border_focus) >= 0.08,
                        "{}: value_fill is the focus ring's colour on the {ground_name} ground",
                        base.name
                    );
                    let face = contrast_ratio(c.surfaces.raised, ink);
                    assert!(
                        face >= 4.5 - 0.01,
                        "{}: a control face on the {ground_name} ground carries text at only {face:.2}:1, so it reads as ink",
                        base.name
                    );
                }
            }
        }

        phase a_primary_control_on_a_flipped_ground_stays_legible;
        {
            use crate::a11y::contrast_ratio;
            for theme in [Theme::light(), Theme::dark()] {
                let letterbox = theme.tokens.colors.media.letterbox;
                let on = theme.on_ground(letterbox);
                let i = &on.tokens.colors.intent;
                assert!(
                    contrast_ratio(i.on_accent, i.accent) >= 4.5,
                    "the label on the primary fill must read over media",
                );
                assert!(
                    contrast_ratio(i.accent, letterbox) >= 3.0,
                    "the primary fill must stand off the media ground",
                );
                assert_ne!(i.accent, i.accent_hover);
            }
            let dark = Theme::dark();
            let sidebar = dark.tokens.colors.surfaces.sidebar;
            assert_eq!(
                dark.on_ground(sidebar).tokens.colors.intent.accent,
                dark.tokens.colors.intent.accent
            );
        }

        phase a_drops_wash_slot_and_line_read_as_a_state;
        // A drop target's answer is a state indicator: its wash, its slot and its line reach the
        // non-text floor on every ground a target can hold.
        {
            use crate::a11y::contrast_ratio;
            use crate::tokens::NON_TEXT_MIN_CONTRAST;
            use crate::tokens::colors::composite;
            for preset in Preset::ALL {
                let theme = Theme::preset(preset);
                let c = &theme.tokens.colors;
                let grounds = [
                    ("content", c.surfaces.content),
                    ("raised", c.surfaces.raised),
                    (
                        "overlay",
                        composite(c.surfaces.overlay, c.surfaces.content),
                    ),
                ];
                for (ground_name, ground) in grounds {
                    for (token, fill) in [
                        ("drop_wash", c.intent.drop_wash),
                        ("drop_slot", c.intent.drop_slot),
                        ("drop_line", c.intent.drop_line),
                    ] {
                        let ratio = contrast_ratio(fill, ground);
                        assert!(
                            ratio >= NON_TEXT_MIN_CONTRAST - 0.01,
                            "{}: {token} reaches only {ratio:.2}:1 on the {ground_name} ground",
                            theme.name
                        );
                    }
                }
            }
        }

        phase chrome_material_resolves_to_the_themes_own_finishes;
        // The person's choice of chrome material is resolved by the theme alone: glass is
        // the theme's own bar (else floating) material, calm is that same material with
        // nothing showing through and every light off, and a theme without a bar body paints
        // its flat bar's body and takes the floating material for its glass. A view picks
        // between them and never states a finish.
        {
            use crate::tokens::ChromeMaterial;
            let glass = crate::theme_document::finish_theme("glass");
            let glossy = glass.chrome_material(ChromeMaterial::Glass);
            assert_eq!(glossy, *glass.tokens.finishes.bar.as_ref().unwrap());
            assert!(glossy.translucent() && glossy.blur() > 0.0);
            let calm = glass.chrome_material(ChromeMaterial::Calm);
            assert_eq!(calm.painter(), glossy.painter());
            assert_eq!(
                (calm.blur(), calm.tint()),
                (0.0, 1.0),
                "calm shows nothing through it"
            );
            assert_eq!(calm.param("specular"), Some(0.0), "calm lights nothing");
            assert_eq!(
                glass.chrome_material(ChromeMaterial::Bar),
                glass.finish(crate::tokens::SurfaceRole::Bar).clone(),
                "the bar keeps the theme's own bar body"
            );

            let dark = Theme::dark();
            let stock_glass = dark.chrome_material(ChromeMaterial::Glass);
            assert_eq!(
                dark.tokens.finishes.bar.as_ref(),
                Some(&stock_glass),
                "the stock themes declare their own glass bar"
            );
            assert!(
                stock_glass.translucent() && stock_glass.blur() > 0.0,
                "the stock glass is glass: {stock_glass:?}"
            );
            assert!(stock_glass.hairline(), "and keeps its hairline");
            let stock_calm = dark.chrome_material(ChromeMaterial::Calm);
            assert_eq!(stock_calm.painter(), stock_glass.painter());
            assert_eq!((stock_calm.blur(), stock_calm.tint()), (0.0, 1.0));
            assert_eq!(
                dark.chrome_material(ChromeMaterial::Bar),
                dark.finish(crate::tokens::SurfaceRole::Bar).clone()
            );
            assert_ne!(
                dark.chrome_material(ChromeMaterial::Glass),
                stock_calm,
                "glass and calm read differently over the same wallpaper"
            );
            let mut without = Theme::preset(Preset::Dark);
            without.tokens.finishes.bar = None;
            assert_eq!(
                without.chrome_material(ChromeMaterial::Glass),
                without.tokens.finishes.floating,
                "without a bar material, glass is the floating material"
            );

            let mut reduced = crate::theme_document::finish_theme("glass");
            reduced.reduce_transparency = true;
            assert!(
                !reduced.chrome_material(ChromeMaterial::Glass).translucent(),
                "reduced transparency makes glass solid"
            );
        }

        phase the_shipped_themes_resolve_by_name_and_keep_every_floor;
        {
            // phase: every_name_round_trips
            {
                for name in Theme::ALL {
                    let theme = Theme::named(name).unwrap_or_else(|| panic!("{name} resolves"));
                    assert_eq!(theme.name, name);
                }
                assert_eq!(Theme::named("high-contrast").unwrap().name, "High contrast");
                assert_eq!(Theme::named("dusk-dark").unwrap().name, "Dusk dark");
                assert!(Theme::named("Dracula").is_none(), "no third-party palettes");
                assert_eq!(ALL_PRESETS_FOR_TEST.len(), Theme::ALL.len() + 7, "every preset and every finish");
            }
            // phase: every_shipped_theme_keeps_every_floor
            {
                use crate::tokens::contrast::audit;
                for t in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
                    let findings = audit(&t.tokens.colors);
                    assert!(
                        findings.is_empty(),
                        "{} misses: {}",
                        t.name,
                        findings
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                }
            }
            // phase: the_shortcuts_mirror_the_tokens
            {
                for t in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
                    let c = &t.tokens.colors;
                    assert_eq!(t.text_primary, c.text_primary, "{}", t.name);
                    assert_eq!(t.border_focus, c.intent.accent_ink, "{}", t.name);
                    assert!((t.radius_standard - f64::from(t.tokens.radii.control)).abs() < 1e-9);
                }
                assert!(Theme::high_contrast().colors_are_forced());
                assert!(Theme::preset(Preset::HighContrastLight).colors_are_forced());
                assert!(!Theme::dark().colors_are_forced());
            }
        }

        phase the_window_edge_and_content_surface_register_against_their_ground;
        {
            // phase: window_edge_registers_against_the_shell_on_every_theme
            {
                use crate::a11y::relative_luminance;
                for t in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
                    let contrast = crate::a11y::contrast_ratio(
                        t.window_focus_on_content(),
                        t.tokens.colors.surfaces.content,
                    );
                    assert!(
                        contrast >= crate::tokens::colors::NON_TEXT_MIN_CONTRAST - 0.01,
                        "{}: the active window edge has {contrast:.2}:1 contrast",
                        t.name
                    );
                    let ground = t.tokens.colors.surfaces.base;
                    let seen = crate::tokens::colors::composite(t.window_edge(), ground);
                    let moved = (relative_luminance(seen) - relative_luminance(ground)).abs();
                    assert!(moved >= 0.02, "{}: the window edge is not an edge", t.name);
                }
            }
            // phase: window_edge_flips_a_border_its_ground_would_swallow
            {
                let mut t = Theme::dark();
                t.tokens.colors.surfaces.base = Color::WHITE;
                t.tokens.colors.surfaces.content_edge = Color::from_rgba8(255, 255, 255, 51);
                let edge = t.window_edge();
                assert_eq!([edge.r(), edge.g(), edge.b(), edge.a()], [0, 0, 0, 51]);
            }
            // phase: the_content_surface_hosts_the_theme_s_own_ink
            {
                for t in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
                    let on = t.on_content();
                    assert_eq!(on.ink, t.text_primary, "{}", t.name);
                    assert_eq!(on.ink_dim, t.text_dim, "{}", t.name);
                    assert_eq!(on.ink_tertiary, t.text_tertiary, "{}", t.name);
                    let r = contrast_ratio(on.tint, t.tokens.colors.surfaces.content);
                    assert!(r < 1.6, "{}: the tint reads as a panel ({r:.2}:1)", t.name);
                }
            }
            // phase: a_region_theme_measures_ink_and_selection_against_its_ground
            {
                use crate::surface::Region;
                for t in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
                    for region in [Region::Content, Region::Sidebar, Region::Inspector] {
                        let ground = t.region(region);
                        let r = t.in_region(region);
                        let c = &r.tokens.colors;
                        assert_eq!(c.surfaces.content, ground, "{} {region:?}", t.name);
                        assert_eq!(r.text_primary, c.text_primary, "{} {region:?}", t.name);
                        for (tier, ink) in [("primary", r.text_primary), ("secondary", r.text_dim)] {
                            let ratio = contrast_ratio(ink, ground);
                            assert!(
                                ratio >= 4.5,
                                "{} {region:?}: {tier} ink {ratio:.2}:1",
                                t.name
                            );
                        }
                        let step = contrast_ratio(c.intent.selection, ground);
                        assert!(step >= 1.15, "{} {region:?}: lift {step:.3}:1", t.name);
                        assert_eq!(c.intent.accent, t.tokens.colors.intent.accent);
                    }
                    assert_eq!(
                        t.in_region(Region::Content).tokens.colors.intent.selection,
                        t.tokens.colors.intent.selection,
                        "{}: the content region is the theme itself",
                        t.name
                    );
                }
            }
        }

        phase a_raised_face_stands_off_every_ground;
        {
            use crate::color::Oklch;
            let l = |c: Color| Oklch::from_color(c).l;
            for t in ALL_PRESETS_FOR_TEST.iter().map(|f| f()) {
                let colors = &t.tokens.colors;
                let step = l(colors.surfaces.raised) - l(colors.surfaces.content);
                if step.abs() <= f32::EPSILON {
                    continue;
                }
                let panel = crate::chrome::panel_ground(&t);
                for ground in [
                    colors.surfaces.content,
                    colors.surfaces.sidebar,
                    colors.surfaces.inspector,
                    panel,
                ] {
                    let raised = t.on_ground(ground).tokens.colors.surfaces.raised;
                    let off = (l(raised) - l(ground)).abs();
                    assert!(
                        off + 1e-4 >= step.abs() / 2.0,
                        "{}: a face on {ground:?} stands {off:.3} off it (step {step:.3})",
                        t.name
                    );
                }
            }
        }
    }

    tilo_test_env::scenario! {
        /// The builders that derive one theme from another.
        /// Each phase was a test of its own and builds its own fixture.
        fn scale_colour_and_accessibility_build_on_a_theme;

        phase a_document_grows_its_text_only_in_a_pane_much_wider_than_its_page;
        {
            let page = 560.0;
            // Laptop, phone and a 1440p display at 1.5x keep the stock size.
            for width in [0.0, 360.0, 1000.0, 1427.0] {
                assert!((Theme::document_zoom(width, page) - 1.0).abs() < f32::EPSILON);
            }
            let grown = Theme::document_zoom(1700.0, page);
            assert!(grown > 1.0 && grown < MAX_DOCUMENT_ZOOM, "{grown}");
            // Whole sixteenths: a window resized by a pixel re-sets no text.
            assert!((grown * 16.0 - (grown * 16.0).round()).abs() < 1e-6);
            assert!((Theme::document_zoom(2280.0, page) - MAX_DOCUMENT_ZOOM).abs() < f32::EPSILON);
            assert!((Theme::document_zoom(f64::NAN, page) - 1.0).abs() < f32::EPSILON);

            // The zoom multiplies the reader's text scale, never replaces it.
            let large = Theme::dark().with_text_scale(1.25);
            let zoomed = large.with_document_zoom(1.5);
            assert!((zoomed.text_scale - 1.875).abs() < 1e-5);
            let body = |t: &Theme| t.text(crate::TextRole::Body).size;
            assert!((body(&zoomed) / body(&large) - 1.5).abs() < 1e-3);
            assert_eq!(large.with_document_zoom(1.0), large);
        }

        phase temperature_and_your_colour_are_theme_builders;
        {
            // phase: a_tinted_palette_takes_the_workspace_hue
            {
                let warm = Theme::light().with_neutral_hue(60.0);
                let h = Oklch::from_color(warm.tokens.colors.surfaces.sidebar).h;
                assert!((h - 60.0).abs() <= 25.0, "sidebar hue {h:.0}");
                assert_eq!(
                    warm.region(crate::surface::Region::Content),
                    warm.tokens.colors.surfaces.content
                );
                assert_eq!(warm.text_dim, warm.tokens.colors.text_dim);
                assert_eq!(warm.name, "Tilo light");
                assert_eq!(warm.document.palette.hue, Some(60.0));
                let same = Theme::light().with_neutral_hue(f32::NAN);
                assert_eq!(
                    same.tokens.colors.surfaces.content,
                    Theme::light().tokens.colors.surfaces.content,
                    "a NaN hue is ignored"
                );
            }
            // phase: a_temperature_moves_the_hue_never_the_lightness_or_chroma
            // The stock material is hue 260 at chroma 0.006; a workspace's hue
            // replaces the hue only (design language, "Workspace temperature").
            {
                let dark = Theme::dark().with_neutral_hue(60.0);
                let stock = Theme::dark();
                for (warm, cool) in [
                    (
                        dark.tokens.colors.surfaces.base,
                        stock.tokens.colors.surfaces.base,
                    ),
                    (
                        dark.tokens.colors.surfaces.content,
                        stock.tokens.colors.surfaces.content,
                    ),
                ] {
                    let (w, c) = (Oklch::from_color(warm), Oklch::from_color(cool));
                    assert!((w.l - c.l).abs() <= 0.005, "lightness {} vs {}", w.l, c.l);
                    assert!(w.c <= c.c + 0.003, "no chroma added: {} over {}", w.c, c.c);
                }
            }
            // phase: your_colour_is_the_focus_ring_and_survives_every_track
            {
                let mine = Theme::dark().with_your_colour(PresenceHue::Magenta);
                let you = mine.tokens.colors.intent.you;
                assert_eq!(mine.border_focus, mine.tokens.colors.intent.accent_ink);
                let ring = (Oklch::from_color(mine.border_focus).h - Oklch::from_color(you).h)
                    .rem_euclid(360.0);
                assert!(ring.min(360.0 - ring) < 15.0, "the ring is your hue");
                assert_ne!(you, Theme::dark().tokens.colors.intent.you);
                let warm = mine.clone().with_neutral_hue(40.0);
                assert_eq!(warm.tokens.colors.you, PresenceHue::Magenta);
                let hc = mine.with_a11y(
                    &crate::a11y::A11ySettings {
                        high_contrast: true,
                        ..Default::default()
                    },
                    1.0,
                    1.0,
                );
                assert_eq!(hc.tokens.colors.you, PresenceHue::Magenta);
                let hue = |c: Color| Oklch::from_color(c).h;
                let d = (hue(hc.border_focus) - hue(you)).rem_euclid(360.0);
                assert!(d.min(360.0 - d) < 5.0, "high contrast keeps your hue");
            }
            // phase: a_wallpaper_gives_its_hue_and_a_grey_one_none
            {
                let orange: Vec<u8> = [0xE0, 0x80, 0x30, 0xFF].repeat(64);
                let hue = workspace_hue(&orange).expect("an orange wallpaper has a hue");
                let want = Oklch::from_color(Color::from_rgb8(0xE0, 0x80, 0x30)).h;
                assert!((hue - want).abs() < 6.0, "{hue} vs {want}");
                let grey: Vec<u8> = [0x80, 0x80, 0x80, 0xFF].repeat(64);
                assert_eq!(workspace_hue(&grey), None);
                assert_eq!(workspace_hue(&[]), None);
            }
            // phase: light_without_a_workspace_is_the_stock_temperature_in_every_region
            // Cool, not grey-blue: chroma never past 0.010 (8-bit quantisation
            // adds a few thousandths).
            {
                let light = Theme::light();
                for region in [
                    crate::surface::Region::Content,
                    crate::surface::Region::Sidebar,
                    crate::surface::Region::Inspector,
                ] {
                    let ground = Oklch::from_color(light.region(region));
                    assert!(ground.c <= 0.014, "{region:?} chroma {}", ground.c);
                }
                let base = Oklch::from_color(light.tokens.colors.surfaces.base);
                assert!(base.c <= 0.014, "base chroma {}", base.c);
            }
        }

        phase text_and_ui_scale_multiply_compose_and_clamp;
        {
            {
                let base = Theme::dark();
                let scaled = Theme::dark().with_text_scale(1.5);
                assert_eq!(scaled.text_scale, 1.5);
                for role in crate::tokens::TextRole::ALL {
                    assert!((scaled.text(role).size - base.text(role).size * 1.5).abs() < 1e-4);
                }
            }

            {
                assert!(Theme::dark().with_text_scale(0.0).text_scale >= 0.5);
                assert!(Theme::dark().with_text_scale(100.0).text_scale <= 4.0);
            }

            {
                let base = Theme::dark();
                let bs = base.tokens.spacing.s3;
                let r = base.tokens.radii.clone();
                let bt = base.text(crate::tokens::TextRole::Body).size;

                let scaled = Theme::dark().with_ui_scale(1.5);
                assert_eq!(scaled.ui_scale, 1.5);
                assert!((scaled.tokens.spacing.s3 - bs * 1.5).abs() < 1e-4);
                let s = &scaled.tokens.radii;
                for (name, got, want) in [
                    ("tile", s.tile, r.tile),
                    ("panel", s.panel, r.panel),
                    ("control", s.control, r.control),
                    ("item", s.item, r.item),
                    ("detail", s.detail, r.detail),
                ] {
                    assert!((got - want * 1.5).abs() < 1e-4, "{name} grows");
                }
                assert_eq!(s.full, r.full, "radii.full is a sentinel, not scaled");
                assert!((scaled.text(crate::tokens::TextRole::Body).size - bt * 1.5).abs() < 1e-4);
                assert!((scaled.padding_standard - bs * 1.5).abs() < 1e-4);
                assert!((scaled.radius_standard - f64::from(r.control) * 1.5).abs() < 1e-4);
            }

            {
                assert!(Theme::dark().with_ui_scale(0.0).ui_scale >= 0.5);
                assert!(Theme::dark().with_ui_scale(100.0).ui_scale <= 3.0);
            }

            {
                let base = Theme::dark();
                let base_type = base.text(crate::tokens::TextRole::Body).size;
                let base_gap = base.tokens.spacing.s3;
                let composed = Theme::dark().with_ui_scale(1.25).with_text_scale(1.2);
                assert!(
                    (composed.text(crate::tokens::TextRole::Body).size - base_type * 1.25 * 1.2).abs()
                        < 1e-3
                );
                assert!((composed.tokens.spacing.s3 - base_gap * 1.25).abs() < 1e-3);
            }

            {
                assert_eq!(Theme::dark().responsive_scale(), 1.0);
                assert_eq!(Theme::dark().with_text_scale(2.0).responsive_scale(), 2.0);
                assert_eq!(Theme::dark().with_text_scale(0.75).responsive_scale(), 1.0);
                assert_eq!(Theme::dark().with_ui_scale(1.5).responsive_scale(), 1.5);
                assert!((Theme::dark().with_ui_scale(0.5).responsive_scale() - 0.5).abs() < 1e-9);
            }
        }

        phase a11y_preferences_fold_into_the_theme;
        {
            {
                assert!(!Theme::dark().reduce_motion, "default is motion on");
                assert!(Theme::dark().with_reduce_motion(true).reduce_motion);
            }

            {
                assert!(Theme::configured_from_text("", true).reduce_motion);
                assert!(!Theme::configured_from_text("", false).reduce_motion);
            }

            // Case `the_settings_switch_reaches_a_host_without_the_override`. The shell reads
            // its chrome theme through `configured_from_text` on every settings change, so
            // the person's switch must be enough.
            {
                let on = r#"{"appearance":{"reduce_motion":true}}"#;
                let off = r#"{"appearance":{"reduce_motion":false}}"#;
                assert!(Theme::configured_from_text(on, false).reduce_motion);
                assert!(!Theme::configured_from_text(off, false).reduce_motion);
                assert!(Theme::configured_from_text(off, true).reduce_motion);
                let layer =
                    r#"{"appearance":{"accessibility":{"schema_version":1,"reduce_motion":true}}}"#;
                assert!(Theme::configured_from_text(layer, false).reduce_motion);
                let rejected =
                    r#"{"appearance":{"accessibility":{"schema_version":99,"reduce_motion":true}}}"#;
                assert!(!Theme::configured_from_text(rejected, false).reduce_motion);
            }

            {
                use crate::a11y::A11ySettings;
                let settings = A11ySettings {
                    high_contrast: true,
                    reduce_motion: true,
                    screen_reader: false,
                };
                let theme = Theme::dark().with_a11y(&settings, 2.0, 1.0);
                assert_eq!(theme.name, "High contrast");
                assert!(
                    contrast_ratio(theme.text_primary, theme.tokens.colors.surfaces.content) >= 7.0
                );
                assert!(theme.reduce_motion);
                assert_eq!(theme.text_scale, 2.0);
                let light = Theme::light().with_a11y(&settings, 1.0, 1.0);
                assert_eq!(light.name, "High contrast light");
                assert!(light.colors_are_forced());
                assert!(contrast_ratio(light.text_dim, light.tokens.colors.surfaces.content) >= 7.0);
            }

            {
                let off = crate::a11y::A11ySettings::default();
                let theme = Theme::light().with_a11y(&off, 1.0, 1.0);
                assert_eq!(theme.name, "Tilo light");
                assert!(!theme.reduce_motion);
            }
        }
    }

    tilo_test_env::scenario! {
        /// A theme built from a document.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_document_builds_the_roles_it_names_or_is_refused;

        phase a_documents_response_role_is_how_controls_answer_the_pointer;
        {
            use crate::chrome::{SelectionState, selection_tier_on};
            use crate::tokens::{Response, ResponseStep};
            let mut document = Preset::Dark.document();
            assert_eq!(
                Theme::from_document(&document).unwrap().tokens.response,
                Response::STOCK
            );
            let response = Response {
                hover: ResponseStep {
                    lift: 1.0,
                    tint: 0.2,
                    scale: 1.05,
                    glow: 0.0,
                },
                press: ResponseStep {
                    lift: 2.0,
                    tint: 0.0,
                    scale: 0.9,
                    glow: 0.4,
                },
            };
            document.response = Some(response);
            let theme = Theme::from_document(&document).expect("an admitted response");
            assert_eq!(theme.tokens.response, response);
            let ground = theme.tokens.colors.surfaces.content;
            let pressed = SelectionState {
                pressed: true,
                ..SelectionState::default()
            };
            let hovered = SelectionState {
                hover: true,
                ..SelectionState::default()
            };
            assert!((selection_tier_on(&theme, pressed, ground).scale - 0.9).abs() < 1e-6);
            assert!((selection_tier_on(&theme, hovered, ground).scale - 1.05).abs() < 1e-6);
            let stock = Theme::dark();
            assert_ne!(
                selection_tier_on(&theme, hovered, ground).fill,
                selection_tier_on(&stock, hovered, ground).fill,
                "the hover's lift and tint are the theme's"
            );
            document.response = Some(Response {
                press: ResponseStep {
                    scale: 0.2,
                    ..response.press
                },
                ..response
            });
            assert!(Theme::from_document(&document).is_none());
            assert!(Theme::refusal(&document).unwrap().contains("scale"));
            // Block holds still: lifts only.
            let block = crate::theme_document::finish_theme("block");
            assert_eq!(block.tokens.response, Response::STILL);
        }

        phase a_broken_surface_shader_is_refused_with_its_reason;
        // A theme whose surface shader does not compile is refused with the compiler's
        // reason and where it is, so the person importing it can fix it; it never applies.
        {
            let mut document = Preset::Dark.document();
            let finish = crate::tokens::Finish::named(
                "shader",
                std::collections::BTreeMap::<String, f32>::new(),
            )
            .expect("the shader set")
            .with_shader(crate::tokens::SurfaceShader {
                wgsl: "fn fs_surface( -> vec4<f32> { return fill; }".to_owned(),
                time: 0.0,
            });
            document.material.window = finish;
            assert!(Theme::from_document(&document).is_none());
            let reason = Theme::refusal(&document).expect("a reason");
            assert!(reason.starts_with("material.window: "), "{reason}");
            assert_ne!(
                reason, "material.window: surface shader is not a shader a theme may draw",
                "the reason is the compiler's, not a generic refusal"
            );
        }

        phase a_document_sets_every_role_it_names;
        {
            {
                let doc = quiet_ocean(1.25);
                let json = serde_json::json!({
                    "appearance": {
                        "mode": "dark",
                        "dark_theme": "custom:quiet-ocean",
                        "themes": own_themes("quiet-ocean", &doc),
                    }
                });
                let theme = Theme::from_settings_json(&json.to_string()).unwrap();
                assert_eq!(theme.name, "Quiet ocean");
                assert_eq!(theme.document.palette.hue, Some(220.0));
                assert!(theme.document.palette.dark);
                assert!((theme.tokens.spacing.s3 - 15.0).abs() < 1e-4);
                assert_eq!(theme.tokens.typography.sans_family, "Inter");
                assert_eq!(theme.tokens.radii, crate::tokens::Radii::default());
                assert!(crate::tokens::contrast::audit(&theme.tokens.colors).is_empty());
            }

            {
                let theme = Theme::from_document(&quiet_ocean(1.25)).unwrap();
                let s = theme.tokens.spacing;
                for (value, steps) in [(s.s1, 1.0), (s.s4, 4.0), (s.s16, 16.0)] {
                    assert!((value - 4.0 * 1.25 * steps).abs() < 1e-3);
                }
                assert_eq!(theme.tokens.metrics, crate::tokens::Metrics::BASE);
                let dense = Theme::from_document(&quiet_ocean(0.5)).unwrap();
                assert!((dense.tokens.spacing.s3 - 12.0 * 0.75).abs() < 1e-4);
                assert!(Theme::from_document(&quiet_ocean(0.1)).is_none());
            }

            {
                let mut doc = quiet_ocean(1.0);
                doc.shape.window_radius = 28.0;
                doc.type_.base_size = 16.0;
                doc.motion.character = 0.0;
                let selector = crate::tokens::SelectorFinish {
                    strip: crate::tokens::StripMaterial::Opaque,
                    rim_span: 0.3,
                    rim_alpha: 0.1,
                    hover_alpha: 0.8,
                };
                doc.material = ThemeMaterial {
                    floating: crate::tokens::Finish::frosted(40.0, 0.9, 1.0),
                    selector,
                    ..ThemeMaterial::stock()
                };
                doc.emphasis = Emphasis::Tinted { hue: 150.0 };
                let theme = Theme::from_document(&doc).unwrap();
                let stock = Theme::dark();
                assert!((theme.tokens.radii.tile - 28.0).abs() < 1e-4);
                assert!((theme.tokens.radii.control - 16.0).abs() < 1e-4);
                assert!(
                    (theme.tokens.typography.size(crate::tokens::TextRole::Body) - 16.0).abs() < 1e-4
                );
                assert_eq!(
                    theme.tokens.motion.springs.snappy.stiffness,
                    stock.tokens.motion.springs.subtle.stiffness
                );
                assert!((theme.tokens.colors.surfaces.material_blur_px - 40.0).abs() < 1e-4);
                assert_eq!(theme.tokens.colors.surfaces.material.a(), 230);
                assert_eq!(theme.tokens.selector, selector);
                let fill = Oklch::from_color(theme.tokens.colors.intent.accent);
                assert!((fill.h - 150.0).abs() < 6.0 && fill.c > 0.08);
            }

            {
                use crate::text_render::TextWeight;
                use crate::tokens::{Depth, Finish, TextRole};
                let block = crate::theme_document::finish_theme("block");
                assert_eq!(block.tokens.radii.control, 0.0);
                assert_eq!(block.tokens.radii.tile, 0.0);
                assert_eq!(block.tokens.finishes.window, Finish::flat());
                assert_eq!(block.tokens.finishes.floating, Finish::flat());
                assert_eq!(block.tokens.colors.surfaces.material_blur_px, 0.0);
                assert_eq!(block.tokens.elevation.window.color.components[3], 0.0);
                assert_eq!(block.tokens.elevation.floating.color.components[3], 0.0);
                assert!(block.tokens.elevation.window.outline.is_none());
                assert!(block.motion().still() && !block.motion().moves());
                assert_eq!(
                    block.text(TextRole::Heading).weight,
                    TextWeight::Bold,
                    "Block's headings are bold"
                );
                assert_eq!(block.text(TextRole::Label).weight, TextWeight::Semibold);
                assert_eq!(
                    block.tokens.elevation.floating_edge, block.tokens.colors.text_tertiary,
                    "a floating panel's edge is the strong border"
                );

                let glass = crate::theme_document::finish_theme("glass");
                assert_eq!(glass.tokens.finishes.window.painter(), "glass");
                assert!(glass.tokens.colors.surfaces.material_blur_px > 0.0);
                assert!(
                    glass.tokens.elevation.floating.color.components[3]
                        > Theme::dark().tokens.elevation.floating.color.components[3]
                );

                let mut doc = Preset::Dark.document();
                doc.depth = Depth::Outline;
                doc.type_.contrast = 1.5;
                let outlined = Theme::from_document(&doc).unwrap();
                assert_eq!(outlined.tokens.elevation.window.color.components[3], 0.0);
                assert!(outlined.tokens.elevation.window.outline.is_some());
                assert!(
                    outlined.tokens.typography.size(TextRole::Display)
                        > Theme::dark().tokens.typography.size(TextRole::Display)
                );
                assert_eq!(
                    outlined.tokens.typography.size(TextRole::Body),
                    Theme::dark().tokens.typography.size(TextRole::Body)
                );

                // Default stays exactly the design language.
                let stock = Theme::dark();
                assert_eq!(stock.tokens.elevation, crate::tokens::Elevation::dark());
                assert_eq!(stock.tokens.finishes, crate::tokens::RoleFinishes::stock());
                assert!(!stock.motion().still());
            }

            {
                let mut old = quiet_ocean(1.0);
                old.schema_version = 4;
                assert!(Theme::from_document(&old).is_none());
                let json = serde_json::json!({
                    "appearance": { "dark_theme": "custom:wanted", "themes": own_themes("quiet-ocean", &quiet_ocean(1.0)) }
                });
                assert!(Theme::from_settings_json(&json.to_string()).is_none());
                let legacy =
                    r#"{"appearance":{"theme":"custom:x","custom_theme":{"schema_version":4}}}"#;
                assert!(Theme::from_settings_json(legacy).is_none());
            }
        }
    }

    tilo_test_env::scenario! {
        /// Which polarity an appearance draws: the mode, the host's answer and the schedule.
        /// Each phase was a test of its own and builds its own fixture.
        fn the_appearance_drawn_is_the_persons_choice_or_the_hosts_answer;

        phase what_is_drawn_and_what_is_said_to_be_drawn_are_one_reading;
        // An appearance and the polarities it draws, against the theme every surface is drawn with:
        // what a surface says is in use is `drawn`'s answer, so the two must not part for any
        // appearance, on a page answering either way and on a computer that answers nothing.
        {
            let appearances = [
                serde_json::json!({}),
                serde_json::json!({"appearance": {"accent": "violet"}}),
                serde_json::json!({"appearance": {"mode": "dark"}}),
                serde_json::json!({"appearance": {"mode": "light"}}),
                serde_json::json!({"appearance": {"mode": "automatic"}}),
                serde_json::json!({"appearance": {"mode": "automatic", "dark_theme": "moss-dark"}}),
                serde_json::json!({"appearance": {"light_theme": "paper-light"}}),
            ];
            for settings in appearances {
                let settings = settings.as_object().cloned().unwrap_or_default();
                let mode = settings
                    .get(APPEARANCE_SECTION)
                    .and_then(|appearance| appearance.get(MODE_KEY))
                    .and_then(serde_json::Value::as_str);
                for host in [None, Some(true), Some(false)] {
                    let drawn = drawn(mode, host);
                    let theme = {
                        let _scheme = scoped_host_scheme(host);
                        Theme::configured_from(&settings)
                    };
                    let now = Drawn::of(theme.document.is_dark());
                    assert!(
                        drawn.dark() || !now.dark(),
                        "{settings:?} on a host answering {host:?}: says dark is drawn, draws light"
                    );
                    assert!(
                        drawn.light() || !now.light(),
                        "{settings:?} on a host answering {host:?}: says light is drawn, draws dark"
                    );
                }
            }
        }

        phase the_hosts_answer_stands_in_only_where_the_person_left_it_open;
        // A page answers its browser's light or dark, so an appearance the person left open — no
        // mode, or Automatic — is that; a computer running Tilo answers nothing, keeps its dark
        // start and follows Automatic's schedule.
        {
            assert_eq!(drawn(None, None), Drawn::Dark, "a computer starts dark");
            assert_eq!(drawn(None, Some(false)), Drawn::Light, "a light page");
            assert_eq!(drawn(None, Some(true)), Drawn::Dark, "a dark page");
            assert_eq!(
                drawn(Some("automatic"), None),
                Drawn::Both,
                "the schedule draws each in turn"
            );
            assert_eq!(
                drawn(Some("automatic"), Some(false)),
                Drawn::Light,
                "a page's Automatic is the browser's"
            );
            assert_eq!(
                drawn(Some("light"), Some(true)),
                Drawn::Light,
                "the person's own choice stands over a dark page"
            );
            assert_eq!(drawn(Some("dark"), Some(false)), Drawn::Dark);
        }

        phase the_automatic_mode_is_light_by_day_and_dark_by_night;
        {
            use settings_model::day_schedule::LocalMoment;
            let json = r#"{"appearance":{"mode":"automatic","dark_theme":"dusk-dark","schedule":"custom","sunrise":"07:00","sunset":"19:00"}}"#;
            let at = |minute_of_day| LocalMoment {
                day_of_year: 100,
                minute_of_day,
                utc_offset_minutes: 0,
            };
            assert_eq!(
                Theme::from_settings_json_at(json, at(12 * 60))
                    .unwrap()
                    .name,
                Theme::light().name
            );
            assert_eq!(
                Theme::from_settings_json_at(json, at(22 * 60))
                    .unwrap()
                    .name,
                "Dusk dark"
            );
        }
    }
}

#[cfg(test)]
mod configured_theme {
    use super::*;

    #[test]
    fn startup_theme_follows_the_settings_file_or_its_absence() {
        {
            let settings = crate::settings_source::parse(
                r#"{"version":1,"appearance":{"dark_theme":"high-contrast"}}"#,
            );

            assert_eq!(
                Theme::configured_from(&settings).name,
                Theme::high_contrast().name,
                "a settings file asking for high contrast must produce it",
            );

            let settings = crate::settings_source::parse(
                r#"{"appearance":{"mode":"light","high_contrast":true}}"#,
            );
            assert_eq!(
                Theme::configured_from(&settings).name,
                "High contrast light",
                "appearance.high_contrast must reach the shell's chrome",
            );
            let settings = crate::settings_source::parse(
                r#"{"appearance":{"mode":"light","high_contrast":false}}"#,
            );
            assert_eq!(Theme::configured_from(&settings).name, Theme::light().name);
        }

        // Case `the_reduce_motion_switch_reaches_the_shells_chrome_live`: the shell
        // re-reads its theme through this API on every settings change, so flipping the
        // switch must flip the chrome's motion.
        if !tilo_process::environment::environment()
            .accessibility
            .reduce_motion
        {
            let settings =
                crate::settings_source::parse(r#"{"appearance":{"reduce_motion":true}}"#);
            assert!(Theme::configured_from(&settings).reduce_motion);
            let settings =
                crate::settings_source::parse(r#"{"appearance":{"reduce_motion":false}}"#);
            assert!(!Theme::configured_from(&settings).reduce_motion);
        }

        // Case `the_configured_theme_does_not_read_the_identity`: the person's colour
        // reaches a window through its host (`Theme::in_window`), never through the
        // theme.
        {
            let settings = crate::settings_source::parse(r#"{"identity":{"colour":"teal"}}"#);
            assert_eq!(
                Theme::configured_from(&settings).tokens.colors.you,
                Theme::dark().tokens.colors.you
            );
        }

        // Case `an_absent_settings_file_still_yields_a_usable_theme`: No preference is
        // not an error, and must not stop a shell starting.
        {
            assert_eq!(
                Theme::configured_from(&serde_json::Map::new()).name,
                Theme::dark().name
            );
        }
    }
}

impl Theme {
    /// This theme in a window floating over the shell as a card
    /// (a window toolbar that floats): its ground is the card's, so the app under
    /// the card's header draws on the same surface as the header and every other card in
    /// the column, not on a window's darker ground.
    #[must_use]
    pub fn as_card(mut self) -> Self {
        self.tokens.colors.surfaces.content = crate::chrome::panel_ground(&self);
        self
    }
}
