app so.tilo.migrate "Migrations" (
    icon: .truck,
    category: .system,
    tagline: "Bring in what your computers and accounts hold",
    keywords: ["migrate", "import", "move", "bring in", "thunderbird", "browsers", "cloud storage"],
)

use so.tilo.migrate.engine as engine
use so.tilo.device as device
use so.tilo.session as session
use tilo.accounts as accounts
use tilo.workspace as workspace

/// Where a migration's run stands: offered, a source the device can read that nobody looked at
/// yet; reviewed, with what the source holds waiting to be chosen;
/// running, while the device that holds the data brings in what was chosen; stopped by a person,
/// keeping what it brought until then; failed, its failure saying why; or complete. The device
/// that holds the data moves it on as its run goes.
enum RunState {
    /// Not looked at yet
    offered (icon: .circle_plus)
    /// Reviewed
    reviewed
    /// Running
    running (icon: .refresh, tone: .info)
    /// Stopped
    stopped (icon: .square)
    /// Failed
    failed (icon: .triangle_alert, tone: .danger)
    /// Complete
    complete (icon: .circle_check, tone: .success)
}

/// Something the review found in the source: an account, a folder, an address book, a calendar.
/// Items stand under each other by `within`, the key of the item they sit under.
type Item {
    /// What the item is in the source, as the engine names it, unique within the migration.
    key: Text
    /// What sort of thing it is: "account", "folder", "address book".
    kind: Text
    title: Text
    /// How many things it holds, counted as `counts` says.
    count: Int = 0
    /// The plural noun of what `count` counts: "messages", "contacts".
    counts: Text = ""
    /// The key of the item it sits under; empty for one at the top.
    within: Text = ""
    /// Whether it is to be brought in.
    chosen: Bool = false
    /// What the review has to say about it: "Shared with you, read only".
    note: Text = ""
}

/// How many things of one kind the last run brought in: "contacts" 120.
type Count {
    kind: Text
    count: Int merge counter
}

/// One run of a migration and the keys of what it brought in, so undoing it forgets exactly
/// those.
type Run {
    /// Which run it is: the invocation of the engine's `start` that made it. (`.id` is the
    /// record's own id, which no field of it holds.)
    run: Text
    title: Text
    keys: Set<Text>
}

/// Bringing what one source holds into the workspace: a computer's home folders, its browsers,
/// a Thunderbird profile, a mail account, a cloud drive, a service's pages or issues. The device
/// that holds the data reads the source, lists what it found here, and brings in what people
/// choose; any member opens it and follows along.
type Migration (title: title) {
    /// The engine's key for the source: home, browsers, thunderbird, mail, gdrive, onedrive,
    /// dropbox, icloud, nextcloud, webdav, outline, linear, forgejo.
    source: Text
    /// What the source is, as a person reads it.
    title: Text
    /// The key of the device that holds the data and runs the source; empty for a source any
    /// device can run.
    device: Text = ""
    /// The profile, account or home the review read.
    handle: Text = ""
    items: Collection<Item>
    /// What the review could not read, each in a sentence.
    unreadable: Set<Text>
    /// What only the system the source is from opens, while it runs, each in a sentence: the
    /// migration started on that system brings it.
    while_it_runs: Set<Text>
    state: RunState = .reviewed
    /// The id of the current or last run.
    run: Text = ""
    run_title: Text = ""
    failure: Text = ""
    /// Why the device refused the last step asked of the migration; empty once a step goes
    /// through.
    refused: Text = ""
    /// How many of each kind the last run brought in.
    brought: Collection<Count>
    /// How many things the last run found already in the workspace.
    already_there: Int merge counter
    /// The keys of the items from this source already in the workspace.
    landed: Set<Text>
    /// What each run brought in.
    runs: Collection<Run>
    /// Why the device cannot read this source at all (no Thunderbird profile, no browser), as it
    /// said when it offered it; empty for one it can.
    unavailable: Text = ""
    /// What connecting asks for before the source can be read: the server's address, as its
    /// example reads (`https://cloud.example.com`), or empty when it takes none.
    asks_url: Text = ""
    /// The sign-in name connecting asks for, as its example reads (`you@example.com`), or empty.
    asks_login: Text = ""
    /// Whether the source is an account to connect before it is read.
    connects: Bool = false
    /// Who started the last run: told when it ends.
    started_by: Option<Actor> = .none
}

/// The workspace's migrations.
type Migrations {
    migrations: Collection<Migration>
}

root Migrations

default view migrations for Migrations

default view migration_page for Migration

row view migration_row for Migration

/// The device that reviewed `source` lists it: the migration for that source on that device,
/// made the first time, with its title and the handle the review read. What it could not read
/// is cleared; the review's items follow with `review_item`.
action reviewed(m: Migrations, source: Text, title: Text, device: Text, handle: Text) -> Migration (
    icon: .search,
    did: "reviewed a source",
) {
    let found = m.migrations.filter(x -> x.source == source and x.device == device).first()
    if let g = found {
        if (g.source == "disk" or drive_provider(g.source) != "") and g.handle != handle {
            // Different homes and drives can use the same item keys. Keep
            // prior runs available for undo without inheriting their choices.
            g.items.remove_where(i -> true)
            g.state = .reviewed
            g.failure = ""
            for c in g.brought {
                g.brought.remove(c)
            }
            g.already_there -= g.already_there
        }
        g.title = title
        g.handle = handle
        g.refused = ""
        if g.state == .offered or g.state == .complete {
            g.state = .reviewed
        }
        for what in g.unreadable {
            g.unreadable.remove(what)
        }
        for what in g.while_it_runs {
            g.while_it_runs.remove(what)
        }
        g
    } else {
        m.migrations.insert(Migration(source: source, title: title, device: device, handle: handle))
    }
}

/// A source the device that holds the data can read, as it offers it.
type Offered {
    /// The engine's key for the source.
    source: Text
    title: Text
    /// Why the device cannot read it at all; empty when it can.
    unavailable: Text = ""
    /// Whether it is an account to connect before it is read.
    connects: Bool = false
    /// The server's address connecting asks for, as its example reads, or empty.
    asks_url: Text = ""
    /// The sign-in name connecting asks for, as its example reads, or empty.
    asks_login: Text = ""
}

/// A home on a mounted drive. Only the home the person reviews goes into the workspace.
type DiskHome {
    person: Text
    location: Text
    path: Text
}

type Drives {
    device: Text = ""
    homes: Collection<DiskHome>
}

device root drives: Drives

/// What the engine's `sources` answers: the device that read them, and each source as the list
/// shows it.
type OfferedSources {
    /// The key of the device that holds the data.
    device: Text = ""
    /// Each source the device reads, as the list offers it.
    sources: List<Offered>
    disk_homes: Option<List<DiskHome>> = .none
}

/// The device `device` offers the sources `sources`: each is a migration the list shows for a
/// person to pick, made the first time, saying why the device cannot read it and what connecting
/// it asks for. The app writes this of the engine's answer, so the list is the app's own records
/// and a device without the app still lists the same sources to `tilo migrate sources`.
action offer(m: Migrations, device: Text, sources: List<Offered>) (
    icon: .circle_plus,
    did: "found sources",
) {
    for o in sources {
        let found = m.migrations.filter(x -> x.source == o.source and x.device == device).first()
        if let g = found {
            if g.unavailable != o.unavailable {
                g.unavailable = o.unavailable
            }
            if g.connects != o.connects {
                g.connects = o.connects
            }
            if g.asks_url != o.asks_url {
                g.asks_url = o.asks_url
            }
            if g.asks_login != o.asks_login {
                g.asks_login = o.asks_login
            }
        } else {
            m.migrations.insert(
                Migration(
                    source: o.source,
                    title: o.title,
                    device: device,
                    state: .offered,
                    unavailable: o.unavailable,
                    connects: o.connects,
                    asks_url: o.asks_url,
                    asks_login: o.asks_login,
                ),
            )
        }
    }
}

/// The device refused a step asked of `source` before anything of it was read, for `why`: the
/// source it offered says so until the next step goes through.
action source_refused(m: Migrations, source: Text, device: Text, why: Text) {
    if let g = m.migrations.filter(x -> x.source == source and x.device == device).first() {
        g.refused = why
    }
}

/// The review found the item `key`: it is kept as found, and one found before keeps whether a
/// person chose it; a new one is chosen as `chosen` says.
action review_item(
    g: Migration,
    key: Text,
    kind: Text,
    title: Text,
    count: Int,
    counts: Text,
    within: Text,
    note: Text,
    chosen: Bool,
) -> Item {
    if let i = g.items.filter(x -> x.key == key).first() {
        i.kind = kind
        i.title = title
        i.count = count
        i.counts = counts
        i.within = within
        i.note = note
        i
    } else {
        g.items.insert(
            Item(
                key: key,
                kind: kind,
                title: title,
                count: count,
                counts: counts,
                within: within,
                note: note,
                chosen: chosen,
            ),
        )
    }
}

/// A fresh review no longer found the items whose keys are not in `keep`: they go.
action forget_items(g: Migration, keep: List<Text>) {
    g.items.remove_where(i -> not keep.contains(i.key))
}

/// The review could not read `what`.
action unreadable(g: Migration, what: Text) {
    g.unreadable.add(what)
}

/// Only the system the source is from opens `what`, while it runs.
action while_it_runs(g: Migration, what: Text) {
    g.while_it_runs.add(what)
}

/// Chooses an item of `g` to be brought in, or leaves it out: the device that holds the data
/// keeps the choice, and the migration follows it there, as `choose_keys`.
action choose(g: Migration, i: Item, chosen: Bool = not i.chosen) (
    icon: .check,
    label: "Bring in",
) {
    engine.choose(
        source: g.source,
        account: reviewed_drive(g),
        items: [i.key],
        leave_out: not chosen,
    )
}

/// The device chose the items whose keys are `keys`, or left them out; with `only`, every other
/// item is left out.
action choose_keys(g: Migration, keys: List<Text>, chosen: Bool, only: Bool) {
    g.refused = ""
    for k in keys {
        if let i = g.items.filter(x -> x.key == k).first() {
            i.chosen = chosen
        }
    }
    if only {
        for i in g.items.filter(x -> x.chosen) {
            if not keys.contains(i.key) {
                i.chosen = false
            }
        }
    }
}

/// The device began the run `run`, or resumed it: it is running. A new run starts its counts
/// again; a resumed one goes on counting.
action begun(g: Migration, run: Text, title: Text) {
    g.items.remove_where(i -> i.kind == "account-to-connect")
    g.state = .running
    if g.run != run {
        for c in g.brought {
            g.brought.remove(c)
        }
        // A counter starts again by taking off what it holds.
        g.already_there -= g.already_there
    }
    g.run = run
    g.run_title = title
    g.failure = ""
    g.refused = ""
}

/// The run `run` brought in the items `keys`: `count` things of `kind`, and found `already` of
/// them in the workspace before.
action landed(g: Migration, run: Text, keys: List<Text>, kind: Text, count: Int, already: Int) {
    for k in keys {
        g.landed.add(k)
    }
    let r = if let x = g.runs.filter(x -> x.run == run).first() {
        x
    } else {
        g.runs.insert(Run(run: run, title: if run == g.run { g.run_title } else { "" }))
    }
    for k in keys {
        r.keys.add(k)
    }
    if count > 0 {
        if let c = g.brought.filter(x -> x.kind == kind).first() {
            c.count += count
        } else {
            g.brought.insert(Count(kind: kind, count: count))
        }
    }
    g.already_there += already
}

/// The run ended as `state`: stopped, failed with `failure`, or complete.
action ended(g: Migration, state: RunState, failure: Text) uses notify {
    require state == .stopped or state == .failed or state == .complete "A run ends stopped, failed or complete"
    g.state = state
    g.failure = failure
    if let who = g.started_by {
        if state == .complete {
            let brought = brought_said(g)
            notify(
                to: who,
                title: g.title,
                body: if not g.unreadable.is_empty() {
                    "Some items couldn’t be read. Open the import to review them."
                } else if brought != "" {
                    "Brought in {brought}"
                } else { "Everything chosen is here" },
                opens: g,
            )
        } else if state == .failed {
            notify(to: who, title: g.title, body: "Bringing in stopped: {failure}", opens: g)
        }
    }
}

/// The device took out of the workspace what the run `run` brought in: its keys are no longer
/// landed and the run is gone. Undoing the current run puts the migration back to reviewed.
action forgot_run(g: Migration, run: Text) {
    if let r = g.runs.filter(x -> x.run == run).first() {
        for k in r.keys {
            g.landed.remove(k)
        }
        g.runs.remove(r)
    }
    if g.run == run {
        g.items.remove_where(i -> i.kind == "account-to-connect")
        g.state = .reviewed
        for c in g.brought {
            g.brought.remove(c)
        }
        g.already_there -= g.already_there
        g.failure = ""
    }
    g.refused = ""
}

/// The device refused a step asked of `g`, for `why`: nothing chosen to bring in, a source it
/// cannot read, a run it cannot take back.
action refused(g: Migration, why: Text) {
    g.refused = why
}

/// Lists every source this device can bring things in from, each as a migration nobody looked at
/// yet: what a person picks from to start one. The device's engine lists them, and the app puts
/// what it answered in its own records.
primary action find_sources(m: Migrations) -> Result<Int, Text> (
    icon: .plus,
    label: "Bring something in",
    did: "looked for sources",
) {
    match json.decode<OfferedSources>(engine.sources()) {
        .ok(found) => {
            drives.device = found.device
            for old in drives.homes {
                drives.homes.remove(old)
            }
            if let homes = found.disk_homes {
                for home in homes {
                    drives.homes.insert(
                        DiskHome(person: home.person, location: home.location, path: home.path),
                    )
                }
            }
            offer(m, found.device, found.sources)
            return .ok(found.sources.len())
        }
        // The engine answers these itself, in the shape this app reads: an answer that is not
        // one is the device's fault, said as it is, and the list stays as it was.
        .err(why) => .err("the device answered sources this app cannot read: {why}"),
    }
}

/// Read `g`'s source again: what it holds now is what there is to choose from.
action review(g: Migration) (icon: .refresh, label: "Look again", did: "looked at a source again") {
    engine.review(source: g.source)
}

/// Review a home on this device without starting the import.
action review_home(g: Migration, path: Text) (icon: .folder, did: "reviewed a home") {
    engine.review(source: g.source, profile: path)
}

/// Signs in to the account `g` is, with the server's address and the sign-in name it asks for
/// and the password or key the person typed; the device keeps the secret in its vault and reads
/// the account once it is connected.
action connect(g: Migration, url: Text = "", login: Text = "", secret: Text = "") (
    icon: .link,
    label: "Connect",
    did: "connected a source",
) {
    require g.asks_url == "" or url.trim() != "" "Type the server's address"
    require g.asks_login == "" or login.trim() != "" "Type the name you sign in with"
    require secret != "" or g.source != "mail" and g.source != "imap" "Enter your mail password."
    require secret != "" or g.source != "nextcloud" "Enter your Nextcloud app password."
    if g.refused != "" {
        g.refused = ""
    }
    engine.connect(
        source: g.source,
        url: if url.trim() == "" { .none } else { .some(url.trim()) },
        login: if login.trim() == "" { .none } else { .some(login.trim()) },
        secret: if secret == "" { .none } else { .some(secret) },
    )
}

/// Bring in what is chosen of `g`'s source: the device that holds the data runs it as one run,
/// and the migration follows it there, as `begun`, `landed` and `ended`. The action lasts as long
/// as the run, and stopping it stops the run.
action start(g: Migration) (icon: .download, did: "started bringing in") {
    require g.items.any(x -> x.chosen and x.kind != "browser-profile") "Choose what to bring in first."
    g.started_by = .some(invoker)
    engine.start(source: g.source, account: reviewed_drive(g))
}

/// Stop `g`'s run after the item it is on: what it brought stays, and starting again resumes it.
action stop(g: Migration) (icon: .square, did: "stopped bringing in") {
    engine.stop(source: g.source)
}

/// Take what the run `r` brought in back out of the workspace.
action undo(g: Migration, r: Run) (icon: .undo_2, did: "took a run back") {
    engine.undo(run: r.run)
}

/// What the last run brought in, as a person reads it: "120 contacts, 3 accounts".
fn brought_said(g: Migration) -> Text {
    g.brought.map(c -> "{c.count} {c.kind}").join(", ")
}

/// The item `x` sits under, when it sits under one.
fn parent_of(g: Migration, x: Item, flat: Bool) -> Option<Item> {
    if flat or x.within == "" {
        .none
    } else {
        g.items.filter(p -> p.key == x.within).first()
    }
}

/// Every migration of the workspace, each opening beside the list.
view migrations(m: Migrations) {
    if m.migrations.is_empty() {
        std.document(m) {
            stack(gap: .related) {
                text("Bring your things over", role: .title)
                text(
                    "Find files, browsers and accounts on this computer or a connected drive. You choose what to copy.",
                    secondary: true,
                )
            }
            review_audience()
            ui.Button("Find sources", icon: .search, role: .primary) {
                on press: find_sources(m)
            }
            stack(gap: .none) {
                ui.ListRow(
                    "Open a drive in Files",
                    icon: .hard_drive,
                    secondary: "Open it before looking for files",
                    secondary_lines: 3,
                    mark: .arrow_up_right,
                    wrap_title: true,
                ) {
                    on activate: session.open_app(app: "so.tilo.file-explorer")
                }
                ui.ListRow(
                    "Connect an account",
                    icon: .cloud,
                    secondary: "Keep using mail, calendars or storage",
                    secondary_lines: 3,
                    mark: .arrow_up_right,
                    wrap_title: true,
                ) {
                    on activate: session.open_settings(link: "settings://accounts")
                }
            }
        }
    } else {
        std.browse(m, m.migrations) { g ->
            migration_row(g)
        }
    }
}

// The profile list is local. Opening a profile puts its review in the workspace.
view review_audience() {
    let access = workspace.access
    let destination = if access.known {
        if let gov = access.governance { gov.name.trim() } else { "" }
    } else { "" }
    let alone = if let gov = access.governance { gov.sole_member } else { false }
    stack(gap: .tight) {
        text(
            if destination == "" {
                "People in this workspace can see the review."
            } else if alone {
                "You’re the only member of {destination}."
            } else {
                "People in {destination} can see the review."
            },
            secondary: true,
        )
        ui.Link("settings://workspace", label: "People and access")
    }
}

/// Use the same person and drive as the picker. Only the scanning device
/// knows the local list, so keep the recorded source for other devices.
fn source_title(g: Migration) -> Text {
    if g.source == "disk" and drives.device == g.device {
        if let home = drives.homes.find(h -> h.path == g.handle) {
            "{home.person} · {home.location}"
        } else { g.title }
    } else { g.title }
}

fn local_review(g: Migration) -> Bool {
    g.state == .reviewed and (g.source == "browsers" or g.source == "disk")
}

/// A migration as a row: what the source is, where its run stands, and what it brought or why
/// it failed.
view migration_row(g: Migration) {
    let partial = g.state == .complete and not g.unreadable.is_empty()
    let brought = brought_said(g)
    ui.ListRow(
        source_title(g),
        secondary: if g.unavailable != "" {
            g.unavailable
        } else if g.state == .failed and g.failure != "" {
            g.failure
        } else if g.refused != "" { g.refused } else if brought != "" { brought },
        meta: if g.unavailable != "" {
            "Not here"
        } else if partial { "Check import" } else { g.state.label() },
        meta_tone: if g.state == .failed {
            .danger
        } else if partial {
            .warning
        } else if g.state == .complete {
            .success
        } else if g.state == .running { .info } else { .neutral },
        mark: if partial { .triangle_alert } else { g.state.icon() },
    )
}

fn drive_provider(source: Text) -> Text {
    if source == "gdrive" {
        "google-drive"
    } else if source == "icloud" {
        "icloud-drive"
    } else if source == "onedrive"
        or source == "dropbox"
        or source == "webdav"
        or source == "nextcloud" {
        source
    } else { "" }
}

fn reviewed_drive(g: Migration) -> Option<Text> {
    if drive_provider(g.source) != "" and g.handle != "" and g.handle != g.source {
        .some(g.handle)
    } else { .none }
}

fn source_label(g: Migration) -> Text {
    let provider = drive_provider(g.source)
    if provider == "" {
        g.handle
    } else if let a = accounts.accounts.accounts.find(
            a -> a.id == g.handle and a.provider == provider,
        ) {
        a.name
    } else { "" }
}

/// A migration's page: where its run stands, what the source holds to choose from, what could
/// not be read, and the runs that brought things in.
view migration_page(g: Migration) {
    state switching: Bool = false
    state editing: Option<Item> = .none
    let suggestions = if g.state == .complete {
        g.items.filter(x -> x.kind == "account-to-connect")
    } else { [] }
    let connecting = suggestions.any(x -> editing == .some(x))
    std.document(g) {
        if (g.source == "mail" or g.source == "imap")
            and g.state == .offered
            and g.unavailable == ""
            and g.connects
            and g.asks_url == "" {
            mail_start(g, editing)
        } else if g.source == "disk" and (g.state == .offered or switching) {
            let has_profiles = drives.device == g.device and not drives.homes.is_empty()
            if has_profiles {
                stack(gap: .related) {
                    text("Choose a profile", role: .title)
                    review_audience()
                }
                stack(gap: .tight) {
                    for home in drives.homes {
                        ui.ListRow(
                            home.person,
                            secondary: home.location,
                            wrap_title: true,
                            secondary_lines: 3,
                            mark: .chevron_right,
                        ) {
                            leading: {
                                ui.Avatar(name: home.person)
                            }
                            on activate: review_home(g, home.path).then(set(switching, false))
                        }
                    }
                }
            } else {
                stack(gap: .related) {
                    text("Connect your drive", role: .title)
                    text(
                        "Open the drive in Files, then come back and scan for profiles.",
                        secondary: true,
                    )
                }
            }
            row(gap: .related, wrap: true) {
                if not has_profiles {
                    ui.Button("Open Files", icon: .folder, role: .primary) {
                        on press: session.open_app(app: "so.tilo.file-explorer")
                    }
                }
                ui.Button("Scan drives", icon: .refresh, role: .plain) {
                    on press: find_sources(root Migrations)
                }
                if switching {
                    ui.Button("Cancel", role: .plain) {
                        on press: set(switching, false)
                    }
                }
            }
            if g.refused != "" {
                ui.Banner("Couldn’t open this profile", message: g.refused, kind: .warning)
            }
        } else {
            let picking_drive = (g.state == .offered or switching)
                and drive_provider(g.source) != ""
                and g.unavailable == ""
            let reviewing = local_review(g)
            stack(gap: if reviewing { .related } else { .group }) {
                if not picking_drive and g.state != .complete and g.state != .running {
                    stack(gap: .related) {
                        text(
                            if not reviewing {
                                source_title(g)
                            } else if g.source == "disk" {
                                "Choose what to copy"
                            } else { "Choose browser data" },
                            role: .title,
                        )
                        if g.unavailable == "" {
                            let destination = if let gov = workspace.access.governance {
                                gov.name
                            } else { "" }
                            row(gap: .related, align: .center, wrap: true) {
                                text(
                                    if reviewing {
                                        if destination == "" {
                                            "Copy to this workspace"
                                        } else { "Copy to {destination}" }
                                    } else if destination == "" {
                                        "This workspace"
                                    } else { "Workspace: {destination}" },
                                    secondary: reviewing,
                                )
                                ui.Link(
                                    "settings://workspace",
                                    label: if reviewing {
                                        "Who has access?"
                                    } else { "People and access" },
                                )
                            }
                        }
                    }
                }
                if g.state == .offered or switching {
                    source_start(g, switching)
                } else if not connecting {
                    migration_body(g)
                    if drive_provider(g.source) != "" and g.state != .running {
                        ui.Button("Choose another drive", icon: .cloud, role: .plain) {
                            on press: set(switching, true)
                        }
                    }
                }
            }
            if not suggestions.is_empty() {
                accounts_to_connect(suggestions, editing)
            }
            if g.source == "disk" and g.state != .running and not connecting {
                ui.Button("Choose another profile", icon: .folder, role: .plain) {
                    on press: set(switching, true)
                }
            }
        }
    }
}

view mail_access() {
    let destination = if let gov = workspace.access.governance { gov.name } else { "" }
    stack(gap: .tight) {
        text(
            if destination == "" {
                "This workspace will be able to read, send and delete mail."
            } else {
                "Members with access in {destination} will be able to read, send and delete mail."
            },
            secondary: true,
        )
        ui.Link("settings://workspace", label: "People and access")
    }
}

/// Offer the same provider approval as a browser suggestion without storing a
/// suggestion or an address in the workspace just to show the picker.
view mail_start(g: Migration, editing: State<Option<Item>>) {
    state manual: Bool = false
    state login: Text = ""
    state password: Text = ""
    if let choice = editing {
        account_to_connect(choice, editing)
    } else if manual {
        let mailbox = accounts.accounts.accounts.find(
            a -> a.kind == .mail
                and login.trim() != ""
                and a.address.lower() == login.trim().lower(),
        )
        let close = set(password, "").then(set(login, "")).then(set(manual, false))
        text("IMAP mailbox", role: .title)
        form {
            field("Email address") {
                ui.TextInput(bind: login, placeholder: g.asks_login, autofocus: true) {
                    on changed: set(password, "")
                }
            }
            if mailbox == .none {
                field("Password", help: "Saved in the workspace vault.") {
                    ui.Labelled("Password") {
                        ui.TextInput(bind: password, secret: true, placeholder: "Mail password")
                    }
                }
            }
        }
        if let account = mailbox {
            mailbox_row(account)
            ui.Button("Done", role: .plain) {
                on press: close
            }
        } else {
            mail_access()
            if g.refused != "" {
                ui.Banner("Mail isn’t connected", message: g.refused, kind: .warning)
            }
            row(gap: .related, wrap: true) {
                ui.Button("Connect mail", role: .primary) {
                    on press: connect(g, login: login, secret: password).then(set(password, ""))
                }
                ui.Button("Cancel", role: .plain) {
                    on press: close
                }
            }
        }
    } else {
        let destination = if let gov = workspace.access.governance { gov.name } else { "" }
        stack(gap: .tight) {
            text("Connect mail", role: .title)
            row(gap: .related, align: .center, wrap: true) {
                text(
                    if destination == "" { "This workspace" } else { destination },
                    secondary: true,
                )
                ui.Link("settings://workspace", label: "Who has access?")
            }
        }
        stack(gap: .tight) {
            for choice in [
                Item(key: "mail/google", kind: "account-to-connect", title: "Google"),
                Item(key: "mail/microsoft", kind: "account-to-connect", title: "Microsoft"),
            ] {
                ui.ListRow(
                    choice.title,
                    secondary: if choice.key == "mail/google" {
                        "Gmail and Google Workspace"
                    } else { "Outlook and Microsoft 365" },
                    icon: .mail,
                    mark: .chevron_right,
                ) {
                    on activate: set(editing, .some(choice))
                }
            }
            ui.ListRow(
                "Other mail account",
                secondary: "IMAP with a password",
                icon: .mail,
                mark: .chevron_right,
            ) {
                on activate: set(manual, true)
            }
        }
        ui.Link("settings://accounts", label: "Manage accounts")
    }
}

/// A source nobody looked at yet: why the device cannot read it, the account to connect first,
/// or looking at what it holds.
view source_start(g: Migration, switching: State<Bool>) {
    state url: Text = ""
    state login: Text = ""
    state secret: Text = ""
    let close = set(secret, "").then(set(switching, false))
    let provider = drive_provider(g.source)
    let browser = g.source == "gdrive" or g.source == "onedrive" or g.source == "dropbox"
    let drives = accounts.accounts.accounts.filter(
        a -> provider != ""
            and a.kind == .cloud
            and a.provider == provider
            and a.enabled
            and not a.paused
            and (a.status == .connected or a.status == .syncing),
    )
    stack(gap: .tight) {
        if g.unavailable != "" {
            ui.Banner("This computer cannot bring this in", message: g.unavailable, kind: .info)
        } else if provider != "" {
            let destination = if let gov = workspace.access.governance { gov.name } else { "" }
            row(gap: .related, align: .center) {
                ui.Icon(.cloud, size: .large, accent: true)
                stack(fill) {
                    text("Copy from {g.title}", role: .title)
                }
            }
            text(
                if destination == "" {
                    "People in this workspace can see the file names you review."
                } else {
                    "People in {destination} can see the file names you review."
                },
                secondary: true,
            )
            ui.Link("settings://workspace", label: "People and access")
            if not drives.is_empty() {
                text("Choose a drive to review", role: .heading)
            } else if browser {
                text("Choose what to copy after signing in.")
            }
            for drive in drives {
                ui.ListRow(
                    drive.name,
                    secondary: drive.address,
                    icon: .cloud,
                    mark: .chevron_right,
                ) {
                    on activate: engine.review(source: g.source, account: drive.id).then(close)
                }
            }
        }
        if g.unavailable == "" and g.connects and not browser {
            if provider == "" {
                text(
                    "Connect the account first. Nothing is brought in until you choose what.",
                    secondary: true,
                )
            } else if not drives.is_empty() {
                text("Use another account", role: .heading)
            }
            let nextcloud = g.source == "nextcloud"
            let credential = if nextcloud { "App password" } else { "Password or key" }
            form {
                if g.asks_url != "" {
                    field("Server") {
                        ui.TextInput(
                            bind: url,
                            placeholder: g.asks_url,
                            autofocus: true,
                            verbatim: true,
                        ) {
                            on changed: set(secret, "")
                        }
                    }
                }
                if g.asks_login != "" {
                    field("Sign in as") {
                        ui.TextInput(bind: login, placeholder: g.asks_login) {
                            on changed: set(secret, "")
                        }
                    }
                }
                field(
                    credential,
                    help: if nextcloud {
                        "Create one in Nextcloud under Settings → Security. It stays in this computer’s vault."
                    } else { "Kept in this computer's vault." },
                ) {
                    ui.Labelled(credential) {
                        ui.TextInput(
                            bind: secret,
                            secret: true,
                            placeholder: if nextcloud {
                                "Nextcloud app password"
                            } else { "Enter password or API key" },
                        )
                    }
                }
            }
        } else if g.unavailable == "" and not g.connects and provider == "" {
            text("See what it holds, then choose what to bring in.", secondary: true)
            ui.Button("Look at what it holds", icon: .search) {
                on press: review(g)
            }
        }
        row(gap: .related, align: .center, wrap: true) {
            if g.unavailable == "" {
                if browser {
                    ui.Button(
                        if drives.is_empty() {
                            "Continue in browser"
                        } else { "Use another account" },
                        icon: .arrow_up_right,
                        role: if drives.is_empty() { .primary } else { .plain },
                    ) {
                        on press: connect(g).then(close)
                    }
                } else if g.connects {
                    ui.Button(
                        "Connect",
                        icon: .link,
                        role: if drives.is_empty() { .primary } else { .plain },
                    ) {
                        on press: connect(g, url, login, secret).then(close)
                    }
                }
                if provider != "" {
                    ui.Link("settings://accounts", label: "Manage accounts")
                }
            }
            if switching {
                ui.Button("Cancel", role: .plain) {
                    on press: close
                }
            }
        }
        if g.refused != "" {
            ui.Banner("That could not be done", message: g.refused, kind: .warning)
        }
    }
}

/// A migration that was looked at: where its run stands, what the source holds to choose from,
/// what could not be read, and the runs that brought things in.
view migration_body(g: Migration) {
    state details: Bool = false
    let reviewing = local_review(g)
    stack(gap: if reviewing { .related } else { .group }) {
        if g.state == .complete or g.state == .running {
            stack(gap: .related) {
                row(gap: .related, align: .center) {
                    if g.state == .running {
                        ui.Icon(.download, size: .large, accent: true)
                    } else if g.unreadable.is_empty() {
                        ui.Icon(.circle_check, size: .large, tone: .success)
                    } else {
                        ui.Icon(.triangle_alert, size: .large, tone: .warning)
                    }
                    stack(fill, gap: .tight) {
                        text(
                            if g.state == .running {
                                "Importing"
                            } else if g.unreadable.is_empty() {
                                "Import complete"
                            } else { "Items skipped" },
                            role: .title,
                        )
                        if let gov = workspace.access.governance {
                            if gov.name != "" {
                                text(gov.name, secondary: true)
                            }
                        }
                        ui.Link("settings://workspace", label: "Who has access?")
                    }
                    if g.state == .running {
                        ui.Button("Stop", icon: .square, size: .small) {
                            on press: stop(g)
                        }
                    } else {
                        ui.Button(
                            "Import details",
                            icon: if details { .chevron_up } else { .chevron_down },
                            icon_only: true,
                            role: .plain,
                        ) {
                            on press: set(details, not details)
                        }
                    }
                }
                if g.state == .running {
                    ui.ProgressBar(label: if g.run_title != "" { g.run_title } else { g.title })
                    text(
                        "You can resume later. Anything already copied stays here.",
                        role: .caption,
                        secondary: true,
                    )
                }
            }
            stack(gap: .related) {
                if g.state == .complete {
                    for what in g.unreadable {
                        text(what, secondary: true)
                    }
                }
                if details and g.state == .complete {
                    text(g.title)
                    let label = source_label(g)
                    if label != "" {
                        text(label, role: .caption, secondary: true)
                    }
                }
                if g.state == .complete and (details or not g.unreadable.is_empty()) {
                    ui.Button("Look again", icon: .refresh) {
                        on press: review(g)
                    }
                }
                // A drive can hold both files and browser profiles. Link each
                // result to the app that received it, even on a partial import.
                stack(gap: .tight) {
                    // Ask the workspace to open Browser's published root. Importing
                    // the package here would ship Browser and its dependencies again.
                    // Browser's app.ids fixes these view ids. Open beside the root
                    // so a running browser keeps its page and private windows intact.
                    let library = resource("tl:so.tilo.browser:root-hh26i3w2", of: host.Resource)
                    let bookmarks_view = "om3gate3"
                    let history_view = "j3nozwyy"
                    for c in g.brought {
                        if c.kind == "files" {
                            ui.ListRow(
                                "Files",
                                icon: .folder,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open_app(app: "so.tilo.file-explorer")
                            }
                        } else if c.kind == "contacts" {
                            ui.ListRow(
                                "Contacts",
                                icon: .users,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open_app(app: "so.tilo.contacts")
                            }
                        } else if c.kind == "events" {
                            ui.ListRow(
                                "Calendar events",
                                icon: .calendar,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open_app(app: "so.tilo.calendar")
                            }
                        } else if c.kind == "accounts" {
                            ui.ListRow(
                                "Accounts",
                                icon: .settings,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open_settings(link: "settings://accounts")
                            }
                        } else if c.kind == "bookmarks" {
                            ui.ListRow(
                                "Bookmarks",
                                icon: .bookmark,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open(
                                    library,
                                    view: bookmarks_view,
                                    beside: library.id(),
                                )
                            }
                        } else if c.kind == "pages of history" {
                            ui.ListRow(
                                "Browsing history",
                                icon: .history,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open(
                                    library,
                                    view: history_view,
                                    beside: library.id(),
                                )
                            }
                        } else if c.kind == "sign-ins" {
                            ui.ListRow(
                                "Website sign-ins",
                                icon: .globe,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open_app(app: "so.tilo.browser")
                            }
                        } else if c.kind == "passwords" {
                            ui.ListRow(
                                "Passwords",
                                icon: .key,
                                meta: "{c.count}",
                                mark: .arrow_up_right,
                            ) {
                                on activate: session.open_app(app: "so.tilo.passwords")
                            }
                        } else {
                            text("{c.count} {c.kind}", secondary: true)
                        }
                    }
                    if g.already_there > 0 {
                        text("{g.already_there} already here", secondary: true)
                    }
                }
            }
        } else if not reviewing {
            run_status(g)
        }
        if g.refused != "" {
            ui.Banner("That could not be done", message: g.refused, kind: .warning)
        }
        // The migration on the old system is started there with a code from this one: what this
        // device adds, as Devices does.
        for what in g.while_it_runs {
            row(gap: .related, align: .center, wrap: true) {
                text(what, secondary: true)
                ui.Button("Start it there", icon: .monitor_smartphone, size: .small) {
                    on press: device.show_pair_device(device.invite)
                }
            }
        }
        if g.state != .complete and not g.unreadable.is_empty() {
            section("Could not be read") {
                for what in g.unreadable {
                    text(what, secondary: true)
                }
            }
        }
        if g.state != .complete and g.state != .running {
            stack(gap: .related) {
                let flat = reviewing
                    and g.source == "browsers"
                    and g.items.filter(x -> x.kind == "browser-profile").len() == 1
                if reviewing {
                    if not g.items.is_empty() {
                        review_selection(g)
                    }
                } else {
                    text("What to bring in", role: .heading)
                }
                if g.items.is_empty() {
                    ui.EmptyState(
                        "The review found nothing to bring in",
                        icon: .inbox,
                        inline: true,
                    )
                } else {
                    // The rows are built as they scroll into view, so a source of ten thousand items
                    // costs the rows on screen. An item has no page of its own: its row is all of it.
                    ui.VirtualList(tree: not flat, in_column: false, name: "What to bring in") {
                        for x in g.items.filter(x -> x.kind != "account-to-connect") {
                            ui.ListItem(
                                item: x,
                                presence: lenses(x).find(l -> not l.mine)?.who,
                                parent: parent_of(g, x, flat),
                            ) {
                                item_row(g, x)
                            }
                        }
                    }
                }
            }
        }
        if reviewing {
            run_status(g)
        }
        if not g.runs.is_empty() and g.state != .running and (details or g.state != .complete) {
            section("Runs") {
                for r in g.runs {
                    run_row(g, r)
                }
            }
        }
    }
}

/// Browser sign-ins are suggestions. Only a person's explicit choice starts a provider flow.
view accounts_to_connect(suggestions: List<Item>, editing: State<Option<Item>>) {
    // Profiles can suggest the same mailbox. A provider without an
    // address opens the same blank prompt regardless of the profile.
    let mail = suggestions
        .filter(x -> mail_provider(x) != "")
        .group(x -> mail_provider(x) + ":" + x.note.trim().lower())
        .sort_by(hint -> hint.key)
        .flat_map(hint -> hint.items.take(1))
    let selected = mail.find(x -> editing == .some(x))
    // Keep the same form mounted until the person finishes or cancels approval.
    let shown = if let current = selected { [current] } else { mail }
    stack(gap: .related) {
        if selected == .none {
            text("Connect accounts", role: .heading)
        }
        for x in shown {
            account_to_connect(x, editing)
        }
        if selected == .none {
            ui.ListRow("Calendars and cloud storage", icon: .cloud, mark: .arrow_up_right) {
                on activate: session.open_settings(link: "settings://accounts")
            }
        }
    }
    if selected == .none {
        let music = suggestions.any(x -> x.key.ends_with("/spotify"))
        let discord = suggestions.any(x -> x.key.ends_with("/discord"))
        if music or discord {
            stack(gap: .tight) {
                text("Open apps", role: .heading)
                if music {
                    ui.ListRow("Spotify in Music", icon: .music, mark: .arrow_up_right) {
                        on activate: session.open_app(app: "so.tilo.music")
                    }
                }
                if discord {
                    ui.ListRow("Discord", icon: .discord, mark: .arrow_up_right) {
                        on activate: session.open_app(app: "so.tilo.discord")
                    }
                }
            }
        }
    }
}

fn mail_provider(x: Item) -> Text {
    if x.key.ends_with("/google") {
        "google"
    } else if x.key.ends_with("/microsoft") { "microsoft" } else { "" }
}

fn matching_mailbox(provider: Text, address: Text) -> Option<accounts.AccountView> {
    accounts.accounts.accounts.find(
        a -> provider != ""
            and address != ""
            and a.kind == .mail
            and a.provider == provider
            and a.address.lower() == address.lower(),
    )
}

fn mail_reconnect(mailbox: Option<accounts.AccountView>) -> Text {
    // A mail-only approval must never change the services of a wider account.
    if let a = mailbox {
        if a.status == .needs-reconnect
            and a.enabled
            and not a.paused
            and a.services.mail
            and not a.services.calendar
            and not a.services.files {
            a.id
        } else { "" }
    } else { "" }
}

/// Sign in with the suggested provider to add mail to this workspace.
action start_mail_sign_in(x: Item, address: Text) -> Result<accounts.SignInStep, Text> {
    require x.kind == "account-to-connect" and mail_provider(x) != "" "Choose a mail account"
    require address.trim() != "" "Enter your email address first."
    let provider = mail_provider(x)
    let mailbox = matching_mailbox(provider, address.trim())
    let reconnect = mail_reconnect(mailbox)
    if mailbox != .none and reconnect == "" {
        return .err("This mailbox is already in the workspace.")
    }
    try accounts.begin_sign_in(
        provider: provider,
        address: address.trim(),
        account: reconnect,
        mail: true,
    )
}

view mailbox_row(a: accounts.AccountView) {
    let ready = a.enabled
        and a.services.mail
        and not a.paused
        and (a.status == .connected or a.status == .syncing)
    ui.ListRow(
        if not a.enabled or not a.services.mail {
            "Mail is turned off"
        } else if a.paused {
            "Mail sync paused"
        } else if ready {
            "Open Mail"
        } else if a.status == .needs-reconnect {
            "Sign in again in Settings"
        } else if a.status == .error {
            "Mail couldn’t sync"
        } else if a.status == .waiting { "Waiting for a connection" } else { "Manage mail" },
        secondary: a.address,
        icon: if ready { .mail } else { .settings },
        mark: .arrow_up_right,
    ) {
        on activate: if ready {
            session.open_app(app: "so.tilo.mail")
        } else {
            session.open_settings(link: "settings://accounts")
        }
    }
}

/// The browser can identify a provider without knowing the mailbox. An account with the
/// same provider alone cannot tell us whether this is already the workspace's mail.
view account_to_connect(x: Item, editing: State<Option<Item>>) {
    state problem: Text = ""
    state pending: Text = ""
    state checked: Bool = false
    state open: Text = ""
    state code: Text = ""
    state typed: Text = ""
    let active = editing == .some(x)
    let review = set(pending, "").then(set(checked, false)).then(set(open, "")).then(set(code, ""))
    let clear = review.then(set(editing, .none)).then(set(problem, "")).then(set(typed, ""))
    let close = if pending != "" {
        accounts.cancel_sign_in(signIn: pending).then(clear)
    } else { clear }
    let provider = mail_provider(x)
    let address = if active { typed.trim() } else { x.note.trim() }
    let mailbox = matching_mailbox(provider, address)
    let reconnect = mail_reconnect(mailbox)
    let can_sign_in = mailbox == .none or reconnect != ""
    let mail_title = if reconnect != "" { "Reconnect {x.title} mail" } else { "Add {x.title} mail" }
    stack(gap: .related) {
        if not can_sign_in {
            if let a = mailbox {
                mailbox_row(a)
            }
        } else if provider != "" and not active {
            ui.ListRow(mail_title, secondary: x.note, icon: .mail, mark: .chevron_right) {
                on activate: set(typed, x.note).then(set(editing, .some(x)))
            }
        } else if active {
            if pending == "" {
                text(mail_title, role: .title)
            } else {
                text("Finish in your browser", role: .title)
                let destination = if let gov = workspace.access.governance { gov.name } else { "" }
                text(
                    if destination == "" {
                        "Choose this account to connect mail to this workspace."
                    } else {
                        "Choose this account to connect mail to {destination}."
                    },
                    secondary: true,
                )
                text(address, role: .heading)
            }
        }
        if active and pending == "" {
            stack(gap: .tight) {
                text("Email address", role: .caption)
                ui.Labelled("Email address") {
                    ui.TextInput(
                        bind: typed,
                        placeholder: "Email address",
                        autofocus: x.note == "",
                    ) {
                        on changed: set(problem, "").then(set(checked, false))
                    }
                }
            }
            if (problem != "" or checked) and can_sign_in {
                ui.Banner(
                    "Mail isn’t connected",
                    message: if problem != "" {
                        problem
                    } else {
                        "This sign-in ended. If the mailbox hasn’t appeared, sign in again."
                    },
                    kind: .warning,
                )
            }
            if not can_sign_in {
                text("This mailbox is already in the workspace.", secondary: true)
            } else {
                mail_access()
            }
            row(gap: .related, wrap: true) {
                if can_sign_in {
                    ui.Button(
                        "Sign in with {x.title}",
                        icon: .log_in,
                        role: .primary,
                        enabled: address != "",
                        description: if address == "" {
                            "Enter your email address first."
                        } else { "" },
                    ) {
                        on press: {
                            let answer = start_mail_sign_in(x, address)
                            match answer {
                                .ok(step) => set(problem, "")
                                    .then(set(checked, false))
                                    .then(set(pending, step.id))
                                    .then(set(open, step.open))
                                    .then(set(code, step.code)),
                                .err(why) => set(problem, why),
                            }
                        }
                    }
                }
                ui.Button("Cancel", role: .plain) {
                    on press: close
                }
            }
        } else if active and pending != "" and can_sign_in {
            if open != "" {
                ui.Link(open, label: "Sign in on {x.title}'s page")
            }
            if code != "" {
                text(code, role: .heading)
            }
            if checked {
                text("Still waiting for approval in your browser.", secondary: true)
            }
            ui.Button("Check sign-in", icon: .refresh, role: .primary) {
                on press: {
                    let status = accounts.check_mail_sign_in(signIn: pending)
                    if status.waiting {
                        set(checked, true)
                    } else if status.failure != "" {
                        accounts
                            .cancel_sign_in(signIn: pending)
                            .then(review)
                            .then(set(problem, status.failure))
                    } else { review.then(set(checked, true)) }
                }
            }
            row(gap: .group, wrap: true) {
                ui.Button("Change address", role: .plain) {
                    on press: accounts.cancel_sign_in(signIn: pending).then(review)
                }
                ui.Button("Cancel sign-in", role: .plain) {
                    on press: close
                }
            }
        } else if active {
            ui.Button("Done", role: .plain) {
                on press: clear
            }
        }
    }
}

/// Count the choices, not the profile headings. Shortcuts change the review only.
view review_selection(g: Migration) {
    let choices = g.items.filter(
        x -> x.kind != "browser-profile" and x.kind != "account-to-connect",
    )
    let selected = choices.filter(x -> x.chosen).len()
    let bookmarks = choices.filter(x -> x.kind == "bookmarks")
    let history = choices.filter(x -> x.kind == "history")
    let bookmarks_only = g.source == "browsers"
        and not bookmarks.is_empty()
        and choices.len() > bookmarks.len()
    row(gap: .group, align: .center, wrap: true) {
        text("{selected} of {choices.len()} selected", secondary: true, live: .polite)
        if bookmarks_only or bookmarks.len() > 1 or history.len() > 1 {
            ui.MenuButton("Quick select", icon: .list_checks, role: .plain) {
                if bookmarks_only {
                    ui.MenuItem("Bookmarks only", icon: .bookmark) {
                        on choose: engine.choose(
                            source: g.source,
                            items: bookmarks.map(x -> x.key),
                            only: true,
                        )
                    }
                }
                // A profile key also selects credentials. Only send leaf keys.
                for kind in ["bookmarks", "history"] {
                    let parts = if kind == "bookmarks" { bookmarks } else { history }
                    if parts.len() > 1 {
                        let clear = not parts.any(x -> not x.chosen)
                        ui.MenuItem(
                            if kind == "bookmarks" {
                                if clear {
                                    "Deselect all bookmarks"
                                } else { "Select all bookmarks" }
                            } else if clear {
                                "Deselect all history"
                            } else { "Select all history" },
                            icon: if kind == "bookmarks" { .bookmark } else { .history },
                        ) {
                            on choose: engine.choose(
                                source: g.source,
                                items: parts.map(x -> x.key),
                                leave_out: clear,
                            )
                        }
                    }
                }
                if selected > 0 {
                    ui.MenuItem("Clear selection", icon: .x) {
                        on choose: engine.choose(source: g.source, only: true)
                    }
                }
            }
        } else if selected > 0 {
            ui.Button("Clear selection", role: .plain, size: .small) {
                on press: engine.choose(source: g.source, only: true)
            }
        }
    }
}

/// Where the run stands: its state, what it brought so far, and why it failed.
view run_status(g: Migration) {
    stack(gap: .related) {
        if not local_review(g) {
            row(gap: .related, wrap: true) {
                ui.Badge(g.state.label(), tone: if g.state == .failed { .danger } else { .neutral })
                if g.state != .reviewed and g.run_title != "" {
                    text(g.run_title, secondary: true)
                }
            }
            let label = source_label(g)
            if label != "" {
                text(label, role: .caption, secondary: true)
            }
        }
        // Remain visible beside the action even with a collapsed profile.
        if g.source == "browsers" or g.source == "disk" {
            if g.items.any(x -> x.chosen and x.kind == "passwords") {
                text("Passwords go into the workspace vault.", secondary: true)
            }
            if g.items.any(x -> x.chosen and x.kind == "sign-ins") {
                text("Website sign-ins let people with access open sites as you.", secondary: true)
            }
        }
        row(gap: .related, wrap: true) {
            if not g.items.is_empty() {
                ui.Button(
                    if g.state == .stopped {
                        "Resume"
                    } else if g.state == .failed { "Try again" } else { "Bring in" },
                    icon: .download,
                    role: .primary,
                ) {
                    on press: start(g)
                }
            }
            ui.Button("Look again", icon: .refresh, role: .plain) {
                on press: review(g)
            }
        }
        if g.state == .failed and g.failure != "" {
            ui.Banner("The run stopped on an error", message: g.failure, kind: .error)
        }
        if not g.brought.is_empty() or g.already_there > 0 {
            ui.Facts {
                for c in g.brought {
                    ui.Fact("{c.count} {c.kind}")
                }
                if g.already_there > 0 {
                    ui.Fact("{g.already_there} already here")
                }
            }
        }
    }
}

/// An item of the source as a row: whether it is chosen, what it is, how many things it holds
/// and what the review says of it.
view item_row(g: Migration, x: Item) {
    if x.kind == "browser-profile" {
        text(x.title, role: .heading)
    } else if (g.source == "browsers" or g.source == "disk")
        and (x.kind == "folder"
            or x.kind == "bookmarks"
            or x.kind == "history"
            or x.kind == "passwords"
            or x.kind == "sign-ins") {
        stack(gap: .tight) {
            let category = if x.kind == "folder" {
                x.title
            } else if x.kind == "bookmarks" {
                "Bookmarks"
            } else if x.kind == "history" {
                "Browsing history"
            } else if x.kind == "passwords" { "Passwords" } else { "Website sign-ins" }
            row(gap: .tight, align: .center) {
                stack(fill) {
                    ui.Checkbox(bind: x.chosen, label: category) {
                        on check: choose(g, x)
                    }
                }
                if x.kind == "folder" {
                    text("{x.count} {x.counts}", role: .caption, secondary: true, numeric: true)
                } else {
                    text("{x.count}", secondary: true, numeric: true)
                }
            }
            if x.note != "" {
                text(x.note, role: .caption, secondary: true)
            }
        }
    } else {
        row(gap: .tight, align: .center) {
            ui.Checkbox(bind: x.chosen) {
                on check: choose(g, x)
            }
            stack(fill) {
                text(x.title)
                if x.note != "" {
                    text(x.note, role: .caption, secondary: true)
                }
            }
            if drive_provider(g.source) != "" {
                if x.kind == "folder" {
                    ui.Icon(.folder)
                } else if x.counts != "" {
                    text(x.counts, role: .caption, secondary: true, numeric: true)
                }
            } else if x.count > 0 {
                text("{x.count} {x.counts}", role: .caption, secondary: true, numeric: true)
            }
        }
    }
}

/// A run as a row: its title, how many things it brought in, and taking it back.
view run_row(g: Migration, r: Run) {
    row(gap: .related) {
        ui.ListRow(r.title, secondary: "{r.keys.len()} items")
        if g.state != .running {
            ui.Button("Undo", icon: .undo_2, role: .plain) {
                on press: undo(g, r)
            }
        }
    }
}
