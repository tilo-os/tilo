/// A place for a search: what a person typed into it, and the matches the notes app
/// answered, each a press that shows it in the same place (`query_view`).
scenario "a place finding what to show" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let found = a_strip(a, row, "Found", 667)
    a_query_place(a, found, "release")
    let beside = a_strip(a, row, "Note", 667)
    a_note_place(a, beside, 0)
    a.front = found
    a
}
