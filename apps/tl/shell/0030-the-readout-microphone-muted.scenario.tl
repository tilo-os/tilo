/// The hardware keys' readout: the microphone muted, said in words.
scenario "the readout, microphone muted" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.osd,
        device.Osd(
            visible: true,
            kind: "microphone",
            on: false,
            name: "Microphone",
            icon: "mic-off",
            tone: "warn",
            dim: false,
            label: "Microphone muted",
            spoken: "Microphone muted",
        ),
    )
}
