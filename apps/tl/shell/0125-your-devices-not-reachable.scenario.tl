/// A page of the person's own desktop on another member's computer, while none of their own
/// devices answers.
scenario "your devices not reachable" {
    let d = root Layout
    d.person = "Bo Rivera"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "unreachable"))
}
