/// The bar and dock share the lower edge. Keep both reachable and show
/// where the bar will go without displacing the shortcuts in the preview.
scenario "editing a shared edge" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let row = a_front_workspace(a, "Main")
    let writing = a_strip(a, row, "Writing", 600)
    if let held = a.strips.find(st -> st.key == writing) {
        held.canvas_x = 72
        held.canvas_y = 42
        held.canvas_width = 680
        held.canvas_height = 530
        held.placed = true
    }
    a_note_place(a, writing, 0)
    a.front = writing
    stage(device.windows, device.Windows(all: writing_windows().all.take(1)))
    let s = shell
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "notebook"))
    s.dock_items.insert(DockItem(key: "mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "files", title: "Files", icon: "folder"))
    bar_on(s, .bottom)
    edit_desktop(s, "bar")
}
