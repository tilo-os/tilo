/// The centre just after Clear all, while the cleared notices can still come back: the Undo band
/// under the empty list.
scenario "the notification centre, cleared" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(device.notifications, device.Notifications(notices: [], undo: true))
}
