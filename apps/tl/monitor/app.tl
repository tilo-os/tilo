app so.tilo.monitor "System Monitor" (
    icon: .activity,
    category: .system,
    tagline: "This computer's processes, and what it uses",
    keywords: ["monitor", "system monitor", "activity", "processes", "cpu", "memory", "task manager", "ressourcen", "prozesse", "ram", "htop", "top", "taskmgr", "ksysguard", "load", "usage", "task-manager", "prozessor", "arbeitsspeicher", "leistung", "auslastung", "aktivitätsanzeige", "aktivitaetsanzeige", "systemmonitor"],
    splash_budget: 250,
)

use so.tilo.device as device

/// One row of the process list: the process, how deep it stands under its parent, and whether it
/// has children.
type Row {
    process: device.Process
    depth: Int = 0
    has_children: Bool = false
    expanded: Bool = true
    /// What it uses, with what stands under it added when the person asked for that.
    cpu: Float = 0.0
    memory_bytes: Int = 0
    threads: Int = 0
}

/// One of the machine's processor cores, numbered as a person counts them.
type Core {
    number: Int
    share: Float
}

/// The app's root. The table's shape and where the person stands are the window's own, so
/// nothing is kept here.
type Monitor {
}

root monitor: Monitor

default view window for Monitor

/// How a process stands.
fn state_words(state: device.ProcessState) -> Text {
    if state == .running {
        std.say("Running")
    } else if state == .sleeping {
        std.say("Sleeping")
    } else if state == .waiting {
        std.say("Waiting on the disk")
    } else if state == .stopped {
        std.say("Stopped")
    } else if state == .zombie {
        std.say("Zombie")
    } else if state == .idle { std.say("Idle") } else { std.say("Dead") }
}

fn tab_index(tab: Text) -> Int {
    if tab == "resources" { 1 } else { 0 }
}

fn tab_key(index: Int) -> Text {
    if index == 1 { "resources" } else { "processes" }
}

/// A percentage: 1 decimal place for sub-1% non-zero values, whole percent otherwise.
fn percent_words(percent_value: Float) -> Text {
    if percent_value > 0.0 and percent_value < 1.0 {
        let tenths = (percent_value * 10.0).round()
        if tenths >= 10 { "1%" } else { std.say("0.{tenths}%") }
    } else { std.say("{percent_value.round()}%") }
}

/// A load average formatted to two decimal places (e.g. `0.42`).
fn load_words(load: Float) -> Text {
    let hundredths = (load * 100.0).round()
    let whole = hundredths / 100
    let frac = hundredths - whole * 100
    if frac < 10 { "{whole}.0{frac}" } else { "{whole}.{frac}" }
}

/// A time span in the words a person reads: `3d 4h 12m`.
fn uptime_words(seconds: Int) -> Text {
    let days = seconds / 86400
    let hours = (seconds - days * 86400) / 3600
    let minutes = (seconds - days * 86400 - hours * 3600) / 60
    if days > 0 {
        std.say("{days}d {hours}h {minutes}m")
    } else if hours > 0 { std.say("{hours}h {minutes}m") } else { std.say("{minutes}m") }
}

/// Sort in the requested direction without recursively copying the list on every sample.
fn sorted(items: List<device.Process>, key: Text, descending: Bool) -> List<device.Process> {
    if key == "name" {
        if descending {
            items.sort_by(p -> p.name.lower(), desc)
        } else { items.sort_by(p -> p.name.lower()) }
    } else if key == "user" {
        if descending {
            items.sort_by(p -> p.user.lower(), desc)
        } else { items.sort_by(p -> p.user.lower()) }
    } else if key == "pid" {
        if descending { items.sort_by(p -> p.pid, desc) } else { items.sort_by(p -> p.pid) }
    } else if key == "memory" {
        if descending {
            items.sort_by(p -> p.memory_bytes, desc)
        } else { items.sort_by(p -> p.memory_bytes) }
    } else if key == "threads" {
        if descending { items.sort_by(p -> p.threads, desc) } else { items.sort_by(p -> p.threads) }
    } else {
        if descending { items.sort_by(p -> p.cpu, desc) } else { items.sort_by(p -> p.cpu) }
    }
}

/// Whether a process matches the words typed in the filter.
fn matches(process: device.Process, query: Text) -> Bool {
    let wanted = query
    wanted == ""
        or process.name.lower().contains(wanted)
        or process.user.lower().contains(wanted)
        or "{process.pid}".contains(wanted)
        or (process.cmd ?? "").lower().contains(wanted)
        or (process.app_id ?? "").lower().contains(wanted)
}

/// The processes under `parent`, flattened depth first, each with how deep it stands. A process
/// the filter leaves out is not drawn, but its children still are, at its own depth: what the
/// person typed is found wherever it stands in the tree. `left` is how many steps the walk has:
/// one per process, so a table whose parents run in a circle ends rather than walking it twice.
fn tree_rows(
    all: List<device.Process>,
    parent: Int,
    depth: Int,
    left: Int,
    key: Text,
    descending: Bool,
    kernel: Bool,
    query: Text,
    with_children: Bool,
    closed: List<Int>,
) -> List<Row> {
    if left == 0 {
        []
    } else {
        let blood = all.filter(
            process -> (process.ppid ?? 0) == parent and (kernel or not process.kernel_thread),
        )
        let children = sorted(blood, key, descending)
        children.flat_map(
            process -> if matches(process, query) {
                [
                    [
                        reading(
                            process,
                            depth,
                            all.any(
                                child -> child.ppid == .some(process.pid)
                                    and (kernel or not child.kernel_thread)
                                    and matches(child, query),
                            ),
                            not closed.contains(process.pid),
                            if with_children { descendants(all, process.pid, left) } else { [] },
                        ),
                    ],
                    if not closed.contains(process.pid) {
                        tree_rows(
                            all,
                            process.pid,
                            depth + 1,
                            left - 1,
                            key,
                            descending,
                            kernel,
                            query,
                            with_children,
                            closed,
                        )
                    } else { [] },
                ]
                    .flat_map(one -> one)
            } else {
                tree_rows(
                    all,
                    process.pid,
                    depth,
                    left - 1,
                    key,
                    descending,
                    kernel,
                    query,
                    with_children,
                    closed,
                )
            },
        )
    }
}

/// Every process as one flat list, filtered and sorted.
fn flat_rows(
    all: List<device.Process>,
    key: Text,
    descending: Bool,
    kernel: Bool,
    query: Text,
    with_children: Bool,
) -> List<Row> {
    sorted(
            all.filter(
                process -> (kernel or not process.kernel_thread) and matches(process, query),
            ),
            key,
            descending,
        )
        .map(
            process -> reading(
                process,
                0,
                false,
                false,
                if with_children { descendants(all, process.pid, all.len()) } else { [] },
            ),
        )
}

// Collect each descendant once for all three readings. Depth follows
// the tree, not the number of unrelated processes on the machine.
fn descendants(all: List<device.Process>, parent: Int, left: Int) -> List<device.Process> {
    if left == 0 {
        []
    } else {
        all
            .filter(p -> p.ppid == .some(parent))
            .flat_map(p -> [p] + descendants(all, p.pid, left - 1))
    }
}

fn reading(
    process: device.Process,
    depth: Int,
    branch: Bool,
    expanded: Bool,
    children: List<device.Process>,
) -> Row {
    Row(
        process: process,
        depth: depth,
        has_children: branch,
        expanded: expanded,
        cpu: process.cpu + children.map(p -> p.cpu).sum(),
        memory_bytes: process.memory_bytes + children.map(p -> p.memory_bytes).sum(),
        threads: process.threads + children.map(p -> p.threads).sum(),
    )
}

// The current reading adds both directions. Align history by the newest
// sample, including when one counter has only just become available.
fn combined(a: List<Float>, b: List<Float>) -> List<Float> {
    if a.len() < b.len() {
        combined(b, a)
    } else {
        let offset = a.len() - b.len()
        a.map((value, i) -> if i < offset { value } else { value + (b.at(i - offset) ?? 0.0) })
    }
}

/// Asks every process of an app to close.
action end_app(application: Text) {
    device.end_app(device.processes, application: application)
}

/// Asks the machine to read its processes and use again.
action refresh_processes() (icon: .rotate_cw, label: "Refresh processes") {
    device.refresh(device.processes)
}

/// Copies a process's number.
action copy_pid(process: device.Process) uses clipboard (icon: .copy, label: "Copy PID") {
    clipboard.copy("{process.pid}")
}

/// Ends one process.
action end_process(process: device.Process) (icon: .square, label: "End process") {
    device.end(device.processes, process: lifetime(process))
}

/// Kills one process, whatever it is doing.
destructive action kill_process(process: device.Process) (icon: .x, label: "Kill process") {
    device.kill(device.processes, process: lifetime(process))
}

/// The machine's cores, each with the number a person counts it by.
fn numbered(cores: List<Float>, at: Int) -> List<Core> {
    if at >= cores.len() {
        []
    } else if let share = cores.at(at) {
        [[Core(number: at + 1, share: share)], numbered(cores, at + 1)].flat_map(one -> one)
    } else { [] }
}

/// What a process is known by: its number and the instant it started, so a number a later
/// process took over is not the selected one.
fn lifetime(process: device.Process) -> Text {
    "{process.pid}:{process.started_at}"
}

/// Whether `process` stands above any other in `all`.
fn has_descendants(all: List<device.Process>, process: device.Process) -> Bool {
    all.any(child -> (child.ppid ?? 0) == process.pid)
}

/// Keeps this device's reading at the cadence the person watches it by.
action apply_cadence(m: Monitor, ms: Int, paused: Bool) {
    device.set_interval(device.processes, ms: if paused { 0 } else { ms })
}

/// The window: the process list with its inspector, or the machine's readings.
view window(m: Monitor) {
    state tab: Text = "processes"
    // The process the person chose, by the lifetime its row names, so a number another process
    // took over is not the same process.
    state chosen: Text = ""
    state sort: Text = "cpu"
    state descending: Bool = true
    state tree: Bool = true
    state kernel: Bool = false
    state with_children: Bool = false
    state filter: Text = ""
    // The processes whose children the person closed: each keeps its own row, its children
    // folded under it.
    state closed: List<Int> = []
    // How often this person watches the processes, and whether they watch at all: each
    // person's own, kept with their window, never a field of the app's document.
    state interval_ms: Int = 1500
    state paused: Bool = false
    let now = device.processes
    let machine = now.machine
    // A window opened again takes up the person's cadence on the device it runs on.
    if now.serving and now.interval_ms != if paused { 0 } else { interval_ms } {
        every 1s: apply_cadence(m, ms: interval_ms, paused: paused)
    }
    ui.NavShell(content_kind: .page, title: "System Monitor") {
        // The window's search narrows the processes to those whose name or command holds it.
        on search(words: Text): set(filter, words)
        actions: {
            ui.Button("Refresh", icon: .rotate_cw, icon_only: true, key: "F5") {
                on press: refresh_processes()
            }
            if tab == "processes" {
                ui.MenuButton("Sort by", icon: .arrow_up_down) {
                    // Numbers come largest first, so the busiest stands at the top; names and
                    // people read A to Z.
                    ui.MenuItem("Processor", checked: sort == "cpu") {
                        on choose: set(sort, "cpu").then(set(descending, true))
                    }
                    ui.MenuItem("Memory", checked: sort == "memory") {
                        on choose: set(sort, "memory").then(set(descending, true))
                    }
                    ui.MenuItem("Name", checked: sort == "name") {
                        on choose: set(sort, "name").then(set(descending, false))
                    }
                    ui.MenuItem("PID", checked: sort == "pid") {
                        on choose: set(sort, "pid").then(set(descending, true))
                    }
                    ui.MenuItem("User", checked: sort == "user") {
                        on choose: set(sort, "user").then(set(descending, false))
                    }
                    ui.MenuItem("Threads", checked: sort == "threads") {
                        on choose: set(sort, "threads").then(set(descending, true))
                    }
                    ui.MenuSeparator
                    ui.MenuItem(
                        if descending { "Falling" } else { "Rising" },
                        icon: if descending { .arrow_down } else { .arrow_up },
                    ) {
                        on choose: set(descending, not descending)
                    }
                }
                ui.Button("Flat list", icon: .list, toggled: not tree) {
                    on press: set(tree, not tree)
                }
                ui.MenuButton("Options", icon: .sliders_horizontal, icon_only: true) {
                    ui.MenuItem("Kernel threads", icon: .cpu, checked: kernel) {
                        on choose: set(kernel, not kernel)
                    }
                    ui.MenuItem("Include children", icon: .git_branch, checked: with_children) {
                        on choose: set(with_children, not with_children)
                    }
                }
            }
            ui.MenuButton("Update frequency", icon: .clock) {
                ui.MenuItem("Every second", checked: not paused and interval_ms == 1000) {
                    on choose: set(interval_ms, 1000).then(set(paused, false))
                }
                ui.MenuItem("Every 1.5 seconds", checked: not paused and interval_ms == 1500) {
                    on choose: set(interval_ms, 1500).then(set(paused, false))
                }
                ui.MenuItem("Every 2 seconds", checked: not paused and interval_ms == 2000) {
                    on choose: set(interval_ms, 2000).then(set(paused, false))
                }
                ui.MenuItem("Every 3 seconds", checked: not paused and interval_ms == 3000) {
                    on choose: set(interval_ms, 3000).then(set(paused, false))
                }
                ui.MenuItem("Every 5 seconds", checked: not paused and interval_ms == 5000) {
                    on choose: set(interval_ms, 5000).then(set(paused, false))
                }
                ui.MenuSeparator
                ui.MenuItem("Paused", checked: paused) {
                    on choose: set(paused, true)
                }
            }
        }
        std.document_page(wide: true) {
            stack {
                ui.ViewTabs(selected: tab_index(tab), label: "Monitor") {
                    ui.Segment("Processes")
                    ui.Segment("Resources")
                    on change(index): set(tab, tab_key(index))
                }
                if not now.serving {
                    engine_missing(now)
                } else if tab == "processes" {
                    processes_pane(
                        now,
                        tab,
                        chosen,
                        sort,
                        descending,
                        tree,
                        kernel,
                        filter,
                        with_children,
                        closed,
                    )
                } else {
                    resources_pane(now)
                }
            }
        }
    }
}

/// What a computer whose system information service does not answer says.
view engine_missing(now: device.Processes) {
    ui.EmptyState(
        "Processes unavailable",
        message: if let error = now.read_error {
            error
        } else {
            "This computer's system information service is not answering."
        },
        icon: .activity,
        action: "Try again",
    ) {
        on act: device.refresh(device.processes)
    }
}

/// The process list: the four summary tiles, and the rows the window's search narrows beside the
/// inspector.
view processes_pane(
    now: device.Processes,
    tab: State<Text>,
    chosen: State<Text>,
    sort: State<Text>,
    descending: State<Bool>,
    tree: State<Bool>,
    kernel: State<Bool>,
    filter: State<Text>,
    with_children: State<Bool>,
    closed: State<List<Int>>,
) {
    let machine = now.machine
    if let problem = now.problem {
        ui.Banner(problem, kind: .error, icon: .triangle_alert)
    }
    let query = filter.trim().lower()
    let rows = if tree {
        tree_rows(
            now.processes,
            0,
            0,
            now.processes.len() + 1,
            sort,
            descending,
            kernel,
            query,
            with_children,
            closed,
        )
    } else {
        flat_rows(now.processes, sort, descending, kernel, query, with_children)
    }
    // Only a visible row with the same start time can own the inspector.
    let selected = if chosen != "" {
        rows.find(line -> lifetime(line.process) == chosen)
    } else { .none }
    let narrow = space.width < 56.0
    if narrow and selected != .none {
        if let line = selected {
            process_detail(line, now, with_children, chosen)
        }
    } else {
        grid(columns: if space.width < 46.0 { 2 } else { 4 }, gap: .group) {
            ui.StatTile(
                "CPU",
                "{machine.cpu.total.round()}",
                unit: "%",
                samples: machine.cpu.history,
            ) {
                on activate: set(tab, "resources")
            }
            ui.StatTile(
                "Memory in use",
                std.size(machine.memory.total - machine.memory.available, .bin),
                samples: machine.memory.history,
            ) {
                on activate: set(tab, "resources")
            }
            ui.StatTile(
                "Network",
                "{std.rate(machine.network.rx_per_sec + machine.network.tx_per_sec, .si)}",
                samples: combined(machine.network.rx_history, machine.network.tx_history),
            ) {
                on activate: set(tab, "resources")
            }
            ui.StatTile(
                "Disk",
                "{std.rate((machine.disk_read_history.last() ?? 0.0) + (machine.disk_write_history.last() ?? 0.0), .si)}",
                samples: combined(machine.disk_read_history, machine.disk_write_history),
            ) {
                on activate: set(tab, "resources")
            }
        }
        if let line = selected {
            split(side: .leading, collapse: .stack) {
                primary(min: 24rem) {
                    process_list(rows, chosen, closed, false)
                }
                secondary(min: 18rem) {
                    process_detail(line, now, with_children, chosen)
                }
            }
        } else {
            if chosen != "" {
                ui.Text("No process selected", role: .caption, secondary: true)
            }
            process_list(rows, chosen, closed, space.width >= 40.0)
        }
    }
}

view process_list(rows: List<Row>, chosen: State<Text>, closed: State<List<Int>>, full: Bool) {
    if rows.is_empty() {
        ui.EmptyState("No processes match the search", icon: .activity)
    } else {
        ui.Scroll(label: "Processes", fill_height: true) {
            stack(gap: .none) {
                if full {
                    ui.ListRow("{rows.len()} processes", dense: true) {
                        trailing: {
                            measurements(.none)
                        }
                    }
                } else {
                    ui.Text("{rows.len()} processes", role: .caption, secondary: true)
                }
                for line in rows {
                    process_row(line, chosen, closed, full)
                }
            }
        }
    }
}

// Use the same tracks for the header and live readings. A changing number
// must never move the next column or the name of a running process.
view measurements(line: Option<Row>) {
    row(gap: .related, align: .center) {
        if space.width >= 54.0 {
            stack(min: 8rem, max: 8rem, align: .end) {
                if let r = line {
                    if r.cpu == r.process.cpu {
                        ui.Sparkline(
                            r.process.cpu_history,
                            label: std.say("CPU"),
                            unit: "%",
                            smooth: true,
                            leading_dot: 2.0,
                        )
                    }
                }
            }
        }
        stack(min: 4rem, max: 4rem, align: .end) {
            if let r = line {
                ui.Text(percent_words(r.cpu), role: .label, numeric: true)
            } else {
                ui.Text("CPU", role: .caption, secondary: true)
            }
        }
        stack(min: 5.5rem, max: 5.5rem, align: .end) {
            if let r = line {
                ui.Text(std.size(r.memory_bytes, .bin), role: .label, numeric: true)
            } else {
                ui.Text("Memory", role: .caption, secondary: true)
            }
        }
        stack(min: 5rem, max: 5rem, align: .end) {
            if let r = line {
                ui.Text("{r.threads}", role: .caption, numeric: true, secondary: true)
            } else {
                ui.Text("Threads", role: .caption, secondary: true)
            }
        }
        stack(min: 5rem, max: 5rem, align: .end) {
            if let r = line {
                ui.Text("{r.process.pid}", role: .caption, numeric: true, secondary: true)
            } else {
                ui.Text("PID", role: .caption, secondary: true)
            }
        }
    }
}

view process_row(line: Row, chosen: State<Text>, closed: State<List<Int>>, full: Bool) {
    let process = line.process
    let folded = if line.expanded {
        closed + [process.pid]
    } else { closed.filter(pid -> pid != process.pid) }
    row(gap: .none, align: .center) {
        if line.depth > 0 {
            let offset = 1rem * line.depth.to_float().min(if full { 8.0 } else { 3.0 })
            stack(min: offset, max: offset) {
            }
        }
        if line.has_children or line.depth > 0 {
            let slot = 48dp
            stack(min: slot, max: slot, align: .center) {
                if line.has_children {
                    ui.Button(
                        if line.expanded { "Collapse" } else { "Expand" },
                        icon: if line.expanded { .chevron_down } else { .chevron_right },
                        role: .plain,
                        icon_only: true,
                        size: .regular,
                    ) {
                        on press: set(closed, folded)
                    }
                }
            }
        }
        layers(fill) {
            if full {
                ui.ListRow(
                    process.name,
                    secondary: process.user,
                    dense: true,
                    selected: chosen == lifetime(process),
                ) {
                    trailing: {
                        measurements(.some(line))
                    }
                    on activate: set(chosen, lifetime(process))
                }
            } else {
                ui.ListRow(
                    process.name,
                    secondary: "{process.user} · {process.pid}",
                    dense: true,
                    selected: chosen == lifetime(process),
                    meta: percent_words(line.cpu),
                    value: std.size(line.memory_bytes, .bin),
                ) {
                    on activate: set(chosen, lifetime(process))
                }
            }
            ui.ContextMenu {
                if line.has_children {
                    ui.MenuItem(
                        if line.expanded { "Collapse" } else { "Expand" },
                        icon: if line.expanded { .chevron_down } else { .chevron_right },
                    ) {
                        on choose: set(closed, folded)
                    }
                    ui.MenuSeparator()
                }
                ui.MenuItem("Copy PID", icon: .copy) {
                    on choose: copy_pid(process)
                }
                if process.endable {
                    ui.MenuSeparator()
                    ui.MenuItem("End process", icon: .square) {
                        on choose: end_process(process)
                    }
                    ui.MenuItem("Kill process", icon: .x, destructive: true) {
                        on choose: kill_process(process)
                    }
                }
            }
        }
    }
}

/// The chosen process: what it uses, what it is, and the verbs that end it.
view process_detail(line: Row, now: device.Processes, with_children: Bool, chosen: State<Text>) {
    let process = line.process
    ui.Scroll(label: "Process details", fill_height: true) {
        stack(gap: .group, padding: .group) {
            row(align: .center) {
                ui.ObjectHeader(process.name, caption: process.user, icon: .activity, fill)
                ui.Button("Close details", icon: .x, role: .plain, icon_only: true) {
                    on press: set(chosen, "")
                }
            }
            ui.StatGroup {
                ui.StatTile("CPU", percent_words(process.cpu), samples: process.cpu_history)
                ui.StatTile("Memory (RSS)", std.size(process.memory_bytes, .bin))
            }
            ui.PropertyList {
                if with_children and has_descendants(now.processes, process) {
                    ui.Property("CPU with children", percent_words(line.cpu))
                    ui.Property("Memory with children", std.size(line.memory_bytes, .bin))
                }
                ui.Property("PID", "{process.pid}", copyable: true)
                ui.Property("User", process.user)
                ui.Property("Status", state_words(process.state))
                if let app_id = process.app_id {
                    ui.Property("App", app_id)
                }
                if let parent = now.processes.find(item -> item.pid == (process.ppid ?? 0)) {
                    ui.Property("Parent", parent.name)
                }
                ui.Property("Threads", "{process.threads}")
                ui.Property("Virtual memory", std.size(process.virtual_bytes, .bin))
                ui.Property("Running for", uptime_words(process.run_secs))
                if let cmd = process.cmd {
                    ui.Property("Command line", cmd, copyable: true)
                }
                if let files = process.open_files {
                    ui.Property("Open files", "{files}")
                }
            }
            row(gap: .tight, wrap: true) {
                if process.endable {
                    ui.Button("End process", icon: .square) {
                        on press: end_process(process)
                    }
                    ui.Button("Kill process", icon: .x, role: .destructive) {
                        on press: kill_process(process)
                    }
                }
                if let app_id = process.app_id {
                    ui.Button("End app", icon: .square, role: .destructive) {
                        on press: end_app(app_id)
                    }
                }
            }
        }
    }
}

/// The machine's readings: processor, memory, network, disk, and the facts of this computer.
view resources_pane(now: device.Processes) {
    let machine = now.machine
    ui.Section("Processor") {
        ui.Chart(
            [.series(values: machine.cpu.history, label: "Processor")],
            title: .some("Processor use"),
            max: .some(100.0),
            top_label: .some("100%"),
            bottom_label: .some("0%"),
        )
        grid(min: 8rem) {
            for core in numbered(machine.cpu.per_core, 0) {
                ui.BarGauge(
                    core.share / 100.0,
                    label: "Core {core.number}",
                    readout: percent_words(core.share),
                )
            }
        }
    }
    ui.Section("Memory") {
        ui.BarGauge(
            if machine.memory.total > 0 {
                (machine.memory.total - machine.memory.available).to_float() / machine.memory.total.to_float()
            } else { 0.0 },
            label: "RAM",
            readout: "{std.size_of(machine.memory.total - machine.memory.available, machine.memory.total, .bin)}",
            warning: 0.75,
            danger: 0.9,
        )
        ui.BarGauge(
            if machine.memory.swap_total > 0 {
                (machine.memory.swap_total - machine.memory.swap_free).to_float() / machine.memory.swap_total.to_float()
            } else { 0.0 },
            label: "Swap",
            readout: "{std.size_of(machine.memory.swap_total - machine.memory.swap_free, machine.memory.swap_total, .bin)}",
            warning: 0.75,
            danger: 0.9,
        )
        ui.Chart(
            [.series(values: machine.memory.history, label: "In use")],
            title: .some("Memory in use"),
            max: .some(100.0),
            top_label: .some("100%"),
            bottom_label: .some("0%"),
        )
    }
    ui.Section("Network") {
        ui.Chart(
            [
                .series(values: machine.network.rx_history, label: "Received"),
                .series(values: machine.network.tx_history, label: "Sent"),
            ],
            title: .some("Network throughput"),
        )
        ui.PropertyList {
            ui.Property("Received", "{std.rate(machine.network.rx_per_sec, .si)}")
            ui.Property("Sent", "{std.rate(machine.network.tx_per_sec, .si)}")
            for interface in machine.network.interfaces {
                ui.Property(
                    interface.name,
                    "{std.rate(interface.rx_per_sec, .si)} in, {std.rate(interface.tx_per_sec, .si)} out",
                )
            }
        }
    }
    ui.Section("Disk") {
        ui.Chart(
            [
                .series(values: machine.disk_read_history, label: "Read"),
                .series(values: machine.disk_write_history, label: "Written"),
            ],
            title: .some("Disk throughput"),
        )
        ui.PropertyList {
            for disk in machine.disks {
                if let mount = disk.mount {
                    ui.Property(
                        disk.device,
                        "{std.size_of(disk.used_bytes, disk.total_bytes, .si)} at {mount}",
                    )
                } else {
                    ui.Property(
                        disk.device,
                        "{std.size_of(disk.used_bytes, disk.total_bytes, .si)}",
                    )
                }
            }
        }
    }
    if not machine.gpus.is_empty() {
        ui.Section("Graphics") {
            for gpu in machine.gpus {
                if let busy = gpu.busy_percent {
                    ui.PropertyList {
                        ui.Property(gpu.driver, percent_words(busy))
                    }
                } else {
                    ui.Text(gpu.driver, role: .caption, secondary: true)
                }
            }
        }
    }
    if not machine.batteries.is_empty() {
        ui.Section("Battery") {
            for battery in machine.batteries {
                ui.PropertyList {
                    if let percent = battery.percent {
                        ui.Property(
                            battery.name,
                            "{percent_words(percent)}, {battery.status.lower()}",
                        )
                    } else {
                        ui.Property(battery.name, battery.status.lower())
                    }
                }
            }
        }
    }
    if not machine.thermal.is_empty() {
        ui.Section("Temperature") {
            ui.PropertyList {
                for zone in machine.thermal {
                    ui.Property(zone.name, "{zone.celsius.to_int()} °C")
                }
            }
        }
    }
    ui.Section("This computer") {
        ui.PropertyList {
            ui.Property("Host name", machine.hostname, copyable: true)
            ui.Property("Kernel", machine.kernel, copyable: true)
            if let model = machine.cpu_model {
                ui.Property("Processor", model)
            }
            ui.Property("Cores", "{machine.logical_cpus}")
            ui.Property(
                "Load average",
                machine.load_average.map(load -> load_words(load)).join(", "),
            )
            ui.Property("Processes", "{now.processes.len()}")
            ui.Property("Threads", "{now.processes.map(p -> p.threads).sum()}")
            ui.Property("Uptime", uptime_words(machine.uptime_secs))
        }
    }
    if let pressure = machine.pressure {
        ui.Section("Pressure") {
            ui.PropertyList {
                ui.Property("Processor", "{percent_words(pressure.cpu.some_avg10)} some")
                ui.Property("Memory", "{percent_words(pressure.memory.some_avg10)} some")
                ui.Property("Disk", "{percent_words(pressure.io.some_avg10)} some")
            }
        }
    }
}
