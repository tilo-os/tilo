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
