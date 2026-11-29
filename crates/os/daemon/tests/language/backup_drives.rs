//! A backup kept on a drive runs where the drive is plugged in: the daemon asks the person's
//! session, over the link it hands the shell, each step on the drive, and a plan whose drive no
//! session reaches says why it did not run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "in a test these are the assertion, not a hazard"
)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use runtime_collab::ShellClient;
use tilo_actions::remote::{CataloguePage, CatalogueRow, InvokeArgument, TestProvider};
use tilo_actions::{ActionAddress, ActionOutput};
use tilo_resource::Id;
use tilo_workspace_backup::StoreError;
use tilo_workspace_backup::disk::Disk;
use tilo_workspace_backup::disk::remote::{self, Ask, Steps, Which};
use tilo_workspace_service::workspaces::backups::{BackupPlans, PLANS, Plan, PlanSettings};
use tilo_workspace_service::workspaces::person_workspace;

use crate::language::host;

const PLAN: &str = "nightly";
const DRIVE: &str = "4C3A-91F2";

/// What the session's backup disks offer: one step on a disk.
fn offered() -> CataloguePage {
    let row = CatalogueRow::for_action(
        remote::PROVIDER,
        "so.tilo.shell",
        tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: ActionAddress::new(remote::RESOURCE, remote::ACTION),
            resource_kind: remote::RESOURCE.into(),
            resource_label: "Backup disks".into(),
            action_label: "Step".into(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::default(),
            kind: tilo_actions::OperationKind::Effect,
            contract: tilo_actions::ActionContract::default(),
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        },
    );
    CataloguePage::from_rows(
        "1".into(),
        vec![row],
        &tilo_actions::remote::CatalogueQuery::default(),
    )
}

/// The person's session as it answers the device's steps on their drives: the drive `DRIVE`
/// where `plugged` says it is mounted, and no other.
fn session_drives(plugged: Arc<Mutex<Option<PathBuf>>>) -> Arc<TestProvider> {
    let steps = Arc::new(Steps::new());
    let page = offered();
    Arc::new(
        TestProvider::new()
            .with_catalogue(move |_, _| Ok(page.clone()))
            .completing(move |request| {
                let InvokeArgument::Json(arguments) = &request.argument else {
                    panic!("a step takes typed arguments: {request:?}");
                };
                let which: Which =
                    serde_json::from_value(arguments.get("disk").cloned().unwrap()).unwrap();
                let ask: Ask =
                    serde_json::from_value(arguments.get("ask").cloned().unwrap()).unwrap();
                let mounted = plugged.lock().unwrap().clone();
                let answer = match (which, mounted) {
                    (Which::Drive { uuid }, Some(root)) if uuid == DRIVE => {
                        steps.answer(&Disk::new(root).unwrap(), ask)
                    }
                    _ => remote::failed(&StoreError::Unplugged),
                };
                ActionOutput {
                    value: Some(serde_json::to_value(answer).unwrap()),
                    ..ActionOutput::default()
                }
            }),
    )
}

/// The shell's end of a link the daemon made, as the shell it starts holds it.
fn shell_of(host: &host::Host) -> ShellClient {
    let link = host.daemon().shell_link().unwrap();
    link.set_nonblocking(true).unwrap();
    ShellClient::open(tokio::net::UnixStream::from_std(link).unwrap()).0
}

/// The plan, as the workspace holds it now.
async fn plan(host: &host::Host) -> Plan {
    let daemon = host.daemon();
    person_workspace::read_on::<BackupPlans>(daemon.workspaces(), host.workspace(), PLANS)
        .await
        .unwrap()
        .plans
        .get(&Id::from_raw(PLAN.to_owned()))
        .cloned()
        .unwrap()
}

/// The plan once `done` holds of it, as the device's backups find their work every few seconds.
async fn once(host: &host::Host, what: &str, done: impl Fn(&Plan) -> bool) -> Plan {
    tilo_test_env::within(what, async {
        loop {
            let now = plan(host).await;
            if done(&now) {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
}

/// Why the device waits, as the plan says: its own entry.
fn waits(plan: &Plan, device: &str) -> Option<(String, String)> {
    plan.waiting
        .get(&Id::from_raw(device.to_owned()))
        .map(|waiting| (waiting.why.clone(), waiting.said.clone()))
}

// USER REQUIREMENT: a backup on a drive lands on it where the person's session has it plugged in;
// while no session answers, or the drive is away, the plan says so instead of silently not
// running.
#[test]
fn a_drive_plan_runs_through_the_persons_session_and_says_why_while_it_cannot() {
    host::run(|host| async move {
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        let workspace = host.workspace().to_owned();
        let device = hex::encode(workspaces.device_cert().device_public_key);
        person_workspace::apply_on(
            workspaces,
            &workspace,
            PLANS,
            BackupPlans::MAKE_PLAN.with(PlanSettings {
                id: PLAN.to_owned(),
                name: "Nightly".to_owned(),
                sources: vec![workspace.clone()],
                place: "drive".to_owned(),
                account: DRIVE.to_owned(),
                account_name: "Backup drive".to_owned(),
                folder: "Tilo backups/Studio".to_owned(),
                every: String::new(),
                at_minute: 0,
                weekday: 0,
                zone_minutes: 0,
                hourly: 0,
                daily: 7,
                weekly: 4,
                monthly: 12,
            }),
        )
        .await
        .unwrap();
        person_workspace::apply_on(
            workspaces,
            &workspace,
            PLANS,
            BackupPlans::BACK_UP_NOW.with((
                Id::from_raw(PLAN.to_owned()),
                tilo_clock::unix_now_ms_i64(),
                String::new(),
                false,
            )),
        )
        .await
        .unwrap();

        // No session of the person's is there to reach the drive.
        let waiting = once(&host, "the plan says no session answers", |plan| {
            waits(plan, &device).is_some_and(|(why, _)| why == "unanswered")
        })
        .await;
        let (_, said) = waits(&waiting, &device).unwrap();
        assert!(said.contains("signed in"), "said in words: {said:?}");
        assert!(waiting.runs.is_empty(), "{:?}", waiting.runs);

        // The session answers, without the drive.
        let plugged = Arc::new(Mutex::new(None));
        let drives = session_drives(Arc::clone(&plugged));
        let shell = shell_of(&host);
        let _served = shell
            .provide(
                remote::PROVIDER,
                &offered(),
                Arc::clone(&drives) as _,
                tilo_action_calls::serve,
            )
            .await
            .unwrap();
        once(&host, "the plan says the drive is away", |plan| {
            waits(plan, &device).is_some_and(|(why, _)| why == "unplugged")
        })
        .await;

        // The drive is plugged in: the next turn backs up onto it.
        let drive = tempfile::tempdir().unwrap();
        *plugged.lock().unwrap() = Some(drive.path().to_path_buf());
        let done = once(&host, "the backup is on the drive", |plan| {
            !plan.runs.is_empty() && plan.working.is_empty()
        })
        .await;
        assert!(done.waiting.is_empty(), "{:?}", done.waiting);
        assert_eq!(done.failure, "", "the backup ran whole");
        assert!(
            drive.path().join("Tilo backups/Studio").is_dir(),
            "the backup is in its folder on the drive"
        );
        let callers = drives.callers();
        assert!(
            !callers.is_empty()
                && callers
                    .iter()
                    .all(|caller| caller.acting().person_id() == Some(host.person())),
            "the steps were asked as the person: {callers:?}"
        );
    });
}
