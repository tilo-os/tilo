//! A window one member shares with the workspace. A Tilo app's window is the
//! workspace's already: every device opens it on the record it shows. A window
//! whose state lives in its process on one device shows its contents to the
//! others only once its member shares it: everyone in the workspace holds a role over the
//! window's own node ([`WorkspacePolicy::everyone`]). The host takes such a share only from the
//! device that minted the tab's id, so nobody shares another device's window. A window that
//! closes ends its share as it goes: the share is in the same workspace the close already
//! changes.

use std::collections::BTreeMap;
use std::rc::Rc;

use tilo_action_policy::{Level, Segment, TreePath, WorkspacePolicy};

use crate::ids::{TabId, device_salt_of_key, peer_salt_of};
use crate::layout::{Strip, Tab, TileContent, WindowGroup};
use crate::tree::Workspace;

pub use app_fleet::page_window;

/// The app drawing the page in a window, including while it opens and when the
/// window stands for that page on another device.
#[must_use]
pub fn page_app(tile: &TileContent) -> Option<&str> {
    let app: &str = match tile {
        TileContent::Foreign { app_id, .. }
        | TileContent::LocalApp { app_id, .. }
        | TileContent::HostedWindow { app_id, .. } => app_id,
        TileContent::AppPlaceholder { kind, .. } | TileContent::Stub { kind, .. } => {
            tilo_app_id::apps::app_id_for_builtin_label(kind.as_str()).unwrap_or(kind.as_str())
        }
    };
    page_window(app).then_some(app)
}

/// The same group can contain independent pages running on different devices. The
/// person can select either tab here without changing what another device displays.
pub(crate) fn pages_on_distinct_devices(tabs: &[Tab]) -> bool {
    if tabs.len() < 2
        || !tabs
            .iter()
            .any(|tab| matches!(tab.tile, TileContent::HostedWindow { .. }))
    {
        return false;
    }
    tabs_run_on_different_devices(tabs.iter().filter(|tab| page_app(&tab.tile).is_some()))
}

/// The page visible in this group, if the selected tab is a page.
pub(crate) fn active_page(group: &WindowGroup) -> Option<&Tab> {
    group
        .tabs
        .iter()
        .find(|tab| tab.id == group.active_tab)
        .filter(|tab| page_app(&tab.tile).is_some())
}

/// An independent page can open beside another group rather than as another tab.
/// Bringing its group forward pans the row. Keep that choice local between pages
/// while other applications in the row still follow the person's view.
pub(crate) fn independent_page_group(strip: &Strip, group: crate::GroupId) -> bool {
    let groups = &strip.window_groups;
    groups.len() > 1
        && groups
            .iter()
            .find(|held| held.id == group)
            .and_then(active_page)
            .is_some()
        && tabs_run_on_different_devices(groups.iter().filter_map(active_page))
}

fn tabs_run_on_different_devices<'a>(tabs: impl Iterator<Item = &'a Tab>) -> bool {
    let mut hosts = tabs.map(|tab| match &tab.tile {
        TileContent::HostedWindow { host, .. } => Some(host),
        _ => None,
    });
    hosts
        .next()
        .is_some_and(|first| hosts.any(|host| host != first))
}

/// Key of the workspace's member device identities, by device key.
const PEER_IDENTITIES_KEY: &str = "peer_identities_v1";

/// A window id as it stands in a share id or a node: fixed-width hex, so it
/// parses back into the id it names and every device spells it the same.
fn tab_key(tab: TabId) -> String {
    format!("{tab:016x}")
}

/// The window id `key` spells, as [`tab_key`] writes it.
fn tab_of_key(key: &str) -> Option<TabId> {
    u64::from_str_radix(key, 16).ok()
}

/// The salts the devices `doc`, a workspace's document, admitted mint under, and
/// each one's device key (64 lowercase hex digits): what tells which device
/// a window of the workspace runs on. A salt two of its devices share is
/// nobody's, so neither can speak for the other's windows.
#[must_use]
pub fn device_salts(doc: &automerge::AutoCommit) -> BTreeMap<u16, String> {
    use automerge::{ROOT, ReadDoc as _};
    let Some((_, identities)) = doc.get(&ROOT, PEER_IDENTITIES_KEY).ok().flatten() else {
        return BTreeMap::new();
    };
    device_salts_of(doc.keys(&identities))
}

/// Index the device keys a desktop or web session knows in a workspace. The same device
/// can be known from both presence and membership. A collision between two distinct keys
/// leaves no owner for that salt.
#[must_use]
pub fn device_salts_of(keys: impl IntoIterator<Item = String>) -> BTreeMap<u16, String> {
    unambiguous(keys.into_iter().filter_map(|key| {
        let device = hex::decode(&key).ok().filter(|bytes| bytes.len() == 32)?;
        Some((device_salt_of_key(&device), key))
    }))
}

/// A second report of the same owner is harmless. Two different claims make the
/// identifier unusable, even if one claim is repeated later.
fn unambiguous<K: Ord, V: Eq>(claims: impl Iterator<Item = (K, V)>) -> BTreeMap<K, V> {
    let mut values: BTreeMap<K, Option<V>> = BTreeMap::new();
    for (id, value) in claims {
        values
            .entry(id)
            .and_modify(|held| {
                if held.as_ref() != Some(&value) {
                    *held = None;
                }
            })
            .or_insert(Some(value));
    }
    values
        .into_iter()
        .filter_map(|(id, value)| Some((id, value?)))
        .collect()
}

/// A window a device maps in a tab that stands in a workspace: what that device can share with
/// the workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappedWindow<'a> {
    /// The app the window belongs to.
    pub app_id: &'a str,
    /// The surface the device's compositor maps the window under.
    pub surface_id: u64,
    /// The workspace the tab stands in, by its id.
    pub workspace: &'a str,
}

/// The window the device holding `workspaces` maps in `tab`. `None` for a tab the shell does not
/// hold, one in no workspace, and one that shows no window this device maps: the picture of
/// another device's window, and an app whose window has yet to open. Only such a window is shared
/// from this device, so a shell offers the share and its session carries it out by this one rule.
#[must_use]
pub fn mapped_window(workspaces: &[Workspace], tab: TabId) -> Option<MappedWindow<'_>> {
    let (held, shown) = workspaces.iter().find_map(|held| {
        held.tabs()
            .find(|shown| shown.id == tab)
            .map(|shown| (held, shown))
    })?;
    let TileContent::Foreign { app_id, surface_id } = &shown.tile else {
        return None;
    };
    if held.policy.workspace.is_empty() {
        return None;
    }
    Some(MappedWindow {
        app_id,
        surface_id: *surface_id,
        workspace: &held.policy.workspace,
    })
}

/// What the host's session reads of one window's share with the workspace it stands in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceShare {
    /// The session shares the window, or is starting to.
    pub shared: bool,
    /// How many devices of the workspace asked to see it.
    pub viewers: usize,
    /// Whether anything of the window goes out to those devices now, as the share's reading says
    /// (`streaming`). While nothing does they wait for it, and the row says so: it counts nobody
    /// as watching who sees nothing.
    pub streaming: bool,
}

/// The host session's reading of its window shares: what it says now of the window this device
/// maps in the tab. `None` when the session shares nothing of it: it takes no part in the
/// window's workspace, or the window opens on every device of it anyway.
pub type WorkspaceShares = Rc<dyn Fn(TabId, MappedWindow<'_>) -> Option<WorkspaceShare>>;

/// The resource kind a window's node names under its app.
pub const WINDOW_KIND: &str = "window";

/// The node of the window `tab` of `app_id` in `workspace`: what a share of it
/// grants on.
#[must_use]
pub fn window_node(workspace: &str, app_id: &str, tab: TabId) -> TreePath {
    TreePath::workspace(workspace)
        .app(app_id)
        .kind(WINDOW_KIND)
        .resource(tab_key(tab))
}

/// The window `node` names, with its app: `None` for any other node.
#[must_use]
pub fn window_of_node(node: &TreePath) -> Option<(String, TabId)> {
    window_parts(node).map(|(app, tab)| (app.to_owned(), tab))
}

fn window_parts(node: &TreePath) -> Option<(&str, TabId)> {
    fn named(segment: Option<&Segment>, level: Level) -> Option<&str> {
        match segment {
            Some(Segment::Name(at, id)) if *at == level && !id.is_empty() => Some(id.as_str()),
            _ => None,
        }
    }
    let segments = node.segments();
    if segments.len() != 4 || named(segments.first(), Level::Workspace).is_none() {
        return None;
    }
    let app = named(segments.get(1), Level::App)?;
    if named(segments.get(2), Level::Kind)? != WINDOW_KIND {
        return None;
    }
    let tab = tab_of_key(named(segments.get(3), Level::Resource)?)?;
    Some((app, tab))
}

/// One window shared with a workspace, as its governance records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowShare {
    /// The sharer's tab, minted under the salt of the device hosting it.
    pub tab: TabId,
    /// The app the window belongs to.
    pub app_id: String,
    /// The person who shared it.
    pub sharer: String,
    /// The hex device key of the device hosting the window: the one whose
    /// salt its tab carries.
    pub host: String,
}

impl WindowShare {
    /// An ordinary window grant must have been made by the member whose device hosts it.
    /// A server signing for a placed VM must verify that placement separately.
    #[must_use]
    pub fn published_by(&self, policy: &WorkspacePolicy, person: &str) -> bool {
        self.sharer == person && grant_issuer(policy, &self.app_id, self.tab) == Some(person)
    }
}

/// Whether the workspace lets an admitted device's person publish a shared window or send
/// input. A person explicitly limited to reading may only watch. This check is additional
/// to the authenticated endpoint, workspace membership and window grant checks.
#[must_use]
pub fn may_publish(policy: &WorkspacePolicy, person: &str) -> bool {
    !policy.is_blocked(person) && crate::commands::policy::writes(policy.whole_role_of(person))
}

fn window_grants(policy: &WorkspacePolicy) -> impl Iterator<Item = (TabId, &str, &str)> {
    policy.everyone.iter().filter_map(move |entry| {
        if entry.by.is_empty() || entry.scope.workspace_id() != Some(policy.workspace.as_str()) {
            return None;
        }
        let (app, tab) = window_parts(&entry.scope)?;
        Some((tab, app, entry.by.as_str()))
    })
}

/// Who granted this exact window, while they may still publish it. Conflicting grants
/// have no single issuer and are unusable at the publisher as well as on the viewer.
#[must_use]
pub fn grant_issuer<'a>(policy: &'a WorkspacePolicy, app: &str, tab: TabId) -> Option<&'a str> {
    let mut grants = window_grants(policy).filter(|(id, _, _)| *id == tab);
    let (_, named, by) = grants.next()?;
    (named == app
        && may_publish(policy, by)
        && grants.all(|(_, other, issuer)| other == app && issuer == by))
    .then_some(by)
}

/// A window shared with everyone is available to whole-workspace members. Respect a
/// more specific denial on the window, and require its own grant even for the owner.
#[must_use]
pub fn may_watch(policy: &WorkspacePolicy, person: &str, app: &str, tab: TabId, now: u64) -> bool {
    if policy.whole_role_of(person).is_none() || policy.is_blocked(person) {
        return false;
    }
    let node = window_node(&policy.workspace, app, tab);
    grant_issuer(policy, app, tab).is_some()
        && policy.answer_at(person, &node, tilo_action_types::ActionKind::Read, now)
            == tilo_action_policy::Answer::Allow
}

/// The windows shared with `policy`'s workspace, by tab, each running on the device whose salt
/// its tab carries (`owners`, [`device_salts`] of the workspace). A share counts when
/// everyone holds a role over one window's node, given by a person; a window no device of the
/// workspace minted is nobody's to show. A tab with conflicting apps or signers has
/// no unambiguous grant, irrespective of the order the workspace recorded them.
#[must_use]
pub fn window_shares(
    policy: &WorkspacePolicy,
    owners: &BTreeMap<u16, String>,
) -> BTreeMap<TabId, WindowShare> {
    unambiguous(window_grants(policy).filter_map(|(tab, app_id, sharer)| {
        let host = owners.get(&peer_salt_of(tab))?;
        let share = WindowShare {
            tab,
            app_id: app_id.to_owned(),
            sharer: sharer.to_owned(),
            host: host.clone(),
        };
        Some((tab, share))
    }))
}

/// Whether `policy` shares the window `tab` with everyone.
#[must_use]
pub fn shares_window(policy: &WorkspacePolicy, tab: TabId) -> bool {
    policy
        .everyone
        .iter()
        .any(|entry| window_of_node(&entry.scope).is_some_and(|(_, shared)| shared == tab))
}

impl Workspace {
    /// The window `tab` is gone: the share of it ends here.
    /// [`Workspace::note_close`] calls it as it applies a close, so the workspace stops
    /// naming the window the moment it closes, and a window reopened afterwards carries no share
    /// of the one that went.
    pub fn end_window_shares(&mut self, tab: TabId) {
        self.policy.end_everyone_shares(|scope| {
            window_of_node(scope).is_some_and(|(_, shared)| shared == tab)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_action_policy::Role;

    use crate::ids::compose_id;

    const WORKSPACE: &str = "6f1d2c3b-4a59-4e8d-9c7b-1a2b3c4d5e6f";

    #[test]
    fn a_watch_needs_a_current_grant_and_whole_workspace_membership() {
        use tilo_action_policy::{Grantee, RoleAssignment, ScopedRole};
        let [owner, host, reader] = [1_u8, 2, 3].map(|seed| hex::encode([seed; 32]));
        let mut policy = WorkspacePolicy::new(WORKSPACE, &owner);
        let node = window_node(WORKSPACE, APP, NOTES);
        policy.add_member(&host, Role::Editor);
        policy.add_member(&reader, Role::Viewer);
        assert!(!may_watch(&policy, &owner, APP, NOTES, 0));
        policy.share_with_everyone(&node, Some(Role::Viewer), &host);
        assert!(may_watch(&policy, &reader, APP, NOTES, 0));
        assert!(may_publish(&policy, &host));
        assert!(!may_publish(&policy, &reader));
        assert!(!may_watch(&policy, &reader, APP, TERMINAL, 0));
        assert!(!may_watch(&policy, &reader, "other", NOTES, 0));
        let owners = BTreeMap::from([(ANA, "aa".to_owned())]);
        let shares = window_shares(&policy, &owners);
        let share = &shares[&NOTES];
        assert!(share.published_by(&policy, &host));
        assert!(!share.published_by(&policy, &owner));
        let mut ambiguous = policy.clone();
        ambiguous.share_with_everyone(
            &window_node(WORKSPACE, "other", NOTES),
            Some(Role::Viewer),
            &host,
        );
        assert!(window_shares(&ambiguous, &owners).is_empty());
        assert!(!may_watch(&ambiguous, &reader, APP, NOTES, 0));
        ambiguous.everyone.reverse();
        assert!(window_shares(&ambiguous, &owners).is_empty());

        let mut blocked = policy.clone();
        let ban = blocked.block(&reader, Grantee::person(owner.clone()));
        blocked.grants.push(ban);
        assert!(!may_watch(&blocked, &reader, APP, NOTES, 0));
        blocked.members.insert(reader.clone(), Role::Editor.into());
        assert!(!may_publish(&blocked, &reader));

        let mut limited = policy.clone();
        limited.members.insert(
            reader.clone(),
            RoleAssignment {
                scopes: vec![ScopedRole {
                    scope: TreePath::workspace(WORKSPACE).app("files").rest(),
                    role: Role::Editor,
                    by: owner,
                }],
            },
        );
        assert!(!may_watch(&limited, &reader, APP, NOTES, 0));
        assert!(!may_publish(&limited, &reader));
        assert!(policy.dismiss(&host));
        assert!(!may_publish(&policy, &host));
        assert!(!may_watch(&policy, &reader, APP, NOTES, 0));
    }

    /// A workspace whose one window shows `tile` in `tab`.
    fn showing(tile: TileContent, tab: TabId) -> Workspace {
        let mut workspace = Workspace::new(crate::WorkspaceId::from_u128(1), "Shell");
        let mut strip = crate::Strip::new(crate::StripId::from(1), "Main");
        strip.window_groups.push(crate::WindowGroup {
            id: crate::GroupId::from(1_u64),
            tabs: vec![crate::Tab {
                id: tab,
                title: "Notes".to_owned(),
                tile,
                app_title: None,
                view: String::new(),
                pinned: false,
            }],
            active_tab: tab,
            width: crate::WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        });
        workspace.strips.push(strip);
        workspace
    }

    tilo_test_env::scenario! {
        fn a_window_share_lasts_while_its_window_does;

        phase only_a_window_the_device_maps_in_a_workspace_is_one_it_can_share;
        // A device shares the window it maps in a tab of a workspace, and nothing else a tab can
        // show: not the picture of another device's window, not an app still to open, and nothing
        // from a shell in no workspace.
        {
                let tab = compose_id(7, 1);
                let app = || "so.tilo.notes".to_owned();
                let mapped = showing(
                    TileContent::Foreign {
                        app_id: app(),
                        surface_id: 41,
                    },
                    tab,
                );
                let workspace = mapped.policy.workspace.clone();
                assert!(!workspace.is_empty(), "a workspace is known by its id");
                assert_eq!(
                    mapped_window(std::slice::from_ref(&mapped), tab),
                    Some(MappedWindow {
                        app_id: "so.tilo.notes",
                        surface_id: 41,
                        workspace: &workspace,
                    })
                );
                assert_eq!(
                    mapped_window(std::slice::from_ref(&mapped), compose_id(7, 2)),
                    None,
                    "a tab the shell does not hold shows no window"
                );
                for tile in [
                    TileContent::HostedWindow {
                        app_id: app(),
                        label: "Notes".to_owned(),
                        host: "ab".repeat(32),
                        host_label: "Framework".to_owned(),
                    },
                    TileContent::LocalApp {
                        app_id: app(),
                        label: "Notes".to_owned(),
                        note: String::new(),
                    },
                ] {
                    let other = showing(tile.clone(), tab);
                    assert_eq!(
                        mapped_window(std::slice::from_ref(&other), tab),
                        None,
                        "{tile:?} is no window this device maps"
                    );
                }
                let mut nowhere = mapped;
                nowhere.policy.workspace.clear();
                assert_eq!(
                    mapped_window(std::slice::from_ref(&nowhere), tab),
                    None,
                    "a shell in no workspace has nobody to share with"
                );
        }

        phase a_window_share_names_its_window_its_sharer_and_its_host_while_it_lasts;
        {
            let tab = (0x0A51_u64 << 48) | 4;
            let node = window_node(WORKSPACE, "so.tilo.notes", tab);
            assert_eq!(
                window_of_node(&node),
                Some(("so.tilo.notes".to_owned(), tab))
            );
            let mut policy = WorkspacePolicy::new(WORKSPACE, "owner".to_owned());
            let owners = BTreeMap::from([(0x0A51, "aa".to_owned())]);
            assert!(window_shares(&policy, &owners).is_empty());
            policy.share_with_everyone(&node, Some(Role::Viewer), "ana");
            assert_eq!(
                window_shares(&policy, &owners).get(&tab),
                Some(&WindowShare {
                    tab,
                    app_id: "so.tilo.notes".into(),
                    sharer: "ana".into(),
                    host: "aa".into(),
                })
            );
            assert!(
                window_shares(&policy, &BTreeMap::new()).is_empty(),
                "a window no device of the workspace minted is nobody's to show"
            );

            // A share of a resource is no window's.
            policy.share_with_everyone(&node, None, "ana");
            let notebook = TreePath::workspace(WORKSPACE)
                .app("so.tilo.notes")
                .kind("notes.notebook")
                .resource(tab_key(tab));
            policy.share_with_everyone(&notebook, Some(Role::Viewer), "ana");
            assert!(window_shares(&policy, &owners).is_empty());
        }

        phase closing_a_window_ends_the_shares_it_showed;
        {
            use crate::commands::{DesktopCommand, TabLocation, apply_command};
            use crate::tree::Layout;

            let (mut workspace, owners) = shared_windows();
            let shared = |workspace: &Workspace| {
                window_shares(&workspace.policy, &owners)
                    .keys()
                    .copied()
                    .collect::<Vec<TabId>>()
            };
            assert_eq!(
                shared(&workspace),
                [NOTES, TERMINAL],
                "both windows are shared with the workspace"
            );
            // The person closes the first window: its share ends there.
            let mut mint = || Ok(0_u64);
            let mut create = |_: &str, _: u64| Err("a close opens no record".to_owned());
            assert_eq!(
                apply_command(
                    &mut workspace,
                    &DesktopCommand::CloseTab {
                        location: TabLocation {
                            strip: STRIP,
                            group: GROUP,
                            tab: NOTES,
                        },
                    },
                    &mut mint,
                    &mut create,
                ),
                Ok(())
            );
            assert_eq!(
                shared(&workspace),
                [TERMINAL],
                "the share of the closed window ended, and the workspace still shows the other"
            );

            // The window reopens where it was without the share that went: a
            // window comes back, its share does not, and nobody shares it again
            // but the person.
            let mut tree = Layout {
                active: workspace.id(),
                workspaces: vec![workspace],
                ..Layout::default()
            };
            let active = tree.active;
            assert_eq!(
                tree.reopen_closed(active, None).map(|put| put.tab),
                Some(NOTES),
                "the window is back"
            );
            assert_eq!(
                shared(&tree.workspaces[0]),
                [TERMINAL],
                "a reopened window carries no share of the one that went"
            );

            // A window closed from its own bar ends its share the same way.
            assert!(tree.close_tab(TERMINAL).is_some());
            assert!(shared(&tree.workspaces[0]).is_empty());
        }
    }

    /// The device the two windows below run on, and the workspace's name for it.
    const ANA: u16 = 0x0A51;
    const APP: &str = "so.tilo.notes";
    const NOTES: TabId = compose_id(ANA, 4);
    const TERMINAL: TabId = compose_id(ANA, 5);
    const GROUP: u64 = compose_id(ANA, 6);
    const STRIP: u64 = compose_id(ANA, 7);

    /// A workspace in [`WORKSPACE`] holding one group of two windows, both shared
    /// with the workspace, and the workspace's devices, as its document lists them.
    fn shared_windows() -> (Workspace, BTreeMap<u16, String>) {
        use crate::app::AppKind;
        use crate::ids::{StripId, WorkspaceId};
        use crate::layout::{Strip, Tab, TileContent, WindowGroup};
        use crate::width::WindowWidth;

        let window = |id: TabId, title: &str| Tab {
            id,
            title: title.into(),
            tile: TileContent::AppPlaceholder {
                kind: AppKind::Other(APP.into()),
                label: title.into(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        };
        let mut workspace = Workspace::new(
            WorkspaceId::parse(WORKSPACE).expect("a workspace id"),
            "Team",
        );
        workspace.strips = vec![Strip {
            id: StripId(STRIP),
            name: "Main".into(),
            window_groups: vec![WindowGroup {
                id: GROUP,
                tabs: vec![window(NOTES, "Notes"), window(TERMINAL, "Terminal")],
                active_tab: NOTES,
                width: WindowWidth::Normal,
                maximized: false,
                focus_history: Vec::new(),
            }],
        }];
        for tab in [NOTES, TERMINAL] {
            workspace.policy.share_with_everyone(
                &window_node(WORKSPACE, APP, tab),
                Some(Role::Viewer),
                "ana",
            );
        }
        (workspace, BTreeMap::from([(ANA, "aa".to_owned())]))
    }

    #[test]
    fn a_window_runs_on_the_device_whose_key_its_salt_comes_from() {
        use automerge::transaction::Transactable as _;
        let ana = [1_u8; 32];
        let bo = [2_u8; 32];
        let mut doc = automerge::AutoCommit::new();
        assert!(device_salts(&doc).is_empty(), "no devices, no hosts");
        let identities = doc
            .put_object(
                automerge::ROOT,
                PEER_IDENTITIES_KEY,
                automerge::ObjType::Map,
            )
            .unwrap();
        for device in [ana, bo] {
            doc.put(&identities, hex::encode(device), "{}").unwrap();
        }
        doc.put(&identities, "not a key", "{}").unwrap();
        let salts = device_salts(&doc);
        assert_eq!(salts.len(), 2, "{salts:?}");
        assert_eq!(salts[&device_salt_of_key(&ana)], hex::encode(ana));
        assert_eq!(salts[&device_salt_of_key(&bo)], hex::encode(bo));
        assert_eq!(device_salts_of([ana, bo, ana].map(hex::encode)), salts);
    }
}
