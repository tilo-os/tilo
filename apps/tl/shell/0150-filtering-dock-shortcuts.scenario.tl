scenario "filtering dock shortcuts" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    let apps = installed_apps()
        + [
            device.App(
                key: "so.tilo.calendar",
                name: "Calendar",
                icon: "calendar",
                category: "work",
            ),
            device.App(
                key: "so.tilo.calculator",
                name: "Calculator",
                icon: "hash",
                category: "tools",
            ),
            device.App(key: "so.tilo.files", name: "Files", icon: "folder", category: "work"),
            device.App(key: "so.tilo.mail", name: "Mail", icon: "mail", category: "work"),
            device.App(key: "so.tilo.music", name: "Music", icon: "music", category: "media"),
            device.App(key: "so.tilo.photos", name: "Photos", icon: "image", category: "media"),
            device.App(key: "so.tilo.writer", name: "Writer", icon: "file-text", category: "work"),
        ]
    stage(device.apps, device.Apps(installed: apps))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let s = shell
    set_dock_launcher(s, true)
    pin(s, "so.tilo.notes", "Notes", "notebook")
    choose_shortcuts(s, "dock")
}
