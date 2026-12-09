//! A workspace's backup plan, run by its devices against a storage account held in memory, a
//! drive and a folder of the device: what a run keeps and sends, what a verification finds, which
//! device runs, what a restore brings back, and who may set a plan at all.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use collab_types::store::wire::{Command, Reply};
use collab_types::store::{Cell, Value};
use serde_json::json;
use tilo_actions::remote::{
    ActionCallError, Caller, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
};
use tilo_resource::Id;
use tilo_server_protocol::workspaces::Role;
use tilo_workspace_backup::memory::Memory;
use tilo_workspace_backup::{Object, Store, StoreError, StoreResult};

use super::{BackupPlans, PLANS, Place, Places, PlanSettings, Ran, Runner};
use crate::workspaces::fixtures::{
    declare_naming_kind, entry_join_as, guest_device, hosting_device, member_device, names_content,
    test_host, write_store,
};
use crate::workspaces::person_workspace;
use crate::workspaces::{BranchContent, Workspaces};

const APP: &str = "test.notes";
const PLAN: &str = "nightly";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The storage account the backups go to, held in memory, the drives plugged in, and what the
/// owner was told.
struct Account {
    place: Memory,
    /// How long each object sent to it takes: what gives a person time to stop a run.
    slow: Option<std::time::Duration>,
    told: Mutex<Vec<String>>,
    /// The drives plugged in now, by their file system's id: where each is mounted.
    drives: Mutex<BTreeMap<String, std::path::PathBuf>>,
}

/// A drive whose device has no session that answers for it.
const SESSIONLESS: &str = "0000-SESSIONLESS";

/// A disk, asked one step at a time as the person's session answers the device: every step and
/// its answer carried as the text the link carries.
fn asked(root: &std::path::Path) -> Result<Arc<dyn Store>, String> {
    use tilo_workspace_backup::disk::remote::{Answer, Ask, Asked, Steps};
    let disk = tilo_workspace_backup::disk::Disk::new(root).map_err(|error| error.to_string())?;
    let steps = Steps::new();
    Ok(Arc::new(Asked::new(Arc::new(move |ask: Ask| {
        let sent: Ask = serde_json::from_str(&serde_json::to_string(&ask).unwrap()).unwrap();
        let answered = steps.answer(&disk, sent);
        Ok(serde_json::from_str::<Answer>(&serde_json::to_string(&answered).unwrap()).unwrap())
    }))))
}

impl Account {
    /// Where the drive `uuid` is mounted, while it is plugged in.
    fn plugged(&self, uuid: &str) -> Option<std::path::PathBuf> {
        self.drives.lock().unwrap().get(uuid).cloned()
    }
}

impl Places for Account {
    fn open(&self, _workspace: &str, place: &Place) -> Result<Arc<dyn Store>, String> {
        match place {
            Place::Account(account) if account == "nextcloud" => Ok(match self.slow {
                Some(delay) => Arc::new(Slow(self.place.clone(), delay)),
                None => Arc::new(self.place.clone()),
            }),
            Place::Account(account) => Err(format!("no account {account} is connected")),
            // No session of the person's answers on the device: nobody is signed in there.
            Place::Drive(uuid) if uuid == SESSIONLESS => Ok(Arc::new(
                tilo_workspace_backup::disk::remote::Asked::new(Arc::new(|_| {
                    Err(StoreError::Unanswered(
                        "nobody is signed in here".to_owned(),
                    ))
                })),
            )),
            Place::Drive(uuid) => match self.plugged(uuid) {
                Some(mounted) => asked(&mounted),
                // The session answers each step: the drive is not plugged in here.
                None => Ok(Arc::new(tilo_workspace_backup::disk::remote::Asked::new(
                    Arc::new(|_| {
                        Ok(tilo_workspace_backup::disk::remote::failed(
                            &StoreError::Unplugged,
                        ))
                    }),
                ))),
            },
            Place::Folder { path, .. } => asked(std::path::Path::new(path)),
        }
    }

    fn failed(&self, _workspace: &str, plan: &super::Plan, why: &str) {
        self.told
            .lock()
            .unwrap()
            .push(format!("{}: {why}", plan.name));
    }
}

/// A place that takes `1` for each object sent to it.
struct Slow(Memory, std::time::Duration);

impl Store for Slow {
    fn root(&self) -> String {
        self.0.root()
    }
    fn list(&self, folder: &str) -> StoreResult<Vec<Object>> {
        self.0.list(folder)
    }
    fn make_folder(&self, parent: &str, name: &str) -> StoreResult<Object> {
        self.0.make_folder(parent, name)
    }
    fn create(&self, parent: &str, name: &str, bytes: &[u8]) -> StoreResult<()> {
        std::thread::sleep(self.1);
        self.0.create(parent, name, bytes)
    }
    fn replace(&self, object: &Object, bytes: &[u8]) -> StoreResult<()> {
        std::thread::sleep(self.1);
        Store::replace(&self.0, object, bytes)
    }
    fn read(&self, object: &Object, most: u64) -> StoreResult<Vec<u8>> {
        self.0.read(object, most)
    }
    fn remove(&self, object: &Object) -> StoreResult<()> {
        self.0.remove(object)
    }
}

/// The content the workspaces keep, in memory: by workspace, then by address.
#[derive(Default)]
struct Content(Mutex<BTreeMap<String, BTreeMap<String, Vec<u8>>>>);

impl Content {
    fn keep(&self, workspace: &str, bytes: &[u8]) -> String {
        let address = blake3::hash(bytes).to_hex().to_string();
        self.0
            .lock()
            .unwrap()
            .entry(workspace.to_owned())
            .or_default()
            .insert(address.clone(), bytes.to_vec());
        address
    }

    fn holds(&self, workspace: &str, address: &str) -> Option<Vec<u8>> {
        self.0
            .lock()
            .unwrap()
            .get(workspace)
            .and_then(|kept| kept.get(address).cloned())
    }
}

impl BranchContent for Content {
    fn copy(
        &self,
        source: &str,
        branch: &str,
        _records: &[((String, String), Vec<u8>)],
    ) -> Result<(), String> {
        let mut kept = self.0.lock().unwrap();
        let from = kept.get(source).cloned().unwrap_or_default();
        kept.entry(branch.to_owned()).or_default().extend(from);
        drop(kept);
        Ok(())
    }

    fn discard(&self, branch: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(branch);
        Ok(())
    }

    fn named(
        &self,
        source: &str,
        _records: &[((String, String), Vec<u8>)],
        also: &[String],
    ) -> Result<Vec<(String, u64)>, String> {
        // The notes name their content in their rows alone.
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(source)
            .map(|kept| {
                kept.iter()
                    .filter(|(address, _)| also.contains(address))
                    .map(|(address, bytes)| (address.clone(), bytes.len() as u64))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn open(&self, source: &str, address: &str) -> Option<Box<dyn std::io::Read + Send>> {
        self.holds(source, address)
            .map(|bytes| Box::new(std::io::Cursor::new(bytes)) as Box<dyn std::io::Read + Send>)
    }

    fn put(&self, workspace: &str, bytes: &mut dyn std::io::Read) -> Result<String, String> {
        let mut read = Vec::new();
        bytes
            .read_to_end(&mut read)
            .map_err(|error| error.to_string())?;
        Ok(self.keep(workspace, &read))
    }
}

/// A host of the person, a workspace of theirs with notes naming content, and a plan that keeps
/// it on the account held in memory every day at 02:00 UTC.
struct Setup {
    host: crate::workspaces::fixtures::TestHost,
    workspace: String,
    kind: String,
    content: Arc<Content>,
    account: Arc<Account>,
    runner: Arc<Runner>,
}

impl Setup {
    async fn new(dir: &std::path::Path, slow: Option<std::time::Duration>) -> Self {
        let (key, cert) = hosting_device();
        let host = test_host(dir, &key, &cert).await;
        let workspace = host.workspaces().create("Studio").await.unwrap().workspace;
        Self::on(host, workspace, slow).await
    }

    /// The plan, its account and its notes on `host`'s `workspace`.
    async fn on(
        host: crate::workspaces::fixtures::TestHost,
        workspace: String,
        slow: Option<std::time::Duration>,
    ) -> Self {
        let workspaces = host.workspaces().clone();
        let content = Arc::new(Content::default());
        workspaces.branch_content(Arc::clone(&content) as Arc<dyn BranchContent>);
        let kind = declare_naming_kind(&workspaces, APP);
        let account = Arc::new(Account {
            place: Memory::new(),
            slow,
            told: Mutex::new(Vec::new()),
            drives: Mutex::new(BTreeMap::new()),
        });
        let runner = Runner::new(workspaces, Arc::clone(&account) as Arc<dyn Places>);
        let setup = Self {
            host,
            workspace,
            kind,
            content,
            account,
            runner,
        };
        for (id, words) in [("a", "the first note"), ("b", "the second note")] {
            setup.note(id, words.as_bytes()).await;
        }
        setup
            .apply(BackupPlans::MAKE_PLAN.with(PlanSettings {
                id: PLAN.to_owned(),
                name: "Nightly".to_owned(),
                sources: vec![setup.workspace.clone()],
                place: String::new(),
                account: "nextcloud".to_owned(),
                account_name: "Nextcloud".to_owned(),
                folder: "Backups/Studio".to_owned(),
                every: "daily".to_owned(),
                at_minute: 120,
                weekday: 0,
                zone_minutes: 0,
                hourly: 0,
                daily: 7,
                weekly: 4,
                monthly: 12,
            }))
            .await;
        setup
    }

    fn workspaces(&self) -> &Workspaces {
        self.host.workspaces()
    }

    /// The note `id`, naming content of `bytes` the workspace keeps.
    async fn note(&self, id: &str, bytes: &[u8]) -> String {
        let address = self.content.keep(&self.workspace, bytes);
        let invoker = collab_types::Stamp::by(&tilo_member_types::Actor::Member(
            tilo_member_types::MemberId::person(hex::encode(
                self.workspaces().device_cert().user_public_key,
            )),
        ));
        write_store(
            self.workspaces(),
            &self.workspace,
            APP,
            names_content(
                &self.kind,
                id,
                "blob",
                &address,
                collab_types::EVERY_MEMBER,
                &invoker,
            ),
        )
        .await
        .unwrap();
        address
    }

    /// The content the note `id` of `workspace` names now.
    async fn names(&self, workspace: &str, id: &str) -> Option<String> {
        let reader = hex::encode(self.workspaces().device_cert().user_public_key);
        let read = self
            .workspaces()
            .record_command(
                workspace,
                APP,
                &reader,
                Command::Get {
                    kind: self.kind.clone(),
                    id: id.to_owned(),
                },
            )
            .await
            .ok()?;
        let Reply::Resource(Some(indexed)) = read else {
            return None;
        };
        match indexed.fields.get("blob")? {
            Cell::One(Value::Text(text)) => text
                .strip_prefix(tilo_content::BLOB_SCHEME)
                .map(str::to_owned),
            _ => None,
        }
    }

    async fn apply(&self, action: tilo_resource::Invoke<BackupPlans>) {
        person_workspace::apply_on(self.workspaces(), &self.workspace, PLANS, action)
            .await
            .unwrap();
    }

    async fn plan(&self) -> super::Plan {
        person_workspace::read_on::<BackupPlans>(self.workspaces(), &self.workspace, PLANS)
            .await
            .unwrap()
            .plans
            .get(&Id::from_raw(PLAN.to_owned()))
            .cloned()
            .unwrap()
    }

    /// What the plan's work did at `now_ms`.
    async fn tick(&self, now_ms: i64) -> Ran {
        let ran = self.runner.tick(now_ms).await;
        let mine: Vec<Ran> = ran
            .into_iter()
            .filter(|((workspace, plan), _)| *workspace == self.workspace && plan == PLAN)
            .map(|(_, ran)| ran)
            .collect();
        assert_eq!(mine.len(), 1, "one piece of work at a time: {mine:?}");
        mine.into_iter().next().unwrap()
    }

    fn kept(ran: Ran) -> Vec<String> {
        match ran {
            Ran::Kept(runs) => runs,
            other => panic!("the plan kept no run: {other:?}"),
        }
    }
}

/// 02:00 UTC on a day of November 2026, and an hour past it.
fn night(day: i64) -> i64 {
    // 2026-11-01T00:00:00Z.
    let november: i64 = 1_793_491_200_000;
    november
        .saturating_add(day.saturating_mul(DAY_MS))
        .saturating_add(2 * 60 * 60 * 1000 + 60 * 60 * 1000)
}

/// A plan comes due at its time, keeps every record of the workspace with the content it names
/// sealed on the place, and the next run sends only what changed; a run asked for by hand goes
/// at once, under the name a person gave it.
#[tokio::test(flavor = "multi_thread")]
async fn a_plan_keeps_the_workspace_and_the_next_run_sends_only_what_changed() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    // Noise, as a film's bytes are: identical chunks would be sent once.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let film: Vec<u8> = (0..3 * 1024 * 1024)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect();
    setup.note("film", &film).await;

    let first = Setup::kept(setup.tick(night(0)).await);
    assert_eq!(first.len(), 1, "one run of the one workspace");
    let (objects, bytes) = setup.account.place.sent();
    assert!(bytes > 3 * 1024 * 1024, "the film went whole: {bytes}");
    let sample = &film[1_000_000..1_000_032];
    for object in setup.account.place.objects("Backups/Studio/chunks/") {
        let sealed = setup.account.place.bytes(&object).unwrap();
        assert!(
            !sealed.windows(sample.len()).any(|window| window == sample),
            "the place holds the film sealed, never as it is"
        );
    }
    let plan = setup.plan().await;
    assert_eq!(plan.runs.len(), 1);
    assert!(plan.working.is_empty() && plan.failure.is_empty());
    assert!(
        !plan.sealed_key.is_empty(),
        "the key is kept, sealed to the owner"
    );
    assert!(plan.stored_bytes > 3 * 1024 * 1024);
    assert!(
        matches!(setup.runner.tick(night(0)).await.as_slice(), []),
        "the slot is done: nothing more is due that night"
    );

    setup.note("a", b"the first note, changed").await;
    setup
        .apply(BackupPlans::BACK_UP_NOW.with((
            Id::from_raw(PLAN.to_owned()),
            night(0).saturating_add(1),
            "Before the move".to_owned(),
            true,
        )))
        .await;
    let second = Setup::kept(setup.tick(night(0).saturating_add(2)).await);
    let (more_objects, more_bytes) = setup.account.place.sent();
    assert!(
        more_bytes.saturating_sub(bytes) < 512 * 1024,
        "the second run sent what changed, not the film again: {}",
        more_bytes.saturating_sub(bytes)
    );
    assert!(more_objects > objects);
    let plan = setup.plan().await;
    let row = plan.runs.get(&Id::from_raw(second[0].clone())).unwrap();
    assert_eq!(row.label, "Before the move");
    assert!(row.keep && row.by_hand);
    assert_eq!(plan.runs.len(), 2);
    assert!(plan.asked_label.is_empty(), "the ask was answered");
    setup.host.shutdown().await;
}

/// A chunk altered on the place, or taken away, is found by a verification, which names the run
/// damaged in the plan; the next verification of a whole backup finds nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_tampered_chunk_is_found_and_named() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let run = Setup::kept(setup.tick(night(0)).await).remove(0);

    setup
        .apply(BackupPlans::VERIFY_NOW.with((
            Id::from_raw(PLAN.to_owned()),
            night(0).saturating_add(5),
            String::new(),
        )))
        .await;
    assert_eq!(
        setup.tick(night(0).saturating_add(6)).await,
        Ran::Verified(run.clone(), Vec::new()),
        "the backup checks out"
    );

    let chunks = setup.account.place.objects("Backups/Studio/chunks/");
    setup.account.place.alter(&chunks[0]);
    setup
        .apply(BackupPlans::VERIFY_NOW.with((
            Id::from_raw(PLAN.to_owned()),
            night(0).saturating_add(10),
            run.clone(),
        )))
        .await;
    let Ran::Verified(verified, problems) = setup.tick(night(0).saturating_add(11)).await else {
        panic!("the verification ran");
    };
    assert_eq!(verified, run);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("was altered"), "{problems:?}");
    let plan = setup.plan().await;
    assert_eq!(plan.problems, problems);
    assert!(plan.runs.get(&Id::from_raw(run)).unwrap().damaged);
    setup.host.shutdown().await;
}

/// A run another device of the owner claimed is not run here, and the plan is left as that
/// device leaves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_another_device_claimed_is_not_run_here() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let (_, laptop) = member_device(
        setup.workspaces(),
        &setup.workspace,
        setup.workspaces().device_cert(),
        3,
    )
    .await;
    let slot = setup.plan().await.slot_at_or_before(night(0)).unwrap();
    let lease = super::Work::BackUp {
        slot,
        by_hand: false,
    }
    .turn(PLAN)
    .lease();
    crate::workspaces::work_tests::claim_as(setup.workspaces(), &setup.workspace, &laptop, &lease)
        .await;

    let ran = setup.tick(night(0)).await;
    assert!(
        matches!(&ran, Ran::NotTaken(why) if why.contains("taken by")),
        "{ran:?}"
    );
    assert_eq!(
        setup.account.place.sent(),
        (0, 0),
        "nothing was sent from here"
    );
    assert!(setup.plan().await.runs.is_empty());
    setup.host.shutdown().await;
}

/// A run brought back whole is a new workspace of the owner's, holding what the workspace held
/// when it ran: its notes as they read then, and the content they name.
#[tokio::test(flavor = "multi_thread")]
async fn a_whole_restore_makes_an_equal_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let first = setup.names(&setup.workspace, "a").await.unwrap();
    let run = Setup::kept(setup.tick(night(0)).await).remove(0);
    setup.note("a", b"written after the run").await;

    setup
        .apply(BackupPlans::RESTORE_RUN.with((
            Id::from_raw(PLAN.to_owned()),
            run,
            "Studio, as it was".to_owned(),
            Vec::new(),
            night(0).saturating_add(20),
        )))
        .await;
    let ran = setup.tick(night(0).saturating_add(21)).await;
    let Ran::Restored(restored, steps) = ran else {
        panic!("the run was not restored: {ran:?}");
    };
    assert!(steps.is_empty());
    assert_ne!(restored, setup.workspace);
    let summary = setup.workspaces().summary(&restored).await.unwrap();
    assert_eq!(summary.name, "Studio, as it was");
    assert!(
        setup
            .workspaces()
            .is_owner(&restored, setup.workspaces().device_cert().user_public_key)
            .await
    );
    assert_eq!(setup.names(&restored, "a").await, Some(first.clone()));
    assert_eq!(
        setup.names(&restored, "b").await,
        setup.names(&setup.workspace, "b").await
    );
    assert_eq!(
        setup.content.holds(&restored, &first).as_deref(),
        Some(b"the first note".as_slice()),
        "the content the note names came back with it"
    );
    let plans = person_workspace::read_on::<BackupPlans>(setup.workspaces(), &restored, PLANS)
        .await
        .unwrap();
    assert!(
        plans.plans.is_empty(),
        "the restored workspace keeps no plan that backs up its source"
    );
    assert_eq!(setup.plan().await.restored_into, restored);
    setup.host.shutdown().await;
}

/// Back the plan up at `at_ms` and bring that run back whole: the new workspace's note `a` names
/// what it named then.
async fn backs_up_and_restores(setup: &Setup, at_ms: i64, name: &str) {
    let then = setup.names(&setup.workspace, "a").await.unwrap();
    let run = Setup::kept(setup.tick(at_ms).await).remove(0);
    setup
        .apply(BackupPlans::RESTORE_RUN.with((
            Id::from_raw(PLAN.to_owned()),
            run,
            name.to_owned(),
            Vec::new(),
            at_ms.saturating_add(20),
        )))
        .await;
    let ran = setup.tick(at_ms.saturating_add(21)).await;
    let Ran::Restored(restored, _) = ran else {
        panic!("the run was not restored: {ran:?}");
    };
    assert_eq!(
        setup.workspaces().summary(&restored).await.unwrap().name,
        name
    );
    assert_eq!(setup.names(&restored, "a").await, Some(then));
}

/// The plan's place set to `place` (`drive`, `folder`), `account` there and its `folder`.
fn placed(place: &str, account: &str, folder: &str) -> tilo_resource::Invoke<BackupPlans> {
    BackupPlans::SET_PLACE.with((
        Id::from_raw(PLAN.to_owned()),
        place.to_owned(),
        account.to_owned(),
        "Backup drive".to_owned(),
        folder.to_owned(),
    ))
}

/// A person asks for a backup at `at_ms`.
async fn back_up_now(setup: &Setup, at_ms: i64) {
    setup
        .apply(BackupPlans::BACK_UP_NOW.with((
            Id::from_raw(PLAN.to_owned()),
            at_ms,
            String::new(),
            false,
        )))
        .await;
}

/// A backup kept on a drive is made and restored where the drive is plugged in; while it is not,
/// or nobody is signed in to reach it, the plan says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_on_a_drive_is_made_where_it_is_plugged_in() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let drive = tempfile::tempdir().unwrap();

    setup
        .apply(placed("drive", "4C3A-91F2", "Tilo backups/Studio"))
        .await;
    back_up_now(&setup, night(0)).await;
    // Nothing runs while the drive is away, and the plan says why, once.
    waits_as(&setup, night(0).saturating_add(1), "unplugged", "").await;
    waits_as(&setup, night(0).saturating_add(5_000), "unplugged", "").await;
    assert_eq!(
        setup.plan().await.waiting.values().next().unwrap().since_ms,
        night(0).saturating_add(1),
        "said once"
    );
    setup
        .apply(placed("drive", SESSIONLESS, "Tilo backups/Studio"))
        .await;
    waits_as(
        &setup,
        night(0).saturating_add(6_000),
        "unanswered",
        "nobody is signed in here",
    )
    .await;
    setup
        .apply(placed("drive", "4C3A-91F2", "Tilo backups/Studio"))
        .await;
    setup
        .account
        .drives
        .lock()
        .unwrap()
        .insert("4C3A-91F2".to_owned(), drive.path().to_path_buf());
    backs_up_and_restores(
        &setup,
        night(0).saturating_add(7_000),
        "Studio, from the drive",
    )
    .await;
    assert!(
        drive.path().join("Tilo backups/Studio").is_dir(),
        "the backup is in its folder on the drive"
    );
    assert!(
        waiting(&setup.plan().await).is_empty(),
        "a run that began ends the wait"
    );
    setup.host.shutdown().await;
}

/// A backup kept in a folder of this device is made and restored here, one in a folder of
/// another device is that device's to run, and a folder that is gone is said so.
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_in_a_device_folder_is_made_on_that_device() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let folder = tempfile::tempdir().unwrap();
    let here = hex::encode(setup.workspaces().device_cert().device_public_key);
    let path = folder.path().display().to_string();
    setup
        .apply(placed("folder", &hex::encode([9; 32]), &path))
        .await;
    back_up_now(&setup, night(1)).await;
    let elsewhere = setup.runner.tick(night(1).saturating_add(1)).await;
    assert!(
        elsewhere.is_empty(),
        "another device's folder is its own: {elsewhere:?}"
    );
    assert!(
        waiting(&setup.plan().await).is_empty(),
        "that device says why, not this one"
    );
    let gone = folder.path().join("gone").display().to_string();
    setup.apply(placed("folder", &here, &gone)).await;
    setup.runner.tick(night(1).saturating_add(1)).await;
    let refused = waiting(&setup.plan().await);
    assert!(
        refused.len() == 1 && refused[0].1 == "refused" && !refused[0].2.is_empty(),
        "a folder that is gone is said in its own words: {refused:?}"
    );
    setup.apply(placed("folder", &here, &path)).await;
    backs_up_and_restores(
        &setup,
        night(1).saturating_add(2),
        "Studio, from the folder",
    )
    .await;
    assert!(
        std::fs::read_dir(folder.path()).unwrap().next().is_some(),
        "the backup is in the folder"
    );

    // A folder of a device is named by its whole path.
    let refused = person_workspace::apply_on(
        setup.workspaces(),
        &setup.workspace,
        PLANS,
        placed("folder", &here, "Backups"),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    setup.host.shutdown().await;
}

/// Tick at `at_ms`: nothing runs, and the plan says this device waits, `why` and `said`.
async fn waits_as(setup: &Setup, at_ms: i64, why: &str, said: &str) {
    let ran = setup.runner.tick(at_ms).await;
    assert!(
        ran.is_empty(),
        "nothing runs while the place is not reached: {ran:?}"
    );
    let here = hex::encode(setup.workspaces().device_cert().device_public_key);
    assert_eq!(
        waiting(&setup.plan().await),
        [(here, why.to_owned(), said.to_owned())]
    );
}

/// The devices a plan waits on, and why: `(device, why, said)`.
fn waiting(plan: &super::Plan) -> Vec<(String, String, String)> {
    plan.waiting
        .iter()
        .map(|(device, waiting)| {
            (
                device.as_str().to_owned(),
                waiting.why.clone(),
                waiting.said.clone(),
            )
        })
        .collect()
}

/// Chosen records come back into the workspace as they stood when the run ran, as one step the
/// person's undo takes back.
#[tokio::test(flavor = "multi_thread")]
async fn a_selective_restore_is_one_step_an_undo_takes_back() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let then = setup.names(&setup.workspace, "a").await.unwrap();
    let run = Setup::kept(setup.tick(night(0)).await).remove(0);
    let now = setup.note("a", b"written after the run").await;
    let b_now = setup.note("b", b"b, written after the run").await;

    // A person looks into the run first and picks the record from what it holds.
    setup
        .apply(BackupPlans::BROWSE_RUN.with((
            Id::from_raw(PLAN.to_owned()),
            run.clone(),
            night(0).saturating_add(10),
        )))
        .await;
    let Ran::Browsed(browsed, _) = setup.tick(night(0).saturating_add(11)).await else {
        panic!("the run was read back");
    };
    assert_eq!(browsed, run);
    let plan = setup.plan().await;
    assert_eq!(plan.browsed_run, run);
    let records: Vec<String> = plan
        .listing
        .values()
        .filter(|shown| shown.kind == "record")
        .map(|shown| shown.path.clone())
        .collect();
    let chosen = format!("{APP}/{}/a", setup.kind);
    assert!(
        records.contains(&chosen) && records.contains(&format!("{APP}/{}/b", setup.kind)),
        "the run shows its records: {records:?}"
    );
    assert!(
        !records
            .iter()
            .any(|record| record.starts_with(super::PLANS.0)),
        "the plans are not shown as the workspace's records"
    );

    setup
        .apply(BackupPlans::RESTORE_RUN.with((
            Id::from_raw(PLAN.to_owned()),
            run,
            String::new(),
            vec![chosen],
            night(0).saturating_add(20),
        )))
        .await;
    let Ran::Restored(into, steps) = setup.tick(night(0).saturating_add(21)).await else {
        panic!("the records were restored");
    };
    assert_eq!(into, setup.workspace);
    assert_eq!(steps.len(), 1, "one step");
    assert_eq!(setup.names(&setup.workspace, "a").await, Some(then));
    assert_eq!(
        setup.names(&setup.workspace, "b").await,
        Some(b_now),
        "a record not chosen stays as it is"
    );

    let reader = hex::encode(setup.workspaces().device_cert().user_public_key);
    setup
        .workspaces()
        .record_command(
            &setup.workspace,
            APP,
            &reader,
            Command::Undo {
                invocation: steps[0].clone(),
                stamp: collab_types::Stamp {
                    verb: collab_types::Stamp::UNDO_VERB.to_owned(),
                    invoker: collab_types::Stamp::by(&tilo_member_types::Actor::Member(
                        tilo_member_types::MemberId::person(reader.clone()),
                    )),
                    invocation: uuid::Uuid::new_v4().to_string(),
                    undoes: Some(steps[0].clone()),
                    moment: tilo_clock::unix_now_ns(),
                    ..collab_types::Stamp::default()
                },
            },
        )
        .await
        .unwrap();
    assert_eq!(
        setup.names(&setup.workspace, "a").await,
        Some(now),
        "the undo takes the restore back"
    );
    setup.host.shutdown().await;
}

/// The note `a` brought back from `run` at `at_ms`, by `setup`'s runner.
async fn restores_a(setup: &Setup, run: &str, at_ms: i64) {
    let chosen = format!("{APP}/{}/a", setup.kind);
    let (plan, run) = (Id::from_raw(PLAN.to_owned()), run.to_owned());
    setup
        .apply(BackupPlans::RESTORE_RUN.with((plan, run, String::new(), vec![chosen], at_ms)))
        .await;
    let ran = setup.tick(at_ms.saturating_add(1)).await;
    assert!(
        matches!(ran, Ran::Restored(..)),
        "the note was restored: {ran:?}"
    );
}

/// The workspace services of this device that `setup`'s workspace lists as rows of their own,
/// by key.
async fn services(setup: &Setup) -> BTreeMap<[u8; 32], tilo_user_identity::DeviceCert> {
    let device = setup.workspaces().signing_device().cert.device_public_key;
    let state = setup
        .workspaces()
        .workspace(&setup.workspace)
        .await
        .unwrap();
    let certificates = state.lock().await.peer().certificates();
    let mut services = BTreeMap::new();
    for cert in certificates {
        if cert.capabilities.workspace_service
            && cert.issuer.as_ref().map(|issuer| issuer.device_public_key) == Some(device)
            && state.lock().await.peer().governance().lists_device(&cert)
        {
            services.insert(cert.device_public_key, cert);
        }
    }
    services
}

/// A device has one backup runner, certified by the device's certificate of now. After the
/// service starts again, a restore is written under the runner the one before used; after the
/// device's certificate is renewed, under the same key, certified by the renewed one.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_restores_under_one_runner_its_certificate_of_now_certifies() {
    let dir = tempfile::tempdir().unwrap();
    let mut setup = Setup::new(dir.path(), None).await;
    let run = Setup::kept(setup.tick(night(0)).await).remove(0);
    setup.note("a", b"written after the run").await;
    restores_a(&setup, &run, night(0).saturating_add(20)).await;
    let first = services(&setup).await;
    assert_eq!(first.len(), 1, "one runner: {first:?}");

    let places = Arc::clone(&setup.account) as Arc<dyn Places>;
    setup.runner = Runner::new(setup.workspaces().clone(), places);
    setup.note("a", b"written after the first restore").await;
    restores_a(&setup, &run, night(0).saturating_add(40)).await;
    assert!(
        services(&setup).await.keys().eq(first.keys()),
        "the same runner after a start"
    );

    let device = setup.workspaces().signing_device();
    let key = device.signer.device_signing_key().unwrap();
    let renewed = tilo_peer_state::fixture::labelled_with(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        &key,
        &device.cert.device_label,
        device.cert.capabilities.clone(),
        device.cert.issued_at_ns.saturating_add(1),
        None,
    );
    setup
        .workspaces()
        .set_member_device(Arc::new(crate::workspaces::MemberDevice {
            cert: renewed.clone(),
            signer: Arc::new(key),
        }));
    setup.note("a", b"written after the renewal").await;
    restores_a(&setup, &run, night(0).saturating_add(60)).await;
    let now = services(&setup).await;
    assert!(now.keys().eq(first.keys()), "the same key");
    let runner = now.values().next().unwrap();
    assert_eq!(
        runner.issuer.as_deref(),
        Some(&renewed),
        "certified by the renewed device"
    );
    setup.host.shutdown().await;
}

/// The note `id` of `setup`'s workspace brought back from a backup (`$restore`) under `device`,
/// naming the content at `hash`.
async fn restore_as(
    setup: &Setup,
    device: Arc<crate::workspaces::MemberDevice>,
    id: &str,
    hash: &str,
) -> Result<Reply, crate::workspaces::RecordFailure> {
    let reader = hex::encode(device.cert.user_public_key);
    let invoker = collab_types::Stamp::by(&tilo_member_types::Actor::Member(
        tilo_member_types::MemberId::person(reader.clone()),
    ));
    let mut command = names_content(
        &setup.kind,
        id,
        "blob",
        hash,
        collab_types::EVERY_MEMBER,
        &invoker,
    );
    if let Command::Put { stamp, .. } = &mut command {
        stamp.verb = collab_types::Stamp::RESTORE_VERB.to_owned();
        stamp.invocation = format!("restore-{hash}");
    }
    setup
        .workspaces()
        .record_command_as(device, &setup.workspace, APP, &reader, command)
        .await
}

/// A backup runner of the device `issuer`, certified by `signer`: a workspace service of it.
async fn runner_of(
    issuer: &tilo_user_identity::DeviceCert,
    signer: &dyn collab_types::signer::DeviceSigner,
) -> Arc<crate::workspaces::MemberDevice> {
    let key = ed25519_dalek::SigningKey::from_bytes(&rand::random());
    let mut cert = tilo_user_identity::prepare_service_cert(
        issuer,
        key.verifying_key().to_bytes(),
        "Backups",
        tilo_clock::unix_now_ns(),
    );
    tilo_user_identity::sign_device_cert_async(&mut cert, signer)
        .await
        .unwrap();
    Arc::new(crate::workspaces::MemberDevice {
        cert,
        signer: Arc::new(key),
    })
}

/// Only a backup runner the workspace's owner lists brings a record back from a backup. A
/// member's own key and a runner a member's device certified for itself are refused, as a verb
/// they hold no grant of is, and the record stays as it was. The owner's runner brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_runner_the_owner_lists_brings_a_record_back() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let (editor_key, editor) = guest_device();
    entry_join_as(
        setup.workspaces(),
        setup.workspaces().device_cert(),
        &setup.workspace,
        (&editor_key, &editor),
        61,
        Role::Editor,
    )
    .await;
    let then = setup.names(&setup.workspace, "a").await;
    let own = Arc::new(crate::workspaces::MemberDevice {
        cert: editor.clone(),
        signer: Arc::new(editor_key.clone()),
    });
    // Each is refused in the words any write without a grant is.
    let ungranted = crate::workspaces::RecordFailure::Refused(
        "You don't have permission to make this change here. Ask a workspace owner for access."
            .to_owned(),
    );
    assert_eq!(
        restore_as(&setup, own, "a", "own").await.err(),
        Some(ungranted.clone())
    );
    // A workspace service of the editor's device, which the member list holds.
    let self_certified = runner_of(&editor, &editor_key).await;
    let service = Arc::clone(&self_certified);
    setup
        .workspaces()
        .name_host(&setup.workspace, move |governance, _, now| {
            governance.admit_member_device(&service.cert, service.signer.as_ref(), now)
        })
        .await
        .unwrap();
    assert_eq!(
        restore_as(&setup, self_certified, "a", "self-certified")
            .await
            .err(),
        Some(ungranted),
        "a runner the owner did not list brings nothing back"
    );
    assert_eq!(setup.names(&setup.workspace, "a").await, then);

    let owner = setup.workspaces().signing_device();
    let listed = runner_of(&owner.cert, owner.signer.as_ref()).await;
    restore_as(&setup, listed, "a", "restored").await.unwrap();
    assert_eq!(
        setup.names(&setup.workspace, "a").await.as_deref(),
        Some("restored")
    );
    setup.host.shutdown().await;
}

/// Only the workspace's owner sets its backups: a member who edits everything else is refused
/// every action of the plans.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_is_no_owner_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    crate::resource_actions::register(setup.workspaces());
    let (editor_key, editor) = guest_device();
    entry_join_as(
        setup.workspaces(),
        setup.workspaces().device_cert(),
        &setup.workspace,
        (&editor_key, &editor),
        61,
        Role::Editor,
    )
    .await;
    let call = |caller: Caller, action: &str, arguments: serde_json::Value| {
        let workspaces = setup.workspaces().clone();
        let action = action.to_owned();
        async move {
            workspaces
                .providers()
                .invoke(
                    &caller,
                    InvokeRequest {
                        asks: false,
                        invocation: tilo_actions::InvocationId::new(),
                        target: RemoteActionTarget {
                            provider: PLANS.0.to_owned(),
                            address: tilo_actions::ActionAddress::new(
                                "tilo.backups.plans",
                                &action,
                            ),
                        },
                        argument: InvokeArgument::Json(
                            arguments.as_object().cloned().unwrap_or_default(),
                        ),
                        context: None,
                        confirmation: None,
                        revision: None,
                        on_behalf_of: None,
                        wait_ms: None,
                        appearance: None,
                        signed: None,
                    },
                )
                .expect("the device answers the plans' actions")
                .await
                .expect("the action answers")
                .expect("the action was taken")
                .status
        }
    };
    let pause = json!({"plan": PLAN, "paused": true});
    let member = Caller::authenticated(editor.user_public_key, editor.device_public_key)
        .in_workspace(setup.workspace.clone());
    let refused = call(member, "pause-plan", pause.clone()).await;
    assert!(
        matches!(
            refused,
            ReceiptStatus::Rejected {
                error: ActionCallError::NotPermitted
            }
        ),
        "{refused:?}"
    );
    assert!(!setup.plan().await.paused);

    let cert = setup.workspaces().device_cert().clone();
    let owner = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(setup.workspace.clone());
    let taken = call(owner, "pause-plan", pause).await;
    assert!(
        matches!(taken, ReceiptStatus::Completed { .. }),
        "{taken:?}"
    );
    assert!(setup.plan().await.paused);
    setup.host.shutdown().await;
}

/// An action asked on a thread that drives no runtime, as a line's waiting call is, runs on the
/// device's own: the owner's pause is taken, rather than refused as though the device were off.
#[tokio::test(flavor = "multi_thread")]
async fn an_action_asked_off_the_runtime_runs_on_the_devices() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    crate::resource_actions::register(setup.workspaces());
    let cert = setup.workspaces().device_cert().clone();
    let owner = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(setup.workspace.clone());
    let request = InvokeRequest {
        asks: false,
        invocation: tilo_actions::InvocationId::new(),
        target: RemoteActionTarget {
            provider: PLANS.0.to_owned(),
            address: tilo_actions::ActionAddress::new("tilo.backups.plans", "pause-plan"),
        },
        argument: InvokeArgument::Json(
            json!({"plan": PLAN, "paused": true})
                .as_object()
                .cloned()
                .unwrap_or_default(),
        ),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let workspaces = setup.workspaces().clone();
    let asked = std::thread::spawn(move || workspaces.providers().invoke(&owner, request))
        .join()
        .expect("the asking thread ends")
        .expect("the device answers the plans' actions");
    let taken = tilo_test_env::within("the pause answers", asked)
        .await
        .expect("the action answers")
        .expect("the action was taken")
        .status;
    assert!(
        matches!(taken, ReceiptStatus::Completed { .. }),
        "{taken:?}"
    );
    assert!(setup.plan().await.paused);
    setup.host.shutdown().await;
}

/// Retention keeps the newest run of each day it keeps, and the chunks only the runs it let go
/// of named are collected from the place.
#[tokio::test(flavor = "multi_thread")]
async fn retention_lets_runs_go_and_collects_their_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    setup
        .apply(BackupPlans::SET_RETENTION.with((Id::from_raw(PLAN.to_owned()), 0, 2, 0, 0)))
        .await;
    let mut runs = Vec::new();
    for day in 0..4_u64 {
        // Noise of its own each day, so no day shares a chunk with another.
        let mut state = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(day.wrapping_add(1));
        let held: Vec<u8> = (0..70_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state.to_le_bytes()[0]
            })
            .collect();
        setup.note("day", &held).await;
        let day = i64::try_from(day).unwrap();
        runs.extend(Setup::kept(setup.tick(night(day)).await));
    }
    let plan = setup.plan().await;
    let held: Vec<&str> = plan.runs.ids().map(Id::as_str).collect();
    assert_eq!(held.len(), 2, "two days are kept: {held:?}");
    assert!(held.contains(&runs[3].as_str()) && held.contains(&runs[2].as_str()));
    let listed = setup.account.place.objects("Backups/Studio/runs/");
    assert_eq!(listed.len(), 2, "the manifests of the runs let go are gone");
    // Each day's note was its own chunk: the two days let go of took theirs with them.
    let stored: u64 = setup
        .account
        .place
        .objects("Backups/Studio/")
        .iter()
        .filter_map(|object| setup.account.place.bytes(object))
        .map(|bytes| bytes.len() as u64)
        .sum();
    let (_, sent) = setup.account.place.sent();
    assert!(
        sent.saturating_sub(stored) >= 2 * 70_000,
        "the chunks only the runs let go of named were collected: {stored} of {sent} kept"
    );
    setup.host.shutdown().await;
}

/// A person stops a run under way: it ends with no run kept, the plan says nothing went wrong,
/// and what it sent is collected by the next run's retention.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_run_leaves_no_partial_run() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Arc::new(Setup::new(dir.path(), Some(std::time::Duration::from_millis(40))).await);
    for n in 0..40 {
        setup
            .note(
                &format!("n{n}"),
                format!("{n} {}", "y".repeat(80_000)).as_bytes(),
            )
            .await;
    }
    let now = tilo_clock::unix_now_ms_i64();
    let running = tokio::spawn({
        let setup = Arc::clone(&setup);
        async move { setup.tick(now).await }
    });
    while setup.account.place.sent().0 < 3 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // How far the run got stands in the plan, where every device of the owners reads it.
    let mut told = setup.plan().await;
    for _ in 0..250 {
        if told.total_items > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        told = setup.plan().await;
    }
    assert!(
        told.total_items >= 40 && told.done_items < told.total_items,
        "{} of {} items",
        told.done_items,
        told.total_items
    );
    assert!(told.total_bytes >= 40 * 80_000 && told.done_bytes < told.total_bytes);
    setup
        .apply(BackupPlans::STOP_WORK.with((Id::from_raw(PLAN.to_owned()), now.saturating_add(1))))
        .await;
    assert_eq!(running.await.unwrap(), Ran::Stopped);
    assert!(
        setup
            .account
            .place
            .objects("Backups/Studio/runs/")
            .is_empty(),
        "no run is left of it"
    );
    let plan = setup.plan().await;
    assert!(plan.runs.is_empty() && plan.failure.is_empty() && plan.working.is_empty());
    assert!(
        setup.account.told.lock().unwrap().is_empty(),
        "a stop is no failure"
    );
}

/// The surface the plans ship for `tilolang-tilo` to publish as the Backups app's `plans` root:
/// the type and its verbs, written from the model itself. `UPDATE_SNAPSHOTS=1` writes it.
#[test]
fn the_plans_surface_file_is_what_the_service_publishes() {
    let surface = tilo_resource::surface::surface_of::<BackupPlans>();
    let text = tilo_surface_compile::canonical(&json!({ "resources": [surface] }));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("backups-surface.json");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some_and(|value| value == "1") {
        std::fs::write(&path, &text).expect("the surface file is written");
        return;
    }
    assert_eq!(
        std::fs::read_to_string(&path).ok().as_deref(),
        Some(text.as_str()),
        "crates/core/tilo-workspace-service/backups-surface.json is not what the plans publish; \
         regenerate it with UPDATE_SNAPSHOTS=1"
    );
}

/// What `workspace`'s governance says, with its own id taken out of every path: its members
/// (each one's whole role, the parts given them, whether they administer it and their name), its
/// own roles and who holds them, and each grant given in it but by whom.
async fn governance(setup: &Setup, workspace: &str) -> serde_json::Value {
    use tilo_action_policy::Grantee;
    let policy = setup.workspaces().policy_of(workspace).await.unwrap();
    let summary = setup.workspaces().summary(workspace).await.unwrap();
    let path = |node: &tilo_action_policy::TreePath| node.with_workspace(workspace, "W");
    let members: BTreeMap<String, serde_json::Value> = summary
        .members
        .iter()
        .map(|member| {
            let person = member.id.person_id().unwrap_or_default().to_owned();
            let scopes: Vec<_> = policy
                .members
                .get(&person)
                .into_iter()
                .flat_map(|held| &held.scopes)
                .map(|entry| (path(&entry.scope), entry.role))
                .collect();
            let view = json!({
                "role": policy.whole_role_of(&person),
                "scopes": serde_json::to_value(scopes).unwrap(),
                "administrator": member.administrator,
                "name": member.name,
                "removed": member.removed,
            });
            (person, view)
        })
        .collect();
    let mut grants: Vec<_> = policy
        .grants
        .iter()
        .filter(|grant| !matches!(grant.grantee, Grantee::Device(_)))
        .map(|grant| {
            serde_json::to_value((
                &grant.grantee,
                path(&grant.node),
                &grant.kinds,
                &grant.answer,
            ))
            .unwrap()
            .to_string()
        })
        .collect();
    grants.sort();
    json!({
        "owner": policy.owner,
        "members": members,
        "custom_roles": policy.custom_roles,
        "assigned_roles": policy.assigned_roles,
        "everyone": policy.everyone.iter().map(|entry| (path(&entry.scope), entry.role)).collect::<Vec<_>>(),
        "grants": grants,
    })
}

/// A run brought back whole brings the workspace's people back with it: each member in the
/// place they held and under their name, the parts of it shared with someone, its own roles and
/// who holds them, and the grants given in it, the one an app's records stand on among them.
#[tokio::test(flavor = "multi_thread")]
async fn a_whole_restore_brings_back_its_members_roles_and_grants() {
    use crate::workspaces::{AddMemberRequest, MemberPlace};
    use tilo_action_policy::{Answer, Change, Grant, Grantee, TreePath};
    use tilo_action_types::KindSet;
    use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path(), None).await;
    let workspaces = setup.workspaces();
    let workspace = setup.workspace.as_str();
    let me = hex::encode(workspaces.device_cert().user_public_key);
    let (ada, grace, linus) = ([0xa1; 32], [0xb2; 32], [0xc3; 32]);
    for (person, place, name) in [
        (ada, MemberPlace::Role(Role::Editor), "Ada"),
        (grace, MemberPlace::Administrator, "Grace"),
        (linus, MemberPlace::Role(Role::Viewer), "Linus"),
    ] {
        workspaces
            .add_member(
                workspace,
                workspaces.device_cert(),
                AddMemberRequest {
                    request_id: rand::random(),
                    user_public_key: person,
                    place,
                    name: Some(name.to_owned()),
                },
            )
            .await
            .unwrap();
    }
    let change = |change: Change| async move {
        workspaces
            .commit_own_change(
                workspace,
                WorkspaceMembershipCommand::Member { change },
                None,
            )
            .await
            .unwrap();
    };
    change(Change::Grant(tilo_action_policy::roles::app_records_grant(
        workspace, APP, &me,
    )))
    .await;
    change(Change::Grant(Grant::new(
        "ada-comments",
        Grantee::person(hex::encode(ada)),
        TreePath::workspace(workspace).app(APP),
        KindSet::READ_UNDOABLE,
        Answer::Allow,
        Grantee::person(me.clone()),
    )))
    .await;
    change(Change::DefineRole {
        id: "reviewers".to_owned(),
        name: "Reviewers".to_owned(),
    })
    .await;
    change(Change::SetMemberCustomRole {
        person: hex::encode(linus),
        role: "reviewers".to_owned(),
        assigned: true,
    })
    .await;
    change(Change::SetScopedRole {
        grantee: Grantee::person(hex::encode([0xd4; 32])),
        scope: TreePath::workspace(workspace).app(APP),
        role: Some(Role::Commenter),
    })
    .await;
    let before = governance(&setup, workspace).await;
    assert_eq!(
        before["members"].as_object().unwrap().len(),
        5,
        "{before:#}"
    );

    let run = Setup::kept(setup.tick(night(0)).await).remove(0);
    setup
        .apply(BackupPlans::RESTORE_RUN.with((
            Id::from_raw(PLAN.to_owned()),
            run,
            "Studio, as it was".to_owned(),
            Vec::new(),
            night(0).saturating_add(20),
        )))
        .await;
    let ran = setup.tick(night(0).saturating_add(21)).await;
    let Ran::Restored(restored, _) = ran else {
        panic!("the run was not restored: {ran:?}");
    };
    let after = governance(&setup, &restored).await;
    assert_eq!(after, before, "before: {before:#}\nafter: {after:#}");
    setup.host.shutdown().await;
}

/// A whole restore made on a device that did not build a development build the run kept is
/// refused, as that build's install there is: only the device that built it brings its record
/// back. The refusal names that device by its key, in English and in German.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_does_not_bring_back_another_devices_development_build() {
    use crate::workspaces::tests::joined_copy::{desk_joins, home};
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(crate::workspaces::fixtures::TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let desk_keys = Arc::new(crate::workspaces::fixtures::TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, desk_keys).await;
    // The desk builds Notes and installs the build on its own copy.
    let desk_device = desk.workspaces().signing_device().cert.device_public_key;
    let dev_id = tilo_app_package::dev_app_id("so.tilo.notes", &desk_device);
    let build = tilo_peer_state::InstalledApp {
        release: tilo_peer_state::workspace_membership::AppRelease {
            app: dev_id.clone(),
            version: "0.1.0".into(),
            package: "11".repeat(32),
            publisher: hex::encode(desk_device),
            dev: true,
            ..Default::default()
        },
        installed_by: hex::encode(desk.workspaces().signing_device().cert.user_public_key),
        installed_at_ns: tilo_clock::unix_now_ns(),
    };
    desk.workspaces()
        .write_app_records(&workspace, vec![(dev_id.clone(), Some(build))], false)
        .await
        .expect("the desk installs its own build");
    tilo_test_env::within("the home device takes the desk's build in", async {
        while !home
            .workspaces()
            .app_versions(&workspace)
            .await
            .unwrap_or_default()
            .iter()
            .any(|installed| installed.release.app == dev_id)
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;

    let setup = Setup::on(home, workspace, None).await;
    let run = Setup::kept(setup.tick(night(0)).await).remove(0);
    setup
        .apply(BackupPlans::RESTORE_RUN.with((
            Id::from_raw(PLAN.to_owned()),
            run,
            "Studio, as it was".to_owned(),
            Vec::new(),
            night(0).saturating_add(20),
        )))
        .await;
    let ran = setup.tick(night(0).saturating_add(21)).await;
    let Ran::Failed(why) = ran else {
        panic!("another device's development build was restored: {ran:?}");
    };
    let device = tilo_app_package::trust::short_fingerprint(&hex::encode(desk_device));
    assert!(
        why.contains(&format!(
            "This Notes is a development build made on the device {device}. Only that device \
             can install, change or restore it."
        )),
        "{why}"
    );
    let mut words = tilo_history::FluentArgs::new();
    words.set("app", "Notes");
    words.set("device", device.clone());
    assert_eq!(
        crate::i18n::message(Some("de-DE"), "store-refused-dev-build", &words),
        format!(
            "Dieses Notes ist ein Entwicklungs-Build vom Gerät {device}. Nur dieses Gerät kann es \
             installieren, ändern oder wiederherstellen."
        )
    );
    desk.shutdown().await;
    setup.host.shutdown().await;
}
