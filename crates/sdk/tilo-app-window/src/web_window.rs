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

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use tilo_render_protocol::patch::{
    Ask, Form, Level, Node, NoticeKind, RowChange, ToApp, ToUi, Value as WireVal, Words,
};
use tilo_ui_base::component::{
    Bound, BoundValue, Description, Event, PlatformHost, PlatformNode, PlatformRenderCtx,
    RenderTarget, Source, Type, Value as Prop, WebHost, WebRenderCtx,
};
use tilo_ui_base::page_css::{WEB_COMPONENTS_CSS, escape, theme_css};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::Rhythm;

use crate::adapter::{catalogue, component_name, components};

/// An active notice banner queued by `ToUi::Notice`.
#[derive(Clone, Debug)]
pub struct ActiveNotice {
    pub message: String,
    pub kind: NoticeKind,
    pub undo: bool,
}

/// A transcript supplies the calendar day once, above its messages.
#[derive(Clone, Copy)]
enum ItemContext {
    Standalone,
    Message {
        at: tilo_ui_base::format::DateTime,
        grouped: bool,
    },
}

/// A paged window of rows held for one `VirtualList` / `DataTable` / `Board`.
#[derive(Clone, Debug, Default)]
struct RowWindow {
    start: u32,
    total: u32,
    rows: Vec<Node>,
}

impl RowWindow {
    /// A range reply orders all requested keys but only sends rows missing
    /// from the previous range. Move the overlap into its new position.
    fn replace(&mut self, start: u32, total: u32, keys: &[String], rows: Vec<Node>) {
        self.start = start;
        self.total = total;
        if keys.len() <= rows.len() {
            self.rows = rows;
            return;
        }
        let mut available: HashMap<_, _> = self
            .rows
            .drain(..)
            .chain(rows)
            .map(|row| (row.key.clone(), row))
            .collect();
        self.rows
            .extend(keys.iter().filter_map(|key| available.remove(key)));
    }
}

/// Unified multi-platform window state for Web and Android/mobile targets over
/// `tilo_render_protocol::patch::ToUi`.
pub struct WebWindow {
    root: Option<Node>,
    root_target: Option<tilo_render_protocol::patch::ResourceRef>,
    detail: Option<Node>,
    detail_target: Option<tilo_render_protocol::patch::ResourceRef>,
    bound: HashMap<(Level, String), WireVal>,
    rows: HashMap<(Level, String), RowWindow>,
    dirty_lists: BTreeSet<(Level, String)>,
    active_form: Option<Form>,
    active_ask: Option<Ask>,
    notice: Option<ActiveNotice>,
    open_menus: BTreeSet<String>,
    viewport: (u32, u32),
    theme: Theme,
    viewer_id: Option<String>,
    nav_selected_stack: RefCell<Vec<Option<String>>>,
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
            dirty_lists: BTreeSet::new(),
            active_form: None,
            active_ask: None,
            notice: None,
            open_menus: BTreeSet::new(),
            viewport,
            theme,
            viewer_id: None,
            nav_selected_stack: RefCell::new(Vec::new()),
        }
    }

    /// Record the signed-in viewer's member id so message items can distinguish the viewer's own
    /// messages (`data-mine="1"`) from other workspace members and agents.
    pub fn set_viewer_id(&mut self, viewer_id: Option<&str>) {
        self.viewer_id = viewer_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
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

    /// Root and detail each occupy the page when shown. Their nested views
    /// inherit this offer until assigned a more specific container.
    #[must_use]
    pub fn viewport_space(&self, level: Level) -> ToApp {
        let rem = ui::widget::arrange::rem_of(&self.theme);
        ToApp::Space {
            level,
            key: String::new(),
            width: tilo_ui_base::num::f32_of_u32(self.viewport.0) / rem,
            height: tilo_ui_base::num::f32_of_u32(self.viewport.1) / rem,
            rem,
        }
    }

    /// Toggle an ephemeral popup/menu keyed by `key`.
    pub fn toggle_menu(&mut self, key: &str) {
        if !self.open_menus.remove(key) {
            self.open_menus.clear();
            self.open_menus.insert(key.to_owned());
        }
    }

    /// Open an ephemeral popup/menu keyed by `key` (used by right-click context menus so
    /// right-clicking an item always opens/repositions its menu rather than toggling it shut).
    pub fn open_menu(&mut self, key: &str) {
        self.open_menus.clear();
        if !key.is_empty() {
            self.open_menus.insert(key.to_owned());
        }
    }

    /// Close all open popups/menus.
    pub fn close_menus(&mut self) {
        self.open_menus.clear();
    }

    pub fn clear_notices(&mut self) {
        self.notice = None;
    }

    /// The window has one notice slot, at index zero.
    pub fn dismiss_notice(&mut self, index: Option<usize>) {
        if index.is_none_or(|i| i == 0) {
            self.clear_notices();
        }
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

    /// Native HTML pickers return only the edited part. A change handler
    /// takes an instant, while a plain date binding takes the civil day.
    #[must_use]
    pub fn picker_value(&self, level: Level, node: &Node, text: &str) -> Option<String> {
        match node.kind.as_str() {
            "ui.DateField" | "ui.DatePicker" if node.events.contains_key("change") => {
                let day = jiff::civil::Date::strptime("%Y-%m-%d", text).ok()?;
                tilo_ui_base::clock::instant_of(day.to_datetime(jiff::civil::Time::MIN))
                    .map(|at| format!("{at:.0}"))
            }
            "ui.TimeField" => {
                let time = jiff::civil::Time::strptime("%H:%M", text).ok()?;
                let held = self
                    .bound_value(level, &node.key)
                    .map(wire_display)
                    .unwrap_or_default();
                let value = ui::widget::date_field::with_time(&held, Some(time));
                // A skipped hour must never turn a time edit into a date.
                ui::widget::date_field::time_in(Some(&value)).map(|_| value)
            }
            _ => Some(text.to_owned()),
        }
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

    /// Resolve a tree's own selection event against its current row. A row
    /// removed or replaced since the last render cannot supply an arbitrary ID.
    #[must_use]
    pub fn tree_selection(&self, tree_key: &str, row_key: &str) -> Option<(Level, WireVal)> {
        let (level, tree) = self.find_node(tree_key)?;
        let row = match self.rows.get(&(level, tree.key.clone())) {
            Some(rows) => rows.rows.iter().find_map(|row| row.find(row_key))?,
            None => tree.find(row_key)?,
        };
        tree_choice(tree, row).map(|item| (level, WireVal::Ref(item.clone())))
    }

    /// The browser names a tab by its view key. Resolve its resource only
    /// from the current strip, including when another window has the same title.
    #[must_use]
    pub fn tab_item(strip: &Node, key: &str) -> Option<WireVal> {
        let tabs = crate::adapter::part_components(strip, catalogue().get("TabStrip")?, "tabs");
        let tab = tabs
            .into_iter()
            .map(unwrap_single_fragment)
            .find(|tab| tab.key == key && component_name(&tab.kind) == Some("TabItem"))?;
        Self::item_ref(tab)
    }

    fn item_ref(row: &Node) -> Option<WireVal> {
        let item = match row.props.get("item")? {
            WireVal::Opt(Some(inner)) => inner.as_ref(),
            value => value,
        };
        let WireVal::Ref(_) = item else { return None };
        Some(item.clone())
    }

    /// A list opens the resource in its current row. Only accept the row key from
    /// the browser, never a resource id or the item of a list nested in that row.
    #[must_use]
    pub fn list_item(
        &self,
        list_key: &str,
        row_key: &str,
        event: &str,
    ) -> Option<(Level, WireVal)> {
        let (level, list) = self.find_node(list_key)?;
        if !matches!(event, "opened" | "activate")
            || component_name(&list.kind) != Some("VirtualList")
            || !list.events.contains_key(event)
        {
            return None;
        }
        let matches =
            |row: &&Node| row.key == row_key && component_name(&row.kind) == Some("ListItem");
        let row = if let Some(window) = self.rows.get(&(level, list.key.clone())) {
            window
                .rows
                .iter()
                .map(unwrap_single_fragment)
                .find(matches)?
        } else {
            let rows =
                crate::adapter::part_components(list, catalogue().get("VirtualList")?, "rows");
            rows.into_iter().map(unwrap_single_fragment).find(matches)?
        };
        Some((level, Self::item_ref(row)?))
    }

    /// Both the moved item and the slot it replaces must still belong to
    /// this run. Resolve the resource and index from the live tree on release.
    #[must_use]
    pub fn run_drop(&self, key: &str, source: &str, slot: &str) -> Option<(Level, WireVal)> {
        let (level, run) = self.find_node(key)?;
        if run.kind != "ui.DragRun" || !run.events.contains_key("drop") || source == slot {
            return None;
        }
        let items = crate::adapter::part_components(run, catalogue().get("DragRun")?, "items");
        let moved = items
            .iter()
            .find(|item| item.key == source && item.kind == "ui.DragItem")?;
        let at = items
            .iter()
            .position(|item| item.key == slot && item.kind == "ui.DragItem")?;
        Some((
            level,
            WireVal::List(vec![
                Self::item_ref(moved)?,
                WireVal::Int(i64::try_from(at).ok()?),
            ]),
        ))
    }

    /// Resolve a board move against one live board, including the card
    /// immediately after the insertion point. Never accept a resource or
    /// numerical index from the browser. An empty slot means append.
    #[must_use]
    pub fn board_drop(
        &self,
        board: &str,
        key: &str,
        source: &str,
        slot: &str,
    ) -> Option<(Level, WireVal)> {
        use crate::adapter::part_components;
        let (level, board) = self.find_node(board)?;
        if board.kind != "ui.Board" || source.is_empty() || source == slot {
            return None;
        }
        let lists = part_components(board, catalogue().get("Board")?, "lists");
        let desc = catalogue().get("BoardList")?;
        let mut moved = None;
        let mut destination = None;
        for list in lists {
            if list.kind != "ui.BoardList" {
                continue;
            }
            let cards = part_components(list, desc, "cards");
            if let Some(card) = cards
                .iter()
                .find(|card| card.kind == "ui.BoardCard" && card.key == source)
            {
                moved = Self::item_ref(card);
            }
            if list.key == key && list.events.contains_key("drop") {
                let mut others = cards
                    .iter()
                    .filter(|card| card.kind == "ui.BoardCard" && card.key != source);
                let at = if slot.is_empty() {
                    others.count()
                } else {
                    others.position(|card| card.key == slot)?
                };
                destination = Some(Some(WireVal::Int(i64::try_from(at).ok()?)));
            } else if slot == key
                && cards.iter().any(|card| {
                    card.kind == "ui.BoardCard"
                        && card.key == key
                        && card.events.contains_key("drop")
                })
            {
                destination = Some(None);
            }
        }
        let moved = moved?;
        Some((
            level,
            match destination? {
                Some(at) => WireVal::List(vec![moved, at]),
                None => moved,
            },
        ))
    }

    /// Apply one protocol message from the app instance.
    #[allow(
        clippy::too_many_lines,
        reason = "dispatches every ToUi protocol message variant"
    )]
    pub fn apply(&mut self, msg: ToUi) {
        match msg {
            ToUi::Open {
                level,
                target,
                tree,
                ..
            } => {
                if self.target_for(level) != Some(&target) {
                    self.bound.retain(|(lvl, _), _| *lvl != level);
                }
                self.rows.retain(|(lvl, _), _| *lvl != level);
                self.dirty_lists.retain(|(lvl, _)| *lvl != level);
                match level {
                    Level::Root => {
                        self.root = Some(tree);
                        self.root_target = Some(target);
                    }
                    Level::Detail => {
                        self.detail = Some(tree);
                        self.detail_target = Some(target);
                    }
                }
            }
            ToUi::Close => {
                self.detail = None;
                self.detail_target = None;
                self.bound.retain(|(lvl, _), _| *lvl != Level::Detail);
                self.rows.retain(|(lvl, _), _| *lvl != Level::Detail);
                self.dirty_lists.retain(|(lvl, _)| *lvl != Level::Detail);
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
                level,
                list,
                len,
                start,
                keys,
                rows,
            } => {
                self.rows
                    .entry((level, list))
                    .or_default()
                    .replace(start, len, &keys, rows);
            }
            ToUi::RowsChanged {
                level,
                list,
                changes,
                ..
            } => {
                let mut needs_refetch = false;
                let window = self.rows.entry((level, list.clone())).or_default();
                for change in changes {
                    match change {
                        RowChange::Reset => {
                            window.start = 0;
                            window.total = 0;
                            window.rows.clear();
                            needs_refetch = true;
                        }
                        RowChange::Removed { index } => {
                            window.total = window.total.saturating_sub(1);
                            if index >= window.start {
                                let local = (index.saturating_sub(window.start)) as usize;
                                if local < window.rows.len() {
                                    window.rows.remove(local);
                                }
                            } else {
                                needs_refetch = true;
                            }
                        }
                        RowChange::Moved { from, to } => {
                            if from >= window.start && to >= window.start {
                                let f = (from.saturating_sub(window.start)) as usize;
                                if f < window.rows.len() {
                                    let row = window.rows.remove(f);
                                    let t = ((to.saturating_sub(window.start)) as usize)
                                        .min(window.rows.len());
                                    window.rows.insert(t, row);
                                }
                            } else {
                                needs_refetch = true;
                            }
                        }
                        RowChange::Changed { row } => {
                            if let Some(slot) = window.rows.iter_mut().find(|r| r.key == row.key) {
                                *slot = *row;
                            } else {
                                window.rows.push(*row);
                            }
                        }
                        RowChange::Inserted { .. } => {
                            window.total = window.total.saturating_add(1);
                            needs_refetch = true;
                        }
                    }
                }
                if needs_refetch {
                    self.dirty_lists.insert((level, list));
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
                loop {
                    let before = msg;
                    for prefix in [
                        "Error:",
                        "the action failed and was rolled back:",
                        "trap:",
                        "abort:",
                    ] {
                        if let Some(rest) = msg.strip_prefix(prefix) {
                            msg = rest.trim();
                        }
                    }
                    if msg == before {
                        break;
                    }
                }
                if msg.starts_with("engine pending") || msg.starts_with("file choose pending") {
                    return;
                }
                // The latest message owns the window's one action. Empty
                // words withdraw it, including any previous Undo button.
                self.notice = (!msg.is_empty()).then(|| ActiveNotice {
                    message: msg.to_owned(),
                    kind,
                    undo,
                });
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
        for ((level, _), window) in &self.rows {
            for row in &window.rows {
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
        self.virtual_list_specs()
            .into_iter()
            .map(|(level, key, _)| (level, key))
            .collect()
    }

    /// Return all virtual lists in the active trees as `(level, key, follow_end)`.
    #[must_use]
    pub fn virtual_list_specs(&self) -> Vec<(Level, String, bool)> {
        let mut out = Vec::new();
        for (level, tree) in [(Level::Root, &self.root), (Level::Detail, &self.detail)] {
            if let Some(node) = tree {
                collect_virtual_lists(node, level, &mut out);
            }
        }
        out
    }

    /// Active paged window `(start, rendered_count, total_len)` for a virtual list.
    #[must_use]
    pub fn row_window(&self, level: Level, list: &str) -> Option<(u32, u32, u32)> {
        let window = self.rows.get(&(level, list.to_owned()))?;
        let count = u32::try_from(window.rows.len()).unwrap_or(u32::MAX);
        Some((
            window.start,
            count,
            window.total.max(window.start.saturating_add(count)),
        ))
    }

    /// Drain virtual lists that received `Inserted` or `Reset` row changes and need a fresh row range.
    pub fn take_dirty_lists(&mut self) -> Vec<(Level, String)> {
        std::mem::take(&mut self.dirty_lists).into_iter().collect()
    }

    /// Forget the controls of lists removed by a patch. Their keys no
    /// longer address a row or its media, even if the page stays open.
    pub fn retain_active_rows(&mut self, active: &BTreeSet<(Level, String)>) {
        self.rows.retain(|key, _| active.contains(key));
    }

    /// Clear cached virtual list rows before an authoritative store refresh/forget re-fetches them.
    pub fn clear_rows(&mut self) {
        self.rows.clear();
        self.dirty_lists.clear();
    }

    /// Only the outer shell hands its content to the next view. A shell
    /// inside a card or the detail itself keeps its own title and tools.
    fn content_detail(&self, level: Level, node: &Node) -> Option<&Node> {
        let detail = self.detail.as_ref()?;
        (level == Level::Root
            && component_name(&node.kind) == Some("NavShell")
            && std::ptr::eq(window_navigation(self.root.as_ref()?)?, node))
        .then_some(detail)
    }

    /// A plain library pushes its detail onto the same navigation stack.
    /// Keep split views, custom toolbars and embedded shells independent.
    fn library_for_detail(&self) -> Option<&Node> {
        if self.root_target == self.detail_target {
            return None;
        }
        let root = unwrap_single_fragment(self.root.as_ref()?);
        let detail = unwrap_single_fragment(self.detail.as_ref()?);
        if component_name(&root.kind) != Some("NavShell")
            || component_name(&detail.kind) != Some("NavShell")
            || !root.children.iter().all(|child| {
                matches!(child.kind.as_str(), "part" | "slot")
                    && (child.children.is_empty()
                        || match child.props.get("name").and_then(wire_text) {
                            Some("content" | "menu") => true,
                            Some("actions") => child
                                .children
                                .iter()
                                .all(|action| component_name(&action.kind) == Some("Button")),
                            _ => false,
                        })
            })
        {
            return None;
        }
        Some(root)
    }

    /// Render the entire window to semantic HTML using the unified `crates/ui/*` component registry.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::with_capacity(4096);
        let theme_mode = if self.theme.document.is_dark() {
            "dark"
        } else {
            "light"
        };
        let _ = write!(out, "<div class=\"w-root\" data-theme=\"{theme_mode}\">");
        // Opening the window's own view as a detail presents the same navigation
        // twice. Render that detail once, preserving its live actions and bindings.
        let root_nav = self.root.as_ref().and_then(window_navigation);
        let repeated = self.root_target == self.detail_target
            && root_nav.is_some_and(|root| {
                !root.key.is_empty()
                    && self
                        .detail
                        .as_ref()
                        .and_then(window_navigation)
                        .is_some_and(|detail| detail.key == root.key)
            });
        if let Some(root) = self.root.as_ref()
            && (self.detail.is_none()
                || (root_nav.is_some() && !repeated && self.library_for_detail().is_none()))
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
        if let Some(notice) = &self.notice {
            out.push_str("<div class=\"w-notices\" aria-live=\"polite\">");
            let kind_cls = match notice.kind {
                NoticeKind::Error => " kind-error",
                NoticeKind::Warning => " kind-warning",
                NoticeKind::Success => " kind-success",
                NoticeKind::Info => " kind-info",
            };
            let _ = write!(
                out,
                "<div class=\"w-notice{kind_cls}\" role=\"status\"><span class=\"w-notice-msg\">{}</span><div class=\"w-notice-actions\">",
                escape(&notice.message)
            );
            if notice.undo {
                let _ = write!(
                    out,
                    "<button type=\"button\" class=\"w-btn plain small w-notice-undo\" data-a=\"undo\">{}</button>",
                    escape(&crate::i18n::t("tilolang-undo"))
                );
            }
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-notice-dismiss\" aria-label=\"{}\" \
                 data-dismiss-notice=\"0\" data-a=\"dismiss_notice\" data-val=\"0\">{}</button></div></div>",
                escape(&crate::i18n::t("tilolang-dismiss-notice")),
                tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::X)
            );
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

    /// A primary can lead to the draft for its own published action. Only the
    /// control key crosses into HTML. Enter still runs the entire submit event.
    fn quick_entry_key<'a>(&'a self, level: Level, name: &str, node: &'a Node) -> Option<&'a str> {
        if name != "Button" && name != "TextInput" {
            return None;
        }
        let shortcut = node
            .props
            .get("key")
            .and_then(wire_text)
            .filter(|s| !s.trim().is_empty())?;
        let entry = |field: &Node| {
            field.props.get("entry").and_then(wire_bool) == Some(true)
                && field.props.get("key").and_then(wire_text) == Some(shortcut)
        };
        if name == "TextInput" {
            return (entry(node)
                && !node.key.is_empty()
                && node
                    .binding
                    .as_ref()
                    .is_some_and(|binding| binding.field.is_none())
                && node
                    .events
                    .get("submit")
                    .is_some_and(|event| event.invokes.is_some()))
            .then_some(node.key.as_str());
        }
        if node.props.get("role").and_then(wire_text) != Some("primary") {
            return None;
        }
        let press = node.events.get("press")?.invokes.as_ref()?;
        if press.whole || press.resource.is_empty() || press.action.is_empty() {
            return None;
        }
        let page = match level {
            Level::Root => self.root.as_ref()?,
            Level::Detail => self.detail.as_ref()?,
        };
        let mut fields = page.of_kind("ui.TextInput").into_iter().filter(|field| {
            entry(field)
                && field
                    .events
                    .get("submit")
                    .and_then(|event| event.invokes.as_ref())
                    .is_some_and(|call| {
                        call.resource == press.resource
                            && call.action == press.action
                            && call.key == press.key
                    })
        });
        let field = fields.next()?;
        // Never pick a recipient by traversal order or fire an empty creation
        // when a paired entry is ambiguous or cannot take input.
        Some(if fields.next().is_none() {
            field.key.as_str()
        } else {
            ""
        })
    }

    // A loop is transparent, but a view call with a minimum width is a
    // flex item. Keep its share and its bounds even through nested loops.
    fn render_row_item(&self, level: Level, node: &Node, out: &mut String) {
        if node.kind != "fragment" {
            self.render_node(level, node, out);
            return;
        }
        if let Some(min) = layout_length(node, "min") {
            let _ = write!(
                out,
                r#"<div class="w-row-item" style="min-width:min(100%,{min});"#
            );
            if let Some(max) = layout_length(node, "max") {
                let _ = write!(out, "max-width:{max};");
            }
            if let Some(weight) = fill_weight(node) {
                let _ = write!(out, "flex:{weight} 1 0%;");
            }
            out.push_str(r#"">"#);
            self.render_node(level, node, out);
            out.push_str("</div>");
        } else {
            for child in &node.children {
                self.render_row_item(level, child, out);
            }
        }
    }

    /// Render a single [`Node`]: dispatches every `ui.<Name>` component to its co-located
    /// `impl WebRender for W` in `crates/ui/*`, and handles layout primitives & part-only items.
    #[allow(
        clippy::too_many_lines,
        reason = "dispatches components and layout primitives to semantic HTML"
    )]
    pub(crate) fn render_node(&self, level: Level, node: &Node, out: &mut String) {
        if let Some(name) = component_name(&node.kind) {
            if let Some(desc) = catalogue().get(name) {
                // Attached overlays (ContextMenu, SwipeActions) attach to their parent control
                // and only open on demand — never render inline in normal flow. HoverToolbar
                // renders as a hover-revealed trailing toolbar.
                if desc.semantics.attaches && name != "HoverToolbar" {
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
                // Part-only components (e.g. ui.NavItem, ui.NavSection, ui.Property,
                // ui.Fact, ui.MenuItem) or incomplete props return Ok(false)/Err and fall through.
                let pushed_nav = name == "NavList";
                if pushed_nav {
                    let sel = node
                        .props
                        .get("selected")
                        .and_then(wire_text)
                        .map(str::to_owned);
                    self.nav_selected_stack.borrow_mut().push(sel);
                }
                let start = out.len();
                let rendered = matches!(
                    components().render_web(name, &mut source, &mut ctx, out),
                    Ok(true)
                );
                if pushed_nav {
                    self.nav_selected_stack.borrow_mut().pop();
                }
                if rendered {
                    if let Some(key) = self.quick_entry_key(level, name, node) {
                        let page = match level {
                            Level::Root => "root",
                            Level::Detail => "detail",
                        };
                        inject_root_attr(
                            out,
                            start,
                            &format!(r#"data-entry-key="{page}:{}""#, escape(key)),
                        );
                    }
                    if node.events.contains_key("drop") {
                        inject_root_attr(out, start, "data-drop-files=\"1\"");
                    }
                    match name {
                        "CodeEditor" | "CodeBlock" => {
                            inject_root_attr(out, start, "data-tilo-component=\"code-block\"");
                        }
                        "CallTile" => {
                            inject_root_attr(out, start, "data-tilo-component=\"voice-stage\"");
                        }
                        "Reading" | "BlockEditor" => {
                            annotate_code_blocks(out, start);
                        }
                        _ => {}
                    }
                    return;
                }
            }
            self.render_part_component(level, name, node, None, out);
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
            "form" => {
                out.push_str(r#"<div class="w-form""#);
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "field" => {
                // A field may hold several controls (for example a date and
                // a time) or a read-only value. Name the group once.
                let label = crate::date::shown(node, "label").unwrap_or_default();
                out.push_str(r#"<div class="w-form-field""#);
                write_node_key(node, out);
                if label.is_empty() {
                    out.push('>');
                } else {
                    let label = escape(&label);
                    let _ = write!(
                        out,
                        r#" role="group" aria-label="{label}"><span class="w-field-label" aria-hidden="true">{label}</span>"#
                    );
                }
                out.push_str(r#"<div class="w-field-content">"#);
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                for (key, tone) in [("help", ""), ("error", " tone-danger")] {
                    if let Some(words) = crate::date::shown(node, key).filter(|s| !s.is_empty()) {
                        let _ = write!(
                            out,
                            r#"<span class="w-field-msg{tone}">{}</span>"#,
                            escape(&words)
                        );
                    }
                }
                out.push_str("</div></div>");
            }
            "layer" | "layers" | "overlay" | "zstack" => {
                // Attached commands belong to the layer, not to any one
                // painted child (a shortcut also has a running mark).
                let menu = node.children.iter().find(|child| {
                    component_name(&child.kind) == Some("ContextMenu") && !child.children.is_empty()
                });
                out.push_str("<div class=\"w-layer\"");
                write_node_key(node, out);
                if let Some(ratio) = node.props.get("aspect").and_then(wire_float)
                    && ratio.is_finite()
                    && ratio > 0.0
                {
                    let _ = write!(
                        out,
                        r#" style="aspect-ratio:{ratio};width:100%;height:auto;flex:none""#
                    );
                }
                if let Some(menu) = menu {
                    let _ = write!(out, r#" data-ctx-menu="{}""#, escape(&menu.key));
                }
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                if let Some(menu) = menu
                    && self.open_menus.contains(&menu.key)
                {
                    self.render_menu_popup(level, menu, node_menu_children(menu), out);
                }
                out.push_str("</div>");
            }
            "column" | "vstack" | "stack" | "group" => {
                out.push_str("<div class=\"w-col\"");
                if let Some(label) = preview_group_label(node) {
                    let _ = write!(out, r#" role="group" aria-label="{}""#, escape(label));
                }
                write_node_key(node, out);
                if let Some(at) = node.props.get("at").and_then(wire_text) {
                    let _ = write!(out, " data-at=\"{}\"", escape(at));
                }
                write_layout_style(node, true, &self.theme, out);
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
                write_layout_style(node, false, &self.theme, out);
                out.push('>');
                for child in &node.children {
                    self.render_row_item(level, child, out);
                }
                out.push_str("</div>");
            }
            "page" | "grid" => {
                if node.kind == "page" {
                    out.push_str("<div class=\"w-page\" data-layout-page");
                    for flag in ["full", "fill"] {
                        if node.props.get(flag).and_then(wire_bool) == Some(true) {
                            let _ = write!(out, " data-{flag}");
                        }
                    }
                } else {
                    out.push_str("<div class=\"w-grid\"");
                    let mut style = String::new();
                    if let Some(count) = node.props.get("columns").and_then(wire_float)
                        && count.is_finite()
                        && count >= 1.0
                    {
                        let count = count as u16;
                        let _ = write!(
                            style,
                            "grid-template-columns:repeat({count},minmax(0,1fr));"
                        );
                    } else if let Some(min) = layout_length(node, "min") {
                        let _ = write!(style, "--grid-min:{min};");
                    }
                    write_spacing(node, "gap", &self.theme, &mut style);
                    if !style.is_empty() {
                        let _ = write!(out, " style=\"{style}\"");
                    }
                }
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
                let ratio = match node.props.get("ratio") {
                    Some(WireVal::Float(r)) if r.is_finite() => r.clamp(0.15, 0.85),
                    _ => 0.4,
                };
                let stack = matches!(
                    node.props.get("collapse").and_then(wire_text),
                    None | Some("stack")
                );
                if stack {
                    out.push_str(" data-stack");
                }
                let primary = ratio * 100.0;
                let secondary = 100.0 - primary;
                let _ = write!(
                    out,
                    " style=\"--primary:{primary:.2};--secondary:{secondary:.2}\""
                );
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "primary" | "secondary" => {
                let primary = node.kind == "primary";
                let min = layout_length(node, "min")
                    .unwrap_or_else(|| if primary { "16rem" } else { "20rem" }.to_owned());
                out.push_str("<div class=\"w-box\"");
                write_node_key(node, out);
                let _ = write!(
                    out,
                    " style=\"--pane-min:{min};--share:var(--{})\">",
                    node.kind
                );
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
            "scroll" => {
                let across = node.props.get("axis").and_then(wire_text) == Some("horizontal");
                let class = if across && node.props.contains_key("fill") {
                    "w-scroll across fill"
                } else if across {
                    "w-scroll across"
                } else {
                    "w-scroll"
                };
                let _ = write!(out, r#"<div class="{class}""#);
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
                let title = node
                    .props
                    .get("title")
                    .or_else(|| node.props.get("label"))
                    .or_else(|| node.props.get("app"))
                    .and_then(wire_text)
                    .unwrap_or("");
                let target_ref = node
                    .props
                    .get("target")
                    .or_else(|| node.props.get("ref"))
                    .or_else(|| node.props.get("resource"))
                    .map(wire_display)
                    .filter(|s| !s.is_empty());
                let editable = node
                    .props
                    .get("editable")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let _ = write!(
                    out,
                    "<div class=\"w-embed-view\" data-state=\"{}\"",
                    escape(state)
                );
                if let Some(ref target) = target_ref {
                    let _ = write!(out, " data-embed-target=\"{}\"", escape(target));
                }
                write_node_key(node, out);
                out.push('>');
                if !title.is_empty()
                    || target_ref.is_some()
                    || editable
                    || node.events.contains_key("edit")
                    || node.events.contains_key("save")
                {
                    out.push_str("<div class=\"w-embed-view-head\">");
                    let _ = write!(
                        out,
                        "<span class=\"w-embed-view-title\">{}</span><div class=\"w-embed-view-actions\">",
                        escape(if title.is_empty() {
                            "Embedded view"
                        } else {
                            title
                        })
                    );
                    if let Some(ref target) = target_ref {
                        let _ = write!(
                            out,
                            "<button type=\"button\" class=\"w-btn plain small\" data-split-open=\"{}\" data-stop-prop=\"true\" aria-label=\"Split beside\" title=\"Split beside\">{}<span>Split</span></button>",
                            escape(target),
                            tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::PanelRight)
                        );
                    }
                    if editable || node.events.contains_key("edit") {
                        out.push_str("<button type=\"button\" class=\"w-btn plain small\" data-embed-edit=\"1\"");
                        if node.events.contains_key("edit") {
                            write_node_event(node, None, "edit", out);
                        }
                        let _ = write!(
                            out,
                            " data-stop-prop=\"true\" aria-label=\"Edit\">{}<span>Edit</span></button>",
                            tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::Pencil)
                        );
                    }
                    if node.events.contains_key("save") {
                        out.push_str("<button type=\"button\" class=\"w-btn primary small\" data-embed-save=\"1\"");
                        write_node_event(node, None, "save", out);
                        let _ = write!(
                            out,
                            " data-stop-prop=\"true\" aria-label=\"Save\">{}<span>Save</span></button>",
                            tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::Save)
                        );
                    }
                    out.push_str("</div></div>");
                }
                out.push_str("<div class=\"w-embed-view-body\">");
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div></div>");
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

    // A section or a loop may stand between a place and the list that
    // owns its selection. Keep that context until we reach the place.
    fn render_nav_entry(&self, level: Level, list: &Node, child: &Node, out: &mut String) {
        if let Some(name @ ("NavItem" | "NavSection")) = component_name(&child.kind) {
            self.render_part_component(level, name, child, Some(list), out);
        } else if matches!(child.kind.as_str(), "fragment" | "part" | "slot") {
            for entry in &child.children {
                self.render_nav_entry(level, list, entry, out);
            }
        } else {
            self.render_node(level, child, out);
        }
    }

    /// Render slot/part-only components (`ui.NavItem`, `ui.NavSection`, `ui.MenuItem`, `ui.Property`,
    /// `ui.Fact`, `ui.DataTableRow`, `ui.BoardList`, etc.) that stand inside a parent's part slot.
    fn render_nav_node_refs(
        &self,
        level: Level,
        tree: Option<&Node>,
        children: &[&Node],
        out: &mut String,
    ) {
        let mut flat: Vec<&Node> = Vec::new();
        for child in children {
            collect_nav_nodes(child, &mut flat);
        }
        let known_keys: std::collections::HashSet<&str> = flat
            .iter()
            .filter(|n| component_name(&n.kind) == Some("NavItem"))
            .filter_map(|n| nav_item_key(n))
            .collect();
        let mut by_parent: HashMap<&str, Vec<&Node>> = HashMap::new();
        let mut top: Vec<&Node> = Vec::with_capacity(flat.len());
        let mut all_items: Vec<&Node> = Vec::new();
        for node in flat {
            if component_name(&node.kind) == Some("NavItem") {
                all_items.push(node);
                let key = nav_item_key(node).unwrap_or("");
                let parent = nav_item_parent(node)
                    .filter(|p| !p.is_empty() && *p != key && known_keys.contains(*p));
                if let Some(p) = parent {
                    by_parent.entry(p).or_default().push(node);
                } else {
                    top.push(node);
                }
            } else {
                top.push(node);
            }
        }
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for node in top {
            if component_name(&node.kind) == Some("NavItem") {
                self.render_nav_branch(level, tree, node, &mut by_parent, &mut seen, 0, out);
            } else if let Some(list) = tree {
                self.render_nav_entry(level, list, node, out);
            } else {
                self.render_node(level, node, out);
            }
        }
        for node in all_items {
            let key = nav_item_key(node).unwrap_or("");
            if !key.is_empty() && !seen.contains(key) {
                self.render_nav_branch(level, tree, node, &mut by_parent, &mut seen, 0, out);
            }
        }
    }

    fn render_nav_branch<'a>(
        &self,
        level: Level,
        tree: Option<&Node>,
        node: &'a Node,
        by_parent: &mut HashMap<&'a str, Vec<&'a Node>>,
        seen: &mut std::collections::HashSet<&'a str>,
        depth: usize,
        out: &mut String,
    ) {
        let key = nav_item_key(node).unwrap_or("");
        if !key.is_empty() && !seen.insert(key) {
            return;
        }
        let kids = if key.is_empty() {
            None
        } else {
            by_parent.remove(key).filter(|k| !k.is_empty())
        };
        if let Some(kids) = kids {
            let child_cls = if depth > 0 { " tree-child" } else { "" };
            let _ = write!(
                out,
                "<div class=\"w-nav-tree-group{child_cls}\" data-depth=\"{depth}\" data-tree-depth=\"{depth}\" style=\"--tree-depth:{depth}\">"
            );
            out.push_str("<div class=\"w-nav-tree-row\">");
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-nav-tree-toggle\" data-tree-toggle=\"1\" aria-label=\"Toggle branch\" aria-expanded=\"true\">{}</button>",
                tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::ChevronDown)
            );
            self.render_nav_item_button(level, tree, node, depth, out);
            out.push_str("</div><div class=\"w-nav-tree-children\" role=\"group\">");
            for kid in kids {
                self.render_nav_branch(
                    level,
                    tree,
                    kid,
                    by_parent,
                    seen,
                    depth.saturating_add(1),
                    out,
                );
            }
            out.push_str("</div></div>");
        } else {
            self.render_nav_item_button(level, tree, node, depth, out);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "renders nav item button, tree depth, icon/badge, hover menu button, and popup"
    )]
    fn render_nav_item_button(
        &self,
        level: Level,
        tree: Option<&Node>,
        node: &Node,
        depth: usize,
        out: &mut String,
    ) {
        let nav_key = nav_item_key(node);
        let menu_items = node_menu_children(node);
        let has_menu = !menu_items.is_empty() && !node.key.is_empty();
        let menu_open = has_menu && self.open_menus.contains(&node.key);
        let label = node
            .props
            .get("label")
            .or_else(|| node.props.get("title"))
            .and_then(wire_text)
            .unwrap_or("");
        let list_selected = self
            .nav_selected_stack
            .borrow()
            .last()
            .and_then(|s| s.as_deref())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let selected_from_list = nav_key.is_some_and(|k| {
            list_selected.as_deref().map_or_else(
                || self.detail_target.as_ref().is_some_and(|t| t.id == k),
                |s| s == k,
            )
        });
        let tree_selected = tree
            .and_then(|list| list.props.get("selected"))
            .and_then(wire_text);
        let selected = (tree_selected.is_some() && tree_selected == nav_key)
            || selected_from_list
            || node
                .props
                .get("selected")
                .and_then(wire_bool)
                .unwrap_or(false);
        let unread = node
            .props
            .get("unread")
            .and_then(wire_bool)
            .unwrap_or(false);
        let speaking = node
            .props
            .get("speaking")
            .and_then(wire_bool)
            .unwrap_or(false);
        let sel = if selected { " selected" } else { "" };
        let unr = if unread { " unread" } else { "" };
        let spk = if speaking { " speaking" } else { "" };
        let child_cls = if depth > 0 { " tree-child" } else { "" };
        if has_menu {
            let open_cls = if menu_open { " open" } else { "" };
            let _ = write!(
                out,
                "<div class=\"w-nav-item-wrap{sel}{open_cls}{child_cls}\" data-ctx-menu=\"{}\"",
                escape(&node.key)
            );
            if depth > 0 {
                let _ = write!(
                    out,
                    " data-tree-depth=\"{depth}\" style=\"--tree-depth:{depth}\""
                );
            }
            out.push('>');
        }
        let _ = write!(
            out,
            "<button type=\"button\" class=\"w-nav-item{sel}{unr}{spk}{}\" data-tree-depth=\"{depth}\"",
            if has_menu { " has-menu" } else { child_cls }
        );
        if depth > 0 && !has_menu {
            let _ = write!(out, " style=\"--tree-depth:{depth}\"");
        }
        if selected {
            out.push_str(" aria-current=\"page\"");
        }
        if speaking {
            out.push_str(" data-speaking=\"1\"");
        }
        if let Some(nk) = nav_key.filter(|s| !s.is_empty()) {
            let _ = write!(out, " data-nav-key=\"{}\"", escape(nk));
        }
        write_node_drag_attrs(node, None, Some(label), out);
        if node.events.contains_key("select") {
            write_node_key(node, out);
            write_node_event(node, None, "select", out);
        } else if let Some(list) = tree.filter(|n| n.events.contains_key("select"))
            && let Some(value) = nav_key
        {
            write_node_event(list, None, "select", out);
            let _ = write!(out, r#" data-ev-val="{}""#, escape(value));
        } else {
            write_node_key(node, out);
            write_node_event(node, None, "activate", out);
        }
        out.push('>');
        if let Some(icon_name) = node.props.get("icon").and_then(wire_text)
            && let Some(icon) = tilo_ui_base::icons::Icon::from_name(icon_name)
        {
            out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
        }
        let secondary = node
            .props
            .get("secondary")
            .and_then(wire_text)
            .filter(|s| !s.is_empty());
        if let Some(sub) = secondary {
            let _ = write!(
                out,
                "<span class=\"w-nav-item-text\"><span class=\"w-nav-item-label\">{}</span><span class=\"w-nav-item-sub\">{}</span></span>",
                escape(label),
                escape(sub)
            );
        } else {
            let _ = write!(
                out,
                "<span class=\"w-nav-item-label\">{}</span>",
                escape(label)
            );
        }
        let mentions = node.props.get("mentions").and_then(wire_int).unwrap_or(0);
        let live = node.props.get("live").and_then(wire_int).unwrap_or(0);
        let count = node.props.get("count").and_then(wire_int).unwrap_or(0);
        if mentions > 0 {
            let _ = write!(out, "<span class=\"w-badge tone-accent\">{mentions}</span>");
        } else if live > 0 {
            let _ = write!(out, "<span class=\"w-badge tone-accent\">{live}</span>");
        } else if count > 0 {
            let _ = write!(out, "<span class=\"w-badge tone-neutral\">{count}</span>");
        }
        out.push_str("</button>");
        if has_menu {
            let _ = write!(
                out,
                "<button type=\"button\" class=\"w-nav-item-more\" data-a=\"menu_toggle\" data-menu-toggle=\"{}\" data-k=\"{}\" aria-haspopup=\"menu\" aria-expanded=\"{menu_open}\" aria-label=\"More actions\" title=\"More actions\">{}</button>",
                escape(&node.key),
                escape(&node.key),
                tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::MoreHorizontal)
            );
            if menu_open {
                self.render_menu_popup(level, node, menu_items, out);
            }
            out.push_str("</div>");
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "renders part-only components that stand inside parent part slots"
    )]
    fn render_part_component(
        &self,
        level: Level,
        name: &str,
        node: &Node,
        tree: Option<&Node>,
        out: &mut String,
    ) {
        match name {
            "NavSection" => {
                out.push_str("<div class=\"w-nav-section\"");
                write_node_key(node, out);
                out.push('>');
                let is_menu = |child: &&Node| {
                    matches!(child.kind.as_str(), "part" | "slot")
                        && child.props.get("name").and_then(wire_text) == Some("menu")
                };
                let title = node.props.get("title").and_then(wire_text).unwrap_or("");
                let mut items = String::new();
                for menu in node.children.iter().filter(is_menu) {
                    for item in &menu.children {
                        self.render_node(level, item, &mut items);
                    }
                }
                let collapsible = !title.is_empty()
                    && node.props.get("collapsible").and_then(wire_bool) == Some(true);
                if !title.is_empty() || !items.is_empty() {
                    out.push_str(r#"<div class="w-nav-sec-title">"#);
                    if collapsible {
                        let _ = write!(
                            out,
                            r#"<details class="w-nav-disclosure" open><summary>{}</summary></details>"#,
                            escape(title)
                        );
                    } else {
                        let _ = write!(out, "<span>{}</span>", escape(title));
                    }
                    if !items.is_empty() {
                        tilo_ui_nav::web_overflow_menu(out, |out| out.push_str(&items));
                    }
                    out.push_str("</div>");
                }
                if collapsible {
                    out.push_str(r#"<div class="w-nav-sec-items">"#);
                }
                if let Some(summary) = node
                    .props
                    .get("summary")
                    .and_then(wire_text)
                    .filter(|s| !s.trim().is_empty())
                {
                    let _ = write!(
                        out,
                        r#"<div class="w-nav-sec-summary">{}</div>"#,
                        escape(summary)
                    );
                }
                let section_children: Vec<&Node> = node
                    .children
                    .iter()
                    .filter(|child| !is_menu(child))
                    .collect();
                self.render_nav_node_refs(level, tree, &section_children, out);
                if collapsible {
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            "NavItem" => {
                let depth = usize::from(nav_item_parent(node).is_some());
                self.render_nav_item_button(level, tree, node, depth, out);
            }
            "ListItem" | "BoardCard" => {
                self.render_list_item(level, node, ItemContext::Standalone, out);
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
                    out.push_str(&tilo_ui_base::icons::glyph_svg(
                        tilo_ui_base::icons::Icon::MoreHorizontal,
                    ));
                }
                if !icon_only && !label.is_empty() {
                    let _ = write!(out, "<span>{}</span>", escape(label));
                }
                out.push_str("</button>");
                if open {
                    let _ = write!(
                        out,
                        "<div class=\"w-menu-popup\" role=\"menu\" data-menu-for=\"{}\">",
                        escape(&node.key)
                    );
                    for child in &node.children {
                        self.render_node(level, child, out);
                    }
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            "MenuItem" => {
                let label = node.props.get("label").and_then(wire_text).unwrap_or("");
                let checked = node.props.get("checked").and_then(wire_bool);
                let destructive = node
                    .props
                    .get("destructive")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let disabled = node
                    .props
                    .get("disabled")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let dest_cls = if destructive { " destructive" } else { "" };
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-menu-item{dest_cls}""#
                );
                if let Some(state) = checked {
                    let _ = write!(out, r#" role="menuitemcheckbox" aria-checked="{state}""#);
                    if state {
                        out.push_str(r#" data-checked="1""#);
                    }
                } else {
                    out.push_str(r#" role="menuitem""#);
                }
                if disabled {
                    out.push_str(" disabled");
                } else {
                    write_node_key(node, out);
                    if node.events.contains_key("choose") {
                        write_node_event(node, None, "choose", out);
                    } else if node.events.contains_key("press") {
                        write_node_event(node, None, "press", out);
                    }
                }
                out.push('>');
                if checked == Some(true) {
                    out.push_str(&tilo_ui_base::icons::glyph_svg(
                        tilo_ui_base::icons::Icon::Check,
                    ));
                } else if let Some(icon) = node
                    .props
                    .get("icon")
                    .and_then(wire_text)
                    .and_then(tilo_ui_base::icons::Icon::from_name)
                {
                    out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                }
                let _ = write!(out, "<span>{}</span></button>", escape(label));
            }
            "MenuSeparator" => {
                out.push_str("<div class=\"w-menu-sep\" role=\"separator\"></div>");
            }
            "Property" | "Fact" => {
                let label = node.props.get("label").and_then(wire_text).unwrap_or("");
                let value = crate::date::shown(node, "value")
                    .or_else(|| {
                        node.props
                            .get("text")
                            .and_then(wire_text)
                            .map(str::to_owned)
                    })
                    .unwrap_or_default();
                if name == "Fact" {
                    out.push_str("<li>");
                    if let Some(icon) = node
                        .props
                        .get("icon")
                        .and_then(wire_text)
                        .and_then(tilo_ui_base::icons::Icon::from_name)
                    {
                        out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                    }
                    if !label.is_empty() {
                        let _ = write!(out, "<span>{}</span> ", escape(label));
                    }
                    let _ = write!(out, "<span>{}</span></li>", escape(&value));
                } else {
                    let copyable = node.props.get("copyable").and_then(wire_bool) == Some(true)
                        && node.props.get("secret").and_then(wire_bool) != Some(true);
                    tilo_ui_base::page_css::write_property(out, label, &value, copyable);
                }
            }
            "BoardList" => {
                let title = node.props.get("title").and_then(wire_text).unwrap_or("");
                let count = node.props.get("count").and_then(wire_int);
                let action = node
                    .props
                    .get("action")
                    .and_then(wire_text)
                    .filter(|s| !s.is_empty());
                out.push_str("<section class=\"w-board-col\"");
                write_node_key(node, out);
                if node.events.contains_key("drop") {
                    out.push_str(" data-board-drop");
                }
                let part = |child: &Node, name: &str| {
                    matches!(child.kind.as_str(), "part" | "slot")
                        && child.props.get("name").and_then(wire_text) == Some(name)
                };
                out.push_str("><header class=\"w-board-col-head\">");
                for leading in node.children.iter().filter(|child| part(child, "leading")) {
                    for mark in &leading.children {
                        self.render_node(level, mark, out);
                    }
                }
                let _ = write!(
                    out,
                    r#"<span class="w-board-title">{}</span>"#,
                    escape(title)
                );
                if let Some(cnt) = count
                    && cnt > 0
                {
                    let _ = write!(out, "<span class=\"w-badge tone-neutral\">{cnt}</span>");
                }
                for tools in node.children.iter().filter(|child| part(child, "tools")) {
                    for tool in &tools.children {
                        self.render_node(level, tool, out);
                    }
                }
                out.push_str("</header><div class=\"w-board-col-body\">");
                let mut foot_nodes = Vec::new();
                for child in &node.children {
                    if part(child, "tools") || part(child, "leading") {
                        continue;
                    }
                    if part(child, "foot") {
                        foot_nodes.extend(child.children.iter());
                        continue;
                    }
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
                if !foot_nodes.is_empty() || action.is_some() {
                    out.push_str("<div class=\"w-board-col-foot\">");
                    for foot_child in foot_nodes {
                        self.render_node(level, foot_child, out);
                    }
                    if let Some(act_label) = action {
                        out.push_str("<button type=\"button\" class=\"w-btn plain small\"");
                        write_node_event(node, None, "act", out);
                        let _ = write!(out, ">{}</button>", escape(act_label));
                    }
                    out.push_str("</div>");
                }
                out.push_str("</section>");
            }
            "TreeViewNode" => {
                let label = node.props.get("label").and_then(wire_text).unwrap_or("");
                let choice = tree.and_then(|tree| tree_choice(tree, node).map(|item| (tree, item)));
                let selected = choice.is_some_and(|(tree, item)| {
                    matches!(tree.props.get("selection"), Some(WireVal::List(items))
                        if items.iter().any(|value| matches!(value, WireVal::Ref(r) if r == item)))
                }) || node
                    .props
                    .get("selected")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let removed = node
                    .props
                    .get("removed")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let branch = node
                    .props
                    .get("branch")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let depth = node
                    .props
                    .get("depth")
                    .and_then(wire_int)
                    .unwrap_or(0)
                    .max(0);
                let progress = node
                    .props
                    .get("progress")
                    .and_then(wire_text)
                    .filter(|s| !s.is_empty());
                let mut cls = String::from("w-tree-node");
                if selected {
                    cls.push_str(" selected");
                }
                if removed {
                    cls.push_str(" done");
                }
                let _ = write!(
                    out,
                    "<div class=\"{cls}\" role=\"treeitem\" aria-selected=\"{selected}\""
                );
                let _ = write!(out, r#" aria-level="{}""#, depth.saturating_add(1));
                if branch {
                    out.push_str(r#" aria-expanded="true""#);
                }
                if depth > 0 {
                    let _ = write!(
                        out,
                        " data-depth=\"{depth}\" data-tree-depth=\"{depth}\" style=\"--tree-depth:{depth}\""
                    );
                }
                write_node_drag_attrs(node, catalogue().get("TreeViewNode"), Some(label), out);
                write_node_key(node, out);
                let navigates = node.props.get("navigates").and_then(wire_bool);
                if node.events.contains_key("activate") {
                    write_node_event(node, None, "activate", out);
                } else if let Some((tree, _)) = choice {
                    let _ = write!(
                        out,
                        r#" data-a="fire" data-ev="select" data-ev-val="{}""#,
                        escape(&tree.key)
                    );
                } else if navigates != Some(false) {
                    write_node_event(node, catalogue().get("TreeViewNode"), "activate", out);
                }
                out.push_str(" tabindex=\"0\">");
                if branch {
                    let _ = write!(
                        out,
                        "<span class=\"w-tree-fold\" aria-hidden=\"true\">{}</span>",
                        tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::ChevronRight)
                    );
                }
                let mut row_node: Option<&Node> = None;
                let mut toolbar_nodes: Vec<&Node> = Vec::new();
                for child in &node.children {
                    if matches!(child.kind.as_str(), "part" | "slot") {
                        match child.props.get("name").and_then(wire_text) {
                            Some("row") => {
                                row_node = child.children.first().map(unwrap_single_fragment);
                            }
                            Some("toolbar") => {
                                toolbar_nodes.extend(child.children.iter());
                            }
                            _ => {}
                        }
                    } else if component_name(&child.kind) == Some("TreeViewRow") {
                        row_node = Some(child);
                    }
                }
                if let Some(rn) = row_node {
                    if let Some(checked) = rn.props.get("checkbox").and_then(wire_bool) {
                        let _ = write!(
                            out,
                            "<input type=\"checkbox\" class=\"w-row-check\" aria-label=\"{}\" data-a=\"fire\" data-ev=\"check\" data-k=\"{}\" data-stop-prop=\"true\"{}{}>",
                            escape(label),
                            escape(&node.key),
                            if removed || !node.events.contains_key("check") {
                                " disabled"
                            } else {
                                ""
                            },
                            if checked { " checked" } else { "" }
                        );
                    }
                    if let Some(icon_name) = rn.props.get("icon").and_then(wire_text)
                        && let Some(icon) = tilo_ui_base::icons::Icon::from_name(icon_name)
                    {
                        out.push_str("<span class=\"w-row-icon\">");
                        out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                        out.push_str("</span>");
                    }
                }
                let secondary = row_node
                    .and_then(|row| row.props.get("secondary"))
                    .and_then(wire_text)
                    .filter(|s| !s.trim().is_empty());
                if secondary.is_some() {
                    out.push_str(r#"<span class="w-tree-copy">"#);
                }
                let _ = write!(out, "<span class=\"w-tree-label\">{}</span>", escape(label));
                if let Some(text) = secondary {
                    let _ = write!(
                        out,
                        r#"<span class="w-tree-secondary">{}</span></span>"#,
                        escape(text)
                    );
                }
                if let Some(tr) = row_node
                    .and_then(|row| row.props.get("trailing"))
                    .and_then(wire_text)
                    .filter(|s| !s.is_empty())
                {
                    let _ = write!(
                        out,
                        r#"<span class="w-tree-trailing">{}</span>"#,
                        escape(tr)
                    );
                }
                if let Some(prog) = progress {
                    let _ = write!(
                        out,
                        "<span class=\"w-badge tone-neutral\">{}</span>",
                        escape(prog)
                    );
                }
                if !toolbar_nodes.is_empty() {
                    out.push_str("<div class=\"w-tree-toolbar\" data-stop-prop=\"true\">");
                    for tb in toolbar_nodes {
                        self.render_node(level, tb, out);
                    }
                    out.push_str("</div>");
                }
                out.push_str("</div>");
            }
            "TreeViewRow" => {
                out.push_str("<span class=\"w-tree-row\"");
                write_node_key(node, out);
                out.push('>');
                if let Some(checked) = node.props.get("checkbox").and_then(wire_bool) {
                    let _ = write!(
                        out,
                        "<input type=\"checkbox\" class=\"w-row-check\" data-stop-prop=\"true\"{}>",
                        if checked { " checked" } else { "" }
                    );
                }
                if let Some(icon_name) = node.props.get("icon").and_then(wire_text)
                    && let Some(icon) = tilo_ui_base::icons::Icon::from_name(icon_name)
                {
                    out.push_str("<span class=\"w-row-icon\">");
                    out.push_str(&tilo_ui_base::icons::glyph_svg(icon));
                    out.push_str("</span>");
                }
                if let Some(sec) = node
                    .props
                    .get("secondary")
                    .and_then(wire_text)
                    .filter(|s| !s.is_empty())
                {
                    let _ = write!(
                        out,
                        "<span class=\"w-tree-secondary\">{}</span>",
                        escape(sec)
                    );
                }
                if let Some(tr) = node
                    .props
                    .get("trailing")
                    .and_then(wire_text)
                    .filter(|s| !s.is_empty())
                {
                    let _ = write!(out, "<span class=\"w-tree-trailing\">{}</span>", escape(tr));
                }
                out.push_str("</span>");
            }
            "ToolbarButton" => {
                let label = node.props.get("label").and_then(wire_text).unwrap_or("");
                let labelled = node
                    .props
                    .get("labelled")
                    .and_then(wire_bool)
                    .unwrap_or(false);
                let enabled = node
                    .props
                    .get("enabled")
                    .and_then(wire_bool)
                    .unwrap_or(true);
                let toggled = node.props.get("toggled").and_then(wire_bool);
                let dot = node.props.get("dot").and_then(wire_bool).unwrap_or(false);
                let icon = node
                    .props
                    .get("icon")
                    .and_then(wire_text)
                    .and_then(tilo_ui_base::icons::Icon::from_name);
                let icon_only = icon.is_some() && !labelled;
                let mut cls = String::from("w-btn plain small");
                if toggled == Some(true) {
                    cls.push_str(" toggled");
                }
                if icon_only {
                    cls.push_str(" icon-only");
                }
                let dis = if enabled { "" } else { " disabled" };
                let _ = write!(out, "<button type=\"button\" class=\"{cls}\"{dis}");
                write_node_key(node, out);
                let menu = node_menu_children(node);
                let has_menu = enabled && !menu.is_empty() && !node.key.is_empty();
                let open = has_menu && self.open_menus.contains(&node.key);
                if has_menu {
                    let _ = write!(
                        out,
                        r#" data-a="menu_toggle" data-menu-toggle="{}" aria-haspopup="menu" aria-expanded="{open}""#,
                        escape(&node.key)
                    );
                } else if enabled {
                    write_node_event(node, None, "press", out);
                }
                if let Some(on) = toggled {
                    let _ = write!(out, " aria-pressed=\"{on}\"");
                }
                if !label.is_empty() {
                    let desc = node
                        .props
                        .get("description")
                        .and_then(wire_text)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(label);
                    let _ = write!(
                        out,
                        " aria-label=\"{}\" title=\"{}\"",
                        escape(label),
                        escape(desc)
                    );
                }
                out.push('>');
                if let Some(ic) = icon {
                    out.push_str(&tilo_ui_base::icons::glyph_svg(ic));
                }
                if !icon_only && !label.is_empty() {
                    let _ = write!(out, "<span>{}</span>", escape(label));
                }
                if dot {
                    out.push_str("<span class=\"w-dot tone-accent\"></span>");
                }
                if !icon_only
                    && let Some(key_hint) = node
                        .props
                        .get("key")
                        .and_then(wire_text)
                        .filter(|s| !s.is_empty())
                {
                    let _ = write!(out, "<kbd class=\"w-kbd\">{}</kbd>", escape(key_hint));
                }
                out.push_str("</button>");
                if open {
                    self.render_menu_popup(level, node, menu, out);
                }
            }
            "ToolbarSeparator" => {
                out.push_str("<span class=\"w-toolbar-sep\" role=\"separator\"></span>");
            }
            "ToolbarSpacer" => {
                out.push_str("<span class=\"w-toolbar-spacer\"></span>");
            }
            "HoverToolbar" => {
                out.push_str(
                    "<div class=\"w-hover-toolbar\" role=\"toolbar\" data-stop-prop=\"true\"",
                );
                write_node_key(node, out);
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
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
                if name == "DragItem"
                    && let Some(id) = node.props.get("item").and_then(wire_key_ref)
                {
                    let _ = write!(out, " data-run-item=\"{}\"", escape(id));
                    if let Some(title) = node.props.get("title").and_then(wire_text) {
                        let _ = write!(out, " data-title=\"{}\"", escape(title));
                    }
                }
                out.push('>');
                for child in &node.children {
                    self.render_node(level, child, out);
                }
                out.push_str("</div>");
            }
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "renders ListItem with optional author header, grouping, timestamps, and children"
    )]
    fn render_list_item(&self, level: Level, node: &Node, context: ItemContext, out: &mut String) {
        use tilo_render_protocol::patch::Value as WireVal;
        use tilo_ui_base::format;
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
        let is_mine = !is_agent
            && self.viewer_id.as_deref().is_some_and(|vid| {
                author_val.is_some_and(|v| match v {
                    WireVal::Actor(a) => match a.id.member_id() {
                        Some(tilo_actions::MemberId::Person(p)) => p.as_str() == vid,
                        _ => format!("{:?}", a.id).contains(vid),
                    },
                    WireVal::Map(m) => map_get(m, "id")
                        .and_then(wire_text)
                        .is_some_and(|id| id == vid),
                    _ => false,
                })
            });
        let raw_author_name = author_val.and_then(|v| match v {
            WireVal::Actor(a) if !a.name.trim().is_empty() => Some(a.name.trim().to_owned()),
            WireVal::Text(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
            WireVal::Map(m) => map_get(m, "name")
                .or_else(|| map_get(m, "label"))
                .and_then(wire_text)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_owned()),
            _ => None,
        });
        let author_name = raw_author_name
            .filter(|name| is_agent || !is_generated_browser_device_label(name))
            .or_else(|| {
                author_val.map(|_| {
                    if is_agent {
                        "Assistant".to_owned()
                    } else if is_mine {
                        "You".to_owned()
                    } else {
                        "Member".to_owned()
                    }
                })
            });
        let author_hue: Option<u8> = author_val.and_then(|v| match v {
            WireVal::Actor(a) => a.hue,
            WireVal::Map(m) => map_get(m, "hue")
                .and_then(wire_int)
                .and_then(|n| u8::try_from(n).ok()),
            _ => None,
        });
        let done = node.props.get("done").and_then(wire_bool).unwrap_or(false)
            || node
                .props
                .get("removed")
                .and_then(wire_bool)
                .unwrap_or(false);
        let depth = node
            .props
            .get("depth")
            .and_then(wire_int)
            .unwrap_or(0)
            .clamp(0, 8);
        let (at, formatted_time, grouped) = match context {
            ItemContext::Standalone => {
                let at = node.props.get("time").and_then(parse_wire_datetime);
                (at, at.as_ref().map(format::list_date), false)
            }
            ItemContext::Message { at, grouped } => (Some(at), Some(format::time_of(&at)), grouped),
        };
        let full_time = at.as_ref().map(format::timestamp);
        let has_header = author_name.is_some();
        let mut cls = String::from(if has_header {
            "w-list-item w-msg"
        } else {
            "w-list-item"
        });
        let board_card = node.kind == "ui.BoardCard";
        if board_card {
            cls.push_str(" w-board-card");
            if node.props.get("selected").and_then(wire_bool) == Some(true) {
                cls.push_str(" selected");
            }
        }
        if grouped && has_header {
            cls.push_str(" grouped");
        }
        if done {
            cls.push_str(" done");
        }
        let menu_items = node_menu_children(node);
        let has_menu = !menu_items.is_empty() && !node.key.is_empty();
        let menu_open = has_menu && self.open_menus.contains(&node.key);
        let _ = write!(out, "<div class=\"{cls}\"");
        if has_menu {
            let _ = write!(out, " data-ctx-menu=\"{}\"", escape(&node.key));
        }
        if is_agent {
            out.push_str(" data-agent=\"1\"");
        }
        if is_mine {
            out.push_str(" data-mine=\"1\"");
        }
        if depth > 0 {
            let _ = write!(
                out,
                " data-depth=\"{depth}\" style=\"padding-inline-start:{}px\"",
                depth.saturating_mul(20)
            );
        }
        if board_card {
            if presented_id(node, None).is_some() {
                out.push_str(" data-board-move");
            }
            if node.events.contains_key("drop") {
                out.push_str(" data-board-drop");
            }
        } else {
            write_node_drag_attrs(node, None, None, out);
        }
        if board_card && node.events.contains_key("activate") {
            out.push_str(r#" role="button" tabindex="0""#);
            write_node_event(node, None, "activate", out);
        } else {
            write_node_key(node, out);
        }
        // The key a list tells this row by when it is on screen: the item it shows, as
        // `reveal` takes it, else its own.
        let told = presented_id(node, None).unwrap_or(&node.key);
        let _ = write!(out, " data-row=\"{}\"", escape(told));
        out.push('>');
        let write_time = |out: &mut String, extra_cls: &str, label: &str| {
            let _ = write!(out, "<time class=\"w-msg-time{extra_cls}\"");
            if let Some(full) = full_time.as_deref() {
                let _ = write!(out, " title=\"{}\"", escape(full));
            }
            let _ = write!(out, ">{}</time>", escape(label));
        };
        if let Some(name) = author_name {
            if grouped {
                if let Some(ts) = formatted_time.as_deref() {
                    write_time(out, " grouped-time", ts);
                }
            } else {
                // An agent can share both the initial and the presence
                // colour of the person it acts for.
                let (avatar, hue_style) = if is_agent {
                    (
                        tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::Sparkles),
                        String::new(),
                    )
                } else {
                    let initial = name
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_uppercase()
                        .to_string();
                    let style = author_hue.map_or_else(String::new, |h| {
                        let slot = usize::from(h) % tilo_ui_base::tokens::colors::PRESENCE_LEN;
                        format!(
                            " style=\"background:var(--tilo-presence-{slot});color:var(--tilo-on-accent)\""
                        )
                    });
                    (escape(&initial), style)
                };
                let _ = write!(
                    out,
                    "<div class=\"w-msg-head\"><span class=\"w-msg-avatar{}\"{hue_style} aria-hidden=\"true\">{}</span><span class=\"w-msg-author\">{}</span>",
                    if is_agent { " agent" } else { "" },
                    avatar,
                    escape(&name),
                );
                if let Some(ts) = formatted_time.as_deref() {
                    write_time(out, "", ts);
                }
            }
            // Consecutive messages share an author heading, but their
            // actions still address the individual message.
            if node.children.iter().any(|child| {
                component_name(&child.kind) == Some("HoverToolbar") && !child.children.is_empty()
            }) {
                let _ = write!(
                    out,
                    r#"<button type="button" class="w-btn plain icon-only w-msg-more" data-stop-prop="true" aria-label="More actions">{}</button>"#,
                    tilo_ui_base::icons::glyph_svg(tilo_ui_base::icons::Icon::MoreHorizontal)
                );
            }
            if !grouped {
                out.push_str("</div>");
            }
        } else if let Some(ts) = formatted_time.as_deref() {
            write_time(out, "", ts);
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
        if !board_card && !has_header {
            write_row_swipes(node, out);
        }
        if board_card && presented_id(node, None).is_some() {
            out.push_str(r#"<span class="w-board-handle" aria-hidden="true"></span>"#);
        }
        if menu_open {
            self.render_menu_popup(level, node, menu_items, out);
        }
        out.push_str("</div>");
    }

    fn render_menu_popup(
        &self,
        level: Level,
        node: &Node,
        menu_items: Vec<&Node>,
        out: &mut String,
    ) {
        let _ = write!(
            out,
            "<div class=\"w-menu-popup w-ctx-popup\" role=\"menu\" data-menu-for=\"{}\">",
            escape(&node.key)
        );
        for item in menu_items {
            self.render_node(level, item, out);
        }
        out.push_str("</div>");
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
    fn render_child(&self, node: &Node, out: &mut String) {
        if component_name(&self.node.kind) == Some("NavList") {
            self.window
                .render_nav_entry(self.level, self.node, node, out);
        } else if component_name(&self.node.kind) == Some("TreeView") && node.kind == "fragment" {
            // A virtual row's loop key belongs to a transparent fragment.
            for child in &node.children {
                self.render_child(child, out);
            }
        } else if component_name(&self.node.kind) == Some("TreeView")
            && component_name(&node.kind) == Some("TreeViewNode")
        {
            self.window.render_part_component(
                self.level,
                "TreeViewNode",
                node,
                Some(self.node),
                out,
            );
        } else {
            self.window.render_node(self.level, node, out);
        }
    }

    // Keep each command's event and key on the actual button. Only the
    // disclosure of consecutive commands in one group is local to the page.
    fn render_menu_rows(&self, children: &[&Node], out: &mut String) {
        fn group(node: &Node) -> Option<&str> {
            match component_name(&node.kind) {
                Some("MenuItem") => {}
                Some("Button") if node.props.get("in_menu").and_then(wire_bool) == Some(true) => {}
                _ => return None,
            }
            node.props
                .get("group")
                .and_then(wire_text)
                .filter(|s| !s.is_empty())
        }
        for run in children.chunk_by(|a, b| group(a) == group(b)) {
            let name = run.first().and_then(|row| group(row));
            if let Some(name) = name {
                let _ = write!(
                    out,
                    r#"<details class="w-menu-group"><summary class="w-menu-item"><span>{}</span></summary>"#,
                    escape(name)
                );
            }
            for row in run {
                self.render_child(row, out);
            }
            if name.is_some() {
                out.push_str("</details>");
            }
        }
    }

    fn library_menu(&self) -> Option<&Node> {
        if self.level != Level::Detail || component_name(&self.node.kind) != Some("NavShell") {
            return None;
        }
        let detail = unwrap_single_fragment(self.window.detail.as_ref()?);
        std::ptr::eq(detail, self.node)
            .then(|| self.window.library_for_detail())
            .flatten()
    }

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
    fn viewer_id(&self) -> Option<&str> {
        self.window.viewer_id.as_deref()
    }

    fn key(&self) -> &str {
        &self.node.key
    }

    fn visit_items(&self, part: &str, visit: &mut dyn FnMut(&mut WebRenderCtx<'_>)) {
        let Some(desc) = self.desc else { return };
        for node in crate::adapter::part_components(self.node, desc, part) {
            if let Some(desc) = component_name(&node.kind).and_then(|name| catalogue().get(name)) {
                let mut host = WebNodeHost {
                    window: self.window,
                    level: self.level,
                    node,
                    desc: Some(desc),
                };
                visit(&mut WebRenderCtx::new(&mut host));
            }
        }
    }

    fn render_part(&mut self, part: &str, out: &mut String) {
        if matches!(part, "content" | "leading")
            && let Some(detail) = self.window.content_detail(self.level, self.node)
        {
            // The detail renders its own leading controls with its content.
            if part == "content" {
                self.window.render_node(Level::Detail, detail, out);
            }
            return;
        }
        if part == "menu"
            && let Some(root) = self.library_menu()
        {
            let mut library = WebNodeHost {
                window: self.window,
                level: Level::Root,
                node: root,
                desc: self.desc,
            };
            let mut commands = String::new();
            library.render_part("menu", &mut commands);
            library.render_part("actions", &mut commands);
            if !commands.is_empty() {
                if let Some(title) = root
                    .props
                    .get("title")
                    .and_then(wire_text)
                    .filter(|s| !s.is_empty())
                {
                    let _ = write!(
                        out,
                        r#"<details class="w-menu-group"><summary class="w-menu-item"><span>{}</span></summary>{commands}</details>"#,
                        escape(title)
                    );
                } else {
                    out.push_str(&commands);
                }
            }
        }
        let children = self.part_children(part);
        // Match the native row's accessible child name. A fragment adds no
        // visible words. Never guess which control a group title belongs to.
        if part == "trailing"
            && component_name(&self.node.kind) == Some("ListRow")
            && let [only] = children.as_slice()
            && let toggle = unwrap_single_fragment(only)
            && component_name(&toggle.kind) == Some("Toggle")
            && ["accessible_name", "label"].iter().all(|name| {
                toggle
                    .props
                    .get(*name)
                    .and_then(wire_text)
                    .is_none_or(|s| s.trim().is_empty())
            })
            && let Some(title) = self.node.props.get("title").and_then(wire_text)
            && !title.trim().is_empty()
        {
            let mut named = toggle.clone();
            named
                .props
                .insert("accessible_name".into(), WireVal::text(title));
            self.render_child(&named, out);
            return;
        }
        if matches!(
            (component_name(&self.node.kind), part),
            (Some("MenuButton"), "items") | (Some("NavShell"), "actions" | "overview_actions")
        ) {
            self.render_menu_rows(&children, out);
            return;
        }
        if component_name(&self.node.kind) == Some("NavList") {
            self.window
                .render_nav_node_refs(self.level, Some(self.node), &children, out);
            return;
        }
        for child in children {
            // Only the explicit window menu slot exposes attached commands.
            // Context menus in normal document flow stay hidden.
            if part == "menu"
                && component_name(&self.node.kind) == Some("NavShell")
                && component_name(&child.kind) == Some("ContextMenu")
            {
                for row in &child.children {
                    self.render_child(row, out);
                }
            } else {
                self.render_child(child, out);
            }
        }
    }

    fn has_part(&self, part: &str) -> bool {
        if matches!(part, "content" | "leading")
            && self.window.content_detail(self.level, self.node).is_some()
        {
            return part == "content";
        }
        !self.part_children(part).is_empty() || (part == "menu" && self.library_menu().is_some())
    }

    fn has_only_label_content(&self) -> bool {
        fn label(node: &Node) -> bool {
            if !node.events.is_empty() || node.binding.is_some() {
                return false;
            }
            match node.kind.as_str() {
                "part" | "slot" | "fragment" | "row" | "hstack" | "column" | "vstack" | "stack"
                | "group" | "layer" | "layers" | "overlay" | "zstack" => {
                    node.children.iter().all(label)
                }
                _ => matches!(component_name(&node.kind), Some("Text" | "Icon")),
            }
        }
        self.node.children.iter().all(label)
    }

    fn part_len(&self, part: &str) -> usize {
        self.part_children(part).len()
    }

    fn render_default_children(&mut self, out: &mut String) {
        let children: Vec<&Node> = self
            .node
            .children
            .iter()
            .filter(|c| !matches!(c.kind.as_str(), "part" | "slot"))
            .collect();
        if component_name(&self.node.kind) == Some("NavList") {
            self.window
                .render_nav_node_refs(self.level, Some(self.node), &children, out);
            return;
        }
        for child in children {
            self.window.render_node(self.level, child, out);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "renders windowed virtual rows with day dividers, 5-minute grouping, and selection"
    )]
    fn render_rows(&mut self, part: &str, out: &mut String) {
        const EST_ROW_PX: u64 = 88;
        const MAX_SPACER_PX: u64 = 8_000_000;
        fn render<'a>(
            host: &'a WebNodeHost<'_>,
            row: &'a Node,
            chosen: &BTreeSet<&str>,
            last: &mut Option<ListGroup<'a>>,
            out: &mut String,
        ) {
            if row.kind == "fragment" {
                for child in &row.children {
                    render(host, child, chosen, last, out);
                }
                return;
            }
            if component_name(&row.kind) == Some("ListItem") {
                let heading = ListGroup::of(host.node, row);
                if heading != *last
                    && let Some(group) = heading
                {
                    group.write(out);
                }
                *last = heading;
                if let Some(value) = row.props.get("value").and_then(wire_text)
                    && (host.has_event("select_value") || chosen.contains(value))
                {
                    let _ = write!(out, r#"<div data-list-value="{}""#, escape(value));
                    if chosen.contains(value) {
                        out.push_str(r#" aria-current="true""#);
                    }
                    out.push('>');
                    host.render_child(row, out);
                    out.push_str("</div>");
                    return;
                }
            }
            host.render_child(row, out);
        }
        // Index once per list. Selecting a folder must not scan the
        // whole selection again for every visible file.
        let chosen = match self.node.props.get("chosen_values") {
            Some(WireVal::Opt(Some(values))) => Some(values.as_ref()),
            value => value,
        };
        let chosen = match chosen {
            Some(WireVal::List(values)) => values.iter().filter_map(wire_text).collect(),
            _ => BTreeSet::new(),
        };
        let mut last = None;
        if let Some(window) = self.window.rows.get(&(self.level, self.node.key.clone())) {
            if window.start > 0 {
                let top_h = u64::from(window.start)
                    .saturating_mul(EST_ROW_PX)
                    .min(MAX_SPACER_PX);
                let _ = write!(
                    out,
                    "<div class=\"w-vlist-spacer\" data-vlist-spacer=\"top\" style=\"height:{top_h}px\" aria-hidden=\"true\"></div>"
                );
            }
            let mut prev_day: Option<tilo_ui_base::format::Date> = None;
            let mut prev_author: Option<(String, i32)> = None;
            let unseen = self.node.props.get("unseen_from").and_then(wire_key_ref);
            for row in &window.rows {
                let inner = unwrap_single_fragment(row);
                let unread = unseen.is_some() && presented_id(inner, None) == unseen;
                let author = (component_name(&inner.kind) == Some("ListItem"))
                    .then(|| list_item_author_key(inner))
                    .flatten();
                let dt = author
                    .as_ref()
                    .and_then(|_| inner.props.get("time").and_then(parse_wire_datetime));
                let day = dt
                    .map(tilo_ui_base::format::DateTime::date)
                    .filter(|day| Some(*day) != prev_day);
                write_transcript_divider(out, day, unread);
                if unread {
                    prev_author = None;
                }
                if let Some(author_key) = author {
                    let context = if let Some(cur_dt) = dt {
                        let mut grouped = false;
                        let cur_day = cur_dt.date();
                        let cur_secs = i32::from(cur_dt.hour())
                            .saturating_mul(3600)
                            .saturating_add(i32::from(cur_dt.minute()).saturating_mul(60))
                            .saturating_add(i32::from(cur_dt.second()));
                        if prev_day != Some(cur_day) {
                            prev_day = Some(cur_day);
                            prev_author = Some((author_key, cur_secs));
                        } else if let Some((ref prev_a, prev_s)) = prev_author
                            && prev_a == &author_key
                            && cur_secs.saturating_sub(prev_s).abs() <= 300
                        {
                            grouped = true;
                            prev_author = Some((author_key, cur_secs));
                        } else {
                            prev_author = Some((author_key, cur_secs));
                        }
                        ItemContext::Message {
                            at: cur_dt,
                            grouped,
                        }
                    } else {
                        prev_author = None;
                        ItemContext::Standalone
                    };
                    self.window
                        .render_list_item(self.level, inner, context, out);
                } else {
                    prev_author = None;
                    render(self, row, &chosen, &mut last, out);
                }
            }
            let rendered_end = window
                .start
                .saturating_add(u32::try_from(window.rows.len()).unwrap_or(u32::MAX));
            if rendered_end < window.total {
                let tail = window.total.saturating_sub(rendered_end);
                let bottom_h = u64::from(tail)
                    .saturating_mul(EST_ROW_PX)
                    .min(MAX_SPACER_PX);
                let _ = write!(
                    out,
                    "<div class=\"w-vlist-spacer\" data-vlist-spacer=\"bottom\" style=\"height:{bottom_h}px\" aria-hidden=\"true\"></div>"
                );
            }
        } else {
            for row in self.part_children(part) {
                render(self, row, &chosen, &mut last, out);
            }
        }
    }

    fn rows_window(&self) -> Option<(u32, u32, u32)> {
        self.window
            .rows
            .get(&(self.level, self.node.key.clone()))
            .map(|window| {
                let count = u32::try_from(window.rows.len()).unwrap_or(u32::MAX);
                (window.start, count, window.total)
            })
    }

    fn fills(&self) -> bool {
        self.node.props.contains_key("fill")
    }

    fn has_event(&self, event_name: &str) -> bool {
        self.node.events.contains_key(event_name)
            || (event_name == "activate" && presented_id(self.node, self.desc).is_some())
    }

    fn write_event_attrs(&self, event_name: &str, out: &mut String) {
        write_node_event(self.node, self.desc, event_name, out);
    }

    fn bound_field(&self) -> Option<(&str, &str)> {
        self.node.binding.as_ref()?.field()
    }

    fn target_record(&self) -> Option<&str> {
        // A list can switch its open item without changing the enclosing
        // window. Its entry belongs to the receiver of the begin action.
        if let Some(owner) = self
            .node
            .events
            .get("begin")
            .and_then(|event| event.invokes.as_ref())
        {
            return Some(owner.resource.as_str());
        }
        self.window
            .target_for(self.level)
            .map(|target| target.id.as_str())
    }

    fn binding_name(&self) -> Option<&str> {
        self.node
            .binding
            .as_ref()
            .map(|binding| binding.name.as_str())
            .filter(|name| !name.is_empty())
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
        // Removing a document toolbar must not uncover the title of
        // the document it edited. A bare replacement needs a way back.
        if matches!(name, "title" | "title_short" | "count" | "can_go_back")
            && let Some(detail) = self.window.content_detail(self.level, self.node)
            && !crate::shell::part_children(self.node, "leading").is_empty()
        {
            if name != "can_go_back" {
                return None;
            }
            if window_navigation(detail).is_none() {
                return Some(Prop::Bool(true));
            }
        }
        // A detail pushed over the library is a page even when its view
        // is also usable on its own. Embedded navigation stays independent.
        if name == "can_go_back"
            && self.level == Level::Detail
            && self.window.detail_target != self.window.root_target
            && self
                .window
                .detail
                .as_ref()
                .and_then(window_navigation)
                .is_some_and(|nav| std::ptr::eq(nav, self.node))
        {
            return Some(Prop::Bool(true));
        }
        if let Some(tone) = crate::adapter::date_tone(self.node, name, ty, None) {
            return Some(tone);
        }
        let val = self.node.props.get(name)?;
        if (*ty == Type::Text || matches!(ty, Type::Option(inner) if **inner == Type::Text))
            && !matches!(val, WireVal::Opt(None))
            && self.node.props.contains_key(&format!("{name}:as"))
        {
            return crate::date::shown_brief(self.node, name, None).map(Prop::Text);
        }
        convert_wire_value(val, ty)
    }

    fn state(&mut self, name: &str) -> Option<Prop> {
        let ty = &self.desc.state(name)?.ty;
        let val = self.node.props.get(name)?;
        convert_wire_value(val, ty)
    }

    fn event(&mut self, name: &str) -> Event {
        if self.node.events.contains_key(name) {
            let queue = tilo_ui_base::Intents::default();
            Event::View(tilo_ui_base::component::Intent::new(
                &queue,
                &self.node.key,
                name,
            ))
        } else {
            Event::None
        }
    }

    fn binding(&mut self, name: &str) -> Option<BoundValue> {
        let ty = &self.desc.binding(name)?.ty;
        // A view can supply a reading and an action instead of binding
        // an editable field (for example the current output volume).
        let (current, field) = if let Some(binding) = &self.node.binding {
            (
                self.window.bound_value(self.level, &self.node.key),
                binding.name.as_str(),
            )
        } else {
            (Some(self.node.props.get(name)?), "")
        };
        Some(match ty {
            Type::Bool => BoundValue::Bool(Bound {
                state: tilo_ui_base::LocalState::new(current.and_then(wire_bool).unwrap_or(false)),
                edits: None,
                name: field.to_owned(),
                path: Vec::new(),
                identity: None,
            }),
            Type::Float | Type::Int => BoundValue::Float(Bound {
                state: tilo_ui_base::LocalState::new(current.and_then(wire_float).unwrap_or(0.0)),
                edits: None,
                name: field.to_owned(),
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
                    name: field.to_owned(),
                    path: Vec::new(),
                    identity: None,
                })
            }
            _ => BoundValue::Text(Bound {
                state: tilo_ui_base::LocalState::new(current.map(wire_display).unwrap_or_default()),
                edits: None,
                name: field.to_owned(),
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
        for child in crate::adapter::part_components(self.node, self.desc, part) {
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
                count = count.saturating_add(1);
            }
        }
        Ok(count)
    }

    fn part_kinds(&mut self, part: &str) -> Vec<Option<String>> {
        crate::adapter::part_components(self.node, self.desc, part)
            .into_iter()
            .map(|c| component_name(&c.kind).map(str::to_owned))
            .collect()
    }

    fn holds(&mut self, part: &str) -> bool {
        !crate::adapter::part_nodes(self.node, self.desc, part).is_empty()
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

fn collect_virtual_lists(node: &Node, level: Level, out: &mut Vec<(Level, String, bool)>) {
    if tilo_render_protocol::patch::is_virtual_list(&node.kind) && !node.key.is_empty() {
        let follow_end = node
            .props
            .get("follow_end")
            .and_then(wire_bool)
            .unwrap_or(false);
        out.push((level, node.key.clone(), follow_end));
    }
    for child in &node.children {
        collect_virtual_lists(child, level, out);
    }
}

/// Some trees display their own page beside a selection. Respect the row's
/// navigates=false and fire the parent tree's typed select instead of Open.
fn tree_choice<'a>(
    tree: &Node,
    row: &'a Node,
) -> Option<&'a tilo_render_protocol::patch::ResourceRef> {
    if component_name(&tree.kind) == Some("TreeView")
        && tree.events.contains_key("select")
        && component_name(&row.kind) == Some("TreeViewNode")
        && row.props.get("navigates").and_then(wire_bool) == Some(false)
        && row.props.get("removed").and_then(wire_bool) != Some(true)
        && let Some(WireVal::Ref(item)) = row.props.get("item")
    {
        Some(item)
    } else {
        None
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

// A window detail belongs only to the outer navigation. A composed card has
// its own content, even when that content uses a full navigation shell.
fn window_navigation(node: &Node) -> Option<&Node> {
    match component_name(&node.kind) {
        Some("NavShell") => Some(node),
        Some("MapPin" | "Place" | "WindowFrame") => None,
        _ => node.children.iter().find_map(window_navigation),
    }
}

fn write_node_key(node: &Node, out: &mut String) {
    if !node.key.is_empty() {
        let _ = write!(out, " data-k=\"{}\"", escape(&node.key));
    }
}

fn wire_key_ref(v: &WireVal) -> Option<&str> {
    match v {
        WireVal::Text(s) | WireVal::Enum(s) => (!s.is_empty()).then_some(s.as_str()),
        WireVal::Ref(r) => (!r.id.is_empty()).then_some(r.id.as_str()),
        WireVal::Opt(Some(inner)) => wire_key_ref(inner),
        _ => None,
    }
}

fn nav_item_key(node: &Node) -> Option<&str> {
    node.props
        .get("key")
        .and_then(wire_key_ref)
        .or_else(|| (!node.key.is_empty()).then_some(node.key.as_str()))
}

fn nav_item_parent(node: &Node) -> Option<&str> {
    node.props.get("parent").and_then(wire_key_ref)
}

fn write_node_drag_attrs(
    node: &Node,
    desc: Option<&Description>,
    fallback_title: Option<&str>,
    out: &mut String,
) {
    if let Some(res_id) = presented_id(node, desc).filter(|s| !s.is_empty()) {
        let _ = write!(
            out,
            " draggable=\"true\" data-resource=\"{}\"",
            escape(res_id)
        );
        let title = fallback_title.filter(|s| !s.trim().is_empty()).or_else(|| {
            node.props
                .get("title")
                .or_else(|| node.props.get("label"))
                .and_then(wire_text)
                .filter(|s| !s.trim().is_empty())
        });
        if let Some(t) = title {
            let _ = write!(out, " data-title=\"{}\"", escape(t));
        }
    }
}

fn inject_root_attr(out: &mut String, start: usize, attr: &str) {
    let Some(slice) = out.get(start..) else {
        return;
    };
    if slice.contains(attr) {
        return;
    }
    if let Some(rel_end) = slice.find('>') {
        let insert_at = start.saturating_add(rel_end);
        let mut insertion = String::with_capacity(attr.len().saturating_add(1));
        insertion.push(' ');
        insertion.push_str(attr);
        out.insert_str(insert_at, &insertion);
    }
}

fn annotate_code_blocks(out: &mut String, start: usize) {
    const NEEDLE: &str = "<div class=\"w-code-block\">";
    const REPL: &str = "<div class=\"w-code-block\" data-tilo-component=\"code-block\">";
    if let Some(slice) = out.get(start..)
        && slice.contains(NEEDLE)
    {
        let annotated = slice.replace(NEEDLE, REPL);
        out.truncate(start);
        out.push_str(&annotated);
    }
}

/// Layout lengths use unit-tagged properties. Only finite numbers become CSS.
fn layout_length(node: &Node, name: &str) -> Option<String> {
    let length = |n: f64, unit: &str| {
        (n.is_finite() && (n > 0.0 || (name == "height" && n == 0.0))).then(|| format!("{n}{unit}"))
    };
    let (dp, rem) = match name {
        "min" => ("min.dp", "min.rem"),
        "max" => ("max.dp", "max.rem"),
        "height" => ("height.dp", "height.rem"),
        _ => return None,
    };
    for (tag, unit) in [(dp, "px"), (rem, "rem"), (name, "px")] {
        if let Some(number) = node.props.get(tag).and_then(wire_float) {
            return length(number, unit);
        }
    }
    let raw = node.props.get(name).and_then(wire_text)?.trim();
    for suffix in ["dp", "px", "rem", "%"] {
        if let Some(n) = raw.strip_suffix(suffix) {
            return length(
                n.trim().parse().ok()?,
                if suffix == "dp" { "px" } else { suffix },
            );
        }
    }
    None
}

// Keep explicit gaps and insets on the native scale. Short documents
// switch from group to section spacing to leave room for wrapped controls.
fn write_spacing(node: &Node, name: &str, theme: &Theme, css: &mut String) {
    if let Some(step) = node
        .props
        .get(name)
        .and_then(wire_text)
        .and_then(crate::reconcile::named_rhythm)
    {
        let px = theme.tokens.spacing.rhythm.get(step);
        if name == "gap" && matches!(step, Rhythm::Section | Rhythm::Group) {
            let _ = write!(css, "gap:min({px}px,var(--block-gap-limit,{px}px));");
        } else {
            let _ = write!(css, "{name}:{px}px;");
        }
    }
}

// A zero weight leaves a control group at its natural width. Treating
// the presence of the property as a request to grow can instead squeeze
// its label to a single character beside a flexible spacer.
fn fill_weight(node: &Node) -> Option<f64> {
    let fill = node.props.get("fill")?;
    if wire_bool(fill) == Some(true) {
        return Some(1.0);
    }
    wire_float(fill).filter(|weight| weight.is_finite() && *weight > 0.0)
}

fn write_layout_style(node: &Node, is_col: bool, theme: &Theme, out: &mut String) {
    let mut css = String::new();
    if let Some(height) = layout_length(node, "height") {
        let _ = write!(css, "height:{height};flex-shrink:0;");
    }
    let min = layout_length(node, "min");
    if let Some(max) = layout_length(node, "max") {
        if min.as_ref() == Some(&max) {
            // A fixed cell contributes its own width to an intrinsic scroll
            // strip. A percentage would measure only the cell's contents.
            let _ = write!(css, "width:{max};max-width:100%;");
        } else {
            let _ = write!(css, "max-width:{max};width:100%;margin-inline:auto;");
        }
    }
    if let Some(min) = min {
        let _ = write!(css, "min-width:min(100%,{min});");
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
    write_spacing(node, "padding", theme, &mut css);
    write_spacing(node, "gap", theme, &mut css);
    if !is_col && node.props.get("wrap").and_then(wire_bool) == Some(true) {
        css.push_str("flex-wrap:wrap;");
    }
    if let Some(weight) = fill_weight(node) {
        let _ = write!(css, "flex:{weight} 1 0%;");
        if !is_col {
            css.push_str("width:100%;");
        }
    }
    if !css.is_empty() {
        let _ = write!(out, " style=\"{css}\"");
    }
}

fn write_node_event(node: &Node, desc: Option<&Description>, event_name: &str, out: &mut String) {
    if let Some(event) = node.events.get(event_name) {
        let _ = write!(
            out,
            " data-a=\"fire\" data-ev=\"{}\" data-k=\"{}\"",
            escape(event_name),
            escape(&node.key)
        );
        // A composer embedded in another app edits a private draft. Its
        // button belongs to the enclosing view, so the record on that
        // button need not be the receiver of the actual send.
        if event_name == "press"
            && let Some(invoked) = event.invokes.as_ref()
            && invoked.action == "send"
        {
            let _ = write!(out, " data-send-to=\"{}\"", escape(&invoked.resource));
        }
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
        WireVal::Rich(doc) => tilo_rich_edit::rich_doc::plain_text(doc),
        WireVal::Actor(a) => a.name.clone(),
        WireVal::Ref(r) => r.id.clone(),
        WireVal::Opt(Some(inner)) => wire_display(inner),
        _ => String::new(),
    }
}

/// Detect auto-generated browser device labels (`"Chrome on Linux"`, `"Safari on Mac"`, `"Browser"`)
/// so they are never shown as a person's display name if an older governance document stored them.
fn is_generated_browser_device_label(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.eq_ignore_ascii_case("browser") {
        return true;
    }
    let Some((browser, os)) = trimmed.split_once(" on ") else {
        return false;
    };
    let is_browser = matches!(
        browser,
        "Chrome"
            | "Chromium"
            | "Firefox"
            | "Safari"
            | "Edge"
            | "Brave"
            | "Opera"
            | "Vivaldi"
            | "Arc"
    );
    let is_os = matches!(
        os,
        "Linux" | "Mac" | "macOS" | "Windows" | "Android" | "iOS" | "iPad" | "iPhone" | "ChromeOS"
    );
    is_browser && is_os
}

fn parse_wire_datetime(val: &WireVal) -> Option<tilo_ui_base::format::DateTime> {
    use tilo_ui_base::format::Moment as _;
    match val {
        WireVal::Opt(Some(inner)) => parse_wire_datetime(inner),
        WireVal::Text(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return None;
            }
            if let Ok(ts) = tilo_failure::ignored!(
                "timestamp strings may be ISO dates or epoch integers; try next format",
                trimmed.parse::<tilo_ui_base::format::Timestamp>()
            ) {
                return ts.local();
            }
            if let Ok(dt) = tilo_failure::ignored!(
                "date strings may be epoch integers rather than DateTime; try next format",
                trimmed.parse::<tilo_ui_base::format::DateTime>()
            ) {
                return dt.local();
            }
            if let Ok(ms) = tilo_failure::ignored!(
                "unrecognized date strings fall back to no formatted timestamp",
                trimmed.parse::<i64>()
            ) {
                return if ms.abs() >= 100_000_000_000 {
                    tilo_ui_base::format::UnixMillis(ms).local()
                } else {
                    tilo_ui_base::format::UnixSecs(ms).local()
                };
            }
            None
        }
        WireVal::Int(n) => {
            if n.abs() >= 100_000_000_000 {
                tilo_ui_base::format::UnixMillis(*n).local()
            } else {
                tilo_ui_base::format::UnixSecs(*n).local()
            }
        }
        _ => None,
    }
}

// Keep one scroll target when the first unread message also opens a day.
fn write_transcript_divider(
    out: &mut String,
    day: Option<tilo_ui_base::format::Date>,
    unread: bool,
) {
    use ui::widget::section_divider::{day_with_unread, unread_label};
    let label = match (day.map(format_day_divider), unread) {
        (Some(day), true) => day_with_unread(&day),
        (Some(day), false) => day,
        (None, true) => unread_label(),
        (None, false) => return,
    };
    let mark = if unread { " data-unread" } else { "" };
    let _ = write!(
        out,
        r#"<div class="w-day-sep"{mark} role="separator"><span>{}</span></div>"#,
        escape(&label)
    );
}

fn format_day_divider(day: tilo_ui_base::format::Date) -> String {
    format_day_divider_from(day, tilo_ui_base::clock::today())
}

fn format_day_divider_from(
    day: tilo_ui_base::format::Date,
    today: tilo_ui_base::format::Date,
) -> String {
    let age = i64::from(today.since(day).map_or(0, |span| span.get_days()));
    if (0..7).contains(&age) {
        if let Some(near) = tilo_ui_base::format::near_day(0_i64.saturating_sub(age)) {
            return near;
        }
        return tilo_ui_base::format::weekday_name(day.weekday());
    }
    if day.year() == today.year() {
        tilo_ui_base::format::month_day(day)
    } else {
        tilo_ui_base::format::month_day_year(day)
    }
}

/// As on the native list, only layouts pass a swipe up to the row. An
/// action inside a nested card or list belongs to that control instead.
fn row_swipe(node: &Node) -> Option<&Node> {
    for child in &node.children {
        if child.kind == "ui.Swipe" {
            return Some(child);
        }
        if (crate::attach::arranges(&child.kind)
            || matches!(child.kind.as_str(), "part" | "slot")
                && matches!(
                    child.props.get("name").and_then(wire_text),
                    Some("attached" | "content")
                ))
            && let Some(swipe) = row_swipe(child)
        {
            return Some(swipe);
        }
    }
    None
}

fn swipe_part<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
    node.children
        .iter()
        .filter(|part| {
            matches!(part.kind.as_str(), "part" | "slot")
                && part.props.get("name").and_then(wire_text) == Some(name)
        })
        .flat_map(|part| &part.children)
        .find(|action| action.kind == "ui.SwipeAction")
}

fn write_row_swipes(node: &Node, out: &mut String) {
    use tilo_ui_base::icons::{Icon, glyph_svg};
    let attached = row_swipe(node);
    let leading = attached.and_then(|swipe| swipe_part(swipe, "leading"));
    let trailing = attached
        .and_then(|swipe| swipe_part(swipe, "trailing"))
        .or_else(|| swipe_part(node, "swipe"));
    for (edge, action) in [("leading", leading), ("trailing", trailing)] {
        let Some(action) = action.filter(|a| a.events.contains_key("swipe")) else {
            continue;
        };
        let destructive = action
            .props
            .get("destructive")
            .and_then(wire_bool)
            .unwrap_or(false);
        let icon = action
            .props
            .get("icon")
            .and_then(wire_text)
            .and_then(Icon::from_name)
            .unwrap_or(if destructive {
                Icon::Trash
            } else {
                Icon::Check
            });
        let label = action
            .props
            .get("label")
            .and_then(wire_text)
            .unwrap_or_default();
        let _ = write!(
            out,
            r#"<span aria-hidden="true" data-swipe="{edge}" data-label="{}""#,
            escape(label)
        );
        if destructive {
            out.push_str(" data-destructive");
        }
        write_node_event(action, None, "swipe", out);
        let _ = write!(out, ">{}</span>", glyph_svg(icon));
    }
}

fn node_menu_children(node: &Node) -> Vec<&Node> {
    fn push_items<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
        if n.kind == "fragment" {
            for c in &n.children {
                push_items(c, out);
            }
            return;
        }
        if matches!(component_name(&n.kind), Some("MenuItem" | "MenuSeparator")) {
            out.push(n);
        }
    }
    let mut out = Vec::new();
    for child in &node.children {
        if matches!(child.kind.as_str(), "part" | "slot")
            && child
                .props
                .get("name")
                .and_then(wire_text)
                .is_some_and(|n| n == "menu")
        {
            for item in &child.children {
                push_items(item, &mut out);
            }
        } else {
            // Loops produce fragments in attached menus as well as named slots.
            push_items(child, &mut out);
        }
    }
    out
}

fn collect_nav_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    if node.kind == "part"
        && node
            .props
            .get("name")
            .and_then(wire_text)
            .is_some_and(|n| n == "menu")
    {
        return;
    }
    if matches!(node.kind.as_str(), "fragment" | "part" | "slot") {
        for child in &node.children {
            collect_nav_nodes(child, out);
        }
        return;
    }
    out.push(node);
}

/// A preview chooser pairs a caption with a grid of named choices. A
/// second label in the heading row shows the current choice on phones.
/// Keep that changing value out of the group's accessible name.
fn preview_group_label(column: &Node) -> Option<&str> {
    let [heading, grid] = column.children.as_slice() else {
        return None;
    };
    let grid = unwrap_single_fragment(grid);
    if grid.kind != "grid" {
        return None;
    }
    let mut first = grid.children.first()?;
    while first.kind == "fragment" {
        first = first.children.first()?;
    }
    if component_name(&first.kind) != Some("Card")
        || first.props.get("preview").and_then(wire_bool) != Some(true)
    {
        return None;
    }
    let heading = unwrap_single_fragment(heading);
    let caption = if matches!(heading.kind.as_str(), "row" | "hstack") {
        unwrap_single_fragment(heading.children.first()?)
    } else {
        heading
    };
    if component_name(&caption.kind) != Some("Text")
        || caption.props.get("role").and_then(wire_text) != Some("caption")
    {
        return None;
    }
    caption
        .props
        .get("value")
        .and_then(wire_text)
        .filter(|s| !s.is_empty())
}

fn unwrap_single_fragment(mut node: &Node) -> &Node {
    while node.kind == "fragment" && node.children.len() == 1 {
        if let Some(child) = node.children.first() {
            node = child;
        } else {
            break;
        }
    }
    node
}

fn list_item_author_key(node: &Node) -> Option<String> {
    fn unwrap_opt(v: &WireVal) -> Option<&WireVal> {
        match v {
            WireVal::Opt(Some(inner)) => unwrap_opt(inner),
            WireVal::Opt(None) => None,
            other => Some(other),
        }
    }
    fn map_get<'a>(m: &'a [(WireVal, WireVal)], key: &str) -> Option<&'a WireVal> {
        m.iter()
            .find(|(k, _)| matches!(k, WireVal::Text(s) if s == key))
            .map(|(_, v)| v)
    }
    let val = node.props.get("author").and_then(unwrap_opt)?;
    match val {
        WireVal::Actor(a) => {
            let id = format!("{:?}", a.id);
            if !id.is_empty() {
                Some(id)
            } else if !a.name.trim().is_empty() {
                Some(a.name.trim().to_owned())
            } else {
                None
            }
        }
        WireVal::Text(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        WireVal::Map(m) => map_get(m, "id")
            .or_else(|| map_get(m, "name"))
            .or_else(|| map_get(m, "label"))
            .and_then(wire_text)
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_owned()),
        _ => None,
    }
}

/// Compare stored group identities before formatting. Two days can read alike,
/// and a long run of rows needs only one localized heading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListGroup<'a> {
    Words(&'a str),
    Calendar(&'a str),
    Due(&'a str),
    Done(&'a str),
    Tail(&'a str),
}

impl<'a> ListGroup<'a> {
    fn of(list: &'a Node, row: &'a Node) -> Option<Self> {
        fn text<'a>(node: &'a Node, prop: &str) -> Option<&'a str> {
            node.props
                .get(prop)
                .and_then(wire_text)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        }
        if crate::reconcile::flag(row, "tail") {
            return text(list, "tail_title").map(Self::Tail);
        }
        if let Some(date) = text(row, "group_date") {
            return Some(Self::Calendar(date));
        }
        let Some(group) = text(row, "group") else {
            return text(list, "ungrouped_title").map(Self::Words);
        };
        Some(if text(row, "group:as") != Some("date") {
            Self::Words(group)
        } else if crate::reconcile::flag(row, "group_done") {
            Self::Done(group)
        } else {
            Self::Due(group)
        })
    }

    fn write(self, out: &mut String) {
        use tilo_ui_base::format;
        let raw = match self {
            Self::Words(s) | Self::Tail(s) | Self::Calendar(s) | Self::Due(s) | Self::Done(s) => s,
        };
        if !matches!(self, Self::Words(_) | Self::Tail(_))
            && let Some(day) = tilo_formats::day_of(raw)
        {
            let today = tilo_ui_base::clock::today();
            let (label, tone) = match self {
                Self::Calendar(_) => (
                    format::day_heading_short(day),
                    if day == today { " today" } else { "" },
                ),
                Self::Done(_) => (format::day_done(day, today), ""),
                _ => {
                    let fact = format::day_fact(day, None, today);
                    (
                        fact.text,
                        if fact.tone == tilo_ui_base::widget::Tone::Danger {
                            " tone-danger"
                        } else {
                            ""
                        },
                    )
                }
            };
            let _ = write!(out, r#"<h3 class="w-list-group-head{tone}""#);
            // A check can leave the last completed row in place. Keep the
            // due date available without saying it is still overdue.
            if matches!(self, Self::Due(_)) {
                let _ = write!(
                    out,
                    r#" data-due-date="{}""#,
                    escape(&format::day_heading_short(day))
                );
            }
            let _ = write!(
                out,
                r#"><time datetime="{day}">{}</time></h3>"#,
                escape(&label)
            );
        } else {
            let tail = if matches!(self, Self::Tail(_)) {
                " data-tail"
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<h3 class="w-list-group-head"{tail}>{}</h3>"#,
                escape(raw)
            );
        }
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
    fn short_document_sections_save_space_at_each_ui_scale() {
        crate::i18n::ensure();
        let mut window = WebWindow::new((320, 568), Theme::dark());
        for scale in [1.0, 1.5] {
            let theme = Theme::dark().with_ui_scale(scale);
            let spacing = theme.tokens.spacing.rhythm;
            window.set_theme(theme);
            let mut blocks = Node::empty("stack", "document");
            blocks
                .props
                .insert("padding".into(), WireVal::text("sibling"));
            for (name, expected) in [("section", spacing.section), ("group", spacing.group)] {
                blocks.props.insert("gap".into(), WireVal::text(name));
                let mut html = String::new();
                window.render_node(Level::Root, &blocks, &mut html);
                assert!(html.contains(&format!("gap:min({expected}px,")), "{html}");
                assert!(
                    html.contains(&format!("padding:{}px;", spacing.sibling)),
                    "{html}"
                );
            }
        }
    }

    #[test]
    fn rows_and_columns_share_space_only_when_given_positive_weight() {
        crate::i18n::ensure();
        let window = WebWindow::new((320, 568), Theme::dark());
        for kind in ["row", "stack"] {
            let mut controls = Node::empty(kind, "position");
            for (value, grows) in [
                (WireVal::Int(0), false),
                (WireVal::Bool(false), false),
                (WireVal::Bool(true), true),
                (WireVal::Float(2.0), true),
            ] {
                controls.props.insert("fill".into(), value);
                let mut html = String::new();
                window.render_node(Level::Root, &controls, &mut html);
                assert_eq!(html.contains("flex:"), grows, "{html}");
                assert_eq!(
                    html.contains("width:100%"),
                    grows && kind == "row",
                    "{html}"
                );
            }
        }
    }

    #[test]
    fn a_portrait_keeps_its_fallback_and_never_fetches_an_imported_address() {
        crate::i18n::ensure();
        let window = WebWindow::new((320, 568), Theme::dark());
        let mut avatar = Node::empty("ui.Avatar", "member");
        avatar
            .props
            .insert("name".into(), WireVal::text("Ada Lovelace"));
        avatar
            .props
            .insert("status".into(), WireVal::text("focusing"));
        avatar.props.insert("call".into(), WireVal::Bool(true));
        for address in [
            "https://example.org/pixel",
            "tilo-blob://missing",
            "data:image/png;base64,AA==",
        ] {
            avatar
                .props
                .insert("picture".into(), WireVal::text(address));
            let mut html = String::new();
            window.render_node(Level::Root, &avatar, &mut html);
            assert!(
                html.contains(r#"aria-label="Ada Lovelace, busy""#),
                "{html}"
            );
            assert!(
                html.contains("data-call") && html.contains("AL</span>"),
                "{html}"
            );
            assert_eq!(
                html.contains(" src="),
                address.starts_with("data:"),
                "{html}"
            );
        }
    }

    #[test]
    fn a_field_names_its_controls_and_only_follows_an_explicit_destination() {
        use tilo_render_protocol::patch::Event;
        crate::i18n::ensure();
        let window = WebWindow::new((320, 568), Theme::dark());
        let mut field = Node::empty("field", "contact");
        field
            .props
            .insert("label".into(), WireVal::text("Work & home"));
        field
            .props
            .insert("help".into(), WireVal::text("Choose an address"));
        field
            .props
            .insert("error".into(), WireVal::text("Missing <recipient>"));
        let mut command = Node::empty("ui.Link", "accounts");
        command
            .props
            .insert("url".into(), WireVal::text("https://example.org"));
        command.events.insert("activate".into(), Event::default());
        field.children.push(command);
        for address in [
            "tel:*123#",
            "sms:100?body=hello",
            "mailto:a@example.org?bcc=b@example.org",
            "javascript:void(0)",
        ] {
            let mut link = Node::empty("ui.Link", address);
            link.props.insert("url".into(), WireVal::text(address));
            link.props
                .insert("label".into(), WireVal::text("Read only"));
            field.children.push(link);
        }
        let mut html = String::new();
        window.render_node(Level::Root, &field, &mut html);
        for text in [
            r#"aria-label="Work &amp; home""#,
            ">Work &amp; home</span>",
            "Choose an address",
            "Missing &lt;recipient&gt;",
            "<button ",
            r#"data-ev="activate""#,
        ] {
            assert!(html.contains(text), "{html}");
        }
        assert_eq!(html.matches("Read only").count(), 4);
        assert!(!html.contains("href="), "{html}");
    }

    #[test]
    fn a_single_trailing_switch_uses_the_visible_row_title_unless_named() {
        crate::i18n::ensure();
        let mut window = WebWindow::new((320, 568), Theme::dark());
        let mut row = Node::empty("ui.ListRow", "options");
        row.props
            .insert("title".into(), WireVal::text("Sound & alerts"));
        let mut part = Node::empty("part", "end");
        part.props.insert("name".into(), WireVal::text("trailing"));
        let mut fragment = Node::empty("fragment", "slot");
        fragment.children.push(Node::empty("ui.Toggle", "sound"));
        part.children.push(fragment);
        row.children.push(part);
        let render = |window: &WebWindow, row: &Node| {
            let mut html = String::new();
            window.render_node(Level::Root, row, &mut html);
            html
        };
        window.set_bound_local(Level::Root, "sound".into(), WireVal::Bool(true));
        let html = render(&window, &row);
        assert_eq!(html.matches("Sound &amp; alerts").count(), 2, "{html}");
        let input = html
            .split_once("<input ")
            .expect("a switch input")
            .1
            .split_once('>')
            .expect("end of input tag")
            .0;
        for attr in [
            r#"role="switch""#,
            r#"aria-label="Sound &amp; alerts""#,
            r#"data-k="sound""#,
            r#"data-a="toggle""#,
            " checked",
        ] {
            assert!(input.contains(attr), "{html}");
        }
        assert!(!input.contains("disabled") && !input.contains("tabindex"));
        window.set_bound_local(Level::Root, "sound".into(), WireVal::Bool(false));
        assert!(!render(&window, &row).contains(" checked"));
        row.children[0].children[0].children[0]
            .props
            .insert("label".into(), WireVal::text("Play sound"));
        assert!(render(&window, &row).contains(r#"aria-label="Play sound""#));
        row.children[0].children[0].children[0]
            .props
            .insert("accessible_name".into(), WireVal::text("Play chime"));
        assert!(render(&window, &row).contains(r#"aria-label="Play chime""#));
        row.children[0]
            .children
            .push(Node::empty("ui.Toggle", "alerts"));
        assert!(!render(&window, &row).contains(r#"aria-label="Sound &amp; alerts""#));
    }

    #[test]
    fn a_web_change_mark_opens_its_review_and_keeps_the_rows_action() {
        use tilo_render_protocol::patch::{Actor, Event, ResourceRef};
        crate::i18n::ensure();
        let mut window = WebWindow::new((320, 568), Theme::dark());
        let mut shell = Node::empty("ui.NavShell", "deck");
        let mut actions = Node::empty("part", "deck-actions");
        actions
            .props
            .insert("name".into(), WireVal::text("actions"));
        let mut mark = Node::empty("ui.ChangeMark", "recent");
        let mia = WireVal::Actor(Actor {
            id: tilo_actions::MemberId::Person("mia".into()).into(),
            name: "Mia & Co".into(),
            picture: None,
            hue: None,
        });
        mark.props.insert("by".into(), mia.clone());
        mark.props.insert("window".into(), WireVal::Bool(true));
        mark.props
            .insert("said".into(), WireVal::text("moved it to Today"));
        let mut content = Node::empty("part", "review");
        content
            .props
            .insert("name".into(), WireVal::text("content"));
        let mut row = Node::empty("ui.ChangeMark", "one");
        row.props.insert("by".into(), mia);
        row.props
            .insert("said".into(), WireVal::text("updated <Plan>"));
        row.events.insert("activate".into(), Event::default());
        content.children.push(row);
        mark.children.push(content);
        actions.children.push(mark);
        let mut primary = Node::empty("ui.Button", "new");
        primary
            .props
            .insert("role".into(), WireVal::text("primary"));
        primary.props.insert("label".into(), WireVal::text("New"));
        actions.children.push(primary);
        shell.children.push(actions);
        window.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "deck".into(),
                ty: "Deck".into(),
            },
            tree: shell,
            front: None,
            capture_protected: false,
        });

        let closed = window.render();
        assert!(
            closed.contains("Mia &amp; Co moved it to Today"),
            "{closed}"
        );
        assert!(
            closed.contains(r#"data-a="menu_toggle" data-k="recent""#),
            "{closed}"
        );
        assert!(
            !closed.contains("updated") && !closed.contains("w-overflow-menu"),
            "{closed}"
        );
        window.open_menu("recent");
        let open = window.render();
        assert!(open.contains(r#"aria-expanded="true""#), "{open}");
        assert!(open.contains("updated &lt;Plan&gt;"), "{open}");
        assert!(
            open.contains(r#"data-ev="activate" data-k="one""#),
            "{open}"
        );
        window.close_menus();
        assert_eq!(window.render(), closed);
    }

    #[test]
    fn web_rows_show_due_dates_without_recolouring_history_or_explicit_tones() {
        crate::i18n::ensure();
        let window = WebWindow::new((390, 844), Theme::light());
        let render = |row: &Node| {
            let mut html = String::new();
            window.render_node(Level::Root, row, &mut html);
            html
        };
        let mut row = Node::empty("ui.ListRow", "card");
        row.props
            .insert("title".into(), WireVal::text("Book the van"));
        row.props.insert("meta".into(), WireVal::text("2000-01-01"));
        assert!(render(&row).contains("w-row-meta tone-neutral"));
        row.props.insert("meta:as".into(), WireVal::text("date"));
        assert!(render(&row).contains("w-row-meta tone-danger"));
        row.props.insert("meta_done".into(), WireVal::Bool(true));
        assert!(render(&row).contains("w-row-meta tone-neutral"));
        row.props.remove("meta_done");
        row.props.insert("meta_tone".into(), WireVal::text("info"));
        assert!(render(&row).contains("w-row-meta tone-info"));
    }

    #[test]
    fn calendar_and_history_days_are_never_overdue_and_literal_titles_stay_literal() {
        let list = Node::empty("ui.VirtualList", "days");
        let mut row = Node::empty("ui.ListItem", "entry");
        let render = |row: &Node| {
            let mut html = String::new();
            if let Some(group) = ListGroup::of(&list, row) {
                group.write(&mut html);
            }
            html
        };
        let day = jiff::civil::date(2000, 1, 1);
        row.props
            .insert("group".into(), WireVal::text("2000-01-01"));
        assert!(render(&row).contains(">2000-01-01</h3>"));
        row.props.insert("group:as".into(), WireVal::text("date"));
        let due = render(&row);
        assert!(due.contains("tone-danger"));
        let date = tilo_ui_base::format::day_heading_short(day);
        assert!(due.contains(&format!(r#"data-due-date="{date}""#)));
        row.props.insert("group_done".into(), WireVal::Bool(true));
        let done = render(&row);
        assert!(done.contains(&tilo_ui_base::format::day_done_today(day)));
        assert!(!done.contains("tone-danger") && !done.contains("data-due-date"));
        row.props
            .insert("group_date".into(), WireVal::text("2000-01-01"));
        let calendar = render(&row);
        assert!(calendar.contains(&tilo_ui_base::format::day_heading_short(day)));
        assert!(!calendar.contains("tone-danger"));
    }

    #[test]
    fn document_tools_follow_the_visible_content_and_return_on_back() {
        crate::i18n::ensure();
        let mut window = WebWindow::new((390, 844), Theme::light());
        let editor = |key: &str, name: &str| {
            let mut shell = Node::empty("ui.NavShell", key);
            shell.props.insert("title".into(), WireVal::text(name));
            let mut leading = Node::empty("part", "tools");
            leading
                .props
                .insert("name".into(), WireVal::text("leading"));
            let mut tool = Node::empty("ui.Button", name);
            tool.props.insert("label".into(), WireVal::text(name));
            leading.children.push(tool);
            shell.children.push(leading);
            shell
        };
        window.root = Some(editor("first", "Format original"));
        assert!(window.render().contains("Format original"));
        window.detail = Some(Node::empty("stack", "list"));
        let list = window.render();
        assert!(!list.contains("Format original"), "{list}");
        assert!(list.contains(r#"data-a="back""#));
        window.detail = Some(editor("second", "Format second"));
        let other = window.render();
        assert!(!other.contains("Format original"));
        assert!(other.contains("Format second"));
        window.detail = None;
        assert!(window.render().contains("Format original"));
    }

    #[test]
    fn a_window_keeps_related_commands_together_in_more() {
        use tilo_render_protocol::patch::{Event, ResourceRef};
        let mut window = WebWindow::new((640, 480), Theme::dark());
        let mut shell = Node::empty("ui.NavShell", "assistant");
        let mut actions = Node::empty("part", "commands");
        actions
            .props
            .insert("name".into(), WireVal::text("actions"));
        for (key, grouped) in [("Models", false), ("Rename", true), ("Archive", true)] {
            let mut button = Node::empty("ui.Button", key);
            button.props.insert("label".into(), WireVal::text(key));
            button
                .props
                .insert("in_menu".into(), WireVal::Bool(grouped));
            button
                .props
                .insert("group".into(), WireVal::text("Chats & tasks"));
            button.events.insert("press".into(), Event::default());
            actions.children.push(button);
        }
        shell.children.push(actions);
        window.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "assistant".into(),
                ty: "Assistant".into(),
            },
            tree: shell,
            front: None,
            capture_protected: false,
        });
        let html = window.render();
        let (before, group) = html
            .split_once(r#"<details class="w-menu-group">"#)
            .expect("a group");
        assert!(before.contains("Models"));
        let (rows, _) = group.split_once("</details>").expect("the group ends");
        assert!(rows.contains("Chats &amp; tasks"));
        assert!(rows.contains(r#"data-k="Rename""#) && rows.contains(r#"data-k="Archive""#));
        assert_eq!(rows.matches(r#"data-ev="press""#).count(), 2);
    }

    #[test]
    fn the_header_exposes_the_documents_menu_even_without_other_actions() {
        use tilo_render_protocol::patch::{Event, ResourceRef};
        let mut window = WebWindow::new((320, 568), Theme::dark());
        let mut shell = Node::empty("ui.NavShell", "channel");
        let mut slot = Node::empty("part", "commands");
        slot.props.insert("name".into(), WireVal::text("menu"));
        let mut menu = Node::empty("ui.ContextMenu", "channel-menu");
        for (key, disabled) in [("Rename", false), ("Archive", true)] {
            let mut row = Node::empty("ui.MenuItem", key);
            row.props.insert("label".into(), WireVal::text(key));
            row.props.insert("disabled".into(), WireVal::Bool(disabled));
            row.events.insert("choose".into(), Event::default());
            menu.children.push(row);
        }
        slot.children.push(menu);
        shell.children.push(slot);
        window.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "studio".into(),
                ty: "TextChannel".into(),
            },
            tree: shell,
            front: None,
            capture_protected: false,
        });
        let html = window.render();
        assert_eq!(html.matches("w-overflow-menu").count(), 1, "{html}");
        assert!(
            html.contains(r#"data-ev="choose" data-k="Rename""#),
            "{html}"
        );
        assert!(html.contains("disabled><span>Archive</span>"), "{html}");
        assert_eq!(html.matches(r#"data-ev="choose""#).count(), 1);
    }

    #[test]
    fn a_menu_distinguishes_checked_and_unchecked_choices_from_commands() {
        let window = WebWindow::new((320, 568), Theme::dark());
        for (checked, role) in [
            (None, r#"role="menuitem""#),
            (
                Some(false),
                r#"role="menuitemcheckbox" aria-checked="false""#,
            ),
            (Some(true), r#"role="menuitemcheckbox" aria-checked="true""#),
        ] {
            let mut item = Node::empty("ui.MenuItem", "choice");
            item.props.insert("label".into(), WireVal::text("Project"));
            if let Some(state) = checked {
                item.props.insert("checked".into(), WireVal::Bool(state));
            }
            let mut html = String::new();
            window.render_part_component(Level::Root, "MenuItem", &item, None, &mut html);
            assert!(html.contains(role), "{html}");
            assert_eq!(html.contains("<svg"), checked == Some(true), "{html}");
        }
    }

    #[test]
    fn only_the_current_notice_can_offer_undo() {
        let mut window = WebWindow::new((320, 568), Theme::dark());
        let notice = |text: &str, undo| ToUi::Notice {
            words: Words::Plain(text.to_owned()),
            kind: NoticeKind::Info,
            undo,
        };
        window.apply(notice("Archived", true));
        assert!(window.render().contains("w-notice-undo"));
        window.apply(notice("Archived", false));
        assert!(!window.render().contains("w-notice-undo"));
        window.apply(notice("Restored", true));
        let html = window.render();
        assert!(!html.contains("Archived"));
        assert!(html.contains("Restored"));
        window.apply(notice("", false));
        assert!(!window.render().contains("w-notices"));
    }

    #[test]
    fn tree_in_place_reports_the_current_typed_selection_without_opening_a_second_page() {
        use tilo_render_protocol::patch::{Event, ResourceRef};

        let mut window = WebWindow::new((1280, 800), Theme::light());
        let mut tree = Node::empty("ui.TreeView", "outline");
        tree.events.insert("select".into(), Event::default());
        let item = ResourceRef {
            id: "book/note-b".into(),
            ty: "Note".into(),
        };
        tree.props.insert(
            "selection".into(),
            WireVal::List(vec![WireVal::Ref(item.clone())]),
        );
        let mut row = Node::empty("ui.TreeViewNode", "second");
        row.props.insert("label".into(), WireVal::text("Map"));
        row.props.insert("item".into(), WireVal::Ref(item.clone()));
        row.props.insert("navigates".into(), WireVal::Bool(false));
        window.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "book".into(),
                ty: "Notebook".into(),
            },
            tree,
            front: None,
            capture_protected: false,
        });
        let keys = (Level::Root, "outline".to_owned());
        let mut fragment = Node::empty("fragment", "loop/item");
        fragment.children.push(row);
        window.rows.insert(
            keys.clone(),
            RowWindow {
                start: 0,
                total: 1,
                rows: vec![fragment],
            },
        );
        let html = window.render();
        assert!(
            html.contains(r#"data-ev="select" data-ev-val="outline""#),
            "{html}"
        );
        assert!(html.contains(r#"aria-selected="true""#));
        assert!(!html.contains("data-open"));
        assert_eq!(
            window.tree_selection("outline", "second"),
            Some((Level::Root, WireVal::Ref(item)))
        );
        assert!(window.tree_selection("other", "second").is_none());
        window.rows.remove(&keys);
        assert!(window.tree_selection("outline", "second").is_none());
    }

    fn quick_entry_controls() -> (Node, Node) {
        use tilo_render_protocol::patch::{Binding, Event, Invocation};
        let event = |whole| Event {
            invokes: Some(Invocation {
                resource: "work".into(),
                action: "add".into(),
                key: None,
                press: None,
                whole,
            }),
            ..Event::default()
        };
        let mut button = Node::empty("ui.Button", "add");
        button.props.insert("role".into(), WireVal::text("primary"));
        button
            .props
            .insert("label".into(), WireVal::text("Neue Aufgabe"));
        button.events.insert("press".into(), event(false));
        let mut field = Node::empty("ui.TextInput", "draft");
        field.props.insert("entry".into(), WireVal::Bool(true));
        field.events.insert("submit".into(), event(true));
        field.binding = Some(Binding {
            field: None,
            kind: None,
            name: "text".into(),
        });
        for node in [&mut button, &mut field] {
            node.props.insert("key".into(), WireVal::text("Ctrl+n"));
        }
        (button, field)
    }

    fn entry_page(children: Vec<Node>) -> Node {
        Node {
            children,
            ..Node::empty("fragment", "board")
        }
    }

    #[test]
    fn the_primary_and_its_entry_share_a_page_scoped_shortcut() {
        crate::i18n::ensure();
        let mut window = WebWindow::new((800, 600), Theme::light());
        let (button, field) = quick_entry_controls();
        let page = entry_page(vec![button, field]);
        window.root = Some(page.clone());
        let html = window.render();
        assert_eq!(html.matches(r#"data-entry-key="root:draft""#).count(), 2);
        window.detail = Some(page);
        let html = window.render();
        assert_eq!(html.matches(r#"data-entry-key="detail:draft""#).count(), 2);
        assert!(!html.contains("root:draft"));
    }

    #[test]
    fn a_shortcut_alone_never_pairs_a_primary_with_a_field() {
        crate::i18n::ensure();
        let mut window = WebWindow::new((800, 600), Theme::light());
        for (resource, action, key) in [
            ("other", "add", None),
            ("work", "remove", None),
            ("work", "add", Some("other")),
        ] {
            let (button, mut field) = quick_entry_controls();
            for call in field
                .events
                .values_mut()
                .filter_map(|event| event.invokes.as_mut())
            {
                call.resource = resource.into();
                call.action = action.into();
                call.key = key.map(str::to_owned);
            }
            window.root = Some(entry_page(vec![button, field]));
            assert_eq!(window.render().matches("data-entry-key").count(), 1);
        }
        let (button, mut field) = quick_entry_controls();
        window.root = Some(entry_page(vec![button.clone()]));
        assert!(!window.render().contains("data-entry-key"));
        let second = Node {
            key: "second".into(),
            ..field.clone()
        };
        window.root = Some(entry_page(vec![button.clone(), field.clone(), second]));
        assert!(window.render().contains(r#"data-entry-key="root:""#));
        let mut stored = field.clone();
        if let Some(binding) = &mut stored.binding {
            binding.field = Some(("work".into(), "title".into()));
        }
        window.root = Some(entry_page(vec![button.clone(), stored]));
        assert_eq!(window.render().matches("data-entry-key").count(), 1);
        field.binding = None;
        window.root = Some(entry_page(vec![button, field]));
        assert_eq!(window.render().matches("data-entry-key").count(), 1);
    }

    #[test]
    fn switching_notes_does_not_render_the_previous_title_while_waiting_for_values() {
        use tilo_render_protocol::patch::{Binding, ResourceRef};

        let mut window = WebWindow::new((390, 844), Theme::light());
        let open = |id: &str| {
            let mut tree = Node::empty("ui.TextInput", "title");
            tree.binding = Some(Binding {
                field: Some((id.into(), "title".into())),
                kind: Some("tl.so.tilo.notes.Note".into()),
                name: "Title".into(),
            });
            ToUi::Open {
                level: Level::Root,
                target: ResourceRef {
                    id: id.into(),
                    ty: "tl.so.tilo.notes.Note".into(),
                },
                tree,
                front: None,
                capture_protected: false,
            }
        };
        let title = |value: &str| ToUi::Bound {
            level: Level::Root,
            key: "title".into(),
            value: WireVal::Text(value.into()),
            acked: 0,
        };
        window.apply(open("first"));
        window.apply(title("First note"));
        assert!(window.render().contains("First note"));
        window.apply(open("second"));
        let waiting = window.render();
        assert!(waiting.contains("<input"));
        assert!(!waiting.contains("First note"));
        assert!(waiting.contains(r#"data-record="second""#));
        assert!(waiting.contains(r#"data-field="title""#));
        window.apply(title("Second note"));
        assert!(window.render().contains("Second note"));
    }

    #[test]
    fn switching_channels_or_threads_scopes_unbound_and_state_bound_composers() {
        use tilo_render_protocol::patch::{Binding, ResourceRef};

        let mut window = WebWindow::new((390, 844), Theme::light());
        let open_composer = |id: &str, ty: &str, binding: Option<Binding>| {
            let mut tree = Node::empty("ui.RichInput", "composer");
            tree.binding = binding;
            ToUi::Open {
                level: Level::Detail,
                target: ResourceRef {
                    id: id.into(),
                    ty: ty.into(),
                },
                tree,
                front: None,
                capture_protected: false,
            }
        };
        let state_binding = |name: &str| {
            Some(Binding {
                field: None,
                kind: None,
                name: name.into(),
            })
        };

        // Channel 1 with a view-state-bound composer (as in Chat's `state typed: RichText`).
        window.apply(open_composer(
            "chan-1",
            "tl.so.tilo.chat.TextChannel",
            state_binding("Typed"),
        ));
        window.apply(ToUi::Bound {
            level: Level::Detail,
            key: "composer".into(),
            value: WireVal::Text("Channel one draft".into()),
            acked: 0,
        });
        let first_html = window.render();
        assert!(first_html.contains("Channel one draft"));
        assert!(first_html.contains(r#"data-record="chan-1""#));
        assert!(first_html.contains(r#"data-field="Typed""#));

        // Switching to Channel 2 updates `data-record` and clears the buffered draft immediately.
        window.apply(open_composer(
            "chan-2",
            "tl.so.tilo.chat.TextChannel",
            state_binding("Typed"),
        ));
        let second_html = window.render();
        assert!(second_html.contains("<textarea"));
        assert!(!second_html.contains("Channel one draft"));
        assert!(second_html.contains(r#"data-record="chan-2""#));

        // Switching to a Thread with a completely unbound composer still scopes `data-record`.
        window.apply(open_composer("thread-1", "tl.so.tilo.chat.Thread", None));
        let thread_html = window.render();
        assert!(thread_html.contains("<textarea"));
        assert!(thread_html.contains(r#"data-record="thread-1""#));
        assert!(!thread_html.contains("data-field="));

        // Switching between distinct state bindings on the same resource updates `data-field`.
        window.apply(open_composer(
            "assistant-root",
            "tl.so.tilo.assistant.Assistant",
            state_binding("Main draft"),
        ));
        assert!(window.render().contains(r#"data-field="Main draft""#));
        window.apply(open_composer(
            "assistant-root",
            "tl.so.tilo.assistant.Assistant",
            state_binding("Thread draft"),
        ));
        let switched_state_html = window.render();
        assert!(switched_state_html.contains(r#"data-record="assistant-root""#));
        assert!(switched_state_html.contains(r#"data-field="Thread draft""#));
    }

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

    #[test]
    fn rich_input_renders_bound_rich_text_and_day_divider_never_says_overdue() {
        use tilo_render_protocol::patch::{Binding, ResourceRef};

        let mut window = WebWindow::new((1280, 800), Theme::dark());
        let mut tree = Node::empty("ui.RichInput", "composer");
        tree.binding = Some(Binding {
            field: None,
            kind: None,
            name: "Typed".into(),
        });
        window.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "assistant-1".into(),
                ty: "tl.so.tilo.assistant.Assistant".into(),
            },
            tree,
            front: None,
            capture_protected: false,
        });
        let rich = tilo_render_protocol::patch::rich::RichText {
            blocks: vec![tilo_render_protocol::patch::rich::Block {
                kind: "paragraph".into(),
                text: "Hi".into(),
                ..tilo_render_protocol::patch::rich::Block::default()
            }],
            ..tilo_render_protocol::patch::rich::RichText::default()
        };
        window.apply(ToUi::Bound {
            level: Level::Root,
            key: "composer".into(),
            value: WireVal::Rich(rich),
            acked: 0,
        });
        let html = window.render();
        assert!(
            html.contains(">Hi</textarea>"),
            "RichInput must render bound WireVal::Rich text so first keystrokes are never wiped: {html}"
        );

        // Day divider for yesterday must be a conversation day label ("Yesterday"), never "Overdue since ...".
        let today = jiff::civil::date(2026, 12, 14);
        let yesterday = jiff::civil::date(2026, 12, 13);
        let older = jiff::civil::date(2026, 11, 20);
        let today_label = format_day_divider_from(today, today);
        let yesterday_label = format_day_divider_from(yesterday, today);
        let older_label = format_day_divider_from(older, today);
        assert!(
            !yesterday_label.contains("Overdue") && !yesterday_label.contains("Überfällig"),
            "yesterday day divider must never say Overdue: {yesterday_label}"
        );
        assert_ne!(today_label, yesterday_label);
        assert!(!older_label.is_empty());

        // Auto-generated browser device labels must never appear as a person's display name.
        assert!(is_generated_browser_device_label("Chrome on Linux"));
        assert!(is_generated_browser_device_label("Firefox on macOS"));
        assert!(is_generated_browser_device_label("Browser"));
        assert!(!is_generated_browser_device_label("Quinten"));
        assert!(!is_generated_browser_device_label("Ada Lovelace"));
    }

    #[test]
    fn nav_list_renders_multi_level_parent_tree_in_preorder_with_tree_depths() {
        use tilo_render_protocol::patch::ResourceRef;

        let make_nav_item = |key: &str, label: &str, parent: Option<&str>| {
            let mut n = Node::empty("ui.NavItem", key);
            n.props.insert("key".into(), WireVal::Text(key.into()));
            n.props.insert("label".into(), WireVal::Text(label.into()));
            if let Some(p) = parent {
                n.props.insert("parent".into(), WireVal::Text(p.into()));
            }
            n
        };

        // Intentionally interleave another root sibling before nested children so the test proves
        // hierarchical pre-order placement directly beneath each parent.
        let mut section = Node::empty("ui.NavSection", "sec-chats");
        section
            .props
            .insert("title".into(), WireVal::Text("Chats".into()));
        section
            .props
            .insert("summary".into(), WireVal::text("Work & <home>"));
        section
            .props
            .insert("collapsible".into(), WireVal::Bool(true));
        section.children = vec![
            make_nav_item("/chat", "Main chat", None),
            make_nav_item("/other-root", "Second root", None),
            make_nav_item("/sub/a", "Sub-agent A", Some("/chat")),
            make_nav_item("/sub/a/1", "Grandchild A1", Some("/sub/a")),
            make_nav_item("/sub/a/1/x", "Great-grandchild A1x", Some("/sub/a/1")),
            make_nav_item("/sub/b", "Sub-agent B", Some("/chat")),
        ];

        let mut nav_list = Node::empty("ui.NavList", "nav");
        nav_list
            .props
            .insert("selected".into(), WireVal::Text("/sub/a/1".into()));
        nav_list.children = vec![section];

        let mut win = WebWindow::new((1280, 800), Theme::dark());
        win.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "assistant".into(),
                ty: "Root".into(),
            },
            tree: nav_list,
            front: None,
            capture_protected: false,
        });

        let html = win.render();
        let summary = html
            .find("Work &amp; &lt;home&gt;")
            .expect("escaped summary");
        let body = html
            .find(r#"<div class="w-nav-sec-items">"#)
            .expect("folding places");
        assert!(html.find("</details>").expect("disclosure") < body);
        assert!(body < summary && summary < html.find("Main chat").expect("first place"));
        assert!(html.contains("data-theme=\"dark\""), "HTML: {html}");
        assert!(
            html.contains(r#"data-tree-depth="0""#)
                && html.contains(r#"data-tree-depth="1""#)
                && html.contains(r#"data-tree-depth="2""#)
                && html.contains(r#"data-tree-depth="3""#),
            "expected depths 0..=3 in rendered HTML: {html}"
        );
        assert!(
            html.contains("tree-child")
                && html.contains("--tree-depth:2")
                && html.contains("--tree-depth:3"),
            "expected tree-child class and --tree-depth CSS variable: {html}"
        );

        let pos_main = html.find("Main chat").expect("Main chat");
        let pos_sub_a = html.find("Sub-agent A").expect("Sub-agent A");
        let pos_grand = html.find("Grandchild A1").expect("Grandchild A1");
        let pos_great = html
            .find("Great-grandchild A1x")
            .expect("Great-grandchild A1x");
        let pos_sub_b = html.find("Sub-agent B").expect("Sub-agent B");
        let pos_other = html.find("Second root").expect("Second root");

        assert!(
            pos_main < pos_sub_a
                && pos_sub_a < pos_grand
                && pos_grand < pos_great
                && pos_great < pos_sub_b
                && pos_sub_b < pos_other,
            "children must render in hierarchical pre-order directly beneath their parent before later root siblings: {html}"
        );
    }

    #[test]
    fn a_transcript_dates_the_day_and_times_each_message() {
        use tilo_render_protocol::patch::{Actor, ResourceRef};
        use tilo_ui_base::format;
        let mut window = WebWindow::new((390, 720), Theme::dark());
        let mut list = Node::empty("ui.VirtualList", "chat");
        list.props
            .insert("unseen_from".into(), WireVal::Text("a".into()));
        window.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "chat".into(),
                ty: "Root".into(),
            },
            tree: list,
            front: None,
            capture_protected: false,
        });
        let mut rows = Vec::new();
        let mut times = Vec::new();
        for (key, name, minute) in [("a", "Ada", 1), ("b", "Ada", 2), ("c", "Mia", 9)] {
            let mut msg = Node::empty("ui.ListItem", key);
            msg.props.insert(
                "item".into(),
                WireVal::Ref(ResourceRef {
                    id: key.into(),
                    ty: "Message".into(),
                }),
            );
            msg.props.insert(
                "author".into(),
                WireVal::Actor(Actor {
                    id: tilo_actions::MemberId::Person(name.into()).into(),
                    name: name.into(),
                    picture: None,
                    hue: None,
                }),
            );
            let at = jiff::civil::date(2020, 5, 10).at(12, minute, 0, 0);
            msg.props
                .insert("time".into(), WireVal::Text(at.to_string()));
            rows.push(msg);
            times.push(at);
        }
        window.apply(ToUi::Rows {
            level: Level::Root,
            list: "chat".into(),
            len: 3,
            start: 0,
            keys: vec![],
            rows,
        });
        let html = window.render();
        assert_eq!(html.matches(r#"class="w-day-sep""#).count(), 1);
        assert_eq!(html.matches(r#"class="w-msg-head""#).count(), 2);
        let day = format_day_divider(times[0].date());
        let label = ui::widget::section_divider::day_with_unread(&day);
        assert!(html.contains(&format!(
            r#"data-unread role="separator"><span>{}</span>"#,
            escape(&label)
        )));
        for at in times {
            assert!(html.contains(&format!(
                r#"title="{}">{}</time>"#,
                format::timestamp(&at),
                format::time_of(&at)
            )));
        }
    }

    #[test]
    fn context_menus_touch_actions_and_drag_drop_emit_expected_hooks() {
        use tilo_render_protocol::patch::{Actor, ResourceRef};

        let mut nav_item = Node::empty("ui.NavItem", "thread-1");
        nav_item
            .props
            .insert("label".into(), WireVal::Text("Weekly plan".into()));
        let mut menu_part = Node::empty("part", "thread-1-menu");
        menu_part
            .props
            .insert("name".into(), WireVal::Text("menu".into()));
        let mut rename_item = Node::empty("ui.MenuItem", "rename-1");
        rename_item
            .props
            .insert("label".into(), WireVal::Text("Rename".into()));
        let mut delete_item = Node::empty("ui.MenuItem", "delete-1");
        delete_item
            .props
            .insert("label".into(), WireVal::Text("Delete".into()));
        delete_item
            .props
            .insert("destructive".into(), WireVal::Bool(true));
        menu_part.children = vec![rename_item, delete_item];
        nav_item.children = vec![menu_part];

        let mut msg = Node::empty("ui.ListItem", "msg-1");
        msg.props.insert(
            "author".into(),
            WireVal::Actor(Actor {
                id: tilo_actions::MemberId::Person("ada".into()).into(),
                name: "Ada".into(),
                picture: None,
                hue: None,
            }),
        );
        let mut toolbar = Node::empty("ui.HoverToolbar", "tb-1");
        let mut reply_btn = Node::empty("ui.Button", "reply-1");
        reply_btn
            .props
            .insert("label".into(), WireVal::Text("Reply".into()));
        toolbar.children = vec![reply_btn];
        msg.children = vec![toolbar];

        let mut drag = Node::empty("ui.DragSource", "drag-1");
        drag.props
            .insert("resource".into(), WireVal::Text("notes/n1".into()));
        drag.props
            .insert("title".into(), WireVal::Text("Meeting notes".into()));
        let drop_target = Node::empty("ui.DropTarget", "dt-1");
        let mut drop_zone = Node::empty("ui.DropZone", "dz-1");
        drop_zone
            .props
            .insert("title".into(), WireVal::Text("Drop files".into()));

        let mut col = Node::empty("column", "root-col");
        col.children = vec![nav_item, msg.clone(), drag, drop_target, drop_zone];

        let mut win = WebWindow::new((1280, 800), Theme::light());
        win.set_viewer_id(Some("ada"));
        win.apply(ToUi::Open {
            level: Level::Root,
            target: ResourceRef {
                id: "assistant".into(),
                ty: "Root".into(),
            },
            tree: col,
            front: None,
            capture_protected: false,
        });
        let mut continuation = String::new();
        win.render_list_item(
            Level::Root,
            &msg,
            ItemContext::Message {
                at: jiff::civil::date(2020, 5, 10).at(12, 1, 0, 0),
                grouped: true,
            },
            &mut continuation,
        );
        assert!(continuation.contains("w-msg-more") && continuation.contains("reply-1"));
        assert!(!continuation.contains("w-msg-head"));

        win.open_menu("thread-1");

        let html = win.render();
        assert!(html.contains(r#"data-ctx-menu="thread-1""#), "HTML: {html}");
        assert!(html.contains("w-nav-item-more"), "HTML: {html}");
        assert!(
            html.contains(r#"w-ctx-popup" role="menu" data-menu-for="thread-1""#)
                && html.contains("Rename")
                && html.contains("w-menu-item destructive"),
            "open_menu must render .w-ctx-popup with destructive item: {html}"
        );
        assert!(
            html.contains(r#"data-mine="1""#) && html.contains("w-msg-more"),
            "viewer message must keep data-mine=\"1\" and touch .w-msg-more button: {html}"
        );
        assert!(
            html.contains(r#"draggable="true""#)
                && html.contains(r#"data-resource="notes/n1""#)
                && html.contains(r#"data-title="Meeting notes""#)
                && html.matches(r#"data-drop-zone="1""#).count() >= 2,
            "DragSource/DropTarget/DropZone must emit semantic hooks: {html}"
        );
    }
}
