/// A notice whose sender asked for no preview, read whole: the page says that the preview is
/// hidden and none of the words it was sent with.
scenario "the notification centre, reading a notice it may not preview" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    stage(device.overlays, device.Overlays(here: "centre"))
    stage(
        device.notifications,
        device.Notifications(
            notices: [
                device.Notice(
                    number: 1,
                    title: "Message from Mia",
                    body: "The launch date is the 14th.",
                    from: "Chat",
                    kind: "info",
                    seen: false,
                    preview: false,
                ),
            ],
            reading: 1,
        ),
    )
}
