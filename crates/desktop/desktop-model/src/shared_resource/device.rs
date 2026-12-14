//! One device's copy of a workspace's layout record.
//! The record ([`super`]) is shared by every device that shows the workspace. Each
//! device applies its own changes when they happen, online or offline, and folds in
//! what the others did once their changes arrive: nothing waits for another device,
//! and nothing is sent to the device a window runs on to be applied there.
//! The merge rules are automerge's per field of an entry: where an entry is is one
//! last-writer-wins value per field, a close deletes the entry so a concurrent move
//! does not bring it back, and a window moved into a group closed meanwhile keeps a
//! group of its own.
//! What the record never holds is decided by each device alone and kept by id:
//! widths, maximization, the active tab, focus history, which display shows a
//! group, and how this device shows a window. That is never written back.

use std::collections::{BTreeMap, HashMap, HashSet};

use automerge::AutoCommit;

use crate::ids::{GroupId, StripId, TabId, WorkspaceId};
use crate::layout::{Strip, Tab, TileContent, WindowGroup};
use crate::ownership::SharedDesktop;
use crate::projection::localise_tile;
use crate::tree::Layout;
use crate::tree::Workspace;
use crate::window_share::{active_page, page_app};

/// What every device sees of a tile: device-local handles and labels left
/// out, and the windows that open as an app on each device alike.
#[derive(PartialEq, Eq)]
enum Seen<'a> {
    /// A window every device opens its own instance of.
    App(String),
    /// A window that runs only on `host`.
    Hosted { app: &'a str, host: &'a str },
    /// A placeholder or stub, as written.
    Other(&'a TileContent),
}

fn seen(tile: &TileContent) -> Seen<'_> {
    match tile {
        TileContent::Foreign { app_id, .. } | TileContent::LocalApp { app_id, .. } => {
            Seen::App(app_id.to_lowercase())
        }
        TileContent::HostedWindow { app_id, host, .. } => Seen::Hosted { app: app_id, host },
        other => Seen::Other(other),
    }
}

/// Whether `a` and `b` are the same window to every device.
fn same_content(a: &Tab, b: &Tab) -> bool {
    a.title == b.title
        && a.app_title == b.app_title
        && a.view == b.view
        && a.pinned == b.pinned
        && seen(&a.tile) == seen(&b.tile)
}

/// `tile` as the record holds it: no surface handle, which means nothing on
/// another device, and no note of what this device made of it.
fn written(tile: &TileContent) -> TileContent {
    match tile {
        TileContent::Foreign { app_id, .. } => TileContent::Foreign {
            app_id: app_id.clone(),
            surface_id: 0,
        },
        TileContent::LocalApp { app_id, label, .. } => TileContent::LocalApp {
            app_id: app_id.clone(),
            label: label.clone(),
            note: String::new(),
        },
        other => other.clone(),
    }
}

/// This device as the host of the windows that run only on it.
pub struct Host<'a> {
    /// This device's key, in hex.
    pub device: &'a str,
    /// What its certificate calls it.
    pub name: &'a str,
    /// Whether a window of the app `app` runs only on the device that opened
    /// it, as the app says of its windows: what it shows lives in its process
    /// there, not in a record another device opens.
    pub runs_here: &'a dyn Fn(&str) -> bool,
}

/// `workspace`, this device's shell, as it publishes it to the others: a window
/// of its own whose app says its windows run only on the device that opened
/// them is that window hosted on this device ([`TileContent::HostedWindow`]),
/// which every other device leaves as published and opens no instance for.
/// `mine` says which windows this device minted: only those are its own to
/// publish so, and a window an app shows here under another device's id is
/// that device's.
#[must_use]
pub fn published(workspace: Workspace, host: &Host<'_>, mine: &dyn Fn(u64) -> bool) -> Workspace {
    let mut published = workspace;
    for tab in published
        .strips
        .iter_mut()
        .flat_map(|strip| &mut strip.window_groups)
        .flat_map(|group| &mut group.tabs)
    {
        // A page remains a device window while its package is unavailable locally.
        if !host.device.is_empty()
            && let TileContent::Foreign { app_id, .. } | TileContent::LocalApp { app_id, .. } =
                &tab.tile
            && mine(tab.id)
            && ((host.runs_here)(app_id) || app_fleet::page_window(app_id))
        {
            tab.tile = TileContent::HostedWindow {
                app_id: app_id.clone(),
                label: tab.title.clone(),
                host: host.device.to_owned(),
                host_label: host.name.to_owned(),
            };
        }
        as_page_placeholder(tab);
    }
    published
}

/// Hide the details of all page windows in a copy of this workspace. The ids
/// returned also identify bindings to omit from the layout and recovery records.
pub fn page_placeholders(workspace: &mut Workspace) -> HashSet<TabId> {
    workspace
        .strips
        .iter_mut()
        .flat_map(|strip| &mut strip.window_groups)
        .flat_map(|group| &mut group.tabs)
        .filter_map(|tab| as_page_placeholder(tab).then_some(tab.id))
        .collect()
}

/// Page windows participate in the layout, but their titles can be addresses, form
/// contents or names supplied by the site. Sharing a page offers a separate, masked
/// stream. It never makes the workspace's durable layout a browsing log. Returns
/// whether the tab shows a page.
fn as_page_placeholder(tab: &mut Tab) -> bool {
    let Some(app_id) = page_app(&tab.tile) else {
        return false;
    };
    let app = tilo_app_id::fleet_id(tilo_app_id::build_of(app_id));
    tab.title =
        tilo_app_id::apps::builtin_label_for_app_id(&app).unwrap_or_else(|| app.into_owned());
    if let TileContent::HostedWindow { label, .. }
    | TileContent::LocalApp { label, .. }
    | TileContent::AppPlaceholder { label, .. }
    | TileContent::Stub { label, .. } = &mut tab.tile
    {
        label.clone_from(&tab.title);
    }
    if let TileContent::LocalApp { note, .. } = &mut tab.tile {
        note.clear();
    }
    tab.app_title = None;
    tab.view.clear();
    true
}

/// The record's workspace `identity`, else its first.
fn record_workspace(
    desktop: SharedDesktop,
    identity: WorkspaceId,
) -> Option<(Workspace, SharedDesktop)> {
    let mut desktop = desktop;
    let index = desktop
        .tree
        .workspaces
        .iter()
        .position(|w| w.id() == identity)
        .unwrap_or(0);
    if index >= desktop.tree.workspaces.len() {
        return None;
    }
    let workspace = desktop.tree.workspaces.remove(index);
    Some((workspace, desktop))
}

/// The layout `doc` holds of the workspace `identity`.
pub fn layout_of(doc: &AutoCommit, identity: WorkspaceId) -> Option<Workspace> {
    super::read(doc, None)
        .and_then(|desktop| record_workspace(desktop, identity))
        .map(|(record, _)| record)
}

/// Who writes a device's layout: the person at it, and which ids it mints.
pub struct Writer<'a> {
    /// The person id of whoever sits at this device; what it makes is
    /// theirs.
    pub person: Option<&'a str>,
    /// Whether this device minted `id`: only a strip, group or window it
    /// minted is new to the record when it writes it. Anything else the
    /// record lacks is not this device's to add: its maker adds it, or
    /// someone closed it.
    pub mine: &'a dyn Fn(u64) -> bool,
    /// The record the window `id` running here shows: what this device notes
    /// of its own windows, so the person's other devices hold which record
    /// each window is on and can continue it there.
    pub records: &'a dyn Fn(u64) -> Option<String>,
    /// The item the window `id` was opened on: what this device's launch named,
    /// so every device reopens that window on the same item.
    pub items: &'a dyn Fn(u64) -> Option<String>,
}

impl Writer<'_> {
    /// No window noted as showing a record.
    pub const NOTHING_NOTED: &'static dyn Fn(u64) -> Option<String> = &|_| None;

    /// No window noted as opened on an item.
    pub const NOTHING_ITEMED: &'static dyn Fn(u64) -> Option<String> = &|_| None;
}

/// Write `workspace`, the layout of `workspace` as other devices are to see it,
/// into the record `doc`, changing only what differs from what it holds.
///
/// `workspace` is this device's as it publishes it ([`published`]): the
/// windows that run only on it are [`TileContent::HostedWindow`]s naming it. A
/// window whose content is
/// what the record holds to every device keeps the record's value; what this
/// device made is written as made by `writer.person`. Returns whether it
/// changed the record.
///
/// # Errors
/// The document refused a write.
pub fn write(
    doc: &mut AutoCommit,
    identity: WorkspaceId,
    workspace: &Workspace,
    writer: &Writer<'_>,
) -> Result<bool, automerge::AutomergeError> {
    let held = super::read(&*doc, None).and_then(|desktop| record_workspace(desktop, identity));
    let (held_tabs, mut authors, held_documents, held_items) = match &held {
        Some((record, desktop)) => (
            tabs_of(record),
            desktop.authors.clone(),
            desktop.records.clone(),
            desktop.items.clone(),
        ),
        None => (HashMap::new(), BTreeMap::new(), Vec::new(), Vec::new()),
    };
    let held_ids: HashSet<u64> = held
        .as_ref()
        .map(|(record, _)| ids_of(record))
        .unwrap_or_default();
    let known = |id: u64| held_ids.contains(&id) || (writer.mine)(id);
    // The workspace's own entry is the record's as it stands: written once,
    // by whichever device writes first, and never again from a device's
    // copy, so devices do not take turns rewriting it.
    let mut shared = held.as_ref().map_or_else(
        || Workspace::new(identity, workspace.name.clone()),
        |(record, _)| record.clone(),
    );
    shared.strips = workspace
        .strips
        .iter()
        .filter_map(|strip| {
            let window_groups: Vec<WindowGroup> = strip
                .window_groups
                .iter()
                .filter_map(|group| {
                    let tabs: Vec<Tab> = group
                        .tabs
                        .iter()
                        .filter(|tab| known(tab.id))
                        .map(|tab| match held_tabs.get(&tab.id) {
                            Some(held) if same_content(held, tab) => (*held).clone(),
                            _ => Tab {
                                tile: written(&tab.tile),
                                ..tab.clone()
                            },
                        })
                        .collect();
                    (!tabs.is_empty()).then(|| WindowGroup {
                        tabs,
                        ..group.clone()
                    })
                })
                .collect();
            let id = strip.id.0;
            let kept = held_ids.contains(&id) || (writer.mine)(id);
            (kept || !window_groups.is_empty()).then(|| Strip {
                id: strip.id,
                name: strip.name.clone(),
                window_groups,
            })
        })
        .collect();
    // How the workspace is arranged is this device's to say like its
    // strips: the kind, and the places and floats of the groups it writes.
    shared.layout.kind = workspace.layout.kind;
    let written: HashSet<u64> = shared
        .strips
        .iter()
        .flat_map(|strip| &strip.window_groups)
        .map(|group| group.id)
        .collect();
    // A group this layout has no place for keeps the one the record gives it: the layout may not
    // have laid it out yet.
    let mut places = of_written(&shared.layout.places, &written);
    places.extend(of_written(&workspace.layout.places, &written));
    shared.layout.places = places;
    shared.layout.floats = of_written(&workspace.layout.floats, &written);
    let live = ids_of(&shared);
    if let Some(person) = writer.person {
        for id in live.iter().filter(|id| (writer.mine)(**id)) {
            authors.entry(*id).or_insert_with(|| person.to_owned());
        }
    }
    authors.retain(|id, _| live.contains(id));
    let records = noted_records(held_documents, &live, writer.records);
    let items = noted_records(held_items, &live, writer.items);
    let desktop = SharedDesktop {
        tree: Layout {
            active: shared.id(),
            workspaces: vec![shared],
            ..Layout::default()
        },
        records,
        items,
        authors,
        opened_by: std::collections::BTreeMap::new(),
    };
    super::write(doc, &desktop)
}

/// What the record `live` holds for each window — the record it shows, or the item it was
/// opened on — kept, and what this device notes of its own windows now (`notes`). A window whose
/// app reports what it shows is written as it says; one that reports nothing keeps what the record
/// held.
fn noted_records(
    held: Vec<(u64, String)>,
    live: &HashSet<u64>,
    notes: &dyn Fn(u64) -> Option<String>,
) -> Vec<(u64, String)> {
    let mut records: BTreeMap<u64, String> = held
        .into_iter()
        .filter(|(tab, _)| live.contains(tab))
        .collect();
    for id in live {
        if let Some(record) = notes(*id) {
            records.insert(*id, record);
        }
    }
    records.into_iter().collect()
}

/// Take the windows `take` names out of the record `doc`, and the groups and
/// strips `take` names once no window is left in them: what a device made,
/// out of a workspace that keeps each member's layout on their device. Returns
/// whether it changed the record.
///
/// # Errors
/// The document refused a write.
pub fn withdraw(
    doc: &mut AutoCommit,
    take: &dyn Fn(u64) -> bool,
) -> Result<bool, automerge::AutomergeError> {
    let Some(mut desktop) = super::read(&*doc, None) else {
        return Ok(false);
    };
    for workspace in &mut desktop.tree.workspaces {
        for strip in &mut workspace.strips {
            for group in &mut strip.window_groups {
                group.tabs.retain(|tab| !take(tab.id));
            }
            strip.window_groups.retain(|group| !group.tabs.is_empty());
        }
        workspace
            .strips
            .retain(|strip| !strip.window_groups.is_empty() || !take(strip.id.0));
    }
    let live: HashSet<u64> = desktop.tree.workspaces.iter().flat_map(ids_of).collect();
    desktop.authors.retain(|id, _| live.contains(id));
    desktop.records.retain(|(tab, _)| live.contains(tab));
    desktop.items.retain(|(tab, _)| live.contains(tab));
    super::write(doc, &desktop)
}

/// What this device writes of the layout's `places` or `floats`: the
/// entries of the groups whose strip it writes.
fn of_written<T: Copy>(map: &BTreeMap<u64, T>, written: &HashSet<u64>) -> BTreeMap<u64, T> {
    map.iter()
        .filter(|(group, _)| written.contains(group))
        .map(|(group, value)| (*group, *value))
        .collect()
}

/// Every strip and window id `workspace` holds.
fn ids_of(workspace: &Workspace) -> HashSet<u64> {
    workspace
        .strips
        .iter()
        .flat_map(|strip| {
            std::iter::once(strip.id.0).chain(strip.window_groups.iter().flat_map(|group| {
                std::iter::once(group.id).chain(group.tabs.iter().map(|tab| tab.id))
            }))
        })
        .collect()
}

fn tabs_of(workspace: &Workspace) -> HashMap<TabId, &Tab> {
    workspace
        .strips
        .iter()
        .flat_map(|strip| &strip.window_groups)
        .flat_map(|group| &group.tabs)
        .map(|tab| (tab.id, tab))
        .collect()
}

/// How this device shows `record`, a window as the record holds it, given
/// how it showed it before (`local`). `device` is this device's key.
fn shown(record: &Tab, local: Option<&Tab>, device: &str) -> Tab {
    // A remote placement, resize or pin should not rename the owner's page or
    // replace its device-local view with the placeholder other devices see.
    if let TileContent::HostedWindow { app_id, host, .. } = &record.tile
        && host == device
        && app_fleet::page_window(app_id)
        && let Some(local) = local
        && matches!(&local.tile, TileContent::Foreign { app_id: held, .. }
            | TileContent::LocalApp { app_id: held, .. } if held == app_id)
    {
        return Tab {
            pinned: record.pinned,
            ..local.clone()
        };
    }
    let tile = match local {
        // The same window to every device: this device keeps its own way of
        // showing it (a live surface, a bound local instance).
        Some(local) if seen(&local.tile) == seen(&record.tile) => local.tile.clone(),
        _ => match &record.tile {
            // A window that runs here, shown here by its live surface.
            TileContent::HostedWindow { host, .. } if host == device => match local {
                Some(Tab {
                    tile: tile @ (TileContent::Foreign { .. } | TileContent::LocalApp { .. }),
                    ..
                }) => tile.clone(),
                _ => record.tile.clone(),
            },
            tile => localise_tile(tile.clone(), local.map(|tab| &tab.tile), &record.title),
        },
    };
    Tab {
        id: record.id,
        title: record.title.clone(),
        tile,
        app_title: record.app_title.clone(),
        view: record.view.clone(),
        pinned: record.pinned,
    }
}

/// What of a device's own layout the record never holds, so folding the
/// record keeps it.
pub struct Kept<'a> {
    /// Whether this device minted `id`: a strip it made that the record does
    /// not hold yet stays on its shell until the write of it reaches the
    /// workspace.
    pub mine: &'a dyn Fn(u64) -> bool,
    /// Whether `id` is this device's to keep to itself: a window it had
    /// open before it joined the workspace is not the workspace's.
    pub private: &'a dyn Fn(u64) -> bool,
    /// Whether this device closed `id` since it last wrote the record: the
    /// window's entry there goes when it writes again, and until then the
    /// record's copy is not laid back into this layout, where no window fills
    /// it.
    pub closed: &'a dyn Fn(u64) -> bool,
    /// Whether the fold lays down the layout of the device that writes it:
    /// which of its windows float is then what the write records, so its
    /// floats stay as this device has them.
    pub writing: bool,
}

impl Kept<'_> {
    /// Nothing of this device's is kept apart: a viewer's.
    pub const NOTHING: Kept<'static> = Kept {
        mine: &|_| false,
        private: &|_| false,
        closed: &|_| false,
        writing: false,
    };
}

/// When a group first arrives, or its selected tab has closed, prefer the page
/// this device runs over another device's placeholder. A surviving selection,
/// including one the person made to watch another page, always wins.
fn initial_tab(tabs: &[Tab], first: TabId, device: &str) -> TabId {
    if device.is_empty()
        || !crate::window_share::pages_on_distinct_devices(tabs)
        || tabs
            .iter()
            .find(|tab| tab.id == first)
            .is_some_and(|tab| page_app(&tab.tile).is_none())
    {
        return first;
    }
    tabs.iter()
        .find(|tab| page_here(tab, device))
        .map_or(first, |tab| tab.id)
}

fn page_here(tab: &Tab, device: &str) -> bool {
    page_app(&tab.tile).is_some()
        && match &tab.tile {
            TileContent::HostedWindow { host, .. } => host.eq_ignore_ascii_case(device),
            TileContent::LocalApp { .. } | TileContent::Foreign { .. } => true,
            TileContent::AppPlaceholder { .. } | TileContent::Stub { .. } => false,
        }
}

/// On the first fold the shell can have no group selected yet. If that would
/// start it on a remote page, show the group of its own page in the row instead.
/// A previous selection or any other kind of window keeps its place.
pub fn initial_page_groups(
    workspace: &Workspace,
    device: &str,
    selected: &mut HashMap<StripId, GroupId, impl std::hash::BuildHasher>,
) -> bool {
    if device.is_empty() {
        return false;
    }
    let mut changed = false;
    for strip in &workspace.strips {
        if selected
            .get(&strip.id)
            .is_some_and(|id| strip.window_groups.iter().any(|group| group.id == *id))
        {
            continue;
        }
        if let Some((first, rest)) = strip.window_groups.split_first()
            && let Some(tab) = active_page(first)
            && matches!(&tab.tile, TileContent::HostedWindow { host, .. } if !host.eq_ignore_ascii_case(device))
            && let Some(here) = rest
                .iter()
                .find(|group| active_page(group).is_some_and(|tab| page_here(tab, device)))
        {
            selected.insert(strip.id, here.id);
            changed = true;
        }
    }
    changed
}

/// Fold the record `doc`'s layout of `workspace`'s workspace into `workspace`:
/// strips, groups and windows are where the record says, and what this
/// device decides alone is kept by id. `device` is this device's key; what
/// `kept` names that the record does not hold stays where it is. Returns
/// whether anything changed; `false` with nothing done while the record
/// holds no layout yet.
pub fn fold(doc: &AutoCommit, workspace: &mut Workspace, device: &str, kept: &Kept<'_>) -> bool {
    let Some(record) = recorded(doc, workspace) else {
        return false;
    };
    let local_groups: HashMap<u64, &WindowGroup> = workspace
        .strips
        .iter()
        .flat_map(|strip| &strip.window_groups)
        .map(|group| (group.id, group))
        .collect();
    let local_tabs = tabs_of(workspace);
    let mut strips: Vec<Strip> = record
        .strips
        .iter()
        .map(|strip| Strip {
            id: strip.id,
            name: strip.name.clone(),
            window_groups: strip
                .window_groups
                .iter()
                .filter_map(|group| {
                    let tabs: Vec<Tab> = group
                        .tabs
                        .iter()
                        .filter(|tab| !(kept.closed)(tab.id))
                        .map(|tab| shown(tab, local_tabs.get(&tab.id).copied(), device))
                        .collect();
                    if tabs.is_empty() {
                        return None;
                    }
                    Some(match local_groups.get(&group.id) {
                        Some(local) => {
                            let active_tab = if tabs.iter().any(|tab| tab.id == local.active_tab) {
                                local.active_tab
                            } else {
                                initial_tab(&tabs, group.active_tab, device)
                            };
                            let focus_history = local
                                .focus_history
                                .iter()
                                .copied()
                                .filter(|id| tabs.iter().any(|tab| tab.id == *id))
                                .collect();
                            WindowGroup {
                                id: group.id,
                                tabs,
                                active_tab,
                                width: local.width,
                                maximized: local.maximized,
                                focus_history,
                            }
                        }
                        None => WindowGroup {
                            active_tab: initial_tab(&tabs, group.active_tab, device),
                            tabs,
                            ..group.clone()
                        },
                    })
                })
                .collect(),
        })
        .collect();
    let recorded = ids_of(&record);
    keep_apart(&mut strips, &workspace.strips, &recorded, kept);
    // The record's layout, with the places and floats of what this
    // device keeps apart from it kept where this device has them.
    let mut layout = record.layout;
    let shown: HashSet<u64> = strips
        .iter()
        .flat_map(|strip| &strip.window_groups)
        .map(|group| group.id)
        .collect();
    for (group, place) in &workspace.layout.places {
        if shown.contains(group) {
            // How tall the place is drawn is the person's own canvas saying what it sees, never
            // the document's: the document holds the place's size, and the drawing on this device
            // stands over it (`CanvasPlace::drawn_height`).
            layout
                .places
                .entry(*group)
                .and_modify(|held| held.drawn_height = place.drawn_height)
                .or_insert(*place);
        }
    }
    if kept.writing {
        // A window this device's layout floats still floats in what its write
        // records, and one it put back in its strip no longer does: the
        // write carries this device's word either way.
        layout.floats.clone_from(&workspace.layout.floats);
    } else {
        for (group, float) in &workspace.layout.floats {
            // A window the record does not hold yet is this device's, as its
            // strip is (`keep_apart`), and so is the float that came with
            // it: a float the record says nothing about on a window it does
            // hold is the record's, which said it stands in its strip.
            if shown.contains(group) && !recorded.contains(group) {
                layout.floats.insert(*group, *float);
            }
        }
    }
    let mut changed =
        serde_json::to_value(&workspace.strips).ok() != serde_json::to_value(&strips).ok();
    if changed {
        workspace.strips = strips;
    }
    if workspace.layout != layout {
        workspace.layout = layout;
        changed = true;
    }
    changed
}

/// The layout `doc` holds of `workspace`: none for a record nobody wrote yet or one about another
/// workspace, and an empty one for a record whose layout was taken back whole.
fn recorded(doc: &AutoCommit, workspace: &Workspace) -> Option<Workspace> {
    match super::read(doc, None) {
        Some(desktop) => record_workspace(desktop, workspace.id()).map(|(record, _)| record),
        None if doc.committed_heads().is_empty() => None,
        None => {
            let mut empty = workspace.clone();
            empty.strips.clear();
            empty.layout = crate::layout::WorkspaceLayout {
                kind: workspace.layout.kind,
                ..crate::layout::WorkspaceLayout::default()
            };
            Some(empty)
        }
    }
}

/// Put back into `strips`, the record's layout as this device shows it, what
/// of `local` the record does not hold and `kept` keeps on this device.
fn keep_apart(strips: &mut Vec<Strip>, local: &[Strip], held: &HashSet<u64>, kept: &Kept<'_>) {
    // In ascending index order, so each lands where it stood (or at the end,
    // when fewer strips precede it now) without moving one before it.
    for (index, strip) in local.iter().enumerate() {
        let private: Vec<WindowGroup> = strip
            .window_groups
            .iter()
            .filter_map(|group| {
                let tabs: Vec<Tab> = group
                    .tabs
                    .iter()
                    .filter(|tab| (kept.private)(tab.id) && !held.contains(&tab.id))
                    .cloned()
                    .collect();
                (!tabs.is_empty()).then(|| WindowGroup {
                    tabs,
                    ..group.clone()
                })
            })
            .collect();
        if strips.iter().any(|shown| shown.id == strip.id) {
            for group in private {
                let shown = strips
                    .iter_mut()
                    .flat_map(|shown| &mut shown.window_groups)
                    .find(|shown| shown.id == group.id);
                match shown {
                    Some(shown) => shown.tabs.extend(group.tabs),
                    None => {
                        if let Some(target) = strips.iter_mut().find(|shown| shown.id == strip.id) {
                            target.window_groups.push(group);
                        }
                    }
                }
            }
        } else if !private.is_empty() || (strip.window_groups.is_empty() && (kept.mine)(strip.id.0))
        {
            strips.insert(
                index.min(strips.len()),
                Strip {
                    window_groups: private,
                    ..strip.clone()
                },
            );
        }
    }
}

#[cfg(test)]
mod tests;
