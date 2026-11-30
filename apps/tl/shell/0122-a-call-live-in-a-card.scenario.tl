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
