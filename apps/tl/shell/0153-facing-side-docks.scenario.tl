/// Old Shell pins on both docks get the new artwork. Slides and a custom
/// Shell pin keep theirs. At phone width Notes still needs its full toolbar.
scenario "facing side docks" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let row = a_front_workspace(a, "Main")
    let writing = a_strip(a, row, "Writing", 600)
    if let held = a.strips.find(st -> st.key == writing) {
        held.canvas_x = 80
        held.canvas_y = 40
        held.canvas_width = 640
        held.canvas_height = 530
        held.placed = true
    }
    a_note_place(a, writing, 0)
    a.front = writing
    stage(device.windows, device.Windows(all: writing_windows().all.take(1)))
    let s = shell
    s.dock_items.insert(DockItem(key: "so.tilo.shell", title: "Shell", icon: "monitor"))
    let left = s.docks.insert(ExtraDock(edge: .left))
    add_shortcut(left, "so.tilo.shell", "Shell", "monitor")
    add_shortcut(left, "so.tilo.slides", "Slides", "monitor")
    let right = s.docks.insert(ExtraDock(edge: .right))
    add_shortcut(right, "so.tilo.shell", "Shell", "sparkles")
    add_shortcut(right, "so.tilo.mail", "Mail", "mail")
    shell_dock_icon(s)
}
