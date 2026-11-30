/// Workspace settings on the People tab, as a member who does not own the workspace.
scenario "workspace settings, people as a member" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(device.workspace_settings, staged_ws_as(.people, "Editor", false, .none, .none))
}
