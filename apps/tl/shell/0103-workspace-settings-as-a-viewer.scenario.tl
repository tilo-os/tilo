/// Workspace settings as a viewer sees them: the name is the workspace's, not theirs to change.
scenario "workspace settings, as a viewer" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws_as(.general, "Viewer", false, .none, .none))
}
