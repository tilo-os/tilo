/// After picking a workspace, ready apps and one still installing share a column.
scenario "apps on the phone" {
    stage(
        device.devices,
        device.Devices(
            signed_in: true,
            picked: true,
            workspace: "studio",
            workspaces: [device.DeviceWorkspace(key: "studio", name: "Studio")],
        ),
    )
    stage(
        device.apps,
        device.Apps(
            installed: installed_apps()
                + [
                    device.App(
                        key: "so.tilo.music",
                        name: "Music",
                        icon: "music",
                        pending: "Installing…",
                    ),
                ],
        ),
    )
}
