//! Unified multi-platform UI component rendering contract.
//!
//! Every described UI component in Tilo has ONE shared `#[derive(Component)]` props definition
//! (`W::Props`) in its owning `crates/ui/*` crate, and co-located platform renderers wired
//! automatically by `tilo-component-scan` into [`crate::component::Entry`]:
//!
//! - **Native (Vello / GPU):** `impl Described for W` (`Entry::build` / `Entry::update`)
//! - **Web (Semantic HTML / SVG):** `impl WebRender for W` (`Entry::render_web`)
//! - **Android (Jetpack Compose / View IR):** `impl AndroidRender for W` (`Entry::render_android`)
//!
//! Future platform targets (such as iOS / SwiftUI) follow the exact same pattern: a typed trait
//! bounded on [`crate::component::Described`] so every platform consumes the identical parsed
//! `W::Props` and cannot drift on prop names, types, defaults, or enum variants.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::component::Described;
use crate::icons::{Icon, glyph_svg};
use crate::page_css::escape;
use crate::theme::Theme;

/// A rendering target supported by Tilo's unified UI component library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RenderTarget {
    /// Native Vello GPU/CPU widget tree (`impl Described for W`).
    Native,
    /// Semantic HTML + SVG DOM (`impl WebRender for W`).
    Web,
    /// Android native view / Jetpack Compose descriptor tree (`impl AndroidRender for W`).
    Android,
    /// iOS native view / SwiftUI descriptor tree (reserved for future platform backend).
    Ios,
}

impl RenderTarget {
    /// Stable lowercase identifier for diagnostics, telemetry, and coverage reports.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Web => "web",
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

// ── Web backend contract ────────────────────────────────────────────────────

/// Host services a component's [`WebRender`] implementation calls to render its child parts,
/// attach interactive data attributes, read bound values, and inspect viewport/theme state.
///
/// Implemented by the unified web window host (`tilo_app_window::web_window`), which drives
/// the exact same `tilo_ui_base::component::Registry` as the native `AppWindow`.
pub trait WebHost {
    /// Signed-in person, when the host has a workspace identity.
    fn viewer_id(&self) -> Option<&str> {
        None
    }

    /// Stable node key (`data-k`).
    fn key(&self) -> &str;

    /// The record and field this control edits, when it has a resource binding.
    fn bound_field(&self) -> Option<(&str, &str)> {
        None
    }

    /// The owning view level's active resource id (from `ToUi::Open`), used so
    /// unbound and view-state controls do not carry focus or drafts across resource switches.
    fn target_record(&self) -> Option<&str> {
        None
    }

    /// The declared state/field label when a control binds view state rather than a resource field.
    fn binding_name(&self) -> Option<&str> {
        None
    }

    /// Render all children of the named part (`"body"`, `"sidebar"`, `"actions"`, ...),
    /// or the default part (`""`) into `out`.
    fn render_part(&mut self, part: &str, out: &mut String);

    /// Visit component items in Source::components order so their own view parts can render.
    fn visit_items(&self, part: &str, visit: &mut dyn FnMut(&mut WebRenderCtx<'_>));

    /// Whether the named part exists and has at least one child node.
    fn has_part(&self, part: &str) -> bool;

    /// True only when the children form a plain label with no controls of their own.
    fn has_only_label_content(&self) -> bool {
        false
    }

    /// Number of child nodes in the named part.
    fn part_len(&self, part: &str) -> usize;

    /// Render all direct non-part children (fallback when a component renders arbitrary children).
    fn render_default_children(&mut self, out: &mut String);

    /// Render lazy/virtual rows for a list, table, or board component.
    fn render_rows(&mut self, part: &str, out: &mut String);

    /// Active virtual row window `(start, rendered_count, total_len)` for a virtualized list, when
    /// the host tracks paged rows.
    fn rows_window(&self) -> Option<(u32, u32, u32)> {
        None
    }

    /// Whether this node carries a layout `fill` modifier (should stretch along its parent's axis).
    fn fills(&self) -> bool {
        false
    }

    /// Whether this node has an event handler for `event_name` (or presents a resource for `"activate"`).
    fn has_event(&self, event_name: &str) -> bool;

    /// Write the interactive trigger attributes for `event_name` (e.g.
    /// ` data-a="fire" data-ev="press" data-k="..."` or ` data-open="..."`).
    fn write_event_attrs(&self, event_name: &str, out: &mut String);

    /// Whether this node has a live model binding.
    fn has_binding(&self) -> bool;

    /// Current bound text value, if bound to a text/enum/time/actor field.
    fn binding_text(&self) -> Option<String>;

    /// Current bound boolean value, if bound to a boolean field.
    fn binding_bool(&self) -> Option<bool>;

    /// Current bound numeric value, if bound to a numeric field.
    fn binding_float(&self) -> Option<f64>;

    /// Resource ID presented by this node (`presents`), if any.
    fn presented_resource(&self) -> Option<&str>;

    /// Whether a popup or menu keyed by `key` is currently open.
    fn is_menu_open(&self, key: &str) -> bool;

    /// Current viewport `(width, height)` in CSS pixels.
    fn viewport(&self) -> (u32, u32);

    /// Active theme (tokens, colors, dark/light mode).
    fn theme(&self) -> &Theme;

    /// Look up a raw text prop on the current node (for legacy/extra metadata not in Props).
    fn raw_prop_text(&self, name: &str) -> Option<String> {
        let _ = name;
        None
    }

    /// Look up an event's invoked resource/action pair if present (for tooltips/a11y).
    fn event_action_name(&self, event_name: &str) -> Option<&str> {
        let _ = event_name;
        None
    }

    /// Current node's component/kind name (e.g. `"ui.Button"`).
    fn node_kind(&self) -> &str {
        ""
    }
}

/// Context passed to every component's [`WebRender::render_web`] implementation.
pub struct WebRenderCtx<'a> {
    host: &'a mut dyn WebHost,
}

impl<'a> WebRenderCtx<'a> {
    /// Wrap a [`WebHost`] for a single component render call.
    pub fn new(host: &'a mut dyn WebHost) -> Self {
        Self { host }
    }

    /// Stable node key (`data-k`).
    #[must_use]
    pub fn key(&self) -> &str {
        self.host.key()
    }

    /// Signed-in person, when the host has a workspace identity.
    #[must_use]
    pub fn viewer_id(&self) -> Option<&str> {
        self.host.viewer_id()
    }

    /// Write ` data-k="<escaped key>"` into `out`.
    pub fn write_key_attr(&self, out: &mut String) {
        let k = self.host.key();
        if !k.is_empty() {
            let _ = write!(out, " data-k=\"{}\"", escape(k));
        }
        if let Some((record, field)) = self.host.bound_field() {
            let _ = write!(
                out,
                r#" data-record="{}" data-field="{}""#,
                escape(record),
                escape(field)
            );
        } else {
            if let Some(record) = self.host.target_record()
                && !record.is_empty()
            {
                let _ = write!(out, r#" data-record="{}""#, escape(record));
            }
            if let Some(name) = self.host.binding_name()
                && !name.is_empty()
            {
                let _ = write!(out, r#" data-field="{}""#, escape(name));
            }
        }
        if self.host.fills() {
            out.push_str(r#" data-fill="1""#);
        }
    }

    /// Render the named part (`"body"`, `"sidebar"`, `"actions"`, ...).
    pub fn render_part(&mut self, part: &str, out: &mut String) {
        self.host.render_part(part, out);
    }

    /// Render nested parts of typed component items alongside their decoded properties.
    pub fn visit_items(&self, part: &str, mut visit: impl FnMut(&mut WebRenderCtx<'_>)) {
        self.host.visit_items(part, &mut visit);
    }

    /// Whether the named part has any children.
    #[must_use]
    pub fn has_part(&self, part: &str) -> bool {
        self.host.has_part(part)
    }

    /// Whether a button role can safely present the children as its label.
    #[must_use]
    pub fn has_only_label_content(&self) -> bool {
        self.host.has_only_label_content()
    }

    /// Number of children in the named part.
    #[must_use]
    pub fn part_len(&self, part: &str) -> usize {
        self.host.part_len(part)
    }

    /// Render direct non-part children.
    pub fn render_default_children(&mut self, out: &mut String) {
        self.host.render_default_children(out);
    }

    /// Render virtual/lazy rows for a `VirtualList` / `DataTable` / `Board`.
    pub fn render_rows(&mut self, part: &str, out: &mut String) {
        self.host.render_rows(part, out);
    }

    /// Active virtual row window `(start, rendered_count, total_len)` for a virtualized list.
    #[must_use]
    pub fn rows_window(&self) -> Option<(u32, u32, u32)> {
        self.host.rows_window()
    }

    /// Whether `event_name` is wired on this node.
    #[must_use]
    pub fn has_event(&self, event_name: &str) -> bool {
        self.host.has_event(event_name)
    }

    /// Emit interactive attributes (`data-a`, `data-ev`, `data-k` / `data-open`) for `event_name`.
    pub fn write_event_attrs(&self, event_name: &str, out: &mut String) {
        self.host.write_event_attrs(event_name, out);
    }

    /// Whether this node has a live model binding.
    #[must_use]
    pub fn has_binding(&self) -> bool {
        self.host.has_binding()
    }

    /// Current bound text value, if any.
    #[must_use]
    pub fn binding_text(&self) -> Option<String> {
        self.host.binding_text()
    }

    /// Current bound bool value, if any.
    #[must_use]
    pub fn binding_bool(&self) -> Option<bool> {
        self.host.binding_bool()
    }

    /// Current bound float value, if any.
    #[must_use]
    pub fn binding_float(&self) -> Option<f64> {
        self.host.binding_float()
    }

    /// Presented resource ID, if any.
    #[must_use]
    pub fn presented_resource(&self) -> Option<&str> {
        self.host.presented_resource()
    }

    /// Whether a popup/menu keyed by `key` is currently open.
    #[must_use]
    pub fn is_menu_open(&self, key: &str) -> bool {
        self.host.is_menu_open(key)
    }

    /// Current viewport `(width, height)` in CSS pixels.
    #[must_use]
    pub fn viewport(&self) -> (u32, u32) {
        self.host.viewport()
    }

    /// Active theme.
    #[must_use]
    pub fn theme(&self) -> &Theme {
        self.host.theme()
    }

    /// Render an [`Icon`] as an inline SVG glyph from `tilo-ui-base`'s single icon source.
    #[must_use]
    pub fn icon_svg(&self, icon: Icon) -> String {
        glyph_svg(icon)
    }

    /// Render an [`Icon`] by kebab name if found.
    #[must_use]
    pub fn icon_name_svg(&self, name: &str) -> Option<String> {
        Icon::from_name(name).map(glyph_svg)
    }

    /// Chart palette CSS color for series index `i` (cycles cleanly across the theme's palette).
    #[must_use]
    pub fn chart_color(&self, index: usize) -> &'static str {
        const PALETTE: [&str; crate::tokens::colors::PRESENCE_LEN] = [
            "var(--tilo-series-0)",
            "var(--tilo-series-1)",
            "var(--tilo-series-2)",
            "var(--tilo-series-3)",
            "var(--tilo-series-4)",
            "var(--tilo-series-5)",
            "var(--tilo-series-6)",
            "var(--tilo-series-7)",
            "var(--tilo-series-8)",
            "var(--tilo-series-9)",
            "var(--tilo-series-10)",
            "var(--tilo-series-11)",
        ];
        PALETTE[index % PALETTE.len()]
    }

    /// Raw text prop fallback when a component inspects an untyped attribute.
    #[must_use]
    pub fn raw_prop_text(&self, name: &str) -> Option<String> {
        self.host.raw_prop_text(name)
    }

    /// HTML-escape text cleanly.
    #[must_use]
    pub fn esc(text: &str) -> String {
        escape(text)
    }
}

/// The Web (semantic HTML + SVG) implementation of a described Tilo UI component.
///
/// Implemented in the component's owning `crates/ui/*` crate right beside `impl Described for W`
/// and auto-discovered by `tilo-component-scan`. Receives the exact same parsed `Self::Props`
/// struct as [`Described::from_props`], so Web and Native share one typed contract.
pub trait WebRender: Described {
    /// Render this component with its typed `props` into semantic HTML/SVG `out`.
    fn render_web(props: Self::Props, ctx: &mut WebRenderCtx<'_>, out: &mut String);
}

// ── Extensible Platform IR (Android / iOS / future native toolkits) ─────────

/// A typed property value in a platform-native declarative node ([`PlatformNode`]),
/// serialized cleanly across FFI / JNI (Android Jetpack Compose) or Swift bridges (iOS).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum PlatformProp {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Icon(String),
    List(Vec<Self>),
    Map(BTreeMap<String, Self>),
}

/// A platform-native declarative UI node produced by [`AndroidRender`] (or future iOS renderers).
///
/// Maps 1:1 onto Jetpack Compose composables / Android View descriptors on Android without
/// coupling any `crates/ui/*` crate to JNI or Android SDK types.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlatformNode {
    /// Platform-native component identifier (e.g. `"tilo.android.Button"`, `"tilo.android.Card"`).
    pub kind: String,
    /// Stable node key for reconciliation/diffing on the target platform.
    pub key: String,
    /// Typed properties for the platform widget.
    pub props: BTreeMap<String, PlatformProp>,
    /// Interactive event names wired on this node (e.g. `["press"]`).
    pub events: Vec<String>,
    /// Accessibility label/role metadata.
    pub role: Option<String>,
    pub accessible_name: Option<String>,
    /// Named child slots (e.g. `"body"`, `"sidebar"`, `"actions"`).
    pub parts: BTreeMap<String, Vec<Self>>,
}

impl PlatformNode {
    /// Create a new platform node with the given platform `kind` and stable `key`.
    #[must_use]
    pub fn new(kind: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            key: key.into(),
            props: BTreeMap::new(),
            events: Vec::new(),
            role: None,
            accessible_name: None,
            parts: BTreeMap::new(),
        }
    }

    /// Attach a typed property.
    #[must_use]
    pub fn prop(mut self, name: impl Into<String>, value: PlatformProp) -> Self {
        self.props.insert(name.into(), value);
        self
    }

    /// Attach a text property.
    #[must_use]
    pub fn text(self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.prop(name, PlatformProp::Text(value.into()))
    }

    /// Attach a boolean property.
    #[must_use]
    pub fn flag(self, name: impl Into<String>, value: bool) -> Self {
        self.prop(name, PlatformProp::Bool(value))
    }

    /// Record an interactive event name.
    #[must_use]
    pub fn event(mut self, name: impl Into<String>) -> Self {
        self.events.push(name.into());
        self
    }

    /// Attach accessibility role and optional name.
    #[must_use]
    pub fn semantics(mut self, role: impl Into<String>, name: Option<String>) -> Self {
        self.role = Some(role.into());
        self.accessible_name = name;
        self
    }

    /// Attach rendered children for a named part.
    #[must_use]
    pub fn part(mut self, name: impl Into<String>, children: Vec<Self>) -> Self {
        self.parts.insert(name.into(), children);
        self
    }
}

/// Host services passed to [`AndroidRender`] (and future platform renderers).
pub trait PlatformHost {
    /// Target being rendered for.
    fn target(&self) -> RenderTarget;
    /// Stable node key.
    fn key(&self) -> &str;
    /// Render children of a named part into platform nodes.
    fn render_part(&mut self, part: &str) -> Vec<PlatformNode>;
    /// Whether `event_name` is wired on this node.
    fn has_event(&self, event_name: &str) -> bool;
}

/// Context passed to [`AndroidRender::render_android`].
pub struct PlatformRenderCtx<'a> {
    host: &'a mut dyn PlatformHost,
}

impl<'a> PlatformRenderCtx<'a> {
    pub fn new(host: &'a mut dyn PlatformHost) -> Self {
        Self { host }
    }

    #[must_use]
    pub fn target(&self) -> RenderTarget {
        self.host.target()
    }

    #[must_use]
    pub fn key(&self) -> &str {
        self.host.key()
    }

    pub fn render_part(&mut self, part: &str) -> Vec<PlatformNode> {
        self.host.render_part(part)
    }

    #[must_use]
    pub fn has_event(&self, event_name: &str) -> bool {
        self.host.has_event(event_name)
    }
}

/// The Android (Jetpack Compose / Android View IR) implementation of a described Tilo UI component.
///
/// Auto-discovered by `tilo-component-scan` just like [`Described`] and [`WebRender`].
/// Components can adopt Android-native implementations incrementally while sharing the exact same
/// `W::Props` contract and `Registry`.
pub trait AndroidRender: Described {
    /// Lower this component's typed `props` into an Android [`PlatformNode`] descriptor.
    fn render_android(props: Self::Props, ctx: &mut PlatformRenderCtx<'_>) -> PlatformNode;
}
