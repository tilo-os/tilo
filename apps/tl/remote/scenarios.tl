// What the screenshots and the layout check stand on: a device of the person's, opened on its
// page as the device's own view draws it, over the readings that say what it does for them.
scenario "a device of yours" {
    stage(
        device.devices,
        device.Devices(
            devices: [
                device.PersonalDeviceView(
                    id: "0202020202020202020202020202020202020202020202020202020202020202",
                    label: "Ada's desktop",
                    online: true,
                    nearby: true,
                    local: false,
                    display: true,
                    wakeable: true,
                    audio_output: false,
                    displays: [],
                    seen_ms: 1760003000000,
                    storage: [],
                ),
            ],
            access: [
                device.AccessKey(
                    id: "0202020202020202020202020202020202020202020202020202020202020202",
                    label: "Ada's desktop",
                    kind: .device,
                    agent: "",
                    current: false,
                    revoked: false,
                    online: true,
                    nearby: true,
                    fingerprint: "11 22 33 44 55 66",
                    issued_ms: .some(1760000000000),
                    expires_ms: .none,
                    last_active_ms: .some(1760003000000),
                    workspace: "",
                    runs_work: true,
                    offers_compute: true,
                    keeps: ["Studio"],
                ),
            ],
            playing: .none,
            chosen: .none,
            sounds: [],
            routes: [],
            asks: [],
            signed_in: true,
            workspaces: [device.DeviceWorkspace(key: "w1", name: "Studio")],
            workspace: "w1",
            picked: true,
            waiting: false,
            held_back: "",
            refused: "",
            connection: .none,
            remote: [],
        ),
    )
    remote.connections.insert(
        Connection(
            name: "Ada's desktop",
            host: "0202020202020202020202020202020202020202020202020202020202020202",
            user: "",
            kind: .tilo,
            auth: .device_identity,
            group: "",
        ),
    )
}
