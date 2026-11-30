/// Workspace settings on the Apps & Files tab.
scenario "workspace settings, apps" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.apps))
}
