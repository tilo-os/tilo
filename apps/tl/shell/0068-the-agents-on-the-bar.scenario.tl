/// The default shell with the agents on the bar: the person showed the Agents part, and the
/// two agents working for them stand there, each a chip that opens its menu.
scenario "the agents on the bar" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.agents,
        device.Agents(
            sessions: [
                device.Agent(
                    key: "fieldwork",
                    name: "Fieldwork",
                    state: "running",
                    doing: "Sorting the inbox",
                    mark: "3 threads filed",
                    unseen: 3,
                ),
                device.Agent(
                    key: "claude",
                    name: "Claude",
                    state: "done",
                    doing: "Tidied the launch notes",
                ),
            ],
        ),
    )
    let s = shell
    if let part = s.bar_parts.find(p -> p.kind == BarPartKind.agent) { show_part(s, part, true) }
}
