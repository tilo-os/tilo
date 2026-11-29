use so.tilo.chat as chat
use so.tilo.notes as notes
use so.tilo.tasks as tasks

/// Scenarios: the shell as people meet it, in the states its views are for. Each fills
/// the layout's own fields (the ones the session writes, which a scenario may set) and the
/// resources the session's origin carries, so every surface is staged as a screenshot and laid
/// out by `tilo-layout-check` with nothing running.
///
/// They are seed data for shots, tests and benchmarks, never a person's: a real first launch
/// starts empty. They stage the places over notes and chat documents, which is why only they use
/// those apps: the shell itself draws any app's documents through that app's own views.
/// An afternoon of work: three workspaces, four strips of the one in front with windows in
/// each, two people working alongside and a task running. The shell at rest.
scenario "an afternoon of work" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.workspaces.insert(LayoutWorkspace(key: "release", name: "Release 4.2"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
            ],
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "w2",
                    title: "Launch checklist",
                    origin_app: "Tasks",
                    app_key: "so.tilo.tasks",
                    icon: "list-checks",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w3",
                    title: "Screenshots for the docs",
                    origin_app: "Gallery",
                    app_key: "so.tilo.gallery",
                    icon: "layout_grid",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w4",
                    title: "Interview notes",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 4,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w5",
                    title: "Design review",
                    origin_app: "Figma",
                    app_key: "org.figma.figma",
                    icon: "pen_tool",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 5,
                    focused: false,
                    preview: "withheld",
                ),
                device.Window(
                    key: "w6",
                    title: "Q3 budget",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    recency: 6,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w7",
                    title: "Supplier quotes",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    recency: 7,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w8",
                    title: "Pricing model",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    recency: 8,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 9,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w10",
                    title: "From Ada",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 10,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w11",
                    title: "Release notes draft",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 11,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w12",
                    title: "Competitor scan",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    recency: 12,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w13",
                    title: "Customer calls",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    recency: 13,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w14",
                    title: "Type specimens",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    recency: 14,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w15",
                    title: "Supplier quotes",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Home",
                    recency: 15,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w16",
                    title: "Release board",
                    origin_app: "Tasks",
                    app_key: "so.tilo.tasks",
                    icon: "list-checks",
                    strip: "Drafts",
                    workspace: "Release 4.2",
                    recency: 16,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                mia_mention(),
                threads_filed(),
                release_moved(),
                build_failed(),
                notebook_shared(),
                backup_done(),
            ],
        ),
    )
}

/// The overview of that layout: the strips of the workspace in front, their windows as places.
scenario "the overview" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:31 PM"))
    stage(device.overlays, device.Overlays(here: "overview"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
            ],
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g1",
                    tab_index: 0,
                    share: 0.5,
                    place: 1,
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "w2",
                    title: "Launch checklist",
                    origin_app: "Tasks",
                    app_key: "so.tilo.tasks",
                    icon: "list-checks",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g2",
                    tab_index: 0,
                    share: 0.5,
                    place: 2,
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w3",
                    title: "Screenshots for the docs",
                    origin_app: "Gallery",
                    app_key: "so.tilo.gallery",
                    icon: "layout_grid",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g2",
                    tab_index: 1,
                    share: 0.5,
                    place: 3,
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w6",
                    title: "Q3 budget",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    strip_key: "money",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g3",
                    tab_index: 0,
                    share: 1.0,
                    place: 4,
                    recency: 6,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    strip_key: "mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g4",
                    tab_index: 0,
                    share: 1.0,
                    place: 5,
                    recency: 9,
                    focused: false,
                    preview: "live",
                    not_responding: true,
                ),
                device.Window(
                    key: "w15",
                    title: "Supplier quotes",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    strip_key: "money",
                    workspace: "Home",
                    workspace_key: "home",
                    group_key: "g5",
                    tab_index: 0,
                    share: 1.0,
                    place: 6,
                    recency: 15,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
}

/// The same overview opened while the person's last search still stands: what that search
/// found across the other workspaces.
scenario "the overview, searching" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:31 PM"))
    stage(device.overlays, device.Overlays(here: "overview", spotlight: "quotes"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
            ],
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g1",
                    tab_index: 0,
                    share: 0.5,
                    place: 1,
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "w2",
                    title: "Launch checklist",
                    origin_app: "Tasks",
                    app_key: "so.tilo.tasks",
                    icon: "list-checks",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g2",
                    tab_index: 0,
                    share: 0.5,
                    place: 2,
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w3",
                    title: "Screenshots for the docs",
                    origin_app: "Gallery",
                    app_key: "so.tilo.gallery",
                    icon: "layout_grid",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g2",
                    tab_index: 1,
                    share: 0.5,
                    place: 3,
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w6",
                    title: "Q3 budget",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    strip_key: "money",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g3",
                    tab_index: 0,
                    share: 1.0,
                    place: 4,
                    recency: 6,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    strip_key: "mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "g4",
                    tab_index: 0,
                    share: 1.0,
                    place: 5,
                    recency: 9,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w15",
                    title: "Supplier quotes",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    strip_key: "money",
                    workspace: "Home",
                    workspace_key: "home",
                    group_key: "g5",
                    tab_index: 0,
                    share: 1.0,
                    place: 6,
                    recency: 15,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w17",
                    title: "Quotes for the printer",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    strip_key: "drafts",
                    workspace: "Home",
                    workspace_key: "home",
                    group_key: "g6",
                    tab_index: 0,
                    share: 1.0,
                    place: 7,
                    recency: 17,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
}

/// The switcher with two windows: what Alt+Tab shows once it is held past the flick.
scenario "the switcher, two windows" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.overlays,
        device.Overlays(here: "switcher", switcher_revealed: true, switcher_scope: "workspace"),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
}

/// The switcher with twenty windows: the walk does not fit one row.
scenario "the switcher, twenty windows" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.overlays,
        device.Overlays(here: "switcher", switcher_revealed: true, switcher_scope: "workspace"),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "s1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "s2",
                    title: "Launch checklist",
                    origin_app: "Tasks",
                    app_key: "so.tilo.tasks",
                    icon: "list-checks",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s3",
                    title: "Screenshots for the docs",
                    origin_app: "Gallery",
                    app_key: "so.tilo.gallery",
                    icon: "layout_grid",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s4",
                    title: "Interview notes",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 4,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s5",
                    title: "Design review",
                    origin_app: "Figma",
                    app_key: "org.figma.figma",
                    icon: "pen_tool",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 5,
                    focused: false,
                    preview: "withheld",
                ),
                device.Window(
                    key: "s6",
                    title: "Q3 budget",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 6,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s7",
                    title: "Supplier quotes",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 7,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s8",
                    title: "Pricing model",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 8,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 9,
                    focused: false,
                    preview: "live",
                    not_responding: true,
                ),
                device.Window(
                    key: "s10",
                    title: "From Ada",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 10,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s11",
                    title: "Release notes draft",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 11,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s12",
                    title: "Competitor scan",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 12,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s13",
                    title: "Customer calls",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 13,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s14",
                    title: "Type specimens",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 14,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s15",
                    title: "Board minutes",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 15,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s16",
                    title: "Onboarding script",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 16,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s17",
                    title: "Weekly sync",
                    origin_app: "Chat",
                    app_key: "so.tilo.chat",
                    icon: "message_circle",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 17,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s18",
                    title: "Architecture note",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 18,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s19",
                    title: "Perf numbers",
                    origin_app: "Charts",
                    app_key: "so.tilo.charts",
                    icon: "bar-chart",
                    strip: "Money",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 19,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "s20",
                    title: "Style guide",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 20,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
}

/// The switcher on this app's windows: Alt+` walks the four Notes windows and nothing else, and
/// the panel says which app and how far along them the walk is.
scenario "the switcher, this app's windows" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.overlays,
        device.Overlays(here: "switcher", switcher_revealed: true, switcher_scope: "app"),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "n1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "n2",
                    title: "Interview notes",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "n3",
                    title: "Competitor scan",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "n4",
                    title: "Type specimens",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Research",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 4,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "m1",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 5,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "m2",
                    title: "From Ada",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    workspace_key: "studio",
                    recency: 6,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
}

/// The launcher an empty query shows: the applications installed here, recent windows and the
/// shell's surfaces.
/// An empty shell: a workspace with no window in it, and the start cards a person meets there.
scenario "an empty shell's start cards" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    stage(device.windows, device.Windows(all: []))
}

/// The shell's passing notice over the windows: a close said with the Undo that reopens it.
scenario "a passing notice with Undo" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.said,
        device.Said(
            text: "Closed Release planning",
            kind: "info",
            actions: [device.SaidAction(id: "reopen", name: "Undo", icon: "undo-2")],
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
}

scenario "the launcher, before typing" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "launcher"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w6",
                    title: "Q3 budget",
                    origin_app: "Sheets",
                    app_key: "so.tilo.sheets",
                    icon: "table",
                    strip: "Money",
                    workspace: "Studio",
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.search, device.Search(groups: []))
    stage(
        device.launchpad,
        device.Launchpad(
            cards: [
                device.LaunchpadCard(slug: "notes", label: "Open Notes", icon: "notebook"),
                device.LaunchpadCard(slug: "invite", label: "Invite someone", icon: "user-plus"),
                device.LaunchpadCard(slug: "activity", label: "Catch up", icon: "history"),
            ],
        ),
    )
}

/// The launcher with "mai" typed: the apps and the windows that match.
scenario "the launcher, mail typed" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "launcher", spotlight: "mai"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w9",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 1,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w10",
                    title: "From Ada",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w11",
                    title: "Mailbox rules",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Mail",
                    workspace: "Studio",
                    recency: 3,
                    focused: false,
                    preview: "live",
                ),
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 4,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.search, device.Search(groups: []))
    stage(
        device.launchpad,
        device.Launchpad(
            cards: [
                device.LaunchpadCard(slug: "notes", label: "Open Notes", icon: "notebook"),
                device.LaunchpadCard(slug: "invite", label: "Invite someone", icon: "user-plus"),
                device.LaunchpadCard(slug: "activity", label: "Catch up", icon: "history"),
            ],
        ),
    )
}

/// A command palette query: an action, named the way people name it.
scenario "the launcher, an action typed" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "launcher", spotlight: "focus"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Focus: the launch",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.search,
        device.Search(
            query: "focus",
            open: true,
            groups: [
                device.SearchGroup(
                    kind: "Actions",
                    icon: "settings-2",
                    rows: [
                        device.SearchResult(
                            index: 0,
                            title: "Focus the window in front",
                            subtitle: "Window",
                        ),
                    ],
                ),
                device.SearchGroup(
                    kind: "Files",
                    icon: "file",
                    rows: [
                        device.SearchResult(
                            index: 1,
                            title: "Launch notes.md",
                            subtitle: "Studio / Notes",
                            facts: ["Edited today"],
                        ),
                    ],
                ),
            ],
        ),
    )
    stage(device.launchpad, device.Launchpad(cards: []))
}

/// The notification centre with fifteen notices from apps and from agent tasks.
scenario "the notification centre" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                mia_mention(),
                threads_filed(),
                release_moved(),
                build_failed(),
                notebook_shared(),
                backup_done(),
                device.Notice(
                    number: 7,
                    title: "Screenshot ready",
                    body: "The capture is in Pictures.",
                    from: "Capture Studio",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 8,
                    title: "Ada replied in Chat",
                    body: "Let's ship Friday.",
                    from: "Chat",
                    kind: "info",
                    seen: false,
                ),
                device.Notice(
                    number: 9,
                    title: "Your laptop is at 12%",
                    body: "Plug it in to finish the backup.",
                    from: "Power",
                    kind: "warning",
                    seen: true,
                ),
                device.Notice(
                    number: 10,
                    title: "Fieldwork filed 40 threads",
                    body: "The mailbox is tidy.",
                    from: "Fieldwork",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 11,
                    title: "New member in Studio",
                    body: "Sam Okafor joined.",
                    from: "Studio",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 12,
                    title: "The release board moved to Review",
                    body: "Jo moved 6 tasks.",
                    from: "Release 4.2",
                    kind: "info",
                    seen: false,
                ),
                device.Notice(
                    number: 13,
                    title: "Backup finished",
                    body: "12 GB of changes are safe.",
                    from: "Settings",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 14,
                    title: "Calendar: Standup in 10 minutes",
                    body: "Studio room.",
                    from: "Calendar",
                    kind: "info",
                    seen: false,
                ),
                device.Notice(
                    number: 15,
                    title: "Fieldwork is waiting for you",
                    body: "It asks which folder to archive.",
                    from: "Fieldwork",
                    kind: "warning",
                    seen: false,
                    actions: [device.NoticeAction(key: "open", label: "Answer")],
                ),
            ],
        ),
    )
}

/// The centre with nothing new: every notice read, so its header says so and no row carries a
/// mark, and one group's choices with it.
scenario "the notification centre, all read" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 1,
                    title: "Mia mentioned you in Release planning",
                    body: "Can you check the launch date?",
                    from: "Notes",
                    kind: "info",
                    seen: true,
                    actions: [
                        device.NoticeAction(key: "open", label: "Reply"),
                        device.NoticeAction(key: "later", label: "Later"),
                    ],
                ),
                device.Notice(
                    number: 2,
                    title: "Three threads filed",
                    body: "Fieldwork filed 3 threads into Receipts.",
                    from: "Fieldwork",
                    kind: "info",
                    seen: true,
                ),
                device.Notice(
                    number: 3,
                    title: "Release 4.2 moved to Review",
                    body: "Jo moved the board on.",
                    from: "Tasks",
                    kind: "info",
                    seen: true,
                ),
            ],
        ),
    )
}

/// A notice nothing can open, read whole in the centre: the page names who sent it, its title
/// and everything it says, above the way back to the list. Nothing of the list stands beside it.
scenario "the notification centre, reading a notice" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 1,
                    title: "Disk almost full",
                    body: "A backup of 40 GB is still writing to Home. Free up space, or move the backup to Studio and let it finish there. Until it does, saving a document may wait for room and the update will not start. Everything already written is safe; this is only about the space the rest of it still needs. Settings will say again when the backup finishes or if it stops.",
                    from: "Settings",
                    kind: "warning",
                    seen: false,
                    preview: true,
                ),
                device.Notice(
                    number: 2,
                    title: "Backup finished",
                    body: "12 GB of changes are safe.",
                    from: "Settings",
                    kind: "info",
                    seen: true,
                    preview: true,
                ),
            ],
            reading: 1,
        ),
    )
}

/// A notice whose sender asked for no preview, read whole: the page says that the preview is
/// hidden and none of the words it was sent with.
scenario "the notification centre, reading a notice it may not preview" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 1,
                    title: "Message from Mia",
                    body: "The launch date is the 14th.",
                    from: "Chat",
                    kind: "info",
                    seen: false,
                    preview: false,
                ),
            ],
            reading: 1,
        ),
    )
}

/// The quick settings over the shell, on a computer that publishes no sound, display or
/// battery: the tiles stand, and the sliders and the battery line wait for what is there.
scenario "the quick settings" {
    let d = root Layout
    stage(device.overlays, device.Overlays(here: "quick-settings"))
}

/// The quick settings on a laptop at work: a song playing, the sound and its microphone, the
/// networks and the Bluetooth devices in reach, a VPN profile, the night light, the power mode and
/// the charge.
scenario "the quick settings, at work" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "quick-settings"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.battery,
        device.Battery(present: true, percentage: 76, state: "discharging", on_battery: true),
    )
    stage(device.power, device.Power(modes: [.saver, .balanced, .performance], mode: .balanced))
    stage(device.night_light, device.NightLight(on: false))
    stage(
        device.vpn,
        device.Vpn(
            profiles: [
                device.VpnProfile(name: "Work", id: "work", kind: "wireguard", connected: true),
            ],
        ),
    )
    stage(
        device.sound,
        device.Sound(
            volume: 0.62,
            muted: false,
            input_volume: 0.8,
            input_muted: false,
            outputs: [
                device.Device(
                    node: 1,
                    name: "alsa_output.pci",
                    label: "Studio headphones",
                    chosen: true,
                    channels: 2,
                ),
            ],
            inputs: [
                device.Device(
                    node: 2,
                    name: "alsa_input.usb",
                    label: "USB microphone",
                    chosen: true,
                    channels: 1,
                ),
            ],
            uses: [
                device.Use(
                    client_id: 7,
                    pid: 4242,
                    app_id: "so.tilo.meet",
                    label: "Meet",
                    binary: "meet",
                    kind: .microphone,
                ),
            ],
        ),
    )
    stage(
        device.network,
        device.Network(
            airplane_mode: false,
            wifi: device.Wifi(
                available: true,
                on: true,
                networks: [
                    device.WifiNetwork(
                        name: "Studio",
                        signal: 4,
                        secure: true,
                        known: true,
                        connected: true,
                    ),
                    device.WifiNetwork(
                        name: "Cafe",
                        signal: 2,
                        secure: false,
                        known: false,
                        connected: false,
                    ),
                ],
            ),
        ),
    )
    stage(
        device.bluetooth,
        device.Bluetooth(
            available: true,
            on: true,
            accessories: [
                device.Accessory(
                    name: "Sony WH-1000XM5",
                    address: "AC:80:0A:11:22:33",
                    battery: 82,
                    connected: true,
                ),
            ],
            nearby: [device.Nearby(name: "Keyboard", address: "AA:BB:CC:DD:EE:FF", signal: -54)],
        ),
    )
}

/// The quick settings over a device that refused: a search for networks that failed, a network
/// whose password it would not take, a network it keeps, and an accessory whose page shows what
/// the device knows of it and the person's other devices it can move to.
scenario "the quick settings, refused" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "quick-settings"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.quick_settings,
        device.QuickSettings(controls: ["wifi", "bluetooth", "night_light"]),
    )
    stage(
        device.network,
        device.Network(
            airplane_mode: false,
            wifi: device.Wifi(
                available: true,
                on: true,
                scan_problem: "NetworkManager is not running",
                networks: [
                    device.WifiNetwork(
                        name: "Studio",
                        signal: 3,
                        secure: true,
                        known: false,
                        problem: "Secrets were required, but not provided",
                    ),
                    device.WifiNetwork(name: "Home", signal: 2, secure: true, known: true),
                ],
            ),
            saved: [
                device.SavedNetwork(
                    name: "Home",
                    profile: "uuid-home",
                    kind: .wifi,
                    autoconnect: true,
                    metered: .automatic,
                ),
            ],
        ),
    )
    stage(
        device.bluetooth,
        device.Bluetooth(
            available: true,
            on: true,
            accessories: [
                device.Accessory(
                    name: "Sony WH-1000XM5",
                    address: "AC:80:0A:11:22:33",
                    battery: 82,
                    signal: -48,
                    connected: true,
                ),
            ],
        ),
    )
    stage(
        device.devices,
        device.Devices(
            devices: [
                device.PersonalDeviceView(
                    id: "laptop",
                    label: "This laptop",
                    local: true,
                    online: true,
                ),
                device.PersonalDeviceView(id: "desk", label: "Fern's desk", online: true),
            ],
        ),
    )
}

/// Three banners, newest first, two with actions and one offering a reply; and more waiting behind
/// them than fit.
scenario "the banners" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                build_failed(),
                mia_mention(),
                release_moved(),
                notebook_shared(),
                backup_done(),
            ],
            banners: [4, 1, 3, 5, 6],
        ),
    )
}

/// The hardware keys' readout: the volume key answered with the level it set.
scenario "the readout, volume" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(
        device.osd,
        device.Osd(
            visible: true,
            kind: "volume",
            level: 0.65,
            on: true,
            name: "Studio headphones",
            glyph: "headphones",
        ),
    )
}

/// The hardware keys' readout: the microphone muted, said in words.
scenario "the readout, microphone muted" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.osd, device.Osd(visible: true, kind: "microphone", on: false, name: "Microphone"))
}

/// The bar with a timer running: its activity pill, the capture indicator, a tray item counting
/// its app's unread notices, and an agent at work.
scenario "the bar's work" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.tray,
        device.Tray(
            items: [
                device.TrayItem(
                    key: "chat",
                    title: "Chat",
                    menu: false,
                    badge: 3,
                    attention: false,
                ),
            ],
        ),
    )
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "a1",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Reading mail",
                    unseen: 2,
                ),
            ],
        ),
    )
    stage(
        device.sound,
        device.Sound(
            volume: 0.5,
            uses: [
                device.Use(
                    client_id: 7,
                    pid: 4242,
                    app_id: "so.tilo.meet",
                    label: "Meet",
                    binary: "meet",
                    kind: .camera,
                ),
            ],
        ),
    )
}

/// What is live now, as the session publishes it: music this computer plays, and a video Tube
/// plays on the person's phone.
fn playing_here_and_on_the_phone() -> device.Live {
    device.Live(
        rows: [
            device.LiveItem(
                key: "tl:so.tilo.tube:v-magnet",
                resource: "tl:so.tilo.tube:v-magnet",
                app: "so.tilo.tube",
                source: "Tube",
                here: false,
                device: "Ada's phone",
                since: "2026-11-23T16:20:00Z",
            ),
            device.LiveItem(
                key: "player",
                source: "Music",
                here: true,
                title: "Clair de lune",
                subtitle: "Claude Debussy",
                icon: "music",
                playing: true,
                controls: [
                    device.LiveControl(
                        id: "previous",
                        label: "Previous",
                        icon: "skip-back",
                        transport: "previous",
                    ),
                    device.LiveControl(
                        id: "play-pause",
                        label: "Pause",
                        icon: "pause",
                        transport: "play-pause",
                    ),
                    device.LiveControl(
                        id: "next",
                        label: "Next",
                        icon: "skip-forward",
                        transport: "next",
                    ),
                ],
            ),
        ],
    )
}

/// Music playing on the bar: the pill shows what went live last, and that one more is live.
scenario "something live on the bar" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.live, playing_here_and_on_the_phone())
}

/// The quick settings with what is live at their head: the video on the phone, named by where it
/// plays, and the music here with its controls.
scenario "the quick settings, something live" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "quick-settings"))
    stage(device.live, playing_here_and_on_the_phone())
}

/// The centre with nothing in it: what a person sees after Clear all.
scenario "an empty notification centre" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
}

/// The centre just after Clear all, while the cleared notices can still come back: the Undo band
/// under the empty list.
scenario "the notification centre, cleared" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(device.notifications, device.Notifications(notices: [], undo: true))
}

/// The workspaces: every one the person is in, and below them their Tilo — the workspaces they
/// have elsewhere, the host running theirs with its plan, and the agents they let in.
scenario "the workspaces" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "9:12 AM"))
    stage(device.overlays, device.Overlays(here: "workspaces"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "release", name: "Release 4.2"))
    d.workspaces.insert(LayoutWorkspace(key: "garden", name: "Garden"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
    stage(
        device.yours,
        device.Yours(
            elsewhere: [
                device.Elsewhere(action: "open-workspace:https://tilo.sh/abc", name: "Tilo"),
                device.Elsewhere(action: "open-workspace:https://tilo.sh/def", name: "Release 5"),
            ],
            hosts: [
                device.Host(
                    server: "Tilo Cloud",
                    kind: "provider",
                    state: "available",
                    plan_name: "Pro",
                    plan_price: "$20 a month",
                    has_card: true,
                    usage_seconds: 3720,
                    included_seconds: 360000,
                    credit: "$12.40",
                    manage: "https://tilo.sh/billing",
                ),
            ],
        ),
    )
    stage(
        device.devices,
        device.Devices(
            signed_in: true,
            access: [
                device.AccessKey(
                    id: "9f2c",
                    label: "Claude Code",
                    kind: .agent,
                    agent: "Claude Code",
                    online: true,
                    fingerprint: "9f2c1a",
                ),
                device.AccessKey(
                    id: "7b41",
                    label: "Ada's laptop",
                    kind: .device,
                    current: true,
                    fingerprint: "7b41c3",
                ),
            ],
        ),
    )
}

/// The workspaces with nothing else hosting them: this computer runs them itself, and no agent
/// acts as the person, so both sections under their Tilo say what that means.
scenario "the workspaces, with nothing hosting them" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "9:12 AM"))
    stage(device.overlays, device.Overlays(here: "workspaces"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    stage(device.yours, device.Yours(elsewhere: [], hosts: []))
    stage(device.devices, device.Devices(signed_in: true, access: []))
}

/// The phone's shell, signed out: the page asks for the ticket another device printed.
scenario "the phone, signed out" {
    stage(device.devices, device.Devices(signed_in: false))
}

/// The phone's shell with the person signed in, and two workspaces to choose from: picking one
/// shows that workspace's apps, each opening as it does in the launcher.
scenario "the phone, two workspaces" {
    stage(
        device.devices,
        device.Devices(
            signed_in: true,
            workspaces: [
                device.DeviceWorkspace(key: "studio", name: "Studio"),
                device.DeviceWorkspace(key: "home", name: "Home"),
            ],
        ),
    )
    stage(device.apps, device.Apps(installed: installed_apps()))
}

/// A banner over the shell: a build failure with its actions, above a shell at work.
scenario "a banner" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 4,
                    title: "Build failed",
                    body: "The link check found 4 broken links.",
                    from: "Forgejo",
                    kind: "error",
                    seen: false,
                    actions: [
                        device.NoticeAction(key: "open", label: "Open the run"),
                        device.NoticeAction(key: "retry", label: "Retry"),
                    ],
                ),
            ],
            banner: 4,
        ),
    )
}

/// The bar's status and who is here: the faces of the two people working alongside Ada, the
/// device's sound, connection and charge, the person's own avatar and the notifications with
/// what waits in them.
scenario "the bar's status" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
}

/// Whether the files in a workspace's folder reached its server, on the bar: in sync.
scenario "the folders, in sync" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.folders,
        device.Folders(
            folders: [
                device.Folder(
                    workspace: "studio",
                    name: "Studio",
                    server: "ada-laptop-server",
                    state: "in-sync",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}

/// Whether the files in a workspace's folder reached its server, on the bar: sending.
scenario "the folders, sending" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.folders,
        device.Folders(
            folders: [
                device.Folder(
                    workspace: "studio",
                    name: "Studio",
                    server: "ada-laptop-server",
                    state: "sending",
                    stuck: "",
                    files: 1240,
                ),
                device.Folder(
                    workspace: "home",
                    name: "Home",
                    server: "ada-laptop-server",
                    state: "in-sync",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}

/// Whether the files in a workspace's folder reached its server, on the bar: one stuck.
scenario "the folders, one stuck" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.folders,
        device.Folders(
            folders: [
                device.Folder(
                    workspace: "studio",
                    name: "Studio",
                    server: "ada-laptop-server",
                    state: "stuck",
                    stuck: "refused",
                    refused: "history-full",
                    files: 1240,
                ),
                device.Folder(
                    workspace: "home",
                    name: "Home",
                    server: "ada-laptop-server",
                    state: "in-sync",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}

/// Whether the files in a workspace's folder reached its server, on the bar: files not on the server yet.
scenario "the folders, files not on the server yet" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.folders,
        device.Folders(
            folders: [
                device.Folder(
                    workspace: "studio",
                    name: "Studio",
                    server: "ada-laptop-server",
                    state: "content-going-out",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}

/// Whether the files in a workspace's folder reached its server, on the bar: a long server name.
scenario "the folders, a long server name" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.folders,
        device.Folders(
            folders: [
                device.Folder(
                    workspace: "studio",
                    name: "Release planning for the autumn launch",
                    server: "the shared storage server in the Hamburg office basement",
                    state: "content-going-out",
                    stuck: "",
                    files: 1240,
                ),
                device.Folder(
                    workspace: "home",
                    name: "Home",
                    server: "the shared storage server in the Hamburg office basement",
                    state: "in-sync",
                    stuck: "",
                    files: 1240,
                ),
            ],
        ),
    )
}

/// Who is here, and the menu a person's presence opens.
scenario "a person's menu" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
            ],
        ),
    )
}

/// Adds a workspace, with one row, to `a`, and returns the row's key.
action a_workspace(a: Layout, name: Text) -> Text {
    let w = a.workspaces.insert(LayoutWorkspace(key: "w-{name}", name: name))
    let r = a.rows.insert(
        LayoutRow(key: "r-{name}", workspace: w.key, name: name, shell: "so.tilo.shell.strips"),
    )
    r.key
}

/// Adds the workspace in front, with its row in front, to `a`, and returns the row's key.
action a_front_workspace(a: Layout, name: Text) -> Text {
    let w = a.workspaces.insert(LayoutWorkspace(key: "w-{name}", name: name, current: true))
    let r = a.rows.insert(
        LayoutRow(
            key: "r-{name}",
            workspace: w.key,
            name: name,
            shell: "so.tilo.shell.strips",
            current: true,
        ),
    )
    r.key
}

/// Adds a strip named `name` to `row` at `width`, and returns its key.
action a_strip(a: Layout, row: Text, name: Text, width: Int) -> Text {
    let s = a.strips.insert(
        LayoutStrip(
            key: "s-{row}-{name}",
            workspace: "w-Main",
            row: row,
            width: width,
            shell: "so.tilo.shell.strips",
        ),
    )
    s.key
}

/// Adds a strip named `name` to `row` at `width`, shown on `display`, and returns its key.
action a_strip_on(a: Layout, row: Text, name: Text, width: Int, display: Int) -> Text {
    let s = a.strips.insert(
        LayoutStrip(
            key: "s-{row}-{name}",
            workspace: "w-Main",
            row: row,
            width: width,
            display: display,
            shell: "so.tilo.shell.strips",
        ),
    )
    s.key
}

/// Adds a place showing the note at `index` of the notebook to `strip`, and returns its key.
action a_note_place(a: Layout, strip: Text, index: Int) -> Text {
    let chosen = notes.notebook.notes.take(index + 1)
    if let n = chosen.last() {
        let p = a.places.insert(
            LayoutPlace(
                key: "p-{index}",
                strip: strip,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        return p.key
    }
    ""
}

/// A place of a kind this build has no document for: it stands as it is, which is what a place
/// another shell made looks like.
action a_foreign_place(a: Layout, strip: Text, index: Int, title: Text) -> Text {
    let p = a.places.insert(
        LayoutPlace(
            key: "f-{index}",
            strip: strip,
            shows: "so.tilo.terminal",
            title: title,
            name: "{title} — Terminal",
            shell: "so.tilo.shell.other",
        ),
    )
    p.key
}

/// A place showing a search for `text` under the key `key`, with the two matches the notes app
/// answered: the shell's own page, so a tab of such places swaps only the shell's content.
action a_query_place_at(a: Layout, strip: Text, key: Text, text: Text) -> Text {
    let p = a.places.insert(
        LayoutPlace(
            key: key,
            strip: strip,
            title: "Search: {text}",
            name: "Search: {text}",
            shell: "so.tilo.shell.strips",
        ),
    )
    a.queries.insert(
        LayoutQuery(
            key: p.key,
            text: text,
            in_app: "so.tilo.notes",
            kind: "notes.note",
            state: "several",
        ),
    )
    let i = 0
    for n in notes.notebook.notes.take(2) {
        a.refs.insert(
            LayoutRef(
                key: "m-{key}-{i}",
                query: p.key,
                address: n.id(),
                title: n.title,
                kind: "notes.note",
            ),
        )
        i += 1
    }
    p.key
}

/// Adds a place showing a search for `text` to `strip`, with the two matches the notes app
/// answered, and returns the place's key: the state a place stands in until the person chooses
/// one of the resources it found (shell.md §8).
action a_query_place(a: Layout, strip: Text, text: Text) -> Text {
    let p = a.places.insert(
        LayoutPlace(
            key: "q-{strip}",
            strip: strip,
            title: "Search: {text}",
            name: "Search: {text}",
            shell: "so.tilo.shell.strips",
        ),
    )
    a.queries.insert(
        LayoutQuery(
            key: p.key,
            text: text,
            in_app: "so.tilo.notes",
            kind: "notes.note",
            state: "several",
        ),
    )
    for n in notes.notebook.notes.take(2) {
        a.refs.insert(
            LayoutRef(
                key: "m-{n.title}",
                query: p.key,
                address: n.id(),
                title: n.title,
                kind: "notes.note",
            ),
        )
    }
    p.key
}

/// The applications installed on this device, as the launcher lists them: the ones the shell's
/// shots and its layouts show.
fn installed_apps() -> List<device.App> {
    return [
        device.App(key: "so.tilo.notes", name: "Notes", icon: "file-text", category: "work"),
        device.App(key: "so.tilo.chat", name: "Chat", icon: "message-square", category: "work"),
        device.App(key: "so.tilo.tasks", name: "Tasks", icon: "list-checks", category: "work"),
        device.App(key: "so.tilo.settings", name: "Settings", icon: "settings", category: "system"),
    ]
}

/// The agent models Settings publishes (`settings.agent_models`): two providers a person let agents
/// use, and the model they answer with. A scenario that shows the canvas' composer stages it, so the
/// model the composer switches stands beside the line the person types on.
fn agent_models() -> settings.AgentModels {
    return settings.AgentModels(
        providers: [
            settings.AgentProviderShown(
                id: "anthropic",
                label: "Anthropic",
                enabled: true,
                models: [
                    settings.AgentModelShown(id: "claude", label: "Claude"),
                    settings.AgentModelShown(id: "claude-haiku", label: "Claude Haiku"),
                ],
                model: "claude",
                model_label: "Claude",
            ),
            settings.AgentProviderShown(
                id: "local",
                label: "On this device",
                enabled: true,
                models: [settings.AgentModelShown(id: "small", label: "Small")],
                model: "small",
                model_label: "Small",
            ),
        ],
        in_use: settings.AgentModelInUse(
            provider: "anthropic",
            model: "claude",
            model_label: "Claude",
        ),
    )
}

/// A shell of one note in the style named, with that place in front, and the style's own settings
/// open over it: what a person sees who opens them from the bar's style menu.
action a_style_settings(style: Text) -> Layout {
    let v = viewing
    v.style = style
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 667)
    a_note_place(a, one, 0)
    a.front = one
    let sh = root Shell
    sh.settings_open = true
    a
}

/// A working layout's places at the counts people keep: one place on its own, three across a
/// narrow list, a wide board and a usual note, then a busy day as three strips of four. The
/// strips stand side by side in one row, and the narrow list holds focus.
scenario "a layout of places" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "One", 667)
    a_note_place(a, one, 0)
    let narrow = a_strip(a, row, "List", 333)
    a.places.insert(
        LayoutPlace(
            key: "n-1",
            strip: narrow,
            shows: "so.tilo.tasks",
            resource: tasks.tasks.id(),
            title: "Tasks",
            name: "Tasks",
            shell: "so.tilo.shell.strips",
        ),
    )
    let wide = a_strip(a, row, "Board", 1000)
    a_foreign_place(a, wide, 1, "A terminal")
    let usual = a_strip(a, row, "Note", 667)
    a_note_place(a, usual, 1)
    let day_a = a_strip(a, row, "Morning", 667)
    let day_b = a_strip(a, row, "Afternoon", 667)
    let day_c = a_strip(a, row, "Evening", 667)
    let i = 0
    for n in notes.notebook.notes.take(12) {
        let held = if i < 4 { day_a } else if i < 8 { day_b } else { day_c }
        a.places.insert(
            LayoutPlace(
                key: "d-{i}",
                strip: held,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        i += 1
    }
    a.front = narrow
    a
}

/// A window of several places: a strip holding three notes, the first of them in front, beside a
/// strip of one. The face of every surface that shows a group (§3): one window bar, the places
/// as its tabs, the place in front filling the window under them.
scenario "a window of several places" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let group = a_strip(a, row, "Notes", 667)
    a_note_place(a, group, 0)
    a_note_place(a, group, 1)
    a_note_place(a, group, 2)
    let single = a_strip(a, row, "Terminal", 667)
    a_foreign_place(a, single, 3, "A terminal")
    a.front = group
    a
}

/// A window of three places the shell draws itself: three searches, each page the shell's own
/// heading and matches, so a tab choice between them is the swap alone.
scenario "a window of several searches" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let group = a_strip(a, row, "Searches", 667)
    a_query_place_at(a, group, "p-0", "quarterly plan")
    a_query_place_at(a, group, "p-1", "standups")
    a_query_place_at(a, group, "p-2", "monday")
    let single = a_strip(a, row, "Terminal", 667)
    a_foreign_place(a, single, 3, "A terminal")
    a.front = group
    a
}

/// One window alone in the shell: a strip with a note in it, filling the room between the bar and
/// the dock as the chrome's lone window fills its strip.
scenario "a window alone in the shell" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    a_note_place(a, one, 0)
    a.front = one
    a
}

/// Two displays: each display's part draws its own display's strips, and the display in use
/// carries the whole bar while the other carries the compact one. This is the display in use,
/// its strip the front one.
scenario "two displays, the one in use" -> Layout {
    // The shell a person starts with: touching its record makes it, and the platform seeds its
    // bar and dock as it is made, so the captures show the whole bar this display carries.
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(
        device.screen,
        device.Screen(
            output: 0,
            connector: "eDP-1",
            name: "Built-in",
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
            scale: 1.0,
            primary: true,
        ),
    )
    let row = a_workspace(a, "Main")
    let here = a_strip_on(a, row, "Here", 667, 0)
    a_note_place(a, here, 0)
    let there = a_strip_on(a, row, "There", 667, 1)
    a_note_place(a, there, 1)
    a.front = here
    a
}

/// Two displays, the one that is not in use: its own strip, and the compact bar it carries.
scenario "two displays, the other one" -> Layout {
    // The shell a person starts with: touching its record makes it, and the platform seeds its
    // bar and dock as it is made, so the captures show the compact bar this display carries.
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(
        device.screen,
        device.Screen(
            output: 1,
            connector: "HDMI-A-1",
            name: "Studio monitor",
            x: 1280,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 1.0,
            primary: false,
        ),
    )
    let row = a_workspace(a, "Main")
    let here = a_strip_on(a, row, "Here", 667, 0)
    a_note_place(a, here, 0)
    let there = a_strip_on(a, row, "There", 667, 1)
    a_note_place(a, there, 1)
    a.front = there
    a
}

/// A display saying which one it is, after Settings was asked: its number, the one its tile
/// carries on Settings' canvas, beside the name Settings gives it, in the display's bottom-left
/// corner for the moment the answer stands.
scenario "which screen is which" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(
        device.screen,
        device.Screen(
            output: 1,
            connector: "HDMI-A-1",
            name: "Studio monitor",
            x: 1280,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 1.0,
            primary: false,
            identify: true,
            identify_number: 2,
            identify_name: "Studio monitor",
        ),
    )
    let row = a_workspace(a, "Main")
    let here = a_strip_on(a, row, "Here", 667, 1)
    a_note_place(a, here, 0)
    a.front = here
    a
}

/// A strip with nothing on it yet, beside a strip with one place: the state a person starts
/// from when they make a strip.
scenario "an empty strip" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    a_strip(a, row, "Empty", 667)
    let used = a_strip(a, row, "In use", 667)
    a_note_place(a, used, 0)
    a
}

/// A strip made under a window: the first row holds a window and the row made after it holds
/// nothing yet, as a shell does after "New strip".
scenario "a strip made under a window" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Files", 667)
    a_foreign_place(a, one, 1, "Files")
    let second = a.rows.insert(
        LayoutRow(
            key: "r-second",
            workspace: "w-Main",
            name: "Errands",
            shell: "so.tilo.shell:strips",
        ),
    )
    a_strip(a, second.key, "Empty", 667)
    a.front = one
    a
}

/// A window the person left open whose app this device does not have: its place says so, and
/// offers the app's page in the Store and closing it, never opening it again (`missing_card`).
scenario "a saved window whose app is not on this device" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Sketches", 667)
    let place = a_foreign_place(a, one, 1, "Paint")
    a.front = one
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: place,
                    title: "Paint",
                    origin_app: "Paint",
                    app_key: "org.example.Paint",
                    icon: "palette",
                    strip: "Sketches",
                    workspace: "Main",
                    recency: 1,
                    focused: true,
                    preview: "none",
                    ended: device.Ended(
                        what: "Paint is not installed on this machine",
                        missing: true,
                    ),
                ),
            ],
        ),
    )
}

/// A place for a search: what a person typed into it, and the matches the notes app
/// answered, each a press that shows it in the same place (`query_view`).
scenario "a place finding what to show" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let found = a_strip(a, row, "Found", 667)
    a_query_place(a, found, "release")
    let beside = a_strip(a, row, "Note", 667)
    a_note_place(a, beside, 0)
    a.front = found
    a
}

/// The strips style's own settings, over the shell they change: the panel the bar's style menu
/// opens (`style_panel`).
scenario "the strips style's settings" -> Layout {
    a_style_settings("so.tilo.shell:strips")
}

/// The frames style's own settings, over the canvas they change.
scenario "the frames style's settings" -> Layout {
    // The note has its point and size on the canvas, and the styles the device offers are
    // staged, so the shot shows the style the panel belongs to standing behind it and the switch
    // above the settings listing the canvas beside the other three.
    stage(
        styles.installed,
        styles.Styles(
            offered: [
                styles.Style(
                    style: "so.tilo.shell:strips",
                    package: "so.tilo.shell",
                    name: "strips",
                    line: "Strips",
                    loads: true,
                    reason: "",
                ),
                styles.Style(
                    style: "so.tilo.shell:frames",
                    package: "so.tilo.shell",
                    name: "frames",
                    line: "Frames",
                    loads: true,
                    reason: "",
                ),
                styles.Style(
                    style: "so.tilo.shell:frameless",
                    package: "so.tilo.shell",
                    name: "frameless",
                    line: "Frameless",
                    loads: true,
                    reason: "",
                ),
                styles.Style(
                    style: "so.tilo.shell:desktop",
                    package: "so.tilo.shell",
                    name: "desktop",
                    line: "Desktop",
                    loads: true,
                    reason: "",
                ),
            ],
        ),
    )
    stage(settings.agent_models, agent_models())
    let a = a_style_settings("so.tilo.shell:frames")
    if let strip = a.strips.first() {
        strip.canvas_x = 0
        strip.canvas_y = 0
        strip.canvas_width = 1100
        strip.canvas_height = 1200
        strip.placed = true
    }
    a
}

/// The frameless style's own settings, over the places they change.
scenario "the frameless style's settings" -> Layout {
    // The note has its point on the canvas, so the shot shows the style the panel belongs to
    // standing behind it.
    stage(settings.agent_models, agent_models())
    let a = a_style_settings("so.tilo.shell:frameless")
    if let strip = a.strips.first() {
        strip.canvas_x = 0
        strip.canvas_y = 0
        strip.canvas_width = 1100
        strip.canvas_height = 1200
        strip.placed = true
    }
    a
}

/// The desktop style's own settings, over the shell they change.
scenario "the desktop style's settings" -> Layout {
    a_style_settings("so.tilo.shell:desktop")
}

/// A reference activated from a chat place: the channel's place, and the note's place it landed
/// beside — a column after the one it came from (shell.md §3).
scenario "a reference lands beside its place" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let talks = a_strip(a, row, "Chat", 667)
    let design = channel_named("design")
    a.places.insert(
        LayoutPlace(
            key: "ch",
            strip: talks,
            shows: "so.tilo.chat",
            resource: design?.id() ?? "",
            title: "design",
            name: "design — Chat",
            shell: "so.tilo.shell.strips",
        ),
    )
    a_note_place(a, talks, 1)
    // The note's place is inserted by an action of its own, so it stands before the chat place
    // the scenario inserted: the strip says which place is in front.
    if let strip = a.strips.find(s -> s.key == talks) {
        strip.active = "ch"
    }
    a.front = talks
    a
}

/// Six places in two clusters on the framed canvas: one cluster per task, at three zoom levels
/// as the person looks closer or further out. Each note is its app's editor composed in its
/// frame; the terminal beside them is a window, shown in its well.
scenario "a canvas of clusters" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:frames"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let s = a_strip(a, row, "Canvas", 667)
    let strip = a.strips.find(st -> st.key == s)
    if let held = strip {
        held.canvas_x = 0
        held.canvas_y = 0
        held.canvas_width = 1100
        held.canvas_height = 1600
        held.placed = true
    }
    let i = 0
    for n in notes.notebook.notes.take(6) {
        let p = a.places.insert(
            LayoutPlace(
                key: "c-{i}",
                strip: s,
                shows: "so.tilo.notes",
                shown_as: "note_editor",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        i += 1
    }
    a.places.insert(
        LayoutPlace(
            key: "c-terminal",
            strip: s,
            shows: "so.tilo.terminal",
            title: "A terminal",
            name: "A terminal — Terminal",
            shell: "so.tilo.shell.strips",
        ),
    )
    stage(settings.agent_models, agent_models())
    a
}

/// The frameless canvas: the same places with no frame around them, so a resource's view stands
/// as content and nearness groups it. Each note is its app's editor composed in place; the
/// terminal beside them is a window, shown in its well.
scenario "resources shown as content" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:frameless"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let s = a_strip(a, row, "Frameless", 667)
    let strip = a.strips.find(st -> st.key == s)
    if let held = strip {
        held.canvas_x = 0
        held.canvas_y = 0
        held.canvas_width = 1100
        held.canvas_height = 1200
        held.placed = true
    }
    let i = 0
    for n in notes.notebook.notes.take(4) {
        a.places.insert(
            LayoutPlace(
                key: "x-{i}",
                strip: s,
                shows: "so.tilo.notes",
                shown_as: "note_editor",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        i += 1
    }
    a.places.insert(
        LayoutPlace(
            key: "x-terminal",
            strip: s,
            shows: "so.tilo.terminal",
            title: "A terminal",
            name: "A terminal — Terminal",
            shell: "so.tilo.shell.strips",
        ),
    )
    stage(settings.agent_models, agent_models())
    a
}

/// The traditional desktop: the preset furthest from the strips and the canvas, staged with
/// real documents. Three windows stand where the person left them over the shell — a note, the
/// note beside it and a chat channel — the note in front over the corners of the other two as a
/// person working leaves them, each still named by its own bar; the in-front place's own resource publishes the commands the top bar's
/// action strip draws (the notes app's `group:` runs), and the dock rides the foot. The style
/// is the desktop and the chrome preset the traditional one, so this is exactly what a
/// person sees when they pick it.
/// The windows a person leaves open on a working desktop: a note, the note beside it, and a chat
/// channel, each on the strip the chrome's own style gave them. A dock shows the apps that run
/// here beside the ones the person pinned, so a scenario that stages a dock stages this too.
fn desktop_windows() -> device.Windows {
    device.Windows(
        all: [
            device.Window(
                key: "w1",
                title: "Release planning",
                origin_app: "Notes",
                app_key: "so.tilo.notes",
                icon: "notebook",
                strip: "Main",
                workspace: "Studio",
                recency: 1,
                focused: true,
                preview: "live",
            ),
            device.Window(
                key: "w2",
                title: "Launch checklist",
                origin_app: "Notes",
                app_key: "so.tilo.notes",
                icon: "notebook",
                strip: "Main",
                workspace: "Studio",
                recency: 2,
                focused: false,
                preview: "live",
            ),
            device.Window(
                key: "w3",
                title: "design",
                origin_app: "Chat",
                app_key: "so.tilo.chat",
                icon: "message-square",
                strip: "Main",
                workspace: "Studio",
                recency: 3,
                focused: false,
                preview: "live",
            ),
        ],
    )
}

scenario "the traditional desktop" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    // One mention waits on the bell: what the top bar counts as news.
    stage(device.notifications, device.Notifications(notices: [mia_mention()]))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    stage(device.windows, desktop_windows())
    let s = shell
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    apply(s, .windows_desktop)
    let pinned = notes.notebook.notes.filter(n -> n.pinned)
    let rest = notes.notebook.notes.filter(n -> not n.pinned)
    let note = pinned.first() ?? rest.first()
    let beside = pinned.last() ?? rest.last()
    let channel = channel_named("design")
    let v = viewing
    v.style = "so.tilo.shell:desktop"
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    let main = a_strip(a, row, "Main", 667)
    if let held = a.strips.find(st -> st.key == main) {
        held.canvas_x = 380
        held.canvas_y = 230
        held.canvas_width = 600
        held.canvas_height = 480
        held.placed = true
    }
    let behind = a_strip(a, row, "Behind", 667)
    if let held = a.strips.find(st -> st.key == behind) {
        held.canvas_x = 40
        held.canvas_y = 64
        held.canvas_width = 500
        held.canvas_height = 380
        held.placed = true
    }
    let talk = a_strip(a, row, "Talk", 667)
    if let held = a.strips.find(st -> st.key == talk) {
        held.canvas_x = 700
        held.canvas_y = 56
        held.canvas_width = 540
        held.canvas_height = 560
        held.placed = true
    }
    if let n = note {
        a.places.insert(
            LayoutPlace(
                key: "p1",
                strip: main,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    if let n = beside {
        a.places.insert(
            LayoutPlace(
                key: "p2",
                strip: behind,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    if let c = channel {
        a.places.insert(
            LayoutPlace(
                key: "p3",
                strip: talk,
                shows: "so.tilo.chat",
                resource: c.id(),
                title: c.name,
                name: "{c.name} — Chat",
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    if let strip = a.strips.find(st -> st.key == main) {
        strip.active = "p1"
    }
    a.front = main
}

/// The traditional desktop with a terminal in front: a window the shell has no document for, so
/// the top bar offers the shell's own commands on it — its name, moving it to another row and
/// closing it — where an app's window would offer the app's.
scenario "the traditional desktop, a terminal in front" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "A terminal",
                    origin_app: "Terminal",
                    app_key: "so.tilo.terminal",
                    icon: "terminal",
                    strip: "Main",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "files", title: "Files", icon: "folder"))
    apply(s, .windows_desktop)
    let v = viewing
    v.style = "so.tilo.shell:desktop"
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    a_workspace(a, "Errands")
    let main = a_strip(a, row, "Main", 667)
    if let held = a.strips.find(st -> st.key == main) {
        held.canvas_x = 120
        held.canvas_y = 80
        held.canvas_width = 640
        held.canvas_height = 420
        held.placed = true
    }
    a_foreign_place(a, main, 1, "A terminal")
    a.front = main
}

/// The default shell with the agents on the bar: the person showed the Agents part, and the
/// two agents working for them stand there, each a chip that opens its menu.
scenario "the agents on the bar" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
                device.Agent(
                    key: "claude",
                    name: "Claude",
                    state: "done",
                    doing: "Tidied the launch notes",
                ),
            ],
        ),
    )
    let s = shell
    if let part = s.bar_parts.find(p -> p.kind == BarPartKind.agent) { show_part(s, part, true) }
}

/// Who is here: the roster over the windows, with two people working, one away, software busy in
/// a window, and someone who follows this person marked on their row.
scenario "who is here" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "people"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.people, people_here())
}

/// A person's card: what they are doing, where they are, and the actions their card offers.
scenario "a person's card" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "people"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.people, device.People(rows: people_rows(), me: me_here(), showing: "mia"))
}

/// The person's own card, with the question the session put to them about themselves waiting on
/// it: their name, what they are doing and how available they are, and the question as its card.
scenario "your own card, a question waiting" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.overlays,
        device.Overlays(
            here: "people",
            ask: "Show where you are to the people here?",
            ask_detail: "They see the window you are in, and its name.",
            ask_answer: "Show where I am",
            ask_open: true,
        ),
    )
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.people, device.People(rows: people_rows(), me: me_here(), showing: "self"))
}

/// Following someone: the bar says whose view it is, with the way to stop, and their face on the
/// roster says this person follows them.
scenario "following a person" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.people,
        device.People(rows: people_rows(), me: me_here(), following: "mia", waved: "Mia Clayton"),
    )
}

/// The people here, as the roster stages them, with someone just arrived: the bar says so beside
/// the faces for a moment.
fn people_here() -> device.People {
    return device.People(rows: people_rows(), me: me_here(), arrived: ["Mia Clayton"])
}

/// A window shared with the workspace: the eye in its bar says a member watches it, and the bar
/// says how many of this device's windows go out.
scenario "sharing a window" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let strip = a_strip(a, row, "Notes", 667)
    a_note_place(a, strip, 0)
    a.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w-shared",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Notes",
                    strip_key: "s-r-Main-Notes",
                    workspace: "Main",
                    workspace_key: "w-Main",
                    place: 1,
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.shares,
        device.Shares(
            sharing: [
                device.SharedWindow(
                    tab: "w-shared",
                    app_id: "so.tilo.notes",
                    workspace: "w-Main",
                    input_allowed: false,
                    streaming: true,
                    waiting_for: "",
                    viewers: [device.ShareViewer(peer: 1, can_control: false)],
                ),
            ],
            watching: [],
        ),
    )
    a
}

/// Everyone here: two people working, one away, one following this person, and software working
/// in a window.
fn people_rows() -> List<device.Person> {
    return [
        device.Person(
            key: "mia",
            name: "Mia Clayton",
            colour: "ed914c",
            agent: false,
            me: false,
            availability: "available",
            doing: "Rewriting the launch note",
            automatic: true,
            activity: "Release planning",
            in_app: "Notes",
            call: "",
            following: false,
            follower: true,
        ),
        device.Person(
            key: "sam",
            name: "Sam Okafor",
            colour: "3f9ae0",
            agent: false,
            me: false,
            availability: "away",
            doing: "",
            activity: "",
            in_app: "Tasks",
            call: "c_voice\nvoice",
            following: false,
            follower: false,
        ),
        device.Person(
            key: "fieldwork",
            name: "Fieldwork",
            colour: "7c8cf8",
            agent: true,
            me: false,
            availability: "available",
            doing: "",
            activity: "Launch checklist",
            in_app: "Tasks",
            call: "",
            following: false,
            follower: false,
        ),
    ]
}

/// The person at this device, as their own card shows them.
fn me_here() -> device.Person {
    return device.Person(
        key: "self",
        name: "Ada Lovelace",
        colour: "f7857d",
        agent: false,
        me: true,
        availability: "available",
        doing: "Shipping the shell",
        activity: "",
        in_app: "",
        call: "",
        following: false,
        follower: false,
    )
}

/// The text channel named `name` in the chat's sidebar, on its own or in a category.
fn channel_named(name: Text) -> Option<chat.TextChannel> {
    for x in chat.conversations.channels {
        match x {
            c: chat.Category => {
                for y in c.channels {
                    match y {
                        t: chat.TextChannel => {
                            if t.name == name {
                                return t
                            }
                        }
                        v: chat.VoiceChannel => {}
                    }
                }
            }
            t: chat.TextChannel => {
                if t.name == name {
                    return t
                }
            }
            v: chat.VoiceChannel => {}
            d: chat.Direct => {}
        }
    }
    .none
}

/// A notice: a board moved on.
fn release_moved() -> device.Notice {
    return device.Notice(
        number: 3,
        title: "Release 4.2 moved to Review",
        body: "Jo moved the board on.",
        from: "Tasks",
        kind: "info",
        seen: true,
    )
}

/// A notice: Mia asking about the launch date.
fn mia_mention() -> device.Notice {
    return device.Notice(
        number: 1,
        title: "Mia mentioned you in Release planning",
        body: "Can you check the launch date?",
        from: "Notes",
        kind: "info",
        seen: false,
        actions: [
            device.NoticeAction(key: "open", label: "Reply"),
            device.NoticeAction(key: "later", label: "Later"),
        ],
    )
}

/// A notice: Fieldwork done filing.
fn threads_filed() -> device.Notice {
    return device.Notice(
        number: 2,
        title: "Three threads filed",
        body: "Fieldwork filed 3 threads into Receipts.",
        from: "Fieldwork",
        kind: "success",
        seen: false,
    )
}

/// A notice: a failed build.
fn build_failed() -> device.Notice {
    return device.Notice(
        number: 4,
        title: "Build failed",
        body: "The link check found 4 broken links.",
        from: "Forgejo",
        kind: "error",
        seen: false,
        actions: [
            device.NoticeAction(key: "open", label: "Open the run"),
            device.NoticeAction(key: "retry", label: "Retry"),
        ],
    )
}

/// A notice: a notebook shared.
fn notebook_shared() -> device.Notice {
    return device.Notice(
        number: 5,
        title: "Ada shared a notebook",
        body: "Launch checklist is now yours to edit.",
        from: "Chat",
        kind: "info",
        seen: true,
    )
}

/// A notice: a backup done.
fn backup_done() -> device.Notice {
    return device.Notice(
        number: 6,
        title: "Backup finished",
        body: "Your laptop backed up 12 GB of changes.",
        from: "Settings",
        kind: "success",
        seen: true,
    )
}

/// The emoji picker over the person's work: the toolkit's card, open where the shell draws the
/// screen, its search ready for the first key.
scenario "the emoji picker" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 667,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "emoji", emoji: true))
}

/// What this computer is, over the person's work.
scenario "the About sheet" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.overlays,
        device.Overlays(
            here: "about",
            about: true,
            about_sheet: .some(
                device.AboutSheet(
                    title: "About Tilo",
                    heading: "studio-laptop",
                    version: "Tilo 0.1.0 (6f2c1ab)",
                    home: "https://tilo.so",
                ),
            ),
        ),
    )
}

/// The power menu, under the bar's trailing end: everything this session may do to itself and
/// this computer.
scenario "the power menu" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "power"))
    stage(
        device.power_menu,
        device.PowerMenu(
            open: true,
            offers: ["lock", "log-out", "switch-user", "suspend", "restart", "shut-down"],
        ),
    )
}

/// The power menu in a session that runs in another desktop's window: it owns no machine, so it
/// offers what stays in the session, and shutting down ends only it.
scenario "the power menu in a window" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "power"))
    stage(device.power_menu, device.PowerMenu(open: true, offers: ["lock", "log-out", "shut-down"]))
}

/// Holding Super: the keys it reaches, said over the person's work and in the way of nothing.
scenario "holding Super" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 667,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.overlays,
        device.Overlays(
            here: "none",
            peek: .some(
                device.Peek(
                    groups: [
                        device.PeekGroup(
                            title: "Windows",
                            hints: [
                                device.PeekHint(keys: ["Tab"], label: "Next window"),
                                device.PeekHint(keys: ["`"], label: "Its tabs"),
                                device.PeekHint(keys: ["Left"], label: "A window left"),
                                device.PeekHint(keys: ["Right"], label: "A window right"),
                            ],
                        ),
                        device.PeekGroup(
                            title: "Apps",
                            hints: [
                                device.PeekHint(keys: ["E"], label: "Files"),
                                device.PeekHint(keys: ["T"], label: "Terminal"),
                                device.PeekHint(keys: ["Space"], label: "Search"),
                            ],
                        ),
                    ],
                ),
            ),
        ),
    )
}

/// A window whose app stopped answering: its own place says so, with Wait and Force quit, where
/// the person is working.
scenario "a window that stopped answering" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 667,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                    not_responding: true,
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
}

/// A window that runs on another device: its place says which app it is, the device it runs on,
/// and that it opens there.
scenario "a window on another device" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 667,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Launch checklist",
            name: "Launch checklist — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Launch checklist",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    elsewhere: true,
                    device: "9f2c",
                    device_name: "Mia's laptop",
                    recency: 1,
                    focused: true,
                    preview: "none",
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
}

/// Reporting a problem: the picker over the person's work, each window of the workspace in front
/// a card with its own picture, and the line saying what a click and a drag do.
scenario "the problem report's picker" -> Layout {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 667,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p2",
            strip: "s-notes",
            shows: "so.tilo.mail",
            title: "Inbox",
            name: "Inbox — Mail",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    strip_key: "s-notes",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "p1",
                    share: 0.5,
                    elsewhere: false,
                    place: 0,
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
                device.Window(
                    key: "p2",
                    title: "Inbox",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Drafts",
                    strip_key: "s-notes",
                    workspace: "Studio",
                    workspace_key: "studio",
                    group_key: "p2",
                    share: 0.5,
                    elsewhere: false,
                    place: 1,
                    recency: 2,
                    focused: false,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    let sh = root Shell
    sh.reporting = true
    d
}

/// A press that needs the person's yes: Notes' Share asked before it gives Mia the note, and the
/// question stands at the control it was pressed on in that window, its Share under the press,
/// with what it would share and with whom.
scenario "a press that needs a yes" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    elsewhere: false,
                    device: "laptop",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/share-1",
                "Share",
                invocations.Asker(
                    app: .some(
                        invocations.AskingApp(
                            app: "so.tilo.notes",
                            title: "Notes",
                            author: .some(invocations.Named(id: "tilo", name: "Tilo")),
                        ),
                    ),
                ),
                2,
                "",
                .some("Release planning"),
                [
                    invocations.Fact(label: "With", value: "Mia Clayton"),
                    invocations.Fact(label: "Access", value: "Can edit"),
                ],
                [],
                false,
                "share",
                .some("notes"),
                .some(
                    invocations.Pressed(
                        device: "laptop",
                        app: "so.tilo.notes",
                        instance: "p1",
                        resource: "",
                        at: .some(invocations.PressPoint(x: 640, y: 212)),
                        control: .some(invocations.PressRect(x: 592, y: 196, w: 96, h: 32)),
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .some(.undoable),
                .none,
            ),
        ],
    )
}

/// An app asks the person for a file: Notes' Import waits for Ada, and the question shows the
/// folder the session reads for it (`device.browse`), which the card lists and she goes down
/// through. What she chooses is the record's resolve, as any other answer is.
scenario "an app asks for a file" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    elsewhere: false,
                    device: "laptop",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/files-1",
                "Import Markdown",
                invocations.Asker(
                    app: .some(
                        invocations.AskingApp(
                            app: "so.tilo.notes",
                            title: "Notes",
                            author: .some(invocations.Named(id: "tilo", name: "Tilo")),
                        ),
                    ),
                ),
                2,
                "",
                .some("Release planning"),
                [],
                [],
                false,
                "",
                .none,
                .some(
                    invocations.Pressed(
                        device: "laptop",
                        app: "so.tilo.notes",
                        instance: "p1",
                        resource: "",
                        at: .some(invocations.PressPoint(x: 640, y: 212)),
                        control: .some(invocations.PressRect(x: 592, y: 196, w: 96, h: 32)),
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .none,
                .some(
                    invocations.FilesAsked(
                        mode: .open,
                        many: false,
                        types: [invocations.FileType(label: "Markdown", patterns: ["*.md"])],
                        name: .none,
                        folder: .some("/home/ada/Notes"),
                    ),
                ),
            ),
        ],
    )
}

/// A send that needs the person's yes: Mail's letter waits for Ada, and pressing Send asked it.
/// The call leaves the system, so nothing of it runs before her yes, Shift never skips it, and
/// the question stands beside the Send button in her letter's window.
scenario "a send that needs a yes" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-mail",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "m1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "m1",
            strip: "s-mail",
            shows: "so.tilo.mail",
            title: "Re: Launch plan for the autumn release",
            name: "Re: Launch plan for the autumn release — Mail",
            shell: "so.tilo.shell",
        ),
    )
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "m1",
                    title: "Re: Launch plan for the autumn release",
                    origin_app: "Mail",
                    app_key: "so.tilo.mail",
                    icon: "mail",
                    strip: "Drafts",
                    workspace: "Studio",
                    elsewhere: false,
                    device: "laptop",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/send-1",
                "Send",
                invocations.Asker(
                    app: .some(
                        invocations.AskingApp(
                            app: "so.tilo.mail",
                            title: "Mail",
                            author: .some(invocations.Named(id: "tilo", name: "Tilo")),
                        ),
                    ),
                ),
                4,
                "",
                .some("Re: Launch plan for the autumn release"),
                [
                    invocations.Fact(label: "To", value: "grace@hopper.example"),
                    invocations.Fact(
                        label: "Cc",
                        value: "ada@analytical.example, support@rivera.example",
                    ),
                ],
                [],
                false,
                "",
                .none,
                .some(
                    invocations.Pressed(
                        device: "laptop",
                        app: "so.tilo.mail",
                        instance: "m1",
                        resource: "",
                        at: .some(invocations.PressPoint(x: 902, y: 660)),
                        control: .some(invocations.PressRect(x: 858, y: 644, w: 88, h: 32)),
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .some(.outside),
                .none,
            ),
        ],
    )
}

/// A question a press on the shell's own surfaces asked: Quick settings' "Forget this network"
/// waits for Ada, and the question stands beside the button in the bar it was pressed at.
scenario "a press on the shell's own surfaces" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/shell-1",
                "Forget this network",
                invocations.Asker(device: .some(invocations.Named(id: "laptop", name: "Laptop"))),
                5,
                "",
                .none,
                [invocations.Fact(label: "Network", value: "Home")],
                [],
                false,
                "",
                .none,
                .some(
                    invocations.Pressed(
                        device: "laptop",
                        app: "so.tilo.shell",
                        instance: "screen",
                        resource: "",
                        at: .none,
                        control: .some(invocations.PressRect(x: 1100, y: 12, w: 120, h: 36)),
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .some(.undoable),
                .none,
            ),
        ],
    )
}

/// What waits for the person in the notification centre: an agent's question with choices, a
/// device's confirmation that takes away what Undo does not bring back, and a press made on
/// another computer, each under who asks and where, long names and all.
scenario "questions waiting" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/ask-1",
                "Answer",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                3,
                "Which calendar should the launch review go on?",
                .none,
                [],
                ["Team", "Launch reviews and retrospectives"],
                false,
                "",
                .none,
                .none,
                .some("studio/chat/launch"),
                invoker,
                [],
                [],
                .none,
                .none,
            ),
            waiting_record(
                "home",
                "invocations/forget-1",
                "Forget this device",
                invocations.Asker(
                    device: .some(invocations.Named(id: "phone", name: "Ada's phone")),
                ),
                2,
                "",
                .some("Ada's old ThinkPad X1 Carbon (6th generation)"),
                [],
                [],
                true,
                "",
                .none,
                .none,
                .none,
                invoker,
                [],
                [],
                .none,
                .none,
            ),
            waiting_record(
                "studio",
                "invocations/alarm-1",
                "Set alarm",
                invocations.Asker(
                    app: .some(
                        invocations.AskingApp(
                            app: "so.tilo.clocks",
                            title: "Clocks",
                            author: .some(invocations.Named(id: "mia", name: "Mia Clayton")),
                        ),
                    ),
                ),
                1,
                "",
                .some("Stand-up"),
                [invocations.Fact(label: "At", value: "09:30 every weekday")],
                [],
                false,
                "set",
                .some("alarms"),
                .some(
                    invocations.Pressed(
                        device: "desktop",
                        app: "so.tilo.clocks",
                        instance: "w9",
                        resource: "",
                    ),
                ),
                .none,
                invoker,
                [],
                [],
                .none,
                .none,
            ),
        ],
    )
}

/// A call that writes more than the record it names: Scout adds a mail account, signing in with
/// a password the workspace's vault keeps, so the person is told before they allow it that it
/// also writes to Passwords. Another call beside it writes only its own record, and says nothing
/// of what it writes.
scenario "a call that writes another record" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/mail-1",
                "Add mail account from vault",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                2,
                "",
                .some("Work mail"),
                [invocations.Fact(label: "Incoming server", value: "imap.work.example:993")],
                [],
                false,
                "add",
                .some("accounts"),
                .none,
                .none,
                invoker,
                [],
                [
                    invocations.DeclaredEffect(
                        app: "Passwords",
                        what: "Record where an entry was used",
                        app_id: "so.tilo.passwords",
                        kind: "passwords.workspace-vault",
                        verb: "keep-uses",
                    ),
                ],
                .none,
                .none,
            ),
            waiting_record(
                "studio",
                "invocations/alarm-3",
                "Set alarm",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                1,
                "",
                .some("Stand-up"),
                [invocations.Fact(label: "At", value: "09:30 every weekday")],
                [],
                false,
                "set",
                .some("alarms"),
                .none,
                .none,
                invoker,
                [],
                [],
                .none,
                .none,
            ),
        ],
    )
}

/// The same call with ten records written besides its own, each in a long name: what the card
/// reads as when an action declares a great deal.
scenario "a call that writes ten records" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/sweep-1",
                "Archive the quarter",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                2,
                "",
                .some("Studio"),
                [],
                [],
                false,
                "archive",
                .some("quarters"),
                .none,
                .none,
                invoker,
                [],
                [
                    invocations.DeclaredEffect(
                        app: "Passwords for the Clayton–Lovelace household",
                        what: "Record where an entry was used",
                        app_id: "so.tilo.passwords",
                        kind: "passwords.workspace-vault",
                        verb: "keep-uses",
                    ),
                    invocations.DeclaredEffect(
                        app: "The household's shared photo library",
                        what: "File the quarter's photographs under the year",
                        app_id: "so.tilo.photos",
                        kind: "photos.library",
                        verb: "file",
                    ),
                    invocations.DeclaredEffect(
                        app: "Notes shared with everyone in the studio",
                        what: "Record that the quarter was archived",
                        app_id: "so.tilo.notes",
                        kind: "notes.notebook",
                        verb: "record",
                    ),
                    invocations.DeclaredEffect(
                        app: "Calendar for the studio and the household",
                        what: "Close the quarter's past events",
                        app_id: "so.tilo.calendar",
                        kind: "calendar.calendar",
                        verb: "close",
                    ),
                    invocations.DeclaredEffect(
                        app: "Tasks of the studio's release programme",
                        what: "Mark every finished task of the quarter done",
                        app_id: "so.tilo.tasks",
                        kind: "tasks.tracker",
                        verb: "finish",
                    ),
                    invocations.DeclaredEffect(
                        app: "Mail of the household's two accounts",
                        what: "Move the quarter's read mail into the archive",
                        app_id: "so.tilo.mail",
                        kind: "mail.mailbox",
                        verb: "archive",
                    ),
                    invocations.DeclaredEffect(
                        app: "Chat, with every channel of the studio",
                        what: "Say in the release channel that the quarter is archived",
                        app_id: "so.tilo.chat",
                        kind: "chat.channels",
                        verb: "say",
                    ),
                    invocations.DeclaredEffect(
                        app: "Files of the shared workspace folder",
                        what: "Move the quarter's reports into the archive folder",
                        app_id: "so.tilo.file-explorer",
                        kind: "files.folder",
                        verb: "move",
                    ),
                    invocations.DeclaredEffect(
                        app: "The workspace's activity record",
                        what: "Write down what the archive moved",
                        app_id: "so.tilo.history",
                        kind: "history.activity",
                        verb: "record",
                    ),
                    invocations.DeclaredEffect(
                        app: "Contacts of the studio and the household",
                        what: "Note the addresses the archive wrote to",
                        app_id: "so.tilo.contacts",
                        kind: "contacts.book",
                        verb: "note",
                    ),
                ],
                .none,
                .none,
            ),
        ],
    )
}

/// An agent's call that waits for the person, whose form lets them change it before they
/// approve: Scout sets an alarm, and Ada moves it half an hour and names it.
scenario "a call to change before approving" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        [
            waiting_record(
                "studio",
                "invocations/alarm-2",
                "Set alarm",
                invocations.Asker(agent: .some(invocations.Named(id: "scout", name: "Scout"))),
                1,
                "",
                .some("Alarms"),
                [
                    invocations.Fact(label: "At", value: "07:00"),
                    invocations.Fact(label: "Label", value: "Wake up"),
                    invocations.Fact(label: "Weekdays only", value: "yes"),
                ],
                [],
                false,
                "set",
                .some("alarms"),
                .none,
                .none,
                invoker,
                [
                    invocations.FormField(
                        path: ["alarm", "at"],
                        label: "At",
                        value: invocations.FieldValue(text: .some("07:00")),
                        editable: true,
                        multiline: false,
                    ),
                    invocations.FormField(
                        path: ["alarm", "label"],
                        label: "Label",
                        value: invocations.FieldValue(text: .some("Wake up")),
                        editable: true,
                        multiline: false,
                    ),
                    invocations.FormField(
                        path: ["alarm", "weekdays"],
                        label: "Weekdays only",
                        value: invocations.FieldValue(on: .some(true)),
                        editable: true,
                        multiline: false,
                    ),
                ],
                [],
                .none,
                .none,
            ),
        ],
    )
}

/// A call that waits for the person `waiting_for`, as the workspace's invocations list it: its
/// asked record `record` of `asked_in`, the action `name`, who asks, since when, and what the
/// card shows of it. Always is offered where it names what it lets the asker do.
fn waiting_record(
    asked_in: Text,
    record: Text,
    name: Text,
    by: invocations.Asker,
    asked_at_ms: Int,
    words: Text,
    on: Option<Text>,
    facts: List<invocations.Fact>,
    choices: List<Text>,
    destructive: Bool,
    verb: Text,
    plural: Option<Text>,
    pressed: Option<invocations.Pressed>,
    conversation: Option<Text>,
    waiting_for: Actor,
    form: List<invocations.FormField>,
    effects: List<invocations.DeclaredEffect>,
    effect: Option<invocations.Effect>,
    files: Option<invocations.FilesAsked>,
) -> invocations.Invocation {
    let names = asked_in == "home"
    return invocations.Invocation(
        id: .some(record),
        by: invocations.By(name: "Ada Lovelace", kind: "person"),
        status: .waiting,
        started_ms: asked_at_ms,
        changes: 0,
        undone: 0,
        undoable: false,
        recorded: true,
        remembered: true,
        person: .some(waiting_for),
        asked: .some(
            invocations.Asked(
                record: invocations.AskedRecord(workspace: asked_in, record: record),
                workspace: asked_in,
                workspace_name: if names {
                    "The Clayton–Lovelace household and everything we keep together"
                } else { "Studio" },
                app: "",
                action: "",
                name: name,
                asked_at_ms: asked_at_ms,
                pressed: pressed,
                offers: if verb != "" and plural != .none and not destructive {
                    [.approve, .approve_and_grant, .decline]
                } else { [.approve, .decline] },
                by: by,
                words: words,
                on: on,
                facts: facts,
                effects: effects,
                destructive: destructive,
                choices: choices,
                verb: verb,
                plural: plural,
                conversation: conversation,
                takes: [],
                many: false,
                kind: "",
                effect: effect,
                form: form,
                files: files,
            ),
        ),
    )
}

/// What Ada opened lately, every app's: her own opens first, then what Mia opened in the
/// workspace, each resource once, under its app.
scenario "the recents" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "history"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    recents_of_an_afternoon(d)
}

/// The recents narrowed to one app, as its recents button opens them.
scenario "the recents of one app" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "history", history_app: "so.tilo.notes"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    recents_of_an_afternoon(d)
}

/// The recents after Clear: nothing listed until the next open.
scenario "the recents, cleared" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "history", history_app: "so.tilo.notes"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
}

/// Ada's opens of an afternoon and two of Mia's, newest first, as the session lists them.
action recents_of_an_afternoon(d: Layout) {
    d.recents.insert(
        LayoutRecent(
            key: "notes:quotes",
            resource: "tl:so.tilo.notes:quotes",
            title: "Quotes for the release notes",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            kind: "so.tilo.notes.Note",
            by: "Ada Lovelace",
            at: Time("2026-11-23T16:21:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "tasks:release",
            resource: "tl:so.tilo.lang.tasks:release",
            title: "Release 4.2",
            origin_app: "so.tilo.lang.tasks",
            app_title: "Tasks",
            kind: "so.tilo.lang.tasks.List",
            by: "Ada Lovelace",
            at: Time("2026-11-23T15:47:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "notes:minutes",
            resource: "tl:so.tilo.notes:minutes",
            title: "Minutes of the Tuesday design review, with every decision and who owns it",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            kind: "so.tilo.notes.Note",
            by: "Ada Lovelace",
            at: Time("2026-11-23T11:02:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "notes:garden",
            resource: "tl:so.tilo.notes:garden",
            title: "Garden plan",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            kind: "so.tilo.notes.Note",
            by: "Mia Clayton",
            at: Time("2026-11-23T16:05:00Z"),
            mine: false,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: "chat:launch",
            resource: "tl:so.tilo.lang.chat:launch",
            title: "Launch",
            origin_app: "so.tilo.lang.chat",
            app_title: "Chat",
            kind: "so.tilo.lang.chat.Conversation",
            by: "Mia Clayton",
            at: Time("2026-11-22T09:30:00Z"),
            mine: false,
        ),
    )
}

/// Two windows side by side for someone new to the shell: nothing learned yet, so the control
/// hints stand over everything the style draws, ready to teach moving a window by its bar.
scenario "two windows, nothing learned yet" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let left = a_strip(a, row, "Notes", 500)
    a_note_place(a, left, 0)
    let right = a_strip(a, row, "More notes", 500)
    a_note_place(a, right, 1)
    a.front = right
    stage(device.overlays, device.Overlays(here: "none"))
    stage(settings.control_hints, settings.ControlHints(learned: settings.Learned()))
    a
}

/// The same two windows for someone who turned control hints off: the hints' layer stands, and
/// shows nothing.
scenario "two windows, control hints off" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let left = a_strip(a, row, "Notes", 500)
    a_note_place(a, left, 0)
    let right = a_strip(a, row, "More notes", 500)
    a_note_place(a, right, 1)
    a.front = right
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        settings.control_hints,
        settings.ControlHints(learned: settings.Learned(enabled: false, known: ["move-window"])),
    )
    a
}

/// A window found in: the notebook's note in front with its own find expanded in the bar where
/// its search control stood, the second of five matches current, as the note's app answers. The
/// bar draws what it found and what its find offers, and every act goes back to the note.
scenario "a window found in" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                    resource: "notes:note-3",
                    bar_field: "find",
                ),
            ],
        ),
    )
}

/// A list found in: the tasks' project in front with its own find expanded in the bar where its
/// search control stood, twelve of the forty tasks it listed left, as the app answered. The bar
/// draws the count and the steps out, and every act goes back to the app that narrows the list.
scenario "a list found in" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-tasks",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-tasks",
            shows: "so.tilo.tasks",
            title: "Launch checklist",
            name: "Launch checklist — Tasks",
            shell: "so.tilo.shell",
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Launch checklist",
                    origin_app: "Tasks",
                    app_key: "so.tilo.tasks",
                    icon: "list-checks",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                    resource: "tasks:root",
                    bar_field: "find",
                ),
            ],
        ),
    )
}

/// The dock on the leading edge, as a person who works in a wide column sets it, magnifying the
/// item under the pointer as the dock's setting does.
scenario "the dock on the left" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    stage(device.windows, desktop_windows())
    let s = shell
    s.dock_edge = .left
    s.dock_fit = .floating
    s.dock_zoom = true
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    a_note_place(a, one, 0)
    a.front = one
}

/// The dock on the trailing edge, full width with the bar off: a Windows-like taskbar on a
/// person's second screen.
scenario "the dock on the right" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    stage(device.windows, desktop_windows())
    let s = shell
    s.dock_edge = .right
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    a_note_place(a, one, 0)
    a.front = one
}

/// A window found nothing: the note in front with its own find open on words it does not hold,
/// so the bar says there is nothing to step to.
scenario "a window found nothing" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                    resource: "notes:note-3",
                    bar_field: "find",
                ),
            ],
        ),
    )
}

/// A window replacing: the note in front with its find opened to replace, the second of five
/// matches current, and the replacement field holding the keyboard.
scenario "a window replacing" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    d.strips.insert(
        LayoutStrip(
            key: "s-notes",
            workspace: "studio",
            row: "r-drafts",
            width: 1000,
            active: "p1",
            placed: false,
            shell: "so.tilo.shell",
        ),
    )
    d.places.insert(
        LayoutPlace(
            key: "p1",
            strip: "s-notes",
            shows: "so.tilo.notes",
            title: "Release planning",
            name: "Release planning — Notes",
            shell: "so.tilo.shell",
        ),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "p1",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Drafts",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                    resource: "notes:note-3",
                    bar_field: "replace",
                ),
            ],
        ),
    )
}

/// Workspace settings' tabs, as the session names them.
fn staged_ws_tabs() -> List<device.TabLabel> {
    return [
        device.TabLabel(tab: .general, key: "general", label: "General", short: "General"),
        device.TabLabel(tab: .people, key: "people", label: "People", short: "People"),
        device.TabLabel(tab: .agents, key: "agents", label: "Agents", short: "Agents"),
        device.TabLabel(
            tab: .permissions,
            key: "permissions",
            label: "Privacy & Security",
            short: "Privacy",
        ),
        device.TabLabel(tab: .apps, key: "apps", label: "Apps & Files", short: "Apps"),
        device.TabLabel(tab: .emoji, key: "emoji", label: "Emoji", short: "Emoji"),
    ]
}

/// A question workspace settings ask before a change that cannot be taken back with a press.
fn staged_ws_decision(title: Text, confirm: Text) -> device.Decision {
    return device.Decision(
        title: title,
        description: "This cannot be undone.",
        keep: "Keep",
        review: "Review activity",
        confirm: confirm,
    )
}

/// Workspace settings of Studio as its owner Ada sees them, on `tab`: two people beside her, an
/// agent, a permission given, an app's choices and an emoji.
fn staged_ws(tab: device.Tab) -> device.WorkspaceSettings {
    return staged_ws_as(tab, "Owner", true, .none, .none)
}

/// Workspace settings of Studio on `tab` for someone whose role is `role`: whether they may
/// rename it, the servers keeping it, and the agent under review.
fn staged_ws_as(
    tab: device.Tab,
    role: Text,
    can_rename: Bool,
    servers: Option<device.Servers>,
    review: Option<device.AgentReview>,
) -> device.WorkspaceSettings {
    return device.WorkspaceSettings(
        open: true,
        title: "Workspace settings",
        name: "Studio",
        role: role,
        close: "Close",
        tabs: staged_ws_tabs(),
        tab: tab,
        general: device.General(
            identity: device.Group(
                title: "Workspace identity",
                description: "What everyone here sees it called.",
            ),
            name_label: "Workspace name",
            can_rename: can_rename,
            invite: device.Group(title: "Invite people", description: "A link brings someone in."),
            invite_label: "Create invite",
            can_invite: true,
            glance_title: "At a glance",
            stats: [device.Stat(label: "members", value: "3")],
            devices: device.Group(
                title: "Your devices",
                description: "Where this workspace shows.",
            ),
            device_rows: [
                device.WorkspaceDevice(
                    key: "aa11",
                    label: "This computer",
                    toggle: "Shown",
                    shown: true,
                ),
                device.WorkspaceDevice(
                    key: "bb22",
                    label: "Phone",
                    toggle: "Not shown",
                    shown: false,
                ),
            ],
            move_earlier: "Move earlier",
            move_later: "Move later",
            can_move_earlier: false,
            can_move_later: true,
            leave: device.Group(
                title: "Leave workspace",
                description: "It stays with the people in it.",
            ),
            leave_label: "Leave",
            leavable: true,
            delete: .some(
                device.Group(title: "Delete workspace", description: "Everything in it goes."),
            ),
            delete_label: "Delete",
            delete_decision: staged_ws_decision("Delete Studio?", "Delete workspace"),
            servers: servers,
        ),
        people: device.PeoplePane(
            count: "3 people",
            status: "Removing someone takes them out of every document here.",
            header: "People",
            you_tag: "You",
            remove: "Remove",
            people: [
                device.Member(
                    key: "ada",
                    name: "Ada Lovelace",
                    you: true,
                    role: "Owner",
                    offers: .nothing,
                ),
                device.Member(
                    key: "bo",
                    name: "Bo Lindqvist",
                    role: "Editor",
                    role_key: .some("editor"),
                    offers: .role_and_remove,
                    can_manage: true,
                ),
            ],
            roles: [
                device.RoleChoice(key: "viewer", label: "Viewer", allows: "Reads everything"),
                device.RoleChoice(key: "editor", label: "Editor", allows: "Changes documents"),
            ],
            role_editor: device.RoleEditor(
                manage: true,
                title: "Custom roles",
                create: "New role",
                name: "Role name",
                rename: "Rename",
                save: "Save",
                remove_decision: staged_ws_decision("Delete this role?", "Delete role"),
            ),
            empty: device.Empty(title: "Nobody else here", detail: "Invite someone."),
            remove_decision: staged_ws_decision("Remove Bo Lindqvist?", "Remove"),
            may_transfer: role == "Owner",
            transfer: "Hand over",
            transfer_decision: device.Decision(
                title: "Hand the workspace over?",
                description: "It becomes theirs: they decide who is in it, what each of them may do, and what you keep. This cannot be undone.",
                keep: "Keep it",
                confirm: "Hand it over",
            ),
        ),
        agents: device.AgentsPane(
            intro: device.Intro(
                title: "Agents",
                help: "What works here for you.",
                authority: "You manage",
            ),
            add: "New agent",
            create: "Create",
            cancel: "Cancel",
            name: "Agent name",
            model: "Model",
            model_default: "The workspace's default",
            manage: true,
            header: "Agents",
            agents: [
                device.WorkspaceAgent(
                    key: "analyst",
                    name: "Analyst",
                    status: "Added by you",
                    model: "Model: Sonnet from Anthropic",
                ),
            ],
            review: review,
            review_label: "Review access",
            retire_label: "Remove",
            empty: device.Empty(title: "No agents", detail: "Make one to work here."),
        ),
        permissions: device.Permissions(
            intro: device.Intro(
                title: "Privacy & Security",
                help: "Beyond each role.",
                authority: "You manage",
            ),
            manage: true,
            composer: device.Composer(
                header: "Give a permission",
                who: "Who",
                who_agent: "Which agent",
                subjects: [
                    device.Choice(key: "member:bo", label: "Bo Lindqvist"),
                    device.Choice(key: "agent:analyst", label: "Analyst"),
                ],
                nobody: "Nobody to give it to",
                what: "What it allows",
                permissions: [
                    device.Choice(key: "network", label: "Reach the network"),
                    device.Choice(key: "camera", label: "Use the camera"),
                ],
                how_long: "For how long",
                expiries: [
                    device.Choice(key: "always", label: "Until revoked"),
                    device.Choice(key: "until", label: "Until a time"),
                ],
                until_day: "Ends on",
                until_time: "At",
                grant: "Give",
            ),
            documents: .some(
                device.DocumentAccess(
                    title: "Document access",
                    documents: [
                        device.Document(
                            app: "so.tilo.notes",
                            document: "release-notes",
                            label: "Quotes for the release notes",
                            rules: [],
                        ),
                        device.Document(
                            app: "so.tilo.notes",
                            document: "trip",
                            label: "Trip",
                            rules: [],
                        ),
                    ],
                    recipients: [
                        device.Choice(key: "member:bo", label: "Bo Lindqvist"),
                        device.Choice(key: "everyone", label: "Everyone here"),
                    ],
                    levels: [
                        device.Choice(key: "inherit", label: "As their role says"),
                        device.Choice(key: "view", label: "Read"),
                        device.Choice(key: "no-access", label: "No access"),
                    ],
                    document_label: "Document",
                    access_label: "Access",
                    empty: "No documents here yet",
                ),
            ),
            sections: [
                device.Holders(
                    title: "People",
                    permissions: [
                        device.Permission(
                            key: "grant-2",
                            holder: "Bo Lindqvist",
                            detail: "Reach the network, given by you",
                            expiry: "Until revoked",
                        ),
                    ],
                ),
            ],
            revoke: "Revoke",
            empty: device.Empty(title: "Nothing given", detail: "Each role is all anyone has."),
            revoke_decision: staged_ws_decision("Revoke this permission?", "Revoke"),
        ),
        apps: device.AppsPane(
            intro: device.Intro(
                title: "Apps & Files",
                help: "What opens what.",
                authority: "You manage",
            ),
            header: "Kinds of files",
            workspace_choice: "Everyone here",
            your_choice: "You",
            rows: [
                device.AppRow(
                    resource: "ext:md",
                    label: "Markdown",
                    workspace: "Notes",
                    yours: "Writer",
                ),
            ],
            manage: true,
            empty: device.Empty(title: "Nothing opens here yet", detail: "Install an app."),
        ),
        emoji: device.EmojiPane(
            count: "1 emoji",
            help: "Everyone here can use them.",
            add: "Add emoji",
            can_add: true,
            notice: .some(
                device.Refusal(
                    title: "That picture was not added",
                    detail: .some("It is larger than an emoji keeps."),
                ),
            ),
            emoji: [
                device.Emoji(
                    name: "wave",
                    added_by: "Added by you",
                    remove: .some("Remove :wave:"),
                ),
            ],
            empty: device.Empty(title: "No emoji yet", detail: "Add a picture."),
        ),
    )
    // Only the workspace's owner hands it over.
}

/// Workspace settings over the shell, on the General tab.
scenario "workspace settings" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.general))
}

/// Workspace settings of a workspace this computer and another server keep, as its owner sees
/// them.
scenario "workspace settings, servers" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(
        device.workspace_settings,
        staged_ws_as(
            .general,
            "Owner",
            true,
            .some(
                device.Servers(
                    group: device.Group(
                        title: "Servers",
                        description: "What keeps the workspace when your devices sleep.",
                    ),
                    host_label: "Server address",
                    add_label: "Add",
                    remove_label: "Remove",
                    rows: [
                        device.WorkspaceServer(
                            key: "here",
                            label: "This computer",
                            here: true,
                            note: .some("Keeps it here"),
                        ),
                        device.WorkspaceServer(key: "relay.example", label: "relay.example"),
                    ],
                ),
            ),
            .none,
        ),
    )
}

/// Workspace settings as a viewer sees them: the name is the workspace's, not theirs to change.
scenario "workspace settings, as a viewer" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws_as(.general, "Viewer", false, .none, .none))
}

/// Workspace settings on the People tab.
scenario "workspace settings, people" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.people))
}

/// Workspace settings on the People tab, as a member who does not own the workspace.
scenario "workspace settings, people as a member" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws_as(.people, "Editor", false, .none, .none))
}

/// Workspace settings on the Agents tab.
scenario "workspace settings, agents" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.agents))
}

/// Workspace settings reviewing the agent Analyst: what it may do in Notes, its model and what it
/// may spend.
scenario "workspace settings, an agent's review" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(
        device.workspace_settings,
        staged_ws_as(
            .agents,
            "Owner",
            true,
            .none,
            .some(
                device.AgentReview(
                    agent: "analyst",
                    name: "Analyst",
                    status: "Added by you",
                    back: "Agents",
                    note: "In apps, outside effects ask you first or are denied.",
                    editable: true,
                    can_retire: true,
                    retire: "Remove",
                    reset: "Use defaults",
                    custom: "Set here",
                    apps: [
                        device.AccessApp(
                            icon: "notebook",
                            scope: "app:so.tilo.notes",
                            label: "Notes",
                            customised: true,
                            kinds: [
                                device.KindLine(
                                    kind: "change",
                                    label: "Changes",
                                    answer: "ask",
                                    choices: [
                                        device.AgentAnswer(key: "allow", label: "Allow"),
                                        device.AgentAnswer(key: "ask", label: "Ask first"),
                                        device.AgentAnswer(key: "deny", label: "Deny"),
                                    ],
                                ),
                                device.KindLine(
                                    kind: "outside",
                                    label: "Outside effects",
                                    answer: "deny",
                                    choices: [
                                        device.AgentAnswer(key: "ask", label: "Ask first"),
                                        device.AgentAnswer(key: "deny", label: "Deny"),
                                    ],
                                ),
                            ],
                        ),
                    ],
                    models: .some(
                        device.Models(
                            title: "Model",
                            summary: "Sonnet from Anthropic",
                            choices: [
                                device.ModelChoice(
                                    key: "local/sonnet",
                                    label: "Sonnet from Anthropic",
                                    in_use: true,
                                ),
                                device.ModelChoice(
                                    key: "local/haiku",
                                    label: "Haiku from Anthropic",
                                ),
                            ],
                            can_choose: true,
                        ),
                    ),
                    limit: .some(
                        device.Limit(
                            title: "Spend a day",
                            summary: "No limit",
                            today: "$0 today",
                            note: "What it may spend a day, across the workspace.",
                            placeholder: "Dollars",
                            set: "Set",
                            can_choose: true,
                        ),
                    ),
                    use_model: "Use",
                    in_use: "In use",
                    exceptions_title: "Always allowed",
                    stop: "Stop",
                ),
            ),
        ),
    )
}

/// Workspace settings on the Privacy & Security tab.
scenario "workspace settings, permissions" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.permissions))
}

/// Workspace settings on the Apps & Files tab.
scenario "workspace settings, apps" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.apps))
}

/// Workspace settings on the Emoji tab.
scenario "workspace settings, emoji" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.emoji))
}

/// The display sheet after the displays refused the layout chosen on it: the screen that went
/// away keeps its row, greyed, and the receiver that was streaming is still listed.
scenario "the display sheet, a layout refused" {
    stage(device.overlays, device.Overlays(here: "displays"))
    stage(
        device.display_sheet,
        device.DisplaySheet(
            open: true,
            layouts: [
                device.DisplayLayoutSurface(
                    key: "extend",
                    title: "Extend",
                    detail: "Studio display to the right of the laptop screen",
                    number: "1",
                    current: true,
                    enabled: true,
                    highlighted: true,
                ),
                device.DisplayLayoutSurface(
                    key: "mirror",
                    title: "Mirror",
                    detail: "Both screens show the same",
                    number: "2",
                    enabled: false,
                ),
                device.DisplayLayoutSurface(
                    key: "builtin-only",
                    title: "Laptop screen only",
                    detail: "The studio display turns off",
                    number: "3",
                    enabled: true,
                ),
            ],
            receivers: [
                device.DisplayReceiverSurface(
                    id: "living-room",
                    name: "Living room TV",
                    line: "Wireless",
                    link: "Connected",
                    button: "Disconnect",
                    chosen: true,
                ),
            ],
            discovery: device.DisplayDiscoverySurface(
                title: "Wireless displays",
                detail: "None found yet",
                retry: .some("Look again"),
            ),
            words: device.DisplaySheetWords(
                title: "Displays",
                description: "Where the desktop appears",
                heading: "Wireless displays",
                search_again: "Look again",
                share_audio: "Share audio",
                stream: "Stream",
                pin_label: "PIN",
                pin_placeholder: "The PIN the screen shows",
                pin_hint: "The screen shows a PIN to type here",
                protocols: "Miracast and AirPlay",
            ),
            status: "Couldn't apply this layout: the second display is gone",
        ),
    )
}

/// The shortcut guide over the desktop, as a person reading the keyboard sees it.
scenario "the shortcut guide" {
    stage(device.overlays, device.Overlays(here: "shortcut-guide"))
    stage(
        device.shortcut_guide,
        device.ShortcutGuide(
            open: true,
            modality: "keyboard",
            pairs: [
                device.GuidePair(
                    label: "Between workspaces",
                    previous: device.GuideShortcut(
                        action: "workspace-previous",
                        label: "The workspace before",
                        keys: ["Super", "PageUp"],
                    ),
                    next: device.GuideShortcut(
                        action: "workspace-next",
                        label: "The workspace after",
                        keys: ["Super", "PageDown"],
                    ),
                ),
                device.GuidePair(
                    label: "Between strips",
                    previous: device.GuideShortcut(
                        action: "strip-previous",
                        label: "The strip before",
                        keys: ["Super", "Left"],
                    ),
                    next: device.GuideShortcut(
                        action: "strip-next",
                        label: "The strip after",
                        keys: ["Super", "Right"],
                    ),
                    changed: true,
                ),
            ],
            groups: [
                device.GuideGroup(
                    title: "Windows",
                    rows: [
                        device.GuideRow(
                            label: "Close the window",
                            keys: [device.GuideKeys(keys: ["Super", "Q"])],
                        ),
                        device.GuideRow(
                            label: "Switch windows",
                            keys: [device.GuideKeys(keys: ["Alt", "Tab"])],
                        ),
                    ],
                ),
                device.GuideGroup(
                    title: "The shell",
                    rows: [
                        device.GuideRow(
                            label: "Search",
                            keys: [device.GuideKeys(keys: ["Super"])],
                        ),
                        device.GuideRow(
                            label: "Lock the screen",
                            keys: [
                                device.GuideKeys(keys: ["Super", "Escape"]),
                                device.GuideKeys(keys: ["Super", "L"], alternative: true),
                            ],
                        ),
                        device.GuideRow(label: "Take a screenshot", keys: []),
                    ],
                ),
            ],
            notes: ["Holding Super shows what the other keys reach."],
            touch: .some(
                device.GuideTouch(
                    intro: "On a touchscreen",
                    rows: [
                        device.GuideGesture(
                            label: "Back",
                            gesture: "Swipe in from the left edge",
                            fingers: 1,
                        ),
                        device.GuideGesture(
                            label: "Switch windows",
                            gesture: "Swipe up and hold",
                            fingers: 3,
                        ),
                    ],
                ),
            ),
            host: .some(
                device.GuideHost(
                    host: "the session",
                    keys: ["Super", "Q"],
                    note: "The desktop takes these keys before the app in front.",
                ),
            ),
            words: device.GuideWords(
                title: "Keyboard shortcuts",
                done: "Done",
                reopen: "Press Super and the slash key to see this again",
                cancel: "Cancel",
                navigation: "Move around",
                essentials: "Essentials",
                pointer: "Pointer",
                reset: "Reset",
                unassigned: "Not assigned",
                controller_intro: "On a controller",
            ),
        ),
    )
}

/// The shortcut guide for a controller in the person's hands.
scenario "the shortcut guide, a controller" {
    stage(device.overlays, device.Overlays(here: "shortcut-guide"))
    stage(
        device.shortcut_guide,
        device.ShortcutGuide(
            open: true,
            modality: "controller",
            buttons: [
                device.GuideButtons(
                    label: "Switch windows",
                    first: ["Bumper left"],
                    second: .some(["Bumper right"]),
                ),
                device.GuideButtons(label: "Quick settings", first: ["Guide"]),
                device.GuideButtons(
                    label: "Close the window",
                    first: ["B"],
                    second: .some(["X"]),
                ),
            ],
            words: device.GuideWords(
                title: "Controller",
                done: "Done",
                reopen: "Hold the guide button to see this again",
                cancel: "Cancel",
                navigation: "Move around",
                essentials: "Essentials",
                pointer: "Pointer",
                reset: "Reset",
                unassigned: "Not assigned",
                controller_intro: "What the buttons in your hands do",
            ),
        ),
    )
}

/// Inviting someone into the workspace in front: the part a link brings them in at, the link
/// made at it and the invitations that still work.
scenario "inviting someone" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "invite"))
    stage(
        device.invite_sheet,
        device.InviteSheet(
            open: true,
            may_invite: true,
            roles: [
                device.InviteRole(
                    key: "viewer",
                    label: "Viewer",
                    brings: "Reads what is shared with them",
                ),
                device.InviteRole(
                    key: "editor",
                    label: "Editor",
                    brings: "Writes and shares what they open",
                ),
                device.InviteRole(
                    key: "owner",
                    label: "Owner",
                    brings: "Runs the workspace with you",
                ),
            ],
            role: "editor",
            role_at: 1,
            brings: "Writes and shares what they open",
            asks_whose: true,
            people: [
                device.InvitePerson(key: "mia", name: "Mia Clayton"),
                device.InvitePerson(key: "sam", name: "Sam Okafor"),
            ],
            recipient: "mia",
            whose_at: 0,
            shown: .some(
                device.InviteLink(
                    invite: "i-3f2",
                    link: "tilo.sh/j/7c3f9a",
                    link_label: "Link",
                    lasts: "Works for seven days",
                    copy: "Copy link",
                    revoke: "Take the link back",
                    alt: "Let Mia scan a code instead",
                ),
            ),
            pending: [
                device.InvitePending(
                    key: "i-2a1",
                    title: "Link for anyone",
                    whose: "Anyone with the link",
                    lasts: "Expires tomorrow",
                    revoke: "Take back",
                ),
            ],
            words: device.InviteWords(
                title: "Invite people",
                description: "Bring someone into Studio",
                close: "Close",
                refusal: "Only the workspace's owners can invite people",
                role_label: "They join as",
                for_label: "For",
                anyone: "Anyone with the link",
                create: "Make a link",
                create_another: "Make another link",
                pending_title: "Invitations that still work",
            ),
        ),
    )
}

/// Joining a workspace: what the sites this computer knows list as public.
scenario "joining a workspace" {
    stage(device.overlays, device.Overlays(here: "workspace-directory"))
    stage(
        device.workspace_directory,
        device.WorkspaceDirectory(
            open: true,
            status: "ready",
            listings: [
                device.DirectoryListing(
                    key: "lobby",
                    name: "Lobby",
                    about: "The community workspace for the site",
                    host: "tilo.so",
                    tag: .some("Official"),
                    activity: "42 messages this week",
                    members: .some("1,208 people"),
                    joins_as: "Joins as Viewer",
                    more: .some("and 3 people you know"),
                    button: "Join",
                    button_named: "Join Lobby",
                    enabled: true,
                    primary: true,
                ),
                device.DirectoryListing(
                    key: "design",
                    name: "Design",
                    about: "People making things and showing them",
                    host: "relay.example",
                    activity: "8 messages this week",
                    members: .some("231 people"),
                    joins_as: "Joins as Viewer",
                    button: "Join",
                    button_named: "Join Design",
                    enabled: true,
                ),
                device.DirectoryListing(
                    key: "fieldwork",
                    name: "Fieldwork",
                    about: "Trip notes from the field",
                    host: "relay.example",
                    activity: "Last active yesterday",
                    joins_as: "Already yours",
                    button: "Open",
                    button_named: "Open Fieldwork",
                    opens: true,
                    enabled: true,
                ),
            ],
            words: device.DirectoryWords(
                title: "Join a workspace",
                search: "Search workspaces and sites",
                link_or_code: "Use a link or code",
                loading: "Looking for workspaces",
                failed_title: "Couldn't reach the sites this computer knows",
                try_again: "Try again",
                empty_title: "None found",
                empty: "The sites this computer knows list nothing yet",
                no_match_title: "Nothing matches \{query\}",
                no_match: "Try another name, or a site's address",
            ),
        ),
    )
}

/// A tablet's pad map, drawn where the tablet lies, while the person holds the button that shows
/// it.
scenario "a tablet's pad map" {
    stage(
        device.pad_map,
        device.PadMap(
            visible: true,
            name: "Intuos Pro M",
            hint: "Holding the ring button shows this map",
            drawn: true,
            controls: [
                device.PadMapControl(
                    name: "Dial",
                    cap: "Dial",
                    does: "Scrolls and zooms",
                    active: true,
                ),
                device.PadMapControl(name: "Ring button", cap: "Ring", does: "Shows the map"),
            ],
            top: [
                device.PadMapControl(name: "Key 1", cap: "K1", does: "Undo", active: true),
                device.PadMapControl(name: "Key 2", cap: "K2", does: "Redo"),
            ],
            left: [device.PadMapControl(name: "Touch ring", cap: "Ring", does: "Scrolls")],
            right: [device.PadMapControl(name: "Key 9", cap: "K9", does: "Save")],
            bottom: [device.PadMapControl(name: "Key 5", cap: "K5", does: "Switch window")],
            spoken: "A tablet's controls and what they do",
        ),
    )
}

/// The widgets the person keeps on the shell: what plays, who is here, today's date and what the
/// machine is doing, each in its quiet form where they left it.
scenario "the shell's widgets" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    d.people.insert(LayoutPerson(key: "sam", name: "Sam Okafor"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.time,
        device.Time(
            clock: "4:28 PM",
            year: 2026,
            month: 11,
            day: 29,
            weekday: 6,
            week_start: 1,
            month_name: "November",
            days_in_month: 30,
            first_weekday: 6,
            weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            weekday_names: [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ],
        ),
    )
    stage(device.live, playing_here_and_on_the_phone())
    stage(device.people, device.People(rows: people_rows(), me: me_here()))
    stage(
        device.processes,
        device.Processes(
            serving: true,
            sampled_ms: 1795500600000,
            interval_ms: 1500,
            machine: device.Machine(
                hostname: "ada-laptop",
                kernel: "6.17.1-200.fc43.x86_64",
                logical_cpus: 8,
                uptime_secs: 93784,
                cpu: device.Cpu(
                    total: 23.4,
                    history: [14.0, 16.5, 19.0, 18.2, 21.0, 25.4, 28.0, 26.2, 22.5, 20.0],
                ),
                memory: device.Memory(
                    total: 34359738368,
                    available: 20615843020,
                    history: [36.0, 36.5, 37.2, 38.0, 37.4],
                ),
                thermal: [device.Thermal(name: "cpu", celsius: 47.0)],
            ),
        ),
    )
    stage(
        settings.widgets,
        settings.Widgets(
            music: settings.WidgetPrefs(enabled: true, show: .always),
            team: settings.WidgetPrefs(enabled: true, show: .always),
            calendar: settings.WidgetPrefs(enabled: true, show: .always),
            system_monitor: settings.WidgetPrefs(enabled: true, show: .always),
            people_overlay: settings.PeopleOverlayPrefs(pinned: false, edge: .right),
        ),
    )
}

/// A display change waiting for the person: keep it, put the previous layout back, or keep it and
/// stop asking about the tool that made it.
scenario "a display change to keep" {
    stage(
        device.display_confirm,
        device.DisplayConfirm(
            open: true,
            title: "Keep this display layout?",
            status: "Putting the previous layout back in 14 seconds",
            description: "The tool gnome-randr changed the screens. Keep the change, or the previous layout comes back.",
            keep: "Keep",
            revert: "Put it back",
            trust: .some("Keep it and stop asking about gnome-randr"),
        ),
    )
}

/// The dictation card asking to listen once, for the field the person was in.
scenario "the dictation card" {
    stage(device.overlays, device.Overlays(here: "dictation"))
    stage(
        device.dictation_card,
        device.DictationCard(
            open: true,
            session: 4,
            stage: "asking",
            title: "Let Tilo listen?",
            state: .some("Waiting for your answer"),
            body: "The microphone listens once, for the field you were in. Nothing is heard before you allow it.",
            caption: .some("Tilo says the words as it hears them, then stops."),
            primary: .some(device.DictationAnswerSurface(answer: "allow", label: "Allow once")),
            secondary: .some(device.DictationAnswerSurface(answer: "deny", label: "Not now")),
            escape: "cancel",
        ),
    )
}

/// Logging out while two apps hold work that is not saved.
scenario "logging out, apps holding unsaved work" {
    stage(device.overlays, device.Overlays(here: "power-hold"))
    stage(
        device.power_hold,
        device.PowerHold(
            open: true,
            title: "Log out?",
            body: "Notes: 2 notes are not saved, Writer: an article is not saved. Logging out closes them.",
            carry: "Log out anyway",
            cancel: "Stay",
        ),
    )
}

/// A window whose app ended, in its place: what happened, what the app said, and the two ways
/// out.
scenario "a window whose app ended" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Notes", 1000)
    let place = a_foreign_place(a, one, 1, "Notes")
    a.front = one
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: place,
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Notes",
                    workspace: "Main",
                    recency: 1,
                    focused: true,
                    preview: "none",
                    ended: device.Ended(
                        what: "Notes ended",
                        why: "It ran out of memory while opening a large notebook",
                        said: "Could not open Release planning: not enough memory",
                        details: "notes 0.1.0\nthread 'main' panicked at src/notebook.rs:412",
                        retry: .some("Open it again"),
                        missing: false,
                    ),
                ),
            ],
        ),
    )
}

/// A call live on the shell, open as its card: what it is, where it is along, and its controls.
scenario "a call live in a card" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.live,
        device.Live(
            rows: [
                device.LiveItem(
                    key: "call-1",
                    kind: "call",
                    source: "Chat",
                    app: "so.tilo.chat",
                    title: "Design huddle",
                    subtitle: "Mia Clayton and 3 others",
                    icon: "phone",
                    here: true,
                    playing: true,
                    card: true,
                    expanded: true,
                    progress: .some(0.4),
                    elapsed: "12:04",
                    remaining: "—",
                    controls: [
                        device.LiveControl(
                            id: "mute",
                            label: "Mute",
                            icon: "mic",
                            transport: "mute",
                        ),
                        device.LiveControl(
                            id: "leave",
                            label: "Leave",
                            icon: "phone_off",
                            transport: "leave",
                            ends: true,
                        ),
                    ],
                ),
            ],
        ),
    )
}

/// A window that just left the layout, playing its departure where it stood.
scenario "a window leaving" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Drafts", 1000)
    a_note_place(a, one, 0)
    if let leaving = a.strips.find(s -> s.key == one) {
        leaving.leaving = true
    }
    a.front = one
    a
}

/// The strips list open at the shell's leading edge, as the strip switcher asks for it.
scenario "the strips list" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(device.overlays, device.Overlays(here: "none", strips_open: true))
    let row = a_workspace(a, "Main")
    let here = a_strip(a, row, "Drafts", 667)
    a_note_place(a, here, 0)
    let there = a_strip(a, row, "Money", 500)
    a_note_place(a, there, 1)
    a.front = here
    a
}
