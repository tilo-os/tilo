/// Three named strips with navigation in the desktop bar or at the
/// window edge, depending on the space available.
scenario "three strips of places" -> Layout {
    let s = shell
    s.bar_shown = true
    stage(device.time, device.Time(clock: "4:28 PM"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "w-Main", name: "Main", current: true))
    let first = d.rows
        .insert(
            LayoutRow(
                key: "r-first",
                workspace: "w-Main",
                name: "Morning",
                shell: "so.tilo.shell.strips",
                current: true,
            ),
        )
        .key
    let one = a_strip(d, first, "One", 667)
    a_note_place(d, one, 0)
    d.front = one
    let second = d.rows
        .insert(
            LayoutRow(
                key: "r-second",
                workspace: "w-Main",
                name: "List",
                shell: "so.tilo.shell.strips",
            ),
        )
        .key
    let two = a_strip(d, second, "Two", 667)
    a_foreign_place(d, two, 1, "A board")
    let third = d.rows
        .insert(
            LayoutRow(
                key: "r-third",
                workspace: "w-Main",
                name: "Afternoon",
                shell: "so.tilo.shell.strips",
            ),
        )
        .key
    let three = a_strip(d, third, "Three", 667)
    a_foreign_place(d, three, 2, "A document")
    d
}
