/// Workspace settings on the People tab.
scenario "workspace settings, people" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.people))
}
