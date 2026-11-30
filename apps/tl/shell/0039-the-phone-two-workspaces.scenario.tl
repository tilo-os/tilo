/// The phone's shell with the person signed in, and two workspaces to choose from: picking one
/// shows that workspace's apps, each opening as it does in the launcher.
scenario "the phone, two workspaces" {
    stage(
        device.devices,
        device.Devices(
            signed_in: true,
            workspaces: [
                device.DeviceWorkspace(key: "studio", name: "Studio"),
                device.DeviceWorkspace(key: "home", name: "Home"),
            ],
        ),
    )
    stage(device.apps, device.Apps(installed: installed_apps()))
}
