//! A causal workspace and a host for the activity pane's own tests.
//! [`TestTree`] pairs a desktop with the workspace's layout record and the workspace's own
//! document, and writes through the same records a session does, so the pane reads real Automerge
//! history.
//! [`TestHost`] answers for a device with a fixed local user and keeps its private read state in
//! memory.
use super::{ActivityHost, ActivityTree, WorkspaceDeparture, WorkspaceSeenFrontier};
use automerge::{AutoCommit, ChangeHash};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use tilo_actions::receipt::WorkspaceEffectReceipt;
use tilo_automerge::ApplyIncoming as _;
use tilo_capabilities::CapOverride;
use tilo_desktop_model::{
    AppKind, Layout, Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth, Workspace,
    WorkspaceId,
};

/// The local user every [`TestHost`] answers for.
pub(crate) const LOCAL_USER: &str = "local";

/// A verb named after `label` (`Rewrite opening` → `rewrite-opening` ), as a test's entry records
/// it.
pub(crate) fn verb(label: &str) -> tilo_actions::Described {
    tilo_actions::Described::new(tilo_actions::Did::verb(
        tilo_actions::ActionKey::new(
            "org.tilo.Writer",
            "document",
            tilo_actions::entry::kebab(label),
        ),
        [],
    ))
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh id for a workspace, strip, group or tab in a fixture.
pub(crate) fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn empty_workspace(workspace_id: WorkspaceId, name: &str, strips: Vec<Strip>) -> Workspace {
    let mut workspace = Workspace::new(workspace_id, name);
    workspace.strips = strips;
    workspace
}

/// A workspace document as its founding leaves it: the maps devices and
/// hosts write their own rows into exist before any of them writes.
fn founded_governance() -> AutoCommit {
    use automerge::{ObjType, ROOT, transaction::Transactable as _};
    use tilo_desktop_model::projection::{
        WORKSPACE_AUTOMATIONS_KEY, WORKSPACE_EFFECT_HISTORY_KEY, WORKSPACE_EFFECT_RECEIPTS_KEY,
        WORKSPACE_PRESETS_KEY, WORKSPACE_SANDBOX_KEY, WORKSPACE_WRITE_REFUSALS_KEY,
    };
    let mut doc = AutoCommit::new();
    for key in [
        WORKSPACE_AUTOMATIONS_KEY,
        WORKSPACE_PRESETS_KEY,
        WORKSPACE_SANDBOX_KEY,
        WORKSPACE_EFFECT_RECEIPTS_KEY,
        WORKSPACE_EFFECT_HISTORY_KEY,
        WORKSPACE_WRITE_REFUSALS_KEY,
    ] {
        let _ = doc.put_object(ROOT, key, ObjType::Map);
    }
    doc
}

#[derive(Clone, Default)]
pub(crate) struct TestTree {
    pub desktop: Layout,
    /// The layout of the workspace in front, as its record holds it.
    pub doc: AutoCommit,
    /// Each workspace's own document: what its governance says, and never a device's copy of it.
    pub governance: HashMap<WorkspaceId, AutoCommit>,
}

impl std::ops::Deref for TestTree {
    type Target = Layout;
    fn deref(&self) -> &Layout {
        &self.desktop
    }
}

impl std::ops::DerefMut for TestTree {
    fn deref_mut(&mut self) -> &mut Layout {
        &mut self.desktop
    }
}

impl TestTree {
    /// One empty Home workspace.
    pub fn bootstrap_default() -> Self {
        let workspace_id = WorkspaceId::from_u128(next_id().into());
        let strip_id = StripId(next_id());
        let home = empty_workspace(workspace_id, "Home", vec![Strip::new(strip_id, "Main")]);
        let mut tree = Self {
            desktop: Layout {
                workspaces: vec![home],
                active: workspace_id,
                active_strip: HashMap::from([(workspace_id, strip_id)]),
                ..Layout::default()
            },
            ..Self::default()
        };
        tree.seed_doc_from_cache();
        tree
    }

    /// Home with four apps open, plus empty Research and Design workspaces.
    pub fn bootstrap_demo() -> Self {
        let workspace_id = WorkspaceId::from_u128(next_id().into());
        let strip_id = StripId(next_id());
        let group_id = next_id();
        let tab = |title: &str, kind: AppKind, label: &str| Tab {
            id: next_id(),
            title: title.into(),
            tile: TileContent::AppPlaceholder {
                kind,
                label: label.into(),
            },
            app_title: None,
            view: String::new(),
            pinned: false,
        };
        let tabs = vec![
            tab("Notes", AppKind::Other("Notes".into()), "Notes"),
            tab("Files", AppKind::FileExplorer, "Files"),
            tab("Terminal", AppKind::Terminal, "Terminal"),
            tab("Document", AppKind::Other("Word".into()), "Document"),
        ];
        let active_tab = tabs[0].id;
        let mut strip = Strip::new(strip_id, "Main");
        strip.window_groups.push(WindowGroup {
            id: group_id,
            tabs,
            active_tab,
            width: WindowWidth::Wide,
            maximized: false,
            focus_history: Vec::new(),
        });
        let mut home = empty_workspace(workspace_id, "Home", vec![strip]);
        home.members_here([tilo_desktop_model::Member::named(
            collab_types::MemberId::person("alice"),
            "Alice",
        )]);
        let mut tree = Self {
            desktop: Layout {
                workspaces: vec![home],
                active: workspace_id,
                active_strip: HashMap::from([(workspace_id, strip_id)]),
                active_group: HashMap::from([(strip_id, group_id)]),
                ..Layout::default()
            },
            ..Self::default()
        };
        let research = tree.append_empty_workspace("Research");
        if let Some(workspace) = tree
            .desktop
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.id() == research)
        {
            workspace.members_here([
                tilo_desktop_model::Member::named(collab_types::MemberId::person("alice"), "Alice"),
                tilo_desktop_model::Member::named(collab_types::MemberId::person("bob"), "Bob"),
            ]);
        }
        tree.append_empty_workspace("Design");
        tree.seed_doc_from_cache();
        tree
    }

    pub fn commit_workspace_change(&mut self) {
        let _ = tilo_resource::history::commit_stamped(&mut self.doc);
    }

    /// Write the layout into the workspace's record, as a session's pass does, and say whether
    /// it changed anything.
    pub fn seed_doc_from_cache(&mut self) -> bool {
        let layout = tilo_desktop_model::ownership::SharedDesktop {
            tree: self.desktop.clone(),
            ..Default::default()
        };
        let wrote =
            tilo_desktop_model::shared_resource::write(&mut self.doc, &layout).unwrap_or(false);
        if wrote {
            self.commit_workspace_change();
        }
        wrote
    }

    /// Write the governance of `workspace_id` 's workspace into its own document, as one change: its
    /// name, its owner, and the grants it makes. Nothing that did not change is written.
    pub fn govern(&mut self, workspace_id: WorkspaceId) {
        if self.write_governance(workspace_id) {
            self.commit_governance_change(workspace_id);
        }
    }

    /// [`Self::govern`] without the commit: what a test stamps at a time of its own.
    pub fn write_governance(&mut self, workspace_id: WorkspaceId) -> bool {
        use automerge::ReadDoc as _;
        use automerge::transaction::Transactable as _;
        use tilo_desktop_model::projection::{
            WORKSPACE_ID_KEY, WORKSPACE_NAME_KEY, WORKSPACE_OWNER_KEY, project_workspace_sandbox,
            workspace_sandbox_of,
        };
        let Some(workspace) = self
            .desktop
            .workspaces
            .iter()
            .find(|workspace| workspace.id() == workspace_id)
            .cloned()
        else {
            return false;
        };
        let doc = self
            .governance
            .entry(workspace_id)
            .or_insert_with(founded_governance);
        let text = |doc: &AutoCommit, key: &str| {
            doc.get(automerge::ROOT, key)
                .ok()
                .flatten()
                .and_then(|(value, _)| value.as_str().map(str::to_owned))
        };
        let mut wrote = false;
        let id = workspace.id().to_string();
        if text(doc, WORKSPACE_ID_KEY).as_deref() != Some(id.as_str()) {
            wrote = doc.put(automerge::ROOT, WORKSPACE_ID_KEY, id).is_ok();
        }
        if text(doc, WORKSPACE_NAME_KEY).as_deref() != Some(workspace.name.as_str()) {
            wrote = doc
                .put(automerge::ROOT, WORKSPACE_NAME_KEY, workspace.name.clone())
                .is_ok();
        }
        if let Some(owner) = workspace.policy.owner()
            && text(doc, WORKSPACE_OWNER_KEY).as_deref() != Some(owner)
        {
            wrote = doc.put(automerge::ROOT, WORKSPACE_OWNER_KEY, owner).is_ok();
        }
        if workspace_sandbox_of(doc) != workspace.sandbox {
            wrote = project_workspace_sandbox(doc, &workspace.sandbox).is_ok();
        }
        wrote
    }

    pub fn commit_governance_change(&mut self, workspace_id: WorkspaceId) {
        let doc = self
            .governance
            .entry(workspace_id)
            .or_insert_with(founded_governance);
        let _ = tilo_resource::history::commit_stamped(doc);
    }

    /// `workspace_id` 's own document, for a test that reads or stamps it itself.
    pub fn governance_of(&mut self, workspace_id: WorkspaceId) -> &mut AutoCommit {
        self.governance
            .entry(workspace_id)
            .or_insert_with(founded_governance)
    }

    /// Show the layout the record holds, as the pane's next read of it does.
    pub fn resync_cache_from_doc(&mut self) {
        let Some(layout) = tilo_desktop_model::shared_resource::read(&self.doc, None) else {
            return;
        };
        for workspace in &mut self.desktop.workspaces {
            if let Some(found) = layout
                .tree
                .workspaces
                .iter()
                .find(|found| found.id() == workspace.id())
            {
                workspace.strips.clone_from(&found.strips);
            }
        }
    }

    /// Show `id`, which the device shows alone: no record holds which workspace is in front.
    pub fn set_active(&mut self, id: WorkspaceId) {
        if self.desktop.workspaces.iter().any(|w| w.id() == id) {
            self.desktop.active = id;
        }
    }

    /// A workspace on the layout. Which workspaces a layout shows is the workspace list's, which no
    /// record of the layout holds.
    pub fn append_empty_workspace(&mut self, name: &str) -> WorkspaceId {
        let workspace_id = WorkspaceId::from_u128(next_id().into());
        let strip_id = StripId(next_id());
        let workspace = empty_workspace(workspace_id, name, vec![Strip::new(strip_id, "Main")]);
        self.desktop.active_strip.insert(workspace_id, strip_id);
        self.desktop.workspaces.push(workspace);
        workspace_id
    }

    /// A window opened into the first group of the workspace in front, as a launch into it is: the
    /// layout shows it and the layout record holds it.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the fixtures hand the record the blob they read a window from"
    )]
    pub fn doc_append_tab_to_first_group_of_active_workspace(
        &mut self,
        tab_id: u64,
        title: String,
        tile_blob: Vec<u8>,
    ) -> bool {
        let Some(held) = self
            .desktop
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.id() == self.desktop.active)
        else {
            return false;
        };
        let Some(group) = held
            .strips
            .iter_mut()
            .find_map(|strip| strip.window_groups.first_mut())
        else {
            return false;
        };
        let content = serde_json::from_slice(&tile_blob).unwrap_or_else(|_| TileContent::Stub {
            kind: AppKind::Other(String::new()),
            label: title.clone(),
        });
        group.tabs.push(Tab {
            id: tab_id,
            title,
            tile: content,
            app_title: None,
            view: String::new(),
            pinned: false,
        });
        if group.active_tab == 0 {
            group.active_tab = tab_id;
        }
        self.seed_doc_from_cache()
    }

    /// Let an app reach a sandboxed resource, as `grantor` , who must be allowed to grant in the
    /// workspace.
    pub fn grant_in_workspace(
        &mut self,
        workspace_id: WorkspaceId,
        grantor: &str,
        cap: CapOverride,
    ) -> Option<String> {
        let granted = self.grant_uncommitted(workspace_id, grantor, cap)?;
        self.commit_governance_change(workspace_id);
        Some(granted)
    }

    /// [`Self::grant_in_workspace`] written into the workspace's own document and not committed:
    /// what a test stamps at a time of its own.
    pub fn grant_uncommitted(
        &mut self,
        workspace_id: WorkspaceId,
        grantor: &str,
        cap: CapOverride,
    ) -> Option<String> {
        let granted = {
            let workspace = self
                .desktop
                .workspaces
                .iter_mut()
                .find(|w| w.id() == workspace_id)?;
            tilo_capabilities::sandbox::grant_as_at(
                &workspace.policy,
                &mut workspace.sandbox,
                grantor,
                cap,
                tilo_clock::unix_now(),
            )
            .ok()?
            .sandbox_granted
            .pop()?
        };
        self.write_governance(workspace_id);
        Some(granted)
    }

    pub fn revoke_in_workspace(
        &mut self,
        workspace_id: WorkspaceId,
        revoker: &str,
        cap_id: &str,
    ) -> bool {
        let allowed = {
            let Some(listed) = self
                .desktop
                .workspaces
                .iter_mut()
                .find(|w| w.id() == workspace_id)
            else {
                return false;
            };
            tilo_capabilities::sandbox::revoke_as_at(
                &listed.policy,
                &mut listed.sandbox,
                revoker,
                cap_id,
                tilo_clock::unix_now(),
            )
            .is_ok_and(|edit| !edit.sandbox_revoked.is_empty())
        };
        if !allowed {
            return false;
        }
        self.govern(workspace_id);
        true
    }

    pub fn adopt_ownerless_workspaces(&mut self, user: &str) -> Vec<WorkspaceId> {
        let mut adopted = Vec::new();
        for workspace in &mut self.desktop.workspaces {
            if workspace.policy.owner().is_none() {
                workspace.policy.set_owner(user);
                adopted.push(workspace.id());
            }
        }
        for workspace_id in &adopted {
            self.govern(*workspace_id);
        }
        adopted
    }

    pub fn append_workspace_effect_receipt(
        &mut self,
        workspace_id: WorkspaceId,
        invocation: tilo_actions::InvocationId,
        actor: &str,
        mut context: tilo_actions::ActionContext,
        status: tilo_actions::EffectReceiptStatus,
    ) -> bool {
        let Some(workspace) = self
            .desktop
            .workspaces
            .iter_mut()
            .find(|workspace| workspace.id() == workspace_id)
        else {
            return false;
        };
        if workspace
            .effect_receipts
            .iter()
            .any(|receipt| receipt.invocation == invocation)
        {
            return false;
        }
        context
            .facets
            .push(tilo_actions::ActionFacet::new("tilo.receipt", "effect"));
        context.facets.push(tilo_actions::ActionFacet::new(
            "tilo.invocation",
            invocation.0.to_string(),
        ));
        let receipt = WorkspaceEffectReceipt {
            invocation,
            actor: tilo_actions::MemberId::person(actor).into(),
            context,
            status,
            completed_at: tilo_clock::unix_now_i64(),
        };
        workspace.effect_receipts.push(receipt);
        true
    }

    pub fn export_changes_since(&mut self, since: &[ChangeHash]) -> Vec<Vec<u8>> {
        self.doc
            .get_changes(since)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect()
    }

    /// Write `workspace_id`'s governance as `peer`, another device of the workspace, does: their grant,
    /// their rename. The document is this device's to write again afterwards.
    pub fn written_as<T>(
        &mut self,
        workspace_id: WorkspaceId,
        peer: &automerge::ActorId,
        write: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let mine = self.governance_of(workspace_id).get_actor().clone();
        self.governance_of(workspace_id).set_actor(peer.clone());
        let written = write(self);
        self.governance_of(workspace_id).set_actor(mine);
        written
    }

    /// Apply `changes`, another device's, to `workspace_id`'s own document.
    pub fn apply_governance_changes(
        &mut self,
        workspace_id: WorkspaceId,
        changes: &[Vec<u8>],
    ) -> Result<(), automerge::AutomergeError> {
        let parsed: Result<Vec<automerge::Change>, _> = changes
            .iter()
            .map(|bytes| automerge::Change::try_from(bytes.as_slice()))
            .collect();
        self.governance_of(workspace_id).apply_incoming(parsed?)?;
        Ok(())
    }

    pub fn apply_changes(&mut self, changes: &[Vec<u8>]) -> Result<(), automerge::AutomergeError> {
        let parsed: Result<Vec<automerge::Change>, _> = changes
            .iter()
            .map(|bytes| automerge::Change::try_from(bytes.as_slice()))
            .collect();
        self.doc.apply_incoming(parsed?)?;
        self.resync_cache_from_doc();
        Ok(())
    }
}

impl ActivityTree for TestTree {
    fn document(&self) -> &AutoCommit {
        &self.doc
    }
    fn document_mut(&mut self) -> &mut AutoCommit {
        &mut self.doc
    }
    fn commit_activity_change(&mut self) {
        self.commit_workspace_change();
    }
    fn governance_document(&self) -> Option<&AutoCommit> {
        self.governance.get(&self.desktop.active)
    }
    // A fixture's one layout record holds whichever workspace was in front when it was written,
    // where a session reads one record per workspace: it names no single workspace.
    fn resync_activity_cache(&mut self) -> Result<(), String> {
        self.resync_cache_from_doc();
        Ok(())
    }
}

/// A device that may mutate the workspace, answers for [`LOCAL_USER`] and keeps its private read
/// state in memory.
#[derive(Default)]
pub(crate) struct TestHost {
    frontiers: RefCell<HashMap<WorkspaceId, WorkspaceSeenFrontier>>,
    departures: RefCell<HashMap<WorkspaceId, WorkspaceDeparture>>,
}

impl ActivityHost for TestHost {
    fn morning_sources_available(&self) -> bool {
        true
    }
    fn local_user(&self) -> String {
        LOCAL_USER.to_string()
    }
    fn local_author(&self, _authors: &mut ui::AuthorDirectory, _actor: &str) -> Option<String> {
        Some(self.local_user())
    }
    fn load_frontiers(&self) -> HashMap<WorkspaceId, WorkspaceSeenFrontier> {
        self.frontiers.borrow().clone()
    }
    fn save_frontiers(&self, frontiers: &HashMap<WorkspaceId, WorkspaceSeenFrontier>) {
        self.frontiers.borrow_mut().clone_from(frontiers);
    }
    fn load_departures(&self) -> HashMap<WorkspaceId, WorkspaceDeparture> {
        self.departures.borrow().clone()
    }
    fn save_departures(&self, departures: &HashMap<WorkspaceId, WorkspaceDeparture>) {
        self.departures.borrow_mut().clone_from(departures);
    }
    fn mutations_available(&self) -> bool {
        true
    }
    fn all_workspaces_available(&self) -> bool {
        true
    }
}

/// The app the fixture records belong to, as a host admits them.
pub use ui::apps::TASKS as RECORD_APP;

/// In-memory record fixture store for activity pane tests.
#[derive(Default)]
pub(crate) struct ResourceStore(
    std::cell::RefCell<std::collections::HashMap<ui::DocumentId, automerge::AutoCommit>>,
);

impl ResourceStore {
    pub(crate) fn in_memory() -> Self {
        Self::default()
    }

    pub(crate) fn open_resource(&self, checkout: &ui::DocumentCheckout) -> bool {
        self.0.borrow_mut().entry(checkout.id.clone()).or_default();
        true
    }

    pub(crate) fn with<R>(
        &self,
        id: &ui::DocumentId,
        f: impl FnOnce(&mut automerge::AutoCommit) -> R,
    ) -> Option<R> {
        self.0.borrow_mut().get_mut(id).map(f)
    }

    pub(crate) fn read<R>(
        &self,
        id: &ui::DocumentId,
        f: impl FnOnce(&automerge::AutoCommit) -> R,
    ) -> Option<R> {
        self.0.borrow().get(id).map(f)
    }
}

/// Every record the active workspace holds in `records` , as a host admits it to the pane: the
/// checkout its index names and the document as its app last wrote it.
pub(crate) fn detached_records(
    tree: &impl ActivityTree,
    records: &ResourceStore,
) -> Vec<super::DetachedRecordHistory> {
    let held = tree
        .active_workspace()
        .and_then(|workspace| tree.workspace_records_held.get(&workspace.id()))
        .cloned()
        .unwrap_or_default();
    held.into_iter()
        .filter_map(|(id, kind)| {
            let id = ui::DocumentId::parse(&id)?;
            let checkout = ui::DocumentCheckout::new(id.clone(), ui::ResourceType::new(kind));
            let document = records.read(&id, automerge::AutoCommit::clone);
            Some(super::DetachedRecordHistory {
                app: RECORD_APP.to_owned(),
                kind: checkout.kind.clone(),
                id: checkout.id.as_str().to_owned(),
                tree_chunks: Vec::new(),
                document,
            })
        })
        .collect()
}

/// The tree and the store's records, read the way a host serves them.
pub(crate) trait StoreRecords {
    fn refresh_records(&mut self, tree: &mut impl ActivityTree, records: &ResourceStore);
}

impl StoreRecords for super::WorkspaceActivityPane {
    fn refresh_records(&mut self, tree: &mut impl ActivityTree, records: &ResourceStore) {
        let detached = detached_records(tree, records);
        self.refresh_detached_records(tree, detached);
    }
}
