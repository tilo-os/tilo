/// Two displays: each display's part draws its own display's strips, and the display in use
/// carries the whole bar while the other carries the compact one. This is the display in use,
/// its strip the front one.
scenario "two displays, the one in use" -> Layout {
    // The shell a person starts with: touching its record makes it, and the platform seeds its
    // bar and dock as it is made, so the captures show the whole bar this display carries.
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(
        device.screen,
        device.Screen(
            output: 0,
            connector: "eDP-1",
            name: "Built-in",
            x: 0,
            y: 0,
            width: 1280,
            height: 800,
            scale: 1.0,
            primary: true,
        ),
    )
    let row = a_workspace(a, "Main")
    let here = a_strip_on(a, row, "Here", 667, 0)
    a_note_place(a, here, 0)
    let there = a_strip_on(a, row, "There", 667, 1)
    a_note_place(a, there, 1)
    a.front = here
    a
}
