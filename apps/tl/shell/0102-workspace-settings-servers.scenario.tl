/// Workspace settings of Studio, with the servers keeping it in view: this computer, a server
/// that keeps a copy, and one a removal waits on. The rest of the General tab stands empty, so
/// the servers are what a person reads there.
scenario "workspace settings, servers" {
    stage(device.overlays, device.Overlays(here: "workspace-settings"))
    stage(
        device.workspace_settings,
        device.WorkspaceSettings(
            open: true,
            title: "Workspace settings",
            name: "Studio",
            role: "Owner",
            close: "Close",
            tabs: staged_ws_tabs(),
            tab: .general,
            general: device.General(
                identity: device.Group(title: ""),
                invite: device.Group(title: ""),
                glance_title: "",
                devices: device.Group(title: ""),
                servers: .some(
                    device.Servers(
                        group: device.Group(
                            title: "Servers",
                            description: "What keeps the workspace when your devices sleep.",
                        ),
                        host_label: "Server address",
                        add_label: "Add",
                        remove_label: "Delete",
                        remove_now_label: "Delete now",
                        remove_now_note: "Takes it out without waiting. What only it keeps is lost.",
                        refused: .none,
                        rows: [
                            device.WorkspaceServer(
                                key: "here",
                                label: "This computer",
                                here: true,
                                note: .some("This server"),
                                removing: false,
                            ),
                            device.WorkspaceServer(
                                key: "relay.example",
                                label: "relay.example",
                                here: false,
                                note: .some("Connected"),
                                removing: false,
                            ),
                            device.WorkspaceServer(
                                key: "parting.example",
                                label: "parting.example",
                                here: false,
                                note: .some(
                                    "Waiting for parting.example to hand on what it keeps",
                                ),
                                removing: true,
                            ),
                        ],
                    ),
                ),
                leave: device.Group(title: ""),
                delete: .none,
                delete_decision: staged_ws_decision("Delete Studio?", "Delete workspace"),
            ),
        ),
    )
}
