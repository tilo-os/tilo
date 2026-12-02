/// A window alone in the shell whose app's last save the workspace refused: its bar says why in
/// the workspace's own long words, with Try again, beside the app's own controls. The words take
/// the room the bar has and no more; the window keeps the strip's width, and what it shows keeps
/// its place.
scenario "a window whose save was refused" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    let place = a_note_place(a, one, 0)
    a.front = one
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: place,
                    title: "Release planning",
                    origin_app: "Notes",
                    app_key: "so.tilo.notes",
                    icon: "notebook",
                    strip: "Note",
                    workspace: "Main",
                    recency: 1,
                    focused: true,
                    preview: "live",
                    bar: .some(
                        device.Bar(
                            actions: [
                                device.BarAction(
                                    id: "bold",
                                    name: "Bold",
                                    icon: "bold",
                                    enabled: true,
                                ),
                            ],
                            notice: .some(
                                device.BarNotice(
                                    text: "Save failed: document change forbidden: the invocation a change made for a caller does not check: the signed invocation names another action than the one the change was made by, so the workspace keeps the document as it stood before it",
                                    tone: "error",
                                    actions: [
                                        device.BarAction(
                                            id: "save-status-retry",
                                            name: "Try again",
                                            icon: "rotate-cw",
                                            enabled: true,
                                        ),
                                    ],
                                ),
                            ),
                        ),
                    ),
                ),
            ],
        ),
    )
    a
}
