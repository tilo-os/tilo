/// The recents after Clear: nothing listed until the next open.
scenario "the recents, cleared" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "history", history_app: "so.tilo.notes"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
}
