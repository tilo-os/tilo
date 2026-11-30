/// Three strips of places, one workspace under the bar: the window tiles the person works in, one
/// under the other, and the trailing card that counts where they are among them.
///
/// Each strip shows a place of a kind this build has no document for, so the count is read over
/// windows that stand whatever outside services hold.
scenario "three strips of places" {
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
    a_foreign_place(d, one, 0, "A terminal")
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
}
