scenario "choosing dock shortcuts" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    stage(device.apps, device.Apps(installed: installed_apps()))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let s = shell
    s.dock_scale = 2.0
    set_dock_launcher(s, true)
    choose_shortcuts(s, "dock")
    pin(s, "so.tilo.notes", "Notes", "notebook")
    pin(s, "so.tilo.tasks", "Tasks", "list-checks")
}
