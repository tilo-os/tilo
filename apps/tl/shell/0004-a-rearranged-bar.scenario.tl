/// The bar with its parts rearranged: the clock first, then the menu, and the tasks after the
/// status.
scenario "a rearranged bar" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    let s = shell
    if let clock = s.bar_parts.find(p -> p.kind == BarPartKind.clock) {
        s.bar_parts.move(clock, to: 0)
    }
    s.tuned = true
    s.based_on = .tilo
}
