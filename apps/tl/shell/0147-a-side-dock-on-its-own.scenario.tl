/// A second shelf keeps its own size and handles even with the main dock hidden.
scenario "a side dock on its own" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let row = a_front_workspace(a, "Main")
    let writing = a_strip(a, row, "Writing", 600)
    if let held = a.strips.find(st -> st.key == writing) {
        held.canvas_x = 48
        held.canvas_y = 40
        held.canvas_width = 600
        held.canvas_height = 530
        held.placed = true
    }
    a_note_place(a, writing, 0)
    a.front = writing
    stage(device.windows, device.Windows(all: writing_windows().all.take(1)))
    let s = shell
    s.dock_shown = false
    add_dock(s, .left)
    if let d = s.docks.first() {
        add_shortcut(d, "files", "Files", "folder")
        add_shortcut(d, "mail", "Mail", "mail")
        d.scale = 1.45
    }
    finish_editing(s)
}
