/// The quick settings over the shell, on a computer that publishes no sound, display or
/// battery: the tiles stand, and the sliders and the battery line wait for what is there.
scenario "the quick settings" {
    let d = root Layout
    stage(device.overlays, device.Overlays(here: "quick-settings"))
}
