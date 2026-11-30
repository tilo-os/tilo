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
