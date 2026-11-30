scenario "the traditional desktop" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    // One mention waits on the bell: what the top bar counts as news.
    stage(device.notifications, device.Notifications(notices: [mia_mention()]))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia Clayton"))
    stage(device.windows, desktop_windows())
    let s = shell
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    apply(s, .windows_desktop)
    let pinned = notes.notebook.notes.filter(n -> n.pinned)
    let rest = notes.notebook.notes.filter(n -> not n.pinned)
    let note = pinned.first() ?? rest.first()
    let beside = pinned.last() ?? rest.last()
    let channel = channel_named("design")
    let v = viewing
    v.style = "so.tilo.shell:desktop"
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    let main = a_strip(a, row, "Main", 667)
    if let held = a.strips.find(st -> st.key == main) {
        held.canvas_x = 380
        held.canvas_y = 230
        held.canvas_width = 600
        held.canvas_height = 480
        held.placed = true
    }
    let behind = a_strip(a, row, "Behind", 667)
    if let held = a.strips.find(st -> st.key == behind) {
        held.canvas_x = 40
        held.canvas_y = 64
        held.canvas_width = 500
        held.canvas_height = 380
        held.placed = true
    }
    let talk = a_strip(a, row, "Talk", 667)
    if let held = a.strips.find(st -> st.key == talk) {
        held.canvas_x = 700
        held.canvas_y = 56
        held.canvas_width = 540
        held.canvas_height = 560
        held.placed = true
    }
    if let n = note {
        a.places.insert(
            LayoutPlace(
                key: "p1",
                strip: main,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    if let n = beside {
        a.places.insert(
            LayoutPlace(
                key: "p2",
                strip: behind,
                shows: "so.tilo.notes",
                resource: n.id(),
                title: n.title,
                name: "{n.title} — Notes",
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    if let c = channel {
        a.places.insert(
            LayoutPlace(
                key: "p3",
                strip: talk,
                shows: "so.tilo.chat",
                resource: c.id(),
                title: c.name,
                name: "{c.name} — Chat",
                shell: "so.tilo.shell.strips",
            ),
        )
    }
    if let strip = a.strips.find(st -> st.key == main) {
        strip.active = "p1"
    }
    a.front = main
}
