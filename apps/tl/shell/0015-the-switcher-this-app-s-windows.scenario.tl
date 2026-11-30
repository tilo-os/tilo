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
