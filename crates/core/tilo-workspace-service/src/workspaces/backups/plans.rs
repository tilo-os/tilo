//! The workspace's backup plans: a record of the workspace, with a typed action for every
//! change, so a person, an agent and an automation set a plan the same way, and every change has
//! an author, a history and an undo. Only the workspace's owners act on it
//! ([`super::super::system_records`] declares it governed).
//!
//! A plan says which workspaces it keeps, where (a folder in a connected storage account, on a
//! drive the person plugs in, or on one of their devices), how often and how long. What the devices did with it (the runs they kept, the last
//! failure, what a verification found) is written back into the same record by the device that
//! did it, so every device and every view reads one plan.

use tilo_resource::{Collection, Id, Model, Refusal, resource};

/// The record the plans are kept in: one per workspace, of the app that publishes them.
pub const PLANS: (&str, &str) = ("so.tilo.backups.plans", "plans");

/// The most of each class a plan keeps.
pub const MAX_KEPT: u32 = 999;

/// Where a plan keeps its backup ([`Plan::place`]): in a connected storage account (`""`), on a
/// drive wherever it is plugged in, or in a folder of one device.
pub const PLACES: [&str; 3] = ["", "drive", "folder"];

/// How often a plan runs by itself: never (a person runs it), or every hour, day or week.
pub const EVERY: [&str; 4] = ["", "hourly", "daily", "weekly"];

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;
const WEEK_MS: i64 = 7 * DAY_MS;

/// The workspace's backup plans, by id.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct BackupPlans {
    pub plans: Collection<Plan>,
}

/// One plan: these workspaces, to this place, this often, kept this long.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Plan {
    /// What people call it.
    pub name: String,
    /// The workspaces it keeps, by id.
    pub sources: Vec<String>,
    /// The kinds of record it narrows them to (`app` or `app/kind`); everything when empty.
    pub only: Vec<String>,
    /// What kind of place it keeps them on ([`PLACES`]).
    pub place: String,
    /// Which one: a connected storage account by its id among the workspace's accounts, a drive
    /// by its file system's id, or the device holding the folder (hex). And the name it goes by.
    pub account: String,
    pub account_name: String,
    /// The folder there, `/` between its parts: in the account or on the drive, or the folder's
    /// whole path on the device.
    pub folder: String,
    /// How often it runs by itself ([`EVERY`]).
    pub every: String,
    /// When in the hour (`hourly`) or day it runs, in minutes, at the zone `zone_minutes` east of
    /// UTC that the person who set it was in.
    pub at_minute: u32,
    /// The day of a weekly run, Monday as 0.
    pub weekday: u32,
    pub zone_minutes: i64,
    /// How many runs of each class it keeps, per workspace.
    pub hourly: u32,
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
    /// Whether its schedule is held: it runs only when asked.
    pub paused: bool,
    /// The backup on the place, by the id its description carries, once one was made.
    pub repository: String,
    /// The backup's key, sealed under the key group of the workspace's owners: only their
    /// devices open it.
    pub sealed_key: String,
    /// When a person last asked for a run now, ms since the epoch, with the name they gave it
    /// and whether it is kept until removed.
    pub asked_ms: i64,
    pub asked_label: String,
    pub asked_keep: bool,
    /// When a person last asked for a verification, and of which run (empty for the newest).
    pub verify_asked_ms: i64,
    pub verify_run: String,
    /// When a person last asked the work under way to stop.
    pub stop_asked_ms: i64,
    /// What a person last asked to bring back, and when: the run, and either a new workspace of
    /// that name (`restore_records` empty) or these records (`app/kind/id`) into the workspace
    /// the run kept, each back as it stood then.
    pub restore_asked_ms: i64,
    pub restore_run: String,
    pub restore_name: String,
    pub restore_records: Vec<String>,
    /// When the last restore ended, the workspace it made or brought records back into, and
    /// why it failed (empty when it did not).
    pub restore_ended_ms: i64,
    pub restored_into: String,
    pub restore_failure: String,
    /// The steps the last restore of chosen records took, by invocation: what an undo of it
    /// takes back.
    pub restore_steps: Vec<String>,
    /// The work under way: `backup`, `verify` or `prune`, the device doing it (hex), its job's
    /// record (`devices/<device>/jobs/<job>`) and when it began. Empty while nothing goes.
    pub working: String,
    pub working_on: String,
    pub job: String,
    pub began_ms: i64,
    /// How far the work under way has got, as the device doing it last told: the items done of
    /// all it goes through, and their bytes.
    pub done_items: u64,
    pub total_items: u64,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// The lease the device at work holds while it works: once it is over, the work is.
    pub claim: String,
    /// The devices that found the plan's work due and could not reach where it keeps its
    /// backup, by device (hex), until work on it begins.
    pub waiting: Collection<Waiting>,
    /// When the newest kept run was made.
    pub last_ms: i64,
    /// When the schedule next runs the plan, as the devices that run it last worked it out;
    /// 0 while it is run by hand or held.
    pub next_ms: i64,
    /// When a backup last ended, kept, failed or stopped: a schedule's slot or a person's ask
    /// before it was answered.
    pub ended_ms: i64,
    /// When a verification last ended, whatever it found.
    pub verify_ended_ms: i64,
    /// The last failure, in words a person reads, and when; cleared by the next run that
    /// finishes.
    pub failure: String,
    pub failed_ms: i64,
    /// What the place holds of the backup, in bytes.
    pub stored_bytes: u64,
    /// When the backup was last verified, and the pieces found missing or altered then.
    pub verified_ms: i64,
    pub problems: Vec<String>,
    /// The runs the backup holds, newest first.
    pub runs: Collection<RunRow>,
    /// The run a person asked to look into, and when; what it holds once a device read it
    /// back, and which run that is.
    pub browse_asked_ms: i64,
    pub browse_run: String,
    pub browsed_ms: i64,
    pub browsed_run: String,
    pub listing: Collection<Shown>,
}

/// Why a device could not reach where a plan keeps its backup when its work was due.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Waiting {
    /// `unplugged`: the drive is not plugged into it; `unanswered`: nothing on it answered for
    /// the place (nobody is signed in there); `refused`: the place refused, as `said` tells.
    pub why: String,
    pub said: String,
    /// When it first found it so.
    pub since_ms: i64,
}

/// What [`Waiting::why`] says.
pub const WAITING: [&str; 3] = ["unplugged", "unanswered", "refused"];

/// One thing a run holds, as a person browsing it reads it.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct Shown {
    /// `record`, `file` or `folder`.
    pub kind: String,
    /// The app a record is of; empty for a file.
    pub app: String,
    /// What it is called.
    pub title: String,
    /// A record as `app/kind/id`, which a restore names it by; a file's path in the folder.
    pub path: String,
    pub size: u64,
}

/// One thing a run holds, as the device that read it writes it into the plan.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct ShownItem {
    pub kind: String,
    pub app: String,
    pub title: String,
    pub path: String,
    pub size: u64,
}

/// One run the backup holds.
#[derive(Model, Default, Debug, Clone, PartialEq)]
pub struct RunRow {
    /// The workspace it keeps, and the name it went by.
    pub workspace: String,
    pub workspace_name: String,
    pub at_ms: i64,
    pub finished_ms: i64,
    /// The name a person gave it, and whether it is kept until removed.
    pub label: String,
    pub keep: bool,
    /// Whether a person asked for it.
    pub by_hand: bool,
    /// The device that made it (hex).
    pub device: String,
    pub documents: u64,
    pub files: u64,
    pub bytes: u64,
    /// What it sent: what the place did not hold yet.
    pub sent_bytes: u64,
    /// Whether its last verification found it damaged.
    pub damaged: bool,
}

/// What a new plan says.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct PlanSettings {
    /// Its id.
    pub id: String,
    pub name: String,
    /// The workspaces it keeps, by id.
    pub sources: Vec<String>,
    /// Where it keeps them ([`Plan::place`], [`Plan::account`]), and the place's name.
    pub place: String,
    pub account: String,
    pub account_name: String,
    /// The folder there ([`Plan::folder`]).
    pub folder: String,
    /// How often ([`EVERY`]), when, and in what zone.
    pub every: String,
    pub at_minute: u32,
    pub weekday: u32,
    pub zone_minutes: i64,
    /// How many of each class it keeps.
    pub hourly: u32,
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

/// A run a device kept, as it writes it into the plan.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, tilo_resource::JsonSchema,
)]
pub struct KeptRun {
    /// The plan that kept it.
    pub plan: String,
    /// The run, by its id in the backup.
    pub run: String,
    pub workspace: String,
    pub workspace_name: String,
    pub at_ms: i64,
    pub finished_ms: i64,
    pub label: String,
    pub keep: bool,
    pub by_hand: bool,
    pub device: String,
    pub documents: u64,
    pub files: u64,
    pub bytes: u64,
    pub sent_bytes: u64,
}

impl From<&KeptRun> for RunRow {
    fn from(kept: &KeptRun) -> Self {
        Self {
            workspace: kept.workspace.clone(),
            workspace_name: kept.workspace_name.clone(),
            at_ms: kept.at_ms,
            finished_ms: kept.finished_ms,
            label: kept.label.clone(),
            keep: kept.keep,
            by_hand: kept.by_hand,
            device: kept.device.clone(),
            documents: kept.documents,
            files: kept.files,
            bytes: kept.bytes,
            sent_bytes: kept.sent_bytes,
            damaged: false,
        }
    }
}

fn check_schedule(every: &str, at_minute: u32, weekday: u32) -> Result<(), Refusal> {
    if !EVERY.contains(&every) {
        return Err(Refusal::new(
            "a plan runs by hand, or every hour, day or week",
        ));
    }
    if at_minute >= 24 * 60 || (every == "hourly" && at_minute >= 60) {
        return Err(Refusal::new("that is no time of day"));
    }
    if weekday > 6 {
        return Err(Refusal::new("a week has seven days, Monday first"));
    }
    Ok(())
}

fn check_kept(counts: [u32; 4]) -> Result<(), Refusal> {
    if counts.iter().any(|count| *count > MAX_KEPT) {
        return Err(Refusal::new(format!(
            "a plan keeps at most {MAX_KEPT} runs of each class"
        )));
    }
    Ok(())
}

fn check_place(place: &str, account: &str, folder: &str) -> Result<(), Refusal> {
    if !PLACES.contains(&place) {
        return Err(Refusal::new(
            "a backup is kept in a connected account, on a drive or in a folder of a device",
        ));
    }
    if account.is_empty() {
        return Err(Refusal::new("choose where the backup is kept"));
    }
    if folder.split('/').any(|part| part == "..") {
        return Err(Refusal::new("the folder is inside the place"));
    }
    if place == "folder" && !folder.starts_with('/') {
        return Err(Refusal::new(
            "a folder of a device is named by its whole path",
        ));
    }
    Ok(())
}

impl BackupPlans {
    fn plan(&mut self, plan: &Id) -> Result<&mut Plan, Refusal> {
        self.plans
            .get_mut(plan)
            .ok_or_else(|| Refusal::new("there is no such plan"))
    }
}

#[resource(kind = "tilo.backups.plans", read_content = tilo_resource::read::fields)]
impl BackupPlans {
    /// Make a backup plan: these workspaces, to this place, this often, kept this long.
    #[action]
    pub fn make_plan(&mut self, #[param(flatten)] plan: PlanSettings) -> Result<(), Refusal> {
        if plan.id.is_empty() {
            return Err(Refusal::new("a plan has an id"));
        }
        if plan.sources.is_empty() {
            return Err(Refusal::new("choose the workspaces it keeps"));
        }
        check_place(&plan.place, &plan.account, &plan.folder)?;
        check_schedule(&plan.every, plan.at_minute, plan.weekday)?;
        check_kept([plan.hourly, plan.daily, plan.weekly, plan.monthly])?;
        let id = Id::from_raw(plan.id.clone());
        if self.plans.get(&id).is_some() {
            return Err(Refusal::new("a plan of that id exists"));
        }
        let name = if plan.name.trim().is_empty() {
            plan.account_name.clone()
        } else {
            plan.name.trim().to_owned()
        };
        self.plans.push(
            id,
            Plan {
                name,
                sources: plan.sources,
                place: plan.place,
                account: plan.account,
                account_name: plan.account_name,
                folder: plan.folder,
                every: plan.every,
                at_minute: plan.at_minute,
                weekday: plan.weekday,
                zone_minutes: plan.zone_minutes,
                hourly: plan.hourly,
                daily: plan.daily,
                weekly: plan.weekly,
                monthly: plan.monthly,
                ..Plan::default()
            },
        );
        Ok(())
    }

    /// Keep the plan's backups in another place: a new backup starts there.
    #[action]
    pub fn set_place(
        &mut self,
        plan: Id,
        place: String,
        account: String,
        account_name: String,
        folder: String,
    ) -> Result<(), Refusal> {
        check_place(&place, &account, &folder)?;
        let kept = self.plan(&plan)?;
        if kept.place != place || kept.account != account || kept.folder != folder {
            kept.repository.clear();
            kept.sealed_key.clear();
            kept.runs = Collection::default();
            kept.stored_bytes = 0;
            kept.last_ms = 0;
            kept.problems.clear();
        }
        kept.place = place;
        kept.account = account;
        kept.account_name = account_name;
        kept.folder = folder;
        Ok(())
    }

    /// Run the plan by hand, or every hour, day or week at a time.
    #[action]
    pub fn set_schedule(
        &mut self,
        plan: Id,
        every: String,
        at_minute: u32,
        weekday: u32,
        zone_minutes: i64,
    ) -> Result<(), Refusal> {
        check_schedule(&every, at_minute, weekday)?;
        let kept = self.plan(&plan)?;
        kept.every = every;
        kept.at_minute = at_minute;
        kept.weekday = weekday;
        kept.zone_minutes = zone_minutes;
        Ok(())
    }

    /// Keep these many runs of each class.
    #[action]
    pub fn set_retention(
        &mut self,
        plan: Id,
        hourly: u32,
        daily: u32,
        weekly: u32,
        monthly: u32,
    ) -> Result<(), Refusal> {
        check_kept([hourly, daily, weekly, monthly])?;
        let kept = self.plan(&plan)?;
        kept.hourly = hourly;
        kept.daily = daily;
        kept.weekly = weekly;
        kept.monthly = monthly;
        Ok(())
    }

    /// Keep one more run of a class: `hourly`, `daily`, `weekly` or `monthly`.
    #[action]
    pub fn keep_more(&mut self, plan: Id, class: String) -> Result<(), Refusal> {
        let count = self.plan(&plan)?.class(&class)?;
        *count = count.saturating_add(1).min(MAX_KEPT);
        Ok(())
    }

    /// Keep one fewer run of a class.
    #[action]
    pub fn keep_fewer(&mut self, plan: Id, class: String) -> Result<(), Refusal> {
        let count = self.plan(&plan)?.class(&class)?;
        *count = count.saturating_sub(1);
        Ok(())
    }

    /// Keep these workspaces, narrowed to these kinds of record (all of each when empty).
    #[action]
    pub fn set_sources(
        &mut self,
        plan: Id,
        sources: Vec<String>,
        only: Vec<String>,
    ) -> Result<(), Refusal> {
        if sources.is_empty() {
            return Err(Refusal::new("choose the workspaces it keeps"));
        }
        let kept = self.plan(&plan)?;
        kept.sources = sources;
        kept.only = only;
        Ok(())
    }

    /// Call the plan `name`.
    #[action]
    pub fn rename_plan(&mut self, plan: Id, name: String) -> Result<(), Refusal> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Refusal::new("a plan has a name"));
        }
        name.clone_into(&mut self.plan(&plan)?.name);
        Ok(())
    }

    /// Hold the plan's schedule, or let it run again.
    #[action]
    pub fn pause_plan(&mut self, plan: Id, paused: bool) -> Result<(), Refusal> {
        self.plan(&plan)?.paused = paused;
        Ok(())
    }

    /// Stop keeping the plan. What it kept stays on the place.
    #[action(destructive)]
    pub fn remove_plan(&mut self, plan: Id) -> Result<(), Refusal> {
        self.plans
            .remove(&plan)
            .map(drop)
            .ok_or_else(|| Refusal::new("there is no such plan"))
    }

    /// Back the workspaces up now, under the name `label` (empty for none), kept until removed
    /// when `keep`.
    #[action]
    pub fn back_up_now(
        &mut self,
        plan: Id,
        asked_ms: i64,
        label: String,
        keep: bool,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        if !kept.working.is_empty() {
            return Err(Refusal::new("the plan is at work already"));
        }
        kept.asked_ms = asked_ms;
        label.trim().clone_into(&mut kept.asked_label);
        kept.asked_keep = keep;
        Ok(())
    }

    /// Read run `run` (the newest when empty) back from the place and check every piece of it.
    #[action]
    pub fn verify_now(&mut self, plan: Id, asked_ms: i64, run: String) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        if !kept.working.is_empty() {
            return Err(Refusal::new("the plan is at work already"));
        }
        kept.verify_asked_ms = asked_ms;
        kept.verify_run = run;
        Ok(())
    }

    /// Bring run `run` back: as a new workspace called `name`, or, when `records` names any
    /// (`app/kind/id`), just those records into the workspace it kept, as they stood then, in
    /// one step an undo takes back.
    #[action]
    pub fn restore_run(
        &mut self,
        plan: Id,
        run: String,
        name: String,
        records: Vec<String>,
        asked_ms: i64,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        if !kept.working.is_empty() {
            return Err(Refusal::new("the plan is at work already"));
        }
        if kept.runs.get(&Id::from_raw(run.clone())).is_none() {
            return Err(Refusal::new("the backup holds no such run"));
        }
        if records.is_empty() && name.trim().is_empty() {
            return Err(Refusal::new("a new workspace has a name"));
        }
        if records
            .iter()
            .any(|record| record.splitn(3, '/').count() != 3)
        {
            return Err(Refusal::new("a record is named by its app, kind and id"));
        }
        kept.restore_asked_ms = asked_ms;
        kept.restore_run = run;
        name.trim().clone_into(&mut kept.restore_name);
        kept.restore_records = records;
        Ok(())
    }

    /// Read run `run` back from the place, to show what it holds.
    #[action]
    pub fn browse_run(&mut self, plan: Id, run: String, asked_ms: i64) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        if kept.runs.get(&Id::from_raw(run.clone())).is_none() {
            return Err(Refusal::new("the backup holds no such run"));
        }
        kept.browse_asked_ms = asked_ms;
        kept.browse_run = run;
        Ok(())
    }

    /// A device read run `run` back at `at_ms`: it holds `shown`.
    #[action(housekeeping)]
    pub fn browsed(
        &mut self,
        plan: Id,
        run: String,
        shown: Vec<ShownItem>,
        at_ms: i64,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.browsed_ms = kept.browsed_ms.max(at_ms);
        kept.browsed_run = run;
        kept.listing = Collection::default();
        for item in shown {
            let id = Id::from_raw(format!("{}:{}", item.kind, item.path));
            kept.listing.push(
                id,
                Shown {
                    kind: item.kind,
                    app: item.app,
                    title: item.title,
                    path: item.path,
                    size: item.size,
                },
            );
        }
        Ok(())
    }

    /// A restore ended at `at_ms`, into the workspace `into` in the steps `steps`, or failed
    /// for `failure`.
    #[action(housekeeping)]
    pub fn restore_ended(
        &mut self,
        plan: Id,
        into: String,
        steps: Vec<String>,
        failure: String,
        at_ms: i64,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.restore_ended_ms = kept.restore_ended_ms.max(at_ms);
        kept.restored_into = into;
        kept.restore_steps = steps;
        kept.restore_failure = failure;
        Ok(())
    }

    /// Stop the work under way. What it sent stays unused, and the next prune collects it.
    #[action]
    pub fn stop_work(&mut self, plan: Id, asked_ms: i64) -> Result<(), Refusal> {
        self.plan(&plan)?.stop_asked_ms = asked_ms;
        Ok(())
    }

    /// A device began `working` on the plan, as the job `job`, under the lease `claim`.
    #[action(housekeeping)]
    pub fn work_began(
        &mut self,
        plan: Id,
        working: String,
        device: String,
        job: String,
        claim: String,
        at_ms: i64,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.working = working;
        kept.working_on = device;
        kept.job = job;
        kept.claim = claim;
        kept.began_ms = at_ms;
        kept.waiting.retain(|_, _| false);
        kept.done_items = 0;
        kept.total_items = 0;
        kept.done_bytes = 0;
        kept.total_bytes = 0;
        Ok(())
    }

    /// A backup's work got further.
    ///
    /// The work under way got this far: `done_items` of `total_items`, `done_bytes` of
    /// `total_bytes`.
    #[action(housekeeping)]
    pub fn work_moved(
        &mut self,
        plan: Id,
        done_items: u64,
        total_items: u64,
        done_bytes: u64,
        total_bytes: u64,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        if kept.working.is_empty() {
            // Told after the work ended: nothing goes any more.
            return Ok(());
        }
        kept.done_items = done_items;
        kept.total_items = total_items;
        kept.done_bytes = done_bytes;
        kept.total_bytes = total_bytes;
        Ok(())
    }

    /// A device could not reach the backup's place.
    ///
    /// The device `device` (hex) found the plan's work due at `at_ms` and could not reach where
    /// it keeps its backup: `why` is one of [`WAITING`], `said` the place's own words.
    #[action(housekeeping)]
    pub fn place_missed(
        &mut self,
        plan: Id,
        device: String,
        why: String,
        said: String,
        at_ms: i64,
    ) -> Result<(), Refusal> {
        if !WAITING.contains(&why.as_str()) {
            return Err(Refusal::new(format!(
                "{why:?} is not why a place is missed"
            )));
        }
        let kept = self.plan(&plan)?;
        let id = Id::from_raw(device);
        match kept.waiting.get_mut(&id) {
            Some(waiting) if waiting.why == why && waiting.said == said => {}
            Some(waiting) => {
                waiting.why = why;
                waiting.said = said;
            }
            None => {
                kept.waiting.push(
                    id,
                    Waiting {
                        why,
                        said,
                        since_ms: at_ms,
                    },
                );
            }
        }
        Ok(())
    }

    /// The work under way ended, kept or not; a backup's at `backed_up_ms` (0 for other work).
    #[action(housekeeping)]
    pub fn work_ended(&mut self, plan: Id, backed_up_ms: i64) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.working.clear();
        kept.working_on.clear();
        kept.job.clear();
        kept.claim.clear();
        kept.ended_ms = kept.ended_ms.max(backed_up_ms);
        Ok(())
    }

    /// The schedule next runs the plan at `next_ms` (0: it is run by hand or held).
    #[action(housekeeping)]
    pub fn scheduled(&mut self, plan: Id, next_ms: i64) -> Result<(), Refusal> {
        self.plan(&plan)?.next_ms = next_ms;
        Ok(())
    }

    /// A verification ended at `at_ms`, whatever it found.
    #[action(housekeeping)]
    pub fn verify_ended(&mut self, plan: Id, at_ms: i64) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.verify_ended_ms = kept.verify_ended_ms.max(at_ms);
        Ok(())
    }

    /// The device that first ran the plan made its backup's key, sealed to the owners.
    #[action(housekeeping)]
    pub fn key_made(&mut self, plan: Id, sealed_key: String) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        if !kept.sealed_key.is_empty() {
            return Err(Refusal::new("the plan's backup has a key already"));
        }
        kept.sealed_key = sealed_key;
        Ok(())
    }

    /// A device kept a run of the plan.
    #[action(housekeeping)]
    pub fn run_kept(&mut self, #[param(flatten)] run: KeptRun) -> Result<(), Refusal> {
        let kept = self.plan(&Id::from_raw(run.plan.clone()))?;
        kept.last_ms = kept.last_ms.max(run.at_ms);
        kept.failure.clear();
        kept.failed_ms = 0;
        if run.by_hand {
            kept.asked_label.clear();
            kept.asked_keep = false;
        }
        let id = Id::from_raw(run.run.clone());
        let row = RunRow::from(&run);
        match kept.runs.get_mut(&id) {
            Some(held) => *held = row,
            None => {
                kept.runs.push(id, row);
            }
        }
        Ok(())
    }

    /// The runs the backup holds now, after a prune, and what the place holds of it: a run
    /// pruned leaves the plan's list.
    #[action(housekeeping)]
    pub fn runs_held(
        &mut self,
        plan: Id,
        runs: Vec<String>,
        stored_bytes: u64,
        repository: String,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        let gone: Vec<Id> = kept
            .runs
            .ids()
            .filter(|id| !runs.iter().any(|run| run == id.as_str()))
            .cloned()
            .collect();
        for id in gone {
            kept.runs.remove(&id);
        }
        kept.stored_bytes = stored_bytes;
        kept.repository = repository;
        Ok(())
    }

    /// The work failed, for `why`, in words a person reads.
    #[action(housekeeping)]
    pub fn work_failed(&mut self, plan: Id, why: String, at_ms: i64) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.failure = why;
        kept.failed_ms = at_ms;
        Ok(())
    }

    /// A verification of run `run` found `problems` (none when it checks out).
    #[action(housekeeping)]
    pub fn verified(
        &mut self,
        plan: Id,
        run: String,
        problems: Vec<String>,
        at_ms: i64,
    ) -> Result<(), Refusal> {
        let kept = self.plan(&plan)?;
        kept.verified_ms = at_ms;
        if let Some(row) = kept.runs.get_mut(&Id::from_raw(run)) {
            row.damaged = !problems.is_empty();
        }
        kept.problems = problems;
        Ok(())
    }
}

impl Plan {
    fn class(&mut self, class: &str) -> Result<&mut u32, Refusal> {
        match class {
            "hourly" => Ok(&mut self.hourly),
            "daily" => Ok(&mut self.daily),
            "weekly" => Ok(&mut self.weekly),
            "monthly" => Ok(&mut self.monthly),
            _ => Err(Refusal::new("a class is hourly, daily, weekly or monthly")),
        }
    }

    /// The retention the plan asks for.
    #[must_use]
    pub const fn retention(&self) -> tilo_workspace_backup::Retention {
        tilo_workspace_backup::Retention {
            hourly: self.hourly,
            daily: self.daily,
            weekly: self.weekly,
            monthly: self.monthly,
        }
    }

    /// The newest time the schedule names at or before `now_ms`, ms since the epoch; `None` for
    /// a plan run by hand or held.
    #[must_use]
    pub fn slot_at_or_before(&self, now_ms: i64) -> Option<i64> {
        if self.paused {
            return None;
        }
        let zone = self.zone_minutes.saturating_mul(MINUTE_MS);
        let local = now_ms.saturating_add(zone);
        let at = i64::from(self.at_minute).saturating_mul(MINUTE_MS);
        let (period, offset) = match self.every.as_str() {
            "hourly" => (HOUR_MS, at),
            "daily" => (DAY_MS, at),
            // 1970-01-01 was a Thursday: three days on is the first Monday's midnight.
            "weekly" => (
                WEEK_MS,
                i64::from(self.weekday)
                    .saturating_add(3)
                    .rem_euclid(7)
                    .saturating_mul(DAY_MS)
                    .saturating_add(at)
                    .saturating_sub(7 * DAY_MS),
            ),
            _ => return None,
        };
        let shifted = local.saturating_sub(offset);
        let start = shifted.saturating_sub(shifted.rem_euclid(period));
        Some(start.saturating_add(offset).saturating_sub(zone))
    }

    /// The next time the schedule names after `now_ms`.
    #[must_use]
    pub fn next_slot(&self, now_ms: i64) -> Option<i64> {
        let period = match self.every.as_str() {
            "hourly" => HOUR_MS,
            "daily" => DAY_MS,
            "weekly" => WEEK_MS,
            _ => return None,
        };
        self.slot_at_or_before(now_ms)
            .map(|slot| slot.saturating_add(period))
    }

    /// The scheduled run due at `now_ms`, by the slot it is for: the newest slot passed that no
    /// backup, kept, failed or stopped, ended after, so a device that was off catches up once,
    /// not once per slot it missed.
    #[must_use]
    pub fn due_slot(&self, now_ms: i64) -> Option<i64> {
        let slot = self.slot_at_or_before(now_ms)?;
        (slot > self.ended_ms).then_some(slot)
    }
}
