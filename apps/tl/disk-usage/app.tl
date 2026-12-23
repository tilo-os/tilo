app so.tilo.disk-usage "Disk Usage Analyzer" (
    icon: .chart_pie,
    category: .system,
    tagline: "Shows which folders and files take up space",
    keywords: ["disk space", "storage", "space", "large files", "cleanup", "clean up", "free space", "what takes space", "disk usage analyzer", "baobab", "filelight", "speicherplatz", "festplattenplatz", "platz", "belegt", "aufräumen", "aufraeumen", "große dateien", "grosse dateien", "speicherbelegung"],
)

use so.tilo.session as session

op "scan"
op "entries"

/// One folder in the folder measured: what it holds, all the way down.
type Measure {
    name: Text
    path: Text
    bytes: Int
    files: Int
}

/// What a folder and every folder under it hold, as one walk through the files service sums it.
type Totals {
    bytes: Int
    files: Int
    unreadable: Int
}

/// A folder measured lately, offered again.
type Recent (title: label) {
    path: Text
    label: Text
    /// When it was measured last, newest first.
    seen: Time
}

/// The analyzer: the folder measured now or last, what its folders take, and the folders
/// measured lately.
type Analyzer (title: label, untitled: "Disk Usage") {
    /// The folder measured or being measured; empty while the places page shows.
    folder: Text
    /// What the folder is called: a place by its name, any other folder by its own.
    label: Text
    /// The folders directly in it, each with what it holds all the way down.
    entries: Collection<Measure>
    /// What the measured folders hold together, and how many files they hold.
    total: Int
    files: Int
    /// How many entries of the folder could not be read.
    unreadable: Int
    /// Why the folder could not be read; empty while it can.
    trouble: Text
    /// What the window says under the folders: that a measuring was stopped, and when.
    notice: Text
    /// The measuring under way, by the job the device gave it; empty when nothing runs.
    job: Text
    /// How much the measuring has seen so far.
    seen_bytes: Int
    seen_files: Int
    /// The folders of a picked folder the files service has yet to read, and how far the walk
    /// through them has got: the app's own process has no path to a folder it did not make.
    todo: List<Text>
    todo_at: Int
    /// How a picked folder is measured: by walking it, rather than by the device's scan.
    walking: Bool
    /// The folder an analysis started from: going back from it shows the places page again.
    root: Text
    /// The folders measured lately, newest first.
    recents: Collection<Recent>
}

device root analyzer: Analyzer

default view analyzer for Analyzer

/// The places the app offers: this device's home folder, the workspace's files and the file
/// system.
fn place_label(path: Text) -> Text {
    if path == "~" {
        "Home"
    } else if path == "/" {
        "File system"
    } else if path == "/var/workspace" {
        "Workspace"
    } else if let name = path.split("/").filter(p -> p != "").last() { name } else { path }
}

/// The folder above `path`, or `/` at the top.
fn parent_of(path: Text) -> Text {
    if path == "/" or path == "~" or path == "" {
        "/"
    } else {
        let parts = path.split("/").filter(p -> p != "")
        if parts.len() <= 1 {
            "/"
        } else {
            "/" + parts.take(parts.len() - 1).join("/")
        }
    }
}

/// The folder the person chose, made the folder measured now and its own chain's start.
action analyze(a: Analyzer, path: Text, label: Text) uses files, time {
    require path == "" or path.starts_with("/") or path.starts_with("~") "A folder is named by its path from the root (~ or /)"
    let rooted = if path == "" { "~" } else { path }
    if a.job != "" { engine.cancel(a.job) }
    a.folder = rooted
    a.label = if label == "" { place_label(rooted) } else { label }
    a.root = a.folder
    a.job = ""
    a.notice = ""
    a.trouble = ""
    a.total = 0
    a.files = 0
    a.unreadable = 0
    a.seen_bytes = 0
    a.seen_files = 0
    a.todo = []
    a.todo_at = 0
    a.walking = false
    for m in a.entries {
        a.entries.remove(m)
    }
    match engine.start(
        "scan",
        json.encode(ScanAsk(path: rooted)),
        done: j -> scan_ended(a, j),
        progress: j -> scan_moved(a, j),
    ) {
        .err(why) => {
            a.trouble = why
            tell_needs_you(a)
        }
        .ok(job) => {
            a.job = job
        }
    }
}

/// Measures the folder the person chose, reading it through the device's files service: a folder
/// the person picks is one the app's own process has no path to, and every folder under it is
/// read as the chooser opened the one above. The folders are walked as batches of a job the press
/// starts, so what is read fills in as it is read and the batches run as fast as the files
/// service answers.
action measure_choice(a: Analyzer, path: Text) uses files, time {
    require path != "" "a folder is named by the path the person chose"
    if a.job != "" { engine.cancel(a.job) }
    a.folder = path
    a.label = place_label(path)
    a.root = path
    a.job = ""
    a.notice = ""
    a.trouble = ""
    a.total = 0
    a.files = 0
    a.unreadable = 0
    a.seen_bytes = 0
    a.seen_files = 0
    a.todo = []
    a.todo_at = 0
    a.walking = false
    for m in a.entries {
        a.entries.remove(m)
    }
    match File.list(path) {
        .err(why) => {
            a.trouble = why
        }
        .ok(entries) => {
            let files = entries.filter(e -> not e.folder)
            a.total = files.map(e -> e.size).sum()
            a.files = files.len()
            if not files.is_empty() {
                a.entries.insert(
                    Measure(
                        name: "Files in this folder",
                        path: path + "/.",
                        bytes: a.total,
                        files: a.files,
                    ),
                )
            }
            a.seen_bytes = a.total
            a.seen_files = a.files
            a.walking = true
            // The folders the walk reads, once each; each folder's entry is made as its tree
            // is summed, so the page never reads back a folder it has not walked yet.
            a.todo = entries.filter(e -> e.folder and not e.hidden).map(e -> e.path)
            match engine.start(j -> walked_step(a, j), "") {
                .ok(job) => {
                    a.job = job
                }
                .err(why) => {
                    a.walking = false
                    a.trouble = why
                }
            }
        }
    }
}

/// One batch of a picked folder's walk: reads the next folders and sums their trees through the
/// files service, so each folder says what its tree takes, and the walk ends when none is left.
/// The framework calls it again as fast as the batch before it answers.
action walked_step(a: Analyzer, j: host.Job) -> Text uses files, time {
    let end = if a.walking {
        (a.todo_at + batch_folders()).min(a.todo.len())
    } else { a.todo_at }
    let bytes = a.total
    let files = a.files
    let unreadable = a.unreadable
    for at in a.todo_at..end {
        if let path = a.todo.at(at) {
            let summed = tree_totals(path)
            bytes += summed.bytes
            files += summed.files
            unreadable += summed.unreadable
            a.entries.insert(
                Measure(name: name_of(path), path: path, bytes: summed.bytes, files: summed.files),
            )
        }
    }
    a.total = bytes
    a.files = files
    a.unreadable = unreadable
    a.todo_at = end
    a.seen_bytes = bytes
    a.seen_files = files
    let finished = not a.walking or a.todo_at >= a.todo.len()
    if finished {
        a.walking = false
        a.job = ""
        remember(a, path: a.folder, label: a.label)
    }
    json.encode(Walked(done: a.todo_at, total: a.todo.len(), finished: finished))
}

/// How many folders of a picked folder one batch of the walk reads: enough that a run of tens
/// of thousands of them ends in as many files-service answers as it takes, and few enough that
/// what the page counts moves as they are read.
fn batch_folders() -> Int {
    128
}

/// What `next` and every folder under it hold, read through the files service: each folder the
/// chooser opened is listed once, and one that cannot be read is counted, never the walk stopped.
action tree_totals(path: Text) -> Totals uses files {
    let bytes = 0
    let files = 0
    let unreadable = 0
    match File.list(path) {
        .err(why) => {
            unreadable += 1
        }
        .ok(entries) => {
            for e in entries {
                if e.folder {
                    if not e.hidden {
                        let inner = tree_totals(e.path)
                        bytes += inner.bytes
                        files += inner.files
                        unreadable += inner.unreadable
                    }
                } else {
                    bytes += e.size
                    files += 1
                }
            }
        }
    }
    Totals(bytes: bytes, files: files, unreadable: unreadable)
}

/// What the folder at `path` is called: its last part.
fn name_of(path: Text) -> Text {
    if let name = path.split("/").filter(p -> p != "").last() { name } else { path }
}

/// Measures a folder inside the one measured, keeping the way back.
action drill(a: Analyzer, m: Measure) uses files, time (icon: .folder, label: "Measure {m.name}") {
    if m.path == "" or m.path.ends_with("/.") {
        return
    }
    let rooted = a.root
    if a_place(rooted) {
        analyze(a, path: m.path, label: m.name)
    } else { measure_choice(a, path: m.path) }
    a.root = if rooted == "" { m.path } else { rooted }
}

/// Measures a folder offered on the places page, starting a chain of its own.
action open_place(a: Analyzer, path: Text) uses files, time (
    icon: .folder,
    label: "Analyze folder",
) {
    analyze(a, path: path, label: place_label(path))
}

/// Stops the measuring under way.
action stop(a: Analyzer) (icon: .square, label: "Stop measuring") {
    if a.job != "" { engine.cancel(a.job) }
    if a.walking {
        a.job = ""
        a.walking = false
        a.notice = "The measuring was stopped."
    }
}

/// Goes back one folder, and from the folder the chain started at to the places page.
action back(a: Analyzer) uses files, time (icon: .arrow_left, label: "Go back") {
    if a.folder == "" {
        return
    }
    if a.folder == a.root or a.folder == "/" or a.folder == "~" {
        home(a)
        return
    }
    let rooted = a.root
    let path = parent_of(a.folder)
    if a_place(rooted) {
        analyze(a, path: path, label: place_label(path))
    } else { measure_choice(a, path: path) }
    a.root = rooted
}

/// Shows the places, on this device and measured lately.
action home(a: Analyzer) (icon: .home, label: "Show places") {
    if a.job != "" { engine.cancel(a.job) }
    a.folder = ""
    a.label = ""
    a.root = ""
    a.job = ""
    a.trouble = ""
    a.notice = ""
    for m in a.entries {
        a.entries.remove(m)
    }
}

/// Opens the Disks app, where the device's drives and their use are.
action open_disks() (icon: .hard_drive, label: "Open Disks") {
    session.open_app(app: "so.tilo.disks")
}

/// The measuring moved on: how much of the folder it has seen so far.
action scan_moved(a: Analyzer, j: host.Job) {
    if a.job != j.id {
        return
    }
    match json.decode<ScanState>(j.detail) {
        .ok(state) => {
            a.seen_bytes = state.bytes
            a.seen_files = state.files
        }
        .err(why) => {}
    }
}

/// The measuring ended: the folders it found, why it could not read them, or that it was
/// stopped.
action scan_ended(a: Analyzer, j: host.Job) uses time, notify {
    if a.job != j.id {
        return
    }
    a.job = ""
    if j.state == .done {
        match json.decode<ScanState>(j.detail) {
            .err(why) => {
                a.trouble = why
            }
            .ok(state) => {
                a.total = state.total
                a.files = state.files
                a.unreadable = state.unreadable
                a.trouble = state.why
                for m in a.entries {
                    a.entries.remove(m)
                }
                match engine.call("entries", json.encode(EntriesAsk(job: j.id))) {
                    .err(why) => {
                        a.trouble = why
                    }
                    .ok(listed) => match json.decode<List<Scanned>>(listed) {
                        .err(why) => {
                            a.trouble = why
                        }
                        .ok(scanned) => {
                            for m in scanned.take(8) {
                                a.entries.insert(
                                    Measure(
                                        name: m.name,
                                        path: m.path,
                                        bytes: m.bytes,
                                        files: m.files,
                                    ),
                                )
                            }
                            if scanned.len() > 8 {
                                a.entries.insert(
                                    Measure(
                                        name: "Other folders",
                                        path: "",
                                        bytes: held_from(scanned, 8),
                                        files: files_from(scanned, 8),
                                    ),
                                )
                            }
                            // The folder it measured is offered again: once, and the five
                            // newest of them.
                            remember(a, path: a.folder, label: a.label)
                        }
                    },
                }
            }
        }
    } else if j.state == .failed {
        a.trouble = if j.error == "" { "The folder could not be read." } else { j.error }
        tell_needs_you(a)
    } else if j.state == .cancelled {
        a.notice = "Stopped measuring {a.label}."
    }
}

/// Tells the person who made the analyzer that a folder needs them: the shell's own
/// notification, which every device of theirs shows and which opens the analyzer.
action tell_needs_you(a: Analyzer) uses notify {
    if let made = created(a) {
        notify(
            to: made.who,
            title: "Disk Usage Analyzer",
            body: if a.trouble != "" { a.trouble } else { "A folder needs you." },
            opens: a,
        )
    }
}

/// The newest first of the folders of `a`, each with what it holds.
fn largest(a: Analyzer) -> List<Measure> {
    a.entries.sort_by(m -> m.bytes, desc)
}

/// Offers a folder measured lately again: once, and the five newest of them.
action remember(a: Analyzer, path: Text, label: Text) uses time {
    for r in a.recents {
        if r.path == path { a.recents.remove(r) }
    }
    a.recents.insert(Recent(path: path, label: label, seen: now))
    let kept = a.recents.sort_by(r -> r.seen, desc)
    if kept.len() > 5 {
        if let oldest = kept.last() { a.recents.remove(oldest) }
    }
}

/// Whether a folder is one of the places the places page offers, which it lists once.
fn a_place(path: Text) -> Bool {
    path == "~" or path == "/" or path == "/var/workspace"
}

/// What the chart shows: every folder measured, the rest of them as one part, so the donut is
/// the whole folder.
fn shares(shown: List<Measure>) -> List<ui.Slice> {
    let leading = shown.take(11)
    let parts = leading.map(
        m -> ui.Slice.slice(
            label: m.name,
            value: m.bytes.to_float(),
            display: std.size(m.bytes, .si),
        ),
    )
    if shown.len() <= 11 {
        return parts
    }
    let rest = shown.map(m -> m.bytes).sum() - leading.map(m -> m.bytes).sum()
    parts
        + [
            ui.Slice.slice(
                label: "Other items",
                value: rest.to_float(),
                display: std.size(rest, .si),
            ),
        ]
}

/// What the folders of `scanned` from the `at`th on hold together.
fn held_from(scanned: List<Scanned>, at: Int) -> Int {
    if let m = scanned.at(at) { m.bytes + held_from(scanned, at + 1) } else { 0 }
}

/// How many files the folders of `scanned` from the `at`th on hold together.
fn files_from(scanned: List<Scanned>, at: Int) -> Int {
    if let m = scanned.at(at) { m.files + files_from(scanned, at + 1) } else { 0 }
}

/// How many files `n` is, in the person's words.
fn files_text(n: Int) -> Text {
    if n == 1 { "1 file" } else { "{n} files" }
}

/// How many entries `n` could not be read.
fn unreadable_text(n: Int) -> Text {
    if n == 1 { "1 item couldn’t be read" } else { "{n} items couldn’t be read" }
}

/// The window: the places to measure, the folder being measured, its folders as a donut and a
/// list, or why it could not be read.
view analyzer(a: Analyzer) {
    if a.folder == "" {
        places_page(a)
    } else if a.job != "" {
        measuring_page(a)
    } else if a.trouble != "" {
        trouble_page(a)
    } else {
        measured_page(a)
    }
}

/// The places, and the folders measured lately on this device.
view places_page(a: Analyzer) {
    let recent = a.recents.sort_by(r -> r.seen, desc).filter(r -> not a_place(r.path)).take(5)
    std.page(a) {
        content: {
            row(gap: .tight, align: .center, wrap: true) {
                ui.Button("Choose a folder", icon: .folder_open, role: .primary) {
                    on press: file.choose_folder(measure_choice(a))
                } as choose_folder
                ui.Button("Open Disks", icon: .hard_drive) {
                    on press: open_disks()
                }
            }
            ui.Section(title: "Places") {
                // The rows stand in the section itself: a section lays out the rows it holds,
                // and a row a view builds for it takes no height of its own.
                for path in ["~", "/var/workspace", "/"] {
                    ui.ListRow(
                        place_label(path),
                        secondary: path,
                        icon: if path == "~" {
                            .home
                        } else if path == "/" { .hard_drive } else { .folder },
                    ) {
                        on activate: open_place(a, path)
                    }
                }
            }
            if not recent.is_empty() {
                ui.Section(title: "Recent") {
                    for r in recent {
                        ui.ListRow(r.label, secondary: r.path, icon: .clock) {
                            on activate: measure_choice(a, r.path)
                        }
                    }
                }
            }
        }
    }
}

/// The folder being measured: how far it has got, and the way to stop it.
view measuring_page(a: Analyzer) {
    std.page(a) {
        content: {
            ui.Section(title: "Measuring {a.label}") {
                stack(gap: .group) {
                    ui.ProgressBar(label: "Measuring {a.label}")
                    ui.Text(
                        if a.seen_files > 0 {
                            "{std.size(a.seen_bytes, .si)} in {files_text(a.seen_files)} so far"
                        } else { "Reading the folders…" },
                        role: .caption,
                        secondary: true,
                    )
                    row(gap: .related) {
                        ui.Button("Stop", icon: .square, role: .destructive) {
                            on press: stop(a)
                        }
                    }
                }
            }
        }
    }
}

/// Why the folder could not be read, and the way to another one.
view trouble_page(a: Analyzer) {
    std.page(a) {
        content: {
            row(gap: .tight, align: .center, wrap: true) {
                ui.Button("Back", icon: .arrow_left) {
                    on press: back(a)
                }
                ui.Button("Places", icon: .home) {
                    on press: home(a)
                }
            }
            ui.EmptyState(
                "Can’t read this folder",
                message: a.trouble,
                icon: .folder,
                action: "Choose another folder",
                error: true,
            ) {
                on act: file.choose_folder(measure_choice(a))
            }
            if a.notice != "" {
                ui.Text(a.notice, role: .caption, secondary: true)
            }
        }
    }
}

/// The folder rows double as the chart's legend. Keep the scan's limits
/// with its total, even if the list extends beyond the screen.
view measured_page(a: Analyzer) {
    let shown = largest(a)
    let leading = shown.take(11)
    std.page(a, canvas: true) {
        header: {
            ui.Button("Back", icon: .arrow_left, icon_only: true, role: .plain) {
                on press: back(a)
            }
            ui.Button(
                "Choose a folder",
                icon: .folder_open,
                icon_only: space.compact,
                role: .plain,
            ) {
                on press: file.choose_folder(measure_choice(a))
            }
            ui.Button("Open Disks", icon: .hard_drive, icon_only: true, role: .plain) {
                on press: open_disks()
            }
        }
        split(side: .leading, ratio: 0.4, collapse: .stack) {
            primary(min: 260dp) {
                stack(gap: .related, max: 400dp) {
                    ui.Text(a.folder, role: .heading, lines: 2, truncate)
                    if a.total > 0 and not shown.is_empty() {
                        ui.PieChart(
                            shares(shown),
                            title: .none,
                            ring: true,
                            total: .some(std.size(a.total, .si)),
                            hide_legend: true,
                        )
                    } else {
                        ui.Text(std.size(a.total, .si), role: .title, numeric: true)
                    }
                    ui.Text(files_text(a.files), secondary: true, numeric: true)
                    if a.unreadable > 0 {
                        ui.Text(unreadable_text(a.unreadable), role: .caption, numeric: true)
                    }
                    if not a.notice.is_empty() {
                        ui.Text(a.notice, role: .caption, secondary: true)
                    }
                }
            }
            secondary(min: 340dp) {
                stack(gap: .related, max: 560dp) {
                    if not shown.is_empty() {
                        ui.Section(title: "Folders") {
                            for m in shown {
                                measure_row(a, m, leading.index_of(m) ?? 11)
                            }
                        }
                    } else if a.total == 0 and a.unreadable == 0 {
                        ui.EmptyState(
                            "This folder is empty",
                            message: "It holds no files and no folders.",
                            icon: .folder,
                        )
                    }
                }
            }
        }
    }
}

/// Give small nonzero folders a share even below the rounding threshold.
fn share(bytes: Int, total: Int) -> Text {
    if total <= 0 or bytes == 0 {
        return "0%"
    }
    let percent = bytes.to_float() / total.to_float() * 100.0
    if percent < 0.5 { "<1%" } else { std.say("{percent.round()}%") }
}

/// Only a real folder can be measured in turn.
view measure_row(a: Analyzer, m: Measure, index: Int) {
    if m.path == "" or m.path.ends_with("/.") {
        ui.ListRow(
            m.name,
            secondary: files_text(m.files),
            meta: share(m.bytes, a.total),
            value: std.size(m.bytes, .si),
            value_digits: 9,
            chart_index: .some(index),
        )
    } else {
        ui.ListRow(
            m.name,
            secondary: files_text(m.files),
            meta: share(m.bytes, a.total),
            value: std.size(m.bytes, .si),
            value_digits: 9,
            chart_index: .some(index),
            disclosure: true,
        ) {
            on activate: drill(a, m)
        }
    }
}

type ScanAsk {
    path: Text
}

/// How far a picked folder's walk has got: what each batch answers, and what the walk's job holds.
type Walked {
    done: Int
    total: Int
    finished: Bool
}

/// What the engine says of a measuring as it runs and when it ends.
type ScanState {
    state: Text = ""
    path: Text = ""
    bytes: Int = 0
    files: Int = 0
    total: Int = 0
    unreadable: Int = 0
    why: Text = ""
}

/// What asks the engine which folders a finished measuring found.
type EntriesAsk {
    job: Text
}

type Scanned {
    name: Text
    path: Text
    bytes: Int
    files: Int
}
