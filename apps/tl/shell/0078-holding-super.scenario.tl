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
