scenario "one hosted window" -> Layout {
    let s = shell
    apply(s, .tilo)
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.screen, device.Screen(width: 1280, height: 800, primary: true))
    let row = a_front_workspace(a, "Main")
    let one = a_strip(a, row, "Work", 1000)
    let place = a_foreign_place(a, one, 0, "Build log")
    a.front = one
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: place,
                    title: "Build log",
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
