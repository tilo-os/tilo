/// The frameless canvas: the same places with no frame around them, so a resource's view stands
/// as content and nearness groups it. Each note is its app's editor composed in place; the
/// terminal beside them is a window, shown in its well.
scenario "resources shown as content" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:frameless"
    stage(styles.installed, shell_styles("so.tilo.shell:frameless"))
    let a = root Layout
    let row = a_workspace(a, "Main")
    let s = a_strip(a, row, "Frameless", 667)
    let strip = a.strips.find(st -> st.key == s)
    if let held = strip {
        held.canvas_x = 0
        held.canvas_y = 0
        held.canvas_width = 1100
        held.canvas_height = 1200
        held.placed = true
    }
    let i = 0
    for n in notes.notebook.notes.take(4) {
        a.places.insert(
            LayoutPlace(
                key: "x-{i}",
                strip: s,
                shows: "so.tilo.notes",
                shown_as: "note_editor",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
        i += 1
    }
    a.places.insert(
        LayoutPlace(
            key: "x-terminal",
            strip: s,
            shows: "so.tilo.terminal",
            title: "A terminal",
            name: "A terminal — Terminal",
            shell: "so.tilo.shell.strips",
        ),
    )
    stage(settings.agent_models, agent_models())
    a
}
