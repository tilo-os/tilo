/// Workspace settings on the Agents tab.
scenario "workspace settings, agents" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws(.agents))
}
