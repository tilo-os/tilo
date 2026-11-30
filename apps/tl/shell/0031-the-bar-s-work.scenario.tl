/// The bar with a timer running: its activity pill, the capture indicator, a tray item counting
/// its app's unread notices, and an agent at work.
scenario "the bar's work" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.tray,
        device.Tray(
            items: [
                device.TrayItem(
                    key: "chat",
                    title: "Chat",
                    menu: false,
                    badge: 3,
                    attention: false,
                ),
            ],
        ),
    )
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "a1",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Reading mail",
                    unseen: 2,
                ),
            ],
        ),
    )
    stage(
        device.sound,
        device.Sound(
            volume: 0.5,
            uses: [
                device.Use(
                    client_id: 7,
                    pid: 4242,
                    app_id: "so.tilo.meet",
                    label: "Meet",
                    binary: "meet",
                    kind: .camera,
                ),
            ],
        ),
    )
}
