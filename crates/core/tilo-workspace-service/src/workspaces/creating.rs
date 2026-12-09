//! Who waits for whom while workspaces are created.

use std::collections::HashMap;
use std::sync::Arc;

use tilo_lock::MutexRecover as _;
use tokio::sync::Mutex as AsyncMutex;

use super::{HostedWorkspace, RELEASED, delete};
use tilo_peer_state::workspace_membership::AppRelease;
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::workspaces::{WorkspaceLabels, WorkspaceSummary};

/// How many workspaces are made at once: each writes and syncs its files on
/// the runtime's threads, and the rest of the host's traffic needs some free.
const CREATING_AT_ONCE: usize = 16;

/// Who waits for whom while workspaces are created: one identity at a time,
/// and [`CREATING_AT_ONCE`] workspaces in all.
pub(super) struct Creating {
    identities: std::sync::Mutex<HashMap<String, std::sync::Weak<AsyncMutex<()>>>>,
    turns: Arc<tokio::sync::Semaphore>,
    /// A test waiting for this host's next founding install, including its app roots.
    #[cfg(test)]
    pub(super) founding_done: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

impl Default for Creating {
    fn default() -> Self {
        Self {
            identities: std::sync::Mutex::default(),
            #[cfg(test)]
            founding_done: std::sync::Mutex::default(),
            turns: Arc::new(tokio::sync::Semaphore::new(CREATING_AT_ONCE)),
        }
    }
}

impl Creating {
    /// Held while the workspace `identity` is created.
    pub(super) async fn one(&self, identity: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let held = {
            let mut identities = self.identities.lock_recover();
            identities.retain(|_, held| held.strong_count() > 0);
            if let Some(held) = identities.get(identity).and_then(std::sync::Weak::upgrade) {
                held
            } else {
                let held = Arc::new(AsyncMutex::new(()));
                identities.insert(identity.to_owned(), Arc::downgrade(&held));
                held
            }
        };
        held.lock_owned().await
    }

    /// A turn to create one workspace.
    pub(super) async fn turn(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        Arc::clone(&self.turns).acquire_owned().await.ok()
    }
}

/// How a workspace made for a person goes on their list.
#[derive(Clone, Copy)]
enum Listed {
    /// With this device's address, where their other devices enter it.
    Here,
    /// By name alone, while this device places it at their server ([`super::Workspaces::list_unplaced`]).
    Unplaced,
}

impl super::Workspaces {
    /// Create a new hosted workspace named `name`.
    ///
    /// # Errors
    ///
    /// Returns why the workspace could not be created, persisted or bound.
    pub async fn create(&self, name: &str) -> Result<WorkspaceSummary, String> {
        let summary = self.create_workspace(name, None).await?;
        let person = self.device_cert().user_public_key;
        self.list_for(&person, &summary.workspace, &summary.name)
            .await;
        Ok(summary)
    }

    /// Found a workspace called `name`, under the identity `workspace` when given, on this device
    /// for its person, place it at their server and list it in their own list as kept there: what
    /// a person's device does when they make a workspace, so their other devices find it at the
    /// server. Where no server of theirs holds their own workspace yet, it is kept here alone.
    ///
    /// The make answers once the workspace is founded here: placing it at their server and
    /// listing it there go on after, so a server that is slow, away or refusing costs the person
    /// nothing of the workspace they now have ([`Self::place_after_answering`]).
    ///
    /// # Errors
    ///
    /// As [`Self::create_for`].
    pub async fn found(
        &self,
        name: &str,
        workspace: Option<&str>,
    ) -> Result<WorkspaceSummary, String> {
        let person = self.device_cert().user_public_key;
        let server = self
            .persons_server(&person)
            .await
            .map(|(server, addr)| (server.host.device_public_key, addr));
        self.found_at(name, workspace, server)
            .await
            .map(|(summary, _)| summary)
    }

    /// [`Self::found`], placing the workspace at the device `at` names, at its address: their
    /// server, or another site that keeps their workspaces. Kept here alone with none.
    ///
    /// Answers as soon as the workspace is founded and in the person's own list, where they read
    /// it on this device at once: the placement at `at` and the listing there follow, and one
    /// that does not finish is a notice the person reads ([`Self::tell_after_answering`]), never
    /// a workspace that went nowhere. A caller that must know the address the device signed for
    /// the workspace before it answers uses [`Self::found_placed`].
    ///
    /// # Errors
    ///
    /// As [`Self::found`].
    pub(super) async fn found_at(
        &self,
        name: &str,
        workspace: Option<&str>,
        at: Option<([u8; 32], iroh_base::EndpointAddr)>,
    ) -> Result<(WorkspaceSummary, Option<tilo_workspace_join::TransportHint>), String> {
        let person = self.device_cert().user_public_key;
        let Some((device, addr)) = at else {
            let summary = self.create_for(name, workspace, person).await?;
            return Ok((summary, None));
        };
        let summary = self.create_to_place(name, workspace, person).await?;
        self.place_after_answering(summary.clone(), person, device, addr);
        Ok((summary, None))
    }

    /// [`Self::found_at`] that places the workspace before it answers, and answers the address
    /// `device` signed for it where it took it: a make asked from the site it is placed at is
    /// answered there only once the site holds it, so the site finds the workspace it reads the
    /// answer of. Labelled with `labels` before it is placed, so the site takes it in labelled.
    ///
    /// # Errors
    ///
    /// As [`Self::found_at`], the labels were not written, or their server did not take the
    /// workspace in: it stays here.
    pub(super) async fn found_placed(
        &self,
        name: &str,
        workspace: Option<&str>,
        at: ([u8; 32], iroh_base::EndpointAddr),
        labels: Option<&WorkspaceLabels>,
    ) -> Result<(WorkspaceSummary, Option<tilo_workspace_join::TransportHint>), String> {
        let person = self.device_cert().user_public_key;
        let (device, addr) = at;
        let summary = self.create_to_place(name, workspace, person).await?;
        if let Some(labels) = labels.filter(|labels| !labels.is_empty()) {
            self.label(&summary.workspace, labels)
                .await
                .map_err(|error| error.to_string())?;
        }
        let placed = self.place(&summary, device, addr).await;
        // Placed or not, this device keeps it, and the person's other devices reach it here.
        self.list_for(&person, &summary.workspace, &summary.name)
            .await;
        let hint = placed?;
        if !self.list_placed(&summary, person, device, &hint).await {
            tracing::warn!(workspace = %summary.workspace, "a workspace placed for the person was not listed as kept there");
        }
        Ok((summary, Some(hint)))
    }

    /// Place `summary`'s workspace at `device`, and answer the address `device` signed for the
    /// workspace where it took it in.
    ///
    /// # Errors
    ///
    /// `device` did not take the workspace in.
    async fn place(
        &self,
        summary: &WorkspaceSummary,
        device: [u8; 32],
        addr: iroh_base::EndpointAddr,
    ) -> Result<tilo_workspace_join::TransportHint, String> {
        self.attach_server(
            &summary.workspace,
            device,
            addr,
            tilo_peer_state::CopyRole::KeyHolder,
        )
        .await
    }

    /// List `summary`'s workspace in `person`'s own list as kept at `device`, reached at `hint`:
    /// whether the list wrote. What a device of theirs that holds none of the workspace yet
    /// enters it through.
    async fn list_placed(
        &self,
        summary: &WorkspaceSummary,
        person: [u8; 32],
        device: [u8; 32],
        hint: &tilo_workspace_join::TransportHint,
    ) -> bool {
        let Ok(host_hint) = postcard::to_allocvec(hint) else {
            return false;
        };
        let kept = tilo_server_protocol::workspaces::KeptWorkspace {
            workspace: summary.workspace.clone(),
            name: summary.name.clone(),
            host_hint: hex::encode(host_hint),
        };
        self.list_kept_by(&person, device, &[kept]).await
    }

    /// Place `summary`'s workspace at `device` and list it there, once the make that founded it
    /// has answered ([`Self::found_at`]): the workspace is the person's on the device that made
    /// it either way, and a slow or absent server is no reason to hold that back.
    ///
    /// A placement or listing that does not finish is written into the person's own record as a
    /// notice they read ([`Self::tell_after_answering`]): a state of theirs, never a drop
    /// nobody hears of.
    fn place_after_answering(
        &self,
        summary: WorkspaceSummary,
        person: [u8; 32],
        device: [u8; 32],
        addr: iroh_base::EndpointAddr,
    ) {
        let workspaces = self.downgrade();
        tokio::spawn(async move {
            let Some(workspaces) = workspaces.upgrade() else {
                return;
            };
            let placed = workspaces.place(&summary, device, addr).await;
            // Placed or not, this device keeps it, and the person's other devices reach it here.
            workspaces
                .list_for(&person, &summary.workspace, &summary.name)
                .await;
            let unfinished = match placed {
                Ok(hint) => {
                    if workspaces
                        .list_placed(&summary, person, device, &hint)
                        .await
                    {
                        return;
                    }
                    AfterAnswer::NotListed
                }
                Err(why) => AfterAnswer::NotPlaced(why),
            };
            workspaces
                .tell_after_answering(&summary, person, device, &unfinished)
                .await;
        });
    }

    /// Tell `person`, in their own record, what the make of `summary`'s workspace left undone
    /// after it answered: the notice they read beside their other ones, saying where the
    /// workspace is kept now and what is missing.
    async fn tell_after_answering(
        &self,
        summary: &WorkspaceSummary,
        person: [u8; 32],
        device: [u8; 32],
        unfinished: &AfterAnswer,
    ) {
        use crate::workspaces::person_workspace::devices::{
            DEVICES, Devices, MAX_NOTICE_SHOWN_MS, SharedNotice,
        };
        let (title, body) = unfinished.words(&summary.name);
        match unfinished {
            AfterAnswer::NotPlaced(why) => {
                tracing::warn!(workspace = %summary.workspace, server = %hex::encode(device), %why, "a workspace was founded here and not placed at its server");
            }
            AfterAnswer::NotListed => {
                tracing::warn!(workspace = %summary.workspace, server = %hex::encode(device), "a workspace placed at its server was not listed there for its person");
            }
        }
        let now = i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX);
        let notice = SharedNotice {
            from: hex::encode(self.device_cert().device_public_key),
            app_id: tilo_app_id::apps::SHELL.to_owned(),
            app_name: crate::i18n::message(
                None,
                "shell-app-name",
                &tilo_history::FluentArgs::new(),
            ),
            title,
            body,
            redacted: false,
            actions: Vec::new(),
            // What the person must act on: the workspace is not where they asked for it.
            urgency: 2,
            shown_ms: now,
            until_ms: now.saturating_add(MAX_NOTICE_SHOWN_MS),
            ..SharedNotice::default()
        };
        // One notice for a workspace at one server, replaced as it is told again, never one
        // more for every try.
        let id = blake3::hash(format!("{}@{}", summary.workspace, hex::encode(device)).as_bytes())
            .to_hex()
            .to_string();
        let own = tilo_server_protocol::servers::person_workspace_id(&person);
        if let Err(error) = crate::workspaces::person_workspace::apply_on(
            self,
            &own,
            DEVICES,
            Devices::showing_notice(&id, &notice),
        )
        .await
        {
            tracing::warn!(%error, workspace = %summary.workspace, "the notice of what a make left undone did not reach the person's record");
        }
    }

    /// Create a hosted workspace named `name`, under the identity `workspace` when
    /// given: a workspace moving here keeps the workspace it is. Refused when
    /// this host holds that workspace already.
    ///
    /// A workspace made this way starts with the default apps this device's registries offer,
    /// recorded as the versions it runs. A workspace that comes here with apps of its own is
    /// created with [`Self::create_workspace_keeping_its_apps`] instead, so it keeps them.
    ///
    /// # Errors
    ///
    /// The name is not 1–80 characters, `workspace` is no UUID or held here
    /// already, or the workspace could not be written.
    pub async fn create_workspace(
        &self,
        name: &str,
        workspace: Option<&str>,
    ) -> Result<WorkspaceSummary, String> {
        // Making a workspace is a large future; whoever awaits it holds a pointer.
        Box::pin(self.make_workspace(name, workspace, None, true)).await
    }

    /// Create a hosted workspace under the identity `workspace` that keeps the apps it
    /// already has: a branch, or a workspace placed here from another device. It records no
    /// default apps, so what it runs stays what its source runs.
    ///
    /// # Errors
    ///
    /// As [`Self::create_workspace`].
    pub(super) async fn create_workspace_keeping_its_apps(
        &self,
        name: &str,
        workspace: &str,
    ) -> Result<WorkspaceSummary, String> {
        Box::pin(self.make_workspace(name, Some(workspace), None, false)).await
    }

    /// [`Self::create_workspace`] for `person`: the workspace is theirs from
    /// the step that makes it. This host founds it, hands it to them as its
    /// owner, and stays in it as one of its administrators, which every
    /// member sees and its owner may withdraw. Made for this host's own
    /// person, it stays this host's.
    ///
    /// # Errors
    ///
    /// As [`Self::create_workspace`], and when the workspace could not be
    /// handed to `person`.
    pub async fn create_for(
        &self,
        name: &str,
        workspace: Option<&str>,
        person: [u8; 32],
    ) -> Result<WorkspaceSummary, String> {
        Box::pin(self.make_workspace(name, workspace, Some((person, Listed::Here)), true)).await
    }

    /// [`Self::create_for`] for a workspace this device places at the person's server next: it
    /// is listed by name alone until the placement settles ([`Self::list_unplaced`]). Governance
    /// orders the server's entry: it takes the workspace in from the hand-over, never by joining
    /// it here first, which would sign it in twice.
    async fn create_to_place(
        &self,
        name: &str,
        workspace: Option<&str>,
        person: [u8; 32],
    ) -> Result<WorkspaceSummary, String> {
        Box::pin(self.make_workspace(name, workspace, Some((person, Listed::Unplaced)), true)).await
    }

    async fn make_workspace(
        &self,
        name: &str,
        workspace: Option<&str>,
        person: Option<([u8; 32], Listed)>,
        seed_defaults: bool,
    ) -> Result<WorkspaceSummary, String> {
        // A device confined to one workspace makes none: it would hold the new one's keys.
        super::member::holds_copies(&self.signing_device().cert)?;
        if self.stopped() {
            return Err(
                "this device's workspace service has stopped; its next part holds it".to_owned(),
            );
        }
        // A workspace placed under an identity waits for another placing the
        // same one, so two devices placing it at once create it once. Others
        // are made side by side, a few at a time: making one writes and syncs
        // its files on this runtime's threads, which every other request needs
        // too.
        let _same = match workspace {
            Some(workspace) => Some(self.inner.creating.one(workspace).await),
            None => None,
        };
        let _turn = self.inner.creating.turn().await;
        self.refuse_a_workspace_no_device_holds(workspace).await?;
        let device = self.device_keys();
        // The apps this workspace starts with, as `workspace/apps#install` would record them.
        // Made here so the lookup runs once, on the device that makes the workspace.
        // The registries come first: the default apps are the releases they offer.
        let (registries, defaults) = if seed_defaults {
            let registries = self.founding_registries();
            let defaults = super::default_apps::on_this_device_awaited(&registries).await;
            (super::default_apps::registry_rows(&registries), defaults)
        } else {
            (Vec::new(), Vec::new())
        };
        let workspace = match workspace {
            Some(workspace) => HostedWorkspace::create_in(
                &self.inner.dir,
                workspace,
                name,
                (&self.inner.host.cert, &self.inner.host.key),
                device.as_ref(),
                (&registries, &defaults),
                tilo_clock::wall(),
            )?,
            None => HostedWorkspace::create(
                &self.inner.dir,
                name,
                &self.inner.host.cert,
                &self.inner.host.key,
                device.as_ref(),
                (&registries, &defaults),
                tilo_clock::wall(),
            )?,
        };
        self.bind(&workspace).await?;
        let summary = self.people(&workspace);
        let reading = workspace.reading();
        let workspace = Arc::new(AsyncMutex::new(workspace));
        self.inner
            .readings
            .hold(&summary.workspace, &workspace, reading);
        // Opened before it is held: a call admitted in the moment between holding it and the
        // settle below signs for a workspace this host serves.
        tilo_invocation_journal::opened(&summary.workspace);
        self.keep_held(&summary.workspace, &workspace).await;
        let mut hosted = workspace.lock().await;
        self.settle(&mut hosted).await?;
        self.name_own_host(&mut hosted).await?;
        if let Some((person, _)) = person {
            self.give_ownership(&mut hosted, person, None).await?;
        }
        self.serve_direct(&hosted)?;
        // Everything this create made is written through before it answers as done: the next
        // part opens the store as this one leaves it, whatever moment this one ends at.
        hosted.keep_followed()?;
        drop(hosted);
        self.write_founding_apps(&summary.workspace, defaults);
        self.keep_reading(&workspace).await;
        tracing::info!(workspace = %summary.workspace, workspace_id = %summary.workspace_id, "hosted workspace created");
        // The person's list names the workspace they now have, where this device holds their own
        // list: a daemon that makes one for them writes it without a desktop session.
        match person {
            // A list this device can never write, or was not let in to write in time, ends the
            // make in those words: the workspace stays made here, and the person reads why their
            // list does not name it rather than waiting on it.
            Some((person, Listed::Here)) => {
                self.listed_for(&person, &summary.workspace, &summary.name)
                    .await?;
            }
            Some((person, Listed::Unplaced)) => {
                self.list_unplaced(&person, &summary.workspace, &summary.name)
                    .await;
            }
            None => {}
        }
        Ok(summary)
    }

    /// Write the apps a new workspace starts with into its store, by the founder who installed
    /// them, each as the install the workspace's app list records, in the order it runs them: a
    /// founding is an install. An app the workspace names while no source offers a version keeps
    /// its record naming none, as an app installed pending does. Each record is sealed under the
    /// workspace's keys, and under a loaded disk that takes longer than everything else a make
    /// does, so the make answers with the workspace that runs them and this write lands when the
    /// keys are here. The store's own history of each record is the version history every device
    /// reads.
    fn write_founding_apps(&self, workspace: &str, defaults: Vec<AppRelease>) {
        if defaults.is_empty() {
            return;
        }
        let workspaces = self.clone();
        let workspace = workspace.to_owned();
        let founder = self.signing_device();
        let installed_by = hex::encode(founder.cert.user_public_key);
        let installed_at_ns = tilo_clock::unix_now_ns();
        #[cfg(test)]
        let done = self.inner.creating.founding_done.lock_recover().take();
        tokio::spawn(async move {
            let records = defaults
                .into_iter()
                .map(|release| {
                    let app = release.app.clone();
                    let installed = tilo_peer_state::InstalledApp {
                        release,
                        installed_by: installed_by.clone(),
                        installed_at_ns,
                    };
                    (app, Some(installed))
                })
                .collect();
            if let Err(error) = workspaces
                .write_app_records(&workspace, records, true)
                .await
            {
                tracing::error!(%workspace, %error, "the apps the workspace starts with were not written to its store");
                return;
            }
            // Each app the workspace runs has its root from this founding install on, as it has
            // from an install a member makes.
            workspaces.root_brought_over(&workspace).await;
            #[cfg(test)]
            if let Some(done) = done {
                let _ = done.send(());
            }
        });
    }

    /// Refuse a workspace `workspace` names that this host already holds, has released, has
    /// deleted, or serves.
    async fn refuse_a_workspace_no_device_holds(
        &self,
        workspace: Option<&str>,
    ) -> Result<(), String> {
        if let Some(workspace) = workspace
            && (self.inner.workspaces.contains_key(workspace)
                || self.inner.hibernated.contains_key(workspace))
        {
            return Err("this host has that workspace already".into());
        }
        // A workspace whose record did not read as this host opened is not absent: its files are
        // there, and making it here would write a fresh record over them.
        if let Some(workspace) = workspace
            && let Some(closed) = self.closed_workspace(workspace)
        {
            return Err(Self::did_not_open(workspace, &closed.reason));
        }
        if let Some(workspace) = workspace
            && self
                .inner
                .dir
                .join(workspace)
                .with_extension(RELEASED)
                .exists()
        {
            return Err("this host released that workspace; its files stay here".into());
        }
        if let Some(workspace) = workspace
            && self
                .inner
                .dir
                .join(workspace)
                .with_extension(delete::DELETED)
                .exists()
        {
            return Err("that workspace was deleted here".into());
        }
        // A workspace this host serves already is the one it serves: founding
        // it here as well would fork it.
        if let Some(workspace_id) = workspace.and_then(WorkspaceId::parse) {
            let bound = self
                .inner
                .host
                .workspaces
                .lock()
                .await
                .get(&workspace_id)
                .cloned();
            if let Some(bound) = bound
                && bound.lock().await.workspace_authority.is_some()
            {
                return Err("this host has that workspace already".into());
            }
        }
        Ok(())
    }
}

/// What a make that answered did not finish afterwards: placing its workspace at the person's
/// server, or telling their list where it is.
enum AfterAnswer {
    /// The server did not take the workspace in: it stays on the device that made it.
    NotPlaced(String),
    /// The server has it, and the person's list does not say where: their other devices will
    /// not find it there.
    NotListed,
}

impl AfterAnswer {
    /// The title and the body the person reads of it, `name` being the workspace's.
    fn words(&self, name: &str) -> (String, String) {
        let mut args = tilo_history::FluentArgs::new();
        args.set("name", name.to_owned());
        match self {
            Self::NotPlaced(why) => {
                args.set("why", why.clone());
                (
                    crate::i18n::message(None, "workspace-not-placed-title", &args),
                    crate::i18n::message(None, "workspace-not-placed-body", &args),
                )
            }
            Self::NotListed => (
                crate::i18n::message(None, "workspace-not-listed-title", &args),
                crate::i18n::message(None, "workspace-not-listed-body", &args),
            ),
        }
    }
}
