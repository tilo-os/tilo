//! The workspace backups this device runs, with no window open: every so often it reads the
//! backup plans of the workspaces its person owns and does the work due
//! ([`tilo_workspace_service::workspaces::backups::Runner`]), an always-on server first and any
//! other device of the owner once none took it.
//!
//! A plan keeps its backup in one of the workspace's connected storage accounts, opened here as
//! Files opens them ([`tilo_fs::cloud::providers`]), with the sign-in the daemon's accounts
//! provider releases to its person's own code on this computer. Each piece of work is a job of
//! this device ([`super::jobs::DeviceJobs`]), and a failure is told to the person as a notice on
//! their devices.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};
use tilo_actions::remote::{Caller, InvokeRequest, RemoteActionTarget};
use tilo_fs::cloud::account_source::{AccountSource as _, Ask, Asked, SessionAccounts};
use tilo_fs::cloud::providers;
use tilo_server_protocol::servers::person_workspace_id;
use tilo_workspace_backup::StoreError;
use tilo_workspace_backup::disk::remote as disk;
use tilo_workspace_service::workspaces::backups::{PLANS, Place, Places, Plan, Runner, Store};
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::person_workspace::devices::{
    DEVICES, Devices, MAX_NOTICE_SHOWN_MS, SharedNotice,
};
use tilo_workspace_service::workspaces::providers::Providers;

use super::jobs::{DeviceJobs, ProcessKey};
use super::workspaces::ServiceWorkspaces;

/// How often the device looks for backup work: a schedule's slot is taken within this, and a
/// person's "back up now" too.
const EVERY: Duration = Duration::from_secs(15);

/// Run the backup plans of the workspaces this device's person owns, from now on.
pub(super) fn start(workspaces: &Arc<ServiceWorkspaces>, jobs: &Arc<DeviceJobs>) {
    let copies = workspaces.copies().clone();
    let person = copies.device_cert().user_public_key;
    let places = Arc::new(DevicePlaces {
        ask: Arc::new(OwnCode {
            providers: copies.providers(),
            person: hex::encode(person),
        }),
        jobs: Arc::clone(jobs),
        copies: copies.clone(),
        person,
    });
    let runner = Runner::new(copies, places);
    // On the part's runtime, which ends with the part: the runner holds the part's workspaces
    // and jobs, and a loop on the process's runtime would keep them, and the endpoint the
    // workspaces sync over, past the part's end.
    tilo_rt::part().handle().spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            for ((workspace, plan), ran) in runner.tick(tilo_clock::unix_now_ms_i64()).await {
                tracing::info!(%workspace, %plan, ?ran, "a backup plan's work");
            }
        }
    });
}

/// The daemon's own providers, asked as its person's own code on this computer: what Files' mount
/// asks over the daemon's socket, asked here in process.
struct OwnCode {
    providers: Providers,
    person: String,
}

impl Ask for OwnCode {
    fn invoke(
        &self,
        workspace: Option<&str>,
        target: RemoteActionTarget,
        arguments: Map<String, Value>,
    ) -> Result<Value, Asked> {
        let caller = Caller::own_person(self.person.clone());
        let caller = match workspace {
            Some(workspace) => caller.in_workspace(workspace),
            None => caller,
        };
        let pending = self
            .providers
            .invoke(&caller, InvokeRequest::plain(target, arguments))
            .ok_or_else(|| Asked::Offline("nothing on this device answers it now".to_owned()))?;
        tilo_fs::cloud::account_source::answer(pending)
    }
}

/// The storage accounts the plans name, opened on this device, and where it tells what the work
/// did.
struct DevicePlaces {
    ask: Arc<OwnCode>,
    jobs: Arc<DeviceJobs>,
    copies: tilo_workspace_service::workspaces::Workspaces,
    person: [u8; 32],
}

impl Places for DevicePlaces {
    fn open(&self, workspace: &str, place: &Place) -> Result<Arc<dyn Store>, String> {
        let which = match place {
            Place::Account(account) => return self.account(account),
            Place::Drive(uuid) => disk::Which::Drive { uuid: uuid.clone() },
            Place::Folder { path, .. } => disk::Which::Folder { path: path.clone() },
        };
        let _ = workspace;
        Ok(Arc::new(self.disk(which)))
    }

    fn moved(&self, workspace: &str, job: &str, record: Value) {
        self.told_moved(workspace, job, record);
    }

    fn failed(&self, workspace: &str, plan: &Plan, why: &str) {
        self.told_failed(workspace, plan, why);
    }
}

impl DevicePlaces {
    /// The connected storage account `account`, opened as Files opens it.
    fn account(&self, account: &str) -> Result<Arc<dyn Store>, String> {
        let accounts = SessionAccounts::over(Arc::clone(&self.ask) as Arc<dyn Ask>);
        let found = accounts
            .accounts()
            .into_iter()
            .find(|held| held.id.as_str() == account)
            .ok_or_else(|| crate::i18n::t("backups-place-gone"))?;
        let spec = providers::source_spec(&found).ok_or_else(|| {
            crate::i18n::t_args(
                "backups-place-no-files",
                &[("account", found.display_name.as_str().into())],
            )
        })?;
        let source = providers::open(&spec, accounts.credential(&found)).map_err(|error| {
            crate::i18n::t_args(
                "backups-place-unreachable",
                &[
                    ("account", found.display_name.as_str().into()),
                    ("why", error.to_string().as_str().into()),
                ],
            )
        })?;
        Ok(Arc::new(tilo_fs::cloud::backup_store::AccountStore(source)))
    }

    /// The disk `which`, asked one step at a time of the person's session, which reads and
    /// writes their files and drives as this daemon's account does not.
    fn disk(&self, which: disk::Which) -> disk::Asked {
        let ask = Arc::clone(&self.ask);
        disk::Asked::new(Arc::new(move |step: disk::Ask| {
            let target = RemoteActionTarget {
                provider: disk::PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(disk::RESOURCE, disk::ACTION),
            };
            let unsaid = |error: serde_json::Error| StoreError::Refused(error.to_string());
            let mut arguments = Map::new();
            arguments.insert(
                "disk".to_owned(),
                serde_json::to_value(&which).map_err(unsaid)?,
            );
            arguments.insert(
                "ask".to_owned(),
                serde_json::to_value(&step).map_err(unsaid)?,
            );
            let answered = ask
                .invoke(None, target, arguments)
                .map_err(|why| match why {
                    // No session of the person's answers on this computer: none is signed in.
                    Asked::Offline(_) => {
                        StoreError::Unanswered(crate::i18n::t("backups-disk-no-session"))
                    }
                    Asked::Refused(why) => StoreError::Refused(why),
                })?;
            serde_json::from_value(answered).map_err(unsaid)
        }))
    }

    fn told_moved(&self, workspace: &str, job: &str, record: Value) {
        let process = ProcessKey {
            workspace: workspace.to_owned(),
            app: PLANS.0.to_owned(),
            generation: 0,
        };
        self.jobs
            .moved_for(&process, (workspace, PLANS.0), job, record);
    }

    fn told_failed(&self, workspace: &str, plan: &Plan, why: &str) {
        let copies = self.copies.clone();
        let person = self.person;
        let from = hex::encode(copies.device_cert().device_public_key);
        let id = {
            let mut hasher = blake3::Hasher::new();
            hasher.update(b"tilo-backup-failed-v1\0");
            hasher.update(workspace.as_bytes());
            hasher.update(&[0]);
            hasher.update(plan.name.as_bytes());
            hasher.finalize().to_hex().to_string()
        };
        let now = tilo_clock::unix_now_ms_i64();
        let notice = SharedNotice {
            from,
            app_id: tilo_app_id::apps::BACKUPS.to_owned(),
            app_name: crate::i18n::t("backups-app-name"),
            title: crate::i18n::t_args(
                "backups-failed-title",
                &[("plan", plan.name.as_str().into())],
            ),
            body: why.to_owned(),
            redacted: false,
            actions: Vec::new(),
            urgency: 1,
            shown_ms: now,
            until_ms: now.saturating_add(MAX_NOTICE_SHOWN_MS),
            ..SharedNotice::default()
        };
        tilo_rt::app().spawn(async move {
            if let Err(error) = person_workspace::apply_on(
                &copies,
                &person_workspace_id(&person),
                DEVICES,
                Devices::showing_notice(&id, &notice),
            )
            .await
            {
                tracing::warn!(%error, "a backup's failure was not told to its person");
            }
        });
    }
}
