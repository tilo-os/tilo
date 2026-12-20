scenario "the windows preset" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    stage(device.windows, writing_windows())
    stage(device.sound, device.Sound(volume: 0.62, muted: false))
    stage(
        device.battery,
        device.Battery(present: true, percentage: 76, state: "discharging", on_battery: true),
    )
    let s = shell
    s.dock_items.insert(DockItem(key: "so.tilo.notes", title: "Notes", icon: "notebook"))
    s.dock_items.insert(DockItem(key: "so.tilo.mail", title: "Mail", icon: "mail", badge: 3))
    s.dock_items.insert(DockItem(key: "so.tilo.chat", title: "Chat", icon: "message-square"))
    s.dock_items.insert(DockItem(key: "so.tilo.files", title: "Files", icon: "folder"))
    use_workspace_view(viewing, "windows")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let row = a_front_workspace(d, "Main")
    let work = a_strip(d, row, "Writing", 600)
    let tasks_strip = a_strip(d, row, "Tasks", 400)
    if let held = d.strips.find(st -> st.key == work) {
        held.canvas_x = 72
        held.canvas_y = 42
        held.canvas_width = 680
        held.canvas_height = 530
        held.placed = true
    }
    if let held = d.strips.find(st -> st.key == tasks_strip) {
        held.canvas_x = 642
        held.canvas_y = 140
        held.canvas_width = 528
        held.canvas_height = 476
        held.placed = true
    }
    a_note_place(d, work, 0)
    d.places.insert(
        LayoutPlace(
            key: "tasks",
            strip: tasks_strip,
            shows: "so.tilo.tasks",
            resource: tasks.tasks.id(),
            title: "Tasks",
            name: "Tasks",
            shell: "so.tilo.shell.strips",
        ),
    )
    d.front = work
}
