/// A top dock with a focused notebook, a badge and an unpinned running
/// window. On a narrow screen the document keeps its toolbar below the dock.
scenario "the dock at the top" {
    let a = root Layout
    a.person = "Ada Lovelace"
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let row = a_front_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    a_note_place(a, one, 0)
    a.front = one
    stage(device.windows, desktop_windows())
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    let s = shell
    s.dock_edge = .top
    s.dock_fit = .floating
    s.dock_zoom = true
    s.bar_edge = .bottom
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 12))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
}
