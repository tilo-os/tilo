/// The launcher an empty query shows: the applications installed here, recent windows and the
/// shell's surfaces.
/// An empty shell: a workspace with no window in it, and the start cards a person meets there.
scenario "an empty shell's start cards" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    stage(device.windows, device.Windows(all: []))
}
