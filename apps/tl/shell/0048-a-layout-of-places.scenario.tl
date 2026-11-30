/// A working layout's places at the counts people keep: one place on its own, three across a
/// narrow list, a wide board and a usual note, then a busy day as three strips of four. The
/// strips stand side by side in one row, and the narrow list holds focus.
scenario "a layout of places" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "One", 667)
    a_note_place(a, one, 0)
    let narrow = a_strip(a, row, "List", 333)
    a.places.insert(
        LayoutPlace(
            key: "n-1",
            strip: narrow,
            shows: "so.tilo.tasks",
            resource: tasks.tasks.id(),
            title: "Tasks",
            name: "Tasks",
            shell: "so.tilo.shell.strips",
        ),
    )
    let wide = a_strip(a, row, "Board", 1000)
    a_foreign_place(a, wide, 1, "A terminal")
    let usual = a_strip(a, row, "Note", 667)
    a_note_place(a, usual, 1)
    let day_a = a_strip(a, row, "Morning", 667)
    let day_b = a_strip(a, row, "Afternoon", 667)
    let day_c = a_strip(a, row, "Evening", 667)
    let i = 0
    for n in notes.notebook.notes.take(12) {
        let held = if i < 4 { day_a } else if i < 8 { day_b } else { day_c }
        a.places.insert(
            LayoutPlace(
                key: "d-{i}",
                strip: held,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        i += 1
    }
    a.front = narrow
    a
}
