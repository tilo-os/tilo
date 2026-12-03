/// A window whose app ended, in its place: what happened, what the app said, and the two ways
/// out.
scenario "a window whose app ended" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Notes", 1000)
    let place = a_foreign_place(a, one, 1, "Notes")
    a.front = one
    stage(device.apps, device.Apps(installed: installed_apps()))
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
                    strip: "Notes",
                    workspace: "Main",
                    recency: 1,
                    focused: true,
                    preview: "none",
                    ended: device.Ended(
                        what: "Notes ended",
                        why: "It ran out of memory while opening a large notebook",
                        said: "Could not open Release planning: not enough memory",
                        details: "notes 0.1.0\nthread 'main' panicked at src/notebook.rs:412",
                        retry: .some("Open it again"),
                        missing: false,
                    ),
                ),
            ],
        ),
    )
}
