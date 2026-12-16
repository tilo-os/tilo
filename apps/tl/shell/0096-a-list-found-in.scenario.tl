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
                    resource: "tl:so.tilo.tasks:root",
                    find: .some(device.Find(acts_on: "query")),
                    bar_field: "find",
                ),
            ],
        ),
    )
}
