/// A tablet's pad map, drawn where the tablet lies, while the person holds the button that shows
/// it.
scenario "a tablet's pad map" {
    stage(
        device.pad_map,
        device.PadMap(
            visible: true,
            name: "Intuos Pro M",
            hint: "Holding the ring button shows this map",
            drawn: true,
            controls: [
                device.PadMapControl(
                    name: "Dial",
                    cap: "Dial",
                    does: "Scrolls and zooms",
                    active: true,
                ),
                device.PadMapControl(name: "Ring button", cap: "Ring", does: "Shows the map"),
            ],
            top: [
                device.PadMapControl(name: "Key 1", cap: "K1", does: "Undo", active: true),
                device.PadMapControl(name: "Key 2", cap: "K2", does: "Redo"),
            ],
            left: [device.PadMapControl(name: "Touch ring", cap: "Ring", does: "Scrolls")],
            right: [device.PadMapControl(name: "Key 9", cap: "K9", does: "Save")],
            bottom: [device.PadMapControl(name: "Key 5", cap: "K5", does: "Switch window")],
            spoken: "A tablet's controls and what they do",
        ),
    )
}
