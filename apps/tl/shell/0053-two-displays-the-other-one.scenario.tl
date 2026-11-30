/// Two displays, the one that is not in use: its own strip, and the compact bar it carries.
scenario "two displays, the other one" -> Layout {
    // The shell a person starts with: touching its record makes it, and the platform seeds its
    // bar and dock as it is made, so the captures show the compact bar this display carries.
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    stage(device.time, device.Time(clock: "4:28 PM"))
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
        ),
    )
    let row = a_workspace(a, "Main")
    let here = a_strip_on(a, row, "Here", 667, 0)
    a_note_place(a, here, 0)
    let there = a_strip_on(a, row, "There", 667, 1)
    a_note_place(a, there, 1)
    a.front = there
    a
}
