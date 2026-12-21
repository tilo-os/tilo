/// All windows are closed. Only Ada's own recent work belongs on the start panel.
scenario "returning to an empty workspace" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    stage(device.windows, device.Windows(all: []))
    if let note = notes.notebook.notes.first() {
        d.recents.insert(
            LayoutRecent(
                key: note.id(),
                resource: note.id(),
                title: note.title,
                origin_app: "so.tilo.notes",
                app_title: "Notes",
                by: d.person,
                at: Time("2026-11-23T16:25:00Z"),
                mine: true,
            ),
        )
    }
    d.recents.insert(
        LayoutRecent(
            key: tasks.tasks.id(),
            resource: tasks.tasks.id(),
            title: "Release planning",
            origin_app: "so.tilo.tasks",
            app_title: "Tasks",
            by: d.person,
            at: Time("2026-11-23T15:43:00Z"),
            mine: true,
        ),
    )
    d.recents.insert(
        LayoutRecent(
            key: notes.notebook.id(),
            resource: notes.notebook.id(),
            title: "Another member's notebook",
            origin_app: "so.tilo.notes",
            app_title: "Notes",
            by: "Grace",
            at: Time("2026-11-23T16:28:00Z"),
            mine: false,
        ),
    )
    recents_of_an_afternoon(d)
}
