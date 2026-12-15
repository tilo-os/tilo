/// A window of several places: a strip holding three notes, the first of them in front, beside a
/// strip of one. The face of every surface that shows a group (§3): one window bar, the places
/// as its tabs, the place in front filling the window under them.
scenario "a window of several places" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let group = a_strip(a, row, "Notes", 667)
    a_note_place(a, group, 0)
    a_note_place(a, group, 1)
    a_note_place(a, group, 2)
    let single = a_strip(a, row, "Tasks", 500)
    a.places.insert(
        LayoutPlace(
            key: "tasks",
            strip: single,
            shows: "so.tilo.tasks",
            resource: tasks.tasks.id(),
            title: "Tasks",
            name: "Tasks",
            shell: "so.tilo.shell.strips",
        ),
    )
    a.front = group
    a
}
