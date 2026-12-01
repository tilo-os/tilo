/// The hardware keys' readout naming a long output: the pill keeps its room at every size, its
/// label elided inside it rather than running past the screen's gutters.
scenario "the readout, a long name" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.time, device.Time(clock: "2:04 PM"))
    stage(
        device.osd,
        device.Osd(
            visible: true,
            kind: "volume",
            level: 0.45,
            filled: 0.45,
            on: true,
            name: "Studio monitoring output over there on the shelf beside the desk",
            icon: "headphones",
            tone: "lit",
            dim: false,
            label: "Studio monitoring output over there on the shelf beside the desk",
            value: "45%",
            value_widest: "100%",
            spoken: "Studio monitoring output over there on the shelf beside the desk, 45%",
        ),
    )
}
