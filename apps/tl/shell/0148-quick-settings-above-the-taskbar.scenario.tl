/// The note must stay in place while the person adjusts the sound.
scenario "quick settings above the taskbar" {
    let d = root Layout
    stage(device.overlays, device.Overlays(here: "quick-settings"))
    stage(device.time, device.Time(clock: "4:28 PM"))
    stage(device.sound, device.Sound(volume: 0.62, muted: false))
    stage(device.windows, writing_windows())
    use_workspace_view(viewing, "windows")
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    let row = a_front_workspace(d, "Main")
    let work = a_strip(d, row, "Writing", 600)
    if let held = d.strips.find(st -> st.key == work) {
        held.canvas_x = 72
        held.canvas_y = 42
        held.canvas_width = 680
        held.canvas_height = 530
        held.placed = true
    }
    a_note_place(d, work, 0)
    d.front = work
}
