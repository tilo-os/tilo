/// The recents narrowed to one app, as its recents button opens them.
scenario "the recents of one app" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "history", history_app: "so.tilo.notes"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    recents_of_an_afternoon(d)
}
