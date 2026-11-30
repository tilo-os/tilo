/// Workspace settings on the Privacy & Security tab.
scenario "workspace settings, permissions" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.permissions))
}
