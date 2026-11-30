/// Workspace settings of a workspace this computer and another server keep, as its owner sees
/// them.
scenario "workspace settings, servers" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(
        device.workspace_settings,
        staged_ws_as(
            .general,
            "Owner",
            true,
            .some(
                device.Servers(
                    group: device.Group(
                        title: "Servers",
                        description: "What keeps the workspace when your devices sleep.",
                    ),
                    host_label: "Server address",
                    add_label: "Add",
                    remove_label: "Delete",
                    rows: [
                        device.WorkspaceServer(
                            key: "here",
                            label: "This computer",
                            here: true,
                            note: .some("Keeps it here"),
                        ),
                        device.WorkspaceServer(key: "relay.example", label: "relay.example"),
                    ],
                ),
            ),
            .none,
        ),
    )
}
