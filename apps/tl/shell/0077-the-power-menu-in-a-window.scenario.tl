/// The power menu in a session that runs in another desktop's window: it owns no machine, so it
/// offers what stays in the session, and shutting down ends only it.
scenario "the power menu in a window" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "power"))
    stage(device.power_menu, device.PowerMenu(open: true, offers: ["lock", "log-out", "shut-down"]))
}
