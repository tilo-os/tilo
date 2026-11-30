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
