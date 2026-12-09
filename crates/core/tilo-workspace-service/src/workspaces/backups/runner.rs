//! The devices that run the plans: each device of an owner reads the plans of the workspaces
//! it holds ([`Runner::tick`]) and claims the work due as a turn ([`crate::work`]).

mod membership;
mod restore;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use automerge::AutoCommit;
use serde_json::json;
use tilo_lock::RwLockRecover as _;
use tilo_resource::Id;
use tilo_workspace_backup::{
    BackupKey, Item, Listed, Progress, Repository, Run, RunSummary, Snapshot, Stop, What,
};
use tilo_workspace_backup::{Store, StoreError};

use super::plans::{BackupPlans, KeptRun, PLANS, Plan, ShownItem};

use super::super::Workspaces;
use super::super::person_workspace;
use crate::work::{self, Actor, NotTaken, Turn};

/// How often running work reads its plan again: whether a person asked it to stop, and to renew
/// its claim.
const WATCH_MS: u64 = 250;

/// How often at most the plan is told how far its work has got: every device of an owner reads
/// it from there, and each telling is a change of the plan's record.
const TELL_MS: i64 = 2_000;

/// How long after its last verification a plan's newest run is verified again by itself.
const VERIFY_EVERY_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// What a device that runs backups holds beside its workspaces: the storage accounts they
/// connect, and where a person sees the work.
pub trait Places: Send + Sync {
    /// The place `place` of the workspace `workspace`, opened: a drive or a device's folder at
    /// the folder itself.
    ///
    /// # Errors
    /// Why it does not open, in words a person reads.
    fn open(&self, workspace: &str, place: &Place) -> Result<Arc<dyn Store>, String>;

    /// The secret-sync key of this device's person, when the device holds their root: what an
    /// owner opens the backup with when every device of theirs was lost.
    fn secret_sync(&self) -> Option<tilo_seal::SecretKey> {
        None
    }

    /// The job `job` of this device, for the workspace `workspace`, moved: its record as it stands now.
    fn moved(&self, workspace: &str, job: &str, record: serde_json::Value) {
        let _ = (workspace, job, record);
    }

    /// Work of `plan` failed for `why`: tell this device's person.
    fn failed(&self, workspace: &str, plan: &Plan, why: &str) {
        let _ = (workspace, plan, why);
    }
}

/// Where a plan keeps its backup, as a [`Places`] opens it ([`Plan::place`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A connected storage account of the workspace, by its id.
    Account(String),
    /// A drive, by its file system's id, wherever it is plugged in.
    Drive(String),
    /// A folder of one device (hex), by its whole path there.
    Folder { device: String, path: String },
}

impl Place {
    /// Where `plan` keeps its backup, and the folder in that place its backup is in.
    #[must_use]
    pub fn of(plan: &Plan) -> (Self, String) {
        match plan.place.as_str() {
            "drive" => (Self::Drive(plan.account.clone()), plan.folder.clone()),
            "folder" => (
                Self::Folder {
                    device: plan.account.clone(),
                    path: plan.folder.clone(),
                },
                String::new(),
            ),
            _ => (Self::Account(plan.account.clone()), plan.folder.clone()),
        }
    }
}

/// Whether a device reaches where a plan keeps its backup.
#[derive(Debug)]
enum Reach {
    Here,
    /// Only another device does: the plan's folder is on it.
    Elsewhere,
    /// Not now: `why` as [`super::plans::WAITING`] says, `said` in the place's words.
    Missed {
        why: &'static str,
        said: String,
    },
}

/// The work a plan asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    /// Back up its workspaces, asked by a person when `by_hand`, for the moment `slot`.
    BackUp { slot: i64, by_hand: bool },
    /// Read a run back and check it, asked by a person when `by_hand`.
    Verify {
        slot: i64,
        run: String,
        by_hand: bool,
    },
    /// Bring a run back, as a person asked at `slot`.
    Restore { slot: i64 },
    /// Read a run back to show what it holds, as a person asked at `slot`.
    Browse { slot: i64, run: String },
}

impl Work {
    const fn op(&self) -> &'static str {
        match self {
            Self::BackUp { .. } => "backup",
            Self::Verify { .. } => "verify",
            Self::Restore { .. } => "restore",
            Self::Browse { .. } => "browse",
        }
    }

    /// The moment the work is for: a schedule's slot or a person's ask.
    const fn slot(&self) -> i64 {
        match self {
            Self::BackUp { slot, .. }
            | Self::Verify { slot, .. }
            | Self::Restore { slot }
            | Self::Browse { slot, .. } => *slot,
        }
    }

    /// The turn the work is claimed as: the same on every device, by the plan and the slot.
    /// Work a person asked for goes to the first device that sees it; work a schedule names goes
    /// to an always-on server first, and to any other device of an owner once the server did
    /// not take it.
    pub(in crate::workspaces) fn turn(&self, plan: &str) -> Turn {
        let (op, slot, by_hand) = match self {
            Self::BackUp { slot, by_hand } => ("back_up", *slot, *by_hand),
            Self::Verify { slot, by_hand, .. } => ("verify", *slot, *by_hand),
            Self::Restore { slot } => ("restore_run", *slot, true),
            Self::Browse { slot, .. } => ("browse_run", *slot, true),
        };
        let turn = Turn::once(
            format!("{}/{}#{op}", PLANS.0, PLANS.1),
            json!({ "plan": plan, "slot": slot }),
        )
        .about(PLANS.0, PLANS.1);
        if by_hand {
            turn
        } else {
            // Started by no device: the schedule is every device's at once.
            turn.started([0; 32], slot)
        }
    }
}

/// What a tick did with a plan's work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ran {
    /// It kept runs, by name.
    Kept(Vec<String>),
    /// It verified a run, which holds these problems.
    Verified(String, Vec<String>),
    /// It brought a run back into this workspace, in these steps (none for a new workspace).
    Restored(String, Vec<String>),
    /// It read a run back, which holds this many things.
    Browsed(String, usize),
    /// A person stopped it.
    Stopped,
    /// It failed, for this reason.
    Failed(String),
    /// Another device took it, or did it.
    NotTaken(String),
}

/// Runs the backup plans of the workspaces this device holds, as they come due.
pub struct Runner {
    workspaces: Workspaces,
    places: Arc<dyn Places>,
    /// The work under way here, by workspace and plan.
    running: Mutex<BTreeMap<(String, String), Arc<Stop>>>,
    /// The key this runner writes what it restores under, certified by this device as one of its
    /// workspace services, and listed by it as its backup runner: only a change it signs may bring
    /// a record back from a backup.
    signer: tokio::sync::Mutex<Option<Arc<super::super::MemberDevice>>>,
}

/// Why work did not finish.
enum Failure {
    Stopped,
    Failed(String),
}

impl From<tilo_workspace_backup::Error> for Failure {
    fn from(error: tilo_workspace_backup::Error) -> Self {
        match error {
            tilo_workspace_backup::Error::Stopped => Self::Stopped,
            other => Self::Failed(other.to_string()),
        }
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl Runner {
    #[must_use]
    pub fn new(workspaces: Workspaces, places: Arc<dyn Places>) -> Arc<Self> {
        Arc::new(Self {
            workspaces,
            places,
            running: Mutex::new(BTreeMap::new()),
            signer: tokio::sync::Mutex::new(None),
        })
    }

    /// The runner as it signs what it restores: its own key, certified by the device this service
    /// signs as under that device's certificate of now. The key is the device's signature of one
    /// fixed text, so the device has one runner, whichever process asks.
    async fn signer(&self) -> Result<Arc<super::super::MemberDevice>, Failure> {
        let device = self.workspaces.signing_device();
        let mut held = self.signer.lock().await;
        if let Some(runner) = held.as_ref()
            && runner.cert.issuer.as_deref() == Some(&device.cert)
        {
            return Ok(Arc::clone(runner));
        }
        let failed =
            |error: &dyn std::fmt::Display| Failure::Failed(format!("the backup runner: {error}"));
        let seed = device
            .signer
            .sign(b"tilo backup runner".to_vec())
            .await
            .map_err(|error| failed(&error))?;
        let key =
            ed25519_dalek::SigningKey::from_bytes(&blake3::derive_key("tilo backup runner", &seed));
        let mut cert = tilo_user_identity::prepare_service_cert(
            &device.cert,
            key.verifying_key().to_bytes(),
            "Backups",
            tilo_clock::unix_now_ns(),
        );
        tilo_user_identity::sign_device_cert_async(&mut cert, device.signer.as_ref())
            .await
            .map_err(|error| failed(&error))?;
        let runner = Arc::new(super::super::MemberDevice {
            cert,
            signer: Arc::new(key),
        });
        *held = Some(Arc::clone(&runner));
        drop(held);
        Ok(runner)
    }

    /// Do the work due at `now_ms` in every workspace this device holds whose owner its person
    /// is, one piece after another, and answer what each did.
    pub async fn tick(&self, now_ms: i64) -> Vec<((String, String), Ran)> {
        let person = self.workspaces.device_cert().user_public_key;
        let mut ran = Vec::new();
        for workspace in self.workspaces.ids().await {
            let workspace = workspace.to_string();
            if !self.workspaces.is_owner(&workspace, person).await {
                continue;
            }
            let Ok(plans) =
                person_workspace::read_on::<BackupPlans>(&self.workspaces, &workspace, PLANS).await
            else {
                continue;
            };
            for (id, plan) in plans.plans.iter() {
                let next = plan.next_slot(now_ms).unwrap_or(0);
                if next != plan.next_ms {
                    let kept = self
                        .apply(&workspace, BackupPlans::SCHEDULED.with((id.clone(), next)))
                        .await;
                    if let Err(error) = kept {
                        tracing::warn!(%workspace, plan = %id.as_str(), %error, "a plan's next run was not kept");
                    }
                }
                if let Some(work) = self.due(&workspace, id.as_str(), plan, now_ms).await {
                    match self.reaches(&workspace, plan).await {
                        Reach::Here => {}
                        // The folder is another device's: that one takes the turn.
                        Reach::Elsewhere => continue,
                        Reach::Missed { why, said } => {
                            // Another device that has the drive plugged in may take the turn;
                            // until one does, the plan says why this one did not.
                            self.missed(&workspace, id, plan, why, said, now_ms).await;
                            continue;
                        }
                    }
                    let did = self.work(&workspace, id.as_str(), plan, work, now_ms).await;
                    ran.push(((workspace.clone(), id.as_str().to_owned()), did));
                }
            }
        }
        ran
    }

    /// Whether this device reaches where `plan` keeps its backup: any device reaches a connected
    /// account, only the device of a folder reaches it, and a drive is reached where it is
    /// plugged in now.
    async fn reaches(&self, workspace: &str, plan: &Plan) -> Reach {
        let (place, _) = Place::of(plan);
        match &place {
            Place::Account(_) => return Reach::Here,
            Place::Folder { device, .. } if *device != self.device() => return Reach::Elsewhere,
            Place::Folder { .. } | Place::Drive(_) => {}
        }
        let places = Arc::clone(&self.places);
        let workspace = workspace.to_owned();
        let listed = tokio::task::spawn_blocking(move || {
            let opened = places
                .open(&workspace, &place)
                .map_err(StoreError::Refused)?;
            opened.list(&opened.root()).map(drop)
        })
        .await
        .unwrap_or_else(|error| Err(StoreError::Refused(error.to_string())));
        match listed {
            Ok(()) => Reach::Here,
            Err(StoreError::Unplugged) => Reach::Missed {
                why: "unplugged",
                said: String::new(),
            },
            Err(StoreError::Unanswered(said)) => Reach::Missed {
                why: "unanswered",
                said,
            },
            Err(error) => Reach::Missed {
                why: "refused",
                said: error.to_string(),
            },
        }
    }

    /// This device, as the plans name it (hex).
    fn device(&self) -> String {
        hex::encode(self.workspaces.device_cert().device_public_key)
    }

    /// Keep in `plan` that this device did not reach its place at `now_ms`, and why, once: a
    /// plan that says so already is left as it is.
    async fn missed(
        &self,
        workspace: &str,
        id: &Id,
        plan: &Plan,
        why: &'static str,
        said: String,
        now_ms: i64,
    ) {
        let device = self.device();
        let known = plan
            .waiting
            .get(&Id::from_raw(device.clone()))
            .is_some_and(|waiting| waiting.why == why && waiting.said == said);
        if known {
            return;
        }
        tracing::info!(%workspace, plan = %id.as_str(), why, %said, "a backup's place is not reached here");
        let kept = self
            .apply(
                workspace,
                BackupPlans::PLACE_MISSED.with((id.clone(), device, why.to_owned(), said, now_ms)),
            )
            .await;
        if let Err(error) = kept {
            tracing::warn!(%workspace, plan = %id.as_str(), %error, "why a backup did not run was not kept");
        }
    }

    /// The work `plan` asks for at `now_ms`, if any: verification first, then a backup.
    async fn due(&self, workspace: &str, id: &str, plan: &Plan, now_ms: i64) -> Option<Work> {
        let held = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&(workspace.to_owned(), id.to_owned()));
        if held {
            return None;
        }
        // Work a device began and never ended (it stopped as it ran) ends here, once its claim
        // is over: the turn's claim names whether that device still holds it.
        if !plan.working.is_empty() {
            let holder = self
                .workspaces
                .lease_holder(workspace, &plan.claim)
                .await
                .ok()
                .flatten();
            if holder.is_some() {
                return None;
            }
            self.ended(workspace, id).await;
        }
        if plan.account.is_empty() {
            return None;
        }
        if plan.restore_asked_ms > plan.restore_ended_ms {
            return Some(Work::Restore {
                slot: plan.restore_asked_ms,
            });
        }
        if plan.browse_asked_ms > plan.browsed_ms {
            return Some(Work::Browse {
                slot: plan.browse_asked_ms,
                run: plan.browse_run.clone(),
            });
        }
        if plan.verify_asked_ms > plan.verified_ms.max(plan.verify_ended_ms) {
            return Some(Work::Verify {
                slot: plan.verify_asked_ms,
                run: plan.verify_run.clone(),
                by_hand: true,
            });
        }
        if plan.asked_ms > plan.ended_ms {
            return Some(Work::BackUp {
                slot: plan.asked_ms,
                by_hand: true,
            });
        }
        if let Some(slot) = plan.due_slot(now_ms) {
            return Some(Work::BackUp {
                slot,
                by_hand: false,
            });
        }
        // A week after the last verification, or after the oldest run while none was made.
        let oldest = plan.runs.values().map(|run| run.at_ms).min().unwrap_or(0);
        let verified = plan.verified_ms.max(plan.verify_ended_ms).max(oldest);
        if !plan.paused
            && !plan.runs.is_empty()
            && now_ms.saturating_sub(verified) >= VERIFY_EVERY_MS
        {
            // One verification a week, at the slot the week names, so every device asks for
            // the same one.
            let slot = now_ms.saturating_sub(now_ms.rem_euclid(VERIFY_EVERY_MS));
            return Some(Work::Verify {
                slot,
                run: String::new(),
                by_hand: false,
            });
        }
        None
    }

    /// Take the turn of `work` and do it, keeping what came of it in the plan.
    async fn work(&self, workspace: &str, id: &str, plan: &Plan, work: Work, now_ms: i64) -> Ran {
        let person = hex::encode(self.workspaces.device_cert().user_public_key);
        let turn = work.turn(id).acting_as(Actor::Person(person));
        let claim = match work::takes_turn(&self.workspaces, workspace, &turn).await {
            Ok(claim) => claim,
            Err(NotTaken::Waiting { .. }) => {
                return Ran::NotTaken("waiting for a device earlier in the order".to_owned());
            }
            Err(not) => {
                // A turn done or taken elsewhere leaves this device's view of the plan behind
                // until it syncs; nothing is done here.
                return Ran::NotTaken(not.to_string());
            }
        };
        let device = hex::encode(self.workspaces.device_cert().device_public_key);
        let job = format!("backups-{id}-{now_ms}");
        let began = self
            .apply(
                workspace,
                BackupPlans::WORK_BEGAN.with((
                    tilo_resource::Id::from_raw(id.to_owned()),
                    work.op().to_owned(),
                    device.clone(),
                    format!("devices/{device}/jobs/{job}"),
                    turn.lease(),
                    now_ms,
                )),
            )
            .await;
        let stop = Arc::new(Stop::new());
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((workspace.to_owned(), id.to_owned()), Arc::clone(&stop));
        let done = match began {
            Ok(()) => {
                self.doing(
                    (workspace, id, plan),
                    &work,
                    (&job, now_ms),
                    (&claim, &stop),
                )
                .await
            }
            Err(why) => Err(Failure::Failed(why)),
        };
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(workspace.to_owned(), id.to_owned()));
        // Work ends at the moment it was due at, as every device reads the schedule, and never
        // before the ask it answers: a device whose clock is behind the asker's does not take
        // the same ask again.
        let at_ms = now_ms.max(work.slot());
        let (state, ran) = match done {
            Ok(ran) => ("done", ran),
            Err(Failure::Stopped) => ("cancelled", Ran::Stopped),
            Err(Failure::Failed(why)) => {
                self.failed(workspace, id, plan, &why, at_ms).await;
                ("failed", Ran::Failed(why))
            }
        };
        self.places.moved(
            workspace,
            &job,
            json!({ "id": job, "op": work.op(), "state": state, "detail": ran_detail(&ran) }),
        );
        if let Err(error) =
            work::keep_done(&self.workspaces, workspace, &turn, ran_detail(&ran)).await
        {
            tracing::warn!(%workspace, plan = %id, %error, "a backup's turn was not kept done");
        }
        claim.release().await;
        match (&work, &ran) {
            (Work::Verify { .. }, _) => self.verify_ended(workspace, id, at_ms).await,
            (Work::Restore { .. }, Ran::Restored(into, steps)) => {
                self.restore_ended(workspace, id, (into, steps, ""), at_ms)
                    .await;
            }
            (Work::Restore { .. }, Ran::Failed(why)) => {
                self.restore_ended(workspace, id, ("", &[], why), at_ms)
                    .await;
            }
            (Work::Restore { .. }, _) => {
                self.restore_ended(workspace, id, ("", &[], "it was stopped"), at_ms)
                    .await;
            }
            (Work::Browse { .. }, Ran::Browsed(..)) | (Work::BackUp { .. }, _) => {}
            (Work::Browse { run, .. }, _) => {
                self.browsed(workspace, id, run, Vec::new(), at_ms).await;
            }
        }
        self.ended_at(
            workspace,
            id,
            matches!(work, Work::BackUp { .. }).then_some(at_ms),
        )
        .await;
        ran
    }

    /// Do `work` as the job `job` begun at `began_ms`, under `claim`, stopping at `stop`.
    async fn doing(
        &self,
        (workspace, id, plan): (&str, &str, &Plan),
        work: &Work,
        (job, began_ms): (&str, i64),
        (claim, stop): (&work::Claim, &Arc<Stop>),
    ) -> Result<Ran, Failure> {
        let repository = self.opened(workspace, id, plan).await?;
        match work {
            Work::Restore { .. } => self.restore(plan, &repository).await,
            Work::Browse { run, slot } => {
                self.browse(workspace, id, &repository, run, (*slot).max(began_ms))
                    .await
            }
            Work::BackUp { by_hand, .. } => {
                let mut kept = Vec::new();
                for source in &plan.sources {
                    let snapshot = self.snapshot(id, plan, source, *by_hand, began_ms).await?;
                    let run = self
                        .watching(workspace, id, (job, began_ms), claim, stop, {
                            let repository = Arc::clone(&repository);
                            let signer = self.workspaces.inner.host.key.clone();
                            move |stop, progress| {
                                repository.back_up(snapshot, &signer, stop, progress)
                            }
                        })
                        .await?;
                    self.apply(workspace, BackupPlans::RUN_KEPT.with(run_kept(id, &run)))
                        .await?;
                    kept.push(run.summary.run);
                }
                let retention = plan.retention();
                let pruned = self
                    .watching(workspace, id, (job, began_ms), claim, stop, {
                        let repository = Arc::clone(&repository);
                        move |stop, _| repository.prune(&retention, stop)
                    })
                    .await?;
                let held = {
                    let repository = Arc::clone(&repository);
                    tokio::task::spawn_blocking(move || repository.runs())
                        .await
                        .map_err(|error| Failure::Failed(error.to_string()))??
                };
                tracing::info!(%workspace, plan = %id, runs = pruned.runs.len(), freed = pruned.freed_bytes, "a backup's retention collected what it keeps no more");
                self.apply(
                    workspace,
                    BackupPlans::RUNS_HELD.with((
                        tilo_resource::Id::from_raw(id.to_owned()),
                        held.runs
                            .iter()
                            .map(|run| run.summary.run.clone())
                            .collect(),
                        pruned.stored_bytes,
                        repository.description().id,
                    )),
                )
                .await?;
                Ok(Ran::Kept(kept))
            }
            Work::Verify { run, .. } => {
                let listing = {
                    let repository = Arc::clone(&repository);
                    tokio::task::spawn_blocking(move || repository.runs())
                        .await
                        .map_err(|error| Failure::Failed(error.to_string()))??
                };
                let mut problems: Vec<String> =
                    listing.problems.iter().map(ToString::to_string).collect();
                let chosen = if run.is_empty() {
                    listing.runs.first()
                } else {
                    listing.runs.iter().find(|held| &held.summary.run == run)
                };
                let Some(chosen) = chosen.cloned() else {
                    return Err(Failure::Failed(if problems.is_empty() {
                        "the backup holds no such run".to_owned()
                    } else {
                        problems.join("; ")
                    }));
                };
                let name = chosen.summary.run.clone();
                let verified = self
                    .watching(workspace, id, (job, began_ms), claim, stop, {
                        let repository = Arc::clone(&repository);
                        move |stop, progress| repository.verify(&chosen, stop, progress)
                    })
                    .await?;
                problems.extend(verified.problems.iter().map(ToString::to_string));
                self.apply(
                    workspace,
                    BackupPlans::VERIFIED.with((
                        tilo_resource::Id::from_raw(id.to_owned()),
                        name.clone(),
                        problems.clone(),
                        began_ms,
                    )),
                )
                .await?;
                Ok(Ran::Verified(name, problems))
            }
        }
    }

    /// The plan's backup, opened with its key (made the first time the plan runs), and sealed
    /// to this device's person too when the device holds their root.
    async fn opened(
        &self,
        workspace: &str,
        id: &str,
        plan: &Plan,
    ) -> Result<Arc<Repository>, Failure> {
        let key = self.backup_key(workspace, id, plan).await?;
        // Opening an account speaks to its provider: off the async threads, as every read of it.
        let (place, folder) = {
            let places = Arc::clone(&self.places);
            let workspace = workspace.to_owned();
            let (kept_in, path) = Place::of(plan);
            tokio::task::spawn_blocking(move || {
                let place = places.open(&workspace, &kept_in)?;
                let folder = folder_in(&place, &path).map_err(|error| error.to_string())?;
                Ok::<_, String>((place, folder))
            })
            .await
            .map_err(|error| Failure::Failed(error.to_string()))??
        };
        let slot = self.places.secret_sync().and_then(|secret| {
            Some((
                hex::encode(self.workspaces.device_cert().user_public_key),
                secret.public_key().ok()?,
            ))
        });
        let repository = tokio::task::spawn_blocking(move || {
            Repository::create(&place, &folder, key, slot.as_slice())
        })
        .await
        .map_err(|error| Failure::Failed(error.to_string()))??;
        Ok(Arc::new(repository))
    }

    /// Run `work` on a blocking thread, renewing `claim`, telling the job's progress, and
    /// stopping it once a person asks the plan to stop or the claim is lost.
    async fn watching<T: Send + 'static>(
        &self,
        workspace: &str,
        id: &str,
        (job, began_ms): (&str, i64),
        claim: &work::Claim,
        stop: &Arc<Stop>,
        work: impl FnOnce(&Stop, &mut dyn FnMut(&Progress)) -> tilo_workspace_backup::Result<T>
        + Send
        + 'static,
    ) -> Result<T, Failure> {
        let progress = Arc::new(Mutex::new(Progress::default()));
        let mut task = tokio::task::spawn_blocking({
            let (stop, progress) = (Arc::clone(stop), Arc::clone(&progress));
            move || {
                work(&stop, &mut |moved| {
                    *progress.lock().unwrap_or_else(PoisonError::into_inner) = *moved;
                })
            }
        });
        let mut told = (Progress::default(), 0_i64);
        loop {
            tokio::select! {
                done = &mut task => {
                    return done.map_err(|error| Failure::Failed(error.to_string()))?.map_err(Failure::from);
                }
                () = tokio::time::sleep(std::time::Duration::from_millis(WATCH_MS)) => {
                    if !claim.renew().await {
                        stop.stop();
                    }
                    let asked = person_workspace::read_on::<BackupPlans>(&self.workspaces, workspace, PLANS)
                        .await
                        .ok()
                        .and_then(|plans| plans.plans.get(&tilo_resource::Id::from_raw(id.to_owned())).map(|plan| plan.stop_asked_ms));
                    if asked.is_some_and(|asked| asked >= began_ms) {
                        stop.stop();
                    }
                    let moved = *progress.lock().unwrap_or_else(PoisonError::into_inner);
                    self.places.moved(workspace, job, json!({
                        "id": job,
                        "state": "running",
                        "progress": {
                            "items_done": moved.items_done,
                            "items": moved.items,
                            "bytes_done": moved.bytes_done,
                            "bytes": moved.bytes,
                            "sent_bytes": moved.sent_bytes,
                        },
                    }));
                    let now_ms = tilo_clock::unix_now_ms_i64();
                    if moved != told.0 && now_ms.saturating_sub(told.1) >= TELL_MS {
                        told = (moved, now_ms);
                        let telling = self.apply(workspace, BackupPlans::WORK_MOVED.with((
                            tilo_resource::Id::from_raw(id.to_owned()),
                            moved.items_done,
                            moved.items,
                            moved.bytes_done,
                            moved.bytes,
                        ))).await;
                        if let Err(error) = telling {
                            tracing::debug!(?error, "how far a backup got was not told");
                        }
                    }
                }
            }
        }
    }

    /// The plan's backup key: opened from the plan, or made, and kept there sealed to the
    /// workspace's owners, the first time the plan runs.
    async fn backup_key(
        &self,
        workspace: &str,
        id: &str,
        plan: &Plan,
    ) -> Result<BackupKey, Failure> {
        let owners = self.workspaces.owners_keys(workspace).await?;
        let field = key_field(id);
        if !plan.sealed_key.is_empty() {
            let opened = owners
                .open_private_field(&field, &plan.sealed_key)
                .map_err(|error| {
                    Failure::Failed(format!("the backup's key does not open: {error}"))
                })?;
            let bytes: [u8; 32] = opened
                .as_slice()
                .try_into()
                .map_err(|_| Failure::Failed("the backup's key is not one".to_owned()))?;
            return Ok(BackupKey::from_bytes(bytes));
        }
        let key = BackupKey::generate()?;
        let sealed = owners
            .seal_private_field(&field, key.expose())
            .map_err(|error| Failure::Failed(error.to_string()))?;
        self.apply(
            workspace,
            BackupPlans::KEY_MADE.with((tilo_resource::Id::from_raw(id.to_owned()), sealed)),
        )
        .await?;
        Ok(key)
    }

    /// What a run of `source` for the plan `id` keeps.
    async fn snapshot(
        &self,
        id: &str,
        plan: &Plan,
        source: &str,
        by_hand: bool,
        at_ms: i64,
    ) -> Result<Snapshot, Failure> {
        let (label, keep) = if by_hand {
            (plan.asked_label.clone(), plan.asked_keep)
        } else {
            (String::new(), false)
        };
        let read = self.workspaces.backup_items(source, &plan.only).await?;
        Ok(Snapshot {
            plan: id.to_owned(),
            workspace: source.to_owned(),
            workspace_name: read.name,
            label,
            keep,
            by_hand,
            at_ms,
            items: read.items,
            files: read.files,
        })
    }

    async fn apply(
        &self,
        workspace: &str,
        action: tilo_resource::Invoke<BackupPlans>,
    ) -> Result<(), String> {
        person_workspace::apply_on(&self.workspaces, workspace, PLANS, action).await
    }

    /// The plan's work ended, kept or not.
    async fn ended(&self, workspace: &str, id: &str) {
        self.ended_at(workspace, id, None).await;
    }

    async fn ended_at(&self, workspace: &str, id: &str, backed_up_ms: Option<i64>) {
        let ended = self
            .apply(
                workspace,
                BackupPlans::WORK_ENDED.with((
                    tilo_resource::Id::from_raw(id.to_owned()),
                    backed_up_ms.unwrap_or(0),
                )),
            )
            .await;
        if let Err(error) = ended {
            tracing::warn!(%workspace, plan = %id, %error, "a backup's end was not kept in its plan");
        }
    }

    async fn restore_ended(
        &self,
        workspace: &str,
        id: &str,
        (into, steps, why): (&str, &[String], &str),
        at_ms: i64,
    ) {
        let ended = self
            .apply(
                workspace,
                BackupPlans::RESTORE_ENDED.with((
                    tilo_resource::Id::from_raw(id.to_owned()),
                    into.to_owned(),
                    steps.to_vec(),
                    why.to_owned(),
                    at_ms,
                )),
            )
            .await;
        if let Err(error) = ended {
            tracing::warn!(%workspace, plan = %id, %error, "a restore's end was not kept in its plan");
        }
    }

    /// The plan's work failed at `at_ms` for `why`: kept in the plan, and the owners told.
    async fn failed(&self, workspace: &str, id: &str, plan: &Plan, why: &str, at_ms: i64) {
        let kept = self
            .apply(
                workspace,
                BackupPlans::WORK_FAILED.with((
                    tilo_resource::Id::from_raw(id.to_owned()),
                    why.to_owned(),
                    at_ms,
                )),
            )
            .await;
        if let Err(error) = kept {
            tracing::warn!(%workspace, plan = %id, %error, "a backup's failure was not kept in its plan");
        }
        self.places.failed(workspace, plan, why);
    }

    /// Read run `run` back from `repository` and keep what it holds in the plan, as at `at_ms`.
    async fn browse(
        &self,
        workspace: &str,
        id: &str,
        repository: &Arc<Repository>,
        run: &str,
        at_ms: i64,
    ) -> Result<Ran, Failure> {
        let shown = {
            let (repository, run) = (Arc::clone(repository), run.to_owned());
            tokio::task::spawn_blocking(move || shown_in(&repository, &run))
                .await
                .map_err(|error| Failure::Failed(error.to_string()))??
        };
        let count = shown.len();
        self.browsed(workspace, id, run, shown, at_ms).await;
        Ok(Ran::Browsed(run.to_owned(), count))
    }

    async fn browsed(
        &self,
        workspace: &str,
        id: &str,
        run: &str,
        shown: Vec<ShownItem>,
        at_ms: i64,
    ) {
        let kept = self
            .apply(
                workspace,
                BackupPlans::BROWSED.with((
                    tilo_resource::Id::from_raw(id.to_owned()),
                    run.to_owned(),
                    shown,
                    at_ms,
                )),
            )
            .await;
        if let Err(error) = kept {
            tracing::warn!(%workspace, plan = %id, %error, "what a run holds was not kept in its plan");
        }
    }

    async fn verify_ended(&self, workspace: &str, id: &str, at_ms: i64) {
        let ended = self
            .apply(
                workspace,
                BackupPlans::VERIFY_ENDED.with((tilo_resource::Id::from_raw(id.to_owned()), at_ms)),
            )
            .await;
        if let Err(error) = ended {
            tracing::warn!(%workspace, plan = %id, %error, "a verification's end was not kept in its plan");
        }
    }
}

/// What run `run` holds, as a person browsing it reads it: its records by app and name, and the
/// files of the workspace's folder. Its membership, governance and the content its records name
/// are the workspace's own, not things a person looks through.
fn shown_in(repository: &Repository, run: &str) -> Result<Vec<ShownItem>, Failure> {
    let listing = repository.runs()?;
    let run = listing
        .runs
        .iter()
        .find(|held| held.summary.run == run)
        .ok_or_else(|| Failure::Failed("the backup holds no such run".to_owned()))?;
    let body = repository.body(run)?;
    let mut shown: Vec<ShownItem> = body
        .entries
        .iter()
        .filter_map(|entry| match &entry.what {
            What::Document {
                app,
                kind,
                record,
                title,
                ..
            } if app != PLANS.0 => Some(ShownItem {
                kind: "record".to_owned(),
                app: app.clone(),
                title: title.clone(),
                path: format!("{app}/{kind}/{record}"),
                size: entry.size,
            }),
            _ => None,
        })
        .collect();
    shown.extend(body.files.iter().map(|file| {
        ShownItem {
            kind: if file.folder { "folder" } else { "file" }.to_owned(),
            app: String::new(),
            title: file
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&file.path)
                .to_owned(),
            path: file.path.clone(),
            size: file.size,
        }
    }));
    Ok(shown)
}

/// The name a document goes by, when its root holds one: its `title`, `name` or `label`.
fn title_of(document: &AutoCommit) -> String {
    use automerge::ReadDoc as _;
    for key in ["title", "name", "label"] {
        match document.get(automerge::ROOT, key) {
            Ok(Some((automerge::Value::Scalar(value), _))) => {
                if let automerge::ScalarValue::Str(text) = value.as_ref()
                    && !text.is_empty()
                {
                    return text.to_string();
                }
            }
            Ok(Some((automerge::Value::Object(automerge::ObjType::Text), at))) => {
                if let Ok(text) = document.text(&at)
                    && !text.is_empty()
                {
                    return text;
                }
            }
            _ => {}
        }
    }
    String::new()
}

/// The name a row goes by, when one of its fields holds one: its `title`, `name` or `label`.
fn row_title(row: &str) -> String {
    let Ok(resource) = serde_json::from_str::<collab_types::store::Resource>(row) else {
        return String::new();
    };
    ["title", "name", "label"]
        .into_iter()
        .find_map(|key| match resource.fields.get(key)? {
            collab_types::store::Cell::One(collab_types::store::Value::Text(text))
                if !text.is_empty() =>
            {
                Some(text.clone())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// The field the plan's sealed key is bound to.
fn key_field(plan: &str) -> String {
    format!("backup-key/{plan}")
}

fn ran_detail(ran: &Ran) -> serde_json::Value {
    match ran {
        Ran::Kept(runs) => json!({ "runs": runs }),
        Ran::Verified(run, problems) => json!({ "run": run, "problems": problems }),
        Ran::Restored(into, steps) => json!({ "restored_into": into, "steps": steps }),
        Ran::Browsed(run, count) => json!({ "run": run, "shown": count }),
        Ran::Stopped => json!({ "stopped": true }),
        Ran::Failed(why) => json!({ "failed": why }),
        Ran::NotTaken(why) => json!({ "not_taken": why }),
    }
}

fn run_kept(plan: &str, run: &Run) -> KeptRun {
    let RunSummary {
        run: name,
        workspace,
        workspace_name,
        label,
        keep,
        by_hand,
        at_ms,
        finished_ms,
        device,
        totals,
        ..
    } = run.summary.clone();
    KeptRun {
        plan: plan.to_owned(),
        run: name,
        workspace,
        workspace_name,
        at_ms,
        finished_ms,
        label,
        keep,
        by_hand,
        device,
        documents: totals.documents,
        files: totals.files,
        bytes: totals.bytes,
        sent_bytes: totals.sent_bytes,
    }
}

/// The folder `path` (`/` between its parts) of `place`, made where it is missing.
fn folder_in(place: &Arc<dyn Store>, path: &str) -> Result<String, tilo_workspace_backup::Error> {
    Ok(tilo_workspace_backup::Folder::root(place)
        .descend(path)?
        .id())
}

/// What a run of one workspace reads of it.
pub(super) struct Read {
    pub name: String,
    pub items: Vec<Item>,
    pub files: Vec<Listed>,
}

/// What membership record a backup keeps under which name.
pub(super) mod kept {
    /// The workspace's members, as its signed member list names them.
    pub const MEMBERS: &str = "members";
    /// The workspace's signed member list, which every member's device checks.
    pub const MEMBER_LOG: &str = "member-log";
    /// Its policy: who holds which role over which part of it, and every grant given in it.
    pub const POLICY: &str = "policy";
    /// The keys its files were sealed under.
    pub const FILES_KEYS: &str = "files-keys";
    /// The keys its vault was sealed under.
    pub const VAULT_KEYS: &str = "vault-keys";
}

impl Workspaces {
    /// The keys of the key group of `workspace`'s owners, which only their devices hold: what a
    /// plan's backup key is sealed under.
    async fn owners_keys(&self, workspace: &str) -> Result<key_group::ContentKeys, String> {
        let readers = format!(
            "{}{}",
            collab_types::ROLE_READERS,
            tilo_action_policy::Role::Owner.key()
        );
        let route = collab_types::DocumentRoute {
            app_id: PLANS.0.to_owned(),
            cluster_id: workspace.to_owned(),
            document: format!("{}/{}#0", collab_types::reader_set_name(&readers), PLANS.1),
        };
        Box::pin(self.own_route_keys_read_by(&route, Some(&readers), true))
            .await
            .unwrap_or_else(
                || Err("this device holds no keys of the workspace's owners".to_owned()),
            )
    }

    /// Every record of `workspace` (of the apps or kinds `only` names, every one when empty)
    /// with its whole history, the content they name, its files, its membership and governance,
    /// and the keys its files and vault are sealed under: what a run of it keeps.
    async fn backup_items(&self, workspace: &str, only: &[String]) -> Result<Read, String> {
        let (documents, kinds) = self
            .forked(workspace, true)
            .await
            .map_err(|not| format!("{}: {}", not.part, not.why))?;
        let rows = self.stored_rows(workspace).await?;
        let wanted = |app: &str, kind: &str| {
            only.is_empty()
                || only
                    .iter()
                    .any(|wanted| wanted == app || *wanted == format!("{app}/{kind}"))
        };
        let documents: Vec<((String, String), Vec<u8>)> = documents
            .into_iter()
            .filter(|((app, record), _)| {
                let kind = kinds.get(&(app.clone(), record.clone()));
                wanted(app, kind.map_or("", String::as_str))
            })
            .collect();
        // Each record by its app and id: its kind, its row and its row's heads, and its content
        // document, of the records that have one.
        let mut records = Records::new();
        // The content the rows name, beside what the content documents name.
        let mut row_named = Vec::new();
        for (route, kind, resource, heads) in rows {
            if wanted(&route.0, &kind) {
                row_named.extend(resource.fields.values().filter_map(|cell| {
                    match cell {
                        collab_types::store::Cell::One(collab_types::store::Value::Text(text)) => {
                            text.strip_prefix(tilo_content::BLOB_SCHEME)
                                .map(str::to_owned)
                        }
                        _ => None,
                    }
                }));
                let row = serde_json::to_string(&resource).map_err(|error| error.to_string())?;
                records.insert(route, (kind, Some((row, heads)), Vec::new()));
            }
        }
        for (route, bytes) in &documents {
            let kind = kinds.get(route).cloned().unwrap_or_default();
            records
                .entry(route.clone())
                .or_insert_with(|| (kind, None, Vec::new()))
                .2
                .clone_from(bytes);
        }
        let summary = self
            .summary(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let mut items = record_items(records);
        let mut files = Vec::new();
        let content = self.inner.branch_content.read_recover().clone();
        if let Some(content) = content {
            let (named, listed) = {
                let (content, workspace) = (Arc::clone(&content), workspace.to_owned());
                let documents = documents.clone();
                tokio::task::spawn_blocking(move || {
                    let named = content.named(&workspace, &documents, &row_named)?;
                    Ok::<_, String>((named, content.files(&documents)))
                })
                .await
                .map_err(|error| error.to_string())??
            };
            files = listed
                .into_iter()
                .map(|(path, size, folder, content)| Listed {
                    path,
                    size,
                    folder,
                    content,
                })
                .collect();
            for (address, size) in named {
                let (content, source, kept) =
                    (Arc::clone(&content), workspace.to_owned(), address.clone());
                items.push(Item {
                    what: What::Content {
                        app: String::new(),
                        hash: address,
                    },
                    size,
                    open: Box::new(move || {
                        content.open(&source, &kept).ok_or_else(|| {
                            std::io::Error::new(
                                std::io::ErrorKind::NotFound,
                                "this device keeps it no more",
                            )
                        })
                    }),
                });
            }
        }
        items.extend(self.membership_items(workspace, &summary).await?);
        Ok(Read {
            name: summary.name,
            items,
            files,
        })
    }

    /// The membership of `workspace` a run keeps, and the keys its files and its vault are
    /// sealed under.
    async fn membership_items(
        &self,
        workspace: &str,
        summary: &crate::workspaces::WorkspaceSummary,
    ) -> Result<Vec<Item>, String> {
        let mut items = Vec::new();
        let members = serde_json::to_vec(&summary.members).map_err(|error| error.to_string())?;
        items.push(Item::bytes(
            What::Governance {
                name: kept::MEMBERS.to_owned(),
            },
            members,
        ));
        if let Some(policy) = self.policy_of(workspace).await {
            items.push(Item::bytes(
                What::Governance {
                    name: kept::POLICY.to_owned(),
                },
                serde_json::to_vec(&policy).map_err(|error| error.to_string())?,
            ));
        }
        let member_log = {
            let held = self
                .workspace(workspace)
                .await
                .map_err(|error| error.to_string())?;
            let held = held.lock().await;
            held.peer()
                .admitted_workspace()
                .map(|document| document.clone().save())
        };
        if let Some(member_log) = member_log {
            items.push(Item::bytes(
                What::Governance {
                    name: kept::MEMBER_LOG.to_owned(),
                },
                member_log,
            ));
        }
        let files_route = collab_types::DocumentRoute {
            app_id: tilo_app_id::apps::FILE_EXPLORER.to_owned(),
            cluster_id: workspace.to_owned(),
            document: collab_types::person_document_id(collab_types::FILES_TREE_KIND),
        };
        if let Some(Ok(keys)) = self.own_route_keys(&files_route, false).await
            && let Ok(bytes) = keys.to_bytes()
        {
            items.push(Item::bytes(
                What::Governance {
                    name: kept::FILES_KEYS.to_owned(),
                },
                bytes.to_vec(),
            ));
        }
        if let Ok(keys) = self.vault_keys(workspace, false).await
            && let Ok(bytes) = keys.to_bytes()
        {
            items.push(Item::bytes(
                What::Governance {
                    name: kept::VAULT_KEYS.to_owned(),
                },
                bytes.to_vec(),
            ));
        }
        Ok(items)
    }
}

/// Each record by its app and id: its kind, its row (as JSON) and the heads of the document the
/// row is kept in, and its content document, empty for a record that has none.
type Records = BTreeMap<(String, String), (String, Option<(String, Vec<String>)>, Vec<u8>)>;

/// The items a run keeps of `records`.
fn record_items(records: Records) -> Vec<Item> {
    let mut items = Vec::with_capacity(records.len().saturating_add(4));
    for ((app, record), (kind, row, bytes)) in records {
        let (mut title, mut heads) = if bytes.is_empty() {
            (String::new(), Vec::new())
        } else {
            AutoCommit::load(&bytes)
                .map(|mut document| {
                    let heads: Vec<String> = document
                        .get_heads()
                        .iter()
                        .map(ToString::to_string)
                        .collect();
                    (title_of(&document), heads)
                })
                .unwrap_or_default()
        };
        let row = row.map_or_else(String::new, |(row, row_heads)| {
            heads.extend(row_heads);
            if title.is_empty() {
                title = row_title(&row);
            }
            row
        });
        items.push(Item::bytes(
            What::Document {
                app,
                kind,
                record,
                title,
                heads,
                row,
            },
            bytes,
        ));
    }
    items
}
