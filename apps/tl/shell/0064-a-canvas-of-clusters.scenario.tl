/// Six places in two clusters on the framed canvas: one cluster per task, at three zoom levels
/// as the person looks closer or further out. Each note is its app's editor composed in its
/// frame; the terminal beside them is a window, shown in its well.
scenario "a canvas of clusters" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:frames"
    stage(styles.installed, shell_styles("so.tilo.shell:frames"))
    let a = root Layout
    let row = a_workspace(a, "Main")
    let s = a_strip(a, row, "Canvas", 667)
    let strip = a.strips.find(st -> st.key == s)
    if let held = strip {
        held.canvas_x = 0
        held.canvas_y = 0
        held.canvas_width = 1100
        held.canvas_height = 1600
        held.placed = true
    }
    let i = 0
    for n in notes.notebook.notes.take(6) {
        let p = a.places.insert(
            LayoutPlace(
                key: "c-{i}",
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
            key: "c-terminal",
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
