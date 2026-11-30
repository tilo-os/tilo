/// A person's card: what they are doing, where they are, and the actions their card offers.
scenario "a person's card" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "people"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.people, device.People(rows: people_rows(), me: me_here(), showing: "mia"))
}
