//! Thin WASM bridge connecting [`tilolang_window::ProtocolWindow`] to the unified
//! [`tilo_app_window::web_window::WebWindow`].
//!
//! Contains ZERO UI component rendering logic: every `ui.<Name>` component is rendered by its
//! co-located `impl WebRender for W` inside `crates/ui/*` through the single shared
//! `tilo_ui_base::component::Registry`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value as Json;
use tilo_app_window::web_window::WebWindow;
use tilo_render_protocol::patch::{
    self as wire, Answer, Level, ResourceRef, ToApp, ToUi, Transport as _, Value as WireVal,
};
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::value::Value as RtVal;
use tilolang_tilo::call::Callees;
use tilolang_tilo::meta::MetaExt as _;
use tilolang_tilo::task::Answered;
use tilolang_window::{EXCHANGES, OpenedFile, Opening, Packages, ProtocolWindow};

mod note;

/// How a web app's window is staged.
pub struct Staging<'a> {
    /// The scenario that fills its workspace first; `None` opens it empty, as a first launch does.
    pub scenario: Option<&'a str>,
    /// The layer a package with more than one root shows (`Shell`, `Layout`).
    pub root: Option<&'a str>,
    /// The size the window is laid out at, in logical pixels.
    pub viewport: (u32, u32),
    pub dark: bool,
    /// Where the workspace's resources open on the web, when the page stands behind one.
    pub link_home: Option<tilolang_tilo::share::LinkHome>,
    /// The file the page opened the app with.
    pub open: Option<OpenedFile<'a>>,
    /// The link the page opened the app with.
    pub link: Option<&'a str>,
    /// The signed-in person's id and display name (`invoker.principal()` in the view).
    pub viewer_id: Option<&'a str>,
    pub viewer_name: Option<&'a str>,
}

struct WebForeignInvoker {
    callees: Rc<Callees>,
    calls: Rc<RefCell<Vec<Json>>>,
    pending: Rc<RefCell<BTreeMap<String, Invocation>>>,
    next_call: Rc<Cell<u64>>,
}

fn alloc_call_id(next: &Cell<u64>) -> String {
    let id = next.get().wrapping_add(1).max(1);
    next.set(id);
    format!("web-call-{id}")
}

fn parse_wire_str(s: &str) -> WireVal {
    if let Ok(i) = s.parse::<i64>() {
        WireVal::Int(i)
    } else if let Ok(f) = s.parse::<f64>() {
        WireVal::Float(f)
    } else {
        WireVal::Text(s.to_owned())
    }
}

// A DOM string can be either typed text or a numeric control's data attribute.
// Use the same event declaration as the language checker before parsing digits.
fn fire_value(node: Option<&wire::Node>, event: &str, value: &Json) -> Option<WireVal> {
    match value {
        Json::String(text) => {
            let declared = node
                .and_then(tilo_app_window::adapter::description_of)
                .and_then(|desc| desc.event(event))
                .and_then(|event| event.value.as_ref());
            if matches!(declared, Some(tilo_ui_base::component::Type::Text)) {
                Some(WireVal::Text(text.clone()))
            } else {
                Some(parse_wire_str(text))
            }
        }
        Json::Null | Json::Object(_) => None,
        Json::Number(n) => n
            .as_i64()
            .map(WireVal::Int)
            .or_else(|| n.as_f64().map(WireVal::Float)),
        Json::Bool(b) => Some(WireVal::Bool(*b)),
        Json::Array(items) => Some(json_array_to_wire(items)),
    }
}

fn json_to_wire(v: &Json) -> WireVal {
    match v {
        Json::Null => WireVal::Text(String::new()),
        Json::Bool(b) => WireVal::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map(WireVal::Int)
            .or_else(|| n.as_f64().map(WireVal::Float))
            .unwrap_or(WireVal::Float(0.0)),
        Json::String(s) => WireVal::Text(s.clone()),
        Json::Array(items) => json_array_to_wire(items),
        Json::Object(_) => WireVal::Text(v.to_string()),
    }
}

fn json_array_to_wire(items: &[Json]) -> WireVal {
    WireVal::List(items.iter().map(json_to_wire).collect())
}

fn flatten_enums(val: &mut Json) {
    match val {
        Json::Object(map) => {
            if let (Some(Json::String(_)), Some(Json::String(variant))) =
                (map.get("enum"), map.get("variant"))
            {
                let empty_fields = map
                    .get("fields")
                    .and_then(Json::as_object)
                    .is_none_or(serde_json::Map::is_empty);
                if empty_fields {
                    let short = variant.rsplit('.').next().unwrap_or(variant);
                    *val = Json::String(short.replace('_', "-"));
                    return;
                }
            }
            for child in map.values_mut() {
                flatten_enums(child);
            }
        }
        Json::Array(items) => {
            for item in items {
                flatten_enums(item);
            }
        }
        _ => {}
    }
}

impl Invoker for WebForeignInvoker {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        let call_id = alloc_call_id(&self.next_call);
        if let Ok(built) = self.callees.call(invocation) {
            let app = built.get("app").and_then(Json::as_str).unwrap_or("");
            let resource = built.get("resource").and_then(Json::as_str).unwrap_or(app);
            let action = built.get("action").and_then(Json::as_str).unwrap_or("");
            let mut argument = built
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            flatten_enums(&mut argument);
            self.calls.borrow_mut().push(serde_json::json!({
                "call_id": call_id,
                "app": app,
                "provider": built.get("provider"),
                "workspace": built.get("workspace"),
                "resource": resource,
                "action": action,
                "argument": argument,
            }));
        } else {
            match invocation {
                Invocation::Action {
                    app, name, target, ..
                } => {
                    let resource = target
                        .as_ref()
                        .map_or_else(|| app.to_string(), tilolang_runtime::ResourceRef::id_string);
                    let mut argument = Json::Object(invocation.api_arguments());
                    flatten_enums(&mut argument);
                    self.calls.borrow_mut().push(serde_json::json!({
                        "call_id": call_id,
                        "app": app,
                        "resource": resource,
                        "action": name,
                        "argument": argument,
                    }));
                }
                Invocation::Edit {
                    app,
                    target,
                    field,
                    value,
                    ..
                } => {
                    let val = tilolang_runtime::value::to_argument(value).unwrap_or_default();
                    self.calls.borrow_mut().push(serde_json::json!({
                        "call_id": call_id,
                        "app": app,
                        "resource": target.id_string(),
                        "action": format!("edit:{field}"),
                        "argument": val,
                    }));
                }
            }
        }
        self.pending
            .borrow_mut()
            .insert(call_id.clone(), invocation.clone());
        Invoked::Pending(call_id)
    }

    fn call(&self, address: &str, arguments: &Json) -> Invoked {
        let call_id = alloc_call_id(&self.next_call);
        let (resource, action) = address.split_once('#').unwrap_or((address, ""));
        let app = resource.split('/').next().unwrap_or(resource);
        self.calls.borrow_mut().push(serde_json::json!({
            "call_id": call_id,
            "app": app,
            "resource": resource,
            "action": action,
            "address": address,
            "argument": arguments.clone(),
        }));
        Invoked::Pending(call_id)
    }
}

/// A turn can answer a simple decision for this viewer. Leave device prompts,
/// pickers and editable questions to the system view that collects their inputs.
fn inline_approval(
    item: tilolang_tilo::invocations::Invocation,
    workspace: &str,
    id: &str,
    viewer: &str,
) -> Option<tilolang_tilo::invocations::Invocation> {
    let a = item.asked.as_deref()?;
    if item.id.as_deref() != Some(id)
        || item.person.as_deref() != Some(viewer)
        || a.workspace != workspace
        || a.record.workspace != workspace
        || a.record.record != id
        || a.record.device.is_some()
        || item.action.as_ref() != Some(&a.action)
        || !a.facts.choices.is_empty()
        || !a.facts.takes.is_empty()
        || !a.facts.form.is_empty()
        || a.facts.files.is_some()
        || a.facts.answered_by.is_some()
        || a.facts.retry.is_some()
        || a.facts.picture.is_some()
    {
        return None;
    }
    Some(tilolang_tilo::invocations::Invocation {
        id: item.id,
        status: item.status,
        by: item.by,
        asked: item.asked,
        started_ms: item.started_ms,
        remembered: item.remembered,
        ..Default::default()
    })
}

/// Rows fetched per virtual list window request.
const VIRTUAL_WINDOW: u32 = 200;

/// A single browser gesture may offer plain text. A timer, a reply or
/// a redraw outside that gesture cannot put anything on the clipboard.
#[derive(Clone, Default)]
struct GestureClipboard(Rc<Cell<Option<String>>>);

impl tilolang_runtime::clipboard::ClipboardHost for GestureClipboard {
    fn copy(&self, mime: &str, bytes: &[u8]) -> bool {
        if mime != "text/plain" {
            return false;
        }
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        self.0.set(Some(text.to_owned()));
        true
    }

    fn paste(&self, _: &[&str]) -> Option<(String, Vec<u8>)> {
        None
    }
}

/// One open tilolang app rendered through the unified `crates/ui/*` [`WebWindow`].
pub struct WebUiPage {
    picker: Option<(String, tilolang_runtime::view_instance::FileChoice)>,
    /// Only a signed workspace page forwards a resource composer's submission.
    workspace_calls: Option<Rc<Cell<u64>>>,
    pub(crate) media: BTreeMap<String, Vec<u8>>,
    packages: Rc<Packages>,
    protocol: ProtocolWindow,
    window: WebWindow,
    list_windows: BTreeMap<ListId, (u32, u32)>,
    delivery: Delivery,
    // Only lists the reader has paged away from their latest messages.
    // Refreshing a document invalidates the rows, not the reader's place.
    history_start: BTreeMap<(Level, String), u32>,
    activity: BTreeMap<String, tilolang_runtime::Invoked>,
    approvals: BTreeMap<String, tilolang_tilo::invocations::Invocation>,
    viewer_id: Option<String>,
    pub(crate) drag_workspace: Option<String>,
    store_generation: u64,
    history_page: Option<tilolang_runtime::ResourceRef>,
    foreign_calls: Rc<RefCell<Vec<Json>>>,
    pending_calls: Rc<RefCell<BTreeMap<String, Invocation>>>,
    callees: Rc<Callees>,
    reply_reads: BTreeSet<String>,
    shown_models: BTreeSet<String>,
}

type ListId = (Level, String);
type Pending = BTreeMap<ListId, (u32, u32, u64)>;

#[derive(Default)]
struct Delivery {
    // Only keys, scoped to this list and replaced on each accepted window.
    held: BTreeMap<ListId, BTreeSet<String>>,
    failed: BTreeSet<ListId>,
    stores: BTreeMap<ListId, u64>,
}

impl Delivery {
    fn forget(&mut self, key: &ListId) {
        self.held.remove(key);
        self.failed.remove(key);
        self.stores.remove(key);
    }
}

impl WebUiPage {
    fn request_window(
        &mut self,
        level: Level,
        list: String,
        start: u32,
        end: u32,
        pending: &mut Pending,
    ) {
        let id = (level, list.clone());
        let store = *self
            .delivery
            .stores
            .entry(id.clone())
            .or_insert(self.store_generation);
        pending.insert(id, (start, end, store));
        self.send_app(ToApp::Rows {
            level,
            list,
            start,
            end,
            open: None,
            menu: None,
            store,
        });
    }

    // WebWindow moves overlapping bodies by key, but takes a complete vector
    // verbatim. Check both shapes before handing it ownership of any row.
    fn accepts_rows(
        &self,
        id: &ListId,
        start: u32,
        len: u32,
        keys: &[String],
        rows: &[wire::Node],
    ) -> bool {
        let Some(view) = self.protocol.instance.view(id.0) else {
            return false;
        };
        let view = view.borrow();
        if view.list_len(&id.1) != Some(len as usize)
            || keys.len() > len.saturating_sub(start) as usize
            || !keys.iter().enumerate().all(|(offset, key)| {
                view.row_key(&id.1, (start as usize).saturating_add(offset))
                    .as_ref()
                    == Some(key)
            })
        {
            return false;
        }
        let ordered = keys.iter().collect::<BTreeSet<_>>();
        if ordered.len() != keys.len() {
            return false;
        }
        if rows.len() == keys.len() {
            return rows.iter().map(|row| &row.key).eq(keys);
        }
        let supplied = rows.iter().map(|row| &row.key).collect::<BTreeSet<_>>();
        supplied.len() == rows.len()
            && supplied.is_subset(&ordered)
            && keys.iter().all(|key| {
                supplied.contains(key)
                    || self
                        .delivery
                        .held
                        .get(id)
                        .is_some_and(|held| held.contains(key))
            })
    }

    fn retire_level(&mut self, level: Level, pending: &mut Pending) {
        pending.retain(|(lvl, _), _| *lvl != level);
        self.list_windows.retain(|(lvl, _), _| *lvl != level);
        self.delivery.stores.retain(|(lvl, _), _| *lvl != level);
        self.delivery.held.retain(|(lvl, _), _| *lvl != level);
        self.delivery.failed.retain(|(lvl, _)| *lvl != level);
    }

    fn apply_reply(&mut self, msg: ToUi, pending: &mut Pending) {
        match &msg {
            ToUi::Open { level, target, .. } => {
                if self.window.target_for(*level) != Some(target) {
                    self.history_start.retain(|(lvl, _), _| lvl != level);
                }
                self.retire_level(*level, pending);
            }
            ToUi::Close => {
                self.history_start
                    .retain(|(lvl, _), _| *lvl != Level::Detail);
                self.retire_level(Level::Detail, pending);
            }
            ToUi::RowsChanged {
                level,
                list,
                changes,
                ..
            } => {
                let id = (*level, list.clone());
                if changes
                    .iter()
                    .any(|change| matches!(change, wire::RowChange::Reset))
                {
                    pending.remove(&id);
                    self.list_windows.remove(&id);
                    self.delivery.forget(&id);
                } else if let Some(held) = self.delivery.held.get_mut(&id) {
                    // After structural edits the prior key set is no longer evidence.
                    if changes
                        .iter()
                        .any(|change| !matches!(change, wire::RowChange::Changed { .. }))
                    {
                        held.clear();
                        self.delivery.stores.remove(&id);
                        self.store_generation = self.store_generation.saturating_add(1);
                    }
                }
            }
            ToUi::Rows {
                level,
                list,
                len,
                start,
                keys,
                rows,
            } => {
                let id = (*level, list.clone());
                let requested = pending.get(&id).copied();
                if let Some((first, end, generation)) = requested {
                    if self.delivery.stores.get(&id) != Some(&generation)
                        || first != *start
                        || keys.len() != end.min(*len).saturating_sub(first) as usize
                    {
                        return;
                    }
                } else if *start != 0
                    || !self.window.virtual_list_keys().contains(&id)
                    || (*len != 0 && keys.is_empty())
                    || self
                        .window
                        .row_window(*level, list)
                        .is_some_and(|(first, _, _)| first != 0)
                {
                    return;
                }
                if !self.accepts_rows(&id, *start, *len, keys, rows) {
                    return;
                }
                if let Some((first, end, _)) = requested {
                    pending.remove(&id);
                    self.list_windows.insert(id.clone(), (first, end));
                }
                self.delivery.failed.remove(&id);
                self.delivery
                    .held
                    .insert(id, keys.iter().cloned().collect());
            }
            _ => {}
        }
        self.window.apply(msg);
    }

    /// The local FIFO drains before new requests are sent. No request crosses
    /// an exchange boundary. Never resend an action or spin on an oversized read.
    fn receive_windows(&mut self, pending: &mut Pending) -> bool {
        let mut received = false;
        while let Ok(Some(bytes)) = self.protocol.window_end.recv() {
            let Ok(batch) = wire::decode_batch::<ToUi>(&bytes) else {
                continue;
            };
            for msg in batch {
                self.apply_reply(msg, pending);
                received = true;
            }
        }
        if !pending.is_empty() {
            self.store_generation = self.store_generation.saturating_add(1);
            for key in pending.keys() {
                self.list_windows.remove(key);
                self.delivery.forget(key);
                self.delivery.failed.insert(key.clone());
            }
            pending.clear();
        }
        received
    }
}

impl WebUiPage {
    pub fn open(app: &str, packages: &Rc<Packages>, staging: Staging<'_>) -> Result<Self, String> {
        let theme = if staging.dark {
            tilo_ui_base::Theme::dark()
        } else {
            tilo_ui_base::Theme::light()
        };
        let mut opening = Opening::new(staging.viewport, theme.clone());
        if let Some(id) = staging.viewer_id.filter(|s| !s.is_empty()) {
            let name = staging
                .viewer_name
                .filter(|s| !s.is_empty())
                .unwrap_or("You");
            opening.me = (id, name);
        }
        // A page opens the package's screen. The launcher may open a different
        // view in a window (for example, the desktop's settings).
        if let Some(root) = staging.root {
            opening.root.root = Some(root.to_owned());
        } else if let Some((view, root)) = packages
            .compiled
            .iter()
            .find(|package| package.meta.app == app)
            .and_then(|package| package.meta.page_opening())
        {
            opening.root.root = Some(root);
            opening.root.view = Some(view);
        }
        opening.scenario = staging.scenario;
        opening.link_home = staging.link_home;
        opening.open = staging.open;
        opening.link = staging.link;

        let mut callees = Callees::default();
        for compiled in packages.compiled.iter() {
            callees
                .apps
                .insert(compiled.meta.app.clone(), compiled.meta.clone());
        }
        for meta in &packages.platform {
            callees.published.insert(meta.app.clone());
            callees.apps.insert(meta.app.clone(), meta.clone());
        }
        let callees = Rc::new(callees);

        let mut protocol = ProtocolWindow::open(app, packages, opening)?;
        protocol.instance.use_embedded_pages();
        protocol.instance.record_press_calls();
        let foreign_calls: Rc<RefCell<Vec<Json>>> = Rc::default();
        let pending_calls: Rc<RefCell<BTreeMap<String, Invocation>>> = Rc::default();
        let next_call: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        if let Some(host) = protocol.instance.host() {
            host.let_members_be_read_elsewhere();
            let calls = Rc::clone(&foreign_calls);
            let pending = Rc::clone(&pending_calls);
            let next_call = Rc::clone(&next_call);
            let inv_callees = Rc::clone(&callees);
            host.runtime().wrap_foreign_invoker(move |_inner| {
                Box::new(WebForeignInvoker {
                    callees: inv_callees,
                    calls,
                    pending,
                    next_call,
                })
            });
        }

        let mut window = WebWindow::new(staging.viewport, theme);
        window.set_viewer_id(staging.viewer_id);
        let mut page = Self {
            picker: None,
            workspace_calls: staging
                .viewer_id
                .filter(|id| !id.is_empty())
                .map(|_| next_call),
            media: BTreeMap::new(),
            packages: Rc::clone(packages),
            protocol,
            window,
            list_windows: BTreeMap::new(),
            delivery: Delivery::default(),
            history_start: BTreeMap::new(),
            activity: BTreeMap::new(),
            approvals: BTreeMap::new(),
            drag_workspace: None,
            viewer_id: staging
                .viewer_id
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
            store_generation: 1,
            history_page: None,
            foreign_calls,
            pending_calls,
            callees,
            reply_reads: BTreeSet::new(),
            shown_models: BTreeSet::new(),
        };
        page.offer_viewport();
        let _ = page.protocol.instance.take_pressed();
        page.foreign_calls.borrow_mut().clear();
        page.pending_calls.borrow_mut().clear();
        Ok(page)
    }

    pub(crate) fn media_for(&self, key: &str) -> Option<Vec<u8>> {
        let (_, node) = self.window.find_node(key)?;
        let image = match node.kind.as_str() {
            "ui.Avatar" | "ui.ListRow" => Some("picture"),
            "ui.Image" => Some("src"),
            _ => None,
        };
        if let Some(field) = image {
            use tilolang_runtime::blob::{SCHEME, media_of_file};
            use tilolang_tilo::instance::Platform as _;
            const LIMIT: u64 = 8 * 1024 * 1024;
            let picture = node.props.get(field)?;
            let source = match picture {
                WireVal::Opt(inner) => inner.as_deref()?,
                value => value,
            };
            let address = match source {
                WireVal::Text(address) => address,
                WireVal::Picture(picture) => &picture.src,
                _ => return None,
            };
            // A view can name a file of any size. Bound the read before
            // copying it into the page, and never return non-image content.
            let bytes =
                self.packages
                    .read_content_range(address.strip_prefix(SCHEME)?, 0, LIMIT + 1)?;
            return (u64::try_from(bytes.len()).ok()? <= LIMIT
                && media_of_file("", &bytes).starts_with("image/"))
            .then_some(bytes);
        }
        if !node.events.contains_key("act_play_pause") {
            return None;
        }
        let WireVal::Text(address) = node.props.get("source")? else {
            return None;
        };
        self.media.get(address.strip_prefix("pkg:")?).cloned()
    }

    /// Resume a suspended foreign call (`Invoked::Pending(call_id)`) once the daemon answers.
    pub fn answer_call(
        &mut self,
        call_id: &str,
        ok: bool,
        output: Option<Json>,
        error: Option<&str>,
    ) -> Result<String, String> {
        let invocation = self.pending_calls.borrow_mut().remove(call_id);
        let answered = if ok {
            let raw = output.unwrap_or(Json::Null);
            let wrapped = match &raw {
                Json::Object(map) if map.contains_key("value") || map.contains_key("resources") => {
                    raw
                }
                _ => serde_json::json!({ "value": raw }),
            };
            match invocation.as_ref() {
                Some(inv) => self.callees.answered(inv, Answered::Done(wrapped)),
                None => Invoked::Done(RtVal::Unit),
            }
        } else {
            Invoked::Failed(error.unwrap_or("The action did not complete").to_owned())
        };
        let res = self.protocol.instance.answer_call(call_id, answered);
        self.exchange();
        res?;
        Ok(self.render())
    }

    fn send_app(&mut self, msg: ToApp) {
        if let Ok(bytes) = wire::encode_batch(&[msg]) {
            let _ = self.protocol.window_end.send(bytes);
        }
    }

    fn exchange(&mut self) {
        let mut pending = BTreeMap::new();

        for turn in 0..EXCHANGES {
            let mut progress = self.protocol.step();
            progress |= self.receive_windows(&mut pending);

            let dirty = self.window.take_dirty_lists();
            if !dirty.is_empty() {
                self.store_generation = self.store_generation.saturating_add(1);
                for key in dirty {
                    self.delivery.forget(&key);
                    self.list_windows.remove(&key);
                }
            }
            let active_specs = self.window.virtual_list_specs();
            let active_set: BTreeSet<(Level, String)> = active_specs
                .iter()
                .map(|(lvl, k, _)| (*lvl, k.clone()))
                .collect();
            self.window.retain_active_rows(&active_set);
            self.list_windows.retain(|k, _| active_set.contains(k));
            self.history_start.retain(|k, _| active_set.contains(k));
            self.delivery.held.retain(|k, _| active_set.contains(k));
            self.delivery.stores.retain(|k, _| active_set.contains(k));
            self.delivery.failed.retain(|k| active_set.contains(k));
            for (level, list, follow_end) in active_specs {
                let key = (level, list.clone());
                let current = self.window.row_window(level, &list);
                let history = self.history_start.get(&key).copied();
                let follow = follow_end && history.is_none();
                let start = if !self.list_windows.contains_key(&key) {
                    history.unwrap_or_else(|| match current {
                        Some((_, _, total)) if follow => total.saturating_sub(VIRTUAL_WINDOW),
                        Some((start, _, _)) => start,
                        None => 0,
                    })
                } else if let Some((first, count, total)) = current
                    && ((follow && first.saturating_add(count) < total)
                        || (history.is_some() && first >= total && first > 0))
                {
                    // The initial fetch discovers the length. A shorter replacement
                    // can also have removed the entire page the reader was on.
                    self.history_start.remove(&key);
                    total.saturating_sub(VIRTUAL_WINDOW)
                } else {
                    continue;
                };
                let end = start.saturating_add(VIRTUAL_WINDOW);
                if self.list_windows.get(&key) != Some(&(start, end)) {
                    if self.delivery.failed.contains(&key) || turn.saturating_add(1) == EXCHANGES {
                        continue;
                    }
                    self.request_window(level, list, start, end, &mut pending);
                    progress = true;
                }
            }
            if !progress {
                break;
            }
        }
    }

    #[must_use]
    pub fn css(&self) -> String {
        self.window.css()
    }

    #[must_use]
    pub fn render(&self) -> String {
        self.window.render()
    }

    /// The rendered editor and the running instance must still agree. A root,
    /// a modal or a detail that outlived a read grant gives no document.
    pub(crate) fn active_document(&self) -> Option<Json> {
        let instance = &self.protocol.instance;
        if self.window.active_form().is_some()
            || self.window.active_ask().is_some()
            || [Level::Root, Level::Detail].into_iter().any(|level| {
                instance
                    .view(level)
                    .is_some_and(|view| view.borrow().capture_protected())
            })
        {
            return None;
        }
        let root = self.window.target_for(Level::Root)?;
        let targets = instance.shown_targets();
        let target = if let Some(detail) = instance.detail_target() {
            let shown = self.window.target_for(Level::Detail)?;
            if shown.id != detail.id_string() || shown.ty != detail.ty || root == shown {
                return None;
            }
            detail
        } else {
            let [base, selected] = targets.as_slice() else {
                return None;
            };
            if self.window.has_detail() || base.id_string() != root.id || base.same(selected) {
                return None;
            }
            selected
        };
        let host = instance.host()?;
        let (_, address) = tilolang_tilo::instance::published_of(&host, target)?;
        let (app, id) = tilolang_tilo::publish::split_published(&address)?;
        if app != instance.app()
            || !host.store().contains(target)
            || !host.reads_for(host.viewer())(target)
            || (!self.window.has_detail()
                && !self.edits_in_place(instance.view(Level::Root)?.borrow().tree(), &address))
        {
            return None;
        }
        let title = tilolang_tilo::instance::title_of(&host, target);
        let version = tilolang_runtime::Store::version_end(host.store(), target, true)
            .ok()
            .flatten()
            .filter(|version| !version.change.is_empty() && version.resource == id);
        Some(serde_json::json!({
            "app": app,
            "record": id,
            "windowTitle": title.chars().take(120).collect::<String>(),
            "revision": version.as_ref().map(|v| &v.change),
            "updatedAt": version.as_ref().map(|v| &v.at)
        }))
    }

    /// An app's 'on show' may open a resource inside its root view. Never use
    /// a remembered selection after the editor switched or disappeared.
    fn edits_in_place(&self, node: &tilolang_runtime::UiNode, address: &str) -> bool {
        if node.binding.is_some()
            && let Some((Level::Root, current)) = self.window.find_node(&node.key)
            && let Some((id, _)) = current.binding.as_ref().and_then(wire::Binding::field)
            && id == address
        {
            return true;
        }
        node.children
            .iter()
            .any(|child| self.edits_in_place(child, address))
    }

    pub fn set_theme(&mut self, dark: bool) -> String {
        let theme = if dark {
            tilo_ui_base::Theme::dark()
        } else {
            tilo_ui_base::Theme::light()
        };
        self.window.set_theme(theme);
        self.window.css()
    }

    fn offer_viewport(&mut self) {
        for level in [Level::Root, Level::Detail] {
            self.send_app(self.window.viewport_space(level));
        }
        self.exchange();
    }

    pub fn resize(&mut self, width: u32, height: u32) -> String {
        self.window.set_viewport(width, height);
        self.offer_viewport();
        self.render()
    }

    pub fn set_locale(&mut self, locale: &str) -> String {
        let trimmed = locale.trim();
        if !trimmed.is_empty() {
            tilo_ui_base::i18n::set_person_locale(Some(trimmed));
            tilo_ui_base::i18n::I18nManager::set_locale(trimmed);
            self.protocol.instance.person_changed();
        }
        self.exchange();
        self.render()
    }

    pub fn show_view(&mut self, view: &str) -> Result<String, String> {
        let _ = view;
        self.exchange();
        Ok(self.render())
    }

    pub fn hydrate_documents(&mut self, docs: Vec<(String, Vec<u8>)>) -> Result<String, String> {
        self.hydrate_and_forget(docs, &[])
    }

    pub fn hydrate_and_forget(
        &mut self,
        docs: Vec<(String, Vec<u8>)>,
        forget: &[String],
    ) -> Result<String, String> {
        self.protocol.hydrate_and_forget(docs, forget)?;
        self.store_generation = self.store_generation.saturating_add(1);
        self.list_windows.clear();
        self.delivery = Delivery::default();
        self.window.clear_rows();
        self.exchange();
        Ok(self.render())
    }

    /// Keep the original view key, even for a qualified address.
    pub fn invocation_reads(&self) -> BTreeMap<String, String> {
        self.protocol
            .instance
            .invoked_read()
            .into_iter()
            .filter_map(|key| {
                let id = tilolang_tilo::invocations::invocation_in(&key)?;
                Some((key, id.0.to_string()))
            })
            .collect()
    }

    /// Only update keys the app actually requested. A null batch revokes every reading.
    pub fn set_invocations(
        &mut self,
        workspace: &str,
        batch: Option<&BTreeMap<String, Json>>,
    ) -> Result<Option<String>, String> {
        use tilolang_tilo::invocations::{Invocation as Record, invoked};
        let mut changed = false;
        let reads = self.invocation_reads();
        // Chat's inline decision queries waiting invocations. Project only the
        // keyed reads the browser already follows, never the workspace inventory.
        let viewer = self.viewer_id.as_deref().filter(|_| {
            matches!(
                self.protocol.instance.app(),
                "so.tilo.chat" | "so.tilo.assistant"
            )
        });
        let mut approvals = BTreeMap::new();
        for (key, id) in reads {
            let next = if let Some(records) = batch {
                let Some(value) = records.get(&id) else {
                    if let Some(previous) = self.approvals.get(&id)
                        && previous
                            .asked
                            .as_ref()
                            .is_some_and(|a| a.workspace == workspace)
                    {
                        approvals.insert(id, previous.clone());
                    }
                    continue;
                };
                <Record as serde::Deserialize>::deserialize(value)
                    .ok()
                    .filter(|_| !workspace.is_empty())
                    .map(|item| {
                        let mut read = invoked(workspace, &id, &item);
                        if read.state == "waiting"
                            && let Some(viewer) = viewer
                            && let Some(approval) = inline_approval(item, workspace, &id, viewer)
                        {
                            approvals.insert(id.clone(), approval);
                        }
                        if matches!(read.state.as_str(), "running" | "waiting") {
                            read.duration_ms = value
                                .get("duration_ms")
                                .and_then(Json::as_i64)
                                .unwrap_or_default()
                                .max(0);
                        }
                        read
                    })
            } else {
                None
            };
            if self.activity.get(&key) == next.as_ref() {
                continue;
            }
            self.protocol.instance.set_invoked(&key, next.as_ref());
            if let Some(read) = next {
                self.activity.insert(key, read);
            } else {
                self.activity.remove(&key);
            }
            changed = true;
        }
        // The host may change the question or withdraw an offer without
        // changing the step's summary or its waiting state.
        if approvals != self.approvals {
            let host = self.protocol.instance.host().ok_or("No window host")?;
            host.runtime().set_reading(
                &tilolang_runtime::foreign::listing_of("tilo.invocations#Invocation"),
                &serde_json::json!({(tilolang_runtime::foreign::LISTED): approvals.values().collect::<Vec<_>>()}).to_string(),
            ).map_err(|e| e.to_string())?;
            self.approvals = approvals;
            self.protocol.instance.sync();
            changed = true;
        }
        if !changed {
            return Ok(None);
        }
        // These are view state updates. Keep virtual rows until the protocol
        // replaces them, since their document generation has not changed.
        self.exchange();
        Ok(Some(self.render()))
    }

    // Only follow keyed pages the visible view reads, under the declared Activity type.
    fn history_pages(&self) -> impl Iterator<Item = tilolang_runtime::ResourceRef> {
        self.protocol
            .instance
            .foreign_reads()
            .into_iter()
            .filter(|target| {
                target.ty == "so.tilo.history#FeedReading"
                    && target.id_string().starts_with("workspace.activity/feed~")
            })
    }

    pub fn history_page(&mut self) -> Option<String> {
        let page = self.history_pages().next();
        // A filter change or leaving History retires the old reading. Returning to
        // that filter must wait for a new authorized read.
        if self.history_page != page {
            if let Some(old) = self.history_page.take()
                && let Some(host) = self.protocol.instance.host()
            {
                let _ = host.runtime().set_absent(&old);
            }
            self.history_page = page;
        }
        self.history_page
            .as_ref()
            .map(tilolang_runtime::ResourceRef::id_string)
    }

    pub fn set_reading(&mut self, resource: &str, reading_json: &str) -> Result<String, String> {
        if resource.starts_with("workspace.activity/feed~") {
            let page = self
                .history_pages()
                .find(|page| page.id_string() == resource);
            let Some(page) = page else {
                return Err("History page no longer requested".into());
            };
            let host = self.protocol.instance.host().ok_or("No window host")?;
            let value: Json = serde_json::from_str(reading_json).map_err(|e| e.to_string())?;
            let reading = if value
                .get("feed")
                .and_then(|feed| feed.get("entries"))
                .is_some_and(Json::is_array)
            {
                value
            } else {
                serde_json::json!({
                    (tilolang_runtime::store::UNREADABLE): "History is unavailable on this device."
                })
            };
            host.runtime()
                .set_reading(&page, &reading.to_string())
                .map_err(|e| e.to_string())?;
            self.protocol.instance.sync();
            self.exchange();
            return Ok(self.render());
        }
        let normalized = normalize_platform_reading(resource, reading_json);
        let payload = normalized.as_deref().unwrap_or(reading_json);
        self.protocol.set_reading(resource, payload)?;
        self.exchange();
        Ok(self.render())
    }

    pub(crate) fn reply_model_reads(&mut self) -> &BTreeSet<String> {
        let reads = self.protocol.instance.take_reply_model_reads();
        if !reads.is_empty() {
            self.reply_reads = reads;
        }
        &self.reply_reads
    }

    /// A missing batch clears every label on losing access. Never accept a
    /// reading for a key the app did not ask for.
    pub(crate) fn set_reply_models(&mut self, workspace: &str, raw: &str) -> String {
        let values = serde_json::from_str::<BTreeMap<String, Json>>(raw).ok();
        if let Some(batch) = values {
            for key in &self.reply_reads {
                let value = batch.get(key);
                self.protocol
                    .instance
                    .set_reply_model(workspace, key, value);
                if value.is_some() {
                    self.shown_models.insert(key.clone());
                } else {
                    self.shown_models.remove(key);
                }
            }
        } else {
            for key in std::mem::take(&mut self.shown_models) {
                self.protocol
                    .instance
                    .set_reply_model(workspace, &key, None);
            }
            self.reply_reads.clear();
        }
        self.protocol.instance.sync();
        self.exchange();
        self.render()
    }

    pub fn take_pressed(&mut self) -> Vec<Json> {
        self.pressed_for_event(false, false)
    }

    pub(crate) fn pressed_for_event(&mut self, dropping: bool, copied: bool) -> Vec<Json> {
        let foreign: Vec<Json> = self.foreign_calls.borrow_mut().drain(..).collect();
        let local = self.protocol.instance.take_pressed();
        // When an action is suspended on foreign calls (`call_id`), those foreign calls are the
        // side effects to dispatch; returning the suspended local wrapper alongside them would
        // double-execute it on the host.
        // A clipboard action has already run here. In particular its argument
        // may be a one-time code and must never be replayed as a remote call.
        if copied || !foreign.is_empty() {
            return foreign;
        }
        let host = self.protocol.instance.host();
        local
            .into_iter()
            // A resource may have disappeared between two panes. The local
            // type check has already refused this drop. Do not dispatch an
            // incomplete call to the workspace without its resource argument.
            .filter(|press| {
                !dropping
                    || !matches!(
                        press.outcome,
                        tilolang_tilo::instance::PressOutcome::Failed(_)
                    )
            })
            .map(|pressed| {
                let published = host.as_ref().and_then(|host| {
                    host.published_action(&pressed.address.resource, &pressed.address.action)
                });
                let opens = published
                    .as_ref()
                    .is_some_and(tilolang_tilo::surface::is_primary);
                let action_app = pressed
                    .address
                    .resource
                    .strip_prefix("tl:")
                    .and_then(|rest| rest.split_once(':').map(|(app, _)| app))
                    .unwrap_or_else(|| self.protocol.instance.app());
                let resource_params: Vec<String> = published
                    .as_ref()
                    .map(|action| {
                        action
                            .params
                            .iter()
                            .filter(|param| {
                                tilolang_runtime::meta::parse_ty(param.ty.trim(), action_app)
                                    .is_ok_and(|ty| is_resource_ref_ty(&ty))
                            })
                            .map(|param| param.name.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let raw = serde_json::to_value(&pressed.argument).unwrap_or(Json::Null);
                let argument = match raw {
                    Json::Object(mut map) if map.len() == 1 && map.contains_key("Json") => {
                        map.remove("Json").unwrap_or(Json::Null)
                    }
                    Json::String(s) if s == "None" => Json::Null,
                    other => other,
                };
                let mut entry = serde_json::json!({
                    "invocation": pressed.invocation.0.to_string(),
                    "resource": pressed.address.resource,
                    "action": pressed.address.action,
                    "argument": argument,
                    "opens": opens,
                    "resource_params": resource_params,
                });
                // The list's entry and even an open detail can still name older
                // records. Only the item returned by this press can be remapped.
                if opens
                    && let Some(made) = pressed.outcome.made_resource()
                    && made.item.is_some()
                    && let Json::Object(ref mut map) = entry
                {
                    map.insert("provisional".to_owned(), Json::String(made.id_string()));
                }
                entry
            })
            .collect()
    }

    pub(crate) fn drag_to(&self, to: &Self, key: &str) -> Option<String> {
        if self.viewer_id.is_none()
            || self.viewer_id != to.viewer_id
            || self.drag_workspace.is_none()
            || self.drag_workspace != to.drag_workspace
        {
            return None;
        }
        let (_, node) = self.window.find_node(key)?;
        match node.props.get("resource") {
            Some(WireVal::Text(id)) if node.kind == "ui.DragSource" && !id.is_empty() => {
                Some(id.clone())
            }
            _ => None,
        }
    }

    pub(crate) fn open_picker(&mut self, cmd: &Json) -> Option<Json> {
        if cmd.get("event")?.as_str()? != "press" {
            return None;
        }
        let next = self.workspace_calls.as_ref()?;
        let key = cmd.get("key")?.as_str()?;
        let (level, _) = self.window.find_node(key)?;
        let choice = self
            .protocol
            .instance
            .view(level)?
            .borrow()
            .file_choice(key)?;
        if self.picker.is_some() {
            return Some(serde_json::json!({"pickerBusy":true}));
        }
        let request = choice.request();
        let id = alloc_call_id(next);
        let picker =
            serde_json::json!({"id":id,"multiple":request.multiple,"accept":request.accept});
        self.picker = Some((id, choice));
        Some(serde_json::json!({"picker":picker}))
    }

    pub(crate) fn answer_picker(&mut self, cmd: &Json) -> Result<Json, String> {
        let id = cmd["id"].as_str().ok_or("Missing picker.")?;
        let (_, choice) = self
            .picker
            .take_if(|(pending, _)| pending == id)
            .ok_or("This file selection has ended.")?;
        let files = cmd["files"]
            .as_array()
            .ok_or("Missing files.")?
            .iter()
            .map(|f| {
                let name = f["name"].as_str().ok_or("Missing filename.")?;
                let media = f["media"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| tilolang_runtime::blob::media_of(name), str::to_owned);
                let size = f["size"]
                    .as_i64()
                    .filter(|n| *n >= 0)
                    .ok_or("Invalid file size.")?;
                let hash = f["hash"]
                    .as_str()
                    .filter(|h| !h.is_empty())
                    .ok_or("Upload did not finish.")?;
                Ok::<_, String>(tilolang_runtime::FileValue::new(name, media, size, hash))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let call = self.protocol.instance.chosen_files(choice, files)?;
        let pressed = call
            .map(|(address, argument)| {
                serde_json::json!({
                    "resource":address.resource, "action":address.action, "argument":argument,
                })
            })
            .into_iter()
            .collect::<Vec<_>>();
        Ok(serde_json::json!({"pressed":pressed}))
    }

    pub(crate) fn act_with_clipboard(
        &mut self,
        cmd: &Json,
        dragged: Option<&str>,
    ) -> Result<(String, Option<String>), String> {
        let copy = GestureClipboard::default();
        let result = if let Some(host) = self.protocol.instance.host() {
            host.runtime()
                .with_clipboard(copy.clone(), || self.act_with_drag(cmd, dragged))
        } else {
            self.act_with_drag(cmd, dragged)
        };
        Ok((result?, copy.0.take()))
    }

    pub fn act(&mut self, cmd: &Json) -> Result<String, String> {
        self.act_with_drag(cmd, None)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "dispatches every web UI interaction command to ProtocolWindow and WebWindow"
    )]
    pub(crate) fn act_with_drag(
        &mut self,
        cmd: &Json,
        dragged: Option<&str>,
    ) -> Result<String, String> {
        let action = cmd
            .get("a")
            .or_else(|| cmd.get("kind"))
            .and_then(Json::as_str)
            .unwrap_or("");
        let key = cmd
            .get("k")
            .or_else(|| cmd.get("key"))
            .and_then(Json::as_str)
            .unwrap_or("");
        let ev = cmd
            .get("ev")
            .or_else(|| cmd.get("event"))
            .and_then(Json::as_str)
            .unwrap_or("press");
        let val_json = cmd
            .get("val")
            .or_else(|| cmd.get("value"))
            .or_else(|| cmd.get("text"))
            .or_else(|| cmd.get("answer"));
        // A picker with a change handler owns its edit. Writing the
        // binding first would lose the old interval before rescheduling.
        let picked;
        let (action, ev, val_json) = if action == "edit"
            && let Some((level, node)) = self.window.find_node(key)
            && matches!(
                node.kind.as_str(),
                "ui.DateField" | "ui.DatePicker" | "ui.TimeField"
            )
            && let Some(text) = val_json.and_then(Json::as_str)
        {
            let Some(value) = self.window.picker_value(level, node, text) else {
                return Ok(self.render());
            };
            picked = Json::String(value);
            if node.events.contains_key("change") {
                ("fire", "change", Some(&picked))
            } else {
                (action, ev, Some(&picked))
            }
        } else {
            (action, ev, val_json)
        };
        let val = val_json.and_then(Json::as_str);

        match action {
            "history" => {
                // A page request can name only a mounted conversation. The
                // host owns both the page size and the current list length.
                let Some((level, list, _)) = self
                    .window
                    .virtual_list_specs()
                    .into_iter()
                    .find(|(_, list, follows)| *follows && list == key)
                else {
                    return Ok(self.render());
                };
                let Some((_, _, total)) = self.window.row_window(level, &list) else {
                    return Ok(self.render());
                };
                let start = if cmd.get("target").and_then(Json::as_str) == Some("unread") {
                    // Resolve at activation so a moved read cursor never targets a stale offset.
                    let Some(index) = self
                        .protocol
                        .instance
                        .view(level)
                        .and_then(|view| view.borrow().unseen_row(&list))
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|&n| n < total)
                    else {
                        return Ok(self.render());
                    };
                    index.saturating_sub(VIRTUAL_WINDOW / 2)
                } else {
                    cmd.get("start")
                        .and_then(Json::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or("missing history offset")?
                };
                let id = (level, list);
                if start >= total.saturating_sub(VIRTUAL_WINDOW) {
                    self.history_start.remove(&id);
                } else {
                    self.history_start.insert(id.clone(), start);
                }
                self.list_windows.remove(&id);
                self.delivery.failed.remove(&id);
            }
            "menu_toggle" => {
                self.window.toggle_menu(key);
                return Ok(self.render());
            }
            "menu_open" => {
                self.window.open_menu(key);
                return Ok(self.render());
            }
            "menu_close" => {
                self.window.close_menus();
                return Ok(self.render());
            }
            "dismiss_notice" => {
                let index = cmd.get("index").or(val_json).and_then(|v| {
                    v.as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .or_else(|| v.as_str().and_then(|s| s.parse::<usize>().ok()))
                });
                return Ok(self.dismiss_notice(index));
            }
            "back" => {
                self.send_app(ToApp::Back);
            }
            "undo" => {
                self.send_app(ToApp::Undo);
            }
            "redo" => {
                self.send_app(ToApp::Redo);
            }
            "open" => {
                let id = cmd.get("open").and_then(Json::as_str).unwrap_or(key);
                if !id.is_empty() {
                    self.send_app(ToApp::Open {
                        resource: ResourceRef {
                            id: id.to_owned(),
                            ty: String::new(),
                        },
                    });
                }
            }
            "show_made" => {
                let opens = cmd.get("opens").and_then(Json::as_bool).unwrap_or(false);
                if let Some(resources) = cmd.get("resources").and_then(Json::as_array) {
                    for anchor in resources.iter().filter_map(Json::as_str) {
                        if anchor.is_empty() {
                            continue;
                        }
                        if opens {
                            self.protocol
                                .instance
                                .opens_what_it_made(0, anchor.to_owned());
                        } else {
                            self.protocol
                                .instance
                                .shows_what_it_made(0, anchor.to_owned());
                        }
                    }
                }
            }
            "fire" => {
                let (level, key, payload) = if matches!(ev, "opened" | "activate")
                    && cmd.get("row").is_some()
                {
                    let Some((level, item)) = cmd
                        .get("row")
                        .and_then(Json::as_str)
                        .and_then(|row| self.window.list_item(key, row, ev))
                    else {
                        return Ok(self.render());
                    };
                    (level, key, Some(item))
                } else if ev == "hover"
                    && let Some((level, drawing)) = self.window.find_node(key)
                    && drawing.kind == "ui.Drawing"
                {
                    let index = match val_json {
                        Some(Json::Null) => None,
                        Some(n) => {
                            let Some(i @ 0..) = n.as_i64() else {
                                return Ok(self.render());
                            };
                            Some(Box::new(WireVal::Int(i)))
                        }
                        _ => return Ok(self.render()),
                    };
                    (level, key, Some(WireVal::Opt(index)))
                } else if matches!(ev, "activate" | "close")
                    && let Some((level, strip)) = self.window.find_node(key)
                    && strip.kind == "ui.TabStrip"
                {
                    let Some(item) = val.and_then(|tab| WebWindow::tab_item(strip, tab)) else {
                        return Ok(self.render());
                    };
                    (level, key, Some(item))
                } else if ev == "pressed"
                    && let Some((level, item)) = self.window.find_node(key)
                    && item.kind == "ui.TimelineItem"
                {
                    // A recurring occurrence presents the series resource. Resolve
                    // it from this view, never from an id sent by the page.
                    let value = match item.props.get("item") {
                        Some(WireVal::Opt(value)) => value.as_deref(),
                        other => other,
                    };
                    (
                        level,
                        key,
                        value.filter(|v| matches!(v, WireVal::Ref(_))).cloned(),
                    )
                } else if ev == "select"
                    && let Some(tree) = val
                    && let Some((level, item)) = self.window.tree_selection(tree, key)
                {
                    (level, tree, Some(item))
                } else if ev == "drop"
                    && let Some(slot) = cmd.get("slot").and_then(Json::as_str)
                    && let Some(source) = cmd.get("source").and_then(Json::as_str)
                {
                    let drop = if let Some(board) = cmd.get("board").and_then(Json::as_str) {
                        if dragged.is_some() {
                            return Ok(self.render());
                        }
                        self.window.board_drop(board, key, source, slot)
                    } else {
                        self.window.run_drop(key, source, slot)
                    };
                    let Some((level, payload)) = drop else {
                        return Ok(self.render());
                    };
                    (level, key, Some(payload))
                } else if ev == "drop"
                    && let Some(source) = cmd.get("source").and_then(Json::as_str)
                {
                    let Some((level, target)) = self.window.find_node(key) else {
                        return Ok(self.render());
                    };
                    let Some(Json::Array(at)) = val_json else {
                        return Ok(self.render());
                    };
                    if !target.events.contains_key("drop") {
                        return Ok(self.render());
                    }
                    let id = if let Some(resource) = dragged {
                        // Layout guides, reorder runs and map gestures are private to their pane.
                        if target.kind != "ui.DropTarget"
                            || matches!(target.props.get("guide_for"), Some(WireVal::List(ids)) if !ids.is_empty())
                        {
                            return Ok(self.render());
                        }
                        resource
                    } else {
                        let Some((origin, node)) = self.window.find_node(source) else {
                            return Ok(self.render());
                        };
                        if level != origin {
                            return Ok(self.render());
                        }
                        if target.kind == "ui.DropTarget" {
                            let Some(WireVal::Text(id)) = node.props.get("resource") else {
                                return Ok(self.render());
                            };
                            if node.kind != "ui.DragSource" || id.is_empty() {
                                return Ok(self.render());
                            }
                            if let Some(WireVal::List(allowed)) = target.props.get("guide_for")
                                && !allowed.is_empty()
                                && !allowed
                                    .iter()
                                    .any(|v| matches!(v, WireVal::Text(value) if value == id))
                            {
                                return Ok(self.render());
                            }
                            id.as_str()
                        } else if let Some(WireVal::Text(id)) = node.props.get("carries") {
                            id.as_str()
                        } else {
                            return Ok(self.render());
                        }
                    };
                    (
                        level,
                        key,
                        Some(WireVal::List(vec![
                            WireVal::Ref(ResourceRef {
                                id: id.to_owned(),
                                ty: String::new(),
                            }),
                            json_array_to_wire(at),
                        ])),
                    )
                } else {
                    let target = self.window.find_node(key);
                    let level = target.map_or(Level::Root, |(lvl, _)| lvl);
                    let payload =
                        val_json.and_then(|v| fire_value(target.map(|(_, node)| node), ev, v));
                    (level, key, payload)
                };
                if ev != "hover" {
                    self.window.close_menus();
                    self.window.clear_notices();
                }
                // Do not insert a local comment or consume the draft before
                // the workspace has actually accepted this submission.
                if matches!(ev, "press" | "submit")
                    && let Some(next) = &self.workspace_calls
                    && let Some(view) = self.protocol.instance.view(level)
                    && let Some(action) = view.borrow().event_action_now(key, ev)
                    && let Some((address, argument)) = self.protocol.instance.submission(&action)
                {
                    let call_id = alloc_call_id(next);
                    if let Some(fresh) = view.borrow().defer_draft_clear(&action, &call_id) {
                        if fresh {
                            self.foreign_calls.borrow_mut().push(serde_json::json!({
                                "call_id": call_id,
                                "resource": address.resource,
                                "action": address.action,
                                "argument": argument,
                            }));
                        }
                        return Ok(self.render());
                    }
                }
                self.send_app(ToApp::Fire {
                    level,
                    key: key.to_owned(),
                    event: ev.to_owned(),
                    value: payload,
                    gesture: None,
                });
            }
            "toggle" => {
                let level = self
                    .window
                    .find_node(key)
                    .map_or(Level::Root, |(lvl, _)| lvl);
                let checked = cmd
                    .get("checked")
                    .and_then(Json::as_bool)
                    .unwrap_or_else(|| {
                        !matches!(
                            self.window.bound_value(level, key),
                            Some(WireVal::Bool(true))
                        )
                    });
                self.window
                    .set_bound_local(level, key.to_owned(), WireVal::Bool(checked));
                if let Some(target) = self.window.target_for(level).cloned() {
                    self.send_app(ToApp::Toggle {
                        level,
                        target,
                        key: key.to_owned(),
                        checked,
                    });
                }
            }
            "edit" => {
                let text = val.unwrap_or("").to_owned();
                let target = self.window.find_node(key);
                // The same list control can appear under many parents. Before
                // begin returns a binding, its text belongs to no record and
                // must never enter the window's (level, key) value cache.
                let entry = target.is_some_and(|(_, node)| {
                    node.binding.is_none() && node.events.contains_key("begin")
                });
                if let Some((level, _)) = target
                    && entry
                    && self
                        .protocol
                        .instance
                        .view(level)
                        .is_none_or(|view| view.borrow().begun_binding(key).is_none())
                {
                    return Err("This entry wasn’t saved. Copy your text before leaving.".into());
                }
                let (level, is_rich_widget, slider) =
                    target.map_or((Level::Root, false, false), |(lvl, node)| {
                        let rich = matches!(
                            node.kind.as_str(),
                            "RichInput" | "BlockEditor" | "ui.RichInput" | "ui.BlockEditor"
                        ) || node.kind.ends_with(".RichInput")
                            || node.kind.ends_with(".BlockEditor");
                        (lvl, rich, node.kind == "ui.Slider")
                    });
                let prev_rich = match self.window.bound_value(level, key) {
                    Some(WireVal::Rich(r)) => Some(r.clone()),
                    _ => None,
                };
                if is_rich_widget || prev_rich.is_some() {
                    let base = prev_rich.unwrap_or_default();
                    let blocks = if text.is_empty() {
                        Vec::new()
                    } else {
                        text.split('\n')
                            .map(|line| tilo_render_protocol::patch::rich::Block {
                                kind: "paragraph".to_owned(),
                                text: line.to_owned(),
                                ..tilo_render_protocol::patch::rich::Block::default()
                            })
                            .collect()
                    };
                    let now = tilo_render_protocol::patch::rich::RichText {
                        blocks,
                        ..tilo_render_protocol::patch::rich::RichText::default()
                    };
                    self.window
                        .set_bound_local(level, key.to_owned(), WireVal::Rich(now.clone()));
                    if let Some(target) = self.window.target_for(level).cloned() {
                        self.send_app(ToApp::EditRich {
                            level,
                            target,
                            key: key.to_owned(),
                            edits: tilo_render_protocol::patch::rich::RichEdits {
                                base,
                                now,
                                record: false,
                                accepted: false,
                            },
                            gesture: None,
                            taken_at: None,
                        });
                    }
                } else {
                    // Edit carries text to the instance. The local renderer reads a
                    // slider as a number even before the next Bound reply arrives.
                    let preview = if slider {
                        match parse_wire_str(&text) {
                            value @ WireVal::Int(_) => value,
                            WireVal::Float(value) if value.is_finite() => WireVal::Float(value),
                            _ => return Err("Invalid slider value".to_owned()),
                        }
                    } else {
                        WireVal::Text(text.clone())
                    };
                    if !entry {
                        self.window.set_bound_local(level, key.to_owned(), preview);
                    }
                    if let Some(target) = self.window.target_for(level).cloned() {
                        self.send_app(ToApp::Edit {
                            level,
                            target,
                            key: key.to_owned(),
                            text,
                            taken_at: None,
                        });
                    }
                }
            }
            "form_edit" => {
                if let Some(form_id) = self.window.active_form().map(|f| f.id) {
                    let field = cmd.get("field").and_then(Json::as_str).unwrap_or(key);
                    let text = val.unwrap_or("").to_owned();
                    self.send_app(ToApp::FormEdit {
                        form: form_id,
                        field: field.to_owned(),
                        text,
                    });
                }
            }
            "form_submit" => {
                if let Some(form_id) = self.window.active_form().map(|f| f.id) {
                    self.send_app(ToApp::FormSubmit { form: form_id });
                    self.window.clear_form();
                }
            }
            "form_cancel" => {
                if let Some(form_id) = self.window.active_form().map(|f| f.id) {
                    self.send_app(ToApp::FormCancel { form: form_id });
                    self.window.clear_form();
                }
            }
            "answer" => {
                let ans = match val {
                    Some("allow") => Answer::Allow,
                    Some("always") => Answer::Always,
                    _ => Answer::Decline,
                };
                self.send_app(ToApp::Answer(ans));
                self.window.clear_ask();
            }
            _ => {}
        }

        self.exchange();
        Ok(self.render())
    }

    pub fn share_link(&self, resource: &str) -> Result<Json, String> {
        self.protocol
            .instance
            .share_link(resource)
            .and_then(|answer| {
                answer
                    .value
                    .ok_or_else(|| "Share returned no link".to_owned())
            })
    }

    pub fn dismiss_notice(&mut self, index: Option<usize>) -> String {
        self.window.dismiss_notice(index);
        self.render()
    }

    pub fn set_catalogue_actions(&mut self, _offered: Vec<(String, String)>) -> String {
        self.render()
    }
}

/// Whether a declared parameter type takes a workspace resource reference (or a container/union
/// of resource references), matching [`tilolang_tilo::surface::published_param`].
fn is_resource_ref_ty(ty: &tilolang::types::Ty) -> bool {
    use tilolang::types::Ty;
    match ty {
        Ty::Record(key) => !(key.app == tilolang::host::HOST_APP && key.name == "Job"),
        Ty::Union(_) => true,
        Ty::Option(inner) | Ty::List(inner) | Ty::Set(inner) | Ty::Collection(inner) => {
            is_resource_ref_ty(inner)
        }
        _ => false,
    }
}

/// Normalize raw workspace CRDT JSON into the exact platform reading shape `tilolang-runtime`
/// expects (`workspace:tilo.workspace.agent` map → list). `workspace/members` passes straight
/// through to `Host::serve_member_reading`, which reads only authoritative policy-admitted
/// members (never synthesizing membership from the agent roster).
fn normalize_platform_reading(resource: &str, reading_json: &str) -> Option<String> {
    match resource {
        "workspace:tilo.workspace.agent" => {
            let val: Json = serde_json::from_str(reading_json).ok()?;
            let agents_field = val.get("agents")?;
            let items: Vec<&Json> = match agents_field {
                Json::Array(arr) => arr.iter().collect(),
                Json::Object(map) => map.values().collect(),
                _ => return None,
            };
            let mut normalized = Vec::with_capacity(items.len());
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let id = obj.get("id").and_then(Json::as_str).unwrap_or("");
                let acts_for = obj.get("acts_for").and_then(Json::as_str).unwrap_or("");
                let state = obj.get("state").and_then(Json::as_str).unwrap_or("active");
                normalized.push(serde_json::json!({
                    "id": id,
                    "name": obj.get("name").and_then(Json::as_str).unwrap_or(""),
                    "acts_for": acts_for,
                    "model": obj.get("model").cloned().unwrap_or(Json::Null),
                    "mcp_client": obj.get("mcp_client").cloned().unwrap_or(Json::Null),
                    "spend_limit_micros": obj.get("spend_limit_micros").cloned().unwrap_or(Json::Null),
                    "spent": obj.get("spent").cloned().unwrap_or(Json::Null),
                    "state": state,
                    "created_at": obj.get("created_at").and_then(Json::as_i64).unwrap_or(0),
                    "instruction": obj.get("instruction").cloned().unwrap_or(Json::Null),
                    "sub": obj.get("sub").cloned().unwrap_or(Json::Null),
                    "sub_depth": obj.get("sub_depth").cloned().unwrap_or(Json::Null),
                    "sub_at_once": obj.get("sub_at_once").cloned().unwrap_or(Json::Null),
                }));
            }
            serde_json::to_string(&serde_json::json!({ "agents": normalized })).ok()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share_library(left: u32, right: u32) -> Json {
        let shared = crate::WEB_PAGES.with(|pages| {
            let pages = pages.borrow();
            let port = &pages.get(&left).unwrap().protocol.port;
            port.documents()
                .into_iter()
                .map(|id| {
                    let bytes = port.save(&id).unwrap();
                    (id, bytes)
                })
                .collect()
        });
        crate::WEB_PAGES.with(|pages| {
            let mut pages = pages.borrow_mut();
            let page = pages.get_mut(&right).unwrap();
            page.hydrate_documents(shared).unwrap();
            serde_json::json!({"body":page.render()})
        })
    }

    fn music_files() -> String {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut files = BTreeMap::new();
        for app in ["music", "playback"] {
            for name in ["app.tl", "app.ids"] {
                let path = format!("apps/tl/{app}/{name}");
                files.insert(
                    path.clone(),
                    std::fs::read_to_string(repo.join(path)).unwrap(),
                );
            }
        }
        serde_json::to_string(&files).unwrap()
    }

    fn music_key(page: &Json, marker: &str) -> String {
        page["body"]
            .as_str()
            .unwrap()
            .split('<')
            .find(|tag| tag.split('>').next().unwrap().contains(marker))
            .unwrap_or_else(|| panic!("no {marker}"))
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn copying_in_a_gesture_does_not_send_the_text_to_the_workspace() {
        let files = serde_json::json!({"apps/tl/share/app.tl": r#"app so.tilo.share "Share" ()
type Root {}
root r: Root
default view window for Root
action copy_code(code: Text) uses clipboard {
    clipboard.copy(code)
}
view window(r: Root) {
    ui.Button("Copy code") {
        on press: copy_code("Example 42")
    }
}"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/share",
            "{}",
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let key = music_key(&opened, "data-k=");
        let cmd = serde_json::json!({"kind":"fire","event":"press","key":key}).to_string();
        let copied: Json = serde_json::from_str(&crate::web_gesture(handle, &cmd)).unwrap();
        assert_eq!(copied["copy"], "Example 42", "{copied}");
        assert_eq!(copied["pressed"], serde_json::json!([]));
        let replay: Json = serde_json::from_str(&crate::web_act(handle, &cmd)).unwrap();
        assert!(replay.get("copy").is_none());
        crate::web_close_app(handle);
    }

    #[test]
    fn music_drops_a_library_song_into_a_playlist_beside_it() {
        let files = music_files();
        let open = |scenario: &str| {
            let options =
                serde_json::json!({"viewerId":"ada","dragWorkspace":"studio","scenario":scenario});
            let opened: Json = serde_json::from_str(&crate::web_open_app(
                &files,
                "apps/tl/music",
                &options.to_string(),
            ))
            .unwrap();
            assert_eq!(opened["ok"], true, "{}", opened["message"]);
            (
                u32::try_from(opened["handle"].as_u64().unwrap()).unwrap(),
                opened,
            )
        };
        let (left, library) = open("a song playing");
        let (right, _) = open("");
        // The panes see the same library, including the identity of its song.
        let initial = share_library(left, right);
        let act = |handle, cmd: Json| {
            let result: Json =
                serde_json::from_str(&crate::web_act(handle, &cmd.to_string())).unwrap();
            assert_eq!(result["ok"], true, "{}", result["message"]);
            result
        };
        let select = |page: &Json, name: &str| {
            serde_json::json!({
                "kind":"fire","event":"select","key":music_key(page,&format!("data-nav-key=\"{name}\""))
            })
        };
        let songs = act(left, select(&library, "songs"));
        let source = music_key(&songs, "w-drag-source");
        let create = |handle, initial: &Json| {
            let playlists = act(handle, select(initial, "mixtapes"));
            let field = music_key(&playlists, "placeholder=\"Playlist name\"");
            act(
                handle,
                serde_json::json!({"kind":"edit","key":field,"text":"Sunday","mode":"edit"}),
            );
            act(
                handle,
                serde_json::json!({"kind":"fire","key":field,"event":"submit"}),
            )
        };
        let list = create(right, &initial);
        assert!(list["body"].as_str().unwrap().contains(">Sunday<"));
        let drop_on = |handle, page: &Json| {
            act(
                handle,
                serde_json::json!({
                    "kind":"fire","key":music_key(page,"w-drop-target"),"event":"drop",
                    "sourceHandle":left,"source":source,"value":[22,17]
                }),
            )
        };
        let added = drop_on(right, &list);
        let body = added["body"].as_str().unwrap();
        assert!(body.contains(">1 song<"));
        assert!(
            added["pressed"][0]["argument"]["song"].is_object(),
            "{}",
            added["pressed"]
        );
        let detail = act(
            right,
            serde_json::json!({"kind":"fire","event":"activate","key":music_key(&added,"w-list-row interactive")}),
        );
        let repeated = drop_on(right, &detail);
        let body = repeated["body"].as_str().unwrap();
        assert!(body.contains("data-a=\"back\""));
        assert!(body.contains("First Light"));
        assert!(body.contains("<ul class=\"w-facts\""));
        assert!(body.contains(">0:02</span></li>"));
        assert_eq!(
            body.matches("aria-label=\"Remove from playlist\"").count(),
            1
        );
        let removed = act(
            right,
            serde_json::json!({"kind":"fire","event":"press","key":music_key(&repeated,"aria-label=\"Remove from playlist\"")}),
        );
        assert!(
            removed["body"]
                .as_str()
                .unwrap()
                .contains("Add songs to this playlist")
        );
        let back = act(right, serde_json::json!({"kind":"back"}));
        assert!(back["body"].as_str().unwrap().contains(">0 songs<"));
        // An independent library has no reading of this song.
        let (other, empty) = open("");
        let refused = drop_on(other, &create(other, &empty));
        assert_eq!(refused["pressed"], serde_json::json!([]));
        assert!(crate::web_close_app(other));
        assert!(crate::web_close_app(left));
        assert!(crate::web_close_app(right));
    }

    #[test]
    fn a_known_song_dropped_on_a_typed_row_keeps_its_fields() {
        let files = serde_json::json!({"apps/tl/songs/app.tl": r#"app so.tilo.songs "Songs" ()
type Song { title: Text = "Morning" }
root song: Song
default view window for Song
view window(song: Song) {
    state last: Text = "Empty"
    ui.DragSource("tl:so.tilo.songs:{song.id()}", title: "Song") { ui.Text("Drag") }
    ui.DropTarget {
        on drop(item: Song): set(last, item.title)
        ui.Text(last)
    }
}"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/songs",
            "{}",
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let key = |class: &str| {
            opened["body"]
                .as_str()
                .unwrap()
                .split_once(class)
                .unwrap()
                .1
                .split_once("data-k=\"")
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap()
        };
        let cmd = serde_json::json!({"kind":"fire","event":"drop","source":key("w-drag-source"),
            "key":key("w-drop-target"),"value":[10,10]});
        let result: Json = serde_json::from_str(&crate::web_act(handle, &cmd.to_string())).unwrap();
        assert!(
            result["body"]
                .as_str()
                .is_some_and(|s| s.contains(">Morning<")),
            "{result}"
        );
        crate::web_close_app(handle);
    }

    #[test]
    fn a_split_drop_needs_a_live_source_in_the_same_signed_workspace() {
        let files = serde_json::json!({
            "apps/tl/songs/app.tl": r#"app so.tilo.songs "Songs" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    ui.DragSource("tl:so.tilo.songs:song1", title: "Song") { ui.Text("Song") }
}"#,
            "apps/tl/queue/app.tl": r#"app so.tilo.queue "Queue" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    state last: Text = "Empty"
    ui.DropTarget {
        on drop(item: host.Resource): set(last, item.id())
        ui.Text(last)
    }
}"#
        })
        .to_string();
        let open = |app: &str, viewer: &str, workspace: &str, class: &str| {
            let options = serde_json::json!({"viewerId":viewer, "dragWorkspace":workspace});
            let opened: Json = serde_json::from_str(&crate::web_open_app(
                &files,
                &format!("apps/tl/{app}"),
                &options.to_string(),
            ))
            .unwrap();
            assert_eq!(opened["ok"], true, "{opened}");
            let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
            let key = opened["body"]
                .as_str()
                .unwrap()
                .split_once(class)
                .unwrap()
                .1
                .split_once("data-k=\"")
                .unwrap()
                .1
                .split('"')
                .next()
                .unwrap()
                .to_owned();
            (handle, key)
        };
        let (queue, key) = open("queue", "ada", "studio", "w-drop-target");
        let transfer = |(handle, source): &(u32, String)| {
            let cmd = serde_json::json!({"kind":"fire","event":"drop","sourceHandle":handle,
                "source":source,"key":key,"value":[12,7]});
            serde_json::from_str::<Json>(&crate::web_act(queue, &cmd.to_string())).unwrap()
        };
        for (viewer, workspace) in [
            ("ada", "other"),
            ("bob", "studio"),
            ("ada", ""),
            ("", "studio"),
        ] {
            let denied = open("songs", viewer, workspace, "w-drag-source");
            assert_eq!(transfer(&denied)["ok"], false);
            crate::web_close_app(denied.0);
        }
        let song = open("songs", "ada", "studio", "w-drag-source");
        let result = transfer(&song);
        assert!(
            result["body"]
                .as_str()
                .is_some_and(|s| s.contains("tl:so.tilo.songs:song1")),
            "{result}"
        );
        crate::web_close_app(song.0);
        assert_eq!(transfer(&song)["ok"], false);
        crate::web_close_app(queue);
    }

    #[test]
    fn an_empty_list_is_a_complete_receipt() {
        let files = serde_json::json!({"apps/tl/example/app.tl":r#"app so.tilo.example "Example" ()
type Root { count: Int = 0 }
root r: Root
default view window for Root
view window(r: Root) {
    ui.VirtualList {
        for i in 0..r.count {
            ui.ListItem { ui.Text("Row {i}") }
        }
    }
}
"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/example",
            "{}",
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        crate::WEB_PAGES.with(|pages| {
            let mut pages = pages.borrow_mut();
            let page = pages.get_mut(&handle).unwrap();
            let id = page.window.virtual_list_keys().pop().unwrap();
            assert_eq!(page.window.row_window(id.0, &id.1), Some((0, 0, 0)));
            assert!(page.list_windows.contains_key(&id));
            assert!(!page.delivery.failed.contains(&id));
            let before = page.protocol.instance.rows_asked();
            page.exchange();
            assert_eq!(before, page.protocol.instance.rows_asked());
        });
        assert!(crate::web_close_app(handle));
    }

    fn five_row_page() -> u32 {
        let files = serde_json::json!({"apps/tl/example/app.tl":r#"app so.tilo.example "Example" ()
type Root { chosen: Int = 0, calls: Int merge counter }
root r: Root
action choose_one(r: Root, i: Int) {
    r.chosen = i
    r.calls += 1
}
default view window for Root
view window(r: Root) {
    stack {
        ui.Text("Choice {r.chosen} calls {r.calls}")
        ui.VirtualList {
            for i in [1, 2, 3, 4, 5] {
                ui.ListItem {
                    stack {
                        ui.Text("Same name")
                        ui.Text("Selected {r.chosen}")
                        ui.Text("Row {i}")
                    }
                    menu: {
                        ui.MenuItem("Pick {i}") {
                            on choose: choose_one(r, i)
                        }
                    }
                }
            }
        }
    }
}
"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/example",
            "{}",
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        u32::try_from(opened["handle"].as_u64().unwrap()).unwrap()
    }

    #[test]
    fn lost_window_requires_a_new_store_before_reusing_row_keys() {
        let handle = five_row_page();
        crate::WEB_PAGES.with(|pages| {
            let mut pages = pages.borrow_mut();
            let page = pages.get_mut(&handle).unwrap();
            let (level, list, _) = page.window.virtual_list_specs().pop().unwrap();
            let id = (level, list.clone());
            let mut pending = BTreeMap::new();
            let mut request = |page: &mut WebUiPage, start: u32, lose: bool| {
                let end = start.saturating_add(2);
                page.request_window(level, list.clone(), start, end, &mut pending);
                page.protocol.step();
                let withheld = lose.then(|| page.protocol.window_end.recv().unwrap().unwrap());
                page.receive_windows(&mut pending);
                assert_eq!(page.delivery.failed.contains(&id), lose);
                pending.clear();
                withheld
            };
            let generation = page.store_generation;
            request(page, 5, false);
            assert_eq!(page.window.row_window(level, &list), Some((5, 0, 5)));
            request(page, 0, false);
            assert!(page.render().contains("Row 1<"));
            assert_eq!(generation, page.store_generation);
            let dropped = request(page, 2, true).unwrap();
            assert_eq!(page.window.row_window(level, &list), Some((0, 2, 5)));
            assert!(!page.list_windows.contains_key(&id));
            assert_ne!(generation, page.store_generation);
            check_incomplete(page, &id, &dropped, generation);
            let asks = page.protocol.instance.rows_asked();
            page.exchange();
            page.exchange();
            assert_eq!(asks, page.protocol.instance.rows_asked());
            request(page, 3, false);
            assert_eq!(page.window.row_window(level, &list), Some((3, 2, 5)));
            assert!(page.render().contains("Row 4<") && page.render().contains("Row 5<"));
            request(page, 2, false);
            assert!(page.render().contains("Row 3<"));
            request(page, 3, false);
            assert_eq!(page.window.row_window(level, &list), Some((3, 2, 5)));
            let body = page.render();
            assert!(body.contains("Row 4<") && body.contains("Row 5<"));
            assert!(!body.contains("Pick 4<") && !body.contains("Pick 5<"));
            assert_eq!(body.matches("Same name<").count(), 2);
            let late = wire::decode_batch::<ToUi>(&dropped).unwrap();
            assert!(
                late.iter()
                    .any(|msg| matches!(msg, ToUi::Rows { start: 2, .. }))
            );
            for msg in late {
                page.apply_reply(msg, &mut pending);
            }
            assert_eq!(page.window.row_window(level, &list), Some((3, 2, 5)));
            // The same names move with their keys, including the commands on each row.
            page.apply_reply(
                ToUi::RowsChanged {
                    level,
                    list,
                    len: 5,
                    changes: vec![wire::RowChange::Moved { from: 3, to: 4 }],
                },
                &mut pending,
            );
            let moved = page.render();
            assert!(moved.find("Row 5<").unwrap() < moved.find("Row 4<").unwrap());
        });
        check_recovered_menu(handle);
        crate::WEB_PAGES.with(|pages| {
            let mut pages = pages.borrow_mut();
            let page = pages.get_mut(&handle).unwrap();
            check_reset(page);
        });
        assert!(crate::web_close_app(handle));
        let closed: Json =
            serde_json::from_str(&crate::web_act(handle, r#"{"kind":"menu_close"}"#)).unwrap();
        assert_eq!(closed["ok"], false);
    }

    fn check_reset(page: &mut WebUiPage) {
        let (level, list, _) = page.window.virtual_list_specs().pop().unwrap();
        let id = (level, list.clone());
        let mut pending = Pending::new();
        page.request_window(level, list.clone(), 0, 5, &mut pending);
        page.protocol.step();
        page.receive_windows(&mut pending);
        let fresh = page
            .protocol
            .instance
            .shown_now()
            .into_iter()
            .find(|msg| matches!(msg, ToUi::Rows { start: 0, .. }))
            .unwrap();
        pending.insert(id.clone(), (0, 5, page.store_generation));
        page.apply_reply(
            ToUi::RowsChanged {
                level,
                list: list.clone(),
                len: 5,
                changes: vec![wire::RowChange::Reset],
            },
            &mut pending,
        );
        assert!(pending.is_empty());
        assert_eq!(page.window.row_window(level, &list), Some((0, 0, 0)));
        page.apply_reply(fresh, &mut pending);
        assert_eq!(page.window.row_window(level, &list), Some((0, 5, 5)));
        assert!(page.render().contains("Selected 4<"));
        let detail = (Level::Detail, list);
        pending.insert(detail.clone(), (0, 5, page.store_generation));
        page.delivery.failed.insert(detail.clone());
        page.apply_reply(ToUi::Close, &mut pending);
        assert!(pending.is_empty());
        assert!(!page.delivery.failed.contains(&detail));
        assert!(page.delivery.held.contains_key(&id));
    }

    fn check_incomplete(page: &mut WebUiPage, id: &ListId, dropped: &[u8], old: u64) {
        let reply = wire::decode_batch::<ToUi>(dropped)
            .unwrap()
            .into_iter()
            .find(|msg| matches!(msg, ToUi::Rows { start: 2, .. }))
            .unwrap();
        let body = page.render();
        page.delivery
            .stores
            .insert(id.clone(), page.store_generation);
        let mut partial = reply.clone();
        let mut wrong = reply.clone();
        let mut swapped = reply.clone();
        if let ToUi::Rows { rows, .. } = &mut partial {
            rows.pop().unwrap();
        }
        if let ToUi::Rows { rows, .. } = &mut wrong {
            rows.reverse();
        }
        if let ToUi::Rows { rows, keys, .. } = &mut swapped {
            rows.reverse();
            keys.reverse();
        }
        for (msg, generation) in [
            (reply, old),
            (partial, page.store_generation),
            (wrong, page.store_generation),
            (swapped, page.store_generation),
        ] {
            let mut pending = BTreeMap::from([(id.clone(), (2, 4, generation))]);
            page.apply_reply(msg, &mut pending);
            assert!(pending.contains_key(id));
            assert_eq!(page.render(), body);
        }
    }

    fn check_recovered_menu(handle: u32) {
        let act = |cmd: Json| {
            let result: Json =
                serde_json::from_str(&crate::web_act(handle, &cmd.to_string())).unwrap();
            result["body"].as_str().unwrap().to_owned()
        };
        let mut body = act(serde_json::json!({"kind":"menu_close"}));
        for (index, n) in [5, 4].into_iter().enumerate() {
            let key = body
                .split("data-ctx-menu=\"")
                .nth(index.saturating_add(1))
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            body = act(serde_json::json!({"kind":"menu_open","key":key}));
            assert_eq!(body.matches("role=\"menuitem\"").count(), 1);
            assert!(body.contains(&format!("Pick {n}<")));
        }
        let item = body
            .split("<button ")
            .find(|x| x.contains("role=\"menuitem\""))
            .unwrap();
        let key = item
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let chosen = act(serde_json::json!({"kind":"fire","event":"choose","key":key}));
        assert!(chosen.contains("Choice 4 calls 1<"));
        assert!(chosen.contains("Selected 4<"));
        assert!(act(serde_json::json!({"kind":"menu_close"})).contains("Choice 4 calls 1<"));
    }

    #[test]
    fn conversation_pages_retain_overlapping_messages_and_return_to_the_latest() {
        let numbers = (0..680).collect::<Vec<_>>();
        let source = format!(
            r#"app so.tilo.history "History" ()
type Root {{}}
root r: Root
default view window for Root
view window(r: Root) {{
    ui.VirtualList(follow_end: true, page_column: true) {{
        for i in {numbers:?} {{
            ui.ListItem {{ ui.Text("Message {{i}}") }}
        }}
    }}
}}
"#
        );
        let files = serde_json::json!({"apps/tl/history/app.tl": source});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/history",
            "{}",
        ))
        .unwrap();
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let body = opened["body"].as_str().unwrap();
        let key = body
            .split_once("w-vlist")
            .unwrap()
            .1
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(body.contains("Message 679<") && !body.contains("Message 0<"));
        assert!(body.contains(r#"data-jump="latest""#));
        let page = |start| {
            let request = serde_json::json!({"kind":"history", "key":key, "start":start});
            let result: Json =
                serde_json::from_str(&crate::web_act(handle, &request.to_string())).unwrap();
            result["body"].as_str().unwrap().to_owned()
        };
        let previous = page(380);
        for message in [380, 479, 480, 579] {
            assert_eq!(previous.matches(&format!("Message {message}<")).count(), 1);
        }
        assert!(!previous.contains("Message 679<"));
        assert!(page(0).contains("Message 0<"));
        let latest = page(680);
        assert!(latest.contains("Message 679<") && !latest.contains("Message 0<"));
        crate::web_close_app(handle);
    }

    #[test]
    fn history_page_reads_the_visible_filter_and_replaces_a_lost_feed() {
        let files = serde_json::json!({"apps/tl/activity/app.tl": r#"app so.tilo.activity "Activity" ()
use so.tilo.history as history
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    let page = resource("workspace.activity/feed~this~all-time~-~0", of: history.FeedReading)
    if let why = unreadable(page) {
        ui.Text(why)
    } else if let f = page.feed {
        for change in f.entries {
            ui.Text(change.summary)
        }
    } else {
        ui.Text("Loading changes")
    }
}
"#});
        let parse = |raw: String| -> Json {
            let result: Json = serde_json::from_str(&raw).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            result
        };
        let opened = parse(crate::web_open_app(
            &files.to_string(),
            "apps/tl/activity",
            "{}",
        ));
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let page = "workspace.activity/feed~this~all-time~-~0";
        assert_eq!(parse(crate::web_history_page(handle))["page"], page);
        let read = |data: Json| {
            parse(crate::web_set_reading(handle, page, &data.to_string()))["body"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let feed = serde_json::json!({"feed":{
            "workspace":"Garden", "scope":"this-workspace", "total":1,
            "groups":[], "people":["Editor"], "lenses":[], "pending":false,
            "mutations":false, "unread":[], "capped":0,
            "entries":[{
                "id":"00112233445566778899aabbccddeeff",
                "author":{"name":"Editor", "rgb":[200,120,90], "identity":"editor",
                          "relation":"reader", "for_reader":true},
                "kind":"comment", "at_ms":1_700_000_000_000_i64, "app":"Notes",
                "redacted":false, "summary":"Added a comment"
            }]
        }});
        assert!(read(feed.clone()).contains("Added a comment"));
        let lost = read(Json::Null);
        assert!(lost.contains("History is unavailable"), "{lost}");
        assert!(!lost.contains("Added a comment"));
        assert!(read(feed).contains("Added a comment"));
        assert!(crate::web_close_app(handle));
    }

    #[test]
    fn history_finds_the_first_unread_resource_outside_the_rendered_page() {
        let numbers = (0..260).collect::<Vec<_>>();
        let source = format!(
            r#"app so.tilo.history "History" ()
type Message {{ number: Int }}
type Root {{ messages: Collection<Message> }}
root r: Root
action fill(r: Root) {{
    for i in {numbers:?} {{
        r.messages.insert(Message(number: i))
    }}
}}
default view window for Root
view window(r: Root) {{
    ui.Button("Load") {{ on press: fill(r) }}
    let said = r.messages
    ui.VirtualList(follow_end: true, page_column: true, unseen_from: said.at(17)) {{
        for m in said {{
            ui.ListItem(item: m) {{ ui.Text("Message {{m.number}}") }}
        }}
    }}
}}
"#
        );
        let files = serde_json::json!({"apps/tl/history/app.tl": source});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/history",
            "{}",
        ))
        .unwrap();
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let body = opened["body"].as_str().unwrap();
        assert!(!body.contains("data-has-unread"));
        let key = body
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let act = |cmd: Json| {
            let result: Json =
                serde_json::from_str(&crate::web_act(handle, &cmd.to_string())).unwrap();
            result["body"].as_str().unwrap().to_owned()
        };
        let tail = act(serde_json::json!({"kind":"fire","key":key,"event":"press"}));
        assert!(tail.contains("data-has-unread") && !tail.contains("data-unread"));
        assert!(tail.contains("Message 259<") && !tail.contains("Message 17<"));
        let key = tail
            .split_once("w-vlist")
            .unwrap()
            .1
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let page = act(serde_json::json!({"kind":"history","key":key,"target":"unread"}));
        let (before, after) = page.split_once("data-unread").unwrap();
        assert!(before.contains("Message 16<") && after.contains("Message 17<"));
        assert!(!after.contains("Message 259<"));
        crate::web_close_app(handle);
    }

    #[test]
    fn text_events_keep_the_typed_spelling_through_search_and_submit() {
        let files = serde_json::json!({"apps/tl/fields/app.tl": r#"app so.tilo.fields "Fields" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    state query: Text = ""
    state draft: Text = ""
    let shown = query
    ui.Autocomplete(value: shown, open_list: true, filter: false) {
        on change(text): set(query, text)
        on accept(choice): set(query, choice)
        ui.Suggestion("007", label: "Room")
    }
    ui.TextInput(bind: draft, placeholder: "Time") {
        on submit(words): set(query, words)
    }
    ui.Text("Query [{query}]")
    ui.Text("Draft [{draft}]")
}"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/fields",
            "{}",
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let search = music_key(&opened, r#"data-input-event="change""#);
        let field = music_key(&opened, r#"placeholder="Time""#);
        let check = |cmd: Json, expected: &str| {
            let answer: Json =
                serde_json::from_str(&crate::web_act(handle, &cmd.to_string())).unwrap();
            assert_eq!(answer["ok"], true, "{cmd}: {answer}");
            assert!(
                answer["body"].as_str().unwrap().contains(expected),
                "{cmd}: {answer}"
            );
        };
        for text in [
            "Von",
            "1",
            "10b",
            "10",
            "10.5",
            "001",
            "-2",
            "1e3",
            "true",
            "false",
            "null",
            "",
            "Grüße 東京",
            "10b",
        ] {
            check(
                serde_json::json!({"kind":"fire","event":"change","key":search,"value":text}),
                &format!("Query [{text}]"),
            );
        }
        check(
            serde_json::json!({"kind":"fire","event":"accept","key":search,"value":"007"}),
            "Query [007]",
        );
        for text in ["0", "09", "09:30", "2026", "10.5"] {
            check(
                serde_json::json!({"kind":"edit","key":field,"text":text}),
                &format!("Draft [{text}]"),
            );
            check(
                serde_json::json!({"kind":"fire","event":"submit","key":field,"value":text}),
                &format!("Query [{text}]"),
            );
        }
        crate::web_close_app(handle);
    }

    #[test]
    fn text_events_leave_other_component_payloads_typed() {
        let value = |kind, event, raw: Json| {
            fire_value(Some(&wire::Node::empty(kind, "control")), event, &raw)
        };
        assert_eq!(
            value("ui.ToggleGroup", "change", "2".into()),
            Some(WireVal::Int(2))
        );
        assert_eq!(
            value("ui.Drawing", "press", 3.into()),
            Some(WireVal::Int(3))
        );
        assert_eq!(
            value("ui.Slider", "change", 0.5.into()),
            Some(WireVal::Float(0.5))
        );
        assert_eq!(
            value("ui.Toggle", "check", false.into()),
            Some(WireVal::Bool(false))
        );
        assert_eq!(value("ui.Autocomplete", "cancel", Json::Null), None);
    }

    #[test]
    fn bound_slider_edits_keep_the_number_and_spoken_value_together() {
        let files = serde_json::json!({"apps/tl/scales/app.tl": r#"app so.tilo.scales "Scales" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    state scale: Float = 1.0
    state gain: Float = 0.5
    ui.Slider(bind: scale, label: "Scale", min: 0.8, max: 1.6, step: 0.05, shows_value: true)
    ui.Slider(bind: gain, label: "Gain", min: 0.0, max: 1.0, step: 0.1, shows_value: true)
}
"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/scales",
            r#"{"width":390,"height":800}"#,
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let sliders = |body: &str| {
            body.split("<input type=\"range\"")
                .skip(1)
                .map(|part| part.split_once("</div>").unwrap().0.to_owned())
                .collect::<Vec<_>>()
        };
        let initial = sliders(opened["body"].as_str().unwrap());
        assert_eq!(initial.len(), 2);
        for (index, text, spoken) in [
            (0, "1.05", "1.05"),
            (0, "1.1", "1.1"),
            (0, "1.6", "1.6"),
            (0, "0.8", "0.8"),
            (0, "1", "1"),
            (1, "0.7", "70%"),
        ] {
            let key = initial[index].split_once("data-k=\"").unwrap().1;
            let key = key.split_once('"').unwrap().0;
            let edit = serde_json::json!({"kind":"edit","key":key,"text":text});
            let reply: Json =
                serde_json::from_str(&crate::web_act(handle, &edit.to_string())).unwrap();
            assert_eq!(reply["ok"], true, "{reply}");
            let controls = sliders(reply["body"].as_str().unwrap());
            let control = &controls[index];
            assert!(control.contains(&format!(r#"value="{text}""#)), "{control}");
            assert!(control.contains(&format!(r#"aria-valuetext="{spoken}""#)));
            assert!(control.contains(&format!(">{spoken}</span>")));
        }
        let key = initial[0].split_once("data-k=\"").unwrap().1;
        let key = key.split_once('"').unwrap().0;
        for text in ["NaN", "inf", "not a number"] {
            let edit = serde_json::json!({"kind":"edit","key":key,"text":text});
            let reply: Json =
                serde_json::from_str(&crate::web_act(handle, &edit.to_string())).unwrap();
            assert_eq!(reply["ok"], false, "{reply}");
        }
        crate::web_close_app(handle);
    }

    #[test]
    fn field_feedback_tracks_edits_and_preserves_the_live_region() {
        let files = serde_json::json!({"apps/tl/feedback/app.tl": r#"app so.tilo.feedback "Feedback" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    state job: Text = ""
    ui.TextInput(
        bind: job, lines: 4, placeholder: "Task",
        message: if job == "" { "Describe A & B" } else { "" },
        message_tone: .error, message_icon: .triangle_alert,
    )
}
"#});
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files.to_string(),
            "apps/tl/feedback",
            "{}",
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "{opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let body = opened["body"].as_str().unwrap();
        let field = body.split_once("<textarea").unwrap().1;
        assert!(field.contains(r#"aria-invalid="true""#));
        assert!(field.contains(r#"aria-description="Describe A &amp; B""#));
        let status = field.split_once(r#"role="status">"#).unwrap().1;
        assert!(status.contains("<svg") && status.contains("Describe A &amp; B"));
        let key = field
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let edit = serde_json::json!({"kind":"edit","key":key,"text":"Plan"});
        let edited: Json =
            serde_json::from_str(&crate::web_act(handle, &edit.to_string())).unwrap();
        crate::web_close_app(handle);
        assert_eq!(edited["ok"], true, "{edited}");
        let valid = edited["body"].as_str().unwrap();
        assert!(valid.contains(r#"role="status"></div>"#));
        assert!(!valid.contains("aria-invalid") && !valid.contains("Describe A"));
    }

    #[test]
    fn resource_composer_waits_for_the_workspace_and_keeps_newer_edits() {
        let files = serde_json::json!({"apps/tl/reports/app.tl": r#"app so.tilo.reports "Reports" ()
type Root { last: RichText }
root reports: Root
default view window for Root
action comment(r: Root, body: RichText) { r.last = body }
view window(r: Root) {
    state draft: RichText = RichText("")
    state status: Text = "Unsent"
    ui.Text(status)
    std.composer(draft, "Comment", comment(r, draft).made_from(r).then(set(status, "Delivered")))
}
"#});
        let parse = |raw: String| {
            let result: Json = serde_json::from_str(&raw).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            result
        };
        let opened = parse(crate::web_open_app(
            &files.to_string(),
            "apps/tl/reports",
            r#"{"viewerId":"ada","viewerName":"Ada"}"#,
        ));
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let body = opened["body"].as_str().unwrap();
        let field = body.split_once("<textarea").unwrap().1;
        let key = field
            .split_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let act = |cmd: Json| parse(crate::web_act(handle, &cmd.to_string()));
        let edit = |text: &str| act(serde_json::json!({"kind":"edit","key":key,"text":text}));
        let submit = || act(serde_json::json!({"kind":"fire","key":key,"ev":"submit"}));
        let answer = |sent: &Json, ok: bool| {
            parse(crate::web_answer_call(
                handle,
                sent["pressed"][0]["call_id"].as_str().unwrap(),
                &serde_json::json!({"ok":ok}).to_string(),
            ))
        };
        edit("Mint");
        let first = submit();
        assert!(first["body"].as_str().unwrap().contains("Unsent"));
        let call = &first["pressed"][0];
        assert!(
            call["argument"]["$from"]["ref"]
                .as_str()
                .unwrap()
                .starts_with("root-")
        );
        assert_eq!(call["argument"]["body"], "Mint");
        assert_eq!(submit()["pressed"], serde_json::json!([]));
        assert!(
            answer(&first, false)["body"]
                .as_str()
                .unwrap()
                .contains("Mint")
        );
        let retry = submit();
        assert!(retry["body"].as_str().unwrap().contains("Unsent"));
        edit("Thyme");
        assert!(
            answer(&retry, true)["body"]
                .as_str()
                .unwrap()
                .contains("Thyme")
        );
        let last = submit();
        assert!(last["body"].as_str().unwrap().contains("Delivered"));
        assert!(
            !answer(&last, true)["body"]
                .as_str()
                .unwrap()
                .contains("Thyme")
        );
        assert!(crate::web_close_app(handle));
    }

    #[test]
    fn live_steps_follow_the_turn_and_disappear_on_revocation() {
        let turn = "dca44647-9067-4781-8a47-d2db5a713feb";
        let step = "7dd61b4a-ea68-46fe-a13a-b54cd870fadc";
        let files = serde_json::json!({"apps/tl/activity/app.tl": r#"app so.tilo.activity "Activity" ()
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    ui.VirtualList(follow_end: true) {
        for message in ["Existing reply"] {
            ui.ListItem(value: message) {
                stack {
                    ui.Text(message)
                    if let t = invoked("tilo.invocations:dca44647-9067-4781-8a47-d2db5a713feb") {
                        ui.Text(t.state)
                        ui.Button("Stop") {
                            on press: host.cancel(t.record)
                        }
                        for c in t.calls {
                            if let s = invoked(c) {
                                ui.Text(s.title)
                            }
                        }
                    }
                }
            }
        }
    }
}
"#});
        let parse = |raw: String| -> Json {
            let result: Json = serde_json::from_str(&raw).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            result
        };
        let opened = parse(crate::web_open_app(
            &files.to_string(),
            "apps/tl/activity",
            "{}",
        ));
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let reads = || parse(crate::web_invocation_reads(handle))["reads"].clone();
        assert_eq!(reads()[format!("tilo.invocations:{turn}")], turn);
        let send = |batch: Json| {
            parse(crate::web_set_invocations(handle, "w1", &batch.to_string()))["body"].clone()
        };
        let running = serde_json::json!({(turn):{"status":"running","calls":[turn,step]}});
        assert!(send(running.clone()).as_str().unwrap().contains("running"));
        assert!(send(running).is_null());
        assert_eq!(reads()[step], step);
        let body = send(serde_json::json!({(step):{"title":"Reading notes","status":"ended"}}));
        assert!(body.as_str().unwrap().contains("Reading notes"));
        let key = body
            .as_str()
            .unwrap()
            .split_once(">Stop<")
            .unwrap()
            .0
            .rsplit_once("data-k=\"")
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0;
        let pressed = parse(crate::web_act(
            handle,
            &serde_json::json!({"kind":"fire","key":key,"ev":"press"}).to_string(),
        ));
        let call = &pressed["pressed"][0];
        assert_eq!(call["provider"], "tilo.invocations", "{pressed}");
        assert_eq!(call["workspace"], "w1");
        assert_eq!(call["resource"], turn);
        assert_eq!(call["action"], "cancel");
        let cleared = send(Json::Null);
        assert!(cleared.as_str().unwrap().contains("Existing reply"));
        assert!(!cleared.as_str().unwrap().contains("Reading notes"));
        assert!(!cleared.as_str().unwrap().contains("running"));
        crate::web_close_app(handle);
    }

    #[test]
    fn served_web_path_never_synthesizes_ungranted_agents_and_handles_final_agent_removal() {
        let mut files = BTreeMap::new();
        files.insert(
            "apps/tl/member_check/app.tl".to_owned(),
            r#"app so.tilo.member_check "Member Check" ()
use tilo.workspace as workspace
type Root {}
root r: Root
default view window for Root
view window(r: Root) {
    stack {
        ui.Text("count:{workspace.members.people.count()}")
        for m in workspace.members.people {
            ui.Text("{m}")
        }
    }
}
"#
            .to_owned(),
        );
        let files_json = serde_json::to_string(&files).unwrap();
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files_json,
            "apps/tl/member_check",
            r#"{"viewerId":"ada","viewerName":"Ada"}"#,
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "open failed: {opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();

        // 1. Stage workspace agents list WITHOUT any policy grant in workspace/members:
        //    must NOT synthesize membership for the ungranted agent.
        let agents_res: Json = serde_json::from_str(&crate::web_set_reading(
            handle,
            "workspace:tilo.workspace.agent",
            r#"{"agents":[{"id":"agent-ungranted","name":"Shadow","acts_for":"ada","state":"active","created_at":1}]}"#,
        ))
        .unwrap();
        assert_eq!(agents_res["ok"], true, "{agents_res}");
        let body = agents_res["body"].as_str().unwrap_or("");
        assert!(
            !body.contains("agent-ungranted") && !body.contains("Shadow"),
            "agent entry without policy grant must not appear in membership: {body}"
        );

        // 2. Authoritative workspace/members with only Ada: still no agent.
        let people_only: Json = serde_json::from_str(&crate::web_set_reading(
            handle,
            "workspace/members",
            r#"{"people":[{"actor":{"member":{"person":"ada"}},"name":"Ada"}]}"#,
        ))
        .unwrap();
        assert_eq!(people_only["ok"], true, "{people_only}");
        let body = people_only["body"].as_str().unwrap_or("");
        assert!(
            !body.contains("agent-ungranted") && !body.contains("Shadow"),
            "people-only workspace/members must not synthesize ungranted agent: {body}"
        );

        // 3. Authoritative workspace/members admits agent-granted -> appears.
        let admitted: Json = serde_json::from_str(&crate::web_set_reading(
            handle,
            "workspace/members",
            r#"{"people":[{"actor":{"member":{"person":"ada"}},"name":"Ada"},{"actor":{"member":{"agent":{"id":"agent-granted","person":"ada"}}},"name":"Helper"}]}"#,
        ))
        .unwrap();
        assert_eq!(admitted["ok"], true, "{admitted}");
        let body = admitted["body"].as_str().unwrap_or("");
        assert!(
            body.contains("agent-granted") || body.contains("Helper"),
            "policy-admitted agent should appear in served web reading: {body}"
        );

        // 4. Absent/refused workspace/members read while the agent list is STILL populated must
        //    clear the previously granted member list (never leaving stale membership behind).
        let cleared: Json =
            serde_json::from_str(&crate::web_set_reading(handle, "workspace/members", "null"))
                .unwrap();
        assert_eq!(cleared["ok"], true, "{cleared}");
        let body = cleared["body"].as_str().unwrap_or("");
        assert!(
            !body.contains("agent-granted")
                && !body.contains("Helper")
                && !body.contains("agent-ungranted"),
            "clearing/absent workspace/members must drop stale membership even with populated agent list: {body}"
        );

        // 5. Re-admit then retire final agent (empty agents + people-only workspace/members) -> cleanly removed.
        let _ = crate::web_set_reading(
            handle,
            "workspace/members",
            r#"{"people":[{"actor":{"member":{"person":"ada"}},"name":"Ada"},{"actor":{"member":{"agent":{"id":"agent-granted","person":"ada"}}},"name":"Helper"}]}"#,
        );
        let retired: Json = serde_json::from_str(&crate::web_set_reading(
            handle,
            "workspace:tilo.workspace.agent",
            r#"{"agents":[]}"#,
        ))
        .unwrap();
        assert_eq!(retired["ok"], true);
        let removed: Json = serde_json::from_str(&crate::web_set_reading(
            handle,
            "workspace/members",
            r#"{"people":[{"actor":{"member":{"person":"ada"}},"name":"Ada"}]}"#,
        ))
        .unwrap();
        assert_eq!(removed["ok"], true);
        let body = removed["body"].as_str().unwrap_or("");
        assert!(
            !body.contains("agent-granted") && !body.contains("Helper"),
            "removing the final agent must remove it from served web membership: {body}"
        );
        assert!(crate::web_close_app(handle));
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "end-to-end web bridge hydration and revocation test"
    )]
    fn hydrate_and_forget_drops_revoked_documents_including_last_while_keeping_local_root() {
        use tilo_ui_base::automerge;
        use tilo_ui_base::automerge::transaction::Transactable as _;

        let mut files = BTreeMap::new();
        files.insert(
            "apps/tl/private_notes/app.ids".to_owned(),
            "app = pvt00001\nNote = n0000001\nNote.title = ftitle01\nNotebook = nb000001\nwindow = w0000001\n".to_owned(),
        );
        files.insert(
            "apps/tl/private_notes/app.tl".to_owned(),
            r#"
app so.tilo.private_notes "PrivateNotes"
type Note { title: Text = "" }
type Notebook {
    label: Text = "Local Draft"
    notes: Collection<Note>
}
root notebook: Notebook
default view window for Notebook
view window(n: Notebook) {
    stack {
        ui.Text(n.label)
        for item in n.notes {
            ui.Text(item.title)
        }
    }
}
"#
            .to_owned(),
        );
        let files_json = serde_json::to_string(&files).unwrap();
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files_json,
            "apps/tl/private_notes",
            r#"{"viewerId":"ada","viewerName":"Ada"}"#,
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "open failed: {opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();

        let make_note_doc = |id: &str, title: &str| -> String {
            let mut doc = automerge::Automerge::new();
            doc.transact::<_, _, automerge::AutomergeError>(|tx| {
                tx.put(automerge::ROOT, "w", "*")?;
                let rec = tx.put_object(
                    automerge::ROOT,
                    format!("r:root-nb000001/{id}"),
                    automerge::ObjType::Map,
                )?;
                tx.put(&rec, "k", "tl.so.tilo.private_notes.Note")?;
                tx.put(&rec, "p", "root-nb000001")?;
                let fields = tx.put_object(&rec, "f", automerge::ObjType::Map)?;
                let text = tx.put_object(&fields, "title", automerge::ObjType::Text)?;
                tx.splice_text(&text, 0, 0, title)?;
                Ok(())
            })
            .unwrap();
            let mut hex = String::new();
            for b in doc.save() {
                let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{b:02x}"));
            }
            hex
        };
        let doc_a = "reader-a/tl.so.tilo.private_notes.Note/n-1~0";
        let doc_b = "reader-a/tl.so.tilo.private_notes.Note/n-2~0";
        let hex_a = make_note_doc("n-1", "Secret Alpha");
        let hex_b = make_note_doc("n-2", "Secret Beta");

        // 1. Hydrate both private documents: both note rows render alongside the local root.
        let both: Json = serde_json::from_str(&crate::web_hydrate(
            handle,
            &serde_json::json!({
                "documents": [[doc_a, hex_a], [doc_b, hex_b]],
                "forget": []
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(both["ok"], true, "{both}");
        let body = both["body"].as_str().unwrap_or("");
        assert!(body.contains("Local Draft"), "local root present: {body}");
        assert!(body.contains("root-nb000001/n-1"), "doc_a hydrated: {body}");
        assert!(body.contains("root-nb000001/n-2"), "doc_b hydrated: {body}");

        assert!(
            body.contains("Secret Alpha") && body.contains("Secret Beta"),
            "visible note contents after hydration: {body}"
        );
        // 2. Revoke doc_a (one of two): doc_a disappears, doc_b and local root stay.
        let one_left: Json = serde_json::from_str(&crate::web_hydrate(
            handle,
            &serde_json::json!({
                "documents": [[doc_b, hex_b]],
                "forget": [doc_a]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(one_left["ok"], true, "{one_left}");
        let body = one_left["body"].as_str().unwrap_or("");
        assert!(body.contains("Local Draft"), "local root preserved: {body}");
        assert!(
            !body.contains("root-nb000001/n-1"),
            "revoked doc_a forgotten: {body}"
        );
        assert!(
            body.contains("root-nb000001/n-2"),
            "remaining doc_b still shown: {body}"
        );

        assert!(
            !body.contains("Secret Alpha") && body.contains("Secret Beta"),
            "visible note contents after hydration: {body}"
        );
        // 3. Revoke doc_b (the last readable document): doc_b disappears, local root stays.
        let none_left: Json = serde_json::from_str(&crate::web_hydrate(
            handle,
            &serde_json::json!({
                "documents": [],
                "forget": [doc_b]
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(none_left["ok"], true, "{none_left}");
        let body = none_left["body"].as_str().unwrap_or("");
        assert!(
            body.contains("Local Draft"),
            "local root preserved when last doc revoked: {body}"
        );
        assert!(
            !body.contains("root-nb000001/n-1") && !body.contains("root-nb000001/n-2"),
            "last revoked doc forgotten: {body}"
        );
        assert!(
            !body.contains("Secret Alpha") && !body.contains("Secret Beta"),
            "visible note contents after hydration: {body}"
        );
        assert!(crate::web_close_app(handle));
    }

    fn mini_chat_files() -> BTreeMap<String, String> {
        let mut files = BTreeMap::new();
        files.insert(
            "apps/tl/mini_chat/app.ids".to_owned(),
            concat!(
                "app = mch00001\n",
                "Conversations = conv0001\n",
                "TextChannel = chan0001\n",
                "TextChannel.name = fname001\n",
                "Message = msg00001\n",
                "Message.body = fbody001\n",
                "sidebar = vside001\n",
                "channel = vchan001\n",
            )
            .to_owned(),
        );
        files.insert(
            "apps/tl/mini_chat/app.tl".to_owned(),
            r#"
app so.tilo.mini_chat "MiniChat"
type Message { body: Text = "" }
type TextChannel {
    name: Text = ""
    messages: Collection<Message>
}
type Conversations {
    channels: Collection<TextChannel>
}
root conversations: Conversations
default view sidebar for Conversations
default view channel for TextChannel

primary action new_channel(all: Conversations, name: Text = "general") -> TextChannel {
    all.channels.insert(TextChannel(name: name))
}

action send(to: TextChannel, body: Text) -> Message {
    to.messages.insert(Message(body: body))
}

view sidebar(all: Conversations) {
    stack {
        ui.Button("New text channel") {
            on press: new_channel(all, name: "design")
        } as new_ch_btn
        for c in all.channels {
            ui.ListRow(c.name, item: c)
        }
    }
}

view channel(c: TextChannel) {
    state typed: Text = ""
    stack {
        ui.Text("Channel: {c.name}")
        ui.TextInput(bind: typed, placeholder: "Message") as composer
        ui.Button("Send") {
            on press: send(c, typed)
        } as send_btn
    }
}
"#
            .to_owned(),
        );
        files
    }

    fn design_channel() -> String {
        use tilo_ui_base::automerge;
        use tilo_ui_base::automerge::transaction::Transactable as _;

        let mut doc = automerge::Automerge::new();
        doc.transact::<_, _, automerge::AutomergeError>(|tx| {
            tx.put(automerge::ROOT, "w", "*")?;
            let rec = tx.put_object(
                automerge::ROOT,
                "r:root-conv0001/ch-daemon9",
                automerge::ObjType::Map,
            )?;
            tx.put(&rec, "k", "tl.so.tilo.mini_chat.TextChannel")?;
            tx.put(&rec, "p", "root-conv0001")?;
            let fields = tx.put_object(&rec, "f", automerge::ObjType::Map)?;
            let name = tx.put_object(&fields, "name", automerge::ObjType::Text)?;
            tx.splice_text(&name, 0, 0, "design")?;
            Ok(())
        })
        .unwrap();
        let mut hex = String::new();
        for b in doc.save() {
            let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{b:02x}"));
        }
        hex
    }

    // An imported root arrives with the workspace, unlike the window's own root.
    fn conversations_root() -> String {
        use tilo_ui_base::automerge;
        use tilo_ui_base::automerge::transaction::Transactable as _;
        let mut doc = automerge::Automerge::new();
        doc.transact::<_, _, automerge::AutomergeError>(|tx| {
            tx.put(automerge::ROOT, "w", "*")?;
            let root =
                tx.put_object(automerge::ROOT, "r:root-conv0001", automerge::ObjType::Map)?;
            tx.put(&root, "k", "tl.so.tilo.mini_chat.Conversations")?;
            tx.put_object(&root, "f", automerge::ObjType::Map)?;
            Ok(())
        })
        .unwrap();
        let mut hex = String::new();
        for b in doc.save() {
            let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{b:02x}"));
        }
        hex
    }

    #[test]
    fn show_made_selects_an_imported_channel_in_the_current_view() {
        let mut files = mini_chat_files();
        files.insert(
            "apps/tl/inbox/app.tl".into(),
            r#"
app so.tilo.inbox "Inbox"
use so.tilo.mini_chat as chat
type Inbox {}
root Inbox
default view window for Inbox
view window(all: Inbox) {
    state current: Text = "No selection"
    on show(c: chat.TextChannel): set(current, c.name)
    stack {
        ui.Button("Create") {
            on press: {
                let made = chat.new_channel(chat.conversations, name: "design")
                set(current, made.name)
            }
        }
        ui.Text("Inbox: {current}")
        for c in chat.conversations.channels { ui.Text(c.name) }
    }
}
"#
            .into(),
        );
        let parse = |raw: String| -> Json {
            let result: Json = serde_json::from_str(&raw).unwrap();
            assert_eq!(result["ok"], true, "{result}");
            result
        };
        let opened = parse(crate::web_open_app(
            &serde_json::to_string(&files).unwrap(),
            "apps/tl/inbox",
            r#"{"viewerId":"ada","viewerName":"Ada"}"#,
        ));
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let key = opened["body"]
            .as_str()
            .unwrap()
            .split_once(">Create</span>")
            .unwrap()
            .0
            .rsplit_once("data-k=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let created = parse(crate::web_act(
            handle,
            &serde_json::json!({"kind":"fire", "key":key, "ev":"press"}).to_string(),
        ));
        let calls = created["pressed"].as_array().unwrap();
        assert_eq!(calls.len(), 1, "{created}");
        assert_eq!(calls[0]["action"], "new_channel");
        assert_eq!(calls[0]["argument"]["name"], "design");
        let hydrated = parse(crate::web_hydrate(
            handle,
            &serde_json::json!({
                "documents": [
                    ["all/tl.so.tilo.mini_chat.Conversations/root-conv0001~0", conversations_root()],
                    ["all/tl.so.tilo.mini_chat.TextChannel/ch-daemon9~0", design_channel()]
                ],
                "forget": []
            }).to_string(),
        ));
        assert!(
            hydrated["body"].as_str().unwrap().contains("design"),
            "{hydrated}"
        );
        let shown = parse(crate::web_act(
            handle,
            r#"{"kind":"show_made","resources":["tl:so.tilo.mini_chat:root-conv0001/ch-daemon9"],"opens":false}"#,
        ));
        assert!(
            shown["body"].as_str().unwrap().contains("Inbox: design"),
            "{shown}"
        );
        assert!(crate::web_close_app(handle));
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "end-to-end web bridge channel creation and immediate send test"
    )]
    fn show_made_opens_returned_channel_and_routes_immediate_first_send() {
        let files = mini_chat_files();
        let files_json = serde_json::to_string(&files).unwrap();
        let opened: Json = serde_json::from_str(&crate::web_open_app(
            &files_json,
            "apps/tl/mini_chat",
            r#"{"viewerId":"ada","viewerName":"Ada"}"#,
        ))
        .unwrap();
        assert_eq!(opened["ok"], true, "open failed: {opened}");
        let handle = u32::try_from(opened["handle"].as_u64().unwrap()).unwrap();
        let initial_body = opened["body"].as_str().unwrap_or("");
        let active = || {
            let state: Json = serde_json::from_str(&crate::web_active_document(handle)).unwrap();
            assert_eq!(state["ok"], true);
            state["document"].clone()
        };
        assert!(active().is_null());
        let extract_key = |html: &str, needle: &str| -> String {
            let marker = "data-k=\"";
            let pos = html
                .find(needle)
                .unwrap_or_else(|| panic!("missing `{needle}` in: {html}"));
            let before = html.get(..pos).unwrap();
            let k_start = before
                .rfind(marker)
                .unwrap_or_else(|| panic!("missing data-k before `{needle}` in: {html}"))
                + marker.len();
            let rest = before.get(k_start..).unwrap();
            let k_end = rest.find('"').expect("closing quote for data-k");
            rest.get(..k_end).unwrap().to_owned()
        };

        // 1. Click "New text channel": emits `new-channel` with `opens: true`.
        let new_ch_key = extract_key(initial_body, ">New text channel</span>");
        let created: Json = serde_json::from_str(&crate::web_act(
            handle,
            &serde_json::json!({"kind": "fire", "key": new_ch_key, "ev": "press"}).to_string(),
        ))
        .unwrap();
        assert_eq!(created["ok"], true, "{created}");
        let pressed = created["pressed"].as_array().expect("pressed array");
        assert_eq!(pressed.len(), 1, "expected new_channel press: {pressed:?}");
        assert_eq!(pressed[0]["action"], "new_channel");
        assert_eq!(pressed[0]["opens"], true);
        assert!(
            pressed[0]["provisional"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "provisional detail id emitted: {pressed:?}"
        );

        // 2. Hydrate the daemon's CRDT document containing the real channel ID `ch-daemon9`
        //    (different from the local optimistic ID created in step 1).
        let hex = design_channel();
        let hydrated: Json = serde_json::from_str(&crate::web_hydrate(
            handle,
            &serde_json::json!({
                "documents": [["all/tl.so.tilo.mini_chat.TextChannel/ch-daemon9~0", hex]],
                "forget": []
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(hydrated["ok"], true, "{hydrated}");

        // 3. Apply `show_made` with the daemon-returned channel address (no manual reselection).
        let shown: Json = serde_json::from_str(&crate::web_act(
            handle,
            &serde_json::json!({
                "kind": "show_made",
                "resources": ["tl:so.tilo.mini_chat:root-conv0001/ch-daemon9"],
                "opens": true
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(shown["ok"], true, "{shown}");
        let detail_body = shown["body"].as_str().unwrap_or("");
        assert!(
            detail_body.contains("Channel: design") && !detail_body.contains("w-notice"),
            "detail view opened daemon channel without error: {detail_body}"
        );
        assert!(
            detail_body.contains("data-record=\"root-conv0001/ch-daemon9\""),
            "composer scoped to daemon channel ID: {detail_body}"
        );
        let detail = active();
        assert_eq!(detail["app"], "so.tilo.mini_chat");
        assert_eq!(detail["record"], "root-conv0001/ch-daemon9");
        assert_eq!(detail["windowTitle"], "design");

        // 4. Immediately type and press Send without reselecting or reloading.
        let input_pos = detail_body.find("<input").expect("composer input rendered");
        let after_input = detail_body.get(input_pos..).unwrap();
        let k_start = after_input.find("data-k=\"").expect("composer data-k") + "data-k=\"".len();
        let rest_k = after_input.get(k_start..).unwrap();
        let k_end = rest_k.find('"').unwrap();
        let composer_key = rest_k.get(..k_end).unwrap().to_owned();
        let send_key = extract_key(detail_body, ">Send</span>");

        let edited: Json = serde_json::from_str(&crate::web_act(
            handle,
            &serde_json::json!({
                "kind": "edit",
                "key": composer_key,
                "text": "Hello daemon channel"
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(edited["ok"], true, "{edited}");

        let sent: Json = serde_json::from_str(&crate::web_act(
            handle,
            &serde_json::json!({"kind": "fire", "key": send_key, "ev": "press"}).to_string(),
        ))
        .unwrap();
        assert_eq!(sent["ok"], true, "{sent}");
        let sent_pressed = sent["pressed"].as_array().expect("send pressed array");
        assert_eq!(
            sent_pressed.len(),
            1,
            "expected send press: {sent_pressed:?}"
        );
        assert_eq!(sent_pressed[0]["action"], "send");
        assert_eq!(sent_pressed[0]["opens"], false);
        assert_eq!(
            sent_pressed[0]["resource_params"],
            serde_json::json!(["to"])
        );
        assert_eq!(
            sent_pressed[0]["resource"], "tl:so.tilo.mini_chat:root-conv0001/ch-daemon9",
            "first send must target the daemon-returned channel ID: {sent_pressed:?}"
        );
        let _ = crate::web_act(handle, r#"{"kind":"back"}"#);
        assert!(active().is_null());
        let _ = crate::web_act(
            handle,
            r#"{"kind":"open","open":"root-conv0001/ch-daemon9"}"#,
        );
        assert_eq!(active()["record"], detail["record"]);
        let _ = crate::web_hydrate(
            handle,
            r#"{"forget":["all/tl.so.tilo.mini_chat.TextChannel/ch-daemon9~0"]}"#,
        );
        assert!(active().is_null());
        assert!(crate::web_close_app(handle));
    }
}
