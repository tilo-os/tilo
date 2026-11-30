/// The workspaces with nothing else hosting them: this computer runs them itself, and no agent
/// acts as the person, so both sections under their Tilo say what that means.
scenario "the workspaces, with nothing hosting them" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "9:12 AM"))
    stage(device.overlays, device.Overlays(here: "workspaces"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    stage(device.yours, device.Yours(elsewhere: [], hosts: []))
    stage(device.devices, device.Devices(signed_in: true, access: []))
}
