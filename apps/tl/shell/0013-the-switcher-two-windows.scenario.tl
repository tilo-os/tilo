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
