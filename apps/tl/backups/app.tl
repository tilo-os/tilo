app so.tilo.backups "Backups" (
    icon: .archive,
    category: .system,
    tagline: "Keeps your workspace in a place you choose, and brings it back",
    keywords: ["backup", "backups", "snapshot", "restore", "retention", "archive", "datensicherung", "sicherung", "wiederherstellen", "time machine", "deja dup", "déjà dup", "file history", "timeshift", "backup and restore", "back up", "nextcloud", "webdav", "google drive", "dropbox", "onedrive", "icloud"],
    splash_budget: 250,
)

use so.tilo.backups.plans as plans
use tilo.accounts as accounts
use so.tilo.device as device
use tilo.workspace as workspace
use so.tilo.session as session

// ---------------------------------------------------------------------------
// The window's own state: which plan and run it shows, and the setup sheet's answers. The plans
// themselves are the workspace's record (`plans.plans`), which every device runs.
// ---------------------------------------------------------------------------
/// A record of a run the person ticked to put back.
type Picked (title: path) {
    /// The record, as `app/kind/id`.
    path: Text
}

/// A folder of a run's files the person folded away.
type Folded (title: path) {
    path: Text
}

/// The Backups window: the plan it shows, the run it opened, and the setup sheet.
type Backups (untitled: "Backups") {
    /// The plan the window shows, by id; empty for the first one.
    plan: Text = ""
    /// The run whose sheet is open, by id.
    run: Text = ""
    /// Whether the timeline lists the newest run first.
    newest_first: Bool = true
    /// The setup sheet: open, and the step it is on (`what`, `where`, `often`, `long`).
    setting_up: Bool = false
    step: Text = "what"
    /// A plan the sheet changes the place of; empty for a new plan.
    changing: Text = ""
    /// The sheet's answers. The place is a connected account (`""`), a drive or a folder of this
    /// device ([`plans.Plan`]'s `place`), with the drive's or the device's name.
    draft_name: Text = ""
    /// The apps whose records the backup keeps, by id; every app's when empty.
    draft_only: List<Text>
    draft_place: Text = ""
    draft_account: Text = ""
    draft_place_name: Text = ""
    draft_folder: Text = ""
    draft_every: Text = "daily"
    draft_at: Text = "02:00"
    draft_weekday: Int = 0
    draft_hourly: Int = 24
    draft_daily: Int = 7
    draft_weekly: Int = 4
    draft_monthly: Int = 12
    /// What the person typed as a plan's time, before it is used.
    typed_at: Text = ""
    /// A name for the next run, and whether it is kept until removed.
    typed_label: Text = ""
    keep_run: Bool = false
    /// The name of the workspace a whole restore makes.
    restore_name: Text = ""
    /// The records ticked to put back, and the folders folded away, of the open run.
    picked: Collection<Picked>
    folded: Collection<Folded>
    /// What the window could not do, in the system's words.
    trouble: Text = ""
}

device root backups: Backups

default view window for Backups

// ---------------------------------------------------------------------------
// Time, as the plans keep it: milliseconds since 1970, in the zone of the person who set it
// ---------------------------------------------------------------------------
fn epoch() -> Time {
    Time("1970-01-01T00:00:00Z")
}

/// `now`, in milliseconds since 1970.
fn ms_of(now: Time) -> Int {
    (now - epoch()).seconds() * 1000
}

/// How far the person's clock is ahead of UTC at `now`, in minutes.
fn zone_minutes(now: Time) -> Int {
    let utc = (now - epoch()).seconds() % 86400
    let local = now.time_of_day().seconds()
    let ahead = (local - utc) / 60
    if ahead > 840 { ahead - 1440 } else if ahead < -720 { ahead + 1440 } else { ahead }
}

fn moment(ms: Int) -> Time {
    epoch() + Duration(ms / 1000)
}

/// When something happened, said plainly: its day and its clock time.
fn when(ms: Int) -> Text {
    "{moment(ms).day()}, {moment(ms).clock()}"
}

/// A time of day written `18:05`, as minutes after midnight; `none` for anything else.
fn minutes_of(at: Text) -> Option<Int> {
    let parts = at.trim().split(":")
    let hours = (parts.at(0) ?? "").trim().to_int() ?? -1
    let minutes = (parts.at(1) ?? "").trim().to_int() ?? -1
    if parts.len() == 2 and hours >= 0 and hours < 24 and minutes >= 0 and minutes < 60 {
        .some(hours * 60 + minutes)
    } else { .none }
}

/// Minutes after midnight, written `02:05`.
fn clock_of(minutes: Int) -> Text {
    let h = minutes / 60
    let m = minutes % 60
    "{if h < 10 { "0" } else { "" }}{h}:{if m < 10 { "0" } else { "" }}{m}"
}

fn weekdays() -> List<Text> {
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
}

fn weekday_name(day: Int) -> Text {
    weekdays().at(day) ?? "Monday"
}

// ---------------------------------------------------------------------------
// Readings of a plan
// ---------------------------------------------------------------------------
/// The plan the window shows: the one it chose, or the first.
fn shown(b: Backups) -> Option<plans.Plan> {
    if let chosen = plans.plans.plans.find(p -> p.id() == b.plan) {
        .some(chosen)
    } else { plans.plans.plans.first() }
}

/// The plan's runs, in the order the person reads them.
fn runs_of(b: Backups, p: plans.Plan) -> List<plans.RunRow> {
    if b.newest_first { p.runs.sort_by(r -> r.at_ms, desc) } else { p.runs.sort_by(r -> r.at_ms) }
}

fn newest(p: plans.Plan) -> Option<plans.RunRow> {
    p.runs.sort_by(r -> r.at_ms, desc).first()
}

fn busy(p: plans.Plan) -> Bool {
    p.working != ""
}

/// How far the work under way has got, as the device doing it last told: what it went through
/// of all it goes through, and their size.
fn progress_words(p: plans.Plan) -> Text {
    if p.total_items == 0 {
        "Starting on {working_device(p)}"
    } else {
        "{p.done_items} of {p.total_items} items, {std.size_of(p.done_bytes, p.total_bytes, .si)}, on {working_device(p)}"
    }
}

/// The share of the work done, from 0 to 1; `none` before the device has told how much there is.
fn progress_share(p: plans.Plan) -> Option<Float> {
    if p.total_bytes > 0 {
        .some(p.done_bytes.to_float() / p.total_bytes.to_float())
    } else if p.total_items > 0 {
        .some(p.done_items.to_float() / p.total_items.to_float())
    } else { .none }
}

/// The device doing the work, by the name the person gave it.
fn working_device(p: plans.Plan) -> Text {
    device_name(p.working_on)
}

fn damaged(p: plans.Plan) -> Int {
    p.runs.count(r -> r.damaged)
}

/// Whether the plan needs a look: its last work failed, or a run is damaged.
fn troubled(p: plans.Plan) -> Bool {
    p.failure != "" or damaged(p) > 0 or not p.problems.is_empty() or not p.waiting.is_empty()
}

/// Why the plan's backup waits, as the person reads it: on the device its newest run was made
/// on, if that one waits, or else on the first device that found it could not run.
fn waiting_on(p: plans.Plan) -> Option<plans.Waiting> {
    let last = if let r = newest(p) { r.device } else { "" }
    if let w = p.waiting.find(w -> w.id() == last) { .some(w) } else { p.waiting.first() }
}

/// A device of the person's, by the name they gave it; `none` for one this device does not list.
fn device_label(id: Text) -> Option<Text> {
    if let d = device.devices.devices.find(d -> d.id == id) { .some(d.label) } else { .none }
}

/// A device of the person's, by the name they gave it.
fn device_name(id: Text) -> Text {
    device_label(id) ?? "another device"
}

/// What the person does so the backup runs.
fn waiting_title(p: plans.Plan, w: plans.Waiting) -> Text {
    let on = device_label(w.id())
    if w.why == "unplugged" {
        if let name = on {
            "Plug in {p.account_name} on {name} to back up"
        } else { "Plug in {p.account_name} to back up" }
    } else if w.why == "unanswered" {
        if let name = on {
            "Sign in on {name} to back up"
        } else {
            "Sign in where {p.account_name} is plugged in to back up"
        }
    } else {
        "The backup could not reach {p.account_name}"
    }
}

fn waiting_message(p: plans.Plan, w: plans.Waiting) -> Text {
    if w.why == "unplugged" {
        "The backup runs by itself once the drive is plugged in. Waiting since {when(w.since_ms)}."
    } else if w.why == "unanswered" {
        "{p.account_name} is reached only while you are signed in there. Waiting since {when(w.since_ms)}."
    } else {
        "{w.said} ({device_name(w.id())}, {when(w.since_ms)})"
    }
}

/// When the first run comes, in a sentence of the empty list of runs.
fn first_run_words(p: plans.Plan) -> Text {
    if not p.waiting.is_empty() {
        "It runs once {p.account_name} is reached, or back up now."
    } else if p.paused {
        "Nothing runs while it is paused. Back up now to make the first one."
    } else if p.every == "" or p.next_ms == 0 {
        "Back up now to make the first one."
    } else {
        "The first one runs {when(p.next_ms)}, or back up now."
    }
}

/// How the plan stands, in one line.
fn health_line(p: plans.Plan) -> Text {
    if p.failure != "" {
        std.say("The last backup failed: {p.failure}")
    } else if not p.problems.is_empty() {
        if p.problems.len() == 1 {
            std.say("The last check found one problem")
        } else {
            std.say("The last check found {p.problems.len()} problems")
        }
    } else if p.paused {
        std.say("Paused: nothing runs until you resume it")
    } else if p.runs.is_empty() {
        std.say("No backup yet")
    } else if p.verified_ms > 0 {
        std.say("Everything checks out, last checked {when(p.verified_ms)}")
    } else { std.say("No failed backups") }
}

/// When the plan runs, in the words a person reads.
fn schedule_words(p: plans.Plan) -> Text {
    if p.every == "hourly" {
        if p.at_minute == 0 {
            std.say("Every hour, on the hour")
        } else {
            std.say("Every hour at {p.at_minute} past")
        }
    } else if p.every == "daily" {
        std.say("Every day at {clock_of(p.at_minute)}")
    } else if p.every == "weekly" {
        std.say("Every {weekday_name(p.weekday)} at {clock_of(p.at_minute)}")
    } else { std.say("When you back up") }
}

fn next_run_line(p: plans.Plan) -> Text {
    if p.paused {
        "Paused"
    } else if not p.waiting.is_empty() {
        "Waiting for {p.account_name}"
    } else if p.every == "" {
        "By hand"
    } else if p.next_ms == 0 { "Not known yet" } else { when(p.next_ms) }
}

fn last_run_line(p: plans.Plan) -> Text {
    if let r = newest(p) { when(r.at_ms) } else { "Never" }
}

/// What the plan keeps, by the workspaces' names.
fn sources_line(p: plans.Plan) -> Text {
    let named = if let r = newest(p) { r.workspace_name } else { "" }
    if named != "" {
        named
    } else if p.sources.contains(here_id()) {
        here_name()
    } else { std.say("{p.sources.len()} workspaces") }
}

fn place_line(p: plans.Plan) -> Text {
    if p.place == "folder" {
        "{p.folder} on {p.account_name}"
    } else if p.folder == "" { p.account_name } else { "{p.account_name}, {p.folder}" }
}

fn working_words(p: plans.Plan) -> Text {
    if p.working == "backup" {
        "Backing up"
    } else if p.working == "verify" {
        "Checking the backup"
    } else if p.working == "restore" {
        "Restoring"
    } else if p.working == "browse" { "Reading the run back" } else { "Working" }
}

fn run_title(r: plans.RunRow) -> Text {
    if r.label != "" { r.label } else { when(r.at_ms) }
}

fn files_text(n: Int) -> Text {
    if n == 1 { "1 file" } else { "{n} files" }
}

fn records_text(n: Int) -> Text {
    if n == 1 { "1 record" } else { "{n} records" }
}

/// The policy's most runs a plan keeps, besides the ones kept until removed.
fn kept_total(p: plans.Plan) -> Int {
    p.hourly + p.daily + p.weekly + p.monthly
}

/// The period a run made at `ms` counts in, for a retention class: 0 hourly, 1 daily, 2 weekly,
/// 3 monthly. The devices prune by the same periods.
fn period_of(ms: Int, class: Int) -> Int {
    let at = ms / 1000
    let days = at / 86400
    if class == 0 {
        at / 3600
    } else if class == 1 { days } else if class == 2 { (days + 3) / 7 } else { month_of(days) }
}

/// The month a day counted from 1970-01-01 falls in, as `year * 12 + month`.
fn month_of(days: Int) -> Int {
    let z = days + 719468
    let era = z / 146097
    let doe = z - era * 146097
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100)
    let shifted = (5 * doy + 2) / 153
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 }
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 }
    year * 12 + month
}

/// The runs the counts on screen keep: the newest, the ones kept until removed, and the newest
/// of each hour, day, week and month the policy counts.
fn kept_runs(p: plans.Plan) -> List<Int> {
    let newest_first = p.runs.sort_by(r -> r.at_ms, desc)
    let kept: List<Int> = []
    if let first = newest_first.first() {
        kept = kept + [first.at_ms]
    }
    for r in newest_first {
        if r.keep and not kept.contains(r.at_ms) {
            kept = kept + [r.at_ms]
        }
    }
    for class in [0, 1, 2, 3] {
        let count = if class == 0 {
            p.hourly
        } else if class == 1 { p.daily } else if class == 2 { p.weekly } else { p.monthly }
        let seen: List<Int> = []
        for r in newest_first {
            if seen.len() < count {
                let period = period_of(r.at_ms, class)
                if not seen.contains(period) {
                    seen = seen + [period]
                    if not kept.contains(r.at_ms) {
                        kept = kept + [r.at_ms]
                    }
                }
            }
        }
    }
    kept
}

/// What the counts on screen let go at the next backup, said as one sentence.
fn removal_line(p: plans.Plan) -> Text {
    let kept = kept_runs(p)
    let going = p.runs.filter(r -> not kept.contains(r.at_ms)).sort_by(r -> r.at_ms, desc)
    if going.is_empty() {
        std.say("Nothing would be removed: the next backup keeps every run.")
    } else if going.len() == 1 {
        if let one = going.first() {
            std.say("The next backup would let one run go, made {when(one.at_ms)}.")
        } else { "" }
    } else {
        std.say(
            "The next backup would let {going.len()} runs go: {going.map(r -> when(r.at_ms)).join(", ")}.",
        )
    }
}

/// The accounts a backup can be kept in: the workspace's connected storage.
fn places() -> List<accounts.AccountView> {
    accounts.accounts.accounts.filter(a -> a.services.files and a.enabled)
}

/// The account, drive or device the sheet keeps the backup in: the one chosen, or else the first
/// connected account.
fn chosen_account(b: Backups) -> Text {
    if b.draft_account != "" {
        b.draft_account
    } else if let first = places().first() { first.id } else { "" }
}

/// The folder the sheet keeps the backup in: the one typed, or else one named after the
/// workspace.
fn chosen_folder(b: Backups) -> Text {
    if b.draft_folder.trim() != "" { b.draft_folder.trim() } else { "Tilo backups/{here_name()}" }
}

/// The name of the place the sheet keeps the backup in.
fn chosen_place_name(b: Backups) -> Text {
    if b.draft_place == "" { place_name(chosen_account(b)) } else { b.draft_place_name }
}

/// This device's key, as the devices here name it, and its name.
fn this_device() -> Text {
    device.devices.devices.find(d -> d.local)?.id ?? ""
}

fn this_device_name() -> Text {
    device.devices.devices.find(d -> d.local)?.label ?? "This device"
}

/// Whether a drive is plugged in that a backup can be kept on: a removable one whose file
/// system is mounted.
fn drive_plugged_in() -> Bool {
    device.disks.drives.any(
        d -> d.removable
            and d.partitions.any(p -> (p.uuid ?? "") != "" and (p.mountpoint ?? "") != ""),
    )
}

fn place_name(id: Text) -> Text {
    if let a = accounts.accounts.accounts.find(a -> a.id == id) {
        if a.name != "" { a.name } else { a.address }
    } else { "" }
}

/// The workspace the window is in: the one a new plan keeps.
fn here_id() -> Text {
    if let gov = workspace.access.governance { gov.workspace } else { "" }
}

fn here_name() -> Text {
    if let gov = workspace.access.governance { gov.name } else { "This workspace" }
}

/// The open run's records, read back from the place, when the plan holds them.
fn listing_of(b: Backups, p: plans.Plan) -> List<plans.Shown> {
    if p.browsed_run == b.run { p.listing.sort_by(s -> s.path) } else { [] }
}

/// Whether `entry` stands inside a folder the person folded away.
fn folded_away(b: Backups, entry: plans.Shown) -> Bool {
    b.folded.find(f -> entry.path != f.path and entry.path.starts_with("{f.path}/")) != .none
}

fn is_folded(b: Backups, path: Text) -> Bool {
    b.folded.find(f -> f.path == path) != .none
}

fn depth_of(path: Text) -> Int {
    path.split("/").len() - 1
}

// ---------------------------------------------------------------------------
// What a person does: each a change to the workspace's plans, or to what the window shows
// ---------------------------------------------------------------------------
/// Opens the sheet that sets up a new backup.
action new_plan(b: Backups) (icon: .plus, label: "New backup") {
    b.setting_up = true
    b.step = "what"
    b.changing = ""
    b.draft_name = ""
    b.draft_only = []
    b.draft_place = ""
    b.draft_account = ""
    b.draft_place_name = ""
    b.draft_folder = ""
    b.draft_every = "daily"
    b.draft_at = "02:00"
    b.draft_weekday = 0
    b.draft_hourly = 24
    b.draft_daily = 7
    b.draft_weekly = 4
    b.draft_monthly = 12
    b.trouble = ""
}

/// Opens the sheet on the place of plan `p`, to keep it somewhere else.
action change_place(b: Backups, p: plans.Plan) (
    icon: .hard_drive,
    label: "Change where it is kept",
) {
    b.setting_up = true
    b.step = "where"
    b.changing = p.id()
    b.draft_place = p.place
    b.draft_account = p.account
    b.draft_place_name = p.account_name
    b.draft_folder = p.folder
    b.trouble = ""
}

action close_setup(b: Backups) {
    b.setting_up = false
    b.changing = ""
}

action go_to_step(b: Backups, step: Text) {
    b.step = step
}

/// Return to an earlier setup step with the current answers.
action revisit_step(b: Backups, index: Int) (label: "Back") {
    if b.changing == "" and index >= 0 and index < step_index(b.step) {
        b.step = if index == 0 { "what" } else if index == 1 { "where" } else { "often" }
    }
}

/// Keep the backup in the connected account `account` (`place` empty), or on the drive with the
/// file system `account` wherever it is plugged in (`place` is `drive`), called `name`.
action choose_place(b: Backups, place: Text, account: Text, name: Text) {
    if b.draft_place == "folder" {
        b.draft_folder = ""
    }
    b.draft_place = place
    b.draft_account = account
    b.draft_place_name = name
}

/// Keep the backup in the folder `path` of this device.
action keep_in_folder(b: Backups, path: Text) uses files {
    b.draft_place = "folder"
    b.draft_account = this_device()
    b.draft_place_name = this_device_name()
    b.draft_folder = path
}

action choose_every(b: Backups, every: Text) {
    b.draft_every = every
}

action choose_weekday(b: Backups, day: Int) {
    b.draft_weekday = day
}

/// One more or one fewer run of a class, in the sheet.
action draft_keep(b: Backups, class: Text, by: Int) {
    if class == "hourly" {
        b.draft_hourly = bound(b.draft_hourly + by)
    }
    if class == "daily" {
        b.draft_daily = bound(b.draft_daily + by)
    }
    if class == "weekly" {
        b.draft_weekly = bound(b.draft_weekly + by)
    }
    if class == "monthly" {
        b.draft_monthly = bound(b.draft_monthly + by)
    }
}

fn bound(n: Int) -> Int {
    if n < 0 { 0 } else if n > 999 { 999 } else { n }
}

/// Makes the plan the sheet describes, or moves the plan it changes to the place chosen.
action finish_setup(b: Backups) uses time (icon: .check, label: "Set up the backup") {
    require chosen_account(b) != "" "Choose where the backup is kept"
    require b.changing != "" or here_id() != "" "This window is in no workspace"
    if b.changing != "" {
        plans.set_place(
            plans.plans,
            plan: b.changing,
            place: b.draft_place,
            account: chosen_account(b),
            account_name: chosen_place_name(b),
            folder: chosen_folder(b),
        )
        b.plan = b.changing
    } else {
        let minute = minutes_of(b.draft_at) ?? 120
        let id = "plan-{ms_of(now)}"
        plans.make_plan(
            plans.plans,
            id: id,
            name: if b.draft_name.trim() == "" { here_name() } else { b.draft_name.trim() },
            sources: [here_id()],
            place: b.draft_place,
            account: chosen_account(b),
            account_name: chosen_place_name(b),
            folder: chosen_folder(b),
            every: b.draft_every,
            at_minute: if b.draft_every == "hourly" { minute % 60 } else { minute },
            weekday: b.draft_weekday,
            zone_minutes: zone_minutes(now),
            hourly: b.draft_hourly,
            daily: b.draft_daily,
            weekly: b.draft_weekly,
            monthly: b.draft_monthly,
        )
        if not b.draft_only.is_empty() {
            plans.set_sources(plans.plans, plan: id, sources: [here_id()], only: b.draft_only)
        }
        b.plan = id
    }
    b.setting_up = false
    b.changing = ""
}

/// Keeps the records of the app `key` too, or no longer, in the backup the sheet sets up.
action choose_app(b: Backups, key: Text) {
    b.draft_only = if b.draft_only.contains(key) {
        b.draft_only.filter(x -> x != key)
    } else { b.draft_only + [key] }
}

/// Keeps every app's records in the backup the sheet sets up.
action keep_everything(b: Backups) {
    b.draft_only = []
}

/// The apps whose records a backup can keep: those the workspace runs, by name.
fn keepable_apps() -> List<device.App> {
    device.apps.installed.filter(a -> a.key != "so.tilo.backups").sort_by(a -> a.name.lower())
}

/// What plan `p` keeps of its workspace, in words.
fn kept_words(p: plans.Plan) -> Text {
    if p.only.is_empty() {
        "Everything"
    } else {
        p.only.map(id -> device.apps.installed.find(a -> a.key == id)?.name ?? id).join(", ")
    }
}

/// Shows plan `p`.
action show_plan(b: Backups, p: plans.Plan) {
    b.plan = p.id()
    b.run = ""
}

/// Backs the plan's workspaces up now, under the name typed, kept until removed when asked.
action back_up_now(b: Backups, p: plans.Plan) uses time (icon: .archive, label: "Back up now") {
    require not busy(p) "The backup is at work already"
    plans.back_up_now(
        plans.plans,
        plan: p.id(),
        asked_ms: ms_of(now),
        label: b.typed_label.trim(),
        keep: b.keep_run,
    )
    b.typed_label = ""
    b.keep_run = false
}

/// Stops the work under way. What it sent stays unused, and the next backup collects it.
action stop(b: Backups, p: plans.Plan) uses time (icon: .square, label: "Stop") {
    plans.stop_work(plans.plans, plan: p.id(), asked_ms: ms_of(now))
}

/// Reads run `r` (the newest when none) back from the place and checks every piece of it.
action verify(b: Backups, p: plans.Plan, run: Text) uses time (
    icon: .shield_check,
    label: "Check the backup",
) {
    require not busy(p) "The backup is at work already"
    plans.verify_now(plans.plans, plan: p.id(), asked_ms: ms_of(now), run: run)
}

action pause(b: Backups, p: plans.Plan, paused: Bool) (icon: .pause, label: "Pause") {
    plans.pause_plan(plans.plans, plan: p.id(), paused: paused)
}

/// Stops keeping this backup. What the place holds stays there.
destructive action remove(b: Backups, p: plans.Plan) (icon: .trash, label: "Remove the backup") {
    plans.remove_plan(plans.plans, plan: p.id())
    b.plan = ""
    b.run = ""
}

/// Runs the plan by itself: never, or every hour, day or week, at the time it keeps.
action set_every(b: Backups, p: plans.Plan, every: Text) (
    icon: .calendar_days,
    label: "How often",
) {
    plans.set_schedule(
        plans.plans,
        plan: p.id(),
        every: every,
        at_minute: if every == "hourly" { p.at_minute % 60 } else { p.at_minute },
        weekday: p.weekday,
        zone_minutes: p.zone_minutes,
    )
}

/// Runs the plan at the time typed.
action set_time(b: Backups, p: plans.Plan) uses time (icon: .check, label: "Use this time") {
    require minutes_of(b.typed_at) != .none "Write a time such as 02:00"
    let minute = minutes_of(b.typed_at) ?? 0
    plans.set_schedule(
        plans.plans,
        plan: p.id(),
        every: p.every,
        at_minute: if p.every == "hourly" { minute % 60 } else { minute },
        weekday: p.weekday,
        zone_minutes: zone_minutes(now),
    )
    b.typed_at = ""
}

action set_weekday(b: Backups, p: plans.Plan, day: Int) {
    plans.set_schedule(
        plans.plans,
        plan: p.id(),
        every: p.every,
        at_minute: p.at_minute,
        weekday: day,
        zone_minutes: p.zone_minutes,
    )
}

/// Keeps one more run of a class.
action keep_more(b: Backups, p: plans.Plan, class: Text) (icon: .plus, label: "Keep one more") {
    plans.keep_more(plans.plans, plan: p.id(), class: class)
}

/// Keeps one fewer run of a class.
action keep_fewer(b: Backups, p: plans.Plan, class: Text) (icon: .minus, label: "Keep one fewer") {
    plans.keep_fewer(plans.plans, plan: p.id(), class: class)
}

action set_order(b: Backups, newest_first: Bool) (icon: .arrow_up_down, label: "Order") {
    b.newest_first = newest_first
}

/// Opens run `r`'s sheet: what it holds and what can be done with it.
action open_run(b: Backups, r: plans.RunRow) uses time (did: "opened a run") {
    b.run = r.id()
    b.restore_name = "{r.workspace_name} ({when(r.at_ms)})"
    for one in b.picked {
        b.picked.remove(one)
    }
    for one in b.folded {
        b.folded.remove(one)
    }
}

action close_run(b: Backups) {
    b.run = ""
}

/// Reads the open run back from the place, to show what it holds.
action look_inside(b: Backups, p: plans.Plan) uses time (icon: .folder_open, label: "Look inside") {
    require b.run != "" "Open a run first"
    require not busy(p) "The backup is at work already"
    plans.browse_run(plans.plans, plan: p.id(), run: b.run, asked_ms: ms_of(now))
}

/// Ticks a record of the open run to put back, or unticks it.
action pick(b: Backups, path: Text) {
    if let held = b.picked.find(one -> one.path == path) {
        b.picked.remove(held)
    } else { b.picked.insert(Picked(path: path)) }
}

/// Folds a folder of the run's files away, or opens it again.
action fold(b: Backups, path: Text) {
    if let held = b.folded.find(f -> f.path == path) {
        b.folded.remove(held)
    } else { b.folded.insert(Folded(path: path)) }
}

/// Makes a new workspace from the open run, under the name typed.
action restore_whole(b: Backups, p: plans.Plan) uses time (
    icon: .history,
    label: "Restore as a new workspace",
) {
    require b.run != "" "Open a run first"
    require b.restore_name.trim() != "" "Name the new workspace"
    require not busy(p) "The backup is at work already"
    plans.restore_run(
        plans.plans,
        plan: p.id(),
        run: b.run,
        name: b.restore_name.trim(),
        records: [],
        asked_ms: ms_of(now),
    )
}

/// Puts the ticked records back as they stood in the open run, in one step an undo takes back.
action restore_picked(b: Backups, p: plans.Plan) uses time (
    icon: .undo_2,
    label: "Put the records back",
) {
    require b.run != "" "Open a run first"
    require not b.picked.is_empty() "Tick the records to put back"
    require not busy(p) "The backup is at work already"
    plans.restore_run(
        plans.plans,
        plan: p.id(),
        run: b.run,
        name: "",
        records: b.picked.map(one -> one.path),
        asked_ms: ms_of(now),
    )
    for one in b.picked {
        b.picked.remove(one)
    }
}

/// Opens Settings where a storage account is connected.
action connect_place(b: Backups) (icon: .link, label: "Connect an account") {
    session.open_settings(link: "settings://accounts")
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------
view window(b: Backups) {
    if plans.plans.plans.is_empty() {
        first_run(b)
    } else if let p = shown(b) {
        shell(b, p)
    }
}

/// Before any backup: what one is, and the way to make it.
view first_run(b: Backups) {
    ui.NavShell(content_kind: .page, title: "Backups") {
        content: {
            ui.EmptyState(
                "No backups yet",
                message: "A backup keeps this workspace, with every change's history, in a place you choose: a cloud drive, a server or a disk. Only what changed is sent each time, sealed on this device.",
                icon: .archive,
                action: "Set up a backup",
            ) {
                on act: new_plan(b)
            }
        }
    }
    // A sheet stands beside the shell: the window draws it over the whole of it.
    if b.setting_up {
        setup_sheet(b)
    }
}

view shell(b: Backups, p: plans.Plan) {
    ui.NavShell(
        content_kind: .page,
        title: p.name,
        sidebar_title: "Backups",
        overview_title: "Backups",
        overview_count: plans.plans.plans.len(),
    ) {
        sidebar: {
            ui.NavList(selected: p.id()) {
                for each in plans.plans.plans {
                    ui.NavItem(
                        each.id(),
                        each.name,
                        icon: if troubled(each) {
                            .triangle_alert
                        } else if busy(each) { .loader_circle } else { .archive },
                        count: each.runs.len(),
                        item: each,
                    ) {
                        on select: show_plan(b, each)
                    }
                }
            }
        }
        actions: {
            ui.Button("New backup", icon: .plus, role: .plain) {
                on press: new_plan(b)
            }
            if busy(p) {
                ui.Button("Stop", icon: .square) {
                    on press: stop(b, p)
                }
            } else {
                ui.Button("Back up now", icon: .archive, role: .primary) {
                    on press: back_up_now(b, p)
                }
                ui.Button("Check", icon: .shield_check, role: .plain) {
                    on press: verify(b, p, "")
                }
            }
        }
        content: {
            std.document_page {
                plan_page(b, p)
            }
        }
    }
    if b.setting_up {
        setup_sheet(b)
    }
    if b.run != "" {
        if let r = p.runs.find(r -> r.id() == b.run) {
            run_sheet(b, p, r)
        }
    }
}

/// One plan: how it stands, its runs, and what it keeps, where, how often and how long.
view plan_page(b: Backups, p: plans.Plan) {
    if busy(p) {
        ui.Banner(working_words(p), message: progress_words(p), kind: .info, action: "Stop") {
            on act: stop(b, p)
        }
        if let share = progress_share(p) {
            ui.ProgressBar(share, label: working_words(p))
        } else {
            ui.ProgressBar(label: working_words(p))
        }
    }
    if not busy(p) {
        if let w = waiting_on(p) {
            ui.Banner(waiting_title(p, w), message: waiting_message(p, w), kind: .warning)
        }
    }
    if p.failure != "" {
        ui.Banner(
            "The last backup failed",
            message: "{p.failure} ({when(p.failed_ms)})",
            kind: .error,
            action: "Try again",
        ) {
            on act: back_up_now(b, p)
        }
    }
    if p.restore_failure != "" and p.restore_ended_ms > 0 {
        ui.Banner("The restore failed", message: p.restore_failure, kind: .error)
    } else if p.restore_ended_ms > 0 and p.restored_into != "" {
        ui.Banner(
            if p.restore_steps.is_empty() {
                "The run was restored as a new workspace"
            } else {
                "The records are back. Undo takes them back again."
            },
            kind: .success,
        )
    }
    if b.trouble != "" {
        ui.Banner("That could not be done", message: b.trouble, kind: .warning)
    }
    ui.StatGroup {
        ui.StatTile("Last backup", last_run_line(p))
        ui.StatTile("Next run", next_run_line(p))
        ui.StatTile("Runs", "{p.runs.len()}")
        ui.StatTile("Stored", std.size(p.stored_bytes, .si))
        if damaged(p) > 0 {
            ui.StatTile("Need a look", "{damaged(p)}", tone: .warning)
        }
    }
    if troubled(p) {
        ui.StatusLine(health_line(p), status: .warning)
    } else {
        ui.Text(health_line(p), role: .caption, secondary: true)
    }
    if not p.problems.is_empty() {
        ui.Section(title: "What the check found") {
            for problem in p.problems {
                ui.ListRow(title: problem, icon: .triangle_alert, dense: true)
            }
        }
    }
    ui.Section(title: "Runs") {
        if p.runs.is_empty() {
            ui.EmptyState("No runs yet", message: first_run_words(p), icon: .archive, inline: true)
        } else {
            row(gap: .related, align: .center) {
                ui.Button(
                    if b.newest_first { "Newest first" } else { "Oldest first" },
                    icon: .arrow_up_down,
                ) {
                    on press: set_order(b, not b.newest_first)
                }
            }
            ui.VirtualList(selection_follows_focus: true, in_column: false) {
                on activate(r: plans.RunRow): open_run(b, r)
                for r in runs_of(b, p) {
                    ui.ListItem(item: r) {
                        run_row(b, r)
                    }
                }
            }
        }
        row(gap: .related, align: .center, wrap: true) {
            ui.TextInput(bind: b.typed_label, placeholder: "Name the next run (optional)")
            ui.Toggle(bind: b.keep_run, label: "Keep until removed")
        }
    }
    ui.Section(title: "What it keeps") {
        ui.PropertyList {
            ui.Property("Workspaces", sources_line(p))
            ui.Property("Records", kept_words(p))
            ui.Property("Kept in", place_line(p))
            ui.Property(
                "Sealed",
                "On this device, before it leaves; the place sees only sealed pieces",
            )
        }
        ui.Button("Change where it is kept", icon: .hard_drive) {
            on press: change_place(b, p)
        }
    }
    schedule_section(b, p)
    retention_section(b, p)
    row(gap: .related, wrap: true) {
        ui.Button(
            if p.paused { "Resume" } else { "Pause" },
            icon: if p.paused { .play } else { .pause },
        ) {
            on press: pause(b, p, not p.paused)
        }
        ui.Button("Remove the backup", icon: .trash, role: .destructive) {
            on press: remove(b, p)
        }
    }
}

/// One run of the timeline: when, what it kept, what it sent, and how it stands.
view run_row(b: Backups, r: plans.RunRow) {
    ui.ListRow(
        title: run_title(r),
        secondary: "{records_text(r.documents)}, {files_text(r.files)}, {std.size(r.bytes, .si)}; {std.size(r.sent_bytes, .si)} sent",
        meta: if r.damaged {
            "Damaged"
        } else if r.keep {
            "Kept until removed"
        } else if r.by_hand { "By hand" } else { "Scheduled" },
        meta_tone: if r.damaged { .danger } else { .success },
        icon: if r.damaged { .triangle_alert } else { .archive },
        selected: b.run == r.id(),
    ) {
        on activate: open_run(b, r)
    }
}

view schedule_section(b: Backups, p: plans.Plan) {
    ui.Section(title: "How often") {
        ui.Text(schedule_words(p), role: .body)
        row(gap: .tight, wrap: true) {
            ui.Chip("When you back up", selected: p.every == "") {
                on press: set_every(b, p, "")
            }
            ui.Chip("Every hour", selected: p.every == "hourly") {
                on press: set_every(b, p, "hourly")
            }
            ui.Chip("Every day", selected: p.every == "daily") {
                on press: set_every(b, p, "daily")
            }
            ui.Chip("Every week", selected: p.every == "weekly") {
                on press: set_every(b, p, "weekly")
            }
        }
        if p.every != "" {
            row(gap: .related, align: .center) {
                ui.Text("Time", role: .label)
                ui.TextInput(bind: b.typed_at, placeholder: clock_of(p.at_minute))
                ui.Button("Use this time", icon: .check) {
                    on press: set_time(b, p)
                }
            }
        }
        if p.every == "weekly" {
            row(gap: .tight, wrap: true) {
                for day in [0, 1, 2, 3, 4, 5, 6] {
                    ui.Chip(weekday_name(day), selected: p.weekday == day) {
                        on press: set_weekday(b, p, day)
                    }
                }
            }
        }
        ui.Text(
            "An always-on server of the workspace runs it first; when none is on, the next device of yours that is catches up once.",
            role: .caption,
            secondary: true,
        )
    }
}

view retention_section(b: Backups, p: plans.Plan) {
    ui.Section(title: "How long") {
        keep_row(b, p, "hourly", "Hourly runs to keep", p.hourly)
        keep_row(b, p, "daily", "Daily runs to keep", p.daily)
        keep_row(b, p, "weekly", "Weekly runs to keep", p.weekly)
        keep_row(b, p, "monthly", "Monthly runs to keep", p.monthly)
        ui.Facts {
            ui.Fact("It keeps at most {kept_total(p)} runs, plus the ones kept until removed")
        }
        ui.Text(removal_line(p), role: .body)
    }
}

view keep_row(b: Backups, p: plans.Plan, class: Text, label: Text, kept: Int) {
    row(gap: .related, align: .center) {
        ui.Text(label, role: .body, fill: 1.0)
        ui.Button("One fewer: {label}", icon: .minus, icon_only: true) {
            on press: keep_fewer(b, p, class)
        }
        ui.Text("{kept}", role: .label)
        ui.Button("One more: {label}", icon: .plus, icon_only: true) {
            on press: keep_more(b, p, class)
        }
    }
}

/// One run: what it holds, and the ways to check it or bring it back.
view run_sheet(b: Backups, p: plans.Plan, r: plans.RunRow) {
    ui.ModalDialog(
        title: run_title(r),
        icon: .archive,
        open: true,
        primary: "Check",
        secondary: .some("Look inside"),
    ) {
        on act_primary: verify(b, p, r.id())
        on act_secondary: look_inside(b, p)
        on dismiss: close_run(b)
        body: {
            ui.PropertyList {
                ui.Property("Made", when(r.at_ms))
                ui.Property("Workspace", r.workspace_name)
                ui.Property("Kept in", place_line(p))
                ui.Property("How", if r.by_hand { "By hand" } else { "On schedule" })
                ui.Property("Kept", if r.keep { "Until removed" } else { "As the plan keeps runs" })
                ui.Property(
                    "Holds",
                    "{records_text(r.documents)}, {files_text(r.files)}, {std.size(r.bytes, .si)}",
                )
                ui.Property("Sent", std.size(r.sent_bytes, .si))
                ui.Property("State", if r.damaged { "Damaged" } else { "Complete" })
            }
            ui.Section(title: "Restore as a new workspace") {
                ui.Text(
                    "The whole run becomes a workspace of its own, with every record's history. This workspace stays as it is.",
                    role: .caption,
                    secondary: true,
                )
                row(gap: .related, align: .center) {
                    ui.TextInput(bind: b.restore_name, placeholder: "The new workspace's name")
                    ui.Button("Restore", icon: .history) {
                        on press: restore_whole(b, p)
                    }
                }
            }
            ui.Section(title: "What it holds") {
                if p.browsed_run != r.id() {
                    ui.EmptyState(
                        if p.working == "browse" {
                            "Reading the run back…"
                        } else { "Not read back yet" },
                        message: "Look inside to list its records and files, then tick records to put back.",
                        icon: .folder_open,
                        inline: true,
                        action: "Look inside",
                    ) {
                        on act: look_inside(b, p)
                    }
                } else if p.listing.is_empty() {
                    ui.EmptyState("The run holds no records or files", icon: .archive, inline: true)
                } else {
                    ui.VirtualList(in_column: true, name: "What the run holds") {
                        for entry in listing_of(b, p) {
                            if not folded_away(b, entry) {
                                ui.ListItem(item: entry) {
                                    shown_row(b, entry)
                                }
                            }
                        }
                    }
                    if not b.picked.is_empty() {
                        ui.Button(
                            "Put back {records_text(b.picked.len())}",
                            icon: .undo_2,
                            role: .primary,
                        ) {
                            on press: restore_picked(b, p)
                        }
                    }
                }
            }
        }
    }
}

/// One thing a run holds: a record to tick, or a file or folder of the workspace's folder.
view shown_row(b: Backups, entry: plans.Shown) {
    if entry.kind == "record" {
        ui.ListRow(
            title: if entry.title != "" {
                entry.title
            } else {
                entry.path.split("/").last() ?? entry.path
            },
            secondary: entry.app,
            icon: if b.picked.find(one -> one.path == entry.path) != .none {
                .circle_check
            } else { .square },
            meta: .some(std.size(entry.size, .si)),
            dense: true,
        ) {
            on activate: pick(b, entry.path)
        }
    } else if entry.kind == "folder" {
        ui.ListRow(
            title: entry.title,
            prefix: if depth_of(entry.path) > 0 { "└" } else { "" },
            icon: if is_folded(b, entry.path) { .folder } else { .folder_open },
            dense: true,
        ) {
            on activate: fold(b, entry.path)
        }
    } else {
        ui.ListRow(
            title: entry.title,
            prefix: if depth_of(entry.path) > 0 { "└" } else { "" },
            icon: .file,
            meta: .some(std.size(entry.size, .si)),
            dense: true,
        )
    }
}

/// Setting a backup up, in four steps: what, where, how often, how long.
view setup_sheet(b: Backups) {
    ui.ModalDialog(
        title: if b.changing != "" { "Where the backup is kept" } else { "Set up a backup" },
        heading: if b.step == "what" {
            // What the step asks, above the list: a person who scrolls the list to the apps far
            // down it keeps the step's heading in sight.
            "Choose what to back up"
        } else { "" },
        icon: .archive,
        open: true,
        primary: if b.changing != "" or b.step == "long" { "Done" } else { "Next" },
        primary_enabled: b.step != "where" or chosen_account(b) != "",
        secondary: "Cancel",
        tertiary: if b.changing == "" and b.step != "what" { "Back" },
    ) {
        on act_primary: if b.changing != "" or b.step == "long" {
            finish_setup(b)
        } else { go_to_step(b, next_step(b.step)) }
        on act_secondary: close_setup(b)
        on act_tertiary: revisit_step(b, step_index(b.step) - 1)
        on dismiss: close_setup(b)
        body: {
            if b.changing == "" {
                ui.Stepper(
                    steps: ["What", "Where", "How often", "How long"],
                    current: .some(step_index(b.step)),
                ) {
                    on station(i): revisit_step(b, i)
                }
            }
            if b.step == "what" {
                stack(gap: .related) {
                    // What a backup never holds stands over the list, where a person reads it as
                    // the sheet opens, however long the apps the device lists make the list.
                    ui.Text(
                        "No keys of devices or people are ever in a backup.",
                        role: .caption,
                        secondary: true,
                    )
                    stack(gap: .tight) {
                        ui.Text("Name", role: .label)
                        ui.TextInput(bind: b.draft_name, placeholder: here_name())
                    }
                    ui.ListRow(
                        title: "Everything in {here_name()}",
                        wrap_title: true,
                        secondary: "Every record with its whole history, its files, its members and its rules",
                        secondary_lines: 4,
                        icon: if b.draft_only.is_empty() { .circle_check } else { .circle },
                        selected: b.draft_only.is_empty(),
                    ) {
                        on activate: keep_everything(b)
                    }
                    let apps = keepable_apps()
                    if not apps.is_empty() {
                        stack(gap: .tight) {
                            ui.Text("Specific apps", role: .label)
                            ui.Text(
                                "Choose one or more apps to back up just their records and history.",
                                role: .caption,
                                secondary: true,
                            )
                        }
                        stack(gap: .none) {
                            for a in apps {
                                ui.ListRow(
                                    title: a.name,
                                    wrap_title: true,
                                    icon: a.icon,
                                    tile: true,
                                    choice: b.draft_only.contains(a.key),
                                ) {
                                    on activate: choose_app(b, a.key)
                                }
                            }
                        }
                    }
                }
            } else if b.step == "where" {
                stack(gap: .related) {
                    if places().is_empty() {
                        ui.ListRow(
                            title: "No storage connected yet",
                            secondary: "Connect Nextcloud, a WebDAV server, Google Drive, Dropbox, OneDrive, iCloud or a server you reach over SFTP or SMB.",
                            secondary_lines: 4,
                            icon: .cloud,
                        )
                    }
                    for a in places() {
                        ui.ListRow(
                            title: if a.name != "" { a.name } else { a.address },
                            wrap_title: true,
                            secondary: a.provider,
                            icon: if b.draft_place == "" and chosen_account(b) == a.id {
                                .circle_check
                            } else { .circle },
                        ) {
                            on activate: choose_place(b, "", a.id, "")
                        }
                    }
                    ui.Button(
                        if places().is_empty() {
                            "Connect an account"
                        } else { "Connect another account" },
                        icon: .link,
                        role: .plain,
                    ) {
                        on press: connect_place(b)
                    }
                    ui.Text("Drives", role: .label)
                    if not drive_plugged_in() {
                        ui.ListRow(
                            title: "No drive plugged in",
                            secondary: "Plug in a USB drive or a disk to keep the backup on it.",
                            secondary_lines: 3,
                            icon: .hard_drive,
                        )
                    }
                    for d in device.disks.drives.filter(d -> d.removable) {
                        for part in d.partitions.filter(
                            p -> (p.uuid ?? "") != "" and (p.mountpoint ?? "") != "",
                        ) {
                            let named = part.label ?? (d.model ?? d.name)
                            let uuid = part.uuid ?? ""
                            ui.ListRow(
                                title: named,
                                secondary: "{std.size_of(part.size_bytes - (part.used_bytes ?? 0), part.size_bytes, .si)} free",
                                icon: if b.draft_place == "drive" and b.draft_account == uuid {
                                    .circle_check
                                } else { .hard_drive },
                            ) {
                                on activate: choose_place(b, "drive", uuid, named)
                            }
                        }
                    }
                    ui.Text("A folder on {this_device_name()}", role: .label)
                    ui.ListRow(
                        title: if b.draft_place == "folder" {
                            b.draft_folder
                        } else { "Choose a folder" },
                        secondary: if b.draft_place == "folder" {
                            "Backed up while {this_device_name()} is on"
                        } else {
                            "Another disk of this device, or a folder synced elsewhere"
                        },
                        wrap_title: true,
                        secondary_lines: 3,
                        icon: if b.draft_place == "folder" { .circle_check } else { .folder },
                    ) {
                        on activate: file.choose_folder(keep_in_folder(b))
                    }
                    if b.draft_place != "folder" and chosen_account(b) != "" {
                        stack(gap: .tight) {
                            ui.Text(
                                if b.draft_place == "drive" {
                                    "Folder on the drive"
                                } else { "Folder" },
                                role: .label,
                            )
                            ui.TextInput(
                                bind: b.draft_folder,
                                placeholder: "Tilo backups/{here_name()}",
                            )
                        }
                    }
                    ui.Text(
                        "Everything is sealed on this device first: the place holds only pieces it cannot read.",
                        role: .caption,
                        secondary: true,
                    )
                }
            } else if b.step == "often" {
                stack(gap: .related) {
                    row(gap: .tight, wrap: true) {
                        ui.Chip("When you back up", selected: b.draft_every == "") {
                            on press: choose_every(b, "")
                        }
                        ui.Chip("Every hour", selected: b.draft_every == "hourly") {
                            on press: choose_every(b, "hourly")
                        }
                        ui.Chip("Every day", selected: b.draft_every == "daily") {
                            on press: choose_every(b, "daily")
                        }
                        ui.Chip("Every week", selected: b.draft_every == "weekly") {
                            on press: choose_every(b, "weekly")
                        }
                    }
                    if b.draft_every != "" {
                        stack(gap: .tight) {
                            ui.Text("Time", role: .label)
                            ui.TextInput(bind: b.draft_at, placeholder: "02:00")
                        }
                    }
                    if b.draft_every == "weekly" {
                        row(gap: .tight, wrap: true) {
                            for day in [0, 1, 2, 3, 4, 5, 6] {
                                ui.Chip(weekday_name(day), selected: b.draft_weekday == day) {
                                    on press: choose_weekday(b, day)
                                }
                            }
                        }
                    }
                }
            } else {
                stack(gap: .related) {
                    draft_row(b, "hourly", "Hourly runs to keep", b.draft_hourly)
                    draft_row(b, "daily", "Daily runs to keep", b.draft_daily)
                    draft_row(b, "weekly", "Weekly runs to keep", b.draft_weekly)
                    draft_row(b, "monthly", "Monthly runs to keep", b.draft_monthly)
                    ui.Text(
                        "It keeps at most {b.draft_hourly + b.draft_daily + b.draft_weekly + b.draft_monthly} runs; older ones go, and what only they held is collected",
                        role: .caption,
                        secondary: true,
                    )
                }
            }
            if b.trouble != "" {
                ui.Banner("That could not be done", message: b.trouble, kind: .warning)
            }
        }
    }
}

view draft_row(b: Backups, class: Text, label: Text, kept: Int) {
    row(gap: .related, align: .center) {
        ui.Text(label, role: .body, fill: 1.0)
        ui.Button("One fewer: {label}", icon: .minus, icon_only: true) {
            on press: draft_keep(b, class, -1)
        }
        ui.Text("{kept}", role: .label)
        ui.Button("One more: {label}", icon: .plus, icon_only: true) {
            on press: draft_keep(b, class, 1)
        }
    }
}

fn next_step(step: Text) -> Text {
    if step == "what" { "where" } else if step == "where" { "often" } else { "long" }
}

fn step_index(step: Text) -> Int {
    if step == "what" { 0 } else if step == "where" { 1 } else if step == "often" { 2 } else { 3 }
}
