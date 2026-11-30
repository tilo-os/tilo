/// What Ada opened lately, every app's: her own opens first, then what Mia opened in the
/// workspace, each resource once, under its app.
scenario "the recents" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "history"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    recents_of_an_afternoon(d)
}
