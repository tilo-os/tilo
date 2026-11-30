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
