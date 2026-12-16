//! A workspace's first history: the seed it starts from, and the record that
//! keeps it here.
//!
//! Every workspace is founded once, by the device that makes it, and names that
//! device as its founder. Every other device takes part through enrolment.
//! The person's own Servers workspace is no exception: its id follows from
//! their root so their devices find it, but only one device founds it. A
//! device that founds it again founds another history under the same id, and
//! a host that holds the first one refuses it.

use std::path::Path;

use ed25519_dalek::SigningKey;
use tilo_peer_state::workspace_membership::{AppRelease, WorkspaceMembershipCommand};
use tilo_peer_state::{PackageRegistry, StatePeer};
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::{DeviceCert, RevocationList};
use web_time::SystemTime;

use super::{
    DOCUMENT_VERSION, DeviceKeys, HostedWorkspace, WorkspaceDocumentEntry, collaboration,
    peer_parts, select_exact_admission,
};

impl HostedWorkspace {
    pub(super) fn create(
        dir: &Path,
        name: &str,
        authority: &DeviceCert,
        key: &SigningKey,
        device: Option<&DeviceKeys>,
        starts: Starts<'_>,
        now: SystemTime,
    ) -> Result<Self, String> {
        Self::create_in(
            dir,
            &uuid::Uuid::new_v4().to_string(),
            name,
            (authority, key),
            device,
            starts,
            now,
        )
    }

    /// A new hosted workspace under the identity `workspace`: a fresh one, or the
    /// workspace a workspace already is when it moves here from the device that
    /// made it (a workspace is its workspace, and keeps it when its governance
    /// moves). `starts` names the registries it fetches apps from, recorded as
    /// `workspace/registries#registry.add` records one, and then the versions it
    /// starts running, as `workspace/apps#install` records one; a workspace
    /// moving here is given neither, and keeps the registries and apps it has.
    pub(super) fn create_in(
        dir: &Path,
        workspace: &str,
        name: &str,
        (authority, key): (&DeviceCert, &SigningKey),
        device: Option<&DeviceKeys>,
        starts: Starts<'_>,
        now: SystemTime,
    ) -> Result<Self, String> {
        let name = tilo_peer_state::workspace_membership::valid_founding_name(name)?;
        // A workspace is founded by a device, which signs its founding and seals its records.
        // A host with no device of its own writes no record and founds nothing.
        let Some(device) = device else {
            return Err(
                tilo_server_protocol::workspaces::AdminRefusal::NoDeviceToFound.to_reason(),
            );
        };
        let workspace = uuid::Uuid::parse_str(workspace)
            .map_err(|_| "a workspace is a UUID".to_owned())?
            .hyphenated()
            .to_string();
        if dir.join(format!("{workspace}.workspace")).exists() {
            return Err("this host has that workspace already".into());
        }
        let roster = vec![authority.clone()];
        let mut peer = StatePeer::new(
            &workspace,
            authority.clone(),
            roster.clone(),
            RevocationList::new(),
            now,
        )?;
        select_exact_admission(&mut peer)?;
        let mut seed =
            tilo_peer_state::workspace_seed(&workspace, (authority, key), &roster, name, now)?;
        // The workspace's records are sealed channels this device opens on
        // first use: a seed record would go out in the clear before its
        // channel exists, and every member who joins after the channel
        // opened refuses that cleartext. The shared desktop starts with
        // the first layout written to it, sealed.
        seed.documents.clear();
        peer.install_seed(seed, std::sync::Arc::new((*key).clone()), now)?;
        let (registries, defaults) = starts;
        record_registries(&mut peer, authority, key, registries, now)?;
        record_defaults(&mut peer, authority, key, defaults, now)?;
        // The founding is the founding device's own change, carried as it signed it.
        let founding = peer.workspace_message();
        let path = dir.join(format!("{workspace}.workspace"));
        let mut parts = peer_parts::PeerParts::open(&path)?;
        let record = WorkspaceDocumentEntry {
            version: DOCUMENT_VERSION,
            workspace_id: WorkspaceId::parse(&workspace)
                .ok_or_else(|| "a workspace is named by its id".to_string())?,
            workspace: workspace.clone(),
            owner: authority.clone(),
            peer: parts.stage(&peer)?,
            collaboration: collaboration::CollaborationState::default(),
        };
        let mut this = Self::assemble(record, peer, path, parts, Some(device))?;
        this.unsent.push(founding);
        this.write_whole()?;
        Ok(this)
    }
}

/// What a new workspace starts with: the registries it fetches apps from, and the app releases
/// it runs, the releases those registries offer.
pub(super) type Starts<'a> = (&'a [PackageRegistry], &'a [AppRelease]);

/// Record each of `registries` as one the new workspace fetches apps from, as the
/// `workspace/registries#registry.add` action records one, authored by the founder.
fn record_registries(
    peer: &mut StatePeer,
    authority: &DeviceCert,
    key: &SigningKey,
    registries: &[PackageRegistry],
    now: SystemTime,
) -> Result<(), String> {
    for registry in registries {
        let command = WorkspaceMembershipCommand::AddRegistry(registry.clone());
        peer.workspace_mut()
            .apply_workspace_membership_command(authority, &command, key, now)
            .map_err(|error| {
                format!(
                    "the registry {} could not be recorded: {error}",
                    registry.name
                )
            })?;
    }
    Ok(())
}

/// Record each of `defaults` as a version the new workspace runs, as the `workspace/apps#install`
/// action records one: the same release validation, the same grant check, and the same authorship
/// — the founder, whose device made the workspace and signs for it. The apps themselves are not
/// kept here: their records are written into the workspace's store through its own signed write
/// path ([`super::Workspaces::write_app_records`]), and every device reads them from there.
fn record_defaults(
    peer: &mut StatePeer,
    authority: &DeviceCert,
    key: &SigningKey,
    defaults: &[AppRelease],
    now: SystemTime,
) -> Result<(), String> {
    for release in defaults {
        let refused = |error: String| {
            format!(
                "the default app {} could not be recorded: {error}",
                release.app
            )
        };
        WorkspaceMembershipCommand::InstallApp(release.clone())
            .validate()
            .map_err(refused)?;
        // An app the workspace runs keeps its own records in it. One it names but runs no
        // version of yet keeps none: it is installed first.
        // The Settings the system ships changes the system's settings too.
        if release.pending.is_none() {
            let defaults = super::installed_apps::held_defaults(release).map_err(refused)?;
            defaults
                .apply_network(peer, authority, &release.app, key, now)
                .map_err(refused)?;
            peer.grant_installed_app(authority, &release.app, defaults.settings, key, now)
                .map_err(refused)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use crate::workspaces::fixtures::{self, hosting_device};
    use crate::workspaces::{MemberDevice, Workspaces};
    use tilo_peer_state::InstalledApp;

    use super::*;

    /// A release as `create_in` records one, with a distinct surface and package per app.
    fn release(app: &str) -> AppRelease {
        AppRelease {
            app: app.into(),
            version: "1.0.0".into(),
            surface: hex::encode(blake3::hash(app.as_bytes()).as_bytes()),
            package: hex::encode(blake3::hash(format!("{app}:package").as_bytes()).as_bytes()),
            publisher: hex::encode(blake3::hash(b"publisher").as_bytes()),
            payload: tilo_peer_state::workspace_membership::AppPayload::Tapp,
            ..AppRelease::default()
        }
    }

    /// A host whose device is the service's member device, as a daemon's is, and the `Team`
    /// workspace it founds, once the apps the founding writes into its store are there.
    async fn founded_team(
        dir: &std::path::Path,
    ) -> (fixtures::TestHost, Workspaces, String, DeviceCert) {
        let (key, cert) = hosting_device();
        let server = fixtures::test_host(dir, &key, &cert).await;
        let workspaces = server.workspaces().clone();
        workspaces.set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key),
        }));
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let waited = tokio::time::timeout(Duration::from_secs(20), async {
            while workspaces
                .app_versions(&workspace)
                .await
                .map_or(true, |versions| versions.is_empty())
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(
            waited.is_ok(),
            "the apps it starts with are in its store: {:?}",
            workspaces.app_versions(&workspace).await
        );
        (server, workspaces, workspace, cert)
    }

    /// A founded workspace writes the apps it starts with into its store as its founder's
    /// installs, and every device reads them there.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_workspace_records_the_apps_it_starts_with_as_its_founders() {
        let dir = tempfile::tempdir().unwrap();
        let (server, workspaces, workspace, cert) = founded_team(dir.path()).await;
        let founding = workspaces.app_versions(&workspace).await.unwrap();
        assert!(
            !founding.is_empty(),
            "the founding writes the apps it starts with into its store"
        );
        let founder = hex::encode(cert.user_public_key);
        for installed in &founding {
            assert_eq!(
                installed.installed_by, founder,
                "the founder installed {}",
                installed.release.app
            );
        }
        server.shutdown().await;
    }

    /// The workspace its members open apps in grants the apps it runs their own records, as its
    /// store's install records them; an app it does not run keeps none.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_workspace_its_members_open_apps_in_runs_the_apps_it_installs() {
        const APP: &str = "test.founded-open";
        let declared = tilo_surface_compile::compile(
            "[[resources]]\nkind = \"test.founded-open.Kept\"\nlabel = \"Kept\"\nversion = 1\nfields = [{ path = \"title\", type = \"text\" }]\n\n[[resources.verbs]]\nid = \"keep\"\nkind = \"undoable\"\nlabel = \"Keep\"\n",
        )
        .expect("a package's declaration");
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = fixtures::test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        workspaces.set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key.clone()),
        }));
        workspaces.declare_package_surface(APP, declared.as_bytes());
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let grants = |workspaces: &Workspaces, workspace: String| {
            let workspaces = workspaces.clone();
            async move {
                let state = workspaces.workspace(&workspace).await.unwrap();
                let hosted = state.lock().await;
                crate::workspaces::describe(
                    WorkspaceId::parse(&workspace).unwrap(),
                    "Team",
                    &hosted.peer(),
                )
                .unwrap()
                .policy
                .grants
            }
        };
        // An app it does not run keeps nothing there.
        assert!(
            !grants(&workspaces, workspace.clone())
                .await
                .iter()
                .any(|grant| grant.id
                    == tilo_action_policy::roles::app_records_grant_id("test.never-installed"))
        );
        fixtures::install_app(&workspaces, &workspace, APP)
            .await
            .expect("the person installs the app");
        assert!(
            grants(&workspaces, workspace.clone())
                .await
                .iter()
                .any(|grant| grant.id == tilo_action_policy::roles::app_records_grant_id(APP)),
            "an app the workspace runs keeps its own records there"
        );
        server.shutdown().await;
    }

    /// A development build is an untrusted package: installing it hands it no records of its
    /// own, so the grant its install records is withheld and the workspace lets it change none.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_development_build_installed_keeps_no_records_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let release = fixtures::dev_release("test.founded", &cert.device_public_key);
        let app = release.app.clone();
        let server = fixtures::test_host(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        workspaces.set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key),
        }));
        let workspace = workspaces.create("Team").await.unwrap().workspace;
        let installed_by = hex::encode(cert.user_public_key);
        // Its install records the grant an ordinary install gives, and the record of the build
        // the workspace runs.
        fixtures::commit_member_change(
            &workspaces,
            &workspace,
            tilo_action_policy::Change::Grant(tilo_action_policy::roles::app_records_grant(
                &workspace,
                &app,
                &installed_by,
            )),
        )
        .await
        .expect("the install records the grant it names");
        let installed = InstalledApp {
            release,
            installed_by,
            installed_at_ns: 1,
        };
        workspaces
            .write_app_records(&workspace, vec![(app.clone(), Some(installed))], false)
            .await
            .expect("the development build is installed");
        let state = workspaces.workspace(&workspace).await.unwrap();
        let policy = {
            let hosted = state.lock().await;
            crate::workspaces::describe(
                WorkspaceId::parse(&workspace).unwrap(),
                "Team",
                &hosted.peer(),
            )
            .unwrap()
            .policy
        };
        assert!(
            !policy
                .grants
                .iter()
                .any(|grant| grant.id == tilo_action_policy::roles::app_records_grant_id(&app)),
            "a development build's install gives it no records of its own"
        );
        assert!(
            !tilo_action_policy::roles::app_keeps_its_records(
                &policy,
                &app,
                &tilo_action_policy::Context::at_time(tilo_clock::wall()),
            ),
            "a write of its own records is refused, as the rule says"
        );
        server.shutdown().await;
    }

    #[test]
    fn a_new_workspace_records_the_registries_it_fetches_apps_from_as_its_founders() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let registries = vec![PackageRegistry {
            name: "Tilo main".into(),
            base_url: "https://apps.tilo.so".into(),
            owner_pubkey_hex: hex::encode([7u8; 32]),
            enabled: true,
            channel: "stable".into(),
        }];
        let defaults = vec![release("so.tilo.files")];
        let workspace = HostedWorkspace::create(
            dir.path(),
            "Team",
            &cert,
            &key,
            Some(&crate::workspaces::fixtures::founding_device()),
            (&registries, &defaults),
            SystemTime::now(),
        )
        .unwrap();
        assert_eq!(
            workspace.peer().governance().package_registries(),
            registries
        );
    }

    /// The versions a workspace ran before read from the store's history of its app's record,
    /// most recent first, each once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_versions_a_workspace_ran_before_read_from_its_history_most_recent_first() {
        let dir = tempfile::tempdir().unwrap();
        let (server, workspaces, workspace, cert) = founded_team(dir.path()).await;
        let version = |number: &str| AppRelease {
            version: number.into(),
            package: hex::encode(blake3::hash(number.as_bytes()).as_bytes()),
            ..release("so.tilo.files")
        };
        // Each recorded in turn replaces the one before, as an update does.
        let ran = vec![
            version("1.0.0"),
            version("1.1.0"),
            version("1.0.0"),
            version("2.0.0"),
        ];
        let installed_by = hex::encode(cert.user_public_key);
        for (at, release) in ran.into_iter().enumerate() {
            let installed = InstalledApp {
                release,
                installed_by: installed_by.clone(),
                installed_at_ns: u64::try_from(at).unwrap_or_default(),
            };
            workspaces
                .write_app_records(
                    &workspace,
                    vec![("so.tilo.files".to_owned(), Some(installed))],
                    false,
                )
                .await
                .unwrap();
        }
        let running = workspaces.app_versions(&workspace).await.unwrap();
        let app = running
            .iter()
            .find(|installed| installed.release.app == "so.tilo.files")
            .expect("the workspace runs the app");
        assert_eq!(app.release.version, "2.0.0");
        assert_eq!(
            workspaces
                .earlier_app_versions_of(&workspace, "so.tilo.files")
                .await
                .unwrap(),
            vec![version("1.0.0"), version("1.1.0")],
            "the most recent first, each once, never the version it runs"
        );
        assert!(
            workspaces
                .earlier_app_versions_of(&workspace, "so.tilo.writer")
                .await
                .unwrap()
                .is_empty()
        );
        server.shutdown().await;
    }

    #[test]
    fn a_workspace_that_keeps_the_apps_it_has_records_no_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let workspace = HostedWorkspace::create(
            dir.path(),
            "Placed",
            &cert,
            &key,
            Some(&crate::workspaces::fixtures::founding_device()),
            (&[], &[]),
            SystemTime::now(),
        )
        .unwrap();
        assert!(workspace.peer().governance().app_versions().is_empty());
    }

    #[test]
    fn a_default_the_install_action_would_refuse_fails_the_creation() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let mut malformed = release("so.tilo.broken");
        malformed.surface = "not a hash".into();
        let made = HostedWorkspace::create(
            dir.path(),
            "Team",
            &cert,
            &key,
            Some(&crate::workspaces::fixtures::founding_device()),
            (&[], &[malformed]),
            SystemTime::now(),
        );
        assert!(
            made.is_err(),
            "an app release the action refuses is refused"
        );
    }
}
