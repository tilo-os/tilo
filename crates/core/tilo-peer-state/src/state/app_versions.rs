//! The version of each app a workspace runs.
//!
//! A member the workspace lets install apps (`install-app`) names a release of an app: its
//! version, the surface its changes name, the package every member fetches and verifies, and
//! who signed it. The workspace keeps it as one of its resources, a record of the system's
//! `workspace.apps` kind, so installing is a change like any other: every member reads which
//! version runs and who installed it, and undoing the install takes it back. The device that
//! holds the resource hands this copy what it reads ([`StatePeer::read_apps`]); admission reads
//! the apps from that alone ([`WorkspaceApps`]).
//!
//! A change made with another version (its op names another surface) is set aside, not merged
//! and not refused: once the workspace runs a version that names that surface, the change is
//! decided against it.
//!
//! Workspaces made before the resource kept their apps in the `app_versions_v1` map of their
//! governance. A copy that read no apps yet decides by it ([`StatePeer::apps`]), and bringing
//! the workspace over writes what it names into the resource; it is never written again.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

use automerge::{AutoCommit, ROOT, ReadDoc};
use collab_types::signer::DeviceSigner;
use tilo_action_policy::Change;
use tilo_action_policy::roles::{self, governance};
use tilo_user_identity::DeviceCert;

use super::facades::PeerGovernance;
use super::{AdmissionReport, StatePeer, SystemTime, person_of};
use crate::workspace_membership::{AppRelease, WorkspaceMembershipCommand};

/// The governance map workspaces made before the apps resource kept their app versions in, by
/// app id.
pub(crate) const APP_VERSIONS: &str = "app_versions_v1";

/// An app version the workspace runs.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstalledApp {
    pub release: AppRelease,
    /// The person who installed it, hex.
    pub installed_by: String,
    /// When, ns since the epoch.
    pub installed_at_ns: u64,
}

/// The apps a workspace runs, and every release it ran each with, as the copy holding it last
/// read them from the workspace's apps resource. Admission reads the apps from this alone: the
/// running version decides which surface a change of an app's records is decided under, and
/// being installed is what lets the app keep its own records ([`with_installed_apps`]).
///
/// A copy reads it after the resource changed, so it can trail the resource for a moment. That
/// is safe because a change naming a surface the workspace has not run is only ever set aside
/// ([`super::authority::SurfaceGate`]): reading the apps again decides it once more.
/// A host sends it, its heads beside it, to a device that keeps no store.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceApps {
    running: BTreeMap<String, InstalledApp>,
    ran: BTreeMap<String, Vec<AppRelease>>,
    /// The heads of the apps resource they were read at.
    #[serde(skip)]
    heads: Vec<[u8; 32]>,
}

impl WorkspaceApps {
    /// The apps `running`, by app id, and each release `ran` names for each app, oldest first.
    /// A running release is one the workspace ran.
    #[must_use]
    pub fn new(
        running: BTreeMap<String, InstalledApp>,
        mut ran: BTreeMap<String, Vec<AppRelease>>,
    ) -> Self {
        for (app, installed) in &running {
            let releases = ran.entry(app.clone()).or_default();
            if !releases.contains(&installed.release) {
                releases.push(installed.release.clone());
            }
        }
        Self {
            running,
            ran,
            heads: Vec::new(),
        }
    }

    /// These apps, read from the apps resource at `heads`.
    #[must_use]
    pub fn at(mut self, heads: Vec<[u8; 32]>) -> Self {
        self.heads = heads;
        self
    }

    /// The heads of the apps resource these apps were read at.
    #[must_use]
    pub fn heads(&self) -> &[[u8; 32]] {
        &self.heads
    }

    /// These apps as a host sends them over its link
    /// ([`neighbour_wire::NeighbourMsg::WorkspaceApps`]).
    #[must_use]
    pub fn message(&self, workspace: &str) -> neighbour_wire::NeighbourMsg {
        neighbour_wire::NeighbourMsg::WorkspaceApps {
            cluster_id: workspace.to_owned(),
            heads: self.heads.clone(),
            // Every field is the workspace's own and encodes; a release that does not is none
            // the resource holds.
            apps: serde_json::to_vec(self).unwrap_or_default(),
        }
    }

    /// The apps `message` carries, when it is a host's apps for `workspace` that read whole.
    #[must_use]
    pub fn sent(message: &neighbour_wire::NeighbourMsg, workspace: &str) -> Option<Self> {
        let neighbour_wire::NeighbourMsg::WorkspaceApps {
            cluster_id,
            heads,
            apps,
        } = message
        else {
            return None;
        };
        let sent: Self = tilo_failure::ignored!(
            "apps that do not decode are none a host of this build sent",
            serde_json::from_slice(apps).ok()
        )
        .filter(|_| cluster_id == workspace)?;
        Some(Self::new(sent.running, sent.ran).at(heads.clone()))
    }

    /// Each app version the workspace runs, by app id.
    #[must_use]
    pub fn running(&self) -> &BTreeMap<String, InstalledApp> {
        &self.running
    }

    /// Each release the workspace ran `app` with, oldest first.
    #[must_use]
    pub fn ran(&self, app: &str) -> &[AppRelease] {
        self.ran.get(app).map_or(&[], Vec::as_slice)
    }

    /// Every release the workspace ran each app with, an app it uninstalled since included.
    pub fn every_ran(&self) -> impl Iterator<Item = (&str, &AppRelease)> {
        self.ran
            .iter()
            .flat_map(|(app, releases)| releases.iter().map(move |release| (app.as_str(), release)))
    }

    /// These apps once `app` runs `installed`, or once it is uninstalled with `None`: what
    /// installing or uninstalling it leaves.
    #[must_use]
    pub fn installing(&self, app: &str, installed: Option<InstalledApp>) -> Self {
        let mut running = self.running.clone();
        let mut ran = self.ran.clone();
        match installed {
            Some(installed) => {
                // The release it runs now is the one it ran last.
                let releases = ran.entry(app.to_owned()).or_default();
                releases.retain(|earlier| *earlier != installed.release);
                releases.push(installed.release.clone());
                running.insert(app.to_owned(), installed);
            }
            None => drop(running.remove(app)),
        }
        Self::new(running, ran).at(self.heads.clone())
    }
}

impl StatePeer {
    /// Refuse an app version command: the workspace's apps are its apps resource, which
    /// installing and uninstalling write. `None` for every other command.
    ///
    /// Kept while the oldest supported build is 61782b0f16a, which sends them.
    pub(super) fn apply_app_command(
        command: &WorkspaceMembershipCommand,
    ) -> Option<Result<bool, String>> {
        matches!(
            command,
            WorkspaceMembershipCommand::InstallApp(_)
                | WorkspaceMembershipCommand::UninstallApp { .. }
        )
        .then(|| Err("a workspace's apps are installed through its apps resource".to_owned()))
    }

    /// Read which apps the workspace runs as `apps`, from now on, and decide again every change
    /// set aside for the surface it names. `None` when the copy read these apps already.
    ///
    /// A copy told its apps before the workspace's document arrived has no document to hold the
    /// reading yet: it is kept, and read into the document as receiving takes it in
    /// ([`crate::state::receiving`]), so the first telling is never dropped.
    pub fn read_apps(&mut self, apps: WorkspaceApps, now: SystemTime) -> Option<AdmissionReport> {
        let Some(doc) = self.core.workspace_doc.as_mut() else {
            self.core.apps_before_doc = Some(Arc::new(apps));
            return None;
        };
        if doc.apps_read().is_some_and(|held| **held == apps) {
            return None;
        }
        doc.with_apps(Some(&Arc::new(apps)));
        Some(self.redecide_set_aside(now))
    }

    /// The apps the workspace runs, as this copy last read them: before the workspace's document
    /// arrives, the reading a link brought and the document has no place for yet.
    #[must_use]
    pub fn apps(&self) -> Arc<WorkspaceApps> {
        match self.core.workspace_doc.as_ref() {
            Some(doc) => doc.apps(),
            None => self.core.apps_before_doc.clone().unwrap_or_default(),
        }
    }

    /// Whether the workspace ran `app` at all, as this copy reads its apps.
    pub(super) fn ran_app(&self, app: &str) -> bool {
        !self.apps().ran(app).is_empty()
    }

    /// Write the grant of `app`'s own records, as `caller`, a member the workspace lets install
    /// apps, installing it: unless the workspace's operations keep it already. Installing gives
    /// the app its own records, and that grant is how every build reads it
    /// ([`with_installed_apps`]): a member may take it back, and installing the app again gives
    /// it once more. Whether it wrote one.
    ///
    /// Kept while the oldest supported build is 61782b0f16a, which reads it.
    ///
    /// # Errors
    /// The caller may not install apps, or the workspace refused the change.
    pub fn grant_app_records(
        &mut self,
        caller: &DeviceCert,
        app: &str,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let member = self.check_app_governance(caller, now)?;
        if self.stored_app_grant(app) {
            return Ok(false);
        }
        let grant = Change::Grant(roles::app_records_grant(&self.core.workspace, app, &member));
        self.write_app_grant(grant, key, now)
    }

    /// Revoke the grants `app` holds as an installed app, its own records and the system's
    /// settings, as `caller`, a member the workspace lets install apps, uninstalling it: where the
    /// workspace's operations keep them. Uninstalling is what takes the app's own records away,
    /// and the grants go with it. Whether it revoked one.
    ///
    /// Kept while the oldest supported build is 61782b0f16a, which reads it.
    ///
    /// # Errors
    /// The caller may not install apps, or the workspace refused the change.
    pub fn revoke_app_records(
        &mut self,
        caller: &DeviceCert,
        app: &str,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.check_app_governance(caller, now)?;
        let changes: Vec<Change> = [
            roles::app_records_grant_id(app),
            roles::app_settings_grant_id(app),
        ]
        .into_iter()
        .filter(|id| self.stored_grant(id))
        .map(Change::Revoke)
        .collect();
        if changes.is_empty() {
            return Ok(false);
        }
        self.write_app_changes(changes, key, now)
    }

    /// Write the grants installing `app` gives it, as `caller`, a member the workspace lets
    /// install apps: its own records ([`Self::grant_app_records`]), and the system's settings when
    /// `settles` ([`Self::settle_app_settings`]). Whether it wrote or revoked one.
    ///
    /// # Errors
    /// The caller may not install apps, or the workspace refused the change.
    pub fn grant_installed_app(
        &mut self,
        caller: &DeviceCert,
        app: &str,
        settles: bool,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let records = self.grant_app_records(caller, app, key, now)?;
        let settings = self.settle_app_settings(caller, app, settles, key, now)?;
        Ok(records || settings)
    }

    /// Write the grants installing the development build `app` gives it, as `caller`: none of its
    /// own records, which a development build never holds, and the system's settings when
    /// `settles` (a development build of the system's Settings its own device signed, in a
    /// development state, as the caller checked). Whether it wrote or revoked one.
    ///
    /// # Errors
    /// The caller may not install apps, or the workspace refused the change.
    pub fn grant_dev_build(
        &mut self,
        caller: &DeviceCert,
        app: &str,
        settles: bool,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.check_app_governance(caller, now)?;
        let records = roles::app_records_grant_id(app);
        let revoked = if self.stored_grant(&records) {
            self.write_app_grant(Change::Revoke(records), key, now)?
        } else {
            false
        };
        let settings = self.settle_app_settings(caller, app, settles, key, now)?;
        Ok(revoked || settings)
    }

    /// Write or revoke the grant over the system's settings that `app`, as `caller` installs it,
    /// holds beside its own records ([`roles::app_settings_grant`]): written when `settles` (the
    /// package is the Settings the system ships, as its installer checked), revoked where the
    /// workspace's operations keep one and the version installed now is not. Whether it changed
    /// anything.
    ///
    /// # Errors
    /// The caller may not install apps, or the workspace refused the change.
    pub fn settle_app_settings(
        &mut self,
        caller: &DeviceCert,
        app: &str,
        settles: bool,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let member = self.check_app_governance(caller, now)?;
        let id = roles::app_settings_grant_id(app);
        let change = match (settles, self.stored_grant(&id)) {
            (true, false) => Change::Grant(roles::app_settings_grant(
                &self.core.workspace,
                app,
                &member,
            )),
            (false, true) => Change::Revoke(id),
            _ => return Ok(false),
        };
        self.write_app_grant(change, key, now)
    }

    /// The change of the workspace's authority uninstalling `app` makes, as `caller`, a member the workspace lets
    /// install apps: its records grant revoked where the workspace's operations keep one
    /// ([`Self::revoke_app_records`]), and a person's consent to it as a development build, and its connection's delegation ended, in the same change,
    /// so no moment is left where its program still acts for the person who held it. Whether it
    /// changed anything.
    ///
    /// # Errors
    /// The caller may not install apps, or the workspace refused the change.
    pub fn uninstall_app_records(
        &mut self,
        caller: &DeviceCert,
        app: &str,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.check_app_governance(caller, now)?;
        let mut changes: Vec<Change> = self
            .governance()
            .member_policy()?
            .delegations()
            .filter(|delegation| delegation.app == app)
            .map(|delegation| Change::SetDelegation {
                holder: delegation.holder.clone(),
                app: delegation.app.clone(),
                connection: delegation.connection.clone(),
                live: false,
            })
            .collect();
        for id in [
            roles::app_settings_grant_id(app),
            roles::app_records_grant_id(app),
        ] {
            if self.stored_grant(&id) {
                changes.insert(0, Change::Revoke(id));
            }
        }
        // A person's consent to a development build goes with it: one who installs the same
        // build again is asked again.
        for id in self.stored_consents(app) {
            changes.insert(0, Change::Revoke(id));
        }
        if changes.is_empty() {
            return Ok(false);
        }
        self.write_app_changes(changes, key, now)
    }

    /// The consents to development builds of `app` the workspace's operations keep
    /// ([`roles::dev_build_consent_grant`]), whichever key each names.
    fn stored_consents(&self, app: &str) -> Vec<tilo_action_policy::GrantId> {
        self.core
            .workspace_doc
            .as_ref()
            .map_or_else(Vec::new, |doc| {
                crate::members::stored(doc, &self.core.workspace)
                    .grants
                    .into_iter()
                    .filter(|grant| {
                        grant.grantee.app_id() == Some(app)
                            && roles::dev_build_consent_key(grant).is_some()
                    })
                    .map(|grant| grant.id)
                    .collect()
            })
    }

    /// Whether the workspace's operations keep the grant of `app`'s own records: as they keep it,
    /// never as admission reads it.
    fn stored_app_grant(&self, app: &str) -> bool {
        self.stored_grant(&roles::app_records_grant_id(app))
    }

    /// Whether the workspace's operations keep the grant `id`.
    fn stored_grant(&self, id: &tilo_action_policy::GrantId) -> bool {
        self.core.workspace_doc.as_ref().is_some_and(|doc| {
            crate::members::stored(doc, &self.core.workspace)
                .grants
                .iter()
                .any(|grant| grant.id == *id)
        })
    }

    /// Record `change` of an app's own records grant as this device's operation.
    fn write_app_grant(
        &mut self,
        change: Change,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        self.write_app_changes(vec![change], key, now)
    }

    /// Record `changes` an install or uninstall makes as this device's operation: one change of
    /// the workspace's governance.
    fn write_app_changes(
        &mut self,
        changes: Vec<Change>,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        let mut doc = self
            .core
            .workspace_doc
            .clone()
            .ok_or("workspace governance missing")?;
        let before = doc.get_heads();
        // The change writes as the device whose operation signs it, as every governance write
        // does.
        doc.set_actor(self.workspace_actor_of(key));
        self.write_membership(
            doc,
            &before,
            key,
            now,
            Some(crate::members::MembershipOpCommand::Project { changes }),
        )
    }

    /// The person behind `caller`, when the workspace lets them install apps.
    fn check_app_governance(&self, caller: &DeviceCert, now: SystemTime) -> Result<String, String> {
        let member = self.membership(caller.device_public_key, now)?;
        member
            .policy
            .check_action(
                &member.authority(),
                governance::INSTALL_APP,
                &tilo_action_policy::Context::at_time(now),
                false,
            )
            .map_err(|refusal| refusal.to_string())?;
        Ok(person_of(&member)?.to_owned())
    }

    /// The surface the version of `app` the workspace runs names, when it runs one: what a change
    /// of the app's documents names, so it is merged rather than set aside for a version the
    /// workspace does not run.
    #[must_use]
    pub fn running_surface(&self, app: &str) -> Option<[u8; 32]> {
        self.governance().app_version(app)?.release.surface_hash()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl StatePeer {
    /// Write `row` as the version of its app in the workspace's app versions map, signed by
    /// `key`, as every build before the apps resource wrote one: what a workspace such a build
    /// made holds.
    ///
    /// # Errors
    /// The workspace has no governance yet, or refused the change.
    pub fn write_versions_map_as_before(
        &mut self,
        row: &InstalledApp,
        key: &dyn DeviceSigner,
        now: SystemTime,
    ) -> Result<bool, String> {
        use automerge::transaction::Transactable as _;
        let mut doc = self
            .core
            .workspace_doc
            .clone()
            .ok_or("workspace governance missing")?;
        let before = doc.get_heads();
        doc.set_actor(self.workspace_actor_of(key));
        let versions = super::workspace_map(&doc, APP_VERSIONS)?;
        let bytes = serde_json::to_vec(row).map_err(|error| error.to_string())?;
        doc.put(
            &versions,
            row.release.app.as_str(),
            automerge::ScalarValue::Bytes(bytes),
        )
        .map_err(|error| error.to_string())?;
        self.write_governance(doc, &before, key, now)
    }
}

/// The apps the app versions map of `doc` names, and every release it ran each with: what a
/// copy decides by before it read the apps resource, as every build before the resource did, and
/// what bringing a workspace over to the resource writes into it.
///
/// Kept while the oldest supported build is 61782b0f16a, which reads it.
pub(crate) fn apps_in_map(doc: &AutoCommit) -> WorkspaceApps {
    let Ok(Some((_, versions))) = doc.get(ROOT, APP_VERSIONS) else {
        return WorkspaceApps::default();
    };
    let heads = doc.committed_document().get_heads();
    let running: BTreeMap<String, InstalledApp> = doc
        .keys(&versions)
        .filter_map(|app| Some((app.clone(), read_version_at(doc, &versions, &app, &heads)?)))
        .collect();
    let mut ran: BTreeMap<String, Vec<AppRelease>> = BTreeMap::new();
    for change in doc.committed_document().get_changes(&[]) {
        for app in doc.keys_at(&versions, &[change.hash()]) {
            let Some(row) = read_version_at(doc, &versions, &app, &[change.hash()]) else {
                continue;
            };
            let releases = ran.entry(app).or_default();
            releases.retain(|earlier| *earlier != row.release);
            releases.push(row.release);
        }
    }
    WorkspaceApps::new(running, ran)
}

/// `policy` with the rights each app `apps` runs has because it is installed: its own records, and
/// for the system's Settings the system's settings, by the grants `recorded` keeps for it
/// ([`roles::app_records_grant`], [`roles::app_settings_grant`], written by the member who
/// installed it). Both
/// decide it: the grant stands only while the workspace runs a version of its app, so an app it
/// names pending (a default app no source offered yet) reaches nothing, and a grant its member
/// revoked stays revoked. A development build holds only what its person consented to for that
/// exact build ([`roles::dev_build_consent_grant`]), or, in a development state, what its own
/// device's builds are let hold ([`admit_dev_builds_of`]).
pub(crate) fn with_installed_apps(
    mut policy: tilo_action_policy::WorkspacePolicy,
    apps: &WorkspaceApps,
    recorded: &[tilo_action_policy::Grant],
) -> tilo_action_policy::WorkspacePolicy {
    let signers = dev_build_signers();
    let stands = |grant: &tilo_action_policy::Grant| {
        let Some(app) = grant.grantee.app_id() else {
            return false;
        };
        apps.running.get(app).is_some_and(|row| {
            row.release.pending.is_none()
                && match roles::dev_build_consent_key(grant) {
                    // A person's consent stands for the exact build it names: its id, and the
                    // key that signed it.
                    Some(key) => row.release.dev && row.release.publisher.eq_ignore_ascii_case(key),
                    // Installing a development build gives it nothing ([`admit_dev_builds_of`]).
                    None => !row.release.dev || signed_here(&row.release, app, &signers),
                }
        })
    };
    policy.grants.extend(
        recorded
            .iter()
            .filter(|grant| roles::is_install_grant(grant))
            .filter(|grant| stands(grant))
            .cloned(),
    );
    policy
}

/// The device keys whose development builds this process lets hold what installing them gave
/// ([`admit_dev_builds_of`]).
static DEV_BUILD_SIGNERS: Mutex<Vec<[u8; 32]>> = Mutex::new(Vec::new());

/// Let the development builds `device` signs hold the grants installing them gave, in every
/// workspace this process decides calls for: what a development state's daemon says of its own
/// device key, and no other process says at all. A development build any other device signed, or
/// one in a process that never said this (a release build's), holds nothing.
pub fn admit_dev_builds_of(device: [u8; 32]) {
    let mut signers = DEV_BUILD_SIGNERS.lock_recover();
    if !signers.contains(&device) {
        signers.push(device);
    }
}

fn dev_build_signers() -> Vec<[u8; 32]> {
    DEV_BUILD_SIGNERS.lock_recover().clone()
}

/// Whether the development build `release`, run as `app`, is one of `signers`': signed by one of
/// their keys, and run under the id a development build of that key runs under.
fn signed_here(release: &AppRelease, app: &str, signers: &[[u8; 32]]) -> bool {
    signers
        .iter()
        .any(|device| collab_types::dev_built_by(app, &release.publisher, device))
}

impl PeerGovernance<'_> {
    /// Every app version the workspace runs, by app id.
    #[must_use]
    pub fn app_versions(self) -> Vec<InstalledApp> {
        self.peer.apps().running.values().cloned().collect()
    }

    /// The version of `app` the workspace runs, if it chose one.
    #[must_use]
    pub fn app_version(self, app: &str) -> Option<InstalledApp> {
        self.peer.apps().running.get(app).cloned()
    }

    /// The releases of `app` the workspace ran before the one it runs now, the most recent
    /// first, each once. What going back a version goes back to.
    #[must_use]
    pub fn earlier_app_versions(self, app: &str) -> Vec<AppRelease> {
        // Keeping a version or letting it go is no other version.
        let unpinned = |mut release: AppRelease| {
            release.pinned = false;
            release
        };
        let apps = self.peer.apps();
        let current = apps
            .running
            .get(app)
            .map(|row| unpinned(row.release.clone()));
        let mut earlier: Vec<AppRelease> = Vec::new();
        for release in apps.ran(app).iter().rev().cloned().map(unpinned) {
            if Some(&release) != current.as_ref() && !earlier.contains(&release) {
                earlier.push(release);
            }
        }
        earlier
    }
}

/// The row kept under `app` as the document stood at `heads`, if it read as a valid release of
/// that app then: a row naming another app than its key is not trusted.
fn read_version_at(
    doc: &impl ReadDoc,
    versions: &automerge::ObjId,
    app: &str,
    heads: &[automerge::ChangeHash],
) -> Option<InstalledApp> {
    let (automerge::Value::Scalar(value), _) = doc.get_at(versions, app, heads).ok()?? else {
        return None;
    };
    let automerge::ScalarValue::Bytes(bytes) = value.as_ref() else {
        return None;
    };
    tilo_failure::ignored!(
        "a row that did not decode then named no version the workspace ran",
        serde_json::from_slice::<InstalledApp>(bytes)
            .ok()
            .filter(|row| row.release.app == app && row.release.validate().is_ok())
    )
}

#[cfg(test)]
mod tests {
    use super::{InstalledApp, WorkspaceApps, with_installed_apps};
    use crate::NeighbourMsg;
    use crate::state::{StatePeer, TransportOrigin};
    use crate::workspace_membership::AppRelease;
    use tilo_user_identity::RevocationList;

    /// The apps a copy read before its workspace's document arrived are the workspace's once the
    /// document does: the grant installing the app wrote stands, and the app's own change is
    /// decided by it rather than by no apps at all until an app is installed again.
    #[test]
    fn apps_read_before_the_document_are_the_workspaces_once_it_arrives() {
        let (owner_key, owner) = crate::fixture::device(1, 2);
        let (seeded, _, _, _, now) = crate::fixture::seeded();
        let workspace = seeded.workspace_id().to_owned();
        let app = "org.example.before-the-document";
        let apps = WorkspaceApps::new(
            std::collections::BTreeMap::from([(
                app.to_owned(),
                InstalledApp {
                    release: AppRelease {
                        app: app.to_owned(),
                        version: "1.0.0".to_owned(),
                        ..AppRelease::default()
                    },
                    installed_by: "ada".to_owned(),
                    installed_at_ns: 1,
                },
            )]),
            std::collections::BTreeMap::new(),
        );
        // The install the workspace keeps: the grant of the app's own records, in the document
        // whose apps a copy's open reads before the document has arrived.
        let mut foundation = seeded;
        foundation
            .grant_app_records(&owner, app, &owner_key, now)
            .expect("the owner installs the app");
        let changes = foundation.workspace_changes_since(&[]);
        let mut copy = StatePeer::new(
            &workspace,
            owner.clone(),
            foundation.certificates(),
            RevocationList::new(),
            now,
        )
        .expect("a copy of the workspace");
        assert!(
            !copy.has_governance(),
            "the copy starts without the workspace's document"
        );
        assert!(
            copy.read_apps(apps, now).is_none(),
            "there is no document yet to read the apps into"
        );
        copy.receive_from(
            TransportOrigin::ServerDelta(owner.device_public_key),
            NeighbourMsg::SyncResp { changes, workspace },
            now,
        )
        .expect("the workspace's document is taken in");
        assert!(copy.has_governance(), "the document arrived");
        let policy = copy
            .governance()
            .member_policy()
            .expect("the workspace's policy");
        assert!(
            tilo_action_policy::roles::app_keeps_its_records(
                &policy,
                app,
                &tilo_action_policy::Context::at_time(now),
            ),
            "the app the copy read before the document keeps its own records"
        );
    }

    /// A development build's records grant stands only while this process runs that device's
    /// builds: a state that never said so gives it nothing, and one that did gives it the grant
    /// installing it wrote. The record's grant is there either way; what filters it is being
    /// installed here, never a cache.
    #[test]
    fn a_development_builds_records_grant_stands_once_this_process_runs_its_device() {
        let key = [0x5e_u8; 32];
        let app = format!("org.example.notes.dev.{}", hex::encode(&key[..8]));
        let workspace = "0b7c7a52-6f7e-4a55-9a51-1c2f4b3f7e10";
        let release = AppRelease {
            app: app.clone(),
            version: "0.1.0".to_owned(),
            publisher: hex::encode(key),
            dev: true,
            ..AppRelease::default()
        };
        let apps = WorkspaceApps::new(
            std::collections::BTreeMap::from([(
                app.clone(),
                InstalledApp {
                    release,
                    installed_by: "ada".to_owned(),
                    installed_at_ns: 1,
                },
            )]),
            std::collections::BTreeMap::new(),
        );
        let grant = tilo_action_policy::roles::app_records_grant(workspace, &app, "ada");
        let policy = tilo_action_policy::WorkspacePolicy::new(workspace, "ada");
        let before = with_installed_apps(policy.clone(), &apps, std::slice::from_ref(&grant));
        assert!(
            !before.grants.iter().any(|held| held.id == grant.id),
            "a build this process does not run holds nothing"
        );
        crate::admit_dev_builds_of(key);
        let after = with_installed_apps(policy, &apps, std::slice::from_ref(&grant));
        assert!(
            after.grants.iter().any(|held| held.id == grant.id),
            "the build's records grant stands once its device is this process's"
        );
    }
}
