/// Moving a shortcut from the inspector should bring it into view even
/// on a phone where the dock cannot show every pinned entry.
scenario "moving a shortcut on a full dock" {
    let a = root Layout
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.overlays, device.Overlays(here: "none"))
    use_workspace_view(viewing, "macos")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let s = shell
    set_dock_launcher(s, true)
    for entry in installed_apps() {
        pin(s, entry.key, entry.name, entry.icon)
    }
    pin(s, "so.tilo.files", "Files", "folder")
    pin(s, "so.tilo.mail", "Mail", "mail")
    pin(s, "so.tilo.music", "Music", "music")
    pin(s, "so.tilo.photos", "Photos", "image")
    pin(s, "so.tilo.writer", "Writer", "file-text")
    edit_desktop(s, "dock", shortcut: "so.tilo.writer")
}
