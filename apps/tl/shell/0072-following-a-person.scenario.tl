/// Following someone: the bar says whose view it is, with the way to stop, and their face on the
/// roster says this person follows them.
scenario "following a person" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(
        device.people,
        device.People(rows: people_rows(), me: me_here(), following: "mia", waved: "Mia Clayton"),
    )
}
