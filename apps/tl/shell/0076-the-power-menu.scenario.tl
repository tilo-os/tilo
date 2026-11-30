/// The power menu, under the bar's trailing end: everything this session may do to itself and
/// this computer.
scenario "the power menu" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "power"))
    stage(
        device.power_menu,
        device.PowerMenu(
            open: true,
            offers: ["lock", "log-out", "switch-user", "suspend", "restart", "shut-down"],
        ),
    )
}
