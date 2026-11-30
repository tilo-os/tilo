/// A display saying which one it is, after Settings was asked: its number, the one its tile
/// carries on Settings' canvas, beside the name Settings gives it, in the display's bottom-left
/// corner for the moment the answer stands.
scenario "which screen is which" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(
        device.screen,
        device.Screen(
            output: 1,
            connector: "HDMI-A-1",
            name: "Studio monitor",
            x: 1280,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 1.0,
            primary: false,
            identify: true,
            identify_number: 2,
            identify_name: "Studio monitor",
        ),
    )
    let row = a_workspace(a, "Main")
    let here = a_strip_on(a, row, "Here", 667, 1)
    a_note_place(a, here, 0)
    a.front = here
    a
}
