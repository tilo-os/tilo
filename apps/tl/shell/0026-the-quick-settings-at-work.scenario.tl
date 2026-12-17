/// The quick settings on a laptop at work: a song playing, the sound and its microphone, the
/// networks and the Bluetooth devices in reach, a VPN profile, the night light, the power mode and
/// the charge.
scenario "the quick settings, at work" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "quick-settings"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(
        device.battery,
        device.Battery(present: true, percentage: 76, state: "discharging", on_battery: true),
    )
    stage(
        device.quick_settings,
        device.QuickSettings(controls: ["wifi", "bluetooth", "night_light"]),
    )
    stage(device.power, device.Power(modes: [.saver, .balanced, .performance], mode: .balanced))
    stage(device.night_light, device.NightLight(on: false))
    stage(
        device.vpn,
        device.Vpn(
            profiles: [
                device.VpnProfile(name: "Work", id: "work", kind: "wireguard", connected: true),
            ],
        ),
    )
    stage(
        device.sound,
        device.Sound(
            volume: 0.62,
            muted: false,
            input_volume: 0.8,
            input_muted: false,
            outputs: [
                device.Device(
                    node: 1,
                    name: "alsa_output.pci",
                    label: "Studio headphones",
                    chosen: true,
                    channels: 2,
                ),
            ],
            inputs: [
                device.Device(
                    node: 2,
                    name: "alsa_input.usb",
                    label: "USB microphone",
                    chosen: true,
                    channels: 1,
                ),
            ],
            uses: [
                device.Use(
                    client_id: 7,
                    pid: 4242,
                    app_id: "so.tilo.meet",
                    label: "Meet",
                    binary: "meet",
                    kind: .microphone,
                ),
            ],
        ),
    )
    stage(
        device.network,
        device.Network(
            airplane_mode: false,
            wifi: device.Wifi(
                available: true,
                on: true,
                networks: [
                    device.WifiNetwork(
                        name: "Studio",
                        signal: 4,
                        secure: true,
                        known: true,
                        connected: true,
                    ),
                    device.WifiNetwork(
                        name: "Cafe",
                        signal: 2,
                        secure: false,
                        known: false,
                        connected: false,
                    ),
                ],
            ),
        ),
    )
    stage(
        device.bluetooth,
        device.Bluetooth(
            available: true,
            on: true,
            accessories: [
                device.Accessory(
                    name: "Sony WH-1000XM5",
                    address: "AC:80:0A:11:22:33",
                    battery: 82,
                    connected: true,
                ),
            ],
            nearby: [device.Nearby(name: "Keyboard", address: "AA:BB:CC:DD:EE:FF", signal: -54)],
        ),
    )
}
