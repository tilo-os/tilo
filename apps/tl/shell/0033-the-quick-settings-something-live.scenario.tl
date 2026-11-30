/// The quick settings with what is live at their head: the video on the phone, named by where it
/// plays, and the music here with its controls.
scenario "the quick settings, something live" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "quick-settings"))
    stage(device.live, playing_here_and_on_the_phone())
}
