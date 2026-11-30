/// A window that just left the layout, playing its departure where it stood.
scenario "a window leaving" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Drafts", 1000)
    a_note_place(a, one, 0)
    if let leaving = a.strips.find(s -> s.key == one) {
        leaving.leaving = true
    }
    a.front = one
    a
}
