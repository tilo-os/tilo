/// One window alone in the shell: a strip with a note in it, filling the room between the bar and
/// the dock as the chrome's lone window fills its strip.
scenario "a window alone in the shell" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    a_note_place(a, one, 0)
    a.front = one
    a
}
