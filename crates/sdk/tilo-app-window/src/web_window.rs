//! Unified Web (semantic HTML/SVG) and multi-platform (Android `PlatformNode` IR) window engine
//! over `tilo_render_protocol::patch`.
//!
//! Drives the **exact same** `tilo_ui_base::component::Registry` (`crate::adapter::components()`)
//! and `Catalogue` (`crate::adapter::catalogue()`) as the native Vello [`crate::AppWindow`]:
//!
//! - Every `ui.<Name>` component is parsed into its single typed `W::Props` struct via
//!   `Component::from_source` and rendered by its co-located `impl WebRender for W` (or
//!   `impl AndroidRender for W`) inside its owning `crates/ui/*` crate.
//! - Zero native widget allocation, zero Taffy pixel layout, zero Vello raster painting.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use tilo_render_protocol::patch::{
    Ask, Form, Level, Node, NoticeKind, RowChange, ToUi, Value as WireVal, Words,
};
use tilo_ui_base::component::{
    Bound, BoundValue, Description, Event, PlatformHost, PlatformNode, PlatformRenderCtx,
    RenderTarget, Source, Type, Value as Prop, WebHost, WebRenderCtx,
};
use tilo_ui_base::page_css::{WEB_COMPONENTS_CSS, escape, theme_css};
use tilo_ui_base::theme::Theme;

use crate::adapter::{catalogue, component_name, components};

/// An active notice banner queued by `ToUi::Notice`.
#[derive(Clone, Debug)]
pub struct ActiveNotice {
    pub message: String,
    pub kind: NoticeKind,
    pub undo: bool,
}

/// Unified multi-platform window state for Web and Android/mobile targets over
/// `tilo_render_protocol::patch::ToUi`.
pub struct WebWindow {
    root: Option<Node>,
    root_target: Option<tilo_render_protocol::patch::ResourceRef>,
    detail: Option<Node>,
    detail_target: Option<tilo_render_protocol::patch::ResourceRef>,
    bound: HashMap<(Level, String), WireVal>,
    rows: HashMap<(Level, String), Vec<Node>>,
    active_form: Option<Form>,
    active_ask: Option<Ask>,
    notices: Vec<ActiveNotice>,
    open_menus: BTreeSet<String>,
    viewport: (u32, u32),
    theme: Theme,
}

impl WebWindow {
    /// Create a new unified web window with the given viewport and theme.
    #[must_use]
    pub fn new(viewport: (u32, u32), theme: Theme) -> Self {
        Self {
            root: None,
            root_target: None,
            detail: None,
            detail_target: None,
            bound: HashMap::new(),
            rows: HashMap::new(),
            active_form: None,
            active_ask: None,
            notices: Vec::new(),
            open_menus: BTreeSet::new(),
            viewport,
            theme,
        }
    }

    /// The complete stylesheet: `--tilo-*` theme tokens plus `tilo-ui-base`'s component CSS.
    #[must_use]
    pub fn css(&self) -> String {
        format!("{}\n{}", theme_css(&self.theme), WEB_COMPONENTS_CSS)
    }

    /// Update the active theme.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Update the viewport dimensions in CSS pixels.
    pub fn set_viewport(&mut self, width: u32, height: u32) {
        self.viewport = (width, height);
    }

    /// Toggle an ephemeral popup/menu keyed by `key`.
    pub fn toggle_menu(&mut self, key: &str) {
        if !self.open_menus.remove(key) {
            self.open_menus.clear();
            self.open_menus.insert(key.to_owned());
        }
    }

    /// Close all open popups/menus.
    pub fn close_menus(&mut self) {
        self.open_menus.clear();
    }

    pub fn clear_notices(&mut self) {
        self.notices.clear();
    }

    /// Dismiss the active form overlay.
    pub fn clear_form(&mut self) {
        self.active_form = None;
    }

    /// Dismiss the active ask overlay.
    pub fn clear_ask(&mut self) {
        self.active_ask = None;
    }

    /// Access the currently open form, if any.
    #[must_use]
    pub fn active_form(&self) -> Option<&Form> {
        self.active_form.as_ref()
    }

    /// Access the currently open ask, if any.
    #[must_use]
    pub fn active_ask(&self) -> Option<&Ask> {
        self.active_ask.as_ref()
    }

    /// Whether a detail level is currently open.
    #[must_use]
    pub fn has_detail(&self) -> bool {
        self.detail.is_some()
    }

    /// Read the current bound value for `(level, key)`, if any.
    #[must_use]
    pub fn bound_value(&self, level: Level, key: &str) -> Option<&WireVal> {
        self.bound.get(&(level, key.to_owned()))
    }

    /// Update a bound value locally (e.g. while typing in a form or input).
    pub fn set_bound_local(&mut self, level: Level, key: String, value: WireVal) {
        self.bound.insert((level, key), value);
    }

    /// Active resource target for `level` (from the latest `ToUi::Open`).
    #[must_use]
    pub fn target_for(&self, level: Level) -> Option<&tilo_render_protocol::patch::ResourceRef> {
        match level {
            Level::Root => self.root_target.as_ref(),
            Level::Detail => self.detail_target.as_ref(),
        }
    }

    /// Apply one protocol message from the app instance.
    pub fn apply(&mut self, msg: ToUi) {
        match msg {
            ToUi::Open {
                level,
                target,
                tree,
                ..
            } => match level {
                Level::Root => {
                    self.root = Some(tree);
                    self.root_target = Some(target);
                }
                Level::Detail => {
                    self.detail = Some(tree);
                    self.detail_target = Some(target);
                }
            },
            ToUi::Close => {
                self.detail = None;
                self.detail_target = None;
                self.bound.retain(|(lvl, _), _| *lvl != Level::Detail);
                self.rows.retain(|(lvl, _), _| *lvl != Level::Detail);
            }
            ToUi::Patch { level, patches } => {
                let target = match level {
                    Level::Root => self.root.as_mut(),
                    Level::Detail => self.detail.as_mut(),
                };
                if let Some(tree) = target {
                    for patch in patches {
                        let _ = patch.apply(tree);
                    }
                }
            }
            ToUi::Bound {
                level, key, value, ..
            } => {
                self.bound.insert((level, key), value);
            }
            ToUi::Rows {
                level, list, rows, ..
            } => {
                self.rows.insert((level, list), rows);
            }
            ToUi::RowsChanged {
                level,
                list,
                changes,
                ..
            } => {
                let rows = self.rows.entry((level, list)).or_default();
                for change in changes {
                    match change {
                        RowChange::Reset => rows.clear(),
                        RowChange::Removed { index } => {
                            let idx = index as usize;
                            if idx < rows.len() {
                                rows.remove(idx);
                            }
                        }
                        RowChange::Moved { from, to } => {
                            let f = from as usize;
                            if f < rows.len() {
                                let row = rows.remove(f);
                                let t = (to as usize).min(rows.len());
                                rows.insert(t, row);
                            }
                        }
                        RowChange::Changed { row } => {
                            if let Some(slot) = rows.iter_mut().find(|r| r.key == row.key) {
                                *slot = *row;
                            } else {
                                rows.push(*row);
                            }
                        }
                        RowChange::Inserted { .. } => {}
                    }
                }
            }
            ToUi::Form(form) => {
                self.active_form = form.map(|f| *f);
            }
            ToUi::Ask(ask) => {
                self.active_ask = ask;
            }
            ToUi::Notice { words, kind, undo } => {
                let raw = match words {
                    Words::Plain(s) => s,
                    Words::Phrase { id, .. } => crate::i18n::t(&id),
                };
                let mut msg = raw.trim();
                for prefix in [
                    "the action failed and was rolled back:",
                    "trap:",
                    "abort:",
                    "abort:",
                ] {
                    if let Some(rest) = msg.strip_prefix(prefix) {
                        msg = rest.trim();
                    }
                }
                let message = msg.to_owned();
                if !self.notices.iter().any(|n| n.message == message) {
                    self.notices.push(ActiveNotice {
                        message,
                        kind,
                        undo,
                    });
                    if self.notices.len() > 3 {
                        self.notices.remove(0);
                    }
                }
            }
            _ => {}
        }
    }

    /// Find a node anywhere in the current tree (root, detail, rows, or active form) by key.
    #[must_use]
    pub fn find_node(&self, key: &str) -> Option<(Level, &Node)> {
        if let Some(detail) = self.detail.as_ref()
            && let Some(found) = detail.find(key)
        {
            return Some((Level::Detail, found));
        }
        if let Some(root) = self.root.as_ref()
            && let Some(found) = root.find(key)
        {
            return Some((Level::Root, found));
        }
        for ((level, _), list) in &self.rows {
            for row in list {
                if let Some(found) = row.find(key) {
                    return Some((*level, found));
                }
            }
        }
        if let Some(form) = self.active_form.as_ref()
            && let Some(found) = form.tree.find(key)
        {
            return Some((Level::Root, found));
        }
        None
    }

    /// Return all virtual list keys in the active trees that need initial row ranges requested.
    #[must_use]
    pub fn virtual_list_keys(&self) -> Vec<(Level, String)> {
        let mut out = Vec::new();
        for (level, tree) in [(Level::Root, &self.root), (Level::Detail, &self.detail)] {
            if let Some(node) = tree {
                collect_virtual_lists(node, level, &mut out);
            }
        }
        out
    }

    /// Render the entire window to semantic HTML using the unified `crates/ui/*` component registry.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::with_capacity(4096);
        out.push_str("<div class=\"w-root\">");
        let root_has_nav_shell = self.root.as_ref().is_some_and(contains_nav_shell);
        if let Some(root) = self.root.as_ref()
            && (self.detail.is_none() || root_has_nav_shell)
        {
            self.render_node(Level::Root, root, &mut out);
        } else if let Some(detail) = self.detail.as_ref() {
            self.render_node(Level::Detail, detail, &mut out);
        } else {
            out.push_str(
                "<div class=\"w-empty\"><div class=\"w-empty-title\">Loading…</div></div>",
            );
        }
        if let Some(form) = self.active_form.as_ref() {
            self.render_form_overlay(form, &mut out);
        }
        if let Some(ask) = self.active_ask.as_ref() {
            render_ask_overlay(ask, &mut out);
        }
        if !self.notices.is_empty() {
            out.push_str("<div class=\"w-notices\" aria-live=\"polite\">");
            for notice in &self.notices {
                let kind_cls = match notice.kind {
                    NoticeKind::Error => " kind-error",
                    NoticeKind::Warning => " kind-warning",
                    NoticeKind::Success => " kind-success",
                    NoticeKind::Info => " kind-info",
                };
                let _ = write!(
                    out,
                    "<div class=\"w-notice{kind_cls}\" role=\"status\"><span>{}</span>\
                     <button type=\"button\" class=\"w-notice-dismiss\" aria-label=\"Dismiss\" \
                     onclick=\"this.closest('.w-notice')?.remove()\">×</button></div>",
                    escape(&notice.message)
                );
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
        out
    }

    /// Lower the entire window tree to Android [`PlatformNode`] IR through the unified registry.
    #[must_use]
    pub fn render_android(&self) -> Option<PlatformNode> {
        let (level, node) = self
            .detail
            .as_ref()
            .map(|n| (Level::Detail, n))
            .or_else(|| self.root.as_ref().map(|n| (Level::Root, n)))?;
        Some(self.render_node_android(level, node))
    }

    fn render_node_android(&self, level: Level, node: &Node) -> PlatformNode {
        if let Some(name) = component_name(&node.kind)
            && let Some(desc) = catalogue().get(name)
        {
            let mut source = WebNodeSource {
                window: self,
                level,
                node,
                desc,
            };
            let mut host = AndroidNodeHost {
                window: self,
                level,
                node,
            };
            let mut ctx = PlatformRenderCtx::new(&mut host);
            if let Ok(Some(built)) = components().render_android(name, &mut source, &mut ctx) {
                return built;
            }
        }
        let children: Vec<PlatformNode> = node
            .children
            .iter()
            .map(|c| self.render_node_android(level, c))
            .collect();
        PlatformNode::new(format!("tilo.android.{}", node.kind), &node.key)
            .part("children", children)
    }

    /// Render a single [`Node`]: dispatches every `ui.<Name>` component to its co-located
    /// `impl WebRender for W` in `crates/ui/*`, and handles layout primitives & part-only items.
    pub(crate) fn render_node(&self, level: Level, node: &Node, out: &mut String) {
        if let Some(name) = component_name(&node.kind) {
            if let Some(desc) = catalogue().get(name) {
                // Attached overlays (ContextMenu, HoverToolbar, SwipeActions) attach to their
                // parent control and only open on demand — never render inline in normal flow.
                if desc.semantics.attaches {
                    return;
                }
                let mut source = WebNodeSource {
                    window: self,
                    level,
                    node,
                    desc,
                };
                let mut host = WebNodeHost {
                    window: self,
                    level,
                    node,
                    desc: Some(desc),
                };
                let mut ctx = WebRenderCtx::new(&mut host);
                match components().render_web(name, &mut source, &mut ctx, out) {
                    Ok(true) => return,
                    Ok(false) => {}
                    Err(_) => {
                        // Part-only component (e.g. ui.NavItem, ui.NavSection, ui.Property,
                        // ui.Fact, ui.MenuItem) or incomplete props: fall through to part renderer.
                    }
                }
            }
            self.render_part_component(level, name, node, out);
            return;
        }

        // Layout primitives from `tilo_render_protocol::patch`.
        match node.kind.as_str() {
            "part" | "slot" | "fragment" => {
                // Attached context/overflow menus (`menu:` part on ListItem, Tree, etc.) only
                // open on right-click / trigger — never leak them inline into document flow.
                if node.kind == "part"
                    && node
                        .props
                        .get("name")
                        .and_then(wire_text)
                        .is_some_and(|n| n == "menu")
                {
                    return;
                }
                for child in &node.children {
                    self.render_node(level, child, out);
                }
            }
            "layer" | "layers" | "overlay" | "zstack" => {
                out.push_str("<div class=\"w-layer\"");
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "column" | "vstack" | "stack" | "group" => {
                out.push_str("<div class=\"w-col\"");
                write_node_key(node, out);
                if let Some(at) = node.props.get("at").and_then(wire_text) {
                    let _ = write!(out, " data-at=\"{}\"", escape(at));
                }
                write_layout_style(node, true, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "row" | "hstack" => {
                out.push_str("<div class=\"w-row\"");
                write_node_key(node, out);
                if let Some(at) = node.props.get("at").and_then(wire_text) {
                    let _ = write!(out, " data-at=\"{}\"", escape(at));
                }
                write_layout_style(node, false, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "grid" => {
                out.push_str("<div class=\"w-grid\"");
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "split" => {
                out.push_str("<div class=\"w-split\"");
                write_node_key(node, out);
                if let Some(WireVal::Float(r)) = node.props.get("ratio") {
                    let pct = (r.clamp(0.15, 0.85) * 100.0).round();
                    let _ = write!(
                        out,
                        " style=\"grid-template-columns:{pct:.0}% {:.0}%\"",
                        100.0 - pct
                    );
                } else if node.props.get("side").and_then(wire_text) == Some("leading") {
                    out.push_str(
                        " style=\"grid-template-columns:minmax(320px,380px) minmax(0,1fr)\"",
                    );
                }
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "scroll" => {
                out.push_str("<div class=\"w-scroll\"");
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "spacer" => {
                out.push_str("<div class=\"w-spacer\"></div>");
            }
            "divider" => {
                out.push_str("<hr class=\"w-rule\">");
            }
            "text" => {
                if let Some(t) = node
                    .props
                    .get("value")
                    .or_else(|| node.props.get("text"))
                    .and_then(wire_text)
                {
                    let _ = write!(out, "<span class=\"w-text\">{}</span>", escape(t));
                }
            }
            "embed" => {
                let state = node
                    .props
                    .get("state")
                    .and_then(wire_text)
                    .unwrap_or("view");
                let _ = write!(
                    out,
                    "<div class=\"w-embed-view\" data-state=\"{}\"",
                    escape(state)
                );
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            _ => {
                out.push_str("<div class=\"w-box\"");
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
        }
    }

    /// Render slot/part-only components (`ui.NavItem`, `ui.NavSection`, `ui.MenuItem`, `ui.Property`,
    /// `ui.Fact`, `ui.DataTableRow`, `ui.BoardList`, etc.) that stand inside a parent's part slot.
    fn render_part_component(&self, level: Level, name: &str, node: &Node, out: &mut String) {
        match name {
            "NavSection" => {
                out.push_str("<div class=\"w-nav-section\"");
                write_node_key(node, out);
                out.push('>');
                if let Some(title) = node.props.get("title").and_then(wire_text)
                    && !title.is_empty()
                {
                    let _ = write!(
                        out,
                        "<div class=\"w-nav-sec-title\">{}</div>",
                        escape(title)
                    );
                }
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "NavItem" => {
                let label = node
                    .props
                    .get("label")
                    .or_else(|| node.props.get("title"))
                    .and_then(wire_text)
                    .unwrap_or("");
                let selected = node
                    .props
                    .get("selected")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let sel = if selected { " selected" } else { "" };
                let _ = write!(out, "<button type=\"button\" class=\"w-nav-item{sel}\"");
                write_node_key(node, out);
                if node.events.contains_key("select") {
                    write_node_event(node, None, "select", out);
                } else {
                    write_node_event(node, None, "activate", out);
                }
                out.push('>');
                if let Some(icon_name) = node.props.get("icon").and_then(wire_text)
                    && let Some(icon) = tilo_ui_base::icons::Icon::from_name(icon_name)
                {
                    out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                }
                let _ = write!(
                    out,
                    "<span class=\"w-nav-item-label\">{}</span>",
                    escape(label)
                );
                if let Some(count) = node.props.get("count").and_then(wire_int)
                    && count > 0
                {
                    let _ = write!(out, "<span class=\"w-badge tone-neutral\">{count}</span>");
                }
                out.push_str("</button>");
            }
            "ListItem" => {
                use tilo_render_protocol::patch::Value as WireVal;
                fn map_get<'a>(m: &'a [(WireVal, WireVal)], key: &str) -> Option<&'a WireVal> {
                    m.iter()
                        .find(|(k, _)| matches!(k, WireVal::Text(s) if s == key))
                        .map(|(_, v)| v)
                }
                fn unwrap_opt(v: &WireVal) -> Option<&WireVal> {
                    match v {
                        WireVal::Opt(Some(inner)) => unwrap_opt(inner),
                        WireVal::Opt(None) => None,
                        other => Some(other),
                    }
                }
                let author_val = node.props.get("author").and_then(unwrap_opt);
                let author_name = author_val.and_then(|v| match v {
                    WireVal::Actor(a) if !a.name.trim().is_empty() => {
                        Some(a.name.trim().to_owned())
                    }
                    WireVal::Text(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
                    WireVal::Map(m) => map_get(m, "name")
                        .or_else(|| map_get(m, "label"))
                        .and_then(wire_text)
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.trim().to_owned()),
                    _ => None,
                });
                let is_agent = author_val.is_some_and(|v| match v {
                    WireVal::Actor(a) => matches!(
                        a.id.member_id(),
                        Some(tilo_actions::MemberId::Agent { .. } | tilo_actions::MemberId::Bot(_))
                    ),
                    WireVal::Map(m) => {
                        matches!(map_get(m, "kind"), Some(WireVal::Text(k)) if k == "agent")
                            || map_get(m, "agent").is_some()
                    }
                    _ => false,
                });
                let has_header = author_name.is_some();
                out.push_str(if has_header {
                    "<div class=\"w-list-item w-msg\""
                } else {
                    "<div class=\"w-list-item\""
                });
                if is_agent {
                    out.push_str(" data-agent=\"1\"");
                }
                write_node_key(node, out);
                out.push('>');
                if let Some(name) = author_name {
                    let initial = name
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_uppercase()
                        .to_string();
                    let _ = write!(
                        out,
                        "<div class=\"w-msg-head\"><span class=\"w-msg-avatar{}\" aria-hidden=\"true\">{}</span><span class=\"w-msg-author\">{}</span></div>",
                        if is_agent { " agent" } else { "" },
                        escape(&initial),
                        escape(&name),
                    );
                }
                for child in &node.children {
                    if matches!(child.kind.as_str(), "part" | "slot")
                        && child
                            .props
                            .get("name")
                            .and_then(wire_text)
                            .is_some_and(|n| n == "menu")
                    {
                        continue;
                    }
                    if matches!(
                        component_name(&child.kind),
                        Some("MenuItem" | "MenuSeparator" | "ContextMenu")
                    ) {
                        continue;
                    }
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "MenuButton" => {
                let open = self.open_menus.contains(&node.key);
                let label = node
                    .props
                    .get("label")
                    .and_then(wire_text)
                    .unwrap_or("Menu");
                let icon_only = node
                    .props
                    .get("icon_only")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let icon_cls = if icon_only { " icon-only" } else { "" };
                let open_cls = if open { " open" } else { "" };
                let _ = write!(out, "<div class=\"w-menu-wrap{open_cls}\"");
                write_node_key(node, out);
                let _ = write!(
                    out,
                    "><button type=\"button\" class=\"w-btn plain{icon_cls}\" data-a=\"menu_toggle\" data-k=\"{}\" aria-haspopup=\"menu\" aria-expanded=\"{open}\" aria-label=\"{}\" title=\"{}\">",
                    escape(&node.key),
                    escape(label),
                    escape(label)
                );
                if let Some(icon_name) = node.props.get("icon").and_then(wire_text)
                    && let Some(icon) = tilo_ui_base::icons::Icon::from_name(icon_name)
                {
                    out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                } else if icon_only {
                    out.push_str("⋯");
                }
                if !icon_only && !label.is_empty() {
                    let _ = write!(out, "<span>{}</span>", escape(label));
                }
                out.push_str("</button>");
                if open {
                    out.push_str("<div class=\"w-menu-popup\" role=\"menu\">");
                    for child in &node.children {
                        self.render_node(level, child, out);
                    }
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            "MenuItem" => {
                let label = node.props.get("label").and_then(wire_text).unwrap_or("");
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-menu-item\" role=\"menuitem\""
                );
                write_node_key(node, out);
                write_node_event(node, None, "press", out);
                let _ = write!(out, "><span>{}</span></button>", escape(label));
            }
            "MenuSeparator" => {
                out.push_str("<div class=\"w-menu-sep\" role=\"separator\"></div>");
            }
            "Property" | "Fact" => {
                let label = node.props.get("label").and_then(wire_text).unwrap_or("");
                let value = node.props.get("value").and_then(wire_text).unwrap_or("");
                let _ = write!(
                    out,
                    "<div class=\"w-prop-row\"><dt>{}</dt><dd>{}</dd></div>",
                    escape(label),
                    escape(value)
                );
            }
            "BoardList" => {
                let title = node.props.get("title").and_then(wire_text).unwrap_or("");
                out.push_str("<section class=\"w-board-col\"");
                write_node_key(node, out);
                let _ = write!(
                    out,
                    "><header class=\"w-board-col-head\">{}</header><div class=\"w-board-col-body\">",
                    escape(title)
                );
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div></section>");
            }
            "DataTableRow" => {
                out.push_str("<tr class=\"w-table-row\"");
                write_node_key(node, out);
                write_node_event(node, None, "activate", out);
                out.push('>');
                if let Some(WireVal::List(cells)) = node.props.get("cells") {
                    for cell in cells {
                        let _ = write!(out, "<td>{}</td>", escape(&wire_display(cell)));
                    }
                }
                out.push_str("</tr>");
            }
            _ => {
                out.push_str("<div class=\"w-part\"");
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
        }
    }

    fn render_form_overlay(&self, form: &Form, out: &mut String) {
        let _ = write!(
            out,
            "<div class=\"w-modal-backdrop\"><form class=\"w-modal\" data-a=\"form_submit\" data-form-id=\"{}\">",
            form.id
        );
        let _ = write!(
            out,
            "<h2 class=\"w-modal-title\">{}</h2>",
            escape(&form.title)
        );
        if let Some(err) = form.error.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(
                out,
                "<div class=\"w-banner tone-danger\">{}</div>",
                escape(err)
            );
        }
        out.push_str("<div class=\"w-modal-body\">");
        self.render_node(Level::Root, &form.tree, out);
        out.push_str("</div><div class=\"w-modal-actions\">");
        out.push_str("<button type=\"button\" class=\"w-btn secondary\" data-a=\"form_cancel\">Cancel</button>");
        if form.confirm {
            let role = if form.destructive {
                "destructive"
            } else {
                "primary"
            };
            let dis = if form.ready { "" } else { " disabled" };
            let label = if form.submit.is_empty() {
                "Submit"
            } else {
                form.submit.as_str()
            };
            let _ = write!(
                out,
                "<button type=\"submit\" class=\"w-btn {role}\"{dis}>{}</button>",
                escape(label)
            );
        }
        out.push_str("</div></form></div>");
    }
}

// ── WebHost & PlatformHost implementations ──────────────────────────────────

struct WebNodeHost<'a> {
    window: &'a WebWindow,
    level: Level,
    node: &'a Node,
    desc: Option<&'static Description>,
}

impl WebNodeHost<'_> {
    fn part_children(&self, part: &str) -> Vec<&Node> {
        let mut named: Vec<&Node> = Vec::new();
        for child in &self.node.children {
            if matches!(child.kind.as_str(), "part" | "slot")
                && child.props.get("name").and_then(wire_text) == Some(part)
            {
                named.extend(child.children.iter());
            }
        }
        if !named.is_empty() {
            return named;
        }
        let is_default = part.is_empty()
            || self
                .desc
                .and_then(|d| d.parts.iter().find(|p| p.name == part))
                .is_some_and(|p| p.default);
        if is_default {
            return self
                .node
                .children
                .iter()
                .filter(|c| !matches!(c.kind.as_str(), "part" | "slot"))
                .collect();
        }
        Vec::new()
    }
}

impl WebHost for WebNodeHost<'_> {
    fn key(&self) -> &str {
        &self.node.key
    }

    fn render_part(&mut self, part: &str, out: &mut String) {
        if self.level == Level::Root
            && part == "content"
            && component_name(&self.node.kind) == Some("NavShell")
            && let Some(detail) = self.window.detail.as_ref()
        {
            self.window.render_node(Level::Detail, detail, out);
            return;
        }
        for child in self.part_children(part) {
            self.window.render_node(self.level, child, out);
        }
    }

    fn has_part(&self, part: &str) -> bool {
        if self.level == Level::Root
            && part == "content"
            && component_name(&self.node.kind) == Some("NavShell")
            && self.window.detail.is_some()
        {
            return true;
        }
        !self.part_children(part).is_empty()
    }

    fn part_len(&self, part: &str) -> usize {
        self.part_children(part).len()
    }

    fn render_default_children(&mut self, out: &mut String) {
        for child in self
            .node
            .children
            .iter()
            .filter(|c| !matches!(c.kind.as_str(), "part" | "slot"))
        {
            self.window.render_node(self.level, child, out);
        }
    }

    fn render_rows(&mut self, _part: &str, out: &mut String) {
        if let Some(rows) = self.window.rows.get(&(self.level, self.node.key.clone())) {
            for row in rows {
                self.window.render_node(self.level, row, out);
            }
        } else {
            self.render_default_children(out);
        }
    }

    fn has_event(&self, event_name: &str) -> bool {
        self.node.events.contains_key(event_name)
            || (event_name == "activate" && presented_id(self.node, self.desc).is_some())
    }

    fn write_event_attrs(&self, event_name: &str, out: &mut String) {
        write_node_event(self.node, self.desc, event_name, out);
    }

    fn has_binding(&self) -> bool {
        self.node.binding.is_some()
    }

    fn binding_text(&self) -> Option<String> {
        self.window
            .bound_value(self.level, &self.node.key)
            .map(wire_display)
    }

    fn binding_bool(&self) -> Option<bool> {
        self.window
            .bound_value(self.level, &self.node.key)
            .and_then(wire_bool)
    }

    fn binding_float(&self) -> Option<f64> {
        self.window
            .bound_value(self.level, &self.node.key)
            .and_then(wire_float)
    }

    fn presented_resource(&self) -> Option<&str> {
        presented_id(self.node, self.desc)
    }

    fn is_menu_open(&self, key: &str) -> bool {
        self.window.open_menus.contains(key)
    }

    fn viewport(&self) -> (u32, u32) {
        self.window.viewport
    }

    fn theme(&self) -> &Theme {
        &self.window.theme
    }

    fn raw_prop_text(&self, name: &str) -> Option<String> {
        self.node.props.get(name).map(wire_display)
    }

    fn node_kind(&self) -> &str {
        &self.node.kind
    }
}

struct AndroidNodeHost<'a> {
    window: &'a WebWindow,
    level: Level,
    node: &'a Node,
}

impl PlatformHost for AndroidNodeHost<'_> {
    fn target(&self) -> RenderTarget {
        RenderTarget::Android
    }

    fn key(&self) -> &str {
        &self.node.key
    }

    fn render_part(&mut self, part: &str) -> Vec<PlatformNode> {
        let mut out = Vec::new();
        for child in &self.node.children {
            if matches!(child.kind.as_str(), "part" | "slot")
                && child.props.get("name").and_then(wire_text) == Some(part)
            {
                for grand in &child.children {
                    out.push(self.window.render_node_android(self.level, grand));
                }
            }
        }
        if out.is_empty() && (part.is_empty() || part == "body" || part == "content") {
            for child in self
                .node
                .children
                .iter()
                .filter(|c| !matches!(c.kind.as_str(), "part" | "slot"))
            {
                out.push(self.window.render_node_android(self.level, child));
            }
        }
        out
    }

    fn has_event(&self, event_name: &str) -> bool {
        self.node.events.contains_key(event_name)
    }
}

// ── Lightweight `component::Source` over `wire::Node` (zero native widgets!) ─

struct WebNodeSource<'a> {
    window: &'a WebWindow,
    level: Level,
    node: &'a Node,
    desc: &'static Description,
}

impl Source for WebNodeSource<'_> {
    fn key(&self) -> &str {
        &self.node.key
    }

    fn prop(&mut self, name: &str) -> Option<Prop> {
        let ty = &self.desc.prop(name)?.ty;
        let val = self.node.props.get(name)?;
        convert_wire_value(val, ty)
    }

    fn state(&mut self, name: &str) -> Option<Prop> {
        let ty = &self.desc.state(name)?.ty;
        let val = self.node.props.get(name)?;
        convert_wire_value(val, ty)
    }

    fn event(&mut self, _name: &str) -> Event {
        Event::None
    }

    fn binding(&mut self, name: &str) -> Option<BoundValue> {
        let binding = self.node.binding.as_ref()?;
        let ty = &self.desc.binding(name)?.ty;
        let current = self.window.bound_value(self.level, &self.node.key);
        Some(match ty {
            Type::Bool => BoundValue::Bool(Bound {
                state: tilo_ui_base::LocalState::new(current.and_then(wire_bool).unwrap_or(false)),
                edits: None,
                name: binding.name.clone(),
                path: Vec::new(),
                identity: None,
            }),
            Type::Float | Type::Int => BoundValue::Float(Bound {
                state: tilo_ui_base::LocalState::new(current.and_then(wire_float).unwrap_or(0.0)),
                edits: None,
                name: binding.name.clone(),
                path: Vec::new(),
                identity: None,
            }),
            Type::RichText => {
                let rich = match current {
                    Some(WireVal::Rich(r)) => r.clone(),
                    _ => tilo_render_protocol::patch::rich::RichText::default(),
                };
                BoundValue::Rich(Bound {
                    state: tilo_ui_base::LocalState::new(rich),
                    edits: None,
                    name: binding.name.clone(),
                    path: Vec::new(),
                    identity: None,
                })
            }
            _ => BoundValue::Text(Bound {
                state: tilo_ui_base::LocalState::new(current.map(wire_display).unwrap_or_default()),
                edits: None,
                name: binding.name.clone(),
                path: Vec::new(),
                identity: None,
            }),
        })
    }

    fn children(&mut self, _part: &str) -> Vec<tilo_ui_base::widget::Element> {
        // Web & Android render child view parts via `ctx.render_part(...)` without building
        // native Vello widgets.
        Vec::new()
    }

    fn components(
        &mut self,
        part: &str,
        read: &mut dyn FnMut(&mut dyn Source) -> Result<(), String>,
    ) -> Result<usize, String> {
        let mut count = 0usize;
        let part_nodes: Vec<&Node> = self
            .node
            .children
            .iter()
            .flat_map(|c| {
                if matches!(c.kind.as_str(), "part" | "slot")
                    && c.props.get("name").and_then(wire_text) == Some(part)
                {
                    c.children.iter().collect::<Vec<_>>()
                } else if !matches!(c.kind.as_str(), "part" | "slot")
                    && self
                        .desc
                        .parts
                        .iter()
                        .find(|p| p.name == part)
                        .is_some_and(|p| p.default)
                {
                    vec![c]
                } else {
                    Vec::new()
                }
            })
            .collect();
        for child in part_nodes {
            if let Some(cname) = component_name(&child.kind)
                && let Some(cdesc) = catalogue().get(cname)
            {
                let mut child_src = WebNodeSource {
                    window: self.window,
                    level: self.level,
                    node: child,
                    desc: cdesc,
                };
                read(&mut child_src)?;
                count += 1;
            }
        }
        Ok(count)
    }

    fn part_kinds(&mut self, part: &str) -> Vec<Option<String>> {
        self.node
            .children
            .iter()
            .filter(|c| {
                !matches!(c.kind.as_str(), "part" | "slot")
                    || c.props.get("name").and_then(wire_text) == Some(part)
            })
            .map(|c| component_name(&c.kind).map(str::to_owned))
            .collect()
    }

    fn holds(&mut self, part: &str) -> bool {
        self.node.children.iter().any(|c| {
            (matches!(c.kind.as_str(), "part" | "slot")
                && c.props.get("name").and_then(wire_text) == Some(part))
                || !matches!(c.kind.as_str(), "part" | "slot")
        })
    }
}

fn convert_wire_value(val: &WireVal, ty: &Type) -> Option<Prop> {
    if matches!(val, WireVal::Unit) {
        return None;
    }
    if let WireVal::Opt(inner) = val {
        return inner.as_deref().and_then(|v| convert_wire_value(v, ty));
    }
    if let Type::Option(inner) = ty {
        return convert_wire_value(val, inner);
    }
    Some(match (ty, val) {
        (Type::Text | Type::Icon | Type::Enum, WireVal::Text(s) | WireVal::Enum(s)) => {
            Prop::Text(s.clone())
        }
        (Type::Bool, WireVal::Bool(b)) => Prop::Bool(*b),
        (Type::Int, WireVal::Int(i)) => Prop::Int(*i),
        (Type::Float, WireVal::Float(f)) => Prop::Float(*f),
        (Type::Float, WireVal::Int(i)) => Prop::Float(*i as f64),
        (Type::Time, WireVal::Text(t)) => Prop::Text(t.clone()),
        (Type::Resource, WireVal::Ref(r)) => Prop::Resource(r.id.clone()),
        (Type::Resource, WireVal::Text(s)) => Prop::Resource(s.clone()),
        (Type::Actor, WireVal::Actor(a)) => Prop::Actor {
            identity: a.id.clone(),
            name: a.name.clone(),
            hue: a.hue,
            picture: a.picture.clone(),
        },
        (Type::Choice { .. }, WireVal::Text(c) | WireVal::Enum(c)) => Prop::Choice(c.clone()),
        (Type::Cases { name }, WireVal::Case { case, fields }) => {
            let described = catalogue().enums.iter().find(|set| &set.name == name)?;
            let shape = described.cases.iter().find(|c| &c.name == case)?;
            Prop::Case {
                case: case.clone(),
                fields: fields
                    .iter()
                    .filter_map(|(field, held)| {
                        let fty = &shape.fields.iter().find(|f| &f.name == field)?.ty;
                        Some((field.clone(), convert_wire_value(held, fty)?))
                    })
                    .collect(),
            }
        }
        (Type::List(inner) | Type::Set(inner), WireVal::List(items)) => Prop::List(
            items
                .iter()
                .filter_map(|item| convert_wire_value(item, inner))
                .collect(),
        ),
        (Type::Map { key, value }, WireVal::Map(entries)) => Prop::Map(
            entries
                .iter()
                .filter_map(|(k, v)| {
                    Some((convert_wire_value(k, key)?, convert_wire_value(v, value)?))
                })
                .collect(),
        ),
        (Type::Action, WireVal::Action(a)) => Prop::Action(a.clone()),
        (Type::RichText, WireVal::Rich(r)) => Prop::Rich(r.clone()),
        (Type::Picture, WireVal::Picture(p)) => Prop::Picture(p.clone()),
        (Type::File, WireVal::File(f)) => Prop::File(f.clone()),
        (Type::Link, WireVal::Link { reference, title }) => Prop::Link {
            reference: reference.clone(),
            title: title.clone(),
        },
        _ => return None,
    })
}

// ── Node & Overlay helpers ──────────────────────────────────────────────────

fn collect_virtual_lists(node: &Node, level: Level, out: &mut Vec<(Level, String)>) {
    if tilo_render_protocol::patch::is_virtual_list(&node.kind) && !node.key.is_empty() {
        out.push((level, node.key.clone()));
    }
    for child in &node.children {
        collect_virtual_lists(child, level, out);
    }
}

fn presented_id<'a>(node: &'a Node, desc: Option<&Description>) -> Option<&'a str> {
    let prop_name = desc
        .and_then(|d| d.semantics.presents.as_deref())
        .unwrap_or("item");
    match node.props.get(prop_name)? {
        WireVal::Ref(r) => Some(r.id.as_str()),
        WireVal::Opt(Some(inner)) => match inner.as_ref() {
            WireVal::Ref(r) => Some(r.id.as_str()),
            _ => None,
        },
        _ => None,
    }
}

fn contains_nav_shell(node: &Node) -> bool {
    component_name(&node.kind) == Some("NavShell") || node.children.iter().any(contains_nav_shell)
}

fn write_node_key(node: &Node, out: &mut String) {
    if !node.key.is_empty() {
        let _ = write!(out, " data-k=\"{}\"", escape(&node.key));
    }
}

fn wire_length_css(val: &WireVal) -> Option<String> {
    match val {
        WireVal::Float(n) if *n > 0.0 => Some(format!("{n:.0}px")),
        WireVal::Int(n) if *n > 0 => Some(format!("{n}px")),
        WireVal::Text(s) => {
            let t = s.trim();
            if let Some(num) = t.strip_suffix("dp") {
                Some(format!("{num}px"))
            } else if t.ends_with("rem") || t.ends_with("px") || t.ends_with('%') {
                Some(t.to_owned())
            } else {
                None
            }
        }
        _ => None,
    }
}

fn write_layout_style(node: &Node, is_col: bool, out: &mut String) {
    let mut css = String::new();
    if let Some(max) = node.props.get("max").and_then(wire_length_css) {
        let _ = write!(css, "max-width:{max};width:100%;margin-inline:auto;");
    }
    if let Some(min) = node.props.get("min").and_then(wire_length_css) {
        let _ = write!(css, "min-width:{min};");
    }
    if let Some(align) = node.props.get("align").and_then(wire_text) {
        let v = match align {
            "start" => "flex-start",
            "center" => "center",
            "end" => "flex-end",
            "stretch" => "stretch",
            _ => "",
        };
        if !v.is_empty() {
            let _ = write!(css, "align-items:{v};");
        }
    }
    if let Some(dist) = node.props.get("distribute").and_then(wire_text) {
        let v = match dist {
            "start" => "flex-start",
            "center" => "center",
            "end" => "flex-end",
            "between" => "space-between",
            _ => "",
        };
        if !v.is_empty() {
            let _ = write!(css, "justify-content:{v};");
        }
    }
    if let Some(pad) = node.props.get("padding").and_then(wire_text) {
        let px = match pad {
            "tight" => "6px",
            "related" => "10px",
            "group" => "16px",
            "section" => "24px",
            _ => "",
        };
        if !px.is_empty() {
            let _ = write!(css, "padding:{px};");
        }
    }
    if let Some(gap) = node.props.get("gap").and_then(wire_text) {
        let px = match gap {
            "none" => "0",
            "tight" => "6px",
            "related" => "10px",
            "group" => "14px",
            "section" => "22px",
            _ => "",
        };
        if !px.is_empty() {
            let _ = write!(css, "gap:{px};");
        }
    }
    if !is_col && node.props.get("wrap").and_then(wire_bool) == Some(true) {
        css.push_str("flex-wrap:wrap;");
    }
    if node.props.get("fill").is_some() {
        if is_col {
            css.push_str("flex:1 1 0%;");
        } else {
            css.push_str("flex:1 1 0%;width:100%;");
        }
    }
    if !css.is_empty() {
        let _ = write!(out, " style=\"{css}\"");
    }
}

fn write_node_event(node: &Node, desc: Option<&Description>, event_name: &str, out: &mut String) {
    if node.events.contains_key(event_name) {
        let _ = write!(
            out,
            " data-a=\"fire\" data-ev=\"{}\" data-k=\"{}\"",
            escape(event_name),
            escape(&node.key)
        );
    } else if event_name == "activate"
        && let Some(res_id) = presented_id(node, desc)
    {
        let _ = write!(
            out,
            " data-a=\"open\" data-open=\"{}\" data-k=\"{}\"",
            escape(res_id),
            escape(&node.key)
        );
    }
}

fn wire_text(v: &WireVal) -> Option<&str> {
    match v {
        WireVal::Text(s) | WireVal::Enum(s) => Some(s.as_str()),
        WireVal::Opt(Some(inner)) => wire_text(inner),
        _ => None,
    }
}

fn wire_bool(v: &WireVal) -> Option<bool> {
    match v {
        WireVal::Bool(b) => Some(*b),
        WireVal::Opt(Some(inner)) => wire_bool(inner),
        _ => None,
    }
}

fn wire_int(v: &WireVal) -> Option<i64> {
    match v {
        WireVal::Int(i) => Some(*i),
        WireVal::Opt(Some(inner)) => wire_int(inner),
        _ => None,
    }
}

fn wire_float(v: &WireVal) -> Option<f64> {
    match v {
        WireVal::Float(f) => Some(*f),
        WireVal::Int(i) => Some(*i as f64),
        WireVal::Opt(Some(inner)) => wire_float(inner),
        _ => None,
    }
}

fn wire_display(v: &WireVal) -> String {
    match v {
        WireVal::Text(s) | WireVal::Enum(s) => s.clone(),
        WireVal::Int(i) => i.to_string(),
        WireVal::Float(f) => f.to_string(),
        WireVal::Bool(b) => b.to_string(),
        WireVal::Actor(a) => a.name.clone(),
        WireVal::Ref(r) => r.id.clone(),
        WireVal::Opt(Some(inner)) => wire_display(inner),
        _ => String::new(),
    }
}

fn render_ask_overlay(ask: &Ask, out: &mut String) {
    out.push_str("<div class=\"w-modal-backdrop\"><div class=\"w-modal\" role=\"alertdialog\" aria-modal=\"true\">");
    let _ = write!(
        out,
        "<h2 class=\"w-modal-title\">Allow {}?</h2>",
        escape(&ask.action)
    );
    let _ = write!(
        out,
        "<p class=\"w-modal-desc\">Requested by {}</p>",
        escape(&ask.invoker)
    );
    out.push_str(
        "<div class=\"w-modal-actions\">\
         <button type=\"button\" class=\"w-btn secondary\" data-a=\"answer\" data-val=\"decline\">Decline</button>\
         <button type=\"button\" class=\"w-btn secondary\" data-a=\"answer\" data-val=\"always\">Always allow</button>\
         <button type=\"button\" class=\"w-btn primary\" data-a=\"answer\" data-val=\"allow\">Allow</button>\
         </div></div></div>",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_described_component_has_native_and_web_renderer() {
        let reg = components();
        let entries = reg.entries();
        assert!(!entries.is_empty(), "registry must not be empty");
        let missing_web: Vec<&str> = entries
            .iter()
            .filter(|e| !e.supports(RenderTarget::Web))
            .map(|e| e.name)
            .collect();
        assert!(
            missing_web.is_empty(),
            "{} described components are missing `impl WebRender`:\n{}",
            missing_web.len(),
            missing_web.join(", ")
        );
        assert!(
            entries.iter().all(|e| e.supports(RenderTarget::Native)),
            "every described component supports Native"
        );
    }

    #[test]
    fn android_extensibility_pipeline_renders_typed_platform_nodes() {
        let reg = components();
        for name in ["Button", "Text", "Card", "Toggle", "NavShell"] {
            let entry = reg.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(
                entry.supports(RenderTarget::Android),
                "{name} must support RenderTarget::Android"
            );
        }

        let mut win = WebWindow::new((1280, 800), Theme::dark());
        let mut node = Node::empty("ui.Button", "btn-save");
        node.props
            .insert("label".to_owned(), WireVal::Text("Save".to_owned()));
        node.props
            .insert("role".to_owned(), WireVal::Text("primary".to_owned()));
        node.events.insert(
            "press".to_owned(),
            tilo_render_protocol::patch::Event::default(),
        );
        win.apply(ToUi::Open {
            level: Level::Root,
            target: tilo_render_protocol::patch::ResourceRef {
                id: "r1".to_owned(),
                ty: "Root".to_owned(),
            },
            tree: node,
            front: None,
            capture_protected: false,
        });

        let html = win.render();
        assert!(html.contains("class=\"w-btn primary\""), "web HTML: {html}");
        assert!(html.contains("Save"), "web HTML: {html}");

        let android = win.render_android().expect("android root");
        assert_eq!(android.kind, "tilo.android.Button");
        assert_eq!(android.key, "btn-save");
        assert!(android.events.contains(&"press".to_owned()));
    }
}
