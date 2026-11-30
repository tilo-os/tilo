/// Workspace settings on the Emoji tab.
scenario "workspace settings, emoji" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.emoji))
}
