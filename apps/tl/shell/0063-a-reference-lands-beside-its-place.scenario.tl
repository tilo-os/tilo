/// A reference activated from a chat place: the channel's place, and the note's place it landed
/// beside — a column after the one it came from (shell.md §3).
scenario "a reference lands beside its place" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let talks = a_strip(a, row, "Chat", 667)
    let design = channel_named("design")
    a.places.insert(
        LayoutPlace(
            key: "ch",
            strip: talks,
            shows: "so.tilo.chat",
            resource: design?.id() ?? "",
            title: "design",
            name: "design — Chat",
            shell: "so.tilo.shell.strips",
        ),
    )
    a_note_place(a, talks, 1)
    // The note's place is inserted by an action of its own, so it stands before the chat place
    // the scenario inserted: the strip says which place is in front.
    if let strip = a.strips.find(s -> s.key == talks) {
        strip.active = "ch"
    }
    a.front = talks
    a
}
