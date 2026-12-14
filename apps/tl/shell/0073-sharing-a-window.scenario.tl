/// A window shared with the workspace: the eye in its bar says a member watches it, and the bar
/// says how many of this device's windows go out.
scenario "sharing a window" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let strip = a_strip(a, row, "Notes", 667)
    a_note_place(a, strip, 0)
    a.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w-shared",
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Notes",
                    strip_key: "s-r-Main-Notes",
                    workspace: "Main",
                    workspace_key: "w-Main",
                    place: 1,
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    stage(
        device.shares,
        device.Shares(
            sharing: [
                device.SharedWindow(
                    tab: "w-shared",
                    app_id: "so.tilo.notes",
                    workspace: "w-Main",
                    input_allowed: false,
                    streaming: true,
                    waiting_for: "",
                    viewers: [device.ShareViewer(peer: "1", can_control: false)],
                ),
            ],
            watching: [],
        ),
    )
    a
}
