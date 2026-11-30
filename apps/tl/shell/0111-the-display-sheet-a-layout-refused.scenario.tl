/// The display sheet after the displays refused the layout chosen on it: the screen that went
/// away keeps its row, greyed, and the receiver that was streaming is still listed.
scenario "the display sheet, a layout refused" {
    stage(device.overlays, device.Overlays(here: "displays"))
    stage(
        device.display_sheet,
        device.DisplaySheet(
            open: true,
            layouts: [
                device.DisplayLayoutSurface(
                    key: "extend",
                    title: "Extend",
                    detail: "Studio display to the right of the laptop screen",
                    number: "1",
                    current: true,
                    enabled: true,
                    highlighted: true,
                ),
                device.DisplayLayoutSurface(
                    key: "mirror",
                    title: "Mirror",
                    detail: "Both screens show the same",
                    number: "2",
                    enabled: false,
                ),
                device.DisplayLayoutSurface(
                    key: "builtin-only",
                    title: "Laptop screen only",
                    detail: "The studio display turns off",
                    number: "3",
                    enabled: true,
                ),
            ],
            receivers: [
                device.DisplayReceiverSurface(
                    id: "living-room",
                    name: "Living room TV",
                    line: "Wireless",
                    link: "Connected",
                    button: "Disconnect",
                    chosen: true,
                ),
            ],
            discovery: device.DisplayDiscoverySurface(
                title: "Wireless displays",
                detail: "None found yet",
                retry: .some("Look again"),
            ),
            words: device.DisplaySheetWords(
                title: "Displays",
                description: "Where the desktop appears",
                heading: "Wireless displays",
                search_again: "Look again",
                share_audio: "Share audio",
                stream: "Stream",
                pin_label: "PIN",
                pin_placeholder: "The PIN the screen shows",
                pin_hint: "The screen shows a PIN to type here",
                protocols: "Miracast and AirPlay",
            ),
            status: "Couldn't apply this layout: the second display is gone",
        ),
    )
}
