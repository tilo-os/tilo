/// The hardware keys' readout while the person types along the foot of the screen: the pill
/// stands at the top edge instead, the same inset below it, so it covers no line being typed.
scenario "the readout, typing at the foot" {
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
            icon: "volume-2",
            tone: "lit",
            dim: false,
            placement: "top",
            label: "Volume",
            value: "45%",
            value_widest: "100%",
            spoken: "Volume, 45%",
        ),
    )
}
