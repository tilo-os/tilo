//! A copy-on-write document with serialization memoized by the exact
//! document, not by its heads.
//!
//! Cloning shares the document; the first mutable borrow of a shared clone
//! detaches it (`Arc::make_mut`). A staged admission that clones a whole peer
//! therefore copies only the documents it actually changes, and a durable
//! snapshot re-saves only those.
//!
//! A document a store kept ([`CachedDocument::kept`]) opens the first time
//! something reads it: until then it answers what a store asks of it (its
//! bytes, their layout and digest) from the bytes alone, so a workspace of
//! thousands of records starts without opening any of them.
use automerge::AutoCommit;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, OnceLock};

#[derive(Clone)]
pub(crate) struct CachedDocument {
    doc: Arc<Body>,
    serialized: Arc<OnceLock<Vec<u8>>>,
    policy: Arc<OnceLock<Arc<PolicyData>>>,
    identities: Arc<OnceLock<IdentityViews>>,
    certificates: Arc<OnceLock<IdentityCertificates>>,
    /// The heads of a state of this document whose every invitation receipt
    /// was checked ([`Self::receipts_checked`]): this one, or one it was
    /// changed from in place.
    receipts: Arc<OnceLock<Vec<automerge::ChangeHash>>>,
    /// The changes this state holds beyond the one it was changed from, when
    /// every invitation receipt that one held was checked: the receipts
    /// these changes did not write need no checking again
    /// ([`Self::written_since_receipts_checked`]).
    since_checked: Option<Arc<Vec<automerge::Change>>>,
    /// [`Self::redemptions`], once read.
    redemptions: Arc<OnceLock<Result<Redemptions, String>>>,
    /// [`Self::stored_policy`], once read.
    stored_policy: Arc<OnceLock<tilo_action_policy::WorkspacePolicy>>,
    /// [`Self::workspace_policy`]: the stored policy with the apps [`Self::apps`] names.
    workspace_policy: Arc<OnceLock<Arc<tilo_action_policy::WorkspacePolicy>>>,
    /// The apps the workspace runs, as the copy holding this state last read them from the
    /// workspace's apps resource ([`crate::state::WorkspaceApps`]): kept across the state's
    /// changes, as which apps run is not this document's. `None` for a copy that read none yet,
    /// which reads them from the app versions map the document keeps ([`Self::apps`]).
    apps: Option<Arc<crate::state::WorkspaceApps>>,
    /// The apps the document's app versions map names, once read: reading it replays the
    /// document's whole history.
    map_apps: Carried<crate::state::WorkspaceApps>,
    /// The hosts the document names ([`crate::state::keeping_devices_of`]), each with how it
    /// holds the workspace ([`crate::state::holder_role`]), once read: each host's address is
    /// checked against its signature.
    keeping: Carried<Vec<(tilo_workspace_join::TransportHint, crate::state::CopyRole)>>,
    /// The grants the document records by their entries
    /// ([`crate::state::workspace_grants::key_grants_of`]), once read.
    grants:
        Carried<std::collections::BTreeMap<String, collab_types::workspace_grant::WorkspaceGrant>>,
    /// The import steps the document keeps, each signed by its importing device
    /// ([`crate::state::imported_history::signed_steps`]), once read.
    imported: Carried<Vec<crate::state::ImportedHistory>>,
    /// The views of the state this one was changed from, when they were
    /// read: a change to a workspace of hundreds touches a row or two, so the
    /// rows whose bytes are as they were keep what reading them took
    /// (decoding, a certificate's signature) rather than paying it again.
    earlier: Option<Arc<Views>>,
    /// The document as stored ([`Self::stored`]), once asked.
    stored: Arc<OnceLock<Stored>>,
    /// How the state this one was changed from was stored.
    before: Option<Stored>,
    /// The lengths and digests of the document's stored parts ([`Self::stored_layout`]),
    /// once asked: what a durable hash folds in, kept without the parts themselves.
    layout: Arc<OnceLock<StoredLayout>>,
    /// [`Self::security_basis`], with the revocations it was worked out
    /// under.
    security_basis: Arc<OnceLock<SecurityBasis>>,
    /// [`Self::changes_named`], once asked.
    named: Arc<OnceLock<Named>>,
    /// [`Self::newest_change_secs`], once asked.
    newest_change: Arc<OnceLock<Option<i64>>>,
}
/// A document state, opened, or as a store kept it until something reads it.
struct Body {
    doc: OnceLock<Result<Opened, String>>,
    /// What a store kept the state as: `None` for a state made here, which is open.
    kept: Option<Kept>,
}
/// A document state open.
struct Opened {
    doc: AutoCommit,
    /// Whether it opened as the bytes it was kept as hold it: a state an earlier layout kept
    /// with a change it no longer holds opens without it, and is stored anew.
    as_kept: bool,
}
/// A document state as a store kept it: the saved base its bytes lead with, the changes since
/// it, and what the document is, for a refusal to name.
struct Kept {
    base: Arc<[u8]>,
    since: Option<Arc<[u8]>>,
    what: Box<str>,
}
impl Body {
    fn open(doc: AutoCommit) -> Self {
        Self {
            doc: OnceLock::from(Ok(Opened { doc, as_kept: true })),
            kept: None,
        }
    }
    /// The document, opened from the bytes it was kept as the first time it is asked for.
    fn opened(&self) -> Result<&Opened, &str> {
        self.doc
            .get_or_init(|| {
                let Some(kept) = &self.kept else {
                    return Err("a document made here holds no state".to_owned());
                };
                let since = kept.since.as_deref().unwrap_or_default();
                let mut bytes = Vec::with_capacity(kept.base.len().saturating_add(since.len()));
                bytes.extend_from_slice(&kept.base);
                bytes.extend_from_slice(since);
                loaded(&bytes, &kept.what).map(|(doc, as_kept)| Opened { doc, as_kept })
            })
            .as_ref()
            .map_err(String::as_str)
    }
    /// [`Self::opened`]. A state a store kept that does not open is a store that no longer holds
    /// what it wrote: nothing reading the record can go on.
    #[expect(
        clippy::panic,
        reason = "a kept record that no longer opens is a damaged store, and every read of it fails"
    )]
    fn get(&self) -> &AutoCommit {
        match self.opened() {
            Ok(opened) => &opened.doc,
            Err(error) => {
                panic!("a record this device kept does not open ({error}): its store is damaged")
            }
        }
    }
    /// [`Self::get`], to change: the state is this one's own from here, never as it was kept.
    #[expect(
        clippy::panic,
        reason = "a kept record that no longer opens is a damaged store, and every change of it fails"
    )]
    fn get_mut(&mut self) -> &mut AutoCommit {
        let _ = self.opened();
        self.kept = None;
        match self.doc.get_mut() {
            Some(Ok(opened)) => &mut opened.doc,
            Some(Err(error)) => {
                panic!("a record this device kept does not open ({error}): its store is damaged")
            }
            None => panic!("a record this device kept did not open"),
        }
    }
    /// How the state is stored while that is as it was kept: unopened, or opened as the bytes
    /// hold it.
    fn as_kept(&self) -> Option<Stored> {
        let kept = self.kept.as_ref()?;
        if let Some(Ok(opened)) = self.doc.get()
            && !opened.as_kept
        {
            return None;
        }
        let mut since_digest = Box::new(blake3::Hasher::new());
        if let Some(since) = &kept.since {
            since_digest.update(since);
        }
        Some(Stored {
            base: Arc::clone(&kept.base),
            since: kept.since.iter().cloned().collect(),
            since_digest,
            heads: None,
            waiting: Arc::default(),
        })
    }
    /// Whether the state opened as the bytes it was kept as hold it.
    fn opened_as_kept(&self) -> bool {
        self.opened().is_ok_and(|opened| opened.as_kept)
    }
}
impl Clone for Body {
    fn clone(&self) -> Self {
        Self::open(self.get().clone())
    }
}

/// `bytes`, a document as a store kept it, loaded in isolation, and whether it loaded as they
/// hold it. One an earlier layout kept with a waiting change that no longer applies beside its
/// history loads without that change ([`load_without_superseded_waiting`]), and says what it
/// left out: what it applied is all there, and it is written in this build's layout when next
/// kept.
///
/// A record opens whenever something first reads it, long after the start: workers that cannot
/// serve the load then (all busy past their deadline, or gone) do not fail the read. The bytes are
/// this device's own, each change in them admitted when it was written, and open here instead.
fn loaded(bytes: &[u8], what: &str) -> Result<(AutoCommit, bool), String> {
    let error = match tilo_automerge_isolate::load(bytes) {
        Ok(doc) => return Ok((doc, true)),
        Err(error) if !error.refuses_input() => {
            tracing::warn!(document = what, %error, "no worker opened a kept document; it opens here");
            return AutoCommit::load_with_options(
                bytes,
                automerge::LoadOptions::new()
                    .on_partial_load(automerge::OnPartialLoad::Error)
                    .verification_mode(automerge::VerificationMode::Check),
            )
            .map(|doc| (doc, true))
            .map_err(|error| format!("{what}: {error}"));
        }
        Err(error) => error.to_string(),
    };
    let (mut doc, left_out) = load_without_superseded_waiting(bytes).map_err(|recovering| {
        format!("{what}: {error} (and without its superseded waiting changes: {recovering})")
    })?;
    for change in &left_out {
        tracing::warn!(
            document = what,
            actor = %change.actor_id(),
            seq = change.seq(),
            hash = %change.hash(),
            %error,
            "a stored document kept a waiting change of a history its own replaced; it opens without it"
        );
    }
    // Loaded again in isolation, as every stored document is.
    tilo_automerge_isolate::load(&doc.save())
        .map(|doc| (doc, false))
        .map_err(|error| format!("{what}: {error}"))
}

/// What a state read under one document key, handed on to the states changed from it: one of
/// them reads it again only once a change since wrote under that key.
struct Carried<T> {
    /// What this state read, once read.
    held: Arc<OnceLock<Arc<T>>>,
    /// What an earlier state read, with that state's heads.
    before: Option<(Vec<automerge::ChangeHash>, Arc<T>)>,
}
impl<T> Default for Carried<T> {
    fn default() -> Self {
        Self {
            held: Arc::default(),
            before: None,
        }
    }
}
impl<T> Clone for Carried<T> {
    fn clone(&self) -> Self {
        Self {
            held: Arc::clone(&self.held),
            before: self.before.clone(),
        }
    }
}
impl<T> Carried<T> {
    /// What `doc` holds under `key`: what an earlier state read when no change since wrote
    /// under it, else `read` of it.
    fn read(&self, doc: &AutoCommit, key: &str, read: impl FnOnce() -> T) -> Arc<T> {
        self.read_where(doc, |written| written == key, read)
    }
    /// What `doc` holds under the keys `reads` names: what an earlier state read when no change
    /// since wrote under any of them, else `read` of it.
    fn read_where(
        &self,
        doc: &AutoCommit,
        reads: impl Fn(&str) -> bool,
        read: impl FnOnce() -> T,
    ) -> Arc<T> {
        Arc::clone(self.held.get_or_init(|| {
            self.unchanged(doc, &reads)
                .unwrap_or_else(|| Arc::new(read()))
        }))
    }
    /// What an earlier state read, when nothing `doc` holds since wrote under a key `reads`
    /// names: read back along the few changes since ([`crate::workspace::rows::written_since`]).
    fn unchanged(&self, doc: &AutoCommit, reads: &impl Fn(&str) -> bool) -> Option<Arc<T>> {
        let (heads, read) = self.before.as_ref()?;
        if automerge::transaction::Transactable::pending_ops(doc) > 0 {
            return None;
        }
        let touched = crate::workspace::rows::written_since(doc, heads)?;
        (!touched.keys().any(|key| reads(key))).then(|| Arc::clone(read))
    }
    /// This, for a state changed from `doc`, the state it was read of: what was read goes with
    /// the heads it was read at, or what an earlier state read when this one read nothing.
    fn passed_on(&self, doc: &AutoCommit) -> Self {
        let before = match self.held.get() {
            Some(read) if automerge::transaction::Transactable::pending_ops(doc) == 0 => {
                Some((doc.committed_document().get_heads(), Arc::clone(read)))
            }
            Some(_) => None,
            None => self.before.clone(),
        };
        Self {
            held: Arc::default(),
            before,
        }
    }
}
/// A governance state's changes by the bytes a write names each by
/// ([`collab_types::governance_head`]), and its changes that build on none.
#[derive(Default)]
pub(crate) struct Named {
    pub(crate) by_head: std::collections::HashMap<[u8; 4], Vec<automerge::ChangeHash>>,
    pub(crate) roots: Vec<automerge::ChangeHash>,
}
/// A document state's security basis under the revocations named beside it.
type SecurityBasis = (
    Vec<tilo_user_identity::RevocationEntry>,
    Result<[u8; 32], crate::workspace::basis::BasisError>,
);
/// The redemption receipts device rows keep, by invitation.
pub(crate) type Redemptions =
    std::collections::BTreeMap<[u8; 32], Vec<crate::state::RedemptionReceipt>>;
/// A document as [`CachedDocument::stored`] answers it: its base, the runs
/// of changes since it, and the digest of the runs' bytes.
pub(crate) type StoredParts = (Arc<[u8]>, Vec<Arc<[u8]>>, [u8; 32]);
/// The document as stored: a saved base, then the changes since it, in
/// runs each a state's changes since the one before, then the changes still
/// waiting for what they build on ([`CachedDocument::stored`]).
#[derive(Clone)]
struct Stored {
    /// A whole saved state of the document, of its applied changes alone.
    base: Arc<[u8]>,
    since: Vec<Arc<[u8]>>,
    /// The runs' bytes, one after the other, digested. Boxed: a hasher is
    /// about 2 KB, and every document state carries the one it was changed
    /// from, so a governance state kept beside an access read, and every
    /// future holding one across an await, would carry it inline.
    since_digest: Box<blake3::Hasher>,
    /// The heads the base and the runs hold the changes of: `None` for a state as a store
    /// kept it, whose heads are read once it opens ([`CachedDocument::stored_before`]).
    heads: Option<Vec<automerge::ChangeHash>>,
    /// The changes of this state still waiting for what they build on, as
    /// they wait now. Never part of the base or the runs a later state builds
    /// on: a waiting change a later state drops (one of a history a base
    /// replaced, numbered as a change the document holds is) is gone from
    /// what that state stores, and the stored state loads as the one it is.
    waiting: Arc<[u8]>,
}
impl Stored {
    fn since_len(&self) -> usize {
        self.since.iter().map(|run| run.len()).sum()
    }
    /// The runs as stored: the runs, then the changes waiting.
    fn stored_since(&self) -> Vec<Arc<[u8]>> {
        let mut since = self.since.clone();
        if !self.waiting.is_empty() {
            since.push(Arc::clone(&self.waiting));
        }
        since
    }
    /// The digest of [`Self::stored_since`]'s bytes, one after the other.
    fn stored_since_digest(&self) -> [u8; 32] {
        let mut digest = (*self.since_digest).clone();
        digest.update(&self.waiting);
        *digest.finalize().as_bytes()
    }
}
/// The changes waiting in `doc` for what they build on, one after the other: never one
/// numbered as an applied change, or as one waiting before it, which would make the stored
/// state one automerge refuses to load.
fn waiting_bytes(doc: &automerge::Automerge) -> Arc<[u8]> {
    let mut bytes = Vec::new();
    let mut numbered = std::collections::HashSet::new();
    for change in doc.queued_changes() {
        if doc
            .hash_of_actor_seq(change.actor_id(), change.seq())
            .is_none()
            && numbered.insert((change.actor_id(), change.seq()))
        {
            bytes.extend_from_slice(change.raw_bytes());
        }
    }
    bytes.into()
}
/// `doc` saved without the changes waiting in it: the base a stored state
/// builds on holds only what is applied ([`Stored::waiting`]).
fn saved_applied(doc: &AutoCommit) -> Vec<u8> {
    AutoCommit::clone(doc).save_with_options(automerge::SaveOptions {
        retain_orphans: false,
        ..automerge::SaveOptions::default()
    })
}
/// The lengths and digests of a document's stored parts: its saved base, and the changes made
/// since it. [`CachedDocument::stored_layout`] answers it without keeping either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoredLayout {
    pub(crate) base_len: usize,
    pub(crate) base_digest: [u8; 32],
    pub(crate) since_len: usize,
    pub(crate) since_digest: [u8; 32],
}

/// The layout of a document a store already wrote.
fn layout_of(stored: &Stored) -> StoredLayout {
    StoredLayout {
        base_len: stored.base.len(),
        base_digest: *blake3::hash(&stored.base).as_bytes(),
        since_len: stored.since_len().saturating_add(stored.waiting.len()),
        since_digest: stored.stored_since_digest(),
    }
}

/// The derived views of one document state.
struct Views {
    policy: Arc<OnceLock<Arc<PolicyData>>>,
    identities: Arc<OnceLock<IdentityViews>>,
    certificates: Arc<OnceLock<IdentityCertificates>>,
}
/// The device certificate of each identity row of the governance whose
/// signature verifies, keyed like [`PolicyData::identities`].
pub(crate) type IdentityCertificates =
    std::collections::BTreeMap<String, crate::verified_certificate::VerifiedCertificate>;
/// Each identity row of the governance decoded, keyed like
/// [`PolicyData::identities`]; an undecodable row keeps its decode error.
pub(crate) type IdentityViews = std::collections::BTreeMap<
    String,
    Result<crate::state::DeviceRow, std::sync::Arc<crate::state::RowError>>,
>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PolicyData {
    pub owner: Option<String>,
    pub identities: std::collections::BTreeMap<String, Vec<u8>>,
    /// The self-asserted display name beside each device row, keyed like
    /// `identities`, and beside a person's user root where the workspace keeps
    /// the name they go by without a device of theirs listed.
    pub names: std::collections::BTreeMap<String, String>,
}
impl From<AutoCommit> for CachedDocument {
    fn from(doc: AutoCommit) -> Self {
        Self::of(Body::open(doc))
    }
}
impl CachedDocument {
    /// The state `body` holds, with nothing read of it yet.
    fn of(body: Body) -> Self {
        Self {
            doc: Arc::new(body),
            serialized: Arc::default(),
            policy: Arc::default(),
            identities: Arc::default(),
            certificates: Arc::default(),
            receipts: Arc::default(),
            since_checked: None,
            stored_policy: Arc::default(),
            workspace_policy: Arc::default(),
            apps: None,
            map_apps: Carried::default(),
            keeping: Carried::default(),
            grants: Carried::default(),
            imported: Carried::default(),
            redemptions: Arc::default(),
            earlier: None,
            stored: Arc::default(),
            before: None,
            layout: Arc::default(),
            security_basis: Arc::default(),
            named: Arc::default(),
            newest_change: Arc::default(),
        }
    }
}
impl Deref for CachedDocument {
    type Target = AutoCommit;
    fn deref(&self) -> &AutoCommit {
        self.doc.get()
    }
}
impl DerefMut for CachedDocument {
    fn deref_mut(&mut self) -> &mut AutoCommit {
        // Mutable access can add pending or unresolved operations without
        // changing heads. Detach before lending; older clones retain their bytes.
        self.serialized = Arc::default();
        if let Some(views) = self.views() {
            self.earlier = Some(views);
        }
        self.before = self.stored_before();
        self.stored = Arc::default();
        self.layout = Arc::default();
        self.policy = Arc::default();
        self.identities = Arc::default();
        self.certificates = Arc::default();
        // What the heads `receipts` names held stays checked: the changes
        // made from here are told apart from them when this state is
        // followed.
        self.since_checked = None;
        self.stored_policy = Arc::default();
        self.workspace_policy = Arc::default();
        self.map_apps = self.map_apps.passed_on(self.doc.get());
        self.keeping = self.keeping.passed_on(self.doc.get());
        self.grants = self.grants.passed_on(self.doc.get());
        self.imported = self.imported.passed_on(self.doc.get());
        self.redemptions = Arc::default();
        self.security_basis = Arc::default();
        self.named = Arc::default();
        self.newest_change = Arc::default();
        Arc::make_mut(&mut self.doc).get_mut()
    }
}
impl CachedDocument {
    /// Whether `a` and `b` are copies of one document state no copy changed
    /// since: a mutable borrow of a shared copy detaches it.
    pub(crate) fn same_state(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.doc, &b.doc)
    }
    /// The authority the document records for `workspace`, with the right each app the
    /// workspace runs has to its own records ([`crate::state::with_installed_apps`]): built
    /// once per document state and apps read.
    pub(crate) fn workspace_policy(&self, workspace: &str) -> &tilo_action_policy::WorkspacePolicy {
        self.held_policy(workspace)
    }
    /// [`Self::workspace_policy`], shared rather than copied: what every member's access holds.
    pub(crate) fn shared_policy(
        &self,
        workspace: &str,
    ) -> Arc<tilo_action_policy::WorkspacePolicy> {
        Arc::clone(self.held_policy(workspace))
    }
    /// [`Self::workspace_policy`] as this state holds it.
    fn held_policy(&self, workspace: &str) -> &Arc<tilo_action_policy::WorkspacePolicy> {
        let policy = self.workspace_policy.get_or_init(|| {
            // The grants the workspace's operations keep, which the policy a call is decided by
            // leaves out: an app's is added back for each app `apps` runs.
            let recorded = crate::members::stored(self.doc.get(), workspace).grants;
            Arc::new(crate::state::with_installed_apps(
                self.stored_policy(workspace).clone(),
                &self.apps(),
                &recorded,
            ))
        });
        debug_assert_eq!(
            policy.workspace, workspace,
            "a document names one workspace"
        );
        policy
    }
    /// The authority the document records for `workspace`, without any app's right to its own
    /// records: built once per document state.
    fn stored_policy(&self, workspace: &str) -> &tilo_action_policy::WorkspacePolicy {
        self.stored_policy.get_or_init(|| {
            let mut policy = crate::members::replay(self.doc.get(), workspace);
            // What the workspace's entry opens to visitors is decided by the entry itself, so
            // every device reading this state admits a visitor's call alike.
            policy.grants.extend(
                tilo_desktop_model::projection::workspace_entry_of(self.doc.get())
                    .visitor_grants(workspace),
            );
            policy
        })
    }
    /// The apps the workspace runs, as the copy holding this state last read them; for a copy
    /// that read none, as the app versions map of this state names them, which every build
    /// before the apps resource decided by.
    pub(crate) fn apps(&self) -> Arc<crate::state::WorkspaceApps> {
        match &self.apps {
            Some(apps) => Arc::clone(apps),
            None => self
                .map_apps
                .read(self.doc.get(), crate::state::APP_VERSIONS, || {
                    crate::state::apps_in_map(self.doc.get())
                }),
        }
    }
    /// The hosts this state names, each by the address it signed
    /// ([`crate::state::keeping_devices_of`]) and with how it holds the workspace.
    pub(crate) fn keeping_devices(
        &self,
    ) -> Arc<Vec<(tilo_workspace_join::TransportHint, crate::state::CopyRole)>> {
        self.keeping.read(
            self.doc.get(),
            crate::state::WORKSPACE_KEEPING_DEVICES_KEY,
            || {
                crate::state::keeping_devices_of(self.doc.get())
                    .into_iter()
                    .map(|hint| {
                        let role = crate::state::holder_role(&hint);
                        (hint, role)
                    })
                    .collect()
            },
        )
    }
    /// The grants this state records, by the entry each is kept under.
    pub(crate) fn key_grants(
        &self,
    ) -> Arc<std::collections::BTreeMap<String, collab_types::workspace_grant::WorkspaceGrant>>
    {
        self.grants.read(
            self.doc.get(),
            collab_types::workspace_grant::WORKSPACE_GRANTS_KEY,
            || crate::state::workspace_grants::key_grants_of(self.doc.get()),
        )
    }
    /// The import steps this state keeps for `workspace`, each signed by its importing device.
    pub(crate) fn imported_histories(
        &self,
        workspace: &str,
    ) -> Arc<Vec<crate::state::ImportedHistory>> {
        self.imported.read_where(
            self.doc.get(),
            |key| key.starts_with(crate::state::IMPORTED_HISTORY_PREFIX),
            || crate::state::imported_history::signed_steps(self.doc.get(), workspace),
        )
    }
    /// The apps the copy holding this state read, if it read any.
    pub(crate) fn apps_read(&self) -> Option<&Arc<crate::state::WorkspaceApps>> {
        self.apps.as_ref()
    }
    /// This state, read with the apps `apps` names: the policy is built again with them.
    pub(crate) fn with_apps(&mut self, apps: Option<&Arc<crate::state::WorkspaceApps>>) {
        let same = match (&self.apps, apps) {
            (Some(held), Some(apps)) => Arc::ptr_eq(held, apps),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.apps = apps.cloned();
            self.workspace_policy = Arc::default();
        }
    }
    /// The workspace's entry this state records: whom it lets in.
    pub(crate) fn workspace_entry(&self) -> tilo_action_policy::EntryPolicy {
        tilo_desktop_model::projection::workspace_entry_of(self.doc.get())
    }
    /// The changes this state holds by the bytes a write names each by, and
    /// those that build on no other: read once per state.
    pub(crate) fn changes_named(&self) -> &Named {
        self.named.get_or_init(|| {
            let mut named = Named::default();
            for change in self.doc.get().committed_document().get_changes_meta(&[]) {
                if change.deps.is_empty() {
                    named.roots.push(change.hash);
                }
                named
                    .by_head
                    .entry(collab_types::governance_head(&change.hash.0))
                    .or_default()
                    .push(change.hash);
            }
            named
        })
    }
    /// The time the newest change of this state was made, seconds since the epoch, when one names
    /// a time: the state's own "now", which every device holding it reads alike. Read once per
    /// state: it walks every change.
    pub(crate) fn newest_change_secs(&self) -> Option<i64> {
        *self.newest_change.get_or_init(|| {
            self.doc
                .get()
                .committed_document()
                .get_changes_meta(&[])
                .iter()
                .map(|change| change.timestamp)
                .max()
                .filter(|secs| *secs > 0)
        })
    }
    /// This state read under `policy` instead of the policy its operations
    /// replay to: what judges a write by the standing a cut kept
    /// ([`crate::standing::Standing::held_in`]). Every other view of the state
    /// is the state's own.
    pub(crate) fn under_policy(mut self, policy: tilo_action_policy::WorkspacePolicy) -> Self {
        self.workspace_policy = Arc::new(OnceLock::from(Arc::new(policy)));
        self
    }
    /// The signed membership operation of `workspace` that removed `person` (a root, hex), as
    /// the document stores it: the latest that did, while they are no member. `None` for a
    /// member, and for someone no operation removed.
    pub(crate) fn removal_of(&self, workspace: &str, person: &str) -> Option<Vec<u8>> {
        if self.workspace_policy(workspace).is_member(person) {
            return None;
        }
        crate::members::replay::ops(self.doc.get(), workspace)
            .into_values()
            .filter(|op| removes(op, person))
            .max_by_key(|op| op.at_ns)
            .and_then(|op| op.to_bytes().ok())
    }
    /// Whether `operation`, a signed membership operation of `workspace` another device relays,
    /// removes `person` (a root, hex) by whoever had the authority to, as this state judges it:
    /// its author's signature and certificate verify, it removes them, and the membership this
    /// state holds lets its author make that change. One this state holds already removed them
    /// where they are no member here.
    pub(crate) fn removal_verifies(
        &self,
        workspace: &str,
        operation: &[u8],
        person: &str,
    ) -> Result<(), String> {
        let op = crate::members::SignedMembershipOp::verified(operation, workspace)?;
        if !removes(&op, person) {
            return Err("the operation does not remove this person".into());
        }
        let doc = self.doc.get();
        if crate::members::replay::ops(doc, workspace).contains_key(&op.id()?) {
            return if self.workspace_policy(workspace).is_member(person) {
                Err("the removal did not take: they are still a member here".into())
            } else {
                Ok(())
            };
        }
        let policy = crate::members::replay::stored(doc, workspace);
        match crate::members::replay::refused(doc, &policy, &op) {
            None => Ok(()),
            Some(why) => Err(format!("its author could not remove them: {why}")),
        }
    }
    /// Whether the replay of the document moved `workspace`'s owner from the
    /// one its `owner` row names: the transfer it carries
    /// ([`crate::members::replay::owner_moved`]).
    pub(crate) fn owner_moved(&self, workspace: &str) -> bool {
        crate::members::replay::owner_moved(self.doc.get(), workspace)
    }
    /// The redemption receipts the device rows keep, by the invitation each
    /// redeemed: whether an invitation was redeemed is then a lookup, not a
    /// reading of every member's row. Refused, as the rows are, when a row
    /// does not decode.
    pub(crate) fn redemptions(&self) -> Result<&Redemptions, &str> {
        self.redemptions
            .get_or_init(|| {
                let mut redemptions = Redemptions::new();
                for identity in self.identities().values() {
                    let identity = identity.as_ref().map_err(ToString::to_string)?;
                    for receipt in identity.admission.iter().chain(&identity.admissions) {
                        redemptions
                            .entry(receipt.invite_id)
                            .or_default()
                            .push(receipt.clone());
                    }
                }
                Ok(redemptions)
            })
            .as_ref()
            .map_err(String::as_str)
    }
    /// This state's views, when any of them was read.
    fn views(&self) -> Option<Arc<Views>> {
        (self.identities.get().is_some() || self.certificates.get().is_some()).then(|| {
            Arc::new(Views {
                policy: Arc::clone(&self.policy),
                identities: Arc::clone(&self.identities),
                certificates: Arc::clone(&self.certificates),
            })
        })
    }
    /// The changes this state holds beyond the one it was changed from, when
    /// every invitation receipt that one held was checked; `None` otherwise.
    pub(crate) fn written_since_receipts_checked(&self) -> Option<&[automerge::Change]> {
        self.since_checked.as_deref().map(Vec::as_slice)
    }
    /// Note that every invitation receipt this state holds was checked.
    pub(crate) fn receipts_checked(&self) {
        use automerge::transaction::Transactable as _;
        let _ = self.receipts.set(self.doc.get().base_heads());
    }
    /// `doc`, a later state of this document (a received change applied to
    /// a copy of it), keeping what reading this state's rows took for the
    /// rows `doc` holds unchanged.
    pub(crate) fn followed_by(&self, mut doc: AutoCommit) -> Self {
        // Only from a state whose every change `doc` holds: one whose change
        // `doc` pruned may have held receipts `doc` no longer does.
        let since_checked = self
            .receipts
            .get()
            .filter(|heads| heads.iter().all(|head| doc.has_change(head)))
            .map(|heads| Arc::new(doc.get_changes(heads)));
        Self {
            earlier: self.views().or_else(|| self.earlier.clone()),
            before: self.stored_before(),
            since_checked,
            apps: self.apps.clone(),
            map_apps: self.map_apps.passed_on(self.doc.get()),
            keeping: self.keeping.passed_on(self.doc.get()),
            grants: self.grants.passed_on(self.doc.get()),
            imported: self.imported.passed_on(self.doc.get()),
            ..Self::from(doc)
        }
    }
    /// Change this state in place with `write`, keeping what [`Self::followed_by`] keeps of the
    /// state it was: a device writing its own row copies the document only while another copy
    /// shares it, not on every write, and what reading the rows it left as they were took is not
    /// paid again. `write` rolls back what it leaves pending when it fails.
    pub(crate) fn write<T>(&mut self, write: impl FnOnce(&mut AutoCommit) -> T) -> T {
        let checked = self.receipts.get().cloned();
        let outcome = write(self);
        let doc = Arc::make_mut(&mut self.doc).get_mut();
        // As a followed state: the receipts the state written on checked stay checked, and only
        // the changes made since are told apart from them.
        self.since_checked = checked
            .filter(|heads| heads.iter().all(|head| doc.has_change(head)))
            .map(|heads| Arc::new(doc.get_changes(&heads)));
        self.receipts = Arc::default();
        outcome
    }
    /// `doc`, a change this device wrote on `held`: [`Self::followed_by`] where the state it
    /// was written on is still held, and `doc` as its own where there is none. A write that
    /// keeps the workspace it was made on goes through here, so what that state already checked
    /// (its invitation receipts among them) is not read again
    /// ([`Self::written_since_receipts_checked`]).
    pub(crate) fn written_on(held: Option<&Self>, doc: AutoCommit) -> Self {
        match held {
            Some(held) => held.followed_by(doc),
            None => doc.into(),
        }
    }
    /// `doc`, this state started over from a base that holds the values it held: the history
    /// differs, so [`Self::followed_by`] cannot tell what `doc` added, but every invitation
    /// receipt it holds is one this state held and checked, and stays checked.
    pub(crate) fn rebased_into(&self, doc: AutoCommit) -> Self {
        let checked = self.receipts.get().is_some();
        let mut state = Self::from(doc);
        state.with_apps(self.apps.as_ref());
        if checked {
            state.receipts_checked();
        }
        state
    }
    /// The earlier state's decoded row for `key`, when its bytes are `bytes`.
    fn earlier_identity(
        &self,
        key: &str,
        bytes: &[u8],
    ) -> Option<&Result<crate::state::DeviceRow, std::sync::Arc<crate::state::RowError>>> {
        let earlier = self.earlier.as_deref()?;
        (earlier.policy.get()?.identities.get(key)? == bytes)
            .then(|| earlier.identities.get()?.get(key))
            .flatten()
    }
    /// The workspace's security basis under `revocations`
    /// ([`crate::workspace::basis::security_basis_of`]), worked out once per
    /// document state: it reads every member's row, and a replica publishes
    /// itself after each write it keeps, most of which leave the governance as
    /// it was. Under revocations other than the ones it was first worked out
    /// under, it is worked out again.
    pub(crate) fn security_basis(
        &self,
        revocations: &[tilo_user_identity::RevocationEntry],
    ) -> Result<[u8; 32], crate::workspace::basis::BasisError> {
        if let Some((under, basis)) = self.security_basis.get()
            && under.as_slice() == revocations
        {
            return *basis;
        }
        crate::work::security_basis_worked_out();
        let basis = crate::workspace::basis::security_basis_of(self, revocations);
        let _ = self.security_basis.set((revocations.to_vec(), basis));
        basis
    }
    /// Cache document data only. Membership, expiry, certificate and revocation
    /// decisions must still be evaluated against the caller's current inputs.
    pub(crate) fn policy(&self) -> &PolicyData {
        self.policy
            .get_or_init(|| crate::workspace::policy::read(self.doc.get()))
    }
    /// The identity rows of [`Self::policy`], each decoded once per
    /// document state rather than on every membership lookup. Data only, like
    /// `policy`: certificate, revocation and role checks still run per call.
    pub(crate) fn identities(&self) -> &IdentityViews {
        self.identities.get_or_init(|| {
            self.policy()
                .identities
                .iter()
                .map(|(key, bytes)| {
                    if let Some(identity) = self.earlier_identity(key, bytes) {
                        return (key.clone(), identity.clone());
                    }
                    let identity =
                        crate::state::DeviceRow::decode(bytes).map_err(std::sync::Arc::new);
                    (key.clone(), identity)
                })
                .collect()
        })
    }
    /// The identity row `key` as [`Self::identities`] decoded it, when
    /// `bytes` are the row it decoded: a reader walking the document its own
    /// way takes the row from here instead of decoding it again, and decodes
    /// it itself whenever this answers `None`.
    pub(crate) fn decoded_identity(
        &self,
        key: &str,
        bytes: &[u8],
    ) -> Option<&crate::state::DeviceRow> {
        if self.policy().identities.get(key).map(Vec::as_slice) != Some(bytes) {
            return None;
        }
        self.identities().get(key)?.as_ref().ok()
    }
    /// The signature-verified device certificates of [`Self::identities`],
    /// each verified once per document state rather than whenever the
    /// workspace's member devices are listed. Validity at an instant,
    /// revocation and membership are still the caller's to check.
    pub(crate) fn identity_certificates(&self) -> &IdentityCertificates {
        self.certificates.get_or_init(|| {
            self.identities()
                .iter()
                .filter_map(|(key, identity)| {
                    let certificate = identity.as_ref().ok()?.device_cert.clone();
                    if let Some(verified) = self
                        .earlier
                        .as_deref()
                        .and_then(|earlier| earlier.certificates.get()?.get(key))
                        .filter(|verified| verified.as_ref() == &certificate)
                    {
                        return Some((key.clone(), verified.clone()));
                    }
                    let verified =
                        crate::verified_certificate::VerifiedCertificate::historical_typed(
                            certificate,
                        )
                        .ok()?;
                    Some((key.clone(), verified))
                })
                .collect()
        })
    }
    /// How this state is stored, or the state it was changed from.
    ///
    /// A state as a store kept it is read once it opens: its heads are the opened state's, and
    /// a state that holds changes waiting for what they build on is stored anew, as its bytes
    /// do not say which of their changes wait.
    fn stored_before(&self) -> Option<Stored> {
        let stored = self
            .stored
            .get()
            .cloned()
            .or_else(|| self.before.clone())
            .or_else(|| self.doc.as_kept())?;
        if stored.heads.is_some() {
            return Some(stored);
        }
        let doc = self.doc.get();
        if !self.doc.opened_as_kept() || doc.committed_document().queued_changes().next().is_some()
        {
            return None;
        }
        Some(Stored {
            heads: Some(doc.committed_heads()),
            ..stored
        })
    }

    /// The lengths and digests of the parts of [`Self::stored`], without the parts: what
    /// [`crate::StatePeer::durable_hash`] folds in. A state a store already wrote answers the
    /// split it was written in; one nothing wrote answers a whole saved base, the one form every
    /// device of the workspace computes the same, and keeps the bytes for nobody. This is what
    /// a session that stores nothing pays for a hash instead of a second copy of every record.
    pub(crate) fn stored_layout(&self) -> StoredLayout {
        use automerge::transaction::Transactable as _;
        self.layout
            .get_or_init(|| {
                if let Some(stored) = self.stored.get() {
                    return layout_of(stored);
                }
                if let Some(kept) = self.doc.as_kept() {
                    return layout_of(&kept);
                }
                // The split [`Self::stored`] would make for this state: the base of the state it
                // was changed from while the changes since weigh no more than half of it, a
                // base saved anew otherwise. Taken the same way here, so the two never disagree
                // about the bytes a store would write.
                let copy;
                let committed = if self.doc.get().pending_ops() == 0 {
                    self.doc.get()
                } else {
                    let mut doc = AutoCommit::clone(self.doc.get());
                    let _ = doc.document();
                    copy = doc;
                    &copy
                };
                let doc = committed.committed_document();
                let waiting = waiting_bytes(doc);
                if let Some(before) = &self.before
                    && let Some(stored_heads) = &before.heads
                    && stored_heads
                        .iter()
                        .all(|head| doc.get_change_meta_by_hash(head).is_some())
                {
                    let added = doc.save_after(stored_heads);
                    crate::work::read(added.len());
                    let since_len = before.since_len().saturating_add(added.len());
                    if since_len.saturating_mul(2) <= before.base.len() {
                        let mut since_digest = (*before.since_digest).clone();
                        since_digest.update(&added);
                        since_digest.update(&waiting);
                        return StoredLayout {
                            base_len: before.base.len(),
                            base_digest: *blake3::hash(&before.base).as_bytes(),
                            since_len: since_len.saturating_add(waiting.len()),
                            since_digest: *since_digest.finalize().as_bytes(),
                        };
                    }
                }
                let saved = saved_applied(committed);
                crate::work::read(saved.len());
                StoredLayout {
                    base_len: saved.len(),
                    base_digest: *blake3::hash(&saved).as_bytes(),
                    since_len: waiting.len(),
                    since_digest: *blake3::hash(&waiting).as_bytes(),
                }
            })
            .clone()
    }
    /// The document as a store keeps it: a saved base, then the changes
    /// made since it, which together are the document's storage
    /// ([`automerge::AutoCommit::load`] reads them as one).
    ///
    /// Saving the whole document with every change made each change to a
    /// workspace of hundreds cost a save of every member's row. The base is
    /// the one the state this one was changed from was stored on, while the
    /// changes since it weigh no more than half of it: a base is saved anew
    /// at most once per that much in changes, so each change's share of
    /// those saves is about its own size. The base's bytes are the same
    /// allocation as long as it lasts, so a store keeping it apart writes it
    /// once.
    ///
    /// The changes since the base are runs: the earlier state's, then this
    /// state's own changes since it, so a state saves only what it added. A
    /// run at most twice as long as the one after it is joined with it,
    /// which keeps a few runs however many states there were, each byte
    /// joined into a longer run a few times at most.
    ///
    /// Beside the base and the runs, it answers the digest of the runs'
    /// bytes one after the other, which a state takes on from the one it
    /// was changed from by what it added.
    pub(crate) fn stored(&self) -> StoredParts {
        use automerge::transaction::Transactable as _;
        let stored = self.stored.get_or_init(|| {
            if let Some(kept) = self.doc.as_kept() {
                return kept;
            }
            // Copying the document to close a transaction cost a copy of its
            // whole history per write; a document with nothing pending is
            // read as it is.
            let copy;
            let committed = if self.doc.get().pending_ops() == 0 {
                self.doc.get()
            } else {
                let mut doc = AutoCommit::clone(self.doc.get());
                let _ = doc.document();
                copy = doc;
                &copy
            };
            let doc = committed.committed_document();
            let heads = committed.committed_heads();
            let waiting = waiting_bytes(doc);
            if let Some(before) = &self.before
                && let Some(stored_heads) = &before.heads
                && stored_heads
                    .iter()
                    .all(|head| doc.get_change_meta_by_hash(head).is_some())
            {
                let added = doc.save_after(stored_heads);
                crate::work::read(added.len());
                let since = before.since_len().saturating_add(added.len());
                if since.saturating_mul(2) <= before.base.len() {
                    let mut runs = before.since.clone();
                    let mut since_digest = before.since_digest.clone();
                    if !added.is_empty() {
                        since_digest.update(&added);
                        runs.push(added.into());
                        join_runs(&mut runs);
                    }
                    return Stored {
                        base: before.base.clone(),
                        since: runs,
                        since_digest,
                        heads: Some(heads),
                        waiting,
                    };
                }
            }
            // A document with nothing waiting saves as its applied changes alone.
            let base = if doc.queued_changes().next().is_none() {
                self.saved_bytes().into()
            } else {
                saved_applied(committed).into()
            };
            Stored {
                base,
                since: Vec::new(),
                since_digest: Box::new(blake3::Hasher::new()),
                heads: Some(heads),
                waiting,
            }
        });
        (
            Arc::clone(&stored.base),
            stored.stored_since(),
            stored.stored_since_digest(),
        )
    }
    /// A document as a store kept it, `bytes` being [`Self::stored`]'s saved base and the changes
    /// made since it, unopened: it opens the first time something reads it, and until then
    /// stores as these very bytes, its base the saved chunk they lead with. A state reopened as
    /// one whole save would be saved anew on its next change, and the aggregate a peer reports
    /// for an unchanged state would differ after every restart. `what` names the document in
    /// what its opening refuses.
    pub(crate) fn kept(bytes: &[u8], what: String) -> Self {
        let base_len = chunk_len(bytes).unwrap_or(bytes.len());
        let (base, since) = bytes.split_at(base_len);
        Self::of(Body {
            doc: OnceLock::new(),
            kept: Some(Kept {
                base: base.into(),
                since: (!since.is_empty()).then(|| since.into()),
                what: what.into(),
            }),
        })
    }
    /// The document opened, or what its opening refused: a state a store kept is opened here,
    /// once.
    pub(crate) fn open(&self) -> Result<&AutoCommit, String> {
        self.doc
            .opened()
            .map(|opened| &opened.doc)
            .map_err(str::to_owned)
    }
    /// Whether the document is open: a state a store kept and nothing has read yet is not.
    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.doc.doc.get().is_some()
    }
    pub(crate) fn saved(&self) -> Vec<u8> {
        self.saved_bytes().to_vec()
    }
    /// [`Self::saved`] without copying the bytes.
    pub(crate) fn saved_bytes(&self) -> &[u8] {
        self.serialized.get_or_init(|| {
            let saved = AutoCommit::clone(self.doc.get()).save();
            crate::work::read(saved.len());
            saved
        })
    }
}
/// The length of the saved chunk `bytes` lead with, when they lead with one
/// that is not the whole of them: automerge's storage leads a chunk with its
/// magic bytes, a checksum, the chunk's type and the length of its data, and
/// `save` writes one document chunk, while the changes after it follow as
/// chunks of their own ([`AutoCommit::save_after`]).
fn saved_chunk(bytes: &[u8]) -> Option<usize> {
    chunk_len(bytes).filter(|total| *total < bytes.len())
}
/// The length of the saved chunk `bytes` lead with, the whole of them or not.
fn chunk_len(bytes: &[u8]) -> Option<usize> {
    const MAGIC: [u8; 4] = [0x85, 0x6f, 0x4a, 0x83];
    /// A chunk holding a saved document, the kind [`AutoCommit::save`] writes.
    const DOCUMENT: u8 = 0;
    /// The magic bytes, the checksum and the chunk's type, before its length.
    const FIXED: usize = 9;
    if bytes.get(..4)? != MAGIC || *bytes.get(8)? != DOCUMENT {
        return None;
    }
    let (mut data, mut shift, mut at) = (0usize, 0u32, FIXED);
    loop {
        let byte = *bytes.get(at)?;
        at = at.saturating_add(1);
        data = data.checked_add(((byte & 0x7f) as usize).checked_shl(shift)?)?;
        if byte & 0x80 == 0 {
            break;
        }
        shift = shift.checked_add(7)?;
        if shift > usize::BITS {
            return None;
        }
    }
    let total = at.checked_add(data)?;
    (total <= bytes.len()).then_some(total)
}
/// `bytes`, a stored document automerge refuses whole, loaded without the waiting changes
/// that hold a sequence number its applied history gives another change, and without what
/// waits on them: answers the document and the changes left out.
///
/// An earlier layout stored a base with the changes then waiting beside it, and built every
/// later state on that base, also after the document dropped one of them: a change of a
/// history a base replaced, whose actor numbers its changes on the new base again. Once the
/// new history reached that number, the stored state held two changes of one actor's sequence
/// number and no longer loaded. What the document applied is all there; only changes that
/// never applied are left out, which the document left out when it was kept. A stored state
/// whose applied changes themselves disagree is refused, as automerge refused it.
pub(crate) fn load_without_superseded_waiting(
    bytes: &[u8],
) -> Result<(AutoCommit, Vec<automerge::Change>), String> {
    use tilo_automerge::ApplyIncoming as _;
    let base_len = saved_chunk(bytes).ok_or("a stored document holds no saved base")?;
    let (base, rest) = bytes.split_at(base_len);
    let mut doc = AutoCommit::load(base).map_err(|error| error.to_string())?;
    let mut pending =
        automerge::Automerge::parse_changes(rest).map_err(|error| error.to_string())?;
    // The changes whose history is here, applied in the order they were stored.
    loop {
        let mut applied = false;
        let mut waiting = Vec::with_capacity(pending.len());
        for change in pending {
            if doc.committed_document().has_change(&change.hash()) {
                continue;
            }
            if !change
                .deps()
                .iter()
                .all(|dep| doc.committed_document().has_change(dep))
            {
                waiting.push(change);
                continue;
            }
            if doc
                .committed_document()
                .hash_of_actor_seq(change.actor_id(), change.seq())
                .is_some()
            {
                return Err(format!(
                    "two applied changes of actor {} hold sequence number {}",
                    change.actor_id(),
                    change.seq()
                ));
            }
            doc.apply_incoming([change])
                .map_err(|error| error.to_string())?;
            applied = true;
        }
        pending = waiting;
        if !applied {
            break;
        }
    }
    // What still waits: a change numbered as an applied one, or as one waiting before it, is of
    // another history, and so is whatever builds on it.
    let mut superseded = std::collections::HashSet::new();
    let mut numbered = std::collections::HashSet::new();
    let mut left_out = Vec::new();
    let mut kept = Vec::new();
    for change in pending {
        let numbered_applied = doc
            .committed_document()
            .hash_of_actor_seq(change.actor_id(), change.seq())
            .is_some();
        let builds_on_superseded = change.deps().iter().any(|dep| superseded.contains(dep));
        if numbered_applied
            || builds_on_superseded
            || !numbered.insert((change.actor_id().clone(), change.seq()))
        {
            superseded.insert(change.hash());
            left_out.push(change);
        } else {
            kept.push(change);
        }
    }
    // A change waiting on one left out after it in the stored order goes too.
    loop {
        let before = kept.len();
        kept.retain(|change| {
            let goes = change.deps().iter().any(|dep| superseded.contains(dep));
            if goes {
                superseded.insert(change.hash());
                left_out.push(change.clone());
            }
            !goes
        });
        if kept.len() == before {
            break;
        }
    }
    if left_out.is_empty() {
        return Err("a stored document loads with every change it holds".into());
    }
    doc.apply_incoming(kept)
        .map_err(|error| error.to_string())?;
    Ok((doc, left_out))
}
/// Join the last run with the one before it while that one is at most twice
/// as long: run lengths then fall by more than half from each to the next,
/// so there are a few of them.
fn join_runs(runs: &mut Vec<Arc<[u8]>>) {
    while let [.., earlier, last] = runs.as_slice()
        && earlier.len() <= last.len().saturating_mul(2)
    {
        crate::work::read(earlier.len().saturating_add(last.len()));
        let joined: Arc<[u8]> = [&**earlier, &**last].concat().into();
        runs.truncate(runs.len().saturating_sub(2));
        runs.push(joined);
    }
}
/// Whether `op` removes `person` (a root, hex) from its workspace.
fn removes(op: &crate::members::SignedMembershipOp, person: &str) -> bool {
    matches!(
        &op.command,
        crate::members::MembershipOpCommand::Project { changes }
            if changes.iter().any(|change| matches!(
                change,
                tilo_action_policy::Change::RemoveMember { person: removed } if removed == person
            ))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use automerge::{ROOT, ReadDoc, transaction::Transactable};
    use tilo_automerge::ApplyIncoming;
    tilo_test_env::scenario! {
        fn a_cached_document_keeps_what_it_stores_and_reads;

        phase policy_is_shared_until_mutation_and_does_not_commit_pending_changes;
        {
            let mut doc = AutoCommit::new();
            doc.put(ROOT, "owner", "first").unwrap();
            let identities = doc
                .put_object(ROOT, "peer_identities_v1", automerge::ObjType::Map)
                .unwrap();
            doc.put(
                &identities,
                "device",
                automerge::ScalarValue::Bytes(vec![1]),
            )
            .unwrap();
            doc.commit();
            let mut cached = CachedDocument::from(doc);
            let old = cached.clone();
            assert!(std::ptr::eq(cached.policy(), old.policy()));
            assert_eq!(cached.policy().owner.as_deref(), Some("first"));
            cached.put(ROOT, "owner", "second").unwrap();
            cached
                .put(
                    &identities,
                    "device",
                    automerge::ScalarValue::Bytes(vec![2]),
                )
                .unwrap();
            let pending = cached.pending_ops();
            assert!(pending > 0);
            assert_eq!(cached.policy().owner.as_deref(), Some("second"));
            assert_eq!(cached.policy().identities.get("device"), Some(&vec![2]));
            assert_eq!(old.policy().owner.as_deref(), Some("first"));
            assert_eq!(old.policy().identities.get("device"), Some(&vec![1]));
            assert_eq!(cached.pending_ops(), pending);
            cached.delete(ROOT, "owner").unwrap();
            assert_eq!(cached.policy().owner, None);
        }

        phase a_stored_document_reopens_on_the_base_it_was_stored_on;
        {
            let mut doc = AutoCommit::new();
            for n in 0..2_000 {
                doc.put(ROOT, format!("row-{n}"), n.to_string()).unwrap();
            }
            let mut cached = CachedDocument::from(doc);
            cached.commit();
            let _ = cached.stored();
            // A long change, then a short one: the runs stay apart.
            for value in ["a change since the base ".repeat(4), "short".to_owned()] {
                cached.put(ROOT, value.clone(), value).unwrap();
                cached.commit();
                let _ = cached.stored();
            }
            let (base, since, digest) = cached.stored();
            assert!(
                since.len() > 1,
                "the changes since the base are stored beside it, run by run"
            );
            let bytes = [&*base, &since.concat()].concat();
            let reopened = CachedDocument::kept(&bytes, "a record".into());
            let (reopened_base, reopened_since, reopened_digest) = reopened.stored();
            assert_eq!(
                [&*reopened_base, &reopened_since.concat()].concat(),
                bytes,
                "the state reopened as the bytes that were stored"
            );
            assert_eq!(
                (reopened_since.concat(), reopened_digest),
                (since.concat(), digest),
                "the reopened state keeps the changes beside the base it was stored on"
            );
            assert_eq!(reopened.stored_layout(), cached.stored_layout());
            assert!(
                !reopened.is_open(),
                "a kept state answers how it is stored without opening"
            );
            // Read, it opens as the state that was stored, and a change to it is stored on the
            // base it was kept on.
            let mut reopened = reopened;
            assert_eq!(reopened.committed_heads(), cached.committed_heads());
            assert!(reopened.is_open());
            for document in [&mut cached, &mut reopened] {
                document.put(ROOT, "after", "a restart").unwrap();
                document.commit();
            }
            let (after_base, after_since, _) = reopened.stored();
            assert!(Arc::ptr_eq(&after_base, &reopened_base));
            let mut after = AutoCommit::load(&[&*after_base, &after_since.concat()].concat()).unwrap();
            assert_eq!(after.get_heads().len(), 1);
            assert_eq!(
                after.get_heads(),
                reopened.committed_heads(),
                "what the changed state stores loads as it"
            );
        }

        phase unresolved_incrementals_invalidate_even_when_heads_do_not_change;
        {
            let mut seed = AutoCommit::new();
            seed.put(ROOT, "value", 1).unwrap();
            seed.commit();
            let mut remote = seed.fork();
            remote.put(ROOT, "value", 2).unwrap();
            remote.commit();
            let dependency = remote.get_heads();
            remote.put(ROOT, "value", 3).unwrap();
            remote.commit();
            let orphan = remote.save_after(&dependency);
            let mut cached = CachedDocument::from(seed);
            let before = cached.saved();
            let heads = cached.base_heads();
            cached.load_incoming(&orphan).unwrap();
            assert_eq!(cached.base_heads(), heads);
            assert!(!cached.get_missing_deps(&[]).is_empty());
            let after = cached.saved();
            assert_ne!(
                after, before,
                "queued changes must survive the durable snapshot"
            );
            assert_eq!(after, cached.doc.get().clone().save());
            let mut restored = AutoCommit::load(&after).unwrap();
            restored.load_incoming(&remote.save_after(&heads)).unwrap();
            assert_eq!(restored.get_heads(), remote.get_heads());
        }

        phase a_waiting_change_the_document_drops_is_gone_from_what_it_stores;
        {
            let (mut seed, superseded) = superseded_history();
            let actor = seed.get_actor().clone();
            let mut cached = CachedDocument::from(seed.fork().with_actor(actor));
            cached.load_incoming(&superseded.raw).unwrap();
            assert_eq!(cached.committed_document().queued_changes().count(), 1);
            let (base, since, _) = cached.stored();
            let stored = [&*base, &since.concat()].concat();
            assert_eq!(
                AutoCommit::load(&stored)
                    .unwrap()
                    .committed_document()
                    .queued_changes()
                    .count(),
                1,
                "a change waiting for what it builds on is stored as waiting"
            );
            // The actor writes on: its own changes take the numbers the waiting change held, and
            // the document drops it.
            for n in 0..2 {
                cached.put(ROOT, "written", n).unwrap();
                cached.commit();
            }
            assert_eq!(cached.committed_document().queued_changes().count(), 0);
            let (base, since, digest) = cached.stored();
            assert!(
                !since.is_empty(),
                "the state is stored on the base it was stored on before, with its changes since"
            );
            let stored = [&*base, &since.concat()].concat();
            let mut reopened = AutoCommit::load(&stored).expect("the stored state loads");
            assert_eq!(reopened.get_heads(), cached.committed_heads());
            assert_eq!(reopened.committed_document().queued_changes().count(), 0);
            drop(reopened);
            let reopened = CachedDocument::kept(&stored, "a record".into());
            assert_eq!(
                reopened.stored().2,
                digest,
                "the reopened state stores as the bytes it was read from"
            );
        }

        phase apps_the_map_named_stand_until_a_change_writes_the_map;
        {
            let mut doc = AutoCommit::new();
            let versions = doc
                .put_object(ROOT, crate::state::APP_VERSIONS, automerge::ObjType::Map)
                .unwrap();
            let coverage = doc
                .put_object(ROOT, crate::coverage::FIELD_V2, automerge::ObjType::Map)
                .unwrap();
            doc.commit();
            let mut cached = CachedDocument::from(doc);
            let read = cached.apps();
            assert!(read.running().is_empty());
            // Coverage changes no app the map names: what was read stands.
            for n in 0..3 {
                cached.put(&coverage, format!("route-{n}"), n).unwrap();
                cached.commit();
                assert!(Arc::ptr_eq(&cached.apps(), &read));
            }
            let row = crate::state::InstalledApp {
                release: crate::workspace_membership::AppRelease {
                    app: "so.tilo.notes".into(),
                    version: "1.0.0".into(),
                    surface: hex::encode([7; 32]),
                    package: hex::encode([9; 32]),
                    publisher: hex::encode([10; 32]),
                    file: None,
                    dev: true,
                    pinned: false,
                    payload: crate::workspace_membership::AppPayload::Tapp,
                    pending: None,
                },
                installed_by: hex::encode([1; 32]),
                installed_at_ns: 0,
            };
            cached
                .put(
                    &versions,
                    "so.tilo.notes",
                    automerge::ScalarValue::Bytes(serde_json::to_vec(&row).unwrap()),
                )
                .unwrap();
            cached.commit();
            assert!(cached.apps().running().contains_key("so.tilo.notes"));
            assert_eq!(cached.apps().ran("so.tilo.notes"), [row.release]);
        }

        phase a_document_stored_with_a_superseded_waiting_change_opens_without_it;
        {
            let (seed, superseded) = superseded_history();
            // As an earlier layout kept it: a base saved with the change then waiting beside it,
            // and the changes the actor wrote on it since, numbered as the waiting one is.
            let mut doc = seed.clone();
            doc.load_incoming(&superseded.raw).unwrap();
            let base = doc.save();
            let heads = doc.get_heads();
            for n in 0..2 {
                doc.put(ROOT, "written", n).unwrap();
                doc.commit();
            }
            let stored = [base, doc.save_after(&heads)].concat();
            let refused = AutoCommit::load(&stored).expect_err("automerge refuses it whole");
            assert!(refused.to_string().contains("duplicate seq"), "{refused}");
            let (mut opened, left_out) = load_without_superseded_waiting(&stored).unwrap();
            assert_eq!(opened.get_heads(), doc.get_heads());
            assert_eq!(opened.committed_document().queued_changes().count(), 0);
            assert_eq!(
                left_out.iter().map(automerge::Change::hash).collect::<Vec<_>>(),
                vec![superseded.hash],
                "only the change that never applied is left out"
            );
            // Two applied changes of one number are no waiting change to leave out.
            let mut other = seed;
            let seed_heads = other.get_heads();
            other.put(ROOT, "other", 1).unwrap();
            other.commit();
            let forked = [doc.save(), other.save_after(&seed_heads)].concat();
            assert!(AutoCommit::load(&forked).is_err());
            assert!(load_without_superseded_waiting(&forked).is_err());
        }
    }

    /// A change waiting for what it builds on.
    struct Waiting {
        raw: Vec<u8>,
        hash: automerge::ChangeHash,
    }

    /// A document of one actor, large enough that a few changes are stored beside its base, and
    /// a change of the same actor from a history this document never holds: numbered as the
    /// actor's next change but one, built on a change that never comes, as the changes of a
    /// history a base replaced are when the actor writes on the base again.
    fn superseded_history() -> (AutoCommit, Waiting) {
        let actor = automerge::ActorId::from(b"holder".as_slice());
        let mut seed = AutoCommit::new().with_actor(actor.clone());
        for n in 0..2_000 {
            seed.put(ROOT, format!("row-{n}"), n.to_string()).unwrap();
        }
        seed.commit();
        let mut replaced = seed.fork().with_actor(actor);
        replaced.put(ROOT, "replaced", 1).unwrap();
        replaced.commit();
        let missing = replaced.get_heads();
        replaced.put(ROOT, "replaced", 2).unwrap();
        replaced.commit();
        let change = replaced
            .get_changes(&missing)
            .into_iter()
            .next()
            .expect("the change after the missing one");
        let waiting = Waiting {
            raw: change.raw_bytes().to_vec(),
            hash: change.hash(),
        };
        (seed, waiting)
    }
}
