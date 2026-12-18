/// Two hosted windows keep one set of controls while the person switches focus.
scenario "two hosted windows" -> Layout {
    let s = shell
    apply(s, .tilo)
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.screen, device.Screen(width: 1280, height: 800, primary: true))
    let row = a_front_workspace(a, "Main")
    let left = a_strip(a, row, "Work", 500)
    let right = a_strip(a, row, "Review", 500)
    let one = a_foreign_place(a, left, 0, "Build log")
    let two = a_foreign_place(a, right, 1, "Review changes")
    a.front = right
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: one,
                    title: "Build log",
                    origin_app: "Terminal",
                    app_key: "so.tilo.terminal",
                    icon: "terminal",
                ),
                device.Window(
                    key: two,
                    title: "Review changes",
                    origin_app: "Terminal",
                    app_key: "so.tilo.terminal",
                    icon: "terminal",
                    focused: true,
                    opens_tabs: true,
                ),
            ],
        ),
    )
    a
}
