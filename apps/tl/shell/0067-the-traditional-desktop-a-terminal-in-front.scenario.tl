/// The traditional desktop with a terminal in front: a window the shell has no document for, so
/// the top bar offers the shell's own commands on it — its name, moving it to another row and
/// closing it — where an app's window would offer the app's.
scenario "the traditional desktop, a terminal in front" {
    let d = root Layout
    d.person = "Ada Lovelace"
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.windows,
        device.Windows(
            all: [
                device.Window(
                    key: "w1",
                    title: "A terminal",
                    origin_app: "Terminal",
                    app_key: "so.tilo.terminal",
                    icon: "terminal",
                    strip: "Main",
                    workspace: "Studio",
                    recency: 1,
                    focused: true,
                    preview: "live",
                ),
            ],
        ),
    )
    let s = shell
    s.dock_items.insert(DockItem(key: "notes", title: "Notes", icon: "file-text"))
    s.dock_items.insert(DockItem(key: "files", title: "Files", icon: "folder"))
    apply(s, .windows_desktop)
    let v = viewing
    v.style = "so.tilo.shell:desktop"
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let a = root Layout
    let row = a_front_workspace(a, "Main")
    a_workspace(a, "Errands")
    let main = a_strip(a, row, "Main", 667)
    if let held = a.strips.find(st -> st.key == main) {
        held.canvas_x = 120
        held.canvas_y = 80
        held.canvas_width = 640
        held.canvas_height = 420
        held.placed = true
    }
    a_foreign_place(a, main, 1, "A terminal")
    a.front = main
}
