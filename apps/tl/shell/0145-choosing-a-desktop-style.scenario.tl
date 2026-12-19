/// The preset chooser beside the active desktop, with its own window buttons.
scenario "choosing a desktop style" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    use_workspace_view(viewing, "macos")
    let row = a_front_workspace(a, "Main")
    let work = a_strip(a, row, "Writing", 600)
    if let held = a.strips.find(st -> st.key == work) {
        held.canvas_x = 48
        held.canvas_y = 40
        held.canvas_width = 600
        held.canvas_height = 530
        held.placed = true
    }
    a_note_place(a, work, 0)
    a.front = work
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "notebook"))
    s.dock_items.insert(DockItem(key: "files", title: "Files", icon: "folder"))
    edit_desktop(s, "windows")
}
