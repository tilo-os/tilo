/// The hardware keys' readout: the volume key answered with the level it set.
scenario "the readout, volume" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(
        device.osd,
        device.Osd(
            visible: true,
            kind: "volume",
            level: 0.65,
            filled: 0.65,
            on: true,
            name: "Studio headphones",
            icon: "headphones",
            tone: "lit",
            dim: false,
            label: "Studio headphones",
            value: "65%",
            value_widest: "100%",
            spoken: "Studio headphones, 65%",
        ),
    )
}
