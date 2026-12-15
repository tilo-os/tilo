use so.tilo.file-explorer as browser

/// The same folder and selection shown through two independent canvas places.
scenario "files and selection preview" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:frames"
    stage(styles.installed, shell_styles("so.tilo.shell:frames"))
    let a = root Layout
    let row = a_workspace(a, "Main")
    let f = browser.files
    for kind in ["folder_contents", "selection_preview"] {
        let list = kind == "folder_contents"
        let title = if list { "Field guide" } else { "Preview" }
        let strip = a_strip(a, row, title, 500)
        if let held = a.strips.find(st -> st.key == strip) {
            held.canvas_x = if list { 40 } else { 580 }
            held.canvas_y = 80
            held.canvas_width = if list { 500 } else { 560 }
            held.canvas_height = if list { 360 } else { 430 }
            held.placed = true
        }
        a.places.insert(
            LayoutPlace(
                key: kind,
                strip: strip,
                shows: "so.tilo.file-explorer",
                shown_as: kind,
                resource: f.id(),
                title: title,
                name: title,
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    stage(settings.agent_models, agent_models())
    a
}
