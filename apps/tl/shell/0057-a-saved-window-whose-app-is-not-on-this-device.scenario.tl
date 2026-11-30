/// A window the person left open whose app this device does not have: its place says so, and
/// offers the app's page in the Store and closing it, never opening it again (`missing_card`).
scenario "a saved window whose app is not on this device" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Sketches", 667)
    let place = a_foreign_place(a, one, 1, "Paint")
    a.front = one
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: place,
                    title: "Paint",
                    origin_app: "Paint",
                    app_key: "org.example.Paint",
                    icon: "palette",
                    strip: "Sketches",
                    workspace: "Main",
                    recency: 1,
                    focused: true,
                    preview: "none",
                    ended: device.Ended(
                        what: "Paint is not installed on this machine",
                        missing: true,
                    ),
                ),
            ],
        ),
    )
}
