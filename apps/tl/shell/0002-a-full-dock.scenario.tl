/// Thirty items on the dock: the person's apps on a working machine, three of them running,
/// one wanting them.
scenario "a full dock" {
    let d = root Layout
    d.person = "Ada Lovelace"
    d.rows.insert(LayoutRow(key: "r-drafts", workspace: "studio", name: "Drafts", current: true))
    stage(
        device.time,
        device.Time(clock: "4:28 PM", minute_of_day: 988, year: 2026, month: 11, day: 24),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    d.workspaces.insert(LayoutWorkspace(key: "home", name: "Home"))
    d.workspaces.insert(LayoutWorkspace(key: "studio", name: "Studio", current: true))
    d.people.insert(LayoutPerson(key: "mia", name: "Mia"))
    let s = shell
    s.dock_items.insert(DockItem(key: "a01", title: "Notes", icon: "notebook"))
    s.dock_items.insert(DockItem(key: "a02", title: "Mail", icon: "mail", badge: 12))
    s.dock_items.insert(
        DockItem(key: "a03", title: "Chat", icon: "message-square", running: true, attention: true),
    )
    s.dock_items.insert(DockItem(key: "so.tilo.calendar", title: "Calendar", icon: "calendar"))
    s.dock_items.insert(DockItem(key: "a05", title: "Tasks", icon: "list-checks", badge: 4))
    s.dock_items.insert(DockItem(key: "a06", title: "Files", icon: "folder"))
    s.dock_items.insert(DockItem(key: "a07", title: "Music", icon: "music"))
    s.dock_items.insert(DockItem(key: "a08", title: "Photos", icon: "image"))
    s.dock_items.insert(DockItem(key: "a09", title: "Maps", icon: "map-pin"))
    s.dock_items.insert(DockItem(key: "a10", title: "Weather", icon: "cloud"))
    s.dock_items.insert(DockItem(key: "a11", title: "Terminal", icon: "terminal"))
    s.dock_items.insert(DockItem(key: "a12", title: "Settings", icon: "settings"))
    s.dock_items.insert(DockItem(key: "a13", title: "Camera", icon: "camera"))
    s.dock_items.insert(DockItem(key: "a14", title: "Contacts", icon: "users"))
    s.dock_items.insert(DockItem(key: "so.tilo.clocks", title: "Clocks", icon: "clock"))
    s.dock_items.insert(DockItem(key: "a16", title: "Calculator", icon: "hash"))
    s.dock_items.insert(DockItem(key: "a17", title: "Canvas", icon: "pen-tool"))
    s.dock_items.insert(DockItem(key: "a18", title: "Sheets", icon: "table"))
    s.dock_items.insert(DockItem(key: "a19", title: "Slides", icon: "monitor"))
    s.dock_items.insert(DockItem(key: "a20", title: "Docs", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "a21", title: "Reader", icon: "bookmark"))
    s.dock_items.insert(DockItem(key: "a22", title: "Feeds", icon: "rss"))
    s.dock_items.insert(DockItem(key: "a23", title: "Passwords", icon: "fingerprint"))
    s.dock_items.insert(DockItem(key: "a24", title: "Shortcuts", icon: "command"))
    s.dock_items.insert(DockItem(key: "a25", title: "Store", icon: "shopping-bag"))
    s.dock_items.insert(DockItem(key: "a26", title: "Print", icon: "printer"))
    s.dock_items.insert(DockItem(key: "a27", title: "Disks", icon: "hard-drive"))
    s.dock_items.insert(DockItem(key: "a28", title: "Monitor", icon: "screen-share"))
    s.dock_items.insert(DockItem(key: "a29", title: "Speed test", icon: "gauge"))
    s.dock_items.insert(DockItem(key: "a30", title: "Video", icon: "play"))
}
