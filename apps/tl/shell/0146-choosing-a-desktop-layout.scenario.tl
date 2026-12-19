/// Switch the arrangement without closing the editor or the open note.
scenario "choosing a desktop layout" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    use_workspace_view(viewing, "windows")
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
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.chat", title: "Chat", icon: "message-square"))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    edit_desktop(s, "layout")
}
