/// A strip made under a window: the first row holds a window and the row made after it holds
/// nothing yet, as a shell does after "New strip".
scenario "a strip made under a window" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Files", 667)
    a_foreign_place(a, one, 1, "Files")
    let second = a.rows.insert(
        LayoutRow(
            key: "r-second",
            workspace: "w-Main",
            name: "Errands",
            shell: "so.tilo.shell:strips",
        ),
    )
    a_strip(a, second.key, "Empty", 667)
    a.front = one
    a
}
