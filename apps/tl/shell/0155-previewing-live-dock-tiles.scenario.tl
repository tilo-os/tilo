/// The device time belongs to the same apps in the picker and on the shelf.
scenario "previewing live dock tiles" {
    let a = root Layout
    stage(
        device.time,
        device.Time(clock: "4:28 PM", minute_of_day: 988, year: 2026, month: 11, day: 24),
    )
    stage(device.overlays, device.Overlays(here: "none"))
    stage(
        device.apps,
        device.Apps(
            installed: [
                device.App(key: "so.tilo.calendar", name: "Calendar", icon: "calendar"),
                device.App(key: "so.tilo.clocks", name: "Clocks", icon: "clock"),
                device.App(key: "so.tilo.files", name: "Files", icon: "folder"),
            ],
        ),
    )
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let s = shell
    set_dock_launcher(s, false)
    pin(s, "so.tilo.calendar", "Calendar", "calendar")
    pin(s, "so.tilo.clocks", "Clocks", "clock")
    pin(s, "so.tilo.files", "Files", "folder")
    choose_shortcuts(s, "dock")
}
