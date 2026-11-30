/// Workspace settings over the shell, on the General tab.
scenario "workspace settings" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.general))
}
