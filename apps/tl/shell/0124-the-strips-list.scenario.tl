/// The strips list open at the shell's leading edge, as the strip switcher asks for it.
scenario "the strips list" {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    stage(device.overlays, device.Overlays(here: "none", strips_open: true))
    let row = a_workspace(a, "Main")
    let here = a_strip(a, row, "Drafts", 667)
    a_note_place(a, here, 0)
    let there = a_strip(a, row, "Money", 500)
    a_note_place(a, there, 1)
    a.front = here
    a
}
