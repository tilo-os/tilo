/// The dock on the trailing edge, full width with the bar off: a Windows-like taskbar on a
/// person's second screen.
scenario "the dock on the right" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    stage(device.windows, desktop_windows())
    let s = shell
    s.dock_edge = .right
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    let one = a_strip(a, row, "Note", 1000)
    a_note_place(a, one, 0)
    a.front = one
}
