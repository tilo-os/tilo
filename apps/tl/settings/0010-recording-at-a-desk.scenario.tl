/// Levels, routing and microphone activity on the Sound page during a call.
scenario "recording at a desk" {
    stage(
        device.sound,
        device.Sound(
            volume: 1.0,
            muted: false,
            input_volume: 0.08,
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
    let s = root Settings
    s.pane = "sound"
}
