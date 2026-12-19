/// A shortcut selected in an extra dock, with both neighbours available.
scenario "editing a dock shortcut" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "notebook"))
    s.dock_items.insert(DockItem(key: "mail", title: "Mail", icon: "mail", badge: 12))
    add_dock(s, .left)
    if let d = s.docks.first() {
        add_shortcut(d, "files", "Files", "folder")
        transfer_shortcut(s, "dock", d.id(), "mail")
        if let mail = d.items.find(i -> i.key == "mail") { arrange_shortcut(d, mail, 1) }
        add_shortcut(d, "chat", "Chat", "message-square")
        if let chat = d.items.find(i -> i.key == "chat") { remove_shortcut(d, chat) }
    }
}
