//! A layout kept as one document: every workspace a host holds, its strips, groups and windows, and
//! how that host showed it. A native session keeps no such document — its layout is the workspaces'
//! layout records, which every member shows — and a page keeps its own copy of the layout here.
//! This module is the only definition of the shape: [`seed`] writes it from a [`Layout`],
//! [`rebuild`] reads it back. Topology is [`crate::topology`]'s; the host owns the document, decides
//! when to commit, and stamps history.
//! Shape: `{ active: workspace id,
//! window_records_v1?: {tab id → record id}, window_authors_v1?: {strip or
//! tab id → person}, window_opened_by_v1?: {tab id → json agent run},
//! window_states_v1?: {tab id → json sealed state},
//! view_v1: json, workspaces: [ { id: workspace id, name, owner?,
//! members: {person → json role}, members_joined_v1: {person → json Unix ms}, grants: {id → json}, sandbox: {id → json},
//! presets_v1: {key → json},
//! effect_receipts_v1: {invocation → json},
//! automations_v1: {shortcut id → json},
//! kind_v1?: "canvas", canvas_v1?: {group id → json place},
//! floats_v1?: {group id → json float}, local_v1?: json,
//! strips: [ { id, name, window_groups: [ { id, tabs: [ { id, title, app_title?, tile_json } ] } ] } ] } ] }`.
//! Canvas places and floats are the workspace's layout, `local_v1` is what only
//! this device reads, and `view_v1` is how this device shows the layout; none reaches
//! another device, all are here because it is the one store of the layout. A document a
//! workspace shares ([`write_shared`]) holds neither `view_v1` nor `active`: how a person
//! shows the layout is theirs, and stays in their own view of it ([`crate::person_view`]).
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use tilo_automerge::{ReadTyped as _, WriteTyped as _};
use tilo_sort::CompactSort as _;

use automerge::{
    AutoCommit, ObjId, ObjType, Prop, ROOT, ReadDoc, ScalarValue, Value, transaction::Transactable,
};
use tilo_action_policy::{Grant, Grantee, Preset, Role, WorkspacePolicy};

use crate::app::AppKind;
use crate::ids::{GroupId, StripId, TabId, WorkspaceId};
use crate::layout::{CanvasPlace, FloatPlace, LayoutKind, WorkspaceLayout};
use crate::layout::{Strip, Tab, TileContent, WindowGroup};
use crate::partition::OutputPartition;
use crate::projection::{WORKSPACE_AUTOMATIONS_KEY, WORKSPACE_EFFECT_RECEIPTS_KEY};
use crate::serde_ids::deserialize_id_map;
use crate::tree::Layout;
use crate::tree::Workspace;
use crate::width::WindowWidth;
use tilo_actions::receipt::WorkspaceEffectReceipt;

const WORKSPACES_KEY: &str = "workspaces";
pub(crate) const ACTIVE_KEY: &str = "active";
const VIEW_KEY: &str = "view_v1";
const LOCAL_KEY: &str = "local_v1";
const GRANTS_KEY: &str = "grants";
const SANDBOX_KEY: &str = "sandbox";
const PRESETS_KEY: &str = "presets_v1";
const TASKS_KEY: &str = "tasks_v1";
const STRIPS_KEY: &str = "strips";
pub(crate) const GROUPS_KEY: &str = "window_groups";
const TABS_KEY: &str = "tabs";
const KIND_KEY: &str = "kind_v1";
const CANVAS_KEY: &str = "canvas_v1";
const FLOATS_KEY: &str = "floats_v1";
const RECORDS_KEY: &str = "window_records_v1";
const ITEMS_KEY: &str = "window_items_v1";
const WINDOW_AUTHORS_KEY: &str = "window_authors_v1";
const OPENED_BY_KEY: &str = "window_opened_by_v1";
/// Each window's own state, sealed to its readers, by tab ([`crate::window_state`]).
const WINDOW_STATES_KEY: &str = "window_states_v1";

/// The map key a named grant set is stored under: a digest of its case-folded name, so two
/// spellings of one name share a key.
pub fn preset_key(name: &str) -> String {
    blake3::hash(name.trim().to_lowercase().as_bytes())
        .to_hex()
        .to_string()
}

fn obj(doc: &AutoCommit, parent: &ObjId, prop: impl Into<Prop>) -> Option<ObjId> {
    doc.get(parent, prop).ok().flatten().map(|(_, id)| id)
}

fn workspace_entries(doc: &AutoCommit) -> Vec<(WorkspaceId, ObjId)> {
    let Some(list) = obj(doc, &ROOT, WORKSPACES_KEY) else {
        return Vec::new();
    };
    (0..doc.length(&list))
        .filter_map(|i| {
            let entry = obj(doc, &list, i)?;
            Some((WorkspaceId::read(doc, &entry)?, entry))
        })
        .collect()
}

/// The child `key` of `parent` as an object of type `kind`: the existing one
/// when it already has that type, otherwise a fresh one in its place.
fn child_object(doc: &mut AutoCommit, parent: &ObjId, key: &str, kind: ObjType) -> Option<ObjId> {
    match obj(doc, parent, key) {
        Some(id) if doc.object_type(&id).ok() == Some(kind) => Some(id),
        _ => doc.put_object(parent, key, kind).ok(),
    }
}

fn warn_doc_error(op: &str, key: impl std::fmt::Display, error: &automerge::AutomergeError) {
    eprintln!("tilo-desktop-model: desktop_doc {op} `{key}` failed: {error}");
}

/// Compared as JSON values rather than bytes: a map inside `value`
/// serialises in a different order once it has been read back, and that is
/// not a change. `false` when `value` does not serialise.
fn put_json_if_changed<T: serde::Serialize>(
    doc: &mut AutoCommit,
    parent: &ObjId,
    key: &str,
    value: &T,
) -> bool {
    let Ok(wanted) = serde_json::to_value(value) else {
        return false;
    };
    let current = doc
        .bytes_at(parent, key)
        .and_then(|blob| serde_json::from_slice::<serde_json::Value>(&blob).ok());
    if current.as_ref() != Some(&wanted)
        && let Ok(blob) = serde_json::to_vec(value)
        && let Err(error) = doc.put(parent, key, ScalarValue::Bytes(blob))
    {
        warn_doc_error("put", key, &error);
    }
    true
}

fn delete_if_present(doc: &mut AutoCommit, parent: &ObjId, key: &str) {
    if doc.get(parent, key).ok().flatten().is_some()
        && let Err(error) = doc.delete(parent, key)
    {
        warn_doc_error("delete", key, &error);
    }
}

/// Make the map `key` hold exactly `items`, as JSON blobs: changed blobs are
/// rewritten and keys no longer present are deleted.
fn sync_blob_map<T: serde::Serialize>(
    doc: &mut AutoCommit,
    parent: &ObjId,
    key: &str,
    items: impl IntoIterator<Item = (String, T)>,
) {
    let Some(map) = child_object(doc, parent, key, ObjType::Map) else {
        return;
    };
    let mut wanted = HashSet::new();
    for (item_key, item) in items {
        if put_json_if_changed(doc, &map, &item_key, &item) {
            wanted.insert(item_key);
        }
    }
    let stale: Vec<String> = doc.keys(&map).filter(|k| !wanted.contains(k)).collect();
    for item_key in stale {
        if let Err(error) = doc.delete(&map, item_key.as_str()) {
            warn_doc_error("delete", &item_key, &error);
        }
    }
}

/// The id an entry of an id-keyed list is kept under: a window's, group's or strip's number, or
/// a workspace's id as text.
trait EntryId: Copy + Eq + std::hash::Hash {
    fn read(doc: &AutoCommit, entry: &ObjId) -> Option<Self>;
    fn scalar(self) -> ScalarValue;
}

impl EntryId for u64 {
    fn read(doc: &AutoCommit, entry: &ObjId) -> Option<Self> {
        doc.uint_at(entry, "id")
    }

    fn scalar(self) -> ScalarValue {
        ScalarValue::Uint(self)
    }
}

impl EntryId for WorkspaceId {
    fn read(doc: &AutoCommit, entry: &ObjId) -> Option<Self> {
        WorkspaceId::parse(&doc.str_at(entry, "id")?)
    }

    fn scalar(self) -> ScalarValue {
        ScalarValue::Str(self.to_string().into())
    }
}

fn entry_id<K: EntryId>(doc: &AutoCommit, list: &ObjId, index: usize) -> Option<K> {
    obj(doc, list, index).and_then(|entry| K::read(doc, &entry))
}

/// Make the list of id-keyed map entries `list` match `items`, in order.
/// An entry whose id is still wanted is updated in place by `write`; a
/// missing one is inserted; a stale or duplicate one is deleted. Only a
/// reorder rewrites an entry whole, because an automerge list has no move.
fn sync_list<T, K: EntryId>(
    doc: &mut AutoCommit,
    list: &ObjId,
    items: &[T],
    id_of: impl Fn(&T) -> K,
    mut write: impl FnMut(&mut AutoCommit, &ObjId, &T),
) {
    let wanted: HashSet<K> = items.iter().map(&id_of).collect();
    let mut seen = HashSet::new();
    let mut doomed = Vec::new();
    for index in 0..doc.length(list) {
        match entry_id::<K>(doc, list, index) {
            Some(id) if wanted.contains(&id) && seen.insert(id) => {}
            _ => doomed.push(index),
        }
    }
    for index in doomed.into_iter().rev() {
        if let Err(error) = doc.delete(list, index) {
            warn_doc_error("delete", index, &error);
        }
    }
    for (index, item) in items.iter().enumerate() {
        let id = id_of(item);
        if entry_id(doc, list, index) == Some(id) {
            if let Some(entry) = obj(doc, list, index) {
                write(doc, &entry, item);
            }
            continue;
        }
        let later = (index.saturating_add(1)..doc.length(list))
            .find(|&j| entry_id(doc, list, j) == Some(id));
        if let Some(later) = later
            && let Err(error) = doc.delete(list, later)
        {
            warn_doc_error("delete", later, &error);
        }
        let at = index.min(doc.length(list));
        let Ok(entry) = doc.insert_object(list, at, ObjType::Map) else {
            continue;
        };
        if let Err(error) = doc.put(&entry, "id", id.scalar()) {
            warn_doc_error("put", "id", &error);
        }
        write(doc, &entry, item);
    }
    for index in (items.len()..doc.length(list)).rev() {
        if let Err(error) = doc.delete(list, index) {
            warn_doc_error("delete", index, &error);
        }
    }
}

fn write_tab(doc: &mut AutoCommit, entry: &ObjId, tab: &Tab) {
    if let Err(error) = doc.put_str_if_changed(entry, "title", &tab.title) {
        warn_doc_error("put", "title", &error);
    }
    match &tab.app_title {
        Some(app_title) => {
            if let Err(error) = doc.put_str_if_changed(entry, "app_title", app_title) {
                warn_doc_error("put", "app_title", &error);
            }
        }
        None => delete_if_present(doc, entry, "app_title"),
    }
    put_json_if_changed(doc, entry, "tile_json", &tab.tile);
    if tab.view.is_empty() {
        delete_if_present(doc, entry, "view");
    } else if let Err(error) = doc.put_str_if_changed(entry, "view", &tab.view) {
        warn_doc_error("put", "view", &error);
    }
    if tab.pinned {
        if doc.bool_at(entry, "pinned") != Some(true)
            && let Err(error) = doc.put(entry, "pinned", true)
        {
            warn_doc_error("put", "pinned", &error);
        }
    } else {
        delete_if_present(doc, entry, "pinned");
    }
}

fn write_group(doc: &mut AutoCommit, entry: &ObjId, group: &WindowGroup) {
    if let Some(tabs) = child_object(doc, entry, TABS_KEY, ObjType::List) {
        sync_list(doc, &tabs, &group.tabs, |tab| tab.id, write_tab);
    }
}

fn write_strip(doc: &mut AutoCommit, entry: &ObjId, strip: &Strip) {
    if let Err(error) = doc.put_str_if_changed(entry, "name", &strip.name) {
        warn_doc_error("put", "name", &error);
    }
    if let Some(groups) = child_object(doc, entry, GROUPS_KEY, ObjType::List) {
        sync_list(
            doc,
            &groups,
            &strip.window_groups,
            |group| group.id,
            write_group,
        );
    }
}

fn write_workspace(doc: &mut AutoCommit, entry: &ObjId, ws: &Workspace) {
    match ws.policy.owner() {
        Some(owner) => {
            if let Err(error) = doc.put_str_if_changed(entry, "owner", owner) {
                warn_doc_error("put", "owner", &error);
            }
        }
        None => delete_if_present(doc, entry, "owner"),
    }
    sync_blob_map(
        doc,
        entry,
        GRANTS_KEY,
        ws.policy
            .grants
            .iter()
            .map(|grant| (grant.id.as_str().to_owned(), grant)),
    );
    sync_blob_map(
        doc,
        entry,
        SANDBOX_KEY,
        ws.sandbox.iter().map(|cap| (cap.id.clone(), cap)),
    );
    sync_blob_map(
        doc,
        entry,
        PRESETS_KEY,
        ws.presets
            .iter()
            .map(|preset| (preset_key(&preset.name), preset)),
    );
    // Workspaces kept tasks here before the Tasks app kept them.
    delete_if_present(doc, entry, TASKS_KEY);
    sync_blob_map(
        doc,
        entry,
        WORKSPACE_EFFECT_RECEIPTS_KEY,
        ws.effect_receipts
            .iter()
            .map(|receipt| (receipt.invocation.0.to_string(), receipt)),
    );
    sync_blob_map(
        doc,
        entry,
        WORKSPACE_AUTOMATIONS_KEY,
        ws.shortcuts
            .iter()
            .map(|shortcut| (shortcut.id().to_owned(), shortcut)),
    );
    write_layout(doc, entry, &ws.layout);
    write_local(doc, entry, ws);
    if let Some(strips) = child_object(doc, entry, STRIPS_KEY, ObjType::List) {
        sync_list(
            doc,
            &strips,
            &ws.strips,
            |strip| strip.id.raw(),
            write_strip,
        );
    }
}

/// The workspace's own fields that this device reads and no other needs, as
/// one blob; a workspace with none of them has no key.
fn write_local(doc: &mut AutoCommit, entry: &ObjId, ws: &Workspace) {
    let local = Local::of(ws);
    if local.is_empty() {
        delete_if_present(doc, entry, LOCAL_KEY);
    } else {
        put_json_if_changed(doc, entry, LOCAL_KEY, &local);
    }
}

/// The workspace's layout: its kind only when it is not the strips
/// every workspace starts with, and its canvas places and floats once it has
/// any.
fn write_layout(doc: &mut AutoCommit, entry: &ObjId, layout: &WorkspaceLayout) {
    match layout.kind {
        LayoutKind::Strips => delete_if_present(doc, entry, KIND_KEY),
        LayoutKind::Canvas => {
            if let Err(error) = doc.put_str_if_changed(entry, KIND_KEY, LayoutKind::Canvas.as_str())
            {
                warn_doc_error("put", KIND_KEY, &error);
            }
        }
    }
    if !layout.places.is_empty() || obj(doc, entry, CANVAS_KEY).is_some() {
        sync_blob_map(
            doc,
            entry,
            CANVAS_KEY,
            layout
                .places
                .iter()
                .map(|(group, place)| (group.to_string(), place)),
        );
    }
    if !layout.floats.is_empty() || obj(doc, entry, FLOATS_KEY).is_some() {
        sync_blob_map(
            doc,
            entry,
            FLOATS_KEY,
            layout
                .floats
                .iter()
                .map(|(group, float)| (group.to_string(), float)),
        );
    }
}

fn read_layout(doc: &AutoCommit, entry: &ObjId) -> WorkspaceLayout {
    WorkspaceLayout {
        kind: doc
            .str_at(entry, KIND_KEY)
            .map_or(LayoutKind::Strips, |kind| LayoutKind::parse(&kind)),
        places: read_keyed_blob_map::<CanvasPlace>(doc, entry, CANVAS_KEY)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(group, place)| Some((group.parse().ok()?, place.window())))
            .collect(),
        floats: read_keyed_blob_map::<FloatPlace>(doc, entry, FLOATS_KEY)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(group, float)| Some((group.parse().ok()?, float)))
            .collect(),
    }
}

fn read_local(doc: &AutoCommit, entry: &ObjId) -> Option<Local> {
    let bytes = doc.bytes_at(entry, LOCAL_KEY)?;
    serde_json::from_slice(&bytes).ok()
}

/// How this device shows the layout: which strip and group are in front in each
/// workspace, how wide each group is, whether it is maximized, which of its tabs is
/// in front, and which display it is on.
/// The device's own, but kept in this document all the same: a layout reopened without
/// it puts every window back at a default width, and a version restored from the
/// history could not put the layout back with the windows.
#[derive(Debug, Default, Serialize, Deserialize)]
struct View {
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    active_strip: HashMap<WorkspaceId, StripId>,
    #[serde(
        default,
        skip_serializing_if = "HashMap::is_empty",
        deserialize_with = "deserialize_id_map"
    )]
    active_group: HashMap<StripId, GroupId>,
    #[serde(default, skip_serializing_if = "OutputPartition::is_empty")]
    outputs: OutputPartition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fullscreen: Option<GroupId>,
    /// Each group's look, by group id.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    groups: HashMap<GroupId, Look>,
}

/// One group as this device shows it.
#[derive(Debug, Serialize, Deserialize)]
struct Look {
    width: WindowWidth,
    maximized: bool,
    active_tab: TabId,
}

impl View {
    fn of(desktop: &Layout) -> Self {
        let mut groups = HashMap::new();
        for workspace in &desktop.workspaces {
            for strip in &workspace.strips {
                for group in &strip.window_groups {
                    groups.insert(
                        group.id,
                        Look {
                            width: group.width,
                            maximized: group.maximized,
                            active_tab: group.active_tab,
                        },
                    );
                }
            }
        }
        Self {
            active_strip: desktop.active_strip.clone(),
            active_group: desktop.active_group.clone(),
            outputs: desktop.outputs.clone(),
            fullscreen: desktop.fullscreen,
            groups,
        }
    }
}

/// What a workspace holds that this device reads and no other device needs:
/// the defaults for opening each kind of resource, and which windows this
/// device streams to which peer.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Local {
    #[serde(default, skip_serializing_if = "default_apps_unset")]
    default_apps: desktop_policy::WorkspaceDefaults,
    #[serde(
        default,
        skip_serializing_if = "crate::shared_surfaces::SharedSurfaces::is_empty"
    )]
    shared_surfaces: crate::shared_surfaces::SharedSurfaces,
}

impl Local {
    fn of(workspace: &Workspace) -> Self {
        Self {
            default_apps: workspace.default_apps.clone(),
            shared_surfaces: workspace.shared_surfaces.clone(),
        }
    }

    /// Give `workspace` what the document recorded of it.
    fn apply(self, workspace: &mut Workspace) {
        workspace.default_apps = self.default_apps;
        workspace.shared_surfaces = self.shared_surfaces;
    }

    fn is_empty(&self) -> bool {
        default_apps_unset(&self.default_apps) && self.shared_surfaces.is_empty()
    }
}

fn default_apps_unset(defaults: &desktop_policy::WorkspaceDefaults) -> bool {
    *defaults == desktop_policy::WorkspaceDefaults::default()
}

/// Make `doc` describe exactly `desktop`, writing only the difference. Workspaces,
/// strips, groups and tabs are matched by id, so an unchanged entry keeps its object,
/// its history and any concurrent edit; a rename is one write to `name`. An entry the
/// tree no longer holds is deleted. Best-effort: a failed write skips what is nested
/// under it.
pub fn seed(doc: &mut AutoCommit, desktop: &Layout) {
    let _ = seed_of_the_view(doc, desktop);
}

/// [`seed`], saying whether all it wrote was how this device shows the layout. A host
/// that keeps every change of the layout as its history uses this to write a drag once
/// it is over: a resize writes the view on every frame.
pub fn seed_of_the_view(doc: &mut AutoCommit, desktop: &Layout) -> bool {
    let before = doc.pending_ops();
    let active = desktop.active.to_string();
    if let Err(error) = doc.put_str_if_changed(&ROOT, ACTIVE_KEY, &active) {
        warn_doc_error("put", ACTIVE_KEY, &error);
    }
    put_json_if_changed(doc, &ROOT, VIEW_KEY, &View::of(desktop));
    let after_view = doc.pending_ops();
    write_workspaces(doc, desktop);
    after_view > before && doc.pending_ops() == after_view
}

/// Write the workspaces `tree` holds, with their strips, groups and windows, into `doc`.
fn write_workspaces(doc: &mut AutoCommit, tree: &Layout) {
    if let Some(list) = child_object(doc, &ROOT, WORKSPACES_KEY, ObjType::List) {
        sync_list(doc, &list, &tree.workspaces, Workspace::id, write_workspace);
    }
}

fn read_blob_map<T: serde::de::DeserializeOwned>(
    doc: &AutoCommit,
    parent: &ObjId,
    key: &str,
) -> Option<Vec<T>> {
    let map = obj(doc, parent, key)?;
    Some(
        doc.keys(&map)
            .filter_map(|k| serde_json::from_slice(&doc.bytes_at(&map, k.as_str())?).ok())
            .collect(),
    )
}

/// A map of JSON blobs keyed by string, with the keys.
fn read_keyed_blob_map<T: serde::de::DeserializeOwned>(
    doc: &AutoCommit,
    parent: &ObjId,
    key: &str,
) -> Option<Vec<(String, T)>> {
    let map = obj(doc, parent, key)?;
    Some(
        doc.keys(&map)
            .filter_map(|k| {
                let value = serde_json::from_slice(&doc.bytes_at(&map, k.as_str())?).ok()?;
                Some((k, value))
            })
            .collect(),
    )
}

/// A workspace's owner and grants as the document records them. An absent grants map
/// leaves a freshly created workspace's default grants intact; an existing empty map
/// records a deliberate removal.
/// A workspace's people are its governance's, not the document's: old documents keep
/// the `members` and `members_joined_v1` maps they were written with, and nothing
/// reads them.
type StoredPolicy = (Option<String>, Option<Vec<Grant>>);

/// Read policy fields independently: a new workspace has an owner before its
/// grants map exists, while an explicit empty grants map revokes all grants.
fn read_policy(doc: &AutoCommit, entry: &ObjId) -> StoredPolicy {
    let owner = doc.str_at(entry, "owner");
    let grants = read_blob_map(doc, entry, GRANTS_KEY).map(|mut grants: Vec<Grant>| {
        // Map keys are lexical, but the default role grants have a deliberate order in
        // `workspace_role_grants`: rebuild it (index 10 after 9, not after 1) before
        // exposing the policy to the live tree.
        fn role_order(grant: &Grant) -> usize {
            match grant.grantee {
                Grantee::Role(role) => Role::ALL
                    .iter()
                    .position(|r| *r == role)
                    .unwrap_or(Role::ALL.len()),
                _ => Role::ALL.len(),
            }
        }
        fn role_index(grant: &Grant) -> Option<u64> {
            match grant.grantee {
                Grantee::Role(_) => grant.id.0.rsplit(':').next()?.parse().ok(),
                _ => None,
            }
        }
        grants.compact_sort_by(|left, right| {
            role_order(left)
                .cmp(&role_order(right))
                .then_with(|| role_index(left).cmp(&role_index(right)))
                .then_with(|| left.id.cmp(&right.id))
        });
        grants
    });
    (owner, grants)
}

fn read_presets(doc: &AutoCommit, entry: &ObjId) -> Option<Vec<Preset>> {
    let mut presets: Vec<Preset> = read_blob_map(doc, entry, PRESETS_KEY)?;
    presets.retain(|preset| preset.validate().is_ok());
    tilo_action_policy::sort_presets(&mut presets);
    Some(presets)
}

fn read_shortcuts(doc: &AutoCommit, entry: &ObjId) -> Vec<tilo_automation::SavedShortcut> {
    let mut shortcuts: Vec<tilo_automation::SavedShortcut> =
        obj(doc, entry, WORKSPACE_AUTOMATIONS_KEY)
            .map(|map| {
                doc.keys(&map)
                    .filter_map(|key| {
                        let blob = doc.bytes_at(&map, key.as_str())?;
                        tilo_automation::SavedShortcut::parse(std::str::from_utf8(&blob).ok()?).ok()
                    })
                    .collect()
            })
            .unwrap_or_default();
    shortcuts.compact_sort_by(|left, right| left.id().cmp(right.id()));
    shortcuts
}

fn read_effect_receipts(doc: &AutoCommit, entry: &ObjId) -> Vec<WorkspaceEffectReceipt> {
    let mut receipts: Vec<WorkspaceEffectReceipt> =
        read_blob_map(doc, entry, WORKSPACE_EFFECT_RECEIPTS_KEY).unwrap_or_default();
    receipts.compact_sort_by_key(|receipt| receipt.completed_at);
    // The newest only: what the activity feed shows, and no more
    // ([`tilo_actions::receipt::MAX_EFFECT_RECEIPTS`]). Writing the workspace trims
    // what a layout kept before this bound.
    tilo_actions::receipt::bounded_receipts(&mut receipts);
    receipts
}

/// A tile from a `tile_json` blob, or a bare stub carrying just the title
/// when the blob is absent or does not decode.
fn tile_from_blob(blob: &[u8], title: &str) -> TileContent {
    serde_json::from_slice::<TileContent>(blob).unwrap_or_else(|_| TileContent::Stub {
        kind: AppKind::Other(String::new()),
        label: title.to_string(),
    })
}

/// Refresh `desktop` from `doc`. Everything the document holds comes from it, while
/// `active_strip`, `active_group`, presence and how each group is shown stay as the
/// tree had them ([`rebuild_view`] reads that). Each workspace keeps its existing
/// strips by id, then the document's topology and tabs are folded in, and a group
/// seen for the first time gets local defaults. A document that names no workspace in
/// front of those it holds — a workspace's own layout ([`write_shared`]) names none — shows
/// its first one.
pub fn rebuild(doc: &AutoCommit, desktop: &mut Layout) {
    if obj(doc, &ROOT, WORKSPACES_KEY).is_none() {
        return;
    }
    let entries = workspace_entries(doc);
    let mut rebuilt: Vec<Workspace> = Vec::with_capacity(entries.len());
    for (id, entry) in &entries {
        // The name stays as the shell projected it from the workspace's governance.
        let mut ws = match desktop.workspaces.iter().position(|w| w.id() == *id) {
            Some(existing) => desktop.workspaces.remove(existing),
            None => Workspace::new(*id, String::new()),
        };
        let (owner, grants) = read_policy(doc, entry);
        if let Some(owner) = owner {
            ws.policy.owner = Some(owner);
        }
        if let Some(grants) = grants {
            ws.policy.grants = tilo_action_policy::roles::current_role_grants(grants);
        } else {
            // Old appended entries had no grants map. Reconstruct their
            // canonical defaults even when this tree reuses a cached workspace.
            ws.policy.grants =
                WorkspacePolicy::unowned(ws.id().to_string(), &Grantee::role(Role::Owner)).grants;
        }
        if let Some(sandbox) = read_blob_map(doc, entry, SANDBOX_KEY) {
            ws.sandbox = sandbox;
        }
        if let Some(presets) = read_presets(doc, entry) {
            ws.presets = presets;
        }
        ws.effect_receipts = read_effect_receipts(doc, entry);
        ws.shortcuts = read_shortcuts(doc, entry);
        ws.layout = read_layout(doc, entry);
        if let Some(local) = read_local(doc, entry) {
            local.apply(&mut ws);
        }
        rebuilt.push(ws);
    }
    desktop.workspaces = rebuilt;
    // A layout a workspace shares holds no workspace in front ([`write_shared`]): which one a
    // person shows is their own view of it. The shell shows the first workspace the document holds.
    desktop.active = doc
        .str_at(&ROOT, ACTIVE_KEY)
        .and_then(|text| WorkspaceId::parse(&text))
        .filter(|active| desktop.workspaces.iter().any(|held| held.id() == *active))
        .or_else(|| desktop.workspaces.first().map(Workspace::id))
        .unwrap_or_default();

    for (id, entry) in entries {
        let Some(ws) = desktop.workspaces.iter_mut().find(|w| w.id() == id) else {
            continue;
        };
        rebuild_strips(doc, &entry, ws);
        // A place whose window the record no longer holds stands for nothing: a layout written by a
        // build that left them behind reads back without them, so the first window opened on it is
        // not pushed past a hole.
        ws.forget_gone_places();
    }
    if desktop.active_workspace().is_none()
        && let Some(first) = desktop.workspaces.first()
    {
        desktop.active = first.id();
    }
}

/// Fold the strips of the workspace `entry` into `ws`, each by its id, into
/// the strips it already has of that id.
fn rebuild_strips(doc: &AutoCommit, entry: &ObjId, ws: &mut Workspace) {
    let Some(strips) = obj(doc, entry, STRIPS_KEY) else {
        return;
    };
    for strip_pos in 0..doc.length(&strips) {
        let Some(strip_entry) = obj(doc, &strips, strip_pos) else {
            continue;
        };
        let Some(strip_id) = doc.uint_at(&strip_entry, "id").map(StripId::from) else {
            continue;
        };
        // A strip is kept even with no window on it: the layout has it, and it
        // is named as the person left it.
        let name = doc.str_at(&strip_entry, "name");
        let at = ws.strips.iter().position(|s| s.id == strip_id);
        let strip = if let Some(at) = at {
            ws.strips.get_mut(at)
        } else {
            ws.strips
                .push(Strip::new(strip_id, name.as_deref().unwrap_or_default()));
            ws.strips.last_mut()
        };
        let Some(strip) = strip else {
            continue;
        };
        if let Some(name) = name {
            strip.name = name;
        }
        let Some(groups) = obj(doc, &strip_entry, GROUPS_KEY) else {
            continue;
        };
        for group_pos in 0..doc.length(&groups) {
            let Some(group_entry) = obj(doc, &groups, group_pos) else {
                continue;
            };
            let Some(group_id) = doc.uint_at(&group_entry, "id") else {
                continue;
            };
            let doc_tabs = group_tabs(doc, &group_entry);
            fold_group(strip, group_id, &doc_tabs);
        }
    }
}

/// Read how this device showed the layout from `doc` into `desktop`. [`rebuild`] leaves
/// those on the tree it is given, because a host that holds its own view is the one
/// that knows them; a reader that keeps no view of its own calls this after
/// [`rebuild`] and takes the layout back exactly as it was left.
pub fn rebuild_view(doc: &AutoCommit, desktop: &mut Layout) {
    let Some(view) = view_of(doc) else {
        return;
    };
    desktop.active_strip = view.active_strip;
    desktop.active_group = view.active_group;
    desktop.outputs = view.outputs;
    desktop.fullscreen = view.fullscreen;
    for workspace in &mut desktop.workspaces {
        for strip in &mut workspace.strips {
            for group in &mut strip.window_groups {
                let Some(look) = view.groups.get(&group.id) else {
                    continue;
                };
                group.width = look.width;
                group.maximized = look.maximized;
                if group.tabs.iter().any(|tab| tab.id == look.active_tab) {
                    group.active_tab = look.active_tab;
                }
            }
        }
    }
}

fn view_of(doc: &AutoCommit) -> Option<View> {
    let bytes = doc.bytes_at(&ROOT, VIEW_KEY)?;
    serde_json::from_slice(&bytes).ok()
}

/// One tab as a group entry holds it.
struct DocTab {
    id: u64,
    title: String,
    app_title: Option<String>,
    tile_json: Vec<u8>,
    view: String,
    pinned: bool,
}

/// The tabs under a group entry.
fn group_tabs(doc: &AutoCommit, group_entry: &ObjId) -> Vec<DocTab> {
    let Some(tabs) = obj(doc, group_entry, TABS_KEY) else {
        return Vec::new();
    };
    (0..doc.length(&tabs))
        .filter_map(|i| {
            let entry = obj(doc, &tabs, i)?;
            let id = doc.uint_at(&entry, "id")?;
            Some(DocTab {
                id,
                title: doc.str_at(&entry, "title").unwrap_or_default(),
                app_title: doc.str_at(&entry, "app_title"),
                tile_json: doc.bytes_at(&entry, "tile_json").unwrap_or_default(),
                view: doc.str_at(&entry, "view").unwrap_or_default(),
                pinned: doc.bool_at(&entry, "pinned").unwrap_or(false),
            })
        })
        .collect()
}

/// Fold a document group's tabs into `strip`'s group `group_id`, creating
/// it with local presentation defaults when the strip does not have it.
fn fold_group(strip: &mut Strip, group_id: GroupId, doc_tabs: &[DocTab]) {
    // The view a window shows and whether it is pinned are the record's: they
    // are the same on every device that shows the window, so the document's
    // answer is taken over whatever this device had.
    let marks = |mut tab: Tab, entry: &DocTab| {
        tab.view.clone_from(&entry.view);
        tab.pinned = entry.pinned;
        tab
    };
    let hydrate = |entry: &DocTab| {
        marks(
            Tab {
                id: entry.id,
                title: entry.title.clone(),
                tile: tile_from_blob(&entry.tile_json, &entry.title),
                app_title: entry.app_title.clone(),
                view: String::new(),
                pinned: false,
            },
            entry,
        )
    };
    let Some(group) = strip.window_groups.iter_mut().find(|g| g.id == group_id) else {
        let tabs: Vec<Tab> = doc_tabs.iter().map(hydrate).collect();
        let active_tab = tabs.first().map_or(0, |t| t.id);
        strip.window_groups.push(WindowGroup {
            id: group_id,
            tabs,
            active_tab,
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        });
        return;
    };
    if doc_tabs.is_empty() {
        return;
    }
    let tabs: Vec<Tab> = doc_tabs
        .iter()
        .map(
            |entry| match group.tabs.iter().find(|t| t.id == entry.id).cloned() {
                Some(tab) => marks(tab, entry),
                None => hydrate(entry),
            },
        )
        .collect();
    if group.tabs.is_empty()
        || group
            .tabs
            .iter()
            .all(|t| !doc_tabs.iter().any(|entry| entry.id == t.id))
    {
        group.active_tab = tabs.first().map_or(0, |t| t.id);
    }
    group.tabs = tabs;
}

/// Whether `doc` holds the layout this module writes: a root holding the
/// workspace list. A document of another shape — a workspace document, or a
/// shared desktop record written entry by entry before the layout was one
/// document — is not one.
#[must_use]
pub fn holds(doc: &impl ReadDoc) -> bool {
    matches!(
        doc.get(&ROOT, WORKSPACES_KEY),
        Ok(Some((Value::Object(ObjType::List), _)))
    )
}

/// [`holds`] of `doc` as it stood at `heads`: a record written entry by entry that a later
/// change made the layout's document was not one at the heads before that change.
#[must_use]
pub fn held_at(doc: &impl ReadDoc, heads: &[automerge::ChangeHash]) -> bool {
    matches!(
        doc.get_at(&ROOT, WORKSPACES_KEY, heads),
        Ok(Some((Value::Object(ObjType::List), _)))
    )
}

/// The record each window shows, by tab, for the windows bound to one, so the same
/// windows come back on the records they showed and a peer's window opens the record
/// it shows there. Each entry is its own.
#[must_use]
pub fn records(doc: &AutoCommit) -> Vec<(TabId, String)> {
    let Some(map) = obj(doc, &ROOT, RECORDS_KEY) else {
        return Vec::new();
    };
    let mut held: Vec<(TabId, String)> = doc
        .keys(&map)
        .filter_map(|key| Some((key.parse().ok()?, doc.str_at(&map, &key)?)))
        .collect();
    held.sort_by_key(|(tab, _)| *tab);
    held
}

/// Note that the window `tab` shows `record`. Whether the document changed. It adds
/// one entry and removes none: a window's record arrives with the window, so a write
/// that knows one binding is no authority over the others.
#[must_use]
pub fn note_record(doc: &mut AutoCommit, tab: TabId, record: &str) -> bool {
    let before = doc.pending_ops();
    let Some(map) = child_object(doc, &ROOT, RECORDS_KEY, ObjType::Map) else {
        return false;
    };
    if let Err(error) = doc.put_str_if_changed(&map, tab.to_string(), record) {
        warn_doc_error("put", tab, &error);
    }
    doc.pending_ops() > before
}

/// Make [`records`] hold exactly `records`.
pub fn set_records(doc: &mut AutoCommit, records: &[(TabId, String)]) {
    let Some(map) = child_object(doc, &ROOT, RECORDS_KEY, ObjType::Map) else {
        return;
    };
    let mut wanted = HashSet::new();
    for (tab, record) in records {
        let key = tab.to_string();
        if let Err(error) = doc.put_str_if_changed(&map, &key, record) {
            warn_doc_error("put", &key, &error);
        }
        wanted.insert(key);
    }
    let stale: Vec<String> = doc.keys(&map).filter(|key| !wanted.contains(key)).collect();
    for key in stale {
        if let Err(error) = doc.delete(&map, key.as_str()) {
            warn_doc_error("delete", &key, &error);
        }
    }
}

/// The item each window was opened on, by tab, for the windows a launch named one:
/// the conversation a send landed in, the record a search hit opened. It is not the
/// view the tab shows: a window's item is what its window opens on, where a place's
/// view is what the canvas draws. Each entry is its own.
#[must_use]
pub fn items(doc: &AutoCommit) -> Vec<(TabId, String)> {
    let Some(map) = obj(doc, &ROOT, ITEMS_KEY) else {
        return Vec::new();
    };
    let mut held: Vec<(TabId, String)> = doc
        .keys(&map)
        .filter_map(|key| Some((key.parse().ok()?, doc.str_at(&map, &key)?)))
        .collect();
    held.sort_by_key(|(tab, _)| *tab);
    held
}

/// Make [`items`] hold exactly `items`.
pub fn set_items(doc: &mut AutoCommit, items: &[(TabId, String)]) {
    let Some(map) = child_object(doc, &ROOT, ITEMS_KEY, ObjType::Map) else {
        return;
    };
    let mut wanted = HashSet::new();
    for (tab, item) in items {
        let key = tab.to_string();
        if let Err(error) = doc.put_str_if_changed(&map, &key, item) {
            warn_doc_error("put", &key, &error);
        }
        wanted.insert(key);
    }
    let stale: Vec<String> = doc.keys(&map).filter(|key| !wanted.contains(key)).collect();
    for key in stale {
        if let Err(error) = doc.delete(&map, key.as_str()) {
            warn_doc_error("delete", &key, &error);
        }
    }
}

/// Who made each strip and opened each window, by strip or tab id, as person
/// ids: who may close, move or rename what is on a layout a workspace shares
/// ([`crate::ownership`]). Each entry is its own, so the people writing
/// their own windows at once keep what each of them said.
#[must_use]
pub fn window_authors(doc: &AutoCommit) -> crate::ownership::Authors {
    let Some(map) = obj(doc, &ROOT, WINDOW_AUTHORS_KEY) else {
        return crate::ownership::Authors::new();
    };
    doc.keys(&map)
        .filter_map(|key| Some((key.parse().ok()?, doc.str_at(&map, &key)?)))
        .collect()
}

/// Make [`window_authors`] hold exactly `authors`.
pub fn set_window_authors(doc: &mut AutoCommit, authors: &crate::ownership::Authors) {
    let Some(map) = child_object(doc, &ROOT, WINDOW_AUTHORS_KEY, ObjType::Map) else {
        return;
    };
    let mut wanted = HashSet::new();
    for (id, author) in authors {
        let key = id.to_string();
        if let Err(error) = doc.put_str_if_changed(&map, &key, author) {
            warn_doc_error("put", &key, &error);
        }
        wanted.insert(key);
    }
    let stale: Vec<String> = doc.keys(&map).filter(|key| !wanted.contains(key)).collect();
    for key in stale {
        if let Err(error) = doc.delete(&map, key.as_str()) {
            warn_doc_error("delete", &key, &error);
        }
    }
}

/// The agent run that opened each window an agent opened, by tab
/// ([`crate::ownership::OpenedBy`]), for the windows still on the layout.
#[must_use]
pub fn opened_by(
    doc: &AutoCommit,
) -> std::collections::BTreeMap<TabId, crate::ownership::OpenedBy> {
    let Some(map) = obj(doc, &ROOT, OPENED_BY_KEY) else {
        return std::collections::BTreeMap::new();
    };
    let mut tree = Layout::default();
    rebuild(doc, &mut tree);
    doc.keys(&map)
        .filter_map(|key| {
            let tab: TabId = key.parse().ok()?;
            tree.tab(tab)?;
            Some((tab, serde_json::from_str(&doc.str_at(&map, &key)?).ok()?))
        })
        .collect()
}

/// Note who opened the windows `opened` names, and forget it for windows
/// the layout no longer holds. A window's run is never cleared while the
/// window stays, so a writer that knows nothing of it keeps it. Whether the
/// document changed.
pub fn note_opened_by(
    doc: &mut AutoCommit,
    opened: &std::collections::BTreeMap<TabId, crate::ownership::OpenedBy>,
) -> bool {
    let before = doc.pending_ops();
    let held = obj(doc, &ROOT, OPENED_BY_KEY);
    if opened.is_empty() && held.is_none() {
        return false;
    }
    let Some(map) = child_object(doc, &ROOT, OPENED_BY_KEY, ObjType::Map) else {
        return false;
    };
    for (tab, run) in opened {
        if let Ok(text) = serde_json::to_string(run)
            && let Err(error) = doc.put_str_if_changed(&map, tab.to_string(), &text)
        {
            warn_doc_error("put", tab, &error);
        }
    }
    let mut tree = Layout::default();
    rebuild(doc, &mut tree);
    let gone: Vec<String> = doc
        .keys(&map)
        .filter(|key| {
            key.parse()
                .ok()
                .is_none_or(|tab: TabId| tree.tab(tab).is_none())
        })
        .collect();
    for key in gone {
        if let Err(error) = doc.delete(&map, key.as_str()) {
            warn_doc_error("delete", &key, &error);
        }
    }
    doc.pending_ops() > before
}

/// The sealed state ([`crate::window_state`]) of each window, by tab, as its text, now (`None`)
/// or as of `heads`. Each entry is its own, so a window's state changes only its own.
pub(crate) fn window_states_at(
    doc: &AutoCommit,
    heads: Option<&[automerge::ChangeHash]>,
) -> std::collections::BTreeMap<TabId, String> {
    let get = |obj: &ObjId, key: &str| match heads {
        Some(heads) => doc.get_at(obj, key, heads),
        None => doc.get(obj, key),
    };
    let Ok(Some((Value::Object(ObjType::Map), map))) = get(&ROOT, WINDOW_STATES_KEY) else {
        return std::collections::BTreeMap::new();
    };
    let keys: Vec<String> = match heads {
        Some(heads) => doc.keys_at(&map, heads).collect(),
        None => doc.keys(&map).collect(),
    };
    keys.into_iter()
        .filter_map(|key| {
            let Ok(Some((Value::Scalar(scalar), _))) = get(&map, &key) else {
                return None;
            };
            let ScalarValue::Str(text) = scalar.as_ref() else {
                return None;
            };
            Some((key.parse().ok()?, text.to_string()))
        })
        .collect()
}

/// Write `state` as window `tab`'s sealed state, or take it out (`None`). Whether the document
/// changed; `None` when the layout holds no such window.
pub(crate) fn put_window_state(
    doc: &mut AutoCommit,
    tab: TabId,
    state: Option<&str>,
) -> Option<bool> {
    let mut tree = Layout::default();
    rebuild(doc, &mut tree);
    tree.tab(tab)?;
    let before = doc.pending_ops();
    match state {
        Some(state) => {
            let map = child_object(doc, &ROOT, WINDOW_STATES_KEY, ObjType::Map)?;
            if let Err(error) = doc.put_str_if_changed(&map, tab.to_string(), state) {
                warn_doc_error("put", tab, &error);
            }
        }
        None => {
            if let Some(map) = obj(doc, &ROOT, WINDOW_STATES_KEY) {
                delete_if_present(doc, &map, &tab.to_string());
            }
        }
    }
    Some(doc.pending_ops() > before)
}

/// Keep the sealed states of the windows `tree` holds: `carried` (what a record written entry by
/// entry held, as it becomes the layout's document) written in, and a closed window's taken out.
fn keep_window_states(
    doc: &mut AutoCommit,
    tree: &Layout,
    carried: std::collections::BTreeMap<TabId, String>,
) {
    let held = obj(doc, &ROOT, WINDOW_STATES_KEY);
    if carried.is_empty() && held.is_none() {
        return;
    }
    let Some(map) = child_object(doc, &ROOT, WINDOW_STATES_KEY, ObjType::Map) else {
        return;
    };
    for (tab, state) in carried {
        if tree.tab(tab).is_some()
            && let Err(error) = doc.put_str_if_changed(&map, tab.to_string(), &state)
        {
            warn_doc_error("put", tab, &error);
        }
    }
    let gone: Vec<String> = doc
        .keys(&map)
        .filter(|key| {
            key.parse()
                .ok()
                .is_none_or(|tab: TabId| tree.tab(tab).is_none())
        })
        .collect();
    for key in gone {
        if let Err(error) = doc.delete(&map, key.as_str()) {
            warn_doc_error("delete", &key, &error);
        }
    }
}

/// The root keys a workspace's desktop kept when every window was its own entry
/// there, before the layout was one document.
const ENTRY_KEYS: [&str; 3] = ["strips", "groups", "windows"];

/// Write what a workspace shares of a layout — its workspaces, the resource each window
/// shows and who made each strip and opened each window — into `doc`. How this device
/// shows it is the person's own ([`crate::person_view`]) and is never written here. A
/// document that kept the layout the old way becomes the layout document here. Returns
/// whether it wrote anything.
pub fn write_shared(
    doc: &mut AutoCommit,
    tree: &Layout,
    records: &[(TabId, String)],
    items: &[(TabId, String)],
    authors: &crate::ownership::Authors,
) -> bool {
    let before = doc.pending_ops();
    let carried = if holds(doc) {
        std::collections::BTreeMap::new()
    } else {
        crate::shared_resource::window_states(doc, None)
    };
    write_workspaces(doc, tree);
    set_records(doc, records);
    set_items(doc, items);
    set_window_authors(doc, authors);
    keep_window_states(doc, tree, carried);
    for key in ENTRY_KEYS.into_iter().chain([ACTIVE_KEY, VIEW_KEY]) {
        delete_if_present(doc, &ROOT, key);
    }
    doc.pending_ops() > before
}
